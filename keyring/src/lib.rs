//! TheTaaJ's keys (K182): what the key service, `keyd`, keeps and does.
//!
//! A program is never given a key. It is given a channel to one, and asks
//! keyd to use it: to seal and open data, to sign, to derive another key.
//! This crate is all of keyd but its channels - the formats, the
//! constructions and the rules - so that the host tests can reach every
//! line of it.
//!
//! **Kinds.** A key is secret bytes and what they are for:
//! - `Seal`: 32 bytes, for sealing and opening (authenticated encryption,
//!   below);
//! - `Sign`: an Ed25519 seed, 32 bytes - signing, and its public key;
//! - `SignHybrid` (keyring-pq-1): 64 bytes, an Ed25519 seed and ML-DSA-65's
//!   seed ξ, as a hybrid package key's file holds them
//!   (`docs/signatures.md`). It signs only signature blocks, by the same
//!   rules as packages: both halves over the same message (`sign_block`);
//! - `SignP256` (ecdsa-keyd-1): an ECDSA private key on P-256, the scalar
//!   d itself (32 bytes, big-endian, 1 to n - 1) - what a TLS server's
//!   key file or an SSH `ecdsa-sha2-nistp256` key holds, so that one can
//!   be imported as it is. It signs SHA-256 of a message (RFC 6979's
//!   deterministic nonce, constant time: `crypto::ecdsa`), and its public
//!   key is SEC 1's uncompressed point, 65 bytes. A new one is random
//!   bytes drawn again until they are in range; a derived one is 48 bytes
//!   of HKDF's output c, mapped to (c mod (n - 1)) + 1 - FIPS 186-5's
//!   A.2.1, a bias below 2^-64 (`Scalar::from_wide_nonzero`);
//! - `Derive`: 32 bytes, only for deriving other keys from (HKDF-SHA256),
//!   the same ones each time for the same context: a disk's key from the
//!   machine's, say (K109), with nothing more kept.
//!
//! **Signature blocks.** A signing key of either kind makes a block of
//! `docs/signatures.md` for a context and a digest it is given: version 1
//! for a `Sign` key, version 2 for a `SignHybrid` one, made by
//! `pkg::signature` itself, so that `pkg` checks it as it checks a
//! package's.
//!
//! **Sealing.** Each seal draws 24 random bytes, `nonce`; the key for this
//! one message is HKDF-SHA256 keyed by the key (its salt, so HMAC's key)
//! over `nonce` (its input), with SEAL_INFO; and the message is
//! ChaCha20-Poly1305 under it, with
//! a nonce of zeros - each message's key is used once. The sealed form is
//! `nonce || ciphertext || tag`. A random 12-byte nonce under one key
//! would be safe for 2^32 messages, counted across restarts, which keyd
//! could not count for a key derived again after a boot; 24 bytes need no
//! count (the same reasoning as XChaCha20's).
//!
//! **Kept keys.** A key may be kept, by name, in a ring's directory: its
//! secret sealed under the ring's *master key*, which nothing keeps but
//! keyd's memory while the ring is unlocked. A key's name is in what its
//! seal covers: a key file renamed does not open.
//!
//! **Rings.** The system's ring is in `/var/keys`; each user's (users-4,
//! K108) in `/var/keys/users/NUMBER`, unlocked by their password at the
//! log-in. A ring's own file says how its master key is had:
//! - version 1 (the first rings): the master key *is* Argon2id over the
//!   passphrase, and the file holds a check sealed under it, so that a
//!   wrong passphrase is told as wrong and not taken as a new one;
//! - version 2 (every ring made since users-4): the master key is random,
//!   and the file holds it sealed under Argon2id's key for the passphrase
//!   (`wrapped`), bound to the ring's directory. A new passphrase is one
//!   write of that small file (`Ring::rewrap`), every kept key left as it
//!   is - a password changed must not need 200 files written again, cut
//!   anywhere between. Rewrapping a version 1 ring makes it a version 3
//!   one with the same master key;
//! - version 3 (j102-kernel-1, second review): version 2's, and a check
//!   sealed under the master key itself (`MASTER_CHECK_TEXT`), so that a
//!   master key had another way - the TPM's copy - can be told as this
//!   ring's or not without a kept key to open. A version 2 ring becomes a
//!   version 3 one at its next unlock by the passphrase. After the check,
//!   in the clear (third review), the TPM epoch counter's value at keyd's
//!   last seal (0: none) - bound into the check's additional data, so it
//!   is read before the unlock and believed only once the check opens.
//!
//! **Secrets are wiped**: every `Secret` when it is dropped, every key
//! made for one message, and the passphrase's buffer by keyd.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use crypto::argon2::Params;
use crypto::Suite;
use pkg::signature::{self as tsig, Signer};

/// The longest name a kept key may have.
pub const NAME_MAX: usize = 64;
/// The most bytes sealed in one request: what fits in one message with
/// its request's header, and its sealed form in the answer.
pub const DATA_MAX: usize = 16 * 1024 - 128;
/// What a seal adds: the nonce and the tag.
pub const SEALED_EXTRA: usize = NONCE + TAG;
/// The most additional data (bound to a seal, not in it).
pub const AAD_MAX: usize = 255;
/// The longest context a key is derived for.
pub const CONTEXT_MAX: usize = 255;
/// The most secret bytes a key has: a `SignHybrid` key's.
pub const SECRET_MAX: usize = 64;
/// A signature block's digest: SHA-256's.
pub const DIGEST: usize = 32;
/// The longest passphrase taken.
pub const PASSPHRASE_MAX: usize = 256;
/// The most kept keys: their names, a line each, must fit one answer
/// (List), and a disk is not to be filled with them.
pub const KEPT_MAX: usize = 200;

const NONCE: usize = 24;
const TAG: usize = 16;
const SALT: usize = 16;

/// What the per-message key is made for (HKDF's info).
const SEAL_INFO: &[u8] = b"TheTaaJ keyring seal 1";
/// What a derived key is made with (HKDF's salt).
const DERIVE_SALT: &[u8] = b"TheTaaJ keyring derive 1";
/// The hibernation image key's label, and its salt's length - the
/// image's header holds the salt (devices::hibernate, version 3).
pub const HIBERNATE_LABEL: &[u8] = b"taaj hibernate v1";
pub const HIBERNATE_SALT: usize = 16;
/// What a user's TaajFS key is derived for (K184, k184-2): this, then the
/// volume's 16-byte id, as HKDF's info after the kind (derive) - another
/// kind than the hibernate key's (seal), so the two can never be one.
pub const VOLUME_LABEL: &[u8] = b"TaajFS user key";
/// What a volume's wrapping key is derived for (K184, k184-rest-2): this,
/// then the volume's 16-byte id, after the kind (seal) - a `keyd-volume`
/// slot's key, from the system ring. Seal, as the hibernate key is: the
/// two infos differ in their first byte after the kind ('T', 't'), and
/// are the same length, so neither can be the other.
pub const VOLUME_WRAP_LABEL: &[u8] = b"TaajFS volume key";
/// A TaajFS volume id's length.
pub const VOLUME_ID: usize = 16;
/// What the ring's check seals, and what it is bound to.
const CHECK_TEXT: &[u8] = b"TheTaaJ keyring 1";
const CHECK_AAD: &[u8] = b"TheTaaJ keyring check";
/// What a kept key's seal is bound to, before its kind and name.
const KEY_AAD: &[u8] = b"TheTaaJ keyring key";
/// A version 3 ring's check (j102-kernel-1, second review): this text
/// sealed under the master key, bound to MASTER_CHECK_AAD and the ring's
/// directory - the master key's one other use beside sealing kept keys,
/// whose additional data always starts with KEY_AAD.
const MASTER_CHECK_TEXT: &[u8] = b"TheTaaJ keyring 3";
const MASTER_CHECK_AAD: &[u8] = b"TheTaaJ keyring master check 3";

/// What a version 2 ring's wrapped master key is bound to, before the
/// ring's directory; and what Argon2id's key for it is made for.
const WRAP_AAD: &[u8] = b"TheTaaJ keyring master 2";
const WRAP_INFO: &[u8] = b"TheTaaJ keyring wrap 2";

const RING_MAGIC: &[u8; 8] = b"TAAJRING";
const KEY_MAGIC: &[u8; 8] = b"TAAJKEY1";

/// The system ring's file and the directory its keys are in, under the
/// file service's root.
pub const DIRECTORY: &str = "var/keys";
pub const RING_FILE: &str = "var/keys/ring";
/// Where users' rings are: one directory each, named by their number.
pub const USERS_DIRECTORY: &str = "var/keys/users";
/// A ring's file in its directory.
const RING_NAME: &str = "ring";

/// Argon2id's parameters for a new ring: 3 passes over 8 MiB, one lane.
/// Kept in the ring's file, so a ring made later with more is read the
/// same way. 8 MiB, not RFC 9106's 2 GiB: keyd runs on machines of 512
/// MiB, emulated; it is what the ring's own file says that counts.
pub const NEW_PARAMS: Params = Params { passes: 3, memory: 8 * 1024, lanes: 1 };
/// The most memory a ring's file may ask for (KiB), and the most passes:
/// a damaged or hostile file must not make keyd ask for more than a
/// small machine has, nor work longer than init's watchdog waits (keyd
/// answers nothing while Argon2id runs) - four times a new ring's.
pub const MEMORY_MAX: u32 = 32 * 1024;
pub const PASSES_MAX: u32 = 12;

/// What a key is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Seal = 1,
    Sign = 2,
    Derive = 3,
    SignHybrid = 4,
    SignP256 = 5,
}

impl Kind {
    pub fn from_u8(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Seal),
            2 => Some(Kind::Sign),
            3 => Some(Kind::Derive),
            4 => Some(Kind::SignHybrid),
            5 => Some(Kind::SignP256),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Seal => "seal",
            Kind::Sign => "sign",
            Kind::Derive => "derive",
            Kind::SignHybrid => "sign-hybrid",
            Kind::SignP256 => "sign-p256",
        }
    }

    /// How many secret bytes a key of this kind has.
    pub fn secret_length(self) -> usize {
        match self {
            Kind::SignHybrid => SECRET_MAX,
            Kind::Seal | Kind::Sign | Kind::Derive | Kind::SignP256 => 32,
        }
    }
}

/// Why something was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data was changed, or not sealed with this key; or the wrong
    /// passphrase.
    Forged,
    /// Not something this kind of key does.
    WrongKind,
    /// Too long, or too short to be what it says.
    Length,
    /// Not a name a key may have.
    BadName,
    /// A file that is not what it should be.
    Damaged,
    /// No such kept key.
    NoSuch,
    /// A kept key by that name already.
    Exists,
    /// The ring is locked: no kept key until it is unlocked.
    Locked,
    /// The disk refused (full, or not there).
    Storage,
    /// No random bytes.
    Random,
    /// As many kept keys as there may be.
    Full,
}

impl Error {
    pub fn describe(self) -> &'static str {
        match self {
            Error::Forged => "not sealed with this key, or changed since",
            Error::WrongKind => "not something this kind of key does",
            Error::Length => "too long, or too short",
            Error::BadName => "not a name a key may have (1 to 64 of a-z 0-9 . _ -, not starting with a dot)",
            Error::Damaged => "a file in /var/keys is damaged",
            Error::NoSuch => "no key by that name",
            Error::Exists => "a key by that name already",
            Error::Locked => "the keyring is locked",
            Error::Storage => "the disk refused",
            Error::Random => "no random bytes",
            Error::Full => "as many kept keys as there may be",
        }
    }
}

/// A key's secret bytes - 32, or a `SignHybrid` key's 64 - wiped when
/// dropped.
pub struct Secret {
    bytes: [u8; SECRET_MAX],
    length: usize,
}

impl Secret {
    pub fn new(bytes: [u8; 32]) -> Secret {
        Secret::of(&bytes).expect("32 bytes")
    }

    /// From 32 or 64 bytes: None for other lengths.
    pub fn of(bytes: &[u8]) -> Option<Secret> {
        if bytes.len() != 32 && bytes.len() != SECRET_MAX {
            return None;
        }
        let mut secret = Secret { bytes: [0; SECRET_MAX], length: bytes.len() };
        secret.bytes[..bytes.len()].copy_from_slice(bytes);
        Some(secret)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// The first 32 bytes: all of a 32-byte key; a `SignHybrid` key's
    /// Ed25519 seed.
    fn first(&self) -> &[u8; 32] {
        self.bytes[..32].try_into().expect("32 bytes")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.bytes);
    }
}

impl core::fmt::Debug for Secret {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Where random bytes come from: `taaj::random` in keyd, a seeded
/// generator in the tests.
pub trait Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error>;
}

/// Where the rings' files are: the file service in keyd, a map in the
/// tests. Paths are under the root (`var/keys/...`).
pub trait Storage {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, Error>;
    /// The whole file, replaced.
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error>;
    /// Gone; Ok if it was not there.
    fn remove(&mut self, path: &str) -> Result<(), Error>;
    /// The file `from` named `to` instead, replacing what `to` named, in
    /// one step - either name's file whole at a crash (third review: the
    /// TPM's staged copies). NO_SUCH if `from` is not there.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error>;
    /// The names of the files (not directories) in `directory`.
    fn list(&mut self, directory: &str) -> Result<Vec<String>, Error>;
    fn make_directory(&mut self, path: &str) -> Result<(), Error>;
}

/// A new secret for a key of `kind`, from `random`: as long as its kind
/// says (keyring-pq-1 - there is no kindless one, whose 32 bytes a
/// SignHybrid key would have been made with).
pub fn make_for(kind: Kind, random: &mut dyn Random) -> Result<Secret, Error> {
    let mut secret = Secret { bytes: [0; SECRET_MAX], length: kind.secret_length() };
    random.fill(&mut secret.bytes[..secret.length])?;
    // A P-256 key is drawn again until it is in 1 to n - 1 (FIPS 186-5,
    // A.2.2): 32 random bytes are not, about once in 2^32. Checked by
    // mask; only drawing again shows. A generator that never gives one in
    // range is a broken one: refused, not looped on for ever.
    let mut draws = 1;
    while kind == Kind::SignP256 && !p256_in_range(&secret) {
        if draws == P256_DRAWS {
            return Err(Error::Random);
        }
        random.fill(&mut secret.bytes[..32])?;
        draws += 1;
    }
    Ok(secret)
}

/// How many draws a new P-256 key may take: each is refused about once
/// in 2^32, so 8 refused in a row is a generator that is not random.
const P256_DRAWS: usize = 8;

/// Whether a `SignP256` key's 32 bytes are a private key: 1 to n - 1.
/// In constant time (`Scalar::from_bytes_checked`): a key's range is
/// asked of every new, imported and opened key.
fn p256_in_range(secret: &Secret) -> bool {
    let (mut scalar, valid) = crypto::p256::Scalar::from_bytes_checked(secret.first());
    scalar.wipe();
    core::hint::black_box(valid) == u64::MAX
}

/// Whether `secret` is a key of `kind`: its length, and for `SignP256`
/// its range.
fn fits(kind: Kind, secret: &Secret) -> bool {
    secret.length == kind.secret_length() && (kind != Kind::SignP256 || p256_in_range(secret))
}

