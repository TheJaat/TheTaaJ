//! SMB 3.1.1's keys and what they do (MS-SMB2 3.1.4, 3.2.5.3.1): the
//! pre-authentication integrity hash, the key derivation, signing
//! (AES-GMAC, AES-CMAC) and encryption (AES-128-GCM, AES-256-GCM, the
//! transform header).

use crate::wire::{self, TransformHeader, HEADER, TRANSFORM_HEADER};
use crate::{Error, Result};
use alloc::vec::Vec;
use crypto::aes::Aes;
use crypto::gcm::AesGcm;
use crypto::sha2::Sha512;

/// The pre-authentication integrity hash: SHA-512 chained over each
/// message, from 64 zero bytes.
#[derive(Clone)]
pub struct Preauth(pub [u8; 64]);

impl Preauth {
    pub fn new() -> Preauth {
        Preauth([0; 64])
    }
    pub fn update(&mut self, message: &[u8]) {
        let mut hash = Sha512::new();
        hash.update(&self.0);
        hash.update(message);
        self.0 = hash.finish();
    }
}

impl Default for Preauth {
    fn default() -> Preauth {
        Preauth::new()
    }
}

/// SP800-108's KDF in counter mode, HMAC-SHA256, one block (L at most
/// 256): i = 1, `label` (with its NUL), 0x00, `context`, L - the first
/// L/8 bytes.
pub fn kdf(ki: &[u8], label: &[u8], context: &[u8], bits: u32) -> Vec<u8> {
    let mut input = Vec::with_capacity(4 + label.len() + 1 + context.len() + 4);
    input.extend_from_slice(&1u32.to_be_bytes());
    input.extend_from_slice(label);
    input.push(0);
    input.extend_from_slice(context);
    input.extend_from_slice(&bits.to_be_bytes());
    let mut out = crypto::hmac::hmac_sha256(ki, &input);
    let key = out[..(bits / 8) as usize].to_vec();
    crypto::ct::wipe(&mut out);
    key
}

pub const SIGNING_LABEL: &[u8] = b"SMBSigningKey\0";
pub const C2S_LABEL: &[u8] = b"SMBC2SCipherKey\0";
pub const S2C_LABEL: &[u8] = b"SMBS2CCipherKey\0";

/// How messages are signed.
pub enum Signer {
    Cmac(Aes),
    Gmac(AesGcm),
}

impl Signer {
    /// For `algorithm` (wire::AES_CMAC or AES_GMAC) with `key` (16 bytes).
    pub fn new(algorithm: u16, key: &[u8]) -> Result<Signer> {
        match algorithm {
            wire::AES_CMAC => Ok(Signer::Cmac(Aes::new(key).map_err(|_| Error::Malformed("a signing key"))?)),
            wire::AES_GMAC => Ok(Signer::Gmac(AesGcm::new(key).map_err(|_| Error::Malformed("a signing key"))?)),
            _ => Err(Error::Unsupported("chose a signing algorithm we do not do")),
        }
    }

    /// The signature of `message` (a whole SMB2 message): its own
    /// Signature field counted as zeros.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 16]> {
        if message.len() < HEADER {
            return Err(Error::Malformed("short"));
        }
        let mut zeroed = message.to_vec();
        zeroed[48..64].fill(0);
        match self {
            Signer::Cmac(aes) => Ok(crypto::cmac::cmac(aes, &zeroed)),
            Signer::Gmac(gcm) => {
                // The nonce (3.1.4.1): MessageId, then a 32-bit word
                // whose bit 0 is "from the server" and bit 1 "a CANCEL".
                let flags = u32::from_le_bytes([message[16], message[17], message[18], message[19]]);
                let command = u16::from_le_bytes([message[12], message[13]]);
                let mut nonce = [0u8; 12];
                nonce[..8].copy_from_slice(&message[24..32]);
                let mut role = 0u32;
                if flags & wire::flags::SERVER_TO_REDIR != 0 {
                    role |= 1;
                }
                if command == 12 {
                    role |= 2;
                }
                nonce[8..].copy_from_slice(&role.to_le_bytes());
                gcm.seal(&nonce, &zeroed, &mut []).map_err(|_| Error::Malformed("signing"))
            }
        }
    }

    /// Whether `message`'s Signature field is its signature (compared in
    /// constant time).
    pub fn verify(&self, message: &[u8]) -> Result<bool> {
        let mine = self.sign(message)?;
        Ok(crypto::ct::equal(&mine, &message[48..64]))
    }
}

/// A session's encryption: our key, the server's, and the nonce counter.
pub struct Sealer {
    encrypt: AesGcm,
    decrypt: AesGcm,
    next: u64,
    session_id: u64,
}

impl Sealer {
    pub fn new(encryption_key: &[u8], decryption_key: &[u8], session_id: u64) -> Result<Sealer> {
        let bad = |_| Error::Malformed("a cipher key");
        Ok(Sealer { encrypt: AesGcm::new(encryption_key).map_err(bad)?, decrypt: AesGcm::new(decryption_key).map_err(bad)?, next: 1, session_id })
    }

    /// For the tests: the nonce counter from `next`.
    pub fn with_nonce(mut self, next: u64) -> Sealer {
        self.next = next;
        self
    }

    /// `message` as a transform: the header, then it encrypted. The nonce
    /// is the counter, never repeated (TooBig once it would wrap).
    pub fn seal(&mut self, message: &[u8]) -> Result<Vec<u8>> {
        if self.next == u64::MAX {
            return Err(Error::TooBig);
        }
        let mut nonce = [0u8; 16];
        nonce[..8].copy_from_slice(&self.next.to_le_bytes());
        self.next += 1;
        self.seal_with(message, nonce)
    }

    fn seal_with(&self, message: &[u8], nonce: [u8; 16]) -> Result<Vec<u8>> {
        let header = TransformHeader { signature: [0; 16], nonce, original_size: message.len() as u32, flags: wire::TRANSFORM_ENCRYPTED, session_id: self.session_id };
        let mut out = Vec::with_capacity(TRANSFORM_HEADER + message.len());
        header.encode(&mut out);
        out.extend_from_slice(message);
        let (head, body) = out.split_at_mut(TRANSFORM_HEADER);
        let tag = self.encrypt.seal(&nonce[..12], &head[20..52], body).map_err(|_| Error::Malformed("encrypting"))?;
        out[4..20].copy_from_slice(&tag);
        Ok(out)
    }

    /// A transform from the server, opened: for our session, the tag
    /// right. The message inside.
    pub fn open(&self, frame: &[u8]) -> Result<Vec<u8>> {
        let header = TransformHeader::decode(frame)?;
        if header.session_id != self.session_id {
            return Err(Error::Malformed("an encrypted reply for another session"));
        }
        if header.nonce[12..] != [0; 4] {
            return Err(Error::Malformed("a GCM nonce longer than 12 bytes"));
        }
        let mut body = frame[TRANSFORM_HEADER..].to_vec();
        self.decrypt.open(&header.nonce[..12], &frame[20..52], &mut body, &header.signature).map_err(|_| Error::Forged)?;
        Ok(body)
    }
}

#[cfg(test)]
impl Sealer {
    pub fn seal_nonce(&self, message: &[u8], nonce: [u8; 16]) -> Vec<u8> {
        self.seal_with(message, nonce).unwrap()
    }
}
