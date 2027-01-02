//! Signatures, as every signed thing of TheTaaJ's has them
//! (docs/signatures.md): packages here (J98), programs and their
//! manifests (K106) and what the machine boots (K107) after.
//!
//! Two versions of the block, appended to what they sign. Version 1,
//! Ed25519 alone (J98):
//!
//! ```text
//!   "TSIG"        4 bytes
//!   version       1 byte: 1
//!   algorithm     1 byte: 1, Ed25519 (RFC 8032)
//!   key id        32 bytes: SHA-256 of the 32-byte public key
//!   signature     64 bytes
//! ```
//!
//! Version 2, hybrid (pkgsig-pq-1): Ed25519 and ML-DSA-65 (FIPS 204),
//! both over the same message, both required. The ML-DSA signature
//! comes first, so that the block's last 102 bytes are laid out as
//! version 1's and say which version the block is - a reader looks at
//! them first, and only then knows how long the block is:
//!
//! ```text
//!   ML-DSA-65     3309 bytes
//!   "TSIG"        4 bytes
//!   version       1 byte: 2
//!   algorithm     1 byte: 2, Ed25519 + ML-DSA-65
//!   key id        32 bytes: the hybrid key's (`PublicKey::id`)
//!   Ed25519       64 bytes
//! ```
//!
//! What is signed is not the bytes themselves but a message naming what
//! they are: a context - ASCII, naming the kind of thing and the version
//! of its format, "TheTaaJ package 1" - a zero byte, and the SHA-256 of
//! the bytes; in version 2, then the block's own first 38 bytes (magic,
//! version, algorithm, key id). A signature on one kind of thing is then
//! never good for another, whatever their bytes; and a version 2
//! signature's Ed25519 half is never good as a version 1 signature, so
//! stripping the ML-DSA half off cannot make one. ML-DSA's own context
//! string is the same context: it names the kind of thing signed.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crypto::mldsa;
use crypto::Suite;

pub const MAGIC: [u8; 4] = *b"TSIG";
/// The block versions: Ed25519 alone, and hybrid.
pub const VERSION: u8 = 1;
pub const VERSION_HYBRID: u8 = 2;
/// The algorithms, one to each version.
pub const ED25519: u8 = 1;
pub const ED25519_MLDSA65: u8 = 2;
/// A version 1 block's length, and every block's last bytes: what says
/// which version a block is.
pub const BLOCK: usize = 4 + 1 + 1 + 32 + 64;
/// A version 2 block's length.
pub const BLOCK_HYBRID: usize = mldsa::SIG + BLOCK;
/// The longest block.
pub const BLOCK_MAX: usize = BLOCK_HYBRID;
/// The longest context.
pub const CONTEXT_MAX: usize = 64;
/// A public key's bytes, as its file holds them: Ed25519's 32; or a
/// hybrid key's, Ed25519's then ML-DSA-65's.
pub const PUBLIC: usize = 32;
pub const PUBLIC_HYBRID: usize = 32 + mldsa::PK;
/// A private key's bytes, as its file holds them: an Ed25519 seed; or a
/// hybrid key's, the Ed25519 seed then ML-DSA-65's seed ξ.
pub const SEED: usize = 32;
pub const SEED_HYBRID: usize = 64;
/// What a hybrid key's id hashes before the key: so that no hybrid key
/// can have an Ed25519 key's id, nor the other way about.
const HYBRID_ID: &[u8] = b"TheTaaJ hybrid key 1\0";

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
    /// were changed, or never signed by it. In a hybrid block, either
    /// half.
    Forged,
    /// Signed with Ed25519 alone, and the policy requires hybrid.
    ClassicOnly,
    /// Signed with Ed25519 alone by the Ed25519 half of a key trusted as
    /// hybrid: the key says both are needed, whatever the policy.
    Downgraded,
}

