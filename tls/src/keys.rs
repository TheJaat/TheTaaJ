//! The key schedule (RFC 8446, section 7.1) and the keys that protect
//! records (7.2, 7.3, 5.2, 5.3), for the cipher suites with SHA-256:
//! TLS_AES_128_GCM_SHA256 and TLS_CHACHA20_POLY1305_SHA256. A TLS 1.2
//! connection's records (tls12-1) are protected here too, with keys from
//! its own key block (`tls12`): RFC 5288's and RFC 7905's nonces, RFC
//! 5246's additional data.
//!
//! Without pre-shared keys, the early secret is HKDF-Extract of zeros
//! with zeros; the handshake secret takes in the X25519 shared secret;
//! the master secret, zeros again. Each traffic secret is a secret of
//! the stage, "derived" with the label and the hash of the transcript so
//! far; each record key and nonce, from its traffic secret.

use crypto::Suite;

use crate::Alert;

/// SHA-256's length: every secret here.
pub const HASH: usize = 32;
/// The most a record's encrypted inner plaintext holds: 2^14 bytes of
/// content and its type (5.4).
pub const INNER_MAX: usize = (1 << 14) + 1;
/// An AEAD's tag.
pub const TAG: usize = 16;

/// A record's AEAD. The first two are TLS 1.3's cipher suites (B.4),
/// offered and taken in `ALL`'s order; AES-256-GCM is TLS 1.2's alone
/// here (its *_AES_256_GCM_SHA384 suites, tls12-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    Aes128Gcm,
    ChaCha20Poly1305,
    Aes256Gcm,
}

impl Cipher {
    /// TLS 1.3's suites, in the order this side prefers them.
    pub const ALL: [Cipher; 2] = [Cipher::Aes128Gcm, Cipher::ChaCha20Poly1305];

    /// Its TLS 1.3 suite's code (TLS_AES_256_GCM_SHA384's for
    /// AES-256-GCM, which is never offered in 1.3 here).
    pub fn code(self) -> u16 {
        match self {
            Cipher::Aes128Gcm => 0x1301,
            Cipher::ChaCha20Poly1305 => 0x1303,
            Cipher::Aes256Gcm => 0x1302,
        }
    }

    pub fn from_code(code: u16) -> Option<Cipher> {
        Cipher::ALL.into_iter().find(|cipher| cipher.code() == code)
    }

    pub fn key_length(self) -> usize {
        match self {
            Cipher::Aes128Gcm => 16,
            Cipher::ChaCha20Poly1305 | Cipher::Aes256Gcm => 32,
        }
    }

    /// TLS 1.2's fixed IV from the key block (RFC 5288, 3: GCM's 4-byte
    /// salt; RFC 7905, 2: ChaCha20-Poly1305's whole 12-byte IV).
    pub fn iv_length12(self) -> usize {
        match self {
            Cipher::Aes128Gcm | Cipher::Aes256Gcm => 4,
            Cipher::ChaCha20Poly1305 => 12,
        }
    }

    /// TLS 1.2's explicit nonce, sent before each record's ciphertext:
    /// GCM's 8 bytes (RFC 5288, 3); none for ChaCha20-Poly1305.
    fn explicit12(self) -> usize {
        match self {
            Cipher::Aes128Gcm | Cipher::Aes256Gcm => 8,
            Cipher::ChaCha20Poly1305 => 0,
        }
    }

    fn seal<S: Suite>(self, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> Result<[u8; TAG], Alert> {
        match self {
            Cipher::Aes128Gcm | Cipher::Aes256Gcm => S::aes_gcm_seal(&key[..self.key_length()], nonce, aad, data).map_err(|_| Alert::InternalError),
            Cipher::ChaCha20Poly1305 => Ok(S::chacha20poly1305_seal(key, nonce, aad, data)),
        }
    }

    fn open<S: Suite>(self, key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; TAG]) -> Result<(), Alert> {
        let opened = match self {
            Cipher::Aes128Gcm | Cipher::Aes256Gcm => S::aes_gcm_open(&key[..self.key_length()], nonce, aad, data, tag),
            Cipher::ChaCha20Poly1305 => S::chacha20poly1305_open(key, nonce, aad, data, tag),
        };
        opened.map_err(|_| Alert::BadRecordMac)
    }
}

/// Overwrites `bytes` with zeros in a way the compiler keeps: a secret
/// no longer needed is not left in memory.
pub fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned, exclusive reference to one byte.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// HKDF-Extract (RFC 5869) with SHA-256. (An empty salt and HashLen
/// zeros are the same key to HMAC.)
pub fn extract<S: Suite>(salt: &[u8], ikm: &[u8]) -> [u8; HASH] {
    S::hmac_sha256(salt, ikm)
}