/// The key one message is sealed with (see the crate's comment).
fn message_key<S: Suite>(key: &Secret, nonce: &[u8]) -> Secret {
    let mut once = Secret { bytes: [0; SECRET_MAX], length: 32 };
    // HKDF-Extract is HMAC with the salt as its key: the secret there,
    // the public nonce as the message - a PRF keyed by the secret.
    S::hkdf_sha256(key.bytes(), nonce, SEAL_INFO, &mut once.bytes[..32]).expect("32 bytes is in range");
    once
}

/// `data` sealed under `key`, bound to `aad`: `nonce || ciphertext || tag`.
pub fn seal<S: Suite>(key: &Secret, aad: &[u8], data: &[u8], random: &mut dyn Random) -> Result<Vec<u8>, Error> {
    if data.len() > DATA_MAX || aad.len() > AAD_MAX {
        return Err(Error::Length);
    }
    let mut nonce = [0u8; NONCE];
    random.fill(&mut nonce)?;
    Ok(seal_with::<S>(key, aad, data, &nonce))
}

fn seal_with<S: Suite>(key: &Secret, aad: &[u8], data: &[u8], nonce: &[u8; NONCE]) -> Vec<u8> {
    let once = message_key::<S>(key, nonce);
    let mut out = Vec::with_capacity(NONCE + data.len() + TAG);
    out.extend_from_slice(nonce);
    out.extend_from_slice(data);
    let tag = S::chacha20poly1305_seal(once.first(), &[0u8; 12], aad, &mut out[NONCE..]);
    out.extend_from_slice(&tag);
    out
}

/// What `seal` made, opened: the data, or Forged (nothing of it given).
pub fn open<S: Suite>(key: &Secret, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, Error> {
    if sealed.len() < SEALED_EXTRA || sealed.len() > DATA_MAX + SEALED_EXTRA || aad.len() > AAD_MAX {
        return Err(Error::Length);
    }
    let (nonce, rest) = sealed.split_at(NONCE);
    let (body, tag) = rest.split_at(rest.len() - TAG);
    let once = message_key::<S>(key, nonce);
    let mut data = body.to_vec();
    let tag: &[u8; TAG] = tag.try_into().expect("16 bytes");
    if S::chacha20poly1305_open(once.first(), &[0u8; 12], aad, &mut data, tag).is_err() {
        crypto::ct::wipe(&mut data);
        return Err(Error::Forged);
    }
    Ok(data)
}

/// The key of `kind` derived from `key` for `context`: the same each time.
/// The kind is part of what it is derived for, so the same context gives
/// a sealing key and a signing key that have nothing in common. A
/// `SignHybrid` key is 64 bytes of HKDF's output, both its seeds.
pub fn derive<S: Suite>(key: &Secret, kind: Kind, context: &[u8]) -> Result<Secret, Error> {
    let mut derived = Secret { bytes: [0; SECRET_MAX], length: kind.secret_length() };
    derive_into::<S>(key, kind, context, &mut derived)?;
    Ok(derived)
}

/// `derive`, into `out` where it lies (its bytes wiped first, its length
/// the kind's).
fn derive_into<S: Suite>(key: &Secret, kind: Kind, context: &[u8], out: &mut Secret) -> Result<(), Error> {
    if context.len() > CONTEXT_MAX {
        return Err(Error::Length);
    }
    let mut info = Vec::with_capacity(1 + context.len());
    info.push(kind as u8);
    info.extend_from_slice(context);
    crypto::ct::wipe(&mut out.bytes);
    out.length = kind.secret_length();
    if kind == Kind::SignP256 {
        // FIPS 186-5's A.2.1: 48 bytes c (n's 256 bits and 64 more), and
        // the key (c mod (n - 1)) + 1, by mask - no second try, so the
        // same key each time and no time that depends on it, and a bias
        // below 2^-64. Fixed once and for all: a derived key is the same
        // at every boot, so another map would be another key.
        S::hkdf_sha256(DERIVE_SALT, key.bytes(), &info, &mut out.bytes[..P256_WIDE]).expect("48 bytes is in range");
        let wide: &[u8; P256_WIDE] = out.bytes[..P256_WIDE].try_into().expect("48 bytes");
        let mut scalar = crypto::p256::Scalar::from_wide_nonzero(wide);
        let mut bytes = scalar.to_bytes();
        crypto::ct::wipe(&mut out.bytes);
        out.bytes[..32].copy_from_slice(&bytes);
        crypto::ct::wipe(&mut bytes);
        scalar.wipe();
        return Ok(());
    }
    S::hkdf_sha256(DERIVE_SALT, key.bytes(), &info, &mut out.bytes[..out.length]).expect("64 bytes is in range");
    Ok(())
}

/// An Ed25519 signature of `message` by the seed `key` (a `Sign` key's).
pub fn sign<S: Suite>(key: &Secret, message: &[u8]) -> [u8; 64] {
    S::ed25519_sign(key.first(), message)
}

/// The public half of the Ed25519 seed `key` (a `Sign` key's).
pub fn public<S: Suite>(key: &Secret) -> [u8; 32] {
    S::ed25519_public(key.first())
}

/// How many bytes of HKDF's output a derived `SignP256` key is made from
/// (FIPS 186-5, A.2.1: n's 256 bits and 64 more).
const P256_WIDE: usize = 48;

/// The length of a `SignP256` key's public key: SEC 1's uncompressed
/// point, 0x04 then x and y.
pub const P256_PUBLIC: usize = 65;

/// An ECDSA signature on P-256 of SHA-256(`message`) by the `SignP256`
/// key `key`: r || s, 32 bytes each, as computed (s not made low: TLS and
/// SSH take either, and RFC 6979's own examples are compared byte for
/// byte). RFC 6979's nonce, so the same key and message give the same
/// signature, and no random number can weaken it. The caller encodes it
/// as its protocol wants (`crypto::ecdsa::encode_der` for TLS and X.509,
/// two mpints for SSH). WrongKind for another kind of key.
pub fn sign_p256<S: Suite>(key: &Secret, kind: Kind, message: &[u8]) -> Result<[u8; 64], Error> {
    if kind != Kind::SignP256 {
        return Err(Error::WrongKind);
    }
    if !fits(kind, key) {
        return Err(Error::Length);
    }
    let hashed = S::sha256(message);
    S::ecdsa_p256_sign(key.first(), &hashed, crypto::rsa::Digest::Sha256).map_err(|_| Error::Length)
}

/// A `SignP256` key's public key: 0x04 || x || y. By
/// `crypto::ecdsa::public_p256` (the constant-time ladder), which wipes
/// its copy of d - not `Suite::p256_mul`, whose scalar copy is left
/// unwiped in both suites (ecdsa-keyd-1's review). Ours whichever suite
/// signs: a public key is the same either way, and the tests compare it
/// with RFC 6979's and with the audited suite's signatures checked.
fn p256_public(key: &Secret) -> Result<Vec<u8>, Error> {
    if !fits(Kind::SignP256, key) {
        return Err(Error::Length);
    }
    let point = crypto::ecdsa::public_p256(key.first()).map_err(|_| Error::Length)?;
    let mut public = Vec::with_capacity(P256_PUBLIC);
    public.push(0x04);
    public.extend_from_slice(&point);
    Ok(public)
}

/// The signer a key of `kind` is: Ed25519 alone for `Sign`, hybrid for
/// `SignHybrid`; WrongKind for the others (a `SignP256` key signs no
/// signature block: docs/signatures.md has no ECDSA version).
fn signer<S: Suite>(key: &Secret, kind: Kind) -> Result<Signer, Error> {
    match kind {
        Kind::Sign | Kind::SignHybrid if key.length == kind.secret_length() => Signer::from_seed::<S>(key.bytes()).ok_or(Error::Length),
        Kind::Sign | Kind::SignHybrid => Err(Error::Length),
        Kind::Seal | Kind::Derive | Kind::SignP256 => Err(Error::WrongKind),
    }
}

/// A signing key's public key, as its `.pub` file holds it
/// (`docs/signatures.md`): 32 bytes for `Sign`, 1984 for `SignHybrid`;
/// and for `SignP256` SEC 1's uncompressed point, 65 bytes.
pub fn public_key<S: Suite>(key: &Secret, kind: Kind) -> Result<Vec<u8>, Error> {
    if kind == Kind::SignP256 {
        return p256_public(key);
    }
    Ok(signer::<S>(key, kind)?.public::<S>().to_bytes())
}

/// The signature block (`docs/signatures.md`) of `context` over bytes
/// whose SHA-256 is `digest`, by the signing key `key` of `kind`: what
/// `pkg::signature::check_block` checks. Version 1 for `Sign`, version 2
/// (Ed25519 and ML-DSA-65, ML-DSA's rnd drawn from `random`) for
/// `SignHybrid`. Refused (Length) for a context not 1 to 64 printable
/// ASCII bytes, or a digest not 32 bytes.
pub fn sign_block<S: Suite>(key: &Secret, kind: Kind, context: &[u8], digest: &[u8], random: &mut dyn Random) -> Result<Vec<u8>, Error> {
    let signer = signer::<S>(key, kind)?;
    let context = core::str::from_utf8(context).ok().filter(|context| tsig::valid_context(context)).ok_or(Error::Length)?;
    let digest: &[u8; DIGEST] = digest.try_into().map_err(|_| Error::Length)?;
    let mut rnd = [0u8; 32];
    random.fill(&mut rnd)?;
    let block = tsig::sign_digest::<S>(context, digest, &signer, &rnd);
    crypto::ct::wipe(&mut rnd);
    Ok(block)
}

/// Whether `name` may name a kept key: 1 to NAME_MAX of `a-z 0-9 . _ -`,
/// not starting with a dot (no `.`, `..`, or hidden file), and not the
/// ring's own file.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && !name.starts_with('.')
        && name != "ring"
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_' || b == b'-')
}

fn key_path(directory: &str, name: &str) -> String {
    let mut path = String::from(directory);
    path.push('/');
    path.push_str(name);
    path.push_str(".key");
    path
}

/// A user's ring's directory.
pub fn user_directory(number: u32) -> String {
    alloc::format!("{USERS_DIRECTORY}/{number}")
}

/// How many set-aside rings of a user are kept (keyd-lock-1's sixth
/// review): `NUMBER.retired` (the newest), then `.retired.1` up to
/// `.retired.3` (the oldest), which the next set-aside drops.
pub const RETIRED_KEEP: usize = 4;

/// The names user `number`'s set-aside rings go by, newest first.
pub fn retired_names(number: u32) -> Vec<String> {
    let directory = user_directory(number);
    (0..RETIRED_KEEP)
        .map(|n| if n == 0 { alloc::format!("{directory}.retired") } else { alloc::format!("{directory}.retired.{n}") })
        .collect()
}

/// What setting user `number`'s ring aside does to the ones set aside
/// before (sixth review: a second set-aside used to remove the first):
/// the oldest dropped only if every name is taken, then each moved one
/// place older (the moves in order), so that `NUMBER.retired` is free
/// for the ring. `present` says whether a name is taken now.
pub struct RetirePlan {
    pub drop: Option<String>,
    pub moves: Vec<(String, String)>,
}

pub fn retire_plan(number: u32, present: &mut dyn FnMut(&str) -> bool) -> RetirePlan {
    let names = retired_names(number);
    // The run of taken names from the newest; it ends at the first free.
    let run = names.iter().take_while(|name| present(name)).count();
    let drop = (run == RETIRED_KEEP).then(|| names[RETIRED_KEEP - 1].clone());
    let last = run.min(RETIRED_KEEP - 1);
    let moves = (0..last).rev().map(|n| (names[n].clone(), names[n + 1].clone())).collect();
    RetirePlan { drop, moves }
}

fn wrap_aad(directory: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(WRAP_AAD.len() + directory.len());
    aad.extend_from_slice(WRAP_AAD);
    aad.extend_from_slice(directory.as_bytes());
    aad
}

fn key_aad(kind: Kind, name: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(KEY_AAD.len() + 1 + name.len());
    aad.extend_from_slice(KEY_AAD);
    aad.push(kind as u8);
    aad.extend_from_slice(name.as_bytes());
    aad
}

/// The ring's file, read: its version, parameters, salt, and what is
/// sealed in it - version 1's check, or version 2's wrapped master key,
/// or version 3's wrapped master key and then its check.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RingFile {
    version: u8,
    passes: u32,
    memory: u32,
    lanes: u32,
    salt: [u8; SALT],
    sealed: Vec<u8>,
}

const HEADER_LENGTH: usize = 8 + 1 + 12 + SALT;
const CHECK_LENGTH: usize = NONCE + CHECK_TEXT.len() + TAG;
const WRAPPED_LENGTH: usize = NONCE + 32 + TAG;
const MASTER_CHECK_LENGTH: usize = NONCE + MASTER_CHECK_TEXT.len() + TAG;
/// A version 1 ring's file, a version 2 one's, and a version 3 one's
/// (its check, then the epoch recorded: 16 bytes, `Epochs::bytes`).
const RING_LENGTH: usize = HEADER_LENGTH + CHECK_LENGTH;
const RING2_LENGTH: usize = HEADER_LENGTH + WRAPPED_LENGTH;
const RING3_LENGTH: usize = RING2_LENGTH + MASTER_CHECK_LENGTH + 16;
/// A version 3 file as the third review's keyd wrote it (never released):
/// one epoch of 8 bytes after the check. Read, its epochs unknown; written
/// again in the 16-byte form at the next record (fifth review).
const RING3_OLD_LENGTH: usize = RING2_LENGTH + MASTER_CHECK_LENGTH + 8;

/// What a version 3 ring's file records of the TPM's epoch counter
/// (j102-kernel-1, third review), in the clear after its check and bound
/// into it. 0 for none. Nothing of a seal's safety rests on it (eighth
/// review: any file keyd ever wrote still opens, put back; `seal_steps`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Epochs {
    /// The counter's value where keyd last moved it (third review): a
    /// counter gone or below it was undefined or reset by something else.
    pub moved: u64,
}

/// An epoch the ring's file does not tell (fifth review): a file whose
/// check does not open, or the third review's 8-byte form. Never 0 -
/// "none" - which an attacker could otherwise bring about by changing one
/// byte of the check.
pub const UNKNOWN: u64 = u64::MAX;

impl Epochs {
    /// Not told.
    pub const UNKNOWN: Epochs = Epochs { moved: UNKNOWN };

    /// The 16 bytes after the check: the counter's value, then 8 bytes
    /// written as zeros and never read (the fourth to seventh reviews'
    /// highest epoch sealed for, which the eighth review found unsafe to
    /// rely on: a file put back says an older one).
    fn bytes(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&self.moved.to_be_bytes());
        out
    }

    fn of(bytes: &[u8]) -> Epochs {
        Epochs { moved: u64::from_be_bytes(bytes[..8].try_into().expect("8 bytes")) }
    }
}

/// A version 3 ring's check's additional data: MASTER_CHECK_AAD, then the
/// ring's directory (a user's ring's check opens as no other's), then the
/// epochs recorded (third review: changed, the check does not open).
fn master_check_aad(directory: &str, epochs: Epochs) -> Vec<u8> {
    [MASTER_CHECK_AAD, directory.as_bytes(), &epochs.bytes()].concat()
}