/// Which signatures are taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Policy {
    /// Hybrid, and Ed25519 alone by a key trusted as Ed25519 alone: what
    /// every signature made before pkgsig-pq-1 is.
    #[default]
    AcceptClassic,
    /// Hybrid only.
    RequireHybrid,
}

/// A hybrid key's public halves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HybridPublic {
    pub ed25519: [u8; 32],
    pub mldsa: [u8; mldsa::PK],
}

/// A public key that signatures are checked with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublicKey {
    Ed25519([u8; 32]),
    Hybrid(Box<HybridPublic>),
}

impl PublicKey {
    /// A key from its file's bytes: PUBLIC of them for Ed25519, or
    /// PUBLIC_HYBRID for a hybrid key. None for any other length.
    pub fn from_bytes(bytes: &[u8]) -> Option<PublicKey> {
        match bytes.len() {
            PUBLIC => Some(PublicKey::Ed25519(bytes.try_into().ok()?)),
            PUBLIC_HYBRID => Some(PublicKey::Hybrid(Box::new(HybridPublic { ed25519: bytes[..32].try_into().ok()?, mldsa: bytes[32..].try_into().ok()? }))),
            _ => None,
        }
    }

    /// Its file's bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            PublicKey::Ed25519(key) => key.to_vec(),
            PublicKey::Hybrid(key) => [&key.ed25519[..], &key.mldsa[..]].concat(),
        }
    }

    /// Its id: the SHA-256 of an Ed25519 key (as since J98); the SHA-256
    /// of HYBRID_ID and both halves of a hybrid key - one id over both,
    /// never an Ed25519 key's.
    pub fn id<S: Suite>(&self) -> [u8; 32] {
        match self {
            PublicKey::Ed25519(key) => S::sha256(key),
            PublicKey::Hybrid(key) => {
                let mut bytes = Vec::with_capacity(HYBRID_ID.len() + PUBLIC_HYBRID);
                bytes.extend_from_slice(HYBRID_ID);
                bytes.extend_from_slice(&key.ed25519);
                bytes.extend_from_slice(&key.mldsa);
                S::sha256(&bytes)
            }
        }
    }

    pub fn is_hybrid(&self) -> bool {
        matches!(self, PublicKey::Hybrid(_))
    }
}

/// A key that signs: Ed25519's seed, or both halves of a hybrid key.
/// Its secrets are wiped when it goes.
pub enum Signer {
    Ed25519 { seed: [u8; 32] },
    Hybrid { seed: [u8; 32], mldsa: mldsa::SigningKey, public: Box<HybridPublic> },
}

impl Signer {
    /// A key from its file's bytes: SEED of them for Ed25519, SEED_HYBRID
    /// for a hybrid key (ML-DSA-65's key made from its seed ξ). None for
    /// any other length.
    pub fn from_seed<S: Suite>(bytes: &[u8]) -> Option<Signer> {
        match bytes.len() {
            SEED => Some(Signer::Ed25519 { seed: bytes.try_into().ok()? }),
            SEED_HYBRID => {
                let seed: [u8; 32] = bytes[..32].try_into().ok()?;
                let mut xi: [u8; 32] = bytes[32..].try_into().ok()?;
                let (mldsa, mldsa_public) = S::mldsa65_keypair(&xi);
                crypto::ct::wipe(&mut xi);
                let public = Box::new(HybridPublic { ed25519: S::ed25519_public(&seed), mldsa: mldsa_public });
                Some(Signer::Hybrid { seed, mldsa, public })
            }
            _ => None,
        }
    }

    pub fn public<S: Suite>(&self) -> PublicKey {
        match self {
            Signer::Ed25519 { seed } => PublicKey::Ed25519(S::ed25519_public(seed)),
            Signer::Hybrid { public, .. } => PublicKey::Hybrid(public.clone()),
        }
    }
}