/// HKDF-Expand-Label (7.1): `out.len()` bytes from `secret`, for
/// `label` (without "tls13 ") and `context`. The handshake's labels and
/// contexts are short and its keys one block; an exporter's (7.5,
/// k218-eap-1) label may be up to 249 bytes and its output up to 255
/// blocks (8160 bytes), as HKDF allows.
pub fn expand_label<S: Suite>(secret: &[u8; HASH], label: &[u8], context: &[u8], out: &mut [u8]) {
    const PREFIX: &[u8] = b"tls13 ";
    assert!(PREFIX.len() + label.len() <= 255 && context.len() <= 255 && out.len() <= 255 * HASH, "a label, context or length HKDF-Expand-Label cannot take");
    // HkdfLabel: length (2), the label with its prefix (1 + n), the
    // context (1 + n).
    let mut info = alloc::vec::Vec::with_capacity(2 + 1 + PREFIX.len() + label.len() + 1 + context.len());
    info.extend_from_slice(&(out.len() as u16).to_be_bytes());
    info.push((PREFIX.len() + label.len()) as u8);
    info.extend_from_slice(PREFIX);
    info.extend_from_slice(label);
    info.push(context.len() as u8);
    info.extend_from_slice(context);
    // HKDF-Expand (RFC 5869, 2.3): T(i) = HMAC(secret, T(i - 1) || info
    // || i), the first without a T(0).
    let mut previous = [0u8; HASH];
    let mut input = alloc::vec::Vec::with_capacity(HASH + info.len() + 1);
    for (n, piece) in out.chunks_mut(HASH).enumerate() {
        input.clear();
        if n > 0 {
            input.extend_from_slice(&previous);
        }
        input.extend_from_slice(&info);
        input.push(n as u8 + 1);
        previous = S::hmac_sha256(secret, &input);
        piece.copy_from_slice(&previous[..piece.len()]);
    }
    wipe(&mut previous);
    wipe(&mut input);
}

/// Derive-Secret (7.1): a secret for `label`, given the transcript's
/// hash.
pub fn derive_secret<S: Suite>(secret: &[u8; HASH], label: &[u8], transcript_hash: &[u8; HASH]) -> [u8; HASH] {
    let mut out = [0u8; HASH];
    expand_label::<S>(secret, label, transcript_hash, &mut out);
    out
}

/// The handshake secret, from the X25519 shared secret.
/// `shared`: the key exchange's secret - 32 bytes for X25519 and
/// P-256, 64 for X25519MLKEM768 (ML-KEM's and X25519's, mlkem-1).
pub fn handshake_secret<S: Suite>(shared: &[u8]) -> [u8; HASH] {
    let mut early = extract::<S>(&[0; HASH], &[0; HASH]);
    let mut derived = derive_secret::<S>(&early, b"derived", &S::sha256(&[]));
    let secret = extract::<S>(&derived, shared);
    wipe(&mut early);
    wipe(&mut derived);
    secret
}

/// The master secret, from the handshake secret.
pub fn master_secret<S: Suite>(handshake: &[u8; HASH]) -> [u8; HASH] {
    let mut derived = derive_secret::<S>(handshake, b"derived", &S::sha256(&[]));
    let secret = extract::<S>(&derived, &[0; HASH]);
    wipe(&mut derived);
    secret
}

/// A Finished message's verify_data (4.4.4): HMAC with the finished key
/// of `base` (the sender's handshake traffic secret) over the hash of the
/// transcript.
pub fn finished<S: Suite>(base: &[u8; HASH], transcript_hash: &[u8; HASH]) -> [u8; HASH] {
    let mut key = [0u8; HASH];
    expand_label::<S>(base, b"finished", &[], &mut key);
    let verify = S::hmac_sha256(&key, transcript_hash);
    wipe(&mut key);
    verify
}

/// One direction of records once they are protected: the cipher, the key
/// and nonce (and in TLS 1.3 the traffic secret they came from, kept for
/// KeyUpdate), and the next record's number.
pub struct Protection {
    cipher: Cipher,
    /// TLS 1.3's traffic secret; zeros in TLS 1.2, which has none.
    secret: [u8; HASH],
    key: [u8; 32],
    /// TLS 1.3's 12-byte IV (5.3); in TLS 1.2 GCM's 4-byte salt or
    /// ChaCha20-Poly1305's 12-byte IV, from the key block.
    iv: [u8; 12],
    sequence: u64,
    /// TLS 1.2's record format (tls12-1).
    tls12: bool,
}