impl RingFile {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(RING3_LENGTH);
        out.extend_from_slice(RING_MAGIC);
        out.push(self.version);
        out.extend_from_slice(&self.passes.to_le_bytes());
        out.extend_from_slice(&self.memory.to_le_bytes());
        out.extend_from_slice(&self.lanes.to_le_bytes());
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(&self.sealed);
        out
    }

    /// Read strictly: the magic, a version known, its exact length, and
    /// parameters keyd will run (no more memory or passes than the
    /// limits, one lane).
    fn decode(bytes: &[u8]) -> Result<RingFile, Error> {
        if bytes.len() < HEADER_LENGTH || &bytes[..8] != RING_MAGIC {
            return Err(Error::Damaged);
        }
        let version = bytes[8];
        let length = match version {
            1 => RING_LENGTH,
            2 => RING2_LENGTH,
            3 if bytes.len() == RING3_OLD_LENGTH => RING3_OLD_LENGTH,
            3 => RING3_LENGTH,
            _ => return Err(Error::Damaged),
        };
        if bytes.len() != length {
            return Err(Error::Damaged);
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        let (passes, memory, lanes) = (word(9), word(13), word(17));
        if !(1..=PASSES_MAX).contains(&passes) || lanes != 1 || !(8..=MEMORY_MAX).contains(&memory) {
            return Err(Error::Damaged);
        }
        let mut salt = [0u8; SALT];
        salt.copy_from_slice(&bytes[21..21 + SALT]);
        Ok(RingFile { version, passes, memory, lanes, salt, sealed: bytes[HEADER_LENGTH..].to_vec() })
    }

    fn params(&self) -> Params {
        Params { passes: self.passes, memory: self.memory, lanes: self.lanes }
    }

    /// A new version 3 file: `master` wrapped under Argon2id's key for
    /// `passphrase`, with a new salt and NEW_PARAMS, bound to `directory`,
    /// and the master key's check, recording `epochs`.
    fn wrapping<S: Suite>(master: &Secret, passphrase: &[u8], directory: &str, epochs: Epochs, random: &mut dyn Random) -> Result<RingFile, Error> {
        let mut salt = [0u8; SALT];
        random.fill(&mut salt)?;
        let mut ring = RingFile { version: 3, passes: NEW_PARAMS.passes, memory: NEW_PARAMS.memory, lanes: NEW_PARAMS.lanes, salt, sealed: Vec::new() };
        let key = argon2_key::<S>(passphrase, &ring, WRAP_INFO)?;
        ring.sealed = seal::<S>(&key, &wrap_aad(directory), master.bytes(), random)?;
        ring.sealed.extend_from_slice(&seal::<S>(master, &master_check_aad(directory, epochs), MASTER_CHECK_TEXT, random)?);
        ring.sealed.extend_from_slice(&epochs.bytes());
        Ok(ring)
    }

    /// A version 2 file made version 3 (its next unlock by the
    /// passphrase), or a version 3 one's check made anew: the same
    /// parameters, salt and wrapped key, and the check of `master` - the
    /// key it was just opened to - recording `epochs`, after them.
    fn with_check<S: Suite>(&self, master: &Secret, directory: &str, epochs: Epochs, random: &mut dyn Random) -> Result<RingFile, Error> {
        if self.version != 2 && self.version != 3 {
            return Err(Error::WrongKind);
        }
        let mut ring = self.clone();
        ring.version = 3;
        ring.sealed.truncate(WRAPPED_LENGTH);
        ring.sealed.extend_from_slice(&seal::<S>(master, &master_check_aad(directory, epochs), MASTER_CHECK_TEXT, random)?);
        ring.sealed.extend_from_slice(&epochs.bytes());
        Ok(ring)
    }

    /// The epoch a version 3 file records (third review), as written -
    /// not yet checked. A version 2 file is from before the counter was
    /// recorded - keyd never moved it; the third review's 8-byte form is
    /// not read (unknown). A version 1 file has no room to record it:
    /// none.
    fn epochs(&self) -> Epochs {
        match self.version {
            3 if self.sealed.len() == RING3_LENGTH - HEADER_LENGTH => Epochs::of(&self.sealed[self.sealed.len() - 16..]),
            3 => Epochs::UNKNOWN,
            _ => Epochs::default(),
        }
    }

    /// The epochs believed with `master` (fifth review): a version 3
    /// file's when its check opens, unknown when it does not; a version 1
    /// or 2 file's as `epochs` says (no check covers them, and they say
    /// only what an older file could).
    fn believed<S: Suite>(&self, master: &Secret, directory: &str) -> Epochs {
        match (self.version, self.checks::<S>(master, directory)) {
            (3, Some(true)) | (1 | 2, _) => self.epochs(),
            _ => Epochs::UNKNOWN,
        }
    }

    /// Whether `master` is this ring's master key, by its file's check:
    /// None for a version 2 file, which has none. Version 1's check is
    /// sealed under the master key too. Version 3's covers the recorded
    /// epoch.
    fn checks<S: Suite>(&self, master: &Secret, directory: &str) -> Option<bool> {
        let (aad, sealed, text): (Vec<u8>, &[u8], &[u8]) = match self.version {
            1 => (CHECK_AAD.to_vec(), &self.sealed, CHECK_TEXT),
            // Over the bytes after it as written: 16 (`Epochs::bytes`),
            // or the third review's 8 (fifth review: still opens).
            3 => (
                [MASTER_CHECK_AAD, directory.as_bytes(), &self.sealed[WRAPPED_LENGTH + MASTER_CHECK_LENGTH..]].concat(),
                &self.sealed[WRAPPED_LENGTH..WRAPPED_LENGTH + MASTER_CHECK_LENGTH],
                MASTER_CHECK_TEXT,
            ),
            _ => return None,
        };
        Some(match open::<S>(master, &aad, sealed) {
            Ok(mut opened) => {
                let right = crypto::ct::equal(&opened, text);
                crypto::ct::wipe(&mut opened);
                right
            }
            Err(_) => false,
        })
    }

    /// The master key this file and `passphrase` give: Forged if the
    /// passphrase is not this ring's, Damaged if the file is not one
    /// keyd made.
    fn master<S: Suite>(&self, passphrase: &[u8], directory: &str) -> Result<Secret, Error> {
        match self.version {
            1 => {
                let master = argon2_key::<S>(passphrase, self, b"TheTaaJ keyring master")?;
                let mut text = open::<S>(&master, CHECK_AAD, &self.sealed)?;
                let right = text == CHECK_TEXT;
                crypto::ct::wipe(&mut text);
                if right {
                    Ok(master)
                } else {
                    Err(Error::Damaged)
                }
            }
            _ => {
                let key = argon2_key::<S>(passphrase, self, WRAP_INFO)?;
                let mut bytes = open::<S>(&key, &wrap_aad(directory), &self.sealed[..WRAPPED_LENGTH])?;
                let master = if bytes.len() == 32 { Secret::of(&bytes).ok_or(Error::Damaged) } else { Err(Error::Damaged) };
                crypto::ct::wipe(&mut bytes);
                master
            }
        }
    }
}

/// Argon2id over `passphrase` with the ring's parameters and salt, made
/// for `info`: version 1's master key, or version 2's wrapping key.
fn argon2_key<S: Suite>(passphrase: &[u8], ring: &RingFile, info: &[u8]) -> Result<Secret, Error> {
    let mut key = Secret { bytes: [0; SECRET_MAX], length: 32 };
    S::argon2id(ring.params(), passphrase, &ring.salt, &[], info, &mut key.bytes[..32]).map_err(|_| Error::Damaged)?;
    Ok(key)
}

/// The TPM's copy of the system ring's master key (k182-3): its file.
pub const TPM_FILE: &str = "var/keys/ring.tpm";
/// The TPM's copy for the next start (j102-reseal-1, J102): the same
/// master key, wrapped under another random key the TPM sealed to the
/// PCRs predicted for an update's kernel - written when the update puts
/// the kernel in place, tried after TPM_FILE. TPM_FILE is sealed again
/// to the PCRs as they are at the same moment, so the kernel running
/// then (the one an update falls back to) still unlocks the ring too.
pub const TPM_NEXT_FILE: &str = "var/keys/ring.tpm.next";
/// The copies staged (third review): written for the counter's next
/// value before keyd moves it, renamed over TPM_FILE and TPM_NEXT_FILE
/// once it moved - or at the next start, if the counter is at their
/// epoch then - and removed if it is not. Until the counter moves the
/// copies in place, sealed for its value now, still unseal.
pub const TPM_STAGED_FILE: &str = "var/keys/ring.tpm.new";
pub const TPM_NEXT_STAGED_FILE: &str = "var/keys/ring.tpm.next.new";
/// The kernels that came up in slots A and B (j102-kernel-1, review): the
/// SHA-256 of each slot's file the last time a start of it came up and
/// keyd checked it against PCR 9. Sealed under the master key - the EFI
/// system partition the slots live on is not authenticated, so this is
/// what `kernels back` is checked against before keyd seals a copy for
/// the kernel before. Bound (second review) to the TPM's epoch and the
/// volume's id: a record kept from before the last copies were sealed, or
/// from another disk, opens as none.
pub const KERNELS_FILE: &str = "var/keys/kernels";
const KERNELS_MAGIC: &[u8; 8] = b"TAAJKRN2";
/// Its sealing's additional data, before the epoch and the volume id:
/// unlike KEY_AAD's ("...key") from its 18th byte, so a kept key's file
/// opens nothing here, nor this there.
const KERNELS_AAD: &[u8] = b"TheTaaJ keyring kernels 2";

/// What the record of kernels is bound to (second review): the TPM's
/// epoch counter as the record was written, and the system volume's id
/// (zeros for a volume without one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelsBound {
    pub epoch: u64,
    pub volume: [u8; VOLUME_ID],
}

fn kernels_aad(bound: &KernelsBound) -> Vec<u8> {
    let mut aad = Vec::with_capacity(KERNELS_AAD.len() + 8 + VOLUME_ID);
    aad.extend_from_slice(KERNELS_AAD);
    aad.extend_from_slice(&bound.epoch.to_be_bytes());
    aad.extend_from_slice(&bound.volume);
    aad
}
const TPM_MAGIC: &[u8; 8] = b"TAAJTPM1";

/// What settling the TPM's copies with the kernel running takes
/// (j102-kernel-1, review and second review: keyd's KernelSettle, its
/// own clock, a refused try's TpmForgetNext, TpmNext for the kernel
/// running). The copy for the next start only ever unlocks a start of
/// another kernel, and the first copy, if it did not unseal at this
/// start, is the kernel before's: both must end - and a file removed
/// ends nothing if a copy of it was kept, so ending is sealing the first
/// copy anew and moving the TPM's epoch on, which needs the ring
/// unlocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    /// Nothing to end: the first copy unseals now, no next start's copy
    /// is kept, and no settle is owed.
    Nothing,
    /// Seal the first copy anew, move the epoch on, remove the next
    /// start's file.
    Reseal,
    /// Locked: owed until the unlock - and the next start's file removed
    /// now if `forget_next` (the first copy unseals at this start, so
    /// nothing this kernel needs goes with it).
    Wait { forget_next: bool },
}

/// tpm2's magic for a secret sealed with an epoch (`TPME`), which keyring
/// does not depend on to read.
const SEALED_EPOCH_MAGIC: &[u8] = b"TPME";

/// Whether the TPM's epoch counter, at `counter` (None: not defined),
/// stands where the ring's file says keyd last moved it, `recorded` (0:
/// never - a ring from before the counter, or never sealed): at it or
/// above (third review). Not: something else undefined the counter, or
/// reset the TPM - and keyd then tries no copy, so that one sealed with
/// no epoch, which only a counter's existence ends, never comes back.
///
/// UNKNOWN (fifth review: the file does not tell): stands only where the
/// counter is there - every copy with no epoch is then ended by it, and
/// every copy with one by its policy.
pub fn counter_stands(recorded: u64, counter: Option<u64>) -> bool {
    match recorded {
        0 => true,
        UNKNOWN => counter.is_some(),
        recorded => counter.is_some_and(|counter| counter >= recorded),
    }
}

/// The two values of a seal (eighth review): the counter, read at
/// `counter`, is first moved to `first` - confirmed there - and only then
/// are copies sealed for `epoch`, one above it, staged, the counter moved
/// to `epoch`, and the copies put in place.
///
/// The invariant, from the TPM alone - nothing the ring's file says, which
/// may be put back from any time, is needed for it: a copy for `e` is
/// written only after the counter was confirmed at `e - 1`. So any later
/// seal reads the counter at `e - 1` or above, seals for `e + 1` or above,
/// and completes past `e`: after a seal completes only its own copies
/// unseal (a copy for N unseals only while the counter is at most N), and
/// a seal cut off before its copies are staged leaves none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SealSteps {
    /// Where the counter is moved before anything is sealed.
    pub first: u64,
    /// The epoch the copies are sealed for: `first` + 1.
    pub epoch: u64,
}

/// The seal's steps from the counter at `counter`. Two increments a seal:
/// cut off after the first and before the copies are staged, a seal has
/// ended the copies in place and left none - the passphrase at the next
/// start; cut off after the staging, the start after rolls them forward
/// (`staged_fate`). None where the counter would pass its end.
pub fn seal_steps(counter: u64) -> Option<SealSteps> {
    let first = counter.checked_add(1)?;
    Some(SealSteps { first, epoch: first.checked_add(1)? })
}

/// Where TpmForget moves the TPM's counter, read at `counter` (ninth
/// review): two above it, past every copy keyd could have sealed - a
/// copy is for at most one above the counter (a seal cut off between its
/// increments, its staged files kept and put back), and one increment
/// would leave that one unsealing. None where the counter would pass its
/// end.
pub fn forget_target(counter: u64) -> Option<u64> {
    counter.checked_add(2)
}

/// The status TpmForget answers when the TPM's counter could not be moved
/// on (tpm-forget-2, keyring protocol 13): `idl/keyring.idl`'s NOT_MOVED.
pub const NOT_MOVED: u8 = 15;
/// idl/keyring.idl's OK and NO_SUCH, as TpmForget answers them.
const FORGET_OK: u8 = 0;
const FORGET_NO_SUCH: u8 = 7;

/// What TpmForget did to the TPM's epoch counter (tpm-forget-2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CounterEnd {
    /// Moved two on (`forget_target`): no copy keyd sealed unseals,
    /// wherever a copy of its file was kept.
    Moved,
    /// No TPM, or no counter defined: no copy with an epoch unseals.
    Uncounted,
    /// Not moved there - why: a copy kept elsewhere may still unseal.
    NotMoved(String),
}

impl CounterEnd {
    /// The counter's end when tpmd did not answer (tpm-forget-2, review):
    /// with no TPM nobody reads tpmd's channel, but tpmd silent for a
    /// while, or being started again, looks the same. Taken for no TPM
    /// only where tpmd never answered keyd at all - the start's probe was
    /// sent and is still unanswered (`probe_unanswered`); otherwise the
    /// counter was not moved, and said so.
    pub fn on_silence(probe_unanswered: bool, why: String) -> CounterEnd {
        if probe_unanswered {
            CounterEnd::Uncounted
        } else {
            CounterEnd::NotMoved(why)
        }
    }
}

