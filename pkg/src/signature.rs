//! Signatures, as every signed thing of TheTaaJ's has them
//! (docs/signatures.md): packages here (J98), programs and their
//! manifests (K106) and what the machine boots (K107) after.
//!
//! A signature block, appended to what it signs:
//!
//! ```text
//!   "TSIG"        4 bytes
//!   version       1 byte: 1
//!   algorithm     1 byte: 1, Ed25519 (RFC 8032)
//!   key id        32 bytes: SHA-256 of the 32-byte public key
//!   signature     64 bytes
//! ```
//!
//! What is signed is not the bytes themselves but a message naming what
//! they are: a context - ASCII, naming the kind of thing and the version
//! of its format, "TheTaaJ package 1" - a zero byte, and the SHA-256 of
//! the bytes. A signature on one kind of thing is then never good for
//! another, whatever their bytes.

use crypto::Suite;

pub const MAGIC: [u8; 4] = *b"TSIG";
pub const VERSION: u8 = 1;
pub const ED25519: u8 = 1;
/// A signature block's length.
pub const BLOCK: usize = 4 + 1 + 1 + 32 + 64;
/// The longest context.
pub const CONTEXT_MAX: usize = 64;

/// What can be wrong with a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No signature block at the end.
    Unsigned,
    /// A block of a version or algorithm not known here.
    Unknown,
    /// Signed with a key not among those trusted.
    UntrustedKey,
    /// The key is trusted and the signature does not check: the bytes
    /// were changed, or never signed by it.
    Forged,
}

/// A key's id: the SHA-256 of its public key.
pub fn key_id<S: Suite>(public: &[u8; 32]) -> [u8; 32] {
    S::sha256(public)
}

/// The message signed for `bytes` of kind `context`.
fn message<S: Suite>(context: &str, bytes: &[u8]) -> ([u8; CONTEXT_MAX + 1 + 32], usize) {
    message_for(context, &S::sha256(bytes))
}

/// The message signed for bytes whose SHA-256 is `digest`.
fn message_for(context: &str, digest: &[u8; 32]) -> ([u8; CONTEXT_MAX + 1 + 32], usize) {
    assert!(context.len() <= CONTEXT_MAX && context.is_ascii(), "a context of this crate's own");
    let mut message = [0u8; CONTEXT_MAX + 1 + 32];
    message[..context.len()].copy_from_slice(context.as_bytes());
    message[context.len() + 1..context.len() + 33].copy_from_slice(digest);
    (message, context.len() + 33)
}

/// The signature block for `bytes`, of kind `context`, made with `seed`
/// (an Ed25519 private key).
pub fn sign<S: Suite>(context: &str, bytes: &[u8], seed: &[u8; 32]) -> [u8; BLOCK] {
    let (message, length) = message::<S>(context, bytes);
    let public = S::ed25519_public(seed);
    let signature = S::ed25519_sign(seed, &message[..length]);
    let mut block = [0u8; BLOCK];
    block[..4].copy_from_slice(&MAGIC);
    block[4] = VERSION;
    block[5] = ED25519;
    block[6..38].copy_from_slice(&key_id::<S>(&public));
    block[38..].copy_from_slice(&signature);
    block
}

/// `signed` - bytes with a signature block at their end - checked: the
/// bytes it signs, and the trusted key that signed them.
pub fn verify<'a, S: Suite>(context: &str, signed: &'a [u8], trusted: &[[u8; 32]]) -> Result<(&'a [u8], [u8; 32]), Refused> {
    let at = signed.len().checked_sub(BLOCK).ok_or(Refused::Unsigned)?;
    let (bytes, block) = signed.split_at(at);
    let key = check_block::<S>(context, &S::sha256(bytes), block, trusted)?;
    Ok((bytes, key))
}

/// A signature `block` checked for bytes whose SHA-256 is `digest`
/// (worked out as they went by, J99: a package too big to hold): the
/// trusted key that signed them. `verify`'s checks, in its order.
pub fn check_block<S: Suite>(context: &str, digest: &[u8; 32], block: &[u8], trusted: &[[u8; 32]]) -> Result<[u8; 32], Refused> {
    if block.len() != BLOCK || block[..4] != MAGIC {
        return Err(Refused::Unsigned);
    }
    if block[4] != VERSION || block[5] != ED25519 {
        return Err(Refused::Unknown);
    }
    let id = &block[6..38];
    let key = trusted.iter().find(|key| key_id::<S>(key) == id).ok_or(Refused::UntrustedKey)?;
    let signature: &[u8; 64] = block[38..].try_into().map_err(|_| Refused::Unsigned)?;
    let (message, length) = message_for(context, digest);
    S::ed25519_verify(key, &message[..length], signature).map_err(|_| Refused::Forged)?;
    Ok(*key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crypto::Ours;

    #[test]
    fn signed_checked_and_refused() {
        let seed = [7u8; 32];
        let public = Ours::ed25519_public(&seed);
        let mut signed = b"some bytes".to_vec();
        signed.extend_from_slice(&sign::<Ours>("TheTaaJ test 1", &signed, &seed));
        assert_eq!(verify::<Ours>("TheTaaJ test 1", &signed, &[public]), Ok((&b"some bytes"[..], public)));
        // Another kind of thing, the same bytes: not good for it.
        assert_eq!(verify::<Ours>("TheTaaJ other 1", &signed, &[public]), Err(Refused::Forged));
        // A key not trusted; none at all.
        assert_eq!(verify::<Ours>("TheTaaJ test 1", &signed, &[Ours::ed25519_public(&[8; 32])]), Err(Refused::UntrustedKey));
        assert_eq!(verify::<Ours>("TheTaaJ test 1", &signed, &[]), Err(Refused::UntrustedKey));
        // Every byte changed in turn.
        for at in 0..signed.len() {
            let mut changed = signed.clone();
            changed[at] ^= 1;
            assert!(verify::<Ours>("TheTaaJ test 1", &changed, &[public]).is_err(), "byte {at}");
        }
        assert_eq!(verify::<Ours>("TheTaaJ test 1", b"short", &[public]), Err(Refused::Unsigned));
        let mut unknown = signed.clone();
        let at = unknown.len() - BLOCK + 5;
        unknown[at] = 2;
        assert_eq!(verify::<Ours>("TheTaaJ test 1", &unknown, &[public]), Err(Refused::Unknown));
    }
}