impl Drop for Protection {
    fn drop(&mut self) {
        wipe(&mut self.secret);
        wipe(&mut self.key);
        wipe(&mut self.iv);
    }
}

/// Records protected with one key before its sender moves to a new one
/// (5.5: AES-GCM's limit is 2^24.5 full records; ChaCha20-Poly1305's far
/// above). A sender at this many sends KeyUpdate; in TLS 1.2, which has
/// none, it ends the connection (AES-GCM only).
pub const RECORDS_PER_KEY: u64 = 1 << 24;

impl Protection {
    /// The keys of traffic secret `secret`.
    pub fn new<S: Suite>(cipher: Cipher, secret: &[u8; HASH]) -> Protection {
        let mut protection = Protection { cipher, secret: *secret, key: [0; 32], iv: [0; 12], sequence: 0, tls12: false };
        expand_label::<S>(secret, b"key", &[], &mut protection.key[..cipher.key_length()]);
        expand_label::<S>(secret, b"iv", &[], &mut protection.iv);
        protection
    }

    /// TLS 1.2's protection (RFC 5246, 6.2.3.3) with a key and an IV from
    /// the key block (`tls12::KeyBlock`): `key` as long as the cipher's
    /// key, `iv` as its `iv_length12`. None if either is not.
    pub fn new12(cipher: Cipher, key: &[u8], iv: &[u8]) -> Option<Protection> {
        if key.len() != cipher.key_length() || iv.len() != cipher.iv_length12() {
            return None;
        }
        let mut protection = Protection { cipher, secret: [0; HASH], key: [0; 32], iv: [0; 12], sequence: 0, tls12: true };
        protection.key[..key.len()].copy_from_slice(key);
        protection.iv[..iv.len()].copy_from_slice(iv);
        Some(protection)
    }

    /// The next traffic secret (7.2), its keys, numbering from 0. TLS 1.3
    /// only: a TLS 1.2 connection never asks (it has no KeyUpdate).
    pub fn update<S: Suite>(&mut self) {
        debug_assert!(!self.tls12, "TLS 1.2 has no KeyUpdate");
        let mut next = [0u8; HASH];
        expand_label::<S>(&self.secret, b"traffic upd", &[], &mut next);
        *self = Protection::new::<S>(self.cipher, &next);
        wipe(&mut next);
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn cipher(&self) -> Cipher {
        self.cipher
    }

    /// For a test: as if this many records had been protected already.
    #[cfg(test)]
    pub fn skip_to(&mut self, sequence: u64) {
        self.sequence = sequence;
    }

    /// The nonce of the next record: TLS 1.3's (5.3) and TLS 1.2's
    /// ChaCha20-Poly1305 (RFC 7905, 2), the IV XOR the record's number;
    /// TLS 1.2's GCM (RFC 5288, 3), the salt then `explicit`. None at the
    /// last number (2^64 - 1), which may not be used: the connection must
    /// end - so no number, and no explicit nonce made from one, is ever
    /// used twice under a key.
    fn nonce(&self, explicit: Option<&[u8]>) -> Option<[u8; 12]> {
        if self.sequence == u64::MAX {
            return None;
        }
        let mut nonce = self.iv;
        if let Some(explicit) = explicit {
            nonce[4..].copy_from_slice(explicit);
            return Some(nonce);
        }
        for (byte, number) in nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()) {
            *byte ^= number;
        }
        Some(nonce)
    }

    /// A record of `kind` holding `content`, added to `out`: in TLS 1.3
    /// (5.2) its header, the encrypted inner plaintext (the content and
    /// its type, no padding) and the tag; in TLS 1.2 (RFC 5246, 6.2.3.3)
    /// its header with its own type, GCM's explicit nonce (the record's
    /// number), the encrypted content and the tag.
    pub fn seal<S: Suite>(&mut self, kind: u8, content: &[u8], out: &mut alloc::vec::Vec<u8>) -> Result<(), Alert> {
        if self.tls12 {
            return self.seal12::<S>(kind, content, out);
        }
        if content.len() + 1 > INNER_MAX {
            return Err(Alert::InternalError);
        }
        let nonce = self.nonce(None).ok_or(Alert::InternalError)?;
        let length = content.len() + 1 + TAG;
        let header = [crate::APPLICATION_DATA, 3, 3, (length >> 8) as u8, length as u8];
        let start = out.len();
        out.extend_from_slice(&header);
        out.extend_from_slice(content);
        out.push(kind);
        let inner = &mut out[start + 5..];
        let tag = self.cipher.seal::<S>(&self.key, &nonce, &header, inner)?;
        out.extend_from_slice(&tag);
        self.sequence += 1;
        Ok(())
    }