/// TpmForget's answer (tpm-forget-2): whether a copy was removed from
/// /var/keys, and what became of the TPM's counter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forgot {
    pub removed: bool,
    pub counter: CounterEnd,
}

impl Forgot {
    /// Whether nothing keyd sealed can still unseal: the counter moved, or
    /// there is none for a copy to be sealed to.
    pub fn ended(&self) -> bool {
        !matches!(self.counter, CounterEnd::NotMoved(_))
    }

    /// Whether `keyring tpm forget` did what it was asked (its exit 0): no
    /// copy keyd sealed still unseals, and there was one to forget or the
    /// counter moved past any kept elsewhere. Not with no copy and no
    /// counter - nothing was there - nor ever with the counter not moved.
    pub fn done(&self) -> bool {
        match self.counter {
            CounterEnd::Moved => true,
            CounterEnd::Uncounted => self.removed,
            CounterEnd::NotMoved(_) => false,
        }
    }

    /// keyd's answer, status and data: OK if a copy was removed, NO_SUCH
    /// if none was - each with "moved" or "uncounted" - and NOT_MOVED,
    /// "removed " or "none " and why, if the counter was not moved, a copy
    /// removed or not.
    pub fn answer(&self) -> (u8, Vec<u8>) {
        let mut data = Vec::new();
        let status = match &self.counter {
            CounterEnd::NotMoved(why) => {
                data.extend_from_slice(if self.removed { b"removed " } else { b"none " });
                data.extend_from_slice(why.as_bytes());
                return (NOT_MOVED, data);
            }
            CounterEnd::Moved => {
                data.extend_from_slice(b"moved");
                self.removed
            }
            CounterEnd::Uncounted => {
                data.extend_from_slice(b"uncounted");
                self.removed
            }
        };
        (if status { FORGET_OK } else { FORGET_NO_SUCH }, data)
    }

    /// keyd's answer read: None if it is not one `answer` gives (NO_SUCH
    /// with no data is a ring's error, not TpmForget's).
    pub fn read(status: u8, data: &[u8]) -> Option<Forgot> {
        let removed = match status {
            FORGET_OK => true,
            FORGET_NO_SUCH => false,
            NOT_MOVED => {
                let (removed, why) = if let Some(why) = data.strip_prefix(b"removed ") {
                    (true, why)
                } else {
                    (false, data.strip_prefix(b"none ")?)
                };
                let why = String::from_utf8(why.to_vec()).ok()?;
                return Some(Forgot { removed, counter: CounterEnd::NotMoved(why) });
            }
            _ => return None,
        };
        let counter = match data {
            b"moved" => CounterEnd::Moved,
            b"uncounted" => CounterEnd::Uncounted,
            _ => return None,
        };
        Some(Forgot { removed, counter })
    }
}

/// What a start does with copies a seal staged (`resolve_staged`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StagedFate {
    /// The counter is at their epoch (the seal's increment happened) and
    /// every staged file is whole: put in place.
    Promote,
    /// The counter is one below it and the staged files are whole
    /// (fourth review): incremented once, then put in place - rolled
    /// forward, as the seal meant. Never more (eighth review): a seal
    /// stages copies for one above the counter it confirmed.
    RollForward,
    /// The counter passed them, or is gone, or more than one below them
    /// (no seal of keyd's stages those), or a staged file is not whole
    /// (never one keyd wrote: put in place it would be DAMAGED): removed.
    Drop,
}

/// The fate of copies staged for `staged` (None: not readable) where the
/// counter is at `counter` (None: not defined), `whole` whether every
/// staged file decodes and is for that epoch.
pub fn staged_fate(staged: Option<u64>, counter: Option<u64>, whole: bool) -> StagedFate {
    match (staged, counter) {
        (Some(staged), Some(counter)) if whole && staged == counter => StagedFate::Promote,
        (Some(staged), Some(counter)) if whole && counter.checked_add(1) == Some(staged) => StagedFate::RollForward,
        _ => StagedFate::Drop,
    }
}

/// `first_unseals`: the first copy unsealed at this start, or was sealed
/// to its PCRs since. `next_kept`: a copy for the next start is (its file
/// is there). `owed`: a settle asked while locked. `unlocked`: the system
/// ring is.
pub fn settle(first_unseals: bool, next_kept: bool, owed: bool, unlocked: bool) -> Settle {
    if first_unseals && !next_kept && !owed {
        Settle::Nothing
    } else if unlocked {
        Settle::Reseal
    } else {
        Settle::Wait { forget_next: first_unseals && next_kept }
    }
}

/// Slot `slot`'s place in the record: A first, then B.
fn kernel_index(slot: u8) -> Result<usize, Error> {
    match slot {
        b'a' => Ok(0),
        b'b' => Ok(1),
        _ => Err(Error::BadName),
    }
}
const TPM_AAD: &[u8] = b"TheTaaJ keyring tpm 1";
/// The most a TPM's sealed object may take in the copy's file: tpm2's
/// `Sealed` is a few hundred bytes.
pub const TPM_SEALED_MAX: usize = 2048;

/// The wrapping's additional data: TPM_AAD and the sealed object's
/// SHA-256 (the object itself is longer than AAD_MAX), so that the two
/// are kept together - an object changed or put beside another copy's
/// wrapping opens nothing.
fn tpm_aad<S: Suite>(sealed: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(TPM_AAD.len() + 32);
    aad.extend_from_slice(TPM_AAD);
    aad.extend_from_slice(&S::sha256(sealed));
    aad
}

/// The TPM's copy of the master key (k182-3), as its file holds it:
/// `sealed`, what the TPM gave when it sealed a random key to PCRs
/// (tpm2's `Sealed`, as bytes: this crate does not read it), and the
/// master key wrapped under that random key. Only the TPM, with the PCRs
/// as they were, gives the key back; the wrapping is authenticated, so a
/// key that is not that one opens nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TpmCopy {
    pub sealed: Vec<u8>,
    wrapped: Vec<u8>,
}

impl TpmCopy {
    /// "TAAJTPM1", the sealed object's length (u16, little-endian) and
    /// bytes, then the wrapped master key.
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + 2 + self.sealed.len() + self.wrapped.len());
        out.extend_from_slice(TPM_MAGIC);
        out.extend_from_slice(&(self.sealed.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.sealed);
        out.extend_from_slice(&self.wrapped);
        out
    }

    /// Read strictly: the magic, a sealed object of 1 to TPM_SEALED_MAX
    /// bytes, and exactly a wrapped key after it.
    fn decode(bytes: &[u8]) -> Result<TpmCopy, Error> {
        if bytes.len() < 10 || &bytes[..8] != TPM_MAGIC {
            return Err(Error::Damaged);
        }
        let length = usize::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        if length == 0 || length > TPM_SEALED_MAX || bytes.len() != 10 + length + WRAPPED_LENGTH {
            return Err(Error::Damaged);
        }
        Ok(TpmCopy { sealed: bytes[10..10 + length].to_vec(), wrapped: bytes[10 + length..].to_vec() })
    }
}

/// How an unlock went.
#[derive(Debug, PartialEq, Eq)]
pub enum Unlocked {
    /// The ring was there, and this is its passphrase.
    Opened,
    /// There was no ring: one was made, with this passphrase.
    Made,
}

/// A keyring: locked (no master key) or unlocked, and where it is.
pub struct Ring {
    master: Option<Secret>,
    directory: String,
}

impl Default for Ring {
    fn default() -> Ring {
        Ring::new()
    }
}

impl Ring {
    /// The system's ring, in `/var/keys`.
    pub fn new() -> Ring {
        Ring { master: None, directory: String::from(DIRECTORY) }
    }

    /// User `number`'s ring, in `/var/keys/users/NUMBER` (users-4).
    pub fn of_user(number: u32) -> Ring {
        Ring { master: None, directory: user_directory(number) }
    }

    /// Its directory, under the file service's root.
    pub fn directory(&self) -> &str {
        &self.directory
    }

    fn ring_file(&self) -> String {
        alloc::format!("{}/{RING_NAME}", self.directory)
    }

    pub fn is_unlocked(&self) -> bool {
        self.master.is_some()
    }

    /// Whether the ring's file is there (made by an unlock before).
    pub fn exists(&self, storage: &mut dyn Storage) -> Result<bool, Error> {
        Ok(storage.read(&self.ring_file())?.is_some())
    }

    /// The master key made from `passphrase`, checked against the ring's
    /// file - or, if there is no ring yet, a ring made with it. A wrong
    /// passphrase leaves the ring as it was (locked, or unlocked with the
    /// right one).
    pub fn unlock<S: Suite>(&mut self, passphrase: &[u8], storage: &mut dyn Storage, random: &mut dyn Random) -> Result<Unlocked, Error> {
        if passphrase.is_empty() || passphrase.len() > PASSPHRASE_MAX {
            return Err(Error::Length);
        }
        match storage.read(&self.ring_file())? {
            Some(bytes) => {
                let file = RingFile::decode(&bytes)?;
                let master = file.master::<S>(passphrase, &self.directory)?;
                // A version 2 ring gets its check (second review): what
                // tells the TPM's copy's master key as this ring's - and
                // a version 3 one whose check does not open, a new one.
                // Not written, it is tried again at the next unlock. The
                // epoch a check that does not open covered is not believed
                // (fourth review's review: written under the new check it
                // would be, raised or lowered): UNKNOWN, as
                // `checked_epochs` reads it (fifth review: not none); keyd
                // records it again at its next seal. A version 2 file's
                // too (sixth review: 0, "never moved", under a check that
                // opens, would keep a copy with no epoch unsealing with
                // the counter undefined): UNKNOWN, so a copy is tried only
                // with the counter there.
                if file.version == 2 || (file.version == 3 && file.checks::<S>(&master, &self.directory) != Some(true)) {
                    if let Ok(checked) = file.with_check::<S>(&master, &self.directory, Epochs::UNKNOWN, random) {
                        let _ = storage.write(&self.ring_file(), &checked.encode());
                    }
                }
                self.master = Some(master);
                Ok(Unlocked::Opened)
            }
            None => {
                // No ring: made only where there never was one. While
                // unlocked, or with kept keys there, the ring's file is
                // missing, not new: a ring made now would have every kept
                // key's file damaged for good.
                if self.master.is_some() || storage.list(&self.directory)?.iter().any(|file| file.ends_with(".key")) {
                    return Err(Error::Damaged);
                }
                let master = make_for(Kind::Seal, random)?;
                let ring = RingFile::wrapping::<S>(&master, passphrase, &self.directory, Epochs::default(), random)?;
                storage.make_directory("var")?;
                storage.make_directory(DIRECTORY)?;
                if self.directory != DIRECTORY {
                    storage.make_directory(USERS_DIRECTORY)?;
                    storage.make_directory(&self.directory)?;
                }
                storage.write(&self.ring_file(), &ring.encode())?;
                self.master = Some(master);
                Ok(Unlocked::Made)
            }
        }
    }

    /// The master key wrapped again under `passphrase` (a password
    /// changed, users-4): the ring's file written once, as version 3,
    /// with a new salt; every kept key left as it is. Refused while
    /// locked. A version 1 ring becomes a version 3 one with the same
    /// master key, so its kept keys still open.
    pub fn rewrap<S: Suite>(&self, passphrase: &[u8], storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        if passphrase.is_empty() || passphrase.len() > PASSPHRASE_MAX {
            return Err(Error::Length);
        }
        let master = self.master()?;
        let ring = RingFile::wrapping::<S>(master, passphrase, &self.directory, self.checked_epochs::<S>(storage).unwrap_or(Epochs::UNKNOWN), random)?;
        storage.write(&self.ring_file(), &ring.encode())
    }

    /// The TPM epoch the ring's file records (third review: the counter's
    /// value at keyd's last seal; 0 where none is), read while locked too
    /// - not checked: a changed one makes the TPM's copy FORGED by the
    /// ring's check (`master_of_copy`). 0 with no file, and for a file
    /// that is no version 3 one.
    pub fn recorded_epoch(&self, storage: &mut dyn Storage) -> Result<u64, Error> {
        match storage.read(&self.ring_file())? {
            Some(bytes) => Ok(RingFile::decode(&bytes)?.epochs().moved),
            None => Ok(0),
        }
    }

    /// The epoch recorded, believed (`RingFile::believed`): UNKNOWN where
    /// the file's check does not open (fifth review: not none), and with no
    /// file (unlocked, the file is missing: `rewrap` writes a new one).
    /// Unlocked.
    pub fn checked_epochs<S: Suite>(&self, storage: &mut dyn Storage) -> Result<Epochs, Error> {
        let master = self.master()?;
        let Some(bytes) = storage.read(&self.ring_file())? else { return Ok(Epochs::UNKNOWN) };
        Ok(RingFile::decode(&bytes)?.believed::<S>(master, &self.directory))
    }

    /// `epoch` recorded in the ring's file as where keyd moved the TPM's
    /// counter (third review): written after it moved it there. The
    /// system ring only, unlocked; a version 2 file becomes version 3.
    /// WRONG_KIND for a version 1 ring, which has no room for it
    /// (rewrapped by a new passphrase, it is version 3).
    pub fn record_epoch<S: Suite>(&self, epoch: u64, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        self.record::<S>(|_| Epochs { moved: epoch }, storage, random)
    }

    /// The ring's file with its epoch made `change(as checked)`.
    fn record<S: Suite>(&self, change: impl Fn(Epochs) -> Epochs, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        let master = self.master()?;
        let file = RingFile::decode(&storage.read(&self.ring_file())?.ok_or(Error::Damaged)?)?;
        let now = file.believed::<S>(master, &self.directory);
        let epochs = change(now);
        // Written unless the file already says it, checked, in the
        // 16-byte form.
        if file.sealed.len() == RING3_LENGTH - HEADER_LENGTH && file.checks::<S>(master, &self.directory) == Some(true) && epochs == now {
            return Ok(());
        }
        let ring = file.with_check::<S>(master, &self.directory, epochs, random)?;
        storage.write(&self.ring_file(), &ring.encode())
    }

    /// Whether this is the system's ring - the only one the TPM may keep
    /// a copy of: a user's ring opened without their password would be
    /// no ring of theirs.
    fn is_system(&self) -> bool {
        self.directory == DIRECTORY
    }

    /// The master key kept a second time (k182-3): wrapped under `key`,
    /// 32 random bytes the TPM has sealed - `sealed`, what it gave - and
    /// written to TPM_FILE, replacing an older copy. The system ring only
    /// (WRONG_KIND for a user's), unlocked.
    pub fn keep_tpm_copy<S: Suite>(&self, key: &Secret, sealed: &[u8], storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        self.keep_tpm_in::<S>(TPM_FILE, key, sealed, storage, random)
    }

    /// The copy for the next start (j102-reseal-1): as `keep_tpm_copy`,
    /// `sealed` to the PCRs an update's kernel will give, written to
    /// TPM_NEXT_FILE - replacing an older one. The system ring only,
    /// unlocked.
    pub fn keep_tpm_next<S: Suite>(&self, key: &Secret, sealed: &[u8], storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        self.keep_tpm_in::<S>(TPM_NEXT_FILE, key, sealed, storage, random)
    }

