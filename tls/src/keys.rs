//! The key schedule (RFC 8446, section 7.1) and the keys that protect
//! records (7.2, 7.3, 5.2, 5.3), for the cipher suites with SHA-256:
//! TLS_AES_128_GCM_SHA256 and TLS_CHACHA20_POLY1305_SHA256.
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

/// The cipher suites offered and taken (B.4), in the order this side
/// prefers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    Aes128Gcm,
    ChaCha20Poly1305,
}

impl Cipher {
    pub const ALL: [Cipher; 2] = [Cipher::Aes128Gcm, Cipher::ChaCha20Poly1305];

    pub fn code(self) -> u16 {
        match self {
            Cipher::Aes128Gcm => 0x1301,
            Cipher::ChaCha20Poly1305 => 0x1303,
        }
    }

    pub fn from_code(code: u16) -> Option<Cipher> {
        Cipher::ALL.into_iter().find(|cipher| cipher.code() == code)
    }

    fn key_length(self) -> usize {
        match self {
            Cipher::Aes128Gcm => 16,
            Cipher::ChaCha20Poly1305 => 32,
        }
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
/// and nonce of the traffic secret now (kept, for KeyUpdate), and the
/// next record's number.
pub struct Protection {
    cipher: Cipher,
    secret: [u8; HASH],
    key: [u8; 32],
    iv: [u8; 12],
    sequence: u64,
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
/// above). A sender at this many sends KeyUpdate.
pub const RECORDS_PER_KEY: u64 = 1 << 24;

impl Protection {
    /// The keys of traffic secret `secret`.
    pub fn new<S: Suite>(cipher: Cipher, secret: &[u8; HASH]) -> Protection {
        let mut protection = Protection { cipher, secret: *secret, key: [0; 32], iv: [0; 12], sequence: 0 };
        expand_label::<S>(secret, b"key", &[], &mut protection.key[..cipher.key_length()]);
        expand_label::<S>(secret, b"iv", &[], &mut protection.iv);
        protection
    }

    /// The next traffic secret (7.2), its keys, numbering from 0.
    pub fn update<S: Suite>(&mut self) {
        let mut next = [0u8; HASH];
        expand_label::<S>(&self.secret, b"traffic upd", &[], &mut next);
        *self = Protection::new::<S>(self.cipher, &next);
        wipe(&mut next);
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    /// For a test: as if this many records had been protected already.
    #[cfg(test)]
    pub fn skip_to(&mut self, sequence: u64) {
        self.sequence = sequence;
    }

    /// The nonce of the next record (5.3). None at the last number
    /// (2^64 - 1), which may not be used: the connection must end.
    fn nonce(&self) -> Option<[u8; 12]> {
        if self.sequence == u64::MAX {
            return None;
        }
        let mut nonce = self.iv;
        for (byte, number) in nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()) {
            *byte ^= number;
        }
        Some(nonce)
    }

    /// A record of `kind` holding `content` (5.2): its header, the
    /// encrypted inner plaintext (the content and its type, no padding)
    /// and the tag, added to `out`.
    pub fn seal<S: Suite>(&mut self, kind: u8, content: &[u8], out: &mut alloc::vec::Vec<u8>) -> Result<(), Alert> {
        if content.len() + 1 > INNER_MAX {
            return Err(Alert::InternalError);
        }
        let nonce = self.nonce().ok_or(Alert::InternalError)?;
        let length = content.len() + 1 + TAG;
        let header = [crate::APPLICATION_DATA, 3, 3, (length >> 8) as u8, length as u8];
        let start = out.len();
        out.extend_from_slice(&header);
        out.extend_from_slice(content);
        out.push(kind);
        let inner = &mut out[start + 5..];
        let tag = match self.cipher {
            Cipher::Aes128Gcm => S::aes_gcm_seal(&self.key[..16], &nonce, &header, inner).map_err(|_| Alert::InternalError)?,
            Cipher::ChaCha20Poly1305 => S::chacha20poly1305_seal(&self.key, &nonce, &header, inner),
        };
        out.extend_from_slice(&tag);
        self.sequence += 1;
        Ok(())
    }

    /// A protected record's body opened (5.2), in place: the inner
    /// plaintext's type and the length of its content, at the start of
    /// `body`. BadRecordMac if it was not sealed with this key and
    /// number; UnexpectedMessage if it holds no type.
    pub fn open<S: Suite>(&mut self, header: &[u8; 5], body: &mut [u8]) -> Result<(u8, usize), Alert> {
        if body.len() < 1 + TAG || body.len() > INNER_MAX + 255 {
            return Err(if body.len() < 1 + TAG { Alert::BadRecordMac } else { Alert::RecordOverflow });
        }
        let nonce = self.nonce().ok_or(Alert::InternalError)?;
        let (inner, tag) = body.split_at_mut(body.len() - TAG);
        let tag: &[u8; TAG] = (&*tag).try_into().map_err(|_| Alert::BadRecordMac)?;
        let opened = match self.cipher {
            Cipher::Aes128Gcm => S::aes_gcm_open(&self.key[..16], &nonce, header, inner, tag),
            Cipher::ChaCha20Poly1305 => S::chacha20poly1305_open(&self.key, &nonce, header, inner, tag),
        };
        opened.map_err(|_| Alert::BadRecordMac)?;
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
}