    /// TLS 1.2's additional data (RFC 5246, 6.2.3.3): the record's
    /// number, its type, the version and the plaintext's length.
    fn aad12(&self, kind: u8, length: usize) -> [u8; 13] {
        let mut aad = [0u8; 13];
        aad[..8].copy_from_slice(&self.sequence.to_be_bytes());
        aad[8] = kind;
        aad[9..11].copy_from_slice(&[3, 3]);
        aad[11..].copy_from_slice(&(length as u16).to_be_bytes());
        aad
    }

    fn seal12<S: Suite>(&mut self, kind: u8, content: &[u8], out: &mut alloc::vec::Vec<u8>) -> Result<(), Alert> {
        if content.len() > crate::RECORD_MAX {
            return Err(Alert::InternalError);
        }
        // GCM's explicit nonce is the record's number: it rises by one a
        // record and never wraps (`nonce` refuses the last).
        let explicit = self.sequence.to_be_bytes();
        let gcm = self.cipher.explicit12() > 0;
        let nonce = self.nonce(gcm.then_some(&explicit[..])).ok_or(Alert::InternalError)?;
        let aad = self.aad12(kind, content.len());
        let length = self.cipher.explicit12() + content.len() + TAG;
        let start = out.len();
        out.extend_from_slice(&[kind, 3, 3, (length >> 8) as u8, length as u8]);
        if gcm {
            out.extend_from_slice(&explicit);
        }
        let at = out.len();
        out.extend_from_slice(content);
        let tag = match self.cipher.seal::<S>(&self.key, &nonce, &aad, &mut out[at..]) {
            Ok(tag) => tag,
            Err(alert) => {
                out.truncate(start);
                return Err(alert);
            }
        };
        out.extend_from_slice(&tag);
        self.sequence += 1;
        Ok(())
    }

    /// A protected record's body opened, in place: the type of what it
    /// holds and the length of its content, now at the start of `body`.
    /// TLS 1.3 (5.2): the inner plaintext's type, BadRecordMac if it was
    /// not sealed with this key and number, UnexpectedMessage if it holds
    /// no type. TLS 1.2 (RFC 5246, 6.2.3.3): the header's type;
    /// BadRecordMac if too short for its nonce and tag or not sealed so,
    /// RecordOverflow if its content is longer than 2^14.
    pub fn open<S: Suite>(&mut self, header: &[u8; 5], body: &mut [u8]) -> Result<(u8, usize), Alert> {
        if self.tls12 {
            return self.open12::<S>(header, body);
        }
        if body.len() < 1 + TAG || body.len() > INNER_MAX + 255 {
            return Err(if body.len() < 1 + TAG { Alert::BadRecordMac } else { Alert::RecordOverflow });
        }
        let nonce = self.nonce(None).ok_or(Alert::InternalError)?;
        let (inner, tag) = body.split_at_mut(body.len() - TAG);
        let tag: &[u8; TAG] = (&*tag).try_into().map_err(|_| Alert::BadRecordMac)?;
        self.cipher.open::<S>(&self.key, &nonce, header, inner, tag)?;
        self.sequence += 1;
        // The type is the last byte that is not padding.
        let Some(end) = inner.iter().rposition(|&byte| byte != 0) else {
            return Err(Alert::UnexpectedMessage);
        };
        if end > INNER_MAX - 1 {
            return Err(Alert::RecordOverflow);
        }
        Ok((inner[end], end))
    }

    fn open12<S: Suite>(&mut self, header: &[u8; 5], body: &mut [u8]) -> Result<(u8, usize), Alert> {
        let explicit = self.cipher.explicit12();
        let Some(length) = body.len().checked_sub(explicit + TAG) else { return Err(Alert::BadRecordMac) };
        if length > crate::RECORD_MAX {
            return Err(Alert::RecordOverflow);
        }
        let nonce = self.nonce((explicit > 0).then(|| &body[..explicit])).ok_or(Alert::InternalError)?;
        let aad = self.aad12(header[0], length);
        let (sealed, tag) = body.split_at_mut(explicit + length);
        let tag: &[u8; TAG] = (&*tag).try_into().map_err(|_| Alert::BadRecordMac)?;
        self.cipher.open::<S>(&self.key, &nonce, &aad, &mut sealed[explicit..], tag)?;
        self.sequence += 1;
        body.copy_within(explicit..explicit + length, 0);
        Ok((header[0], length))
    }
}