    /// The copies staged for the counter's next value (third review):
    /// `first` to TPM_STAGED_FILE, and `next` - a copy for the next start -
    /// to TPM_NEXT_STAGED_FILE, each wrapped under its key as
    /// `keep_tpm_copy` does. A next copy staged before goes, so that
    /// promoting never puts an older one in place. The system ring only,
    /// unlocked.
    pub fn stage_tpm_copies<S: Suite>(&self, first: (&Secret, &[u8]), next: Option<(&Secret, &[u8])>, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        // Locked: refused before anything is removed.
        self.master()?;
        storage.remove(TPM_NEXT_STAGED_FILE)?;
        self.keep_tpm_in::<S>(TPM_STAGED_FILE, first.0, first.1, storage, random)?;
        if let Some((key, sealed)) = next {
            self.keep_tpm_in::<S>(TPM_NEXT_STAGED_FILE, key, sealed, storage, random)?;
        }
        Ok(())
    }

    /// A copy staged, if any (`tpm_copy`'s rules): the first, else the
    /// next start's - both are sealed for the same epoch. Read while
    /// locked too.
    pub fn tpm_staged(&self, storage: &mut dyn Storage) -> Result<Option<TpmCopy>, Error> {
        if !self.is_system() {
            return Ok(None);
        }
        let bytes = match storage.read(TPM_STAGED_FILE)? {
            Some(bytes) => Some(bytes),
            None => storage.read(TPM_NEXT_STAGED_FILE)?,
        };
        bytes.map(|bytes| TpmCopy::decode(&bytes)).transpose()
    }

    /// Both staged copies, each if there: the first, the next start's.
    /// DAMAGED if either is not one keyd wrote. Read while locked too.
    pub fn staged_copies(&self, storage: &mut dyn Storage) -> Result<(Option<TpmCopy>, Option<TpmCopy>), Error> {
        if !self.is_system() {
            return Ok((None, None));
        }
        let first = storage.read(TPM_STAGED_FILE)?.map(|bytes| TpmCopy::decode(&bytes)).transpose()?;
        let next = storage.read(TPM_NEXT_STAGED_FILE)?.map(|bytes| TpmCopy::decode(&bytes)).transpose()?;
        Ok((first, next))
    }

    /// The staged copies put in place (the counter is at their epoch):
    /// each renamed over its file, the next start's first - each rename
    /// whole, so a crash between leaves the rest staged, and promoting
    /// again finishes it. A next start's file in place with none staged
    /// stays: sealed for an epoch the counter passed, it no longer
    /// unseals, and settling removes it. Locked too (nothing is opened).
    /// False with nothing staged.
    pub fn promote_staged(&self, storage: &mut dyn Storage) -> Result<bool, Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        let mut any = false;
        for (staged, file) in [(TPM_NEXT_STAGED_FILE, TPM_NEXT_FILE), (TPM_STAGED_FILE, TPM_FILE)] {
            if storage.read(staged)?.is_some() {
                storage.rename(staged, file)?;
                any = true;
            }
        }
        Ok(any)
    }

    /// The staged copies removed (the counter never reached their epoch,
    /// or passed it): false if none was there. Locked too.
    pub fn drop_staged(&self, storage: &mut dyn Storage) -> Result<bool, Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        let there = storage.read(TPM_STAGED_FILE)?.is_some() || storage.read(TPM_NEXT_STAGED_FILE)?.is_some();
        storage.remove(TPM_NEXT_STAGED_FILE)?;
        storage.remove(TPM_STAGED_FILE)?;
        Ok(there)
    }

    fn keep_tpm_in<S: Suite>(&self, file: &str, key: &Secret, sealed: &[u8], storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        let master = self.master()?;
        if key.bytes().len() != 32 || sealed.is_empty() || sealed.len() > TPM_SEALED_MAX {
            return Err(Error::Length);
        }
        let wrapped = seal::<S>(key, &tpm_aad::<S>(sealed), master.bytes(), random)?;
        storage.write(file, &TpmCopy { sealed: sealed.to_vec(), wrapped }.encode())
    }

    /// The TPM's copy, if there is one: None for a user's ring, or with
    /// no file. DAMAGED if the file is not one keyd wrote.
    pub fn tpm_copy(&self, storage: &mut dyn Storage) -> Result<Option<TpmCopy>, Error> {
        if !self.is_system() {
            return Ok(None);
        }
        storage.read(TPM_FILE)?.map(|bytes| TpmCopy::decode(&bytes)).transpose()
    }

    /// The copy for the next start (j102-reseal-1), if there is one: as
    /// `tpm_copy`, from TPM_NEXT_FILE.
    pub fn tpm_next(&self, storage: &mut dyn Storage) -> Result<Option<TpmCopy>, Error> {
        if !self.is_system() {
            return Ok(None);
        }
        storage.read(TPM_NEXT_FILE)?.map(|bytes| TpmCopy::decode(&bytes)).transpose()
    }

    /// The copy for the next start removed: false if there was none. The
    /// system ring only.
    pub fn forget_tpm_next(&self, storage: &mut dyn Storage) -> Result<bool, Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        if storage.read(TPM_NEXT_FILE)?.is_none() {
            return Ok(false);
        }
        storage.remove(TPM_NEXT_FILE)?;
        Ok(true)
    }

    /// The TPM's copies removed (a damaged one too), the next start's
    /// with it (j102-reseal-1): false if there was none. The system ring
    /// only.
    pub fn forget_tpm_copy(&self, storage: &mut dyn Storage) -> Result<bool, Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        let next = self.forget_tpm_next(storage)?;
        let staged = self.drop_staged(storage)?;
        if storage.read(TPM_FILE)?.is_none() {
            return Ok(next || staged);
        }
        storage.remove(TPM_FILE)?;
        Ok(true)
    }

    /// The record of kernels that came up (KERNELS_FILE), both slots:
    /// None for a slot never recorded. DAMAGED for a file that is not one
    /// this ring sealed for `bound`. The system ring only, unlocked.
    fn kernels<S: Suite>(&self, bound: &KernelsBound, storage: &mut dyn Storage) -> Result<[Option<[u8; 32]>; 2], Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        let master = self.master()?;
        let Some(file) = storage.read(KERNELS_FILE)? else { return Ok([None, None]) };
        if file.len() != 8 + 64 + SEALED_EXTRA || &file[..8] != KERNELS_MAGIC {
            return Err(Error::Damaged);
        }
        let mut bytes = open::<S>(master, &kernels_aad(bound), &file[8..]).map_err(|_| Error::Damaged)?;
        let mut out = [None, None];
        for (slot, hash) in out.iter_mut().zip(bytes.chunks_exact(32)) {
            if hash != [0; 32] {
                *slot = Some(hash.try_into().map_err(|_| Error::Damaged)?);
            }
        }
        crypto::ct::wipe(&mut bytes);
        Ok(out)
    }

    /// The SHA-256 recorded for slot `slot` ('a' or 'b') when a start of
    /// it last came up: None if none was. DAMAGED as `kernels`.
    pub fn kernel_recorded<S: Suite>(&self, slot: u8, bound: &KernelsBound, storage: &mut dyn Storage) -> Result<Option<[u8; 32]>, Error> {
        let index = kernel_index(slot)?;
        Ok(self.kernels::<S>(bound, storage)?[index])
    }

    /// The record sealed again for `to` (the epoch moved on): what it held
    /// for `from`. False if there was none to carry (none, or not
    /// opening for `from`: then it is removed - a record nobody can open
    /// is no record, and `back` is refused until a slot comes up again).
    pub fn rebind_kernels<S: Suite>(&self, from: &KernelsBound, to: &KernelsBound, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<bool, Error> {
        if from == to {
            return Ok(true);
        }
        match self.kernels::<S>(from, storage) {
            Ok([None, None]) => Ok(false),
            Ok(record) => self.write_kernels::<S>(&record, to, storage, random).map(|()| true),
            Err(Error::Damaged) => storage.remove(KERNELS_FILE).map(|()| false),
            Err(error) => Err(error),
        }
    }

    fn write_kernels<S: Suite>(&self, record: &[Option<[u8; 32]>; 2], bound: &KernelsBound, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        let mut bytes = [0u8; 64];
        for (out, hash) in bytes.chunks_exact_mut(32).zip(record.iter()) {
            if let Some(hash) = hash {
                out.copy_from_slice(hash);
            }
        }
        let sealed = seal::<S>(self.master()?, &kernels_aad(bound), &bytes, random)?;
        crypto::ct::wipe(&mut bytes);
        let mut file = Vec::with_capacity(8 + sealed.len());
        file.extend_from_slice(KERNELS_MAGIC);
        file.extend_from_slice(&sealed);
        storage.write(KERNELS_FILE, &file)
    }

    /// `kernel` recorded for slot `slot`: a start of it came up, its PCR 9
    /// checked (keyd's KernelUp). The other slot's record is kept; a
    /// damaged record is written anew (what it held is lost, so `back` is
    /// refused until that slot comes up again). False if it was recorded
    /// already: nothing written. The system ring only, unlocked.
    pub fn record_kernel<S: Suite>(&self, slot: u8, kernel: &[u8; 32], bound: &KernelsBound, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<bool, Error> {
        let index = kernel_index(slot)?;
        if *kernel == [0; 32] {
            return Err(Error::Length);
        }
        let mut record = match self.kernels::<S>(bound, storage) {
            Ok(record) => record,
            Err(Error::Damaged) => [None, None],
            Err(error) => return Err(error),
        };
        if record[index] == Some(*kernel) {
            return Ok(false);
        }
        record[index] = Some(*kernel);
        self.write_kernels::<S>(&record, bound, storage, random)?;
        Ok(true)
    }

    /// The master key `copy` holds, under `key` (what the TPM unsealed):
    /// FORGED if `key` is not the one it was wrapped under. And it must be
    /// this ring's - a copy written by someone who could write /var/keys
    /// and use the TPM, wrapping a master key of their own, is FORGED: by
    /// the ring file's check (version 1 and 3, j102-kernel-1 second
    /// review); for a version 2 ring, which has none, it must open the
    /// first kept key (by name), and with no kept key it is refused -
    /// FORGED - until the passphrase's next unlock gives the ring its
    /// check. DAMAGED with no ring file.
    fn master_of_copy<S: Suite>(&self, key: &Secret, copy: &TpmCopy, storage: &mut dyn Storage) -> Result<Secret, Error> {
        let mut bytes = open::<S>(key, &tpm_aad::<S>(&copy.sealed), &copy.wrapped)?;
        let master = if bytes.len() == 32 { Secret::of(&bytes).ok_or(Error::Damaged) } else { Err(Error::Damaged) };
        crypto::ct::wipe(&mut bytes);
        let master = master?;
        let file = RingFile::decode(&storage.read(&self.ring_file())?.ok_or(Error::Damaged)?)?;
        match file.checks::<S>(&master, &self.directory) {
            Some(true) => return Ok(master),
            Some(false) => return Err(Error::Forged),
            None => {}
        }
        // A copy sealed with an epoch is only ever kept beside a ring
        // with a check (version 3: keyd records the epoch there before it
        // seals one): beside a version 2 file it is a version 3 one cut
        // down (fifth review) - its epochs then unknown, its counter check
        // gone - and it is refused.
        if copy.sealed.starts_with(SEALED_EPOCH_MAGIC) {
            return Err(Error::Forged);
        }
        let trial = Ring { master: Some(master), directory: self.directory.clone() };
        let first = storage.list(&self.directory)?.into_iter().filter_map(|file| file.strip_suffix(".key").filter(|name| valid_name(name)).map(String::from)).min();
        let Some(name) = first else { return Err(Error::Forged) };
        match trial.open_kept::<S>(&name, storage) {
            Ok(_) => {}
            Err(Error::Damaged) => return Err(Error::Forged),
            Err(error) => return Err(error),
        }
        trial.master.ok_or(Error::Locked)
    }

    /// The system ring unlocked by the TPM's copy (k182-3): `key` is what
    /// the TPM unsealed from `copy.sealed`. The ring's own file must be
    /// there (a copy without a ring is DAMAGED). FORGED, the ring left as
    /// it was, if the key or the master key is not this ring's.
    pub fn unlock_by_tpm<S: Suite>(&mut self, key: &Secret, copy: &TpmCopy, storage: &mut dyn Storage) -> Result<(), Error> {
        if !self.is_system() {
            return Err(Error::WrongKind);
        }
        if !self.exists(storage)? {
            return Err(Error::Damaged);
        }
        let master = self.master_of_copy::<S>(key, copy, storage)?;
        self.master = Some(master);
        Ok(())
    }

    /// Whether `copy`, under `key`, holds this unlocked ring's master key -
    /// asked after a passphrase unlock: a copy that unseals to another
    /// master key is not this ring's, and is to be sealed again.
    pub fn tpm_copy_matches<S: Suite>(&self, key: &Secret, copy: &TpmCopy, storage: &mut dyn Storage) -> Result<bool, Error> {
        let master = self.master()?;
        Ok(match self.master_of_copy::<S>(key, copy, storage) {
            Ok(theirs) => crypto::ct::equal(theirs.bytes(), master.bytes()),
            Err(Error::Forged) | Err(Error::Damaged) => false,
            Err(error) => return Err(error),
        })
    }

    /// The key a hibernation image is sealed with (keyd-hibernate-1, K245):
    /// derived from the master key by `derive` - HKDF-SHA256, the kind
    /// (seal) then `HIBERNATE_LABEL` then the image's `salt` as its info -
    /// so the same salt gives the same key while the ring is the same,
    /// and nothing else derives it (keyd's Derive works on keys handed
    /// out, never on the master key). Refused while locked.
    ///
    /// This, `volume_key` and `volume_wrap_key` (k184-rest-2, decided in
    /// review: kind seal, its label's first byte not this one's) must stay
    /// the only keys derived from the master key (`derive_from_master`'s
    /// three callers; a test counts them). The
    /// master key's other use is sealing the kept keys, and a second
    /// derivation could collide with this one's info. A future one needs
    /// a Kind of its own, or a fixed prefix that `HIBERNATE_LABEL` can't
    /// begin with - and then that test's count is changed on purpose,
    /// in review (TheJat-WSL's, mailbox 25).
    pub fn hibernate_key<S: Suite>(&self, salt: &[u8]) -> Result<Secret, Error> {
        let mut key = Secret { bytes: [0; SECRET_MAX], length: Kind::Seal.secret_length() };
        self.hibernate_key_into::<S>(salt, &mut key)?;
        Ok(key)
    }

    /// The same, made in `out` where it lies (keyd-lock-1's fourth
    /// review: keyd's kept key, never moved).
    pub fn hibernate_key_into<S: Suite>(&self, salt: &[u8], out: &mut Secret) -> Result<(), Error> {
        if salt.len() != HIBERNATE_SALT {
            return Err(Error::Length);
        }
        let mut context = [0u8; HIBERNATE_LABEL.len() + HIBERNATE_SALT];
        context[..HIBERNATE_LABEL.len()].copy_from_slice(HIBERNATE_LABEL);
        context[HIBERNATE_LABEL.len()..].copy_from_slice(salt);
        self.derive_from_master_into::<S>(Kind::Seal, &context, out)
    }

    /// The system ring's hibernate key for an image made while `users`
    /// are the users' rings keyd holds (review of k220-k245-1): refused
    /// (WrongKind) while any of them is unlocked - someone has a session
    /// open, and an image of it sealed with the system ring would be
    /// resumed at anyone's log-in. Their own ring seals it
    /// (HibernateUser); with /var/session not written for them (an
    /// administrator's session goes on without it) hibernate would ask
    /// for this one, and is refused here.
    pub fn system_hibernate_key<'a, S: Suite>(&self, users: impl IntoIterator<Item = &'a Ring>, salt: &[u8]) -> Result<Secret, Error> {
        if users.into_iter().any(Ring::is_unlocked) {
            return Err(Error::WrongKind);
        }
        self.hibernate_key::<S>(salt)
    }

    /// The key a user's files on the TaajFS volume `volume_id` are sealed
    /// with (K184, k184-2): derived from this ring's master key by
    /// `derive` - HKDF-SHA256, the kind (derive) then `VOLUME_LABEL` then
    /// the volume id. The same ring and volume always give the same key,
    /// so the user's files open at every log-in; a ring rewrapped under a
    /// new password keeps its master key, and so the key. Refused while
    /// locked.
    ///
    /// The second key derived from the master key, decided in review
    /// (k184-2, TheJat-WSL, mailbox 188): its kind is Derive, the
    /// hibernate key's Seal, and the kind is HKDF's info's first byte, so
    /// no salt can make one the other.
    pub fn volume_key<S: Suite>(&self, volume_id: &[u8]) -> Result<Secret, Error> {
        if volume_id.len() != VOLUME_ID {
            return Err(Error::Length);
        }
        let mut context = [0u8; VOLUME_LABEL.len() + VOLUME_ID];
        context[..VOLUME_LABEL.len()].copy_from_slice(VOLUME_LABEL);
        context[VOLUME_LABEL.len()..].copy_from_slice(volume_id);
        self.derive_from_master::<S>(Kind::Derive, &context)
    }

    /// The key a `keyd-volume` slot of the TaajFS volume `volume_id` is
    /// wrapped under (K184, k184-rest-2): derived from this ring's master
    /// key - HKDF-SHA256, the kind (seal) then `VOLUME_WRAP_LABEL` then
    /// the id. The system ring's, in keyd only: made for one WrapVolume or
    /// UnwrapVolume and wiped after. The same ring and volume always give
    /// the same key; a rewrapped ring keeps it. Refused while locked.
    pub fn volume_wrap_key<S: Suite>(&self, volume_id: &[u8]) -> Result<Secret, Error> {
        if volume_id.len() != VOLUME_ID {
            return Err(Error::Length);
        }
        let mut context = [0u8; VOLUME_WRAP_LABEL.len() + VOLUME_ID];
        context[..VOLUME_WRAP_LABEL.len()].copy_from_slice(VOLUME_WRAP_LABEL);
        context[VOLUME_WRAP_LABEL.len()..].copy_from_slice(volume_id);
        self.derive_from_master::<S>(Kind::Seal, &context)
    }

    /// `derive` from the master key: private, called three times - by
    /// `hibernate_key`, `volume_key` and `volume_wrap_key` (see there).
    fn derive_from_master<S: Suite>(&self, kind: Kind, context: &[u8]) -> Result<Secret, Error> {
        let mut derived = Secret { bytes: [0; SECRET_MAX], length: kind.secret_length() };
        self.derive_from_master_into::<S>(kind, context, &mut derived)?;
        Ok(derived)
    }

    /// The same, into `out` where it lies (keyd-lock-1's fourth review).
    /// The one derivation straight from the master key.
    fn derive_from_master_into<S: Suite>(&self, kind: Kind, context: &[u8], out: &mut Secret) -> Result<(), Error> {
        derive_into::<S>(self.master()?, kind, context, out)
    }

    /// The master key forgotten (wiped).
    pub fn lock(&mut self) {
        self.master = None;
    }

    fn master(&self) -> Result<&Secret, Error> {
        self.master.as_ref().ok_or(Error::Locked)
    }

    /// A new key of `kind`, kept as `name`; refused if one is kept by that
    /// name already. Returns its secret, to be used.
    pub fn make_kept<S: Suite>(&self, name: &str, kind: Kind, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<Secret, Error> {
        self.check_new(name, storage)?;
        let secret = make_for(kind, random)?;
        self.keep::<S>(name, kind, &secret, storage, random)?;
        Ok(secret)
    }

    /// A key given from outside - `secret`, 32 bytes - kept as `name`, of
    /// `kind`, sealed as `make_kept` seals the keys it makes (K184: a
    /// volume's key, made where the volume was made, taken into the ring
    /// so that the file it came in can go). Refused if one is kept by
    /// that name already, and LENGTH if `secret` is not as long as its
    /// kind's secrets (a `SignHybrid` key's are 64 bytes).
    pub fn import_kept<S: Suite>(&self, name: &str, kind: Kind, secret: &Secret, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        // And a P-256 key's 32 bytes must be a private key: 1 to n - 1.
        if !fits(kind, secret) {
            return Err(Error::Length);
        }
        self.check_new(name, storage)?;
        self.keep::<S>(name, kind, secret, storage, random)
    }

    /// Whether a new key may be kept as `name`: a valid name, the ring
    /// unlocked, none by that name, room for one more.
    fn check_new(&self, name: &str, storage: &mut dyn Storage) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        self.master()?;
        if storage.read(&key_path(&self.directory, name))?.is_some() {
            return Err(Error::Exists);
        }
        if self.names(storage)?.len() >= KEPT_MAX {
            return Err(Error::Full);
        }
        Ok(())
    }

    /// `secret` written as the kept key `name`: sealed under the master
    /// key, bound to its kind and name.
    fn keep<S: Suite>(&self, name: &str, kind: Kind, secret: &Secret, storage: &mut dyn Storage, random: &mut dyn Random) -> Result<(), Error> {
        let master = self.master()?;
        let sealed = seal::<S>(master, &key_aad(kind, name), secret.bytes(), random)?;
        let mut file = Vec::with_capacity(9 + sealed.len());
        file.extend_from_slice(KEY_MAGIC);
        file.push(kind as u8);
        file.extend_from_slice(&sealed);
        storage.write(&key_path(&self.directory, name), &file)
    }

    /// The kept key `name`: its kind and secret.
    pub fn open_kept<S: Suite>(&self, name: &str, storage: &mut dyn Storage) -> Result<(Kind, Secret), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        let master = self.master()?;
        let file = storage.read(&key_path(&self.directory, name))?.ok_or(Error::NoSuch)?;
        if file.len() < 9 || &file[..8] != KEY_MAGIC {
            return Err(Error::Damaged);
        }
        // Its length is its kind's: 32 secret bytes, or 64 for SignHybrid.
        let kind = Kind::from_u8(file[8]).ok_or(Error::Damaged)?;
        if file.len() != 9 + kind.secret_length() + SEALED_EXTRA {
            return Err(Error::Damaged);
        }
        let mut bytes = match open::<S>(master, &key_aad(kind, name), &file[9..]) {
            Ok(bytes) => bytes,
            // Under this ring's master key, a seal that does not open is
            // a file changed, renamed or from another ring.
            Err(_) => return Err(Error::Damaged),
        };
        let secret = Secret::of(&bytes).filter(|secret| fits(kind, secret)).ok_or(Error::Damaged);
        crypto::ct::wipe(&mut bytes);
        Ok((kind, secret?))
    }

    /// The kept key `name` removed from the disk. (Its channels already
    /// given keep working until closed: they hold its secret.)
    pub fn forget(&self, name: &str, storage: &mut dyn Storage) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        self.master()?;
        let path = key_path(&self.directory, name);
        if storage.read(&path)?.is_none() {
            return Err(Error::NoSuch);
        }
        storage.remove(&path)
    }

    /// The names of the kept keys, sorted.
    pub fn names(&self, storage: &mut dyn Storage) -> Result<Vec<String>, Error> {
        self.master()?;
        let mut names: Vec<String> = storage
            .list(&self.directory)?
            .into_iter()
            .filter_map(|file| file.strip_suffix(".key").filter(|name| valid_name(name)).map(String::from))
            .collect();
        names.sort();
        Ok(names)
    }
}