impl Drop for Signer {
    fn drop(&mut self) {
        match self {
            Signer::Ed25519 { seed } | Signer::Hybrid { seed, .. } => crypto::ct::wipe(seed),
        }
    }
}

/// The message signed for bytes whose SHA-256 is `digest`, of kind
/// `context`; for a version 2 block, `header` - its first 38 bytes -
/// after.
fn message(context: &str, digest: &[u8; 32], header: Option<&[u8]>) -> Vec<u8> {
    assert!(context.len() <= CONTEXT_MAX && context.is_ascii(), "a context of this crate's own");
    let mut message = Vec::with_capacity(context.len() + 1 + 32 + 38);
    message.extend_from_slice(context.as_bytes());
    message.push(0);
    message.extend_from_slice(digest);
    message.extend_from_slice(header.unwrap_or(&[]));
    message
}

/// The signature block for `bytes`, of kind `context`, made with `key`:
/// version 1 for an Ed25519 key, version 2 for a hybrid one. `random` is
/// ML-DSA's rnd (FIPS 204's hedged signing; zeros for the deterministic
/// one); an Ed25519 key does not use it.
pub fn sign<S: Suite>(context: &str, bytes: &[u8], key: &Signer, random: &[u8; 32]) -> Vec<u8> {
    sign_digest::<S>(context, &S::sha256(bytes), key, random)
}

/// Whether `context` may be one: 1 to CONTEXT_MAX bytes of printable
/// ASCII. For contexts not this crate's own - the keyring's, asked by a
/// program (keyring-pq-1) - to be checked before `sign_digest`.
pub fn valid_context(context: &str) -> bool {
    (1..=CONTEXT_MAX).contains(&context.len()) && context.bytes().all(|byte| (0x20..0x7f).contains(&byte))
}

/// `sign`, for bytes whose SHA-256 is `digest`: the same block, by the
/// same rules. The keyring signs this way, given the digest and never
/// the bytes (keyring-pq-1).
pub fn sign_digest<S: Suite>(context: &str, digest: &[u8; 32], key: &Signer, random: &[u8; 32]) -> Vec<u8> {
    let digest = *digest;
    let id = key.public::<S>().id::<S>();
    let mut tail = [0u8; BLOCK];
    tail[..4].copy_from_slice(&MAGIC);
    tail[6..38].copy_from_slice(&id);
    match key {
        Signer::Ed25519 { seed } => {
            tail[4] = VERSION;
            tail[5] = ED25519;
            tail[38..].copy_from_slice(&S::ed25519_sign(seed, &message(context, &digest, None)));
            tail.to_vec()
        }
        Signer::Hybrid { seed, mldsa, .. } => {
            tail[4] = VERSION_HYBRID;
            tail[5] = ED25519_MLDSA65;
            let message = message(context, &digest, Some(&tail[..38]));
            tail[38..].copy_from_slice(&S::ed25519_sign(seed, &message));
            // A context is at most CONTEXT_MAX (64) bytes and ML-DSA
            // takes 255, so this signs; were it ever refused, the zeros
            // would make a block that never checks.
            let signature = S::mldsa65_sign(mldsa, &message, context.as_bytes(), random).unwrap_or([0; mldsa::SIG]);
            [&signature[..], &tail[..]].concat()
        }
    }
}

/// How long the block is whose last BLOCK bytes are `tail`.
pub fn block_length(tail: &[u8]) -> Result<usize, Refused> {
    if tail.len() != BLOCK || tail[..4] != MAGIC {
        return Err(Refused::Unsigned);
    }
    match (tail[4], tail[5]) {
        (VERSION, ED25519) => Ok(BLOCK),
        (VERSION_HYBRID, ED25519_MLDSA65) => Ok(BLOCK_HYBRID),
        _ => Err(Refused::Unknown),
    }
}