/// keyring.host (keyhost-1, K185 step 7): the machine's sshd's narrow
/// channel. The kept keys it reaches are the system ring's signing keys
/// whose names start with this - the host keys - and nothing else.
pub const HOST_PREFIX: &str = "host.";

/// The names of the kept keys that sign memory objects (kernel-keyring-1,
/// M4): the kernel's signing keys, kept in the system ring. Only a key
/// opened or made on keyring.admin by such a name takes SignMemory.
pub const KERNEL_PREFIX: &str = "kernel.";

/// The most a SignMemory signs (kernel-keyring-1): keyd copies it into
/// its own memory first, so it is bounded. A kernel is about 12 MB.
pub const SIGN_MEMORY_MAX: u64 = 64 << 20;

/// Whether a kept key named `name`, opened or made on keyring.admin, may
/// sign memory objects (kernel-keyring-1): a valid name after `kernel.`.
pub fn signs_memory(name: &str) -> bool {
    name.len() > KERNEL_PREFIX.len() && name.starts_with(KERNEL_PREFIX) && valid_name(name)
}

/// The names of the P-256 host keys (ssh-ecdsa-1): `host.ecdsa-...`, as
/// sshd's `host.ecdsa-sha2-nistp256`. Every other host key is Ed25519.
pub const HOST_P256_PREFIX: &str = "host.ecdsa-";

/// Whether `name` is a host key's: a valid name after `host.`.
pub fn host_key_name(name: &str) -> bool {
    name.len() > HOST_PREFIX.len() && name.starts_with(HOST_PREFIX) && valid_name(name)
}

/// The one kind a host key named `name` may be (ssh-ecdsa-1): a P-256
/// signing key for a name starting HOST_P256_PREFIX, else an Ed25519 one.
/// The name fixes the kind, so whoever holds keyring.host is never handed
/// a key of a kind it did not name - an ECDSA key where sshd expects its
/// Ed25519 key, or the other way round.
pub fn host_key_kind(name: &str) -> Kind {
    if name.starts_with(HOST_P256_PREFIX) {
        Kind::SignP256
    } else {
        Kind::Sign
    }
}

/// Whether keyring.host may open or make the kept key `name` of `kind`: a
/// host key's name, and the kind that name fixes (`host_key_kind`) - an
/// Ed25519 signing key, or a P-256 one named `host.ecdsa-*`. A hybrid key
/// is never one: SSH's host key signs the exchange hash itself, and a
/// hybrid key signs only signature blocks.
pub fn host_key_allowed(name: &str, kind: Kind) -> bool {
    // `host.ecdsa-` alone names no key of either kind.
    host_key_name(name) && name != HOST_P256_PREFIX && kind == host_key_kind(name)
}

/// The longest message a host key signs (keyhost-1): SSH's exchange hash
/// H is a hash's output - 32 bytes for curve25519-sha256, 64 for a
/// SHA-512 exchange. Anything longer is not an exchange hash, and is
/// refused rather than recorded.
pub const HOST_SIGNED_MAX: usize = 64;
/// How many signed messages keyd remembers at once. An SSH connection's
/// key exchange signs one H; 256 in the record's 2 minutes is far more
/// than sshd's connection limit lets happen.
pub const HOST_RECORDS: usize = 256;

/// One message a host key signed, and when.
#[derive(Clone, Copy)]
struct Record {
    at: u64,
    length: u8,
    bytes: [u8; HOST_SIGNED_MAX],
}

/// What host keys signed lately (keyhost-1, K185 step 7, T4): logind asks
/// keyd whether an SSH session id - the first exchange hash H, which the
/// host key signs - was signed just now (`Fresh`). A proof captured before
/// a restart of logind is then refused, as its H was signed long ago.
///
/// Bounded and allocated at the start: HOST_RECORDS records, each kept
/// `keep` ticks. When all are in use the oldest is dropped, and a later
/// `fresh` for it says no - the check fails closed, never open. Nothing is
/// kept on disk, so a restarted keyd says no to every one.
pub struct HostSigned {
    records: Vec<Option<Record>>,
    keep: u64,
    /// Live records dropped to make room, since the start: for keyd's log.
    pub dropped: u64,
}

impl HostSigned {
    /// The record, its room taken now; a record lives `keep` ticks.
    pub fn new(keep: u64) -> HostSigned {
        HostSigned { records: alloc::vec![None; HOST_RECORDS], keep, dropped: 0 }
    }

    fn live(&self, record: &Record, now: u64) -> bool {
        now.saturating_sub(record.at) < self.keep
    }

    /// `message`, signed at tick `now`, recorded: false, and nothing
    /// recorded, if it is empty or longer than HOST_SIGNED_MAX - keyd
    /// refuses to sign those through a host key. A free or expired room
    /// is taken first; with none, the oldest record goes.
    pub fn record(&mut self, message: &[u8], now: u64) -> bool {
        if message.is_empty() || message.len() > HOST_SIGNED_MAX {
            return false;
        }
        let mut bytes = [0u8; HOST_SIGNED_MAX];
        bytes[..message.len()].copy_from_slice(message);
        let record = Record { at: now, length: message.len() as u8, bytes };
        let free = self.records.iter().position(|room| room.as_ref().is_none_or(|old| !self.live(old, now)));
        let at = match free {
            Some(at) => at,
            None => {
                self.dropped += 1;
                // Full of live records: the oldest. (`min_by_key` takes
                // the first of equals: any of them would do.)
                self.records.iter().enumerate().min_by_key(|(_, room)| room.map_or(0, |old| old.at)).map_or(0, |(at, _)| at)
            }
        };
        self.records[at] = Some(record);
        true
    }

    /// Whether `message` was recorded in the last `keep` ticks - and, if
    /// so, its record used up: a second ask is no, as is one for a message
    /// never signed, expired or dropped. Every record of those bytes goes
    /// (a message signed twice is fresh once), and expired ones are
    /// cleared on the way.
    pub fn fresh(&mut self, message: &[u8], now: u64) -> bool {
        let mut found = false;
        let keep = self.keep;
        for room in self.records.iter_mut() {
            let Some(record) = room else { continue };
            if now.saturating_sub(record.at) >= keep {
                *room = None;
            } else if &record.bytes[..usize::from(record.length)] == message {
                found = true;
                *room = None;
            }
        }
        found
    }
}

/// keyring.bluetooth (bt-keyring-1, K219): btd's narrow channel, for its
/// bond table across boots. The kept keys it reaches are the system
/// ring's sealing keys whose names start with this, and nothing else.
pub const BLUETOOTH_PREFIX: &str = "bluetooth.";

/// Whether keyring.bluetooth may open or make the kept key `name` of
/// `kind`: a valid name after `bluetooth.`, and a sealing key.
pub fn bluetooth_key_allowed(name: &str, kind: Kind) -> bool {
    name.len() > BLUETOOTH_PREFIX.len() && name.starts_with(BLUETOOTH_PREFIX) && valid_name(name) && kind == Kind::Seal
}

/// Why keyd refuses `message` on keyring.bluetooth (bt-keyring-1), or
/// None if it answers it there - as on keyring.admin, about the system
/// ring alone: Ping, Version and State; WaitUnlocked for the ring, or for
/// a Bluetooth key by name; Open of a `bluetooth.*` name (keyd then
/// refuses a key of another kind, WRONG_KIND); Make of a sealing key by
/// such a name. Everything else is refused: a key for the moment (Make
/// with no name), another name or kind, and every other request -
/// keyring.admin's (List, Forget, Unlock, Lock, Import, the TPM's, Fresh,
/// the volumes'), and those that reach a user's ring (Session, Join,
/// Rewrap, Retire, VolumeKey). A key's own requests on it are not a key.
pub fn bluetooth_refuses(message: &[u8]) -> Option<&'static [u8]> {
    seal_channel_refuses(
        message,
        bluetooth_key_allowed,
        b"keyring.bluetooth opens, makes and waits for a Bluetooth key alone: a sealing key named bluetooth.*",
        b"not a request on keyring.bluetooth: it opens or makes a Bluetooth key, and waits for the ring, alone",
    )
}

/// What a narrow sealing channel (keyring.bluetooth, keyring.wifi)
/// answers: Ping, Version, State; WaitUnlocked for the ring or an
/// allowed name; Open of an allowed name; Make of an allowed sealing
/// key. `narrow` for another name or kind, `other` for anything else.
fn seal_channel_refuses(message: &[u8], allowed: fn(&str, Kind) -> bool, narrow: &'static [u8], other: &'static [u8]) -> Option<&'static [u8]> {
    use protocols::keyring::{Make, Open, Request, WaitUnlocked};
    match Request::decode(message) {
        Some(Request::Ping(_) | Request::Version(_) | Request::State(_)) => None,
        Some(Request::WaitUnlocked(WaitUnlocked { name })) if name.is_empty() || allowed(name, Kind::Seal) => None,
        Some(Request::Open(Open { name })) if allowed(name, Kind::Seal) => None,
        Some(Request::Make(Make { kind, name })) if Kind::from_u8(kind).is_some_and(|kind| allowed(name, kind)) => None,
        Some(Request::WaitUnlocked(_) | Request::Open(_) | Request::Make(_)) => Some(narrow),
        _ => Some(other),
    }
}

/// Why keyd refuses `message` on the channel of a key opened or made on
/// keyring.bluetooth (bt-keyring-1), or None: it seals and unseals, and
/// Describe says its kind alone (keyd leaves out whether it is kept).
/// No Derive, Sign, Public, SignBlock or SignMemory - nor anything else.
pub fn bluetooth_key_refuses(message: &[u8]) -> Option<&'static [u8]> {
    seal_key_refuses(message, b"a key had on keyring.bluetooth seals and unseals alone")
}

fn seal_key_refuses(message: &[u8], why: &'static [u8]) -> Option<&'static [u8]> {
    use protocols::keyring::Request;
    match Request::decode(message) {
        Some(Request::Seal(_) | Request::Unseal(_) | Request::Describe(_)) => None,
        _ => Some(why),
    }
}

/// keyring.wireguard (wireguard-1): the wireguard service's narrow
/// channel, for its tunnels' keys across boots - each tunnel's private
/// key and preshared keys sealed under `wireguard.keys` into
/// /var/wireguard/NAME.key - as keyring.bluetooth is btd's. The kept keys
/// it reaches are the system ring's sealing keys whose names start with
/// this, and nothing else.
pub const WIREGUARD_PREFIX: &str = "wireguard.";

/// Whether keyring.wireguard may open or make the kept key `name` of
/// `kind`: a valid name after `wireguard.`, and a sealing key.
pub fn wireguard_key_allowed(name: &str, kind: Kind) -> bool {
    name.len() > WIREGUARD_PREFIX.len() && name.starts_with(WIREGUARD_PREFIX) && valid_name(name) && kind == Kind::Seal
}

/// Why keyd refuses `message` on keyring.wireguard (wireguard-1), or
/// None if it answers it there: as `bluetooth_refuses`, for a sealing
/// key named wireguard.*.
pub fn wireguard_refuses(message: &[u8]) -> Option<&'static [u8]> {
    seal_channel_refuses(
        message,
        wireguard_key_allowed,
        b"keyring.wireguard opens, makes and waits for a WireGuard key alone: a sealing key named wireguard.*",
        b"not a request on keyring.wireguard: it opens or makes a WireGuard key, and waits for the ring, alone",
    )
}

/// Why keyd refuses `message` on the channel of a key opened or made on
/// keyring.wireguard (wireguard-1), or None: it seals and unseals, and
/// Describe says its kind alone.
pub fn wireguard_key_refuses(message: &[u8]) -> Option<&'static [u8]> {
    seal_key_refuses(message, b"a key had on keyring.wireguard seals and unseals alone")
}

/// keyring.wifi (k218-wifi-1, K218): wlan's narrow channel, for the
/// Wi-Fi networks it keeps across boots (their passphrases) - as
/// keyring.bluetooth is btd's. The kept keys it reaches are the system
/// ring's sealing keys whose names start with this, and nothing else.
pub const WIFI_PREFIX: &str = "wifi.";

/// The kept keys of Enterprise Wi-Fi networks' client certificates
/// (k218-eap-1): signing keys named so - Ed25519, or since version 15
/// (k218-eap-2) ECDSA P-256 - imported on keyring.admin (`keyring import
/// sign wifi.eap.NAME FILE`, or `sign-p256`), which wlan opens on
/// keyring.wifi to sign TLS's CertificateVerify with - the key itself
/// never leaves keyd.
pub const WIFI_EAP_PREFIX: &str = "wifi.eap.";

/// Whether a key of `kind` may be an Enterprise network's client
/// certificate's key: Ed25519 (2) or, since version 15, P-256 (5) - the
/// two a TLS 1.3 client's CertificateVerify is signed with here.
pub fn wifi_signs(kind: Kind) -> bool {
    matches!(kind, Kind::Sign | Kind::SignP256)
}

/// Whether keyring.wifi may open or make the kept key `name` of `kind`:
/// a valid name after `wifi.`, and a sealing key - or, named
/// `wifi.eap.*` (k218-eap-1), a signing key (`wifi_signs`).
pub fn wifi_key_allowed(name: &str, kind: Kind) -> bool {
    let named = name.len() > WIFI_PREFIX.len() && name.starts_with(WIFI_PREFIX) && valid_name(name);
    // (`wifi.eap.` itself is no key's name.)
    let eap = name.starts_with(WIFI_EAP_PREFIX);
    named && if eap { wifi_signs(kind) && name.len() > WIFI_EAP_PREFIX.len() } else { kind == Kind::Seal }
}

/// The role string of a TLS 1.3 client's CertificateVerify (RFC 8446,
/// 4.4.3).
pub const CLIENT_VERIFY_ROLE: &[u8] = b"TLS 1.3, client CertificateVerify";

/// Whether `data` is what a TLS 1.3 client's CertificateVerify signs
/// (RFC 8446, 4.4.3): 64 spaces, `CLIENT_VERIFY_ROLE`, a zero byte, then
/// a transcript hash of SHA-256's or SHA-384's size - and nothing else
/// (k218-eap-2). The only bytes a client certificate's key had on
/// keyring.wifi signs: so a holder of wlan's channel cannot have keyd
/// sign anything for another protocol with it (a server's
/// CertificateVerify, an SSH session id, a document), and what is signed
/// is of a bounded length.
pub fn is_client_certificate_verify(data: &[u8]) -> bool {
    const SPACES: usize = 64;
    let head = SPACES + CLIENT_VERIFY_ROLE.len() + 1;
    data.len() > head
        && matches!(data.len() - head, 32 | 48)
        && data[..SPACES].iter().all(|&b| b == b' ')
        && &data[SPACES..SPACES + CLIENT_VERIFY_ROLE.len()] == CLIENT_VERIFY_ROLE
        && data[head - 1] == 0
}

/// Why keyd refuses `message` on keyring.wifi (k218-wifi-1), or None:
/// keyring.bluetooth's rules (`bluetooth_refuses`) for `wifi.*` names;
/// and since k218-eap-1 Open and WaitUnlocked of a client certificate's
/// signing key `wifi.eap.*` - never Make of one (it is imported on
/// keyring.admin, made elsewhere with its certificate).
pub fn wifi_refuses(message: &[u8]) -> Option<&'static [u8]> {
    use protocols::keyring::{Open, Request, WaitUnlocked};
    let signing = |name: &str| wifi_key_allowed(name, Kind::Sign);
    match Request::decode(message) {
        Some(Request::Open(Open { name }) | Request::WaitUnlocked(WaitUnlocked { name })) if signing(name) => None,
        _ => seal_channel_refuses(
            message,
            |name, kind| kind == Kind::Seal && wifi_key_allowed(name, kind),
            b"keyring.wifi opens, makes and waits for a Wi-Fi key alone: a sealing key named wifi.*, or a client certificate's signing key named wifi.eap.* (opened, not made)",
            b"not a request on keyring.wifi: it opens or makes a Wi-Fi key, and waits for the ring, alone",
        ),
    }
}

/// Why keyd refuses `message` on the channel of a key of `kind` had on
/// keyring.wifi, or None: a sealing key seals and unseals alone; a
/// client certificate's signing key (k218-eap-1) signs and says its
/// public key alone - and since version 15 (k218-eap-2) signs a TLS 1.3
/// client's CertificateVerify content alone (`is_client_certificate_verify`).
pub fn wifi_key_refuses(message: &[u8], kind: Kind) -> Option<&'static [u8]> {
    use protocols::keyring::{Request, Sign};
    if !wifi_signs(kind) {
        return seal_key_refuses(message, b"a key had on keyring.wifi seals and unseals alone");
    }
    match Request::decode(message) {
        Some(Request::Sign(Sign { data })) if is_client_certificate_verify(data) => None,
        Some(Request::Sign(_)) => Some(b"a client certificate's key had on keyring.wifi signs a TLS 1.3 client CertificateVerify alone"),
        Some(Request::Public(_) | Request::Describe(_)) => None,
        _ => Some(b"a client certificate's key had on keyring.wifi signs alone"),
    }
}

/// What keyd does with a Rewrap of a user's ring (users-4; keyd-lock-1's
/// review, bug 2), by whether keyd holds it unlocked and how many session
/// channels hold it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RewrapAnswer {
    /// Unlocked: wrapped again under the new password.
    Rewrap,
    /// No session of theirs: LOCKED (or NO_SUCH) - the log-in then sets
    /// the ring aside, as a reset of a logged-out user's password does.
    NotLive,
    /// Locked while a session holds it (its screen lock): REFUSED - the
    /// log-in tells the administrator to unlock that screen first.
    LiveLocked,
}

pub fn rewrap_answer(unlocked: bool, channels: u32) -> RewrapAnswer {
    match (unlocked, channels) {
        (true, _) => RewrapAnswer::Rewrap,
        (false, 0) => RewrapAnswer::NotLive,
        (false, _) => RewrapAnswer::LiveLocked,
    }
}

/// What keyd said to `passwd`'s Rewrap with the new password.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RewrapSaid {
    /// OK: the ring opens with the new password now.
    Rewrapped,
    /// REFUSED: a live session's screen lock keeps it locked.
    Refused,
    /// LOCKED: no session of theirs - set aside once the list is written.
    NotLive,
    /// NO_SUCH: they have no ring.
    NoRing,
    /// keyd answered it with another refusal (its disk, a length):
    /// nothing changed.
    Failed,
    /// Sent, and no answer: the ring may follow the new password.
    Unknown,
    /// No keyring.admin here: passwd stops.
    NoKeyd,
}

/// How `passwd` ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PasswdDone {
    /// Nothing written: the ring cannot follow now (`RewrapSaid::Refused`
    /// or `Failed`), or the list could not be written and the ring was not
    /// touched.
    NothingChanged(RewrapSaid),
    /// The password changed, and the ring: rewrapped, set aside (true:
    /// done, false: could not be), or there is none.
    Changed(RingAfter),
    /// The ring opens with the new password, but the list could not be
    /// written: the old password is still the log-in's. `passwd` again
    /// (the ring follows any password it sets) mends it.
    RingAheadOfList,
    /// keyd did not answer the Rewrap: the ring may or may not follow
    /// the new password; nothing else written.
    Unknown,
    /// As `RingAheadOfList`, for a ring no session holds (its owner
    /// logged out): `passwd` again with the same new password mends it
    /// (fifth review).
    LoggedOutRingAheadOfList,
    /// No session held the ring, and the new password could not be tried
    /// on it (keyd refused the Session for another reason than a wrong
    /// password: too soon after one, its table full, its disk, no
    /// answer): nothing written, the ring kept (fourth review).
    NotTried,
}

/// What trying the new password on a ring no session holds said
/// (keyd-lock-1's fourth review): only a real wrong password (FORGED)
/// lets `passwd` set the ring aside.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RingTry {
    /// The Session unlocked it: the new password opens it already.
    Opens,
    /// FORGED: the new password does not open it.
    Forged,
    /// DAMAGED: no password opens it (undecodable, its parameters bad, a
    /// check failing) - set aside as for FORGED (fifth review).
    Damaged,
    /// Refused for anything else, or no answer: not known.
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RingAfter {
    Rewrapped,
    SetAside(bool),
    /// Damaged - no password opens it - and set aside (true: done).
    DamagedSetAside(bool),
    /// No session held it, but the new password opens it already (a
    /// Rewrap before a cut, passwd run again after the logout): kept.
    FollowsAlready,
    None,
}

/// `passwd NAME`'s order (keyd-lock-1's second review, bug 2): the ring
/// first, wrapped under the new password while a session holds it
/// unlocked - then the password list and slot (`write`), and only for a
/// ring no session holds, setting it aside (`retire`) after the list is
/// written. A screen lock at any moment before the Rewrap makes it
/// REFUSED, and then nothing is written: there is no state where the list
/// has the new password and a live ring opens only with the old.
pub fn passwd(rewrap: &mut dyn FnMut() -> RewrapSaid, write: &mut dyn FnMut() -> bool, opens: &mut dyn FnMut() -> RingTry, retire: &mut dyn FnMut() -> bool) -> PasswdDone {
    match rewrap() {
        RewrapSaid::Rewrapped if write() => PasswdDone::Changed(RingAfter::Rewrapped),
        RewrapSaid::Rewrapped => PasswdDone::RingAheadOfList,
        // No session: the new password tried on the ring first, before
        // anything is written. One it opens already (a Rewrap before a
        // cut, mended after the logout) is kept (third review, bug 1);
        // only a real wrong password (FORGED) sets it aside - a Session
        // refused for anything else (too soon after a wrong password, a
        // full table, keyd's disk, no answer) says nothing about the
        // password, and nothing is written (fourth review).
        RewrapSaid::NotLive => match opens() {
            RingTry::Opens if write() => PasswdDone::Changed(RingAfter::FollowsAlready),
            RingTry::Opens => PasswdDone::LoggedOutRingAheadOfList,
            RingTry::Forged if write() => PasswdDone::Changed(RingAfter::SetAside(retire())),
            RingTry::Forged => PasswdDone::NothingChanged(RewrapSaid::NotLive),
            // No password opens a damaged ring: set aside as for a
            // wrong one, said as damaged (fifth review).
            RingTry::Damaged if write() => PasswdDone::Changed(RingAfter::DamagedSetAside(retire())),
            RingTry::Damaged => PasswdDone::NothingChanged(RewrapSaid::NotLive),
            RingTry::Other => PasswdDone::NotTried,
        },
        RewrapSaid::Unknown => PasswdDone::Unknown,
        RewrapSaid::NoRing if write() => PasswdDone::Changed(RingAfter::None),
        said => PasswdDone::NothingChanged(said),
    }
}