/// The key id a signature block's last BLOCK bytes claim, unchecked
/// (publishers-1): for telling whose a package says it is - a
/// publisher's or the system's - where nothing is trusted by it. None if
/// `tail` is no block's end.
pub fn claimed_id(tail: &[u8]) -> Option<[u8; 32]> {
    if tail.len() != BLOCK {
        return None;
    }
    block_length(tail).ok()?;
    tail[6..38].try_into().ok()
}

/// The length of the bytes signed, in `length` bytes whose last BLOCK
/// are `tail`: where the signature block starts.
pub fn signed_length(length: u64, tail: &[u8]) -> Result<u64, Refused> {
    length.checked_sub(block_length(tail)? as u64).ok_or(Refused::Unsigned)
}

/// `signed` - bytes with a signature block at their end - checked: the
/// bytes it signs, and the trusted key that signed them.
pub fn verify<'a, S: Suite>(context: &str, signed: &'a [u8], trusted: &[PublicKey], policy: Policy) -> Result<(&'a [u8], PublicKey), Refused> {
    let tail = signed.len().checked_sub(BLOCK).map(|at| &signed[at..]).ok_or(Refused::Unsigned)?;
    let at = signed_length(signed.len() as u64, tail)? as usize;
    let (bytes, block) = signed.split_at(at);
    let key = check_block::<S>(context, &S::sha256(bytes), block, trusted, policy)?;
    Ok((bytes, key))
}

/// A signature `block` checked for bytes whose SHA-256 is `digest`
/// (worked out as they went by, J99: a package too big to hold): the
/// trusted key that signed them. In this order: the block's form and
/// version; the policy; the key, among those trusted and of the block's
/// kind; the signature - both halves of a hybrid one.
pub fn check_block<S: Suite>(context: &str, digest: &[u8; 32], block: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<PublicKey, Refused> {
    let tail = block.len().checked_sub(BLOCK).map(|at| &block[at..]).ok_or(Refused::Unsigned)?;
    if block_length(tail)? != block.len() {
        return Err(Refused::Unsigned);
    }
    let id = &tail[6..38];
    let ed25519: &[u8; 64] = tail[38..].try_into().map_err(|_| Refused::Unsigned)?;
    if tail[4] == VERSION {
        if policy == Policy::RequireHybrid {
            return Err(Refused::ClassicOnly);
        }
        let key = trusted
            .iter()
            .find_map(|key| match key {
                PublicKey::Ed25519(public) if key.id::<S>() == id => Some(public),
                _ => None,
            })
            .ok_or(Refused::UntrustedKey)?;
        // The Ed25519 half of a hybrid key, trusted on its own too: the
        // hybrid key says both halves are needed.
        if trusted.iter().any(|other| matches!(other, PublicKey::Hybrid(hybrid) if hybrid.ed25519 == *key)) {
            return Err(Refused::Downgraded);
        }
        S::ed25519_verify(key, &message(context, digest, None), ed25519).map_err(|_| Refused::Forged)?;
        return Ok(PublicKey::Ed25519(*key));
    }
    let key = trusted
        .iter()
        .find_map(|key| match key {
            PublicKey::Hybrid(public) if key.id::<S>() == id => Some(public),
            _ => None,
        })
        .ok_or(Refused::UntrustedKey)?;
    let message = message(context, digest, Some(&tail[..38]));
    let mldsa: &[u8; mldsa::SIG] = block[..mldsa::SIG].try_into().map_err(|_| Refused::Unsigned)?;
    // Both: neither half is enough alone. Ed25519's first, as it costs
    // less; ML-DSA's is checked only if it passes - which refuses the
    // same blocks, and nothing here is secret to keep the time of.
    S::ed25519_verify(&key.ed25519, &message, ed25519).map_err(|_| Refused::Forged)?;
    S::mldsa65_verify(&key.mldsa, &message, context.as_bytes(), mldsa).map_err(|_| Refused::Forged)?;
    Ok(PublicKey::Hybrid(key.clone()))
}

#[cfg(test)]
mod tests;