/// Session unlocked user N's ring, but its channel could not be made
/// (keyd holds as many as it may): whether keyd locks the ring again.
pub fn relock_after_refused_session(was_unlocked: bool, channels: u32) -> bool {
    !was_unlocked || channels == 0
}

/// What keyd keeps for a hibernation while a user's ring is locked with
/// their screen (keyd-lock-1's review, point 5; public since
/// k180-hib-1): at the lock keyd picks a salt of its own, derives K_lock
/// - the key `Ring::hibernate_key` gives for that salt - and from it two
/// key pairs (`lock_secrets`): an X25519 one and an ML-KEM-768 one. It
/// keeps the salt and the two public halves only; K_lock and both
/// private halves are wiped before the ring is locked. A hibernate while
/// the screen is locked seals its image to the public halves
/// (`hibernate_seal_to`), and only the ring unlocked by the user's
/// password derives K_lock again, and with it the private halves
/// (`hibernate_unseal`) - so nothing in a locked machine's memory opens
/// an image written during the lock. Until k180-hib-1 K_lock itself was
/// kept here: a memory read of keyd while locked gave the key to every
/// image of that lock (keyd-lock-1's Not done).
///
/// Both halves, not X25519 alone: the public keys are in keyd's memory,
/// and so in every image of the lock (sealed); someone who learns them
/// and keeps the disk could, with a quantum computer, solve X25519 from
/// them and the image's ephemeral key. ML-KEM-768 (mlkem-native through
/// `Chosen`, the user's decision of 2026-12-29) has no such shortcut, and
/// X25519 stays for the day ML-KEM is found wanting: the image's K needs
/// both shared secrets (`lock_combine`).
pub struct HeldHibernate {
    salt: [u8; HIBERNATE_SALT],
    x25519: [u8; 32],
    mlkem: [u8; crypto::mlkem::EK],
}

/// HibernateUser's answer's data while the ring is locked with its
/// screen: the salt, the X25519 public key, the ML-KEM-768 encapsulation
/// key (1232 bytes).
pub const HELD_ANSWER: usize = HIBERNATE_SALT + 32 + crypto::mlkem::EK;
/// What an image sealed to the lock's public halves carries in its
/// header (`hibernate_seal_to`): the ephemeral X25519 public key, then
/// ML-KEM-768's ciphertext (1120 bytes; devices::hibernate::LOCK).
pub const LOCK_SEALED: usize = 32 + crypto::mlkem::CT;
/// HKDF's info for the lock's X25519 private key, from K_lock.
const LOCK_X25519_INFO: &[u8] = b"taaj hibernate lock x25519 v1";
/// HKDF's info for the lock's ML-KEM-768 seed (d, then z), from K_lock.
const LOCK_MLKEM_INFO: &[u8] = b"taaj hibernate lock ml-kem-768 v1";
/// HKDF's info's first bytes for the image's K from the two shared
/// secrets: then the ML-KEM ciphertext, the ephemeral X25519 public key
/// and the lock's X25519 public key (`lock_combine`).
const LOCK_COMBINE_INFO: &[u8] = b"taaj hibernate lock combine v1";

impl HeldHibernate {
    /// Made in `slot` from the unlocked `ring`, just before it is locked:
    /// the salt and the public halves filled where they are kept, never
    /// moved through a Result or an Option (keyd-lock-1's fourth review).
    /// K_lock is made in a Secret here and wiped as it goes (Secret's
    /// drop), the private halves in `lock_publics`. On an error the slot
    /// is None.
    pub fn hold_in<S: Suite>(slot: &mut Option<HeldHibernate>, ring: &Ring, random: &mut dyn Random) -> Result<(), Error> {
        *slot = None;
        let HeldHibernate { salt, x25519, mlkem } = slot.insert(HeldHibernate { salt: [0; HIBERNATE_SALT], x25519: [0; 32], mlkem: [0; crypto::mlkem::EK] });
        let mut k_lock = Secret { bytes: [0; SECRET_MAX], length: 32 };
        let made = random.fill(salt).and_then(|()| ring.hibernate_key_into::<S>(salt, &mut k_lock)).map(|()| lock_publics::<S>(k_lock.first(), x25519, mlkem));
        if made.is_err() {
            *slot = None;
        }
        made
    }

    /// Made from the unlocked `ring` (tests: moves what is kept).
    #[cfg(test)]
    pub fn hold<S: Suite>(ring: &Ring, random: &mut dyn Random) -> Result<HeldHibernate, Error> {
        let mut slot = None;
        Self::hold_in::<S>(&mut slot, ring, random)?;
        Ok(slot.expect("made"))
    }

    /// HibernateUser's answer's data while the ring is locked: the salt,
    /// then the public halves - `HELD_ANSWER` bytes, where an unlocked
    /// ring's is the key alone for the salt asked.
    pub fn answer(&self, reply: &mut Vec<u8>) {
        reply.extend_from_slice(&self.salt);
        reply.extend_from_slice(&self.x25519);
        reply.extend_from_slice(&self.mlkem);
    }
}

/// The lock's private halves from K_lock, put in `x25519` and `seed`
/// (ML-KEM-768's d then z): HKDF-SHA256 with no salt and an info of
/// their own each, so neither is K_lock nor the other.
fn lock_secrets<S: Suite>(k_lock: &[u8; 32], x25519: &mut [u8; 32], seed: &mut [u8; 64]) {
    // Neither can fail: 32 and 64 bytes are within 255 hashes.
    let _ = S::hkdf_sha256(&[], k_lock, LOCK_X25519_INFO, x25519);
    let _ = S::hkdf_sha256(&[], k_lock, LOCK_MLKEM_INFO, seed);
}

/// The lock's public halves from K_lock, put in `x25519` and `mlkem`;
/// the private halves made and wiped here.
fn lock_publics<S: Suite>(k_lock: &[u8; 32], x25519: &mut [u8; 32], mlkem: &mut [u8; crypto::mlkem::EK]) {
    let mut secret = [0u8; 32];
    let mut seed = [0u8; 64];
    lock_secrets::<S>(k_lock, &mut secret, &mut seed);
    *x25519 = S::x25519_public(&secret);
    // The decapsulation key is dropped (and wiped, its Drop) at once.
    let (_, ek) = S::mlkem768_keypair(&seed);
    *mlkem = ek;
    crypto::ct::wipe(&mut secret);
    crypto::ct::wipe(&mut seed);
}

/// K from the two shared secrets, into `k` (an X-Wing-like combiner,
/// on HKDF-SHA256 as the rest of the image's keys): the ML-KEM secret
/// then the X25519 one as the key material, and as the info a label of
/// its own, ML-KEM's ciphertext, the ephemeral X25519 public key and the
/// lock's - so K needs both secrets, and is bound to this image's
/// ciphertexts and to the lock it was sealed to.
fn lock_combine<S: Suite>(ss_mlkem: &[u8; 32], ss_x25519: &[u8; 32], sealed: &[u8; LOCK_SEALED], x25519_public: &[u8; 32], k: &mut [u8; 32]) {
    let mut ikm = [0u8; 64];
    ikm[..32].copy_from_slice(ss_mlkem);
    ikm[32..].copy_from_slice(ss_x25519);
    let mut info = Vec::with_capacity(LOCK_COMBINE_INFO.len() + LOCK_SEALED + 32);
    info.extend_from_slice(LOCK_COMBINE_INFO);
    info.extend_from_slice(&sealed[32..]);
    info.extend_from_slice(&sealed[..32]);
    info.extend_from_slice(x25519_public);
    // 32 bytes: within 255 hashes.
    let _ = S::hkdf_sha256(&[], &ikm, &info, k);
    crypto::ct::wipe(&mut ikm);
}

/// An image's K sealed to a lock's public halves (k180-hib-1), by
/// `hibernate` while the user's ring is locked with their screen: from
/// 64 random bytes (an ephemeral X25519 key, then ML-KEM's coins), K put
/// in `k` and what its header carries in `sealed`. crypto's BadKey for public
/// halves that are no keys - an ML-KEM key failing FIPS 203's check, or
/// an X25519 key of small order (a shared secret of zeros). Every
/// named secret here is wiped where it lies before it returns, on every
/// path; the `Suite` hands the shared secrets back by value, which can
/// leave copies on the stack (the journal's Not done). `random` is the
/// caller's to wipe.
pub fn hibernate_seal_to<S: Suite>(x25519: &[u8; 32], mlkem: &[u8; crypto::mlkem::EK], random: &[u8; 64], k: &mut [u8; 32], sealed: &mut [u8; LOCK_SEALED]) -> Result<(), crypto::Error> {
    let ephemeral: &[u8; 32] = random[..32].try_into().expect("32 bytes");
    let coins: &[u8; 32] = random[32..].try_into().expect("32 bytes");
    let (mut ss_mlkem, ciphertext) = S::mlkem768_encapsulate(mlkem, coins)?;
    let mut ss_x25519 = match S::x25519_shared(ephemeral, x25519) {
        Ok(shared) => shared,
        Err(error) => {
            crypto::ct::wipe(&mut ss_mlkem);
            return Err(error);
        }
    };
    sealed[..32].copy_from_slice(&S::x25519_public(ephemeral));
    sealed[32..].copy_from_slice(&ciphertext);
    lock_combine::<S>(&ss_mlkem, &ss_x25519, sealed, x25519, k);
    crypto::ct::wipe(&mut ss_mlkem);
    crypto::ct::wipe(&mut ss_x25519);
    Ok(())
}

/// An image's K opened from what its header carries (`sealed`) with
/// K_lock - keyd's key for the image's salt, given once the user's
/// password has unlocked their ring - into `k`. The private halves are
/// made here from K_lock and wiped. Never an error: a ciphertext that was
/// changed gives another ML-KEM secret (its implicit rejection), an
/// ephemeral X25519 key that was changed another X25519 secret (zeros
/// for one of small order, which `hibernate_seal_to` never writes) - and
/// so another K, which the image's header's tag then refuses, as it
/// refuses any other wrong key.
pub fn hibernate_unseal<S: Suite>(k_lock: &[u8; 32], sealed: &[u8; LOCK_SEALED], k: &mut [u8; 32]) {
    let mut secret = [0u8; 32];
    let mut seed = [0u8; 64];
    lock_secrets::<S>(k_lock, &mut secret, &mut seed);
    // The key pair kept whole and used through a reference: the
    // decapsulation key is dropped (and wiped, its Drop) where it lies, at
    // the block's end - binding it alone (`let (dk, _)`) or `drop(dk)`
    // would move it first, and could leave the moved-from copy.
    let mut ss_mlkem = {
        let pair = S::mlkem768_keypair(&seed);
        S::mlkem768_decapsulate(&pair.0, sealed[32..].try_into().expect("the ciphertext's bytes"))
    };
    crypto::ct::wipe(&mut seed);
    let public = S::x25519_public(&secret);
    let mut ss_x25519 = S::x25519(&secret, sealed[..32].try_into().expect("32 bytes"));
    crypto::ct::wipe(&mut secret);
    lock_combine::<S>(&ss_mlkem, &ss_x25519, sealed, &public, k);
    crypto::ct::wipe(&mut ss_mlkem);
    crypto::ct::wipe(&mut ss_x25519);
}

/// HibernateUser's answer while the ring is locked with its screen: the
/// kept salt, then the public halves (k180-hib-1), put in `reply`. Given
/// for every image of that lock (keyd-lock-1's third review): each image
/// seals its own K to them with fresh random bytes and has its own salt2
/// (`hibernate_image_key`), so a failed snapshot or write does not use
/// them up. False: nothing kept.
pub fn give_held(held: &mut Option<HeldHibernate>, reply: &mut Vec<u8>) -> bool {
    match held.as_ref() {
        Some(kept) => {
            kept.answer(reply);
            true
        }
        None => false,
    }
}

/// What was kept let go of (an unlock, the last session's end). Public
/// halves only since k180-hib-1, so nothing needs wiping; set to None in
/// place all the same (keyd-lock-1's third review, bug 2, when it held
/// K_lock), so a secret added to it later is not left in a moved copy.
pub fn drop_held(held: &mut Option<HeldHibernate>) {
    *held = None;
}

/// An image's key (keyd-lock-1's third review, MaK's salt2, mail 609):
/// HKDF-SHA256 of `k` (keyd's key, or the passphrase's) with the image's
/// own `salt2` as HKDF's salt and `info` (the header's,
/// `devices::hibernate::Header::image_info`). Every image draws a fresh
/// salt2, so no two images share a key - a retry, or a second image
/// after a resume, included - and ChaCha20-Poly1305's nonces (the
/// records' indexes) never repeat under one key.
pub fn hibernate_image_key<S: Suite>(k: &[u8], salt2: &[u8; HIBERNATE_SALT], info: &[u8], out: &mut [u8; 32]) -> Result<(), Error> {
    if k.len() != 32 {
        return Err(Error::Length);
    }
    S::hkdf_sha256(salt2, k, info, out).map_err(|_| Error::Length)
}

/// What keyd's answer to HibernateUser (or Hibernate) gave.
#[derive(Debug, PartialEq, Eq)]
pub enum HibernateAnswer {
    /// The key for the salt asked, put in the caller's `key`.
    Key,
    /// The ring is locked with its screen (k180-hib-1): the lock's salt
    /// and its public halves, to seal the image to (`hibernate_seal_to`).
    SealTo { salt: [u8; HIBERNATE_SALT], x25519: [u8; 32], mlkem: alloc::boxed::Box<[u8; crypto::mlkem::EK]> },
}

/// HibernateUser's answer's data, read by `hibernate`. 32 bytes: the key
/// for the salt `asked`, put in `key` (its caller's, wiped there - not
/// handed back by value, which would leave copies). `HELD_ANSWER` (a
/// ring locked with its screen, `HeldHibernate`): keyd's salt and the
/// lock's public halves - taken only when an image is being written
/// (`writing`): a resume must open the image with the salt in its
/// header. None for anything else.
pub fn hibernate_answer(data: &[u8], writing: bool, key: &mut [u8; 32]) -> Option<HibernateAnswer> {
    match data.len() {
        32 => {
            key.copy_from_slice(data);
            Some(HibernateAnswer::Key)
        }
        HELD_ANSWER if writing => {
            let (salt, rest) = data.split_at(HIBERNATE_SALT);
            let (x25519, mlkem) = rest.split_at(32);
            Some(HibernateAnswer::SealTo { salt: salt.try_into().ok()?, x25519: x25519.try_into().ok()?, mlkem: alloc::boxed::Box::new(mlkem.try_into().ok()?) })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
