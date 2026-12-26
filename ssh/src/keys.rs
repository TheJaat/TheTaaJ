//! Keys as OpenSSH keeps them in files: an Ed25519 private key
//! (`ssh-keygen -t ed25519`'s "OPENSSH PRIVATE KEY", PROTOCOL.key), a
//! public key's line (`ssh-ed25519 AAAA... comment`), and known_hosts
//! (sshd(8), "SSH_KNOWN_HOSTS FILE FORMAT"): a line per host, its names
//! as they are, as patterns with `*`, `?` and `!`, or hashed
//! (`|1|`, HashKnownHosts; ssh-hosts-1). ECDSA on P-256 too (ssh-ecdsa-1,
//! RFC 5656): `ecdsa-sha2-nistp256` public keys and signatures
//! (`PublicKey`), and its private key files (`any_private_key`). Not
//! here: keys with a passphrase (bcrypt-pbkdf), RSA and other curves.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crypto::hmac::hmac;
use crypto::sha1::Sha1;
use crypto::{ct, Suite};

use crate::wire::{self, Reader};

pub const ED25519: &str = "ssh-ed25519";
/// RFC 5656's ECDSA on P-256 with SHA-256 (ssh-ecdsa-1), and its curve's
/// name in the key blob.
pub const ECDSA_P256: &str = "ecdsa-sha2-nistp256";
pub const NISTP256: &str = "nistp256";

/// P-256's order n, big-endian: r and s of a signature are 1 to n - 1.
const P256_N: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63,
    0x25, 0x51,
];

/// A public key of either kind this crate speaks: Ed25519's 32 bytes, or
/// a P-256 point in SEC 1's uncompressed form, `04 || x || y`, on the
/// curve (checked whenever one is made from bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicKey {
    Ed25519([u8; 32]),
    P256([u8; 65]),
}

impl PublicKey {
    /// A key from its raw bytes: 32 are an Ed25519 key, 65 a P-256 point
    /// (as keyd's Public gives them, and login.remote carries them).
    /// None for any other length, or a point not on the curve.
    pub fn from_raw(raw: &[u8]) -> Option<PublicKey> {
        match raw.len() {
            32 => Some(PublicKey::Ed25519(raw.try_into().ok()?)),
            65 => p256_point(raw).map(PublicKey::P256),
            _ => None,
        }
    }

    /// The raw bytes `from_raw` takes.
    pub fn raw(&self) -> &[u8] {
        match self {
            PublicKey::Ed25519(key) => key,
            PublicKey::P256(point) => point,
        }
    }

    /// Its algorithm's name, as the key blob, the signature blob and
    /// USERAUTH_REQUEST name it.
    pub fn algorithm(&self) -> &'static str {
        match self {
            PublicKey::Ed25519(_) => ED25519,
            PublicKey::P256(_) => ECDSA_P256,
        }
    }

    /// The public key's blob: `string "ssh-ed25519", string key`, or
    /// RFC 5656 3.1's `string "ecdsa-sha2-nistp256", string "nistp256",
    /// string Q`.
    pub fn blob(&self) -> Vec<u8> {
        match self {
            PublicKey::Ed25519(key) => blob(key),
            PublicKey::P256(point) => {
                let mut out = Vec::new();
                wire::string(&mut out, ECDSA_P256.as_bytes());
                wire::string(&mut out, NISTP256.as_bytes());
                wire::string(&mut out, point);
                out
            }
        }
    }

    /// A key from its blob; None for another type, another curve, a point
    /// that is not one, or bytes after its end.
    pub fn from_blob(blob: &[u8]) -> Option<PublicKey> {
        let mut r = Reader::new(blob);
        let kind = r.string().ok()?;
        let key = if kind == ED25519.as_bytes() {
            PublicKey::Ed25519(r.fixed::<32>().ok()?)
        } else if kind == ECDSA_P256.as_bytes() {
            if r.string().ok()? != NISTP256.as_bytes() {
                return None;
            }
            PublicKey::P256(p256_point(r.string().ok()?)?)
        } else {
            return None;
        };
        r.end().ok()?;
        Some(key)
    }

    /// `ssh-ed25519 AAAA...` or `ecdsa-sha2-nistp256 AAAA...`.
    pub fn line(&self) -> String {
        format!("{} {}", self.algorithm(), base64(&self.blob()))
    }

    /// SHA-256 fingerprint as ssh-keygen -l shows it.
    pub fn fingerprint(&self) -> String {
        let digest = crypto::sha2::sha256(&self.blob());
        format!("SHA256:{}", base64(&digest).trim_end_matches('='))
    }

    /// A signature's blob (RFC 4253 6.6, RFC 5656 3.1.2): `string
    /// "ssh-ed25519", string signature`, or `string "ecdsa-sha2-nistp256",
    /// string (mpint r, mpint s)` from `raw`, r || s.
    pub fn signature_blob(&self, raw: &[u8; 64]) -> Vec<u8> {
        let mut out = Vec::new();
        wire::string(&mut out, self.algorithm().as_bytes());
        match self {
            PublicKey::Ed25519(_) => wire::string(&mut out, raw),
            PublicKey::P256(_) => {
                let mut inner = Vec::new();
                wire::mpint(&mut inner, &raw[..32]);
                wire::mpint(&mut inner, &raw[32..]);
                wire::string(&mut out, &inner);
            }
        }
        out
    }

    /// A signature blob by this kind of key back to its 64 raw bytes;
    /// None if it names another algorithm, or is not well formed: for
    /// ECDSA, two mpints in their shortest form (a zero byte only before a
    /// top bit), not negative, r and s each 1 to n - 1, nothing after.
    pub fn read_signature(&self, blob: &[u8]) -> Option<[u8; 64]> {
        let mut r = Reader::new(blob);
        if r.string().ok()? != self.algorithm().as_bytes() {
            return None;
        }
        let raw = match self {
            PublicKey::Ed25519(_) => r.fixed::<64>().ok()?,
            PublicKey::P256(_) => {
                let mut inner = Reader::new(r.string().ok()?);
                let mut raw = [0u8; 64];
                raw[..32].copy_from_slice(&p256_scalar(inner.string().ok()?)?);
                raw[32..].copy_from_slice(&p256_scalar(inner.string().ok()?)?);
                inner.end().ok()?;
                raw
            }
        };
        r.end().ok()?;
        Some(raw)
    }

    /// Whether `raw` is this key's signature of `message`: Ed25519's, or
    /// ECDSA's over SHA-256(`message`) (RFC 5656 6.2.1), through the
    /// suite. r and s out of 1 to n - 1 are refused here before it.
    pub fn verify<S: Suite>(&self, message: &[u8], raw: &[u8; 64]) -> bool {
        match self {
            PublicKey::Ed25519(key) => S::ed25519_verify(key, message, raw).is_ok(),
            PublicKey::P256(point) => {
                if !p256_in_range(&raw[..32]) || !p256_in_range(&raw[32..]) {
                    return false;
                }
                let xy: &[u8; 64] = point[1..].try_into().expect("65 bytes");
                let der = crypto::ecdsa::encode_der(raw);
                S::ecdsa_p256_verify(xy, &S::sha256(message), &der).is_ok()
            }
        }
    }
}

/// A P-256 point as SEC 1's uncompressed 65 bytes, on the curve.
fn p256_point(bytes: &[u8]) -> Option<[u8; 65]> {
    let point: [u8; 65] = bytes.try_into().ok()?;
    (point[0] == 4 && crypto::p256::EcPoint::from_bytes(&point[1..]).is_some()).then_some(point)
}

/// Whether 32 big-endian bytes are 1 to n - 1.
fn p256_in_range(value: &[u8]) -> bool {
    value.iter().any(|&b| b != 0) && value < &P256_N[..]
}

/// An ECDSA signature's r or s: an mpint in its shortest form, positive,
/// at most 32 bytes of number, 1 to n - 1; as 32 bytes.
fn p256_scalar(mpint: &[u8]) -> Option<[u8; 32]> {
    let digits = match mpint {
        // Zero (the empty mpint), or negative.
        [] => return None,
        [first, ..] if first & 0x80 != 0 => return None,
        // A zero byte is there only to keep a top bit from meaning minus.
        [0, second, ..] if second & 0x80 != 0 => &mpint[1..],
        [0, ..] => return None,
        _ => mpint,
    };
    if digits.len() > 32 {
        return None;
    }
    let mut out = [0u8; 32];
    out[32 - digits.len()..].copy_from_slice(digits);
    p256_in_range(&out).then_some(out)
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 (RFC 4648), with its padding.
pub fn base64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Base64 back to bytes, spaces and line ends passed over; None for
/// anything else that is not base64.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut bits = 0u32;
    let mut count = 0;
    let mut ended = false;
    for c in text.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            ended = true;
            continue;
        }
        if ended {
            return None;
        }
        let value = ALPHABET.iter().position(|&a| a == c)? as u32;
        bits = bits << 6 | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    // Leftover bits must be a partial sextet's zero fill, never a byte.
    (count < 6).then_some(out)
}

/// The public key's blob: `string "ssh-ed25519", string key`.
pub fn blob(public: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::new();
    wire::string(&mut out, ED25519.as_bytes());
    wire::string(&mut out, public);
    out
}

/// An Ed25519 key from its blob; None for another type or a bad blob.
pub fn from_blob(blob: &[u8]) -> Option<[u8; 32]> {
    let mut r = Reader::new(blob);
    if r.string().ok()? != ED25519.as_bytes() {
        return None;
    }
    let key = r.fixed::<32>().ok()?;
    r.end().ok()?;
    Some(key)
}

/// `ssh-ed25519 AAAA...`, as a public key's line and known_hosts have it.
pub fn public_line(public: &[u8; 32]) -> String {
    format!("{ED25519} {}", base64(&blob(public)))
}

/// SHA-256 fingerprint as ssh-keygen -l shows it: base64 without padding.
pub fn fingerprint(public: &[u8; 32]) -> String {
    let digest = crypto::sha2::sha256(&blob(public));
    format!("SHA256:{}", base64(&digest).trim_end_matches('='))
}

/// An identity: an Ed25519 private key. Wiped when dropped.
pub struct Identity {
    pub seed: [u8; 32],
    pub public: [u8; 32],
    pub comment: String,
}

impl Drop for Identity {
    fn drop(&mut self) {
        ct::wipe(&mut self.seed);
    }
}

impl core::fmt::Debug for Identity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Identity").field("public", &self.public).field("comment", &self.comment).finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyError {
    /// Not an OpenSSH private key file.
    NotAKey,
    /// One under a passphrase: not read here yet.
    Encrypted,
    /// A key, but not an Ed25519 one (`private_key`).
    NotEd25519,
    /// A key of a type not read here: neither Ed25519 nor ECDSA P-256.
    OtherType,
    /// Its checks fail: the two check words differ, or the public key
    /// in it is not the private key's.
    Damaged,
}

impl KeyError {
    pub fn describe(self) -> &'static str {
        match self {
            KeyError::NotAKey => "not an OpenSSH private key",
            KeyError::Encrypted => "a key under a passphrase, which this ssh cannot open yet",
            KeyError::NotEd25519 => "not an Ed25519 key (ssh-keygen -t ed25519)",
            KeyError::OtherType => "neither an Ed25519 nor an ECDSA P-256 key (ssh-keygen -t ed25519, or -t ecdsa -b 256)",
            KeyError::Damaged => "a damaged key: its checks fail",
        }
    }
}

const BEGIN: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
const END: &str = "-----END OPENSSH PRIVATE KEY-----";
const MAGIC: &[u8] = b"openssh-key-v1\0";

/// An unencrypted Ed25519 key, as `ssh-keygen -t ed25519 -N ''` writes
/// it; any other key is NotEd25519 (`any_private_key` takes ECDSA too).
pub fn private_key<S: Suite>(text: &str) -> Result<Identity, KeyError> {
    match any_private_key::<S>(text)? {
        PrivateKey::Ed25519(identity) => Ok(identity),
        PrivateKey::P256(_) => Err(KeyError::NotEd25519),
    }
}

/// A P-256 private key (ssh-ecdsa-1): the scalar d, 1 to n - 1, and its
/// point. Wiped when dropped.
pub struct P256Identity {
    pub private: [u8; 32],
    pub public: [u8; 65],
    pub comment: String,
}

impl Drop for P256Identity {
    fn drop(&mut self) {
        ct::wipe(&mut self.private);
    }
}

impl core::fmt::Debug for P256Identity {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("P256Identity").field("public", &self.public).field("comment", &self.comment).finish_non_exhaustive()
    }
}

impl P256Identity {
    /// From d, its point worked out (constant time, d's copy wiped);
    /// None for d out of 1 to n - 1.
    pub fn new(private: [u8; 32], comment: String) -> Option<P256Identity> {
        let mut identity = P256Identity { private, public: [0; 65], comment };
        let xy = crypto::ecdsa::public_p256(&identity.private).ok()?;
        identity.public[0] = 4;
        identity.public[1..].copy_from_slice(&xy);
        Some(identity)
    }
}

/// A private key file's key, of either kind.
#[derive(Debug)]
pub enum PrivateKey {
    Ed25519(Identity),
    P256(P256Identity),
}

/// An unencrypted OpenSSH private key (PROTOCOL.key), as
/// `ssh-keygen -t ed25519 -N ''` or `-t ecdsa -b 256 -N ''` writes it:
///
/// ```text
/// "openssh-key-v1\0"  string cipher ("none")  string kdf ("none")
/// string kdf options ("")  uint32 keys (1)  string public blob
/// string private part:  uint32 check  uint32 check  string type
///     Ed25519: string public (32)  string seed || public (64)
///     ECDSA:   string "nistp256"  string Q (65)  mpint d
///     string comment  padding 1, 2, 3...
/// ```
pub fn any_private_key<S: Suite>(text: &str) -> Result<PrivateKey, KeyError> {
    let text = text.trim();
    let inner = text.strip_prefix(BEGIN).and_then(|rest| rest.strip_suffix(END)).ok_or(KeyError::NotAKey)?;
    let mut bytes = unbase64(inner).ok_or(KeyError::NotAKey)?;
    let result = parse_private::<S>(&bytes);
    ct::wipe(&mut bytes);
    result
}

fn parse_private<S: Suite>(bytes: &[u8]) -> Result<PrivateKey, KeyError> {
    let rest = bytes.strip_prefix(MAGIC).ok_or(KeyError::NotAKey)?;
    let mut r = Reader::new(rest);
    let bad = |_| KeyError::NotAKey;
    let cipher = r.string().map_err(bad)?;
    let kdf = r.string().map_err(bad)?;
    let _options = r.string().map_err(bad)?;
    if cipher != b"none" || kdf != b"none" {
        return Err(KeyError::Encrypted);
    }
    if r.u32().map_err(bad)? != 1 {
        return Err(KeyError::NotAKey);
    }
    let public = PublicKey::from_blob(r.string().map_err(bad)?).ok_or(KeyError::OtherType)?;
    let private = r.string().map_err(bad)?;
    let mut p = Reader::new(private);
    let damaged = |_| KeyError::Damaged;
    if p.u32().map_err(damaged)? != p.u32().map_err(damaged)? {
        return Err(KeyError::Damaged);
    }
    if p.string().map_err(damaged)? != public.algorithm().as_bytes() {
        return Err(KeyError::Damaged);
    }
    let key = match public {
        PublicKey::Ed25519(public) => {
            let again = p.fixed::<32>().map_err(damaged)?;
            let both = p.string().map_err(damaged)?;
            let comment = String::from_utf8_lossy(p.string().map_err(damaged)?).into_owned();
            if both.len() != 64 {
                return Err(KeyError::Damaged);
            }
            let mut seed = [0u8; 32];
            seed.copy_from_slice(&both[..32]);
            let identity = Identity { seed, public, comment };
            ct::wipe(&mut seed);
            if again != public || both[32..] != public || S::ed25519_public(&identity.seed) != public {
                return Err(KeyError::Damaged);
            }
            PrivateKey::Ed25519(identity)
        }
        PublicKey::P256(public) => {
            if p.string().map_err(damaged)? != NISTP256.as_bytes() || p.string().map_err(damaged)? != public {
                return Err(KeyError::Damaged);
            }
            let mut d = p256_scalar(p.string().map_err(damaged)?).ok_or(KeyError::Damaged)?;
            let comment = String::from_utf8_lossy(p.string().map_err(damaged)?).into_owned();
            let identity = P256Identity::new(d, comment);
            ct::wipe(&mut d);
            match identity {
                Some(identity) if identity.public == public => PrivateKey::P256(identity),
                _ => return Err(KeyError::Damaged),
            }
        }
    };
    let padding = p.rest();
    if padding.iter().enumerate().any(|(i, &b)| b as usize != i + 1) {
        return Err(KeyError::Damaged);
    }
    Ok(key)
}

/// What signs for a key kept somewhere else (sshd-k7, T3; ssh-ecdsa-1):
/// keyd, through `keyring.host` for a host key or the user's `keyring`
/// for a user's key. The key never comes here; only the bytes to sign go
/// out, and their signature comes back.
pub trait Signer: Send {
    /// The algorithm its key is for: fixed, as the KEXINIT that lists it
    /// is sent before the key is first reached.
    fn algorithm(&self) -> &'static str;
    /// The public key. Asked at each use, just before `sign`: a signer
    /// that had to reach its key again may find another key, and what is
    /// sent must name the key that signed.
    fn public(&mut self) -> Option<PublicKey>;
    /// The signature of `data`, 64 raw bytes (Ed25519's, or ECDSA's
    /// r || s over SHA-256(`data`)), or None if it could not be made.
    fn sign(&mut self, data: &[u8]) -> Option<[u8; 64]>;
}

/// A key that signs: held here, or signing elsewhere. A host key
/// (`server::HostKey`) and the client's own key are both one.
pub enum Signing {
    /// An Ed25519 key held in this process (a key file, the tests).
    Seed(Identity),
    /// A P-256 key held in this process (ssh-ecdsa-1).
    P256(P256Identity),
    /// A key kept by another program, asked to sign (keyd).
    Signer(alloc::boxed::Box<dyn Signer>),
}

impl From<Identity> for Signing {
    fn from(identity: Identity) -> Signing {
        Signing::Seed(identity)
    }
}

impl From<P256Identity> for Signing {
    fn from(identity: P256Identity) -> Signing {
        Signing::P256(identity)
    }
}

impl From<PrivateKey> for Signing {
    fn from(key: PrivateKey) -> Signing {
        match key {
            PrivateKey::Ed25519(identity) => Signing::Seed(identity),
            PrivateKey::P256(identity) => Signing::P256(identity),
        }
    }
}

impl Signing {
    /// The algorithm the key is for.
    pub fn algorithm(&self) -> &'static str {
        match self {
            Signing::Seed(_) => ED25519,
            Signing::P256(_) => ECDSA_P256,
            Signing::Signer(signer) => signer.algorithm(),
        }
    }

    /// The public key: one held here, or the signer's now - None if it
    /// has none, or one of another algorithm than it said.
    pub fn public(&mut self) -> Option<PublicKey> {
        let algorithm = self.algorithm();
        match self {
            Signing::Seed(identity) => Some(PublicKey::Ed25519(identity.public)),
            Signing::P256(identity) => Some(PublicKey::P256(identity.public)),
            Signing::Signer(signer) => signer.public().filter(|key| key.algorithm() == algorithm),
        }
    }

    /// `data` signed by the key whose public key is `public`. A signer's
    /// signature is checked against it before it is used: one made by
    /// another key (reached again in between), or not a signature at
    /// all, is None - nothing the other side would refuse is sent.
    pub fn sign<S: Suite>(&mut self, public: &PublicKey, data: &[u8]) -> Option<[u8; 64]> {
        match self {
            Signing::Seed(identity) => Some(S::ed25519_sign(&identity.seed, data)),
            Signing::P256(identity) => S::ecdsa_p256_sign(&identity.private, &S::sha256(data), crypto::rsa::Digest::Sha256).ok(),
            Signing::Signer(signer) => signer.sign(data).filter(|signature| public.verify::<S>(data, signature)),
        }
    }
}

/// What known_hosts says of a host's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    /// A line for this host has this key.
    Yes,
    /// There are lines for this host, none with this key: someone may
    /// be in the middle, or the host's key changed.
    Changed,
    /// The key is marked @revoked.
    Revoked,
    /// No line for this host.
    Unknown,
}

/// How known_hosts names a host: as it is for port 22, `[host]:port`
/// for any other.
pub fn host_name(host: &str, port: u16) -> String {
    if port == 22 {
        String::from(host)
    } else {
        format!("[{host}]:{port}")
    }
}

/// The key types `file` (known_hosts' text) holds for `host` at `port`,
/// in the order of their first lines: lines with a marker (`@revoked`,
/// `@cert-authority`) are not counted. For `kex::host_key_order`
/// (ssh-ecdsa-1).
pub fn known_types(file: &str, host: &str, port: u16) -> Vec<&'static str> {
    let name = host_name(host, port);
    let mut out = Vec::new();
    for line in file.lines() {
        let mut words = line.split_ascii_whitespace();
        let Some(first) = words.next() else { continue };
        if first.starts_with('#') || first.starts_with('@') || !names(first, &name) {
            continue;
        }
        let kind = match words.next() {
            Some(ED25519) => ED25519,
            Some(ECDSA_P256) => ECDSA_P256,
            _ => continue,
        };
        if !out.contains(&kind) {
            out.push(kind);
        }
    }
    out
}

/// `host`'s key against `file`, known_hosts' text.
pub fn known(file: &str, host: &str, port: u16, key: &PublicKey) -> Known {
    let name = host_name(host, port);
    let mut seen = false;
    for line in file.lines() {
        let mut words = line.split_ascii_whitespace();
        let Some(mut first) = words.next() else { continue };
        if first.starts_with('#') {
            continue;
        }
        let marker = first.starts_with('@').then_some(first);
        if marker.is_some() {
            let Some(next) = words.next() else { continue };
            first = next;
        }
        if !names(first, &name) {
            continue;
        }
        let (Some(kind), Some(data)) = (words.next(), words.next()) else { continue };
        let same = kind == key.algorithm() && unbase64(data).and_then(|blob| PublicKey::from_blob(&blob)).is_some_and(|their| their == *key);
        match marker {
            Some("@revoked") if same => return Known::Revoked,
            Some(_) => continue,
            None if same => return Known::Yes,
            None => seen = true,
        }
    }
    if seen {
        Known::Changed
    } else {
        Known::Unknown
    }
}

/// Whether a known_hosts line's first field names `name` (`host_name`'s
/// form). A hashed field is one name: `|1|SALT|HASH`, HASH being
/// HMAC-SHA1 keyed with SALT of the name in lower case, both base64 and
/// 20 bytes. Otherwise a list of patterns, split by commas: the name
/// matches one, and no pattern with `!` before it.
fn names(field: &str, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if let Some(rest) = field.strip_prefix("|1|") {
        let Some((salt, hash)) = rest.split_once('|') else { return false };
        let (Some(salt), Some(hash)) = (unbase64(salt), unbase64(hash)) else { return false };
        if salt.len() != 20 || hash.len() != 20 {
            return false;
        }
        let mut ours = [0u8; 20];
        hmac::<Sha1>(&salt, name.as_bytes(), &mut ours);
        return ours[..] == hash[..];
    }
    let mut yes = false;
    for pattern in field.split(',') {
        match pattern.strip_prefix('!') {
            Some(not) if like(not.as_bytes(), name.as_bytes()) => return false,
            Some(_) => {}
            None => yes |= like(pattern.as_bytes(), name.as_bytes()),
        }
    }
    yes
}

/// A pattern against a name, in ASCII case: `*` any run of characters,
/// `?` any one.
fn like(pattern: &[u8], name: &[u8]) -> bool {
    // The last `*` and where in the name it was tried: on a mismatch it
    // takes one more character. Linear in practice, never exponential.
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&c) if c == b'?' || c.eq_ignore_ascii_case(&name[n]) => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    p = at + 1;
                    n = from + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

/// The line to add for a host's key.
pub fn known_line(host: &str, port: u16, key: &PublicKey) -> String {
    format!("{} {}\n", host_name(host, port), key.line())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_as_rfc_4648_shows_it() {
        for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), coded);
            assert_eq!(unbase64(coded).as_deref(), Some(plain.as_bytes()));
        }
        assert_eq!(unbase64("Zm9v\nYmFy"), Some(b"foobar".to_vec()));
        assert_eq!(unbase64("Zm9v!"), None);
        assert_eq!(unbase64("Zg==Zg"), None);
        assert_eq!(unbase64("Z"), None);
    }

    /// SSHSIG's signed bytes (OpenSSH's PROTOCOL.sshsig): what
    /// `ssh-keygen -Y sign -n NAMESPACE` has the key sign for `message`.
    fn sshsig_signed(namespace: &str, message: &[u8]) -> Vec<u8> {
        let mut out = Vec::from(&b"SSHSIG"[..]);
        wire::string(&mut out, namespace.as_bytes());
        wire::string(&mut out, b"");
        wire::string(&mut out, b"sha512");
        wire::string(&mut out, &crypto::sha2::sha512(message));
        out
    }

    /// ssh-ecdsa-1's vectors from OpenSSH 10.2: `ssh-keygen -t ecdsa -b
    /// 256` made tests/id_ecdsa, and `ssh-keygen -Y sign -n file` signed
    /// tests/id_ecdsa_message with it. Its key file and public key read
    /// as the same key; OpenSSH's signature (an r of 32 bytes, an s of 33
    /// with its zero byte) checks by both suites, and nothing else does.
    #[test]
    fn ecdsa_keys_and_signatures_as_openssh_makes_them() {
        let line = include_str!("../tests/id_ecdsa.pub");
        let mut words = line.split_whitespace();
        assert_eq!(words.next(), Some(ECDSA_P256));
        let public = PublicKey::from_blob(&unbase64(words.next().unwrap()).unwrap()).unwrap();
        assert!(line.starts_with(&public.line()));
        assert_eq!(public.fingerprint(), "SHA256:+IC7lG4AMpSUiecG//KYibpgRdRMbWuh+wW2K6e4jps", "ssh-keygen -l's");
        let PrivateKey::P256(identity) = any_private_key::<crypto::Ours>(include_str!("../tests/id_ecdsa")).unwrap() else { panic!("an ECDSA key") };
        assert_eq!(PublicKey::P256(identity.public), public);
        assert_eq!(identity.comment, "ssh-ecdsa-1 vector");
        assert_eq!(private_key::<crypto::Ours>(include_str!("../tests/id_ecdsa")).err(), Some(KeyError::NotEd25519));
        assert!(!format!("{identity:?}").contains("private"), "the scalar is not shown");

        // The SSHSIG file: "SSHSIG", version 1, the key, the namespace,
        // reserved, the hash, the signature blob.
        let armored = include_str!("../tests/id_ecdsa_message.sig");
        let inner = armored.trim().strip_prefix("-----BEGIN SSH SIGNATURE-----").unwrap().strip_suffix("-----END SSH SIGNATURE-----").unwrap();
        let file = unbase64(inner).unwrap();
        let mut r = Reader::new(file.strip_prefix(b"SSHSIG").unwrap());
        assert_eq!(r.u32().unwrap(), 1);
        assert_eq!(PublicKey::from_blob(r.string().unwrap()), Some(public));
        assert_eq!(r.string().unwrap(), b"file");
        assert_eq!(r.string().unwrap(), b"");
        assert_eq!(r.string().unwrap(), b"sha512");
        let blob = r.string().unwrap();
        r.end().unwrap();
        let raw = public.read_signature(blob).unwrap();
        assert_eq!(public.signature_blob(&raw), blob, "our encoding is OpenSSH's, byte for byte");
        let message = include_bytes!("../tests/id_ecdsa_message");
        let signed = sshsig_signed("file", message);
        assert!(public.verify::<crypto::Ours>(&signed, &raw));
        #[cfg(feature = "audited")]
        assert!(public.verify::<crypto::Audited>(&signed, &raw));
        assert!(!public.verify::<crypto::Ours>(&sshsig_signed("git", message), &raw));
        let mut flipped = raw;
        flipped[40] ^= 1;
        assert!(!public.verify::<crypto::Ours>(&signed, &flipped));
        // Our own signature with the file's key checks, and is in
        // OpenSSH's form.
        let mut key = Signing::from(identity);
        let ours = key.sign::<crypto::Ours>(&public, &signed).unwrap();
        assert!(public.verify::<crypto::Ours>(&signed, &ours));
        assert_eq!(public.read_signature(&public.signature_blob(&ours)), Some(ours));
        // An Ed25519 key never takes an ECDSA blob, nor the other way.
        let ed = PublicKey::Ed25519([7; 32]);
        assert_eq!(ed.read_signature(blob), None);
        assert_eq!(public.read_signature(&ed.signature_blob(&[1; 64])), None);
    }

    /// The P-256 blob and the raw point, refused in every malformed form.
    #[test]
    fn malformed_ecdsa_key_blobs_are_refused() {
        let good = PublicKey::from_blob(&unbase64(include_str!("../tests/id_ecdsa.pub").split_whitespace().nth(1).unwrap()).unwrap()).unwrap();
        let PublicKey::P256(point) = good else { panic!("an ECDSA key") };
        let blob = |kind: &[u8], curve: &[u8], q: &[u8], more: &[u8]| {
            let mut out = Vec::new();
            wire::string(&mut out, kind);
            wire::string(&mut out, curve);
            wire::string(&mut out, q);
            out.extend_from_slice(more);
            out
        };
        assert_eq!(PublicKey::from_blob(&blob(ECDSA_P256.as_bytes(), b"nistp256", &point, b"")), Some(good));
        assert_eq!(PublicKey::from_raw(&point), Some(good));
        assert_eq!(PublicKey::from_raw(good.raw()), Some(good));
        let mut off_curve = point;
        off_curve[64] ^= 1;
        let mut compressed = [0u8; 33];
        compressed[0] = 2 + (point[64] & 1);
        compressed[1..].copy_from_slice(&point[1..33]);
        let mut prefix = point;
        prefix[0] = 6;
        let mut x_too_big = point;
        x_too_big[1..33].copy_from_slice(&[0xff; 32]);
        for (why, bad) in [
            ("the wrong curve", blob(ECDSA_P256.as_bytes(), b"nistp384", &point, b"")),
            ("a curve named in capitals", blob(ECDSA_P256.as_bytes(), b"NISTP256", &point, b"")),
            ("another algorithm", blob(b"ecdsa-sha2-nistp384", b"nistp256", &point, b"")),
            ("a point off the curve", blob(ECDSA_P256.as_bytes(), b"nistp256", &off_curve, b"")),
            ("a compressed point", blob(ECDSA_P256.as_bytes(), b"nistp256", &compressed, b"")),
            ("a hybrid prefix", blob(ECDSA_P256.as_bytes(), b"nistp256", &prefix, b"")),
            ("x not below p", blob(ECDSA_P256.as_bytes(), b"nistp256", &x_too_big, b"")),
            ("no prefix", blob(ECDSA_P256.as_bytes(), b"nistp256", &point[1..], b"")),
            ("the identity", blob(ECDSA_P256.as_bytes(), b"nistp256", &[0], b"")),
            ("a byte after it", blob(ECDSA_P256.as_bytes(), b"nistp256", &point, b"\0")),
        ] {
            assert_eq!(PublicKey::from_blob(&bad), None, "{why}");
        }
        let whole = good.blob();
        for cut in 0..whole.len() {
            assert_eq!(PublicKey::from_blob(&whole[..cut]), None, "cut at {cut}");
        }
        for raw in [&off_curve[..], &compressed[..], &prefix[..], &point[..64], &[0u8; 65][..], &[]] {
            assert_eq!(PublicKey::from_raw(raw), None);
        }
        assert_eq!(PublicKey::from_raw(&[9; 32]), Some(PublicKey::Ed25519([9; 32])));
    }

    /// The ECDSA signature blob: two mpints in their shortest form, each
    /// 1 to n - 1, and nothing else.
    #[test]
    fn malformed_ecdsa_signature_blobs_are_refused() {
        let key = PublicKey::P256([4; 65]);
        let blob = |name: &[u8], r: &[u8], s: &[u8], inner_more: &[u8], more: &[u8]| {
            let mut inner = Vec::new();
            wire::string(&mut inner, r);
            wire::string(&mut inner, s);
            inner.extend_from_slice(inner_more);
            let mut out = Vec::new();
            wire::string(&mut out, name);
            wire::string(&mut out, &inner);
            out.extend_from_slice(more);
            out
        };
        let name = ECDSA_P256.as_bytes();
        let mut n_minus_1 = P256_N;
        n_minus_1[31] -= 1;
        let mut n_plus_1 = P256_N;
        n_plus_1[31] += 1;
        let with_zero = |value: &[u8]| [&[0u8][..], value].concat();
        // Good: 1; n - 1 (its top bit set, so a zero byte first); a short r.
        let mut expected = [0u8; 64];
        expected[31] = 1;
        expected[32..].copy_from_slice(&n_minus_1);
        assert_eq!(key.read_signature(&blob(name, &[1], &with_zero(&n_minus_1), b"", b"")), Some(expected));
        assert_eq!(key.read_signature(&blob(name, &[0x7f; 32], &[0x01, 0x02], b"", b"")).map(|raw| raw[62..].to_vec()), Some(alloc::vec![1, 2]));
        // What signature_blob makes reads back, for numbers with and
        // without a top bit, and with leading zero bytes to drop.
        for raw in [expected, [0x80; 64], [0x01; 64], { let mut v = [0x42; 64]; v[..3].fill(0); v[32] = 0; v }] {
            assert_eq!(key.read_signature(&key.signature_blob(&raw)), Some(raw));
        }
        for (why, bad) in [
            ("r zero (the empty mpint)", blob(name, &[], &[1], b"", b"")),
            ("s zero (the empty mpint)", blob(name, &[1], &[], b"", b"")),
            ("r zero, written as a zero byte", blob(name, &[0], &[1], b"", b"")),
            ("r is n", blob(name, &with_zero(&P256_N), &[1], b"", b"")),
            ("s is n", blob(name, &[1], &with_zero(&P256_N), b"", b"")),
            ("s is n + 1", blob(name, &[1], &with_zero(&n_plus_1), b"", b"")),
            ("r negative", blob(name, &n_minus_1, &[1], b"", b"")),
            ("s negative", blob(name, &[1], &[0x80], b"", b"")),
            ("an unneeded zero byte", blob(name, &[0, 1], &[1], b"", b"")),
            ("two zero bytes", blob(name, &with_zero(&with_zero(&n_minus_1)), &[1], b"", b"")),
            ("33 bytes of number", blob(name, &with_zero(&[0x7f; 33]), &[1], b"", b"")),
            ("a third mpint", blob(name, &[1], &[1], &[0, 0, 0, 1, 1], b"")),
            ("a byte after the mpints", blob(name, &[1], &[1], b"\0", b"")),
            ("a byte after the blob", blob(name, &[1], &[1], b"", b"\0")),
            ("another algorithm", blob(b"ssh-ed25519", &[1], &[1], b"", b"")),
            ("a near name", blob(b"ecdsa-sha2-nistp256@openssh.com", &[1], &[1], b"", b"")),
        ] {
            assert_eq!(key.read_signature(&bad), None, "{why}");
        }
        let whole = blob(name, &[1], &with_zero(&n_minus_1), b"", b"");
        for cut in 0..whole.len() {
            assert_eq!(key.read_signature(&whole[..cut]), None, "cut at {cut}");
        }
        // verify refuses r or s out of range even when given raw.
        let real = PublicKey::from_blob(&unbase64(include_str!("../tests/id_ecdsa.pub").split_whitespace().nth(1).unwrap()).unwrap()).unwrap();
        let mut zero_r = [1u8; 64];
        zero_r[..32].fill(0);
        let mut big_s = [1u8; 64];
        big_s[32..].copy_from_slice(&P256_N);
        for raw in [zero_r, big_s, [0xff; 64]] {
            assert!(!real.verify::<crypto::Ours>(b"message", &raw));
        }
        // The range check itself (the suites refuse these too; this layer
        // does not lean on them): 1 to n - 1.
        let mut n_minus_1 = P256_N;
        n_minus_1[31] -= 1;
        let mut one = [0u8; 32];
        one[31] = 1;
        assert!(!p256_in_range(&[0; 32]));
        assert!(!p256_in_range(&P256_N));
        assert!(!p256_in_range(&[0xff; 32]));
        assert!(p256_in_range(&one) && p256_in_range(&n_minus_1));
    }

    /// A signer elsewhere (keyd) is taken at its word only as far as it
    /// checks: a key of another type than it named, or a signature its
    /// key does not verify, is not used.
    #[test]
    fn a_signer_is_held_to_its_algorithm_and_key() {
        struct Says {
            algorithm: &'static str,
            public: PublicKey,
            private: [u8; 32],
        }
        impl Signer for Says {
            fn algorithm(&self) -> &'static str {
                self.algorithm
            }
            fn public(&mut self) -> Option<PublicKey> {
                Some(self.public)
            }
            fn sign(&mut self, data: &[u8]) -> Option<[u8; 64]> {
                crypto::Ours::ecdsa_p256_sign(&self.private, &crypto::Ours::sha256(data), crypto::rsa::Digest::Sha256).ok()
            }
        }
        let key = P256Identity::new([0x21; 32], String::new()).unwrap();
        let other = P256Identity::new([0x22; 32], String::new()).unwrap();
        let public = PublicKey::P256(key.public);
        // Honest: its key, its signature.
        let mut honest = Signing::Signer(alloc::boxed::Box::new(Says { algorithm: ECDSA_P256, public, private: key.private }));
        assert_eq!(honest.public(), Some(public));
        let raw = honest.sign::<crypto::Ours>(&public, b"data").expect("signed");
        assert!(public.verify::<crypto::Ours>(b"data", &raw));
        // Names Ed25519, gives a P-256 key: no key.
        let mut misnamed = Signing::Signer(alloc::boxed::Box::new(Says { algorithm: ED25519, public, private: key.private }));
        assert_eq!(misnamed.public(), None);
        // Its key, another key's signature: no signature.
        let mut wrong = Signing::Signer(alloc::boxed::Box::new(Says { algorithm: ECDSA_P256, public, private: other.private }));
        assert_eq!(wrong.sign::<crypto::Ours>(&public, b"data"), None);
    }

    /// The private key file: an ECDSA key's fields each checked.
    #[test]
    fn ecdsa_private_key_files_are_checked() {
        let text = include_str!("../tests/id_ecdsa");
        let inner = text.trim().strip_prefix(BEGIN).unwrap().strip_suffix(END).unwrap();
        let bytes = unbase64(inner).unwrap();
        assert!(matches!(parse_private::<crypto::Ours>(&bytes), Ok(PrivateKey::P256(_))));
        // Each byte of the private part changed: never a key that differs
        // from the file's public key - Damaged, or (the comment) the same.
        let PrivateKey::P256(good) = parse_private::<crypto::Ours>(&bytes).unwrap() else { panic!() };
        let start = bytes.len() - 0xb0;
        for at in start..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 0x01;
            match parse_private::<crypto::Ours>(&changed) {
                Ok(PrivateKey::P256(key)) => assert_eq!((key.public, key.private), (good.public, good.private), "byte {at}"),
                Ok(other) => panic!("byte {at}: {other:?}"),
                Err(_) => {}
            }
        }
        // d out of range: n itself in place of d, the file's checks right.
        assert!(P256Identity::new(P256_N, String::new()).is_none());
        assert!(P256Identity::new([0; 32], String::new()).is_none());
        let one = P256Identity::new({ let mut d = [0u8; 32]; d[31] = 1; d }, String::new()).unwrap();
        assert_eq!(one.public[0], 4);
    }

    #[test]
    fn known_hosts_lines() {
        let key = [7u8; 32];
        let other = [8u8; 32];
        let file = alloc::format!(
            "# comment\n\nexample.org {}\n[10.0.2.2]:2222,alias {}\n@revoked bad.example {}\n@cert-authority * {}\n",
            public_line(&key),
            public_line(&other),
            public_line(&key),
            public_line(&key)
        );
        assert_eq!(known(&file, "example.org", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "EXAMPLE.org", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "example.org", 22, &PublicKey::Ed25519(other)), Known::Changed);
        assert_eq!(known(&file, "example.org", 2222, &PublicKey::Ed25519(key)), Known::Unknown);
        assert_eq!(known(&file, "10.0.2.2", 2222, &PublicKey::Ed25519(other)), Known::Yes);
        assert_eq!(known(&file, "alias", 22, &PublicKey::Ed25519(other)), Known::Yes);
        assert_eq!(known(&file, "bad.example", 22, &PublicKey::Ed25519(key)), Known::Revoked);
        assert_eq!(known(&file, "nowhere", 22, &PublicKey::Ed25519(key)), Known::Unknown);
        let line = known_line("10.0.2.2", 2222, &PublicKey::Ed25519(key));
        assert_eq!(known(&line, "10.0.2.2", 2222, &PublicKey::Ed25519(key)), Known::Yes);
        assert!(line.starts_with("[10.0.2.2]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA"));
    }

    /// Lines OpenSSH 10.2's `ssh-keygen -H` hashed, of "example.org" and
    /// "[10.0.2.2]:2222".
    #[test]
    fn hashed_names_as_openssh_writes_them() {
        const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGQOjCQsx17RgcmP4ieWlLJgpMkLen+tQPfJLyR3/jG6";
        let key = from_blob(&unbase64(&KEY[12..]).unwrap()).unwrap();
        let file = alloc::format!(
            "|1|HzyJAEh4qPXoNZctbTfkB6i9hlQ=|M1jfYaS2KxuyESoGoqWKgOTiQkE= {KEY}\n|1|qSxLGhNKV0AzmZeJvyUYQw4E8Do=|tdtP5yWr36N1uT+o0VatL/yt2dw= {KEY}\n"
        );
        assert_eq!(known(&file, "example.org", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "Example.ORG", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "example.org", 22, &PublicKey::Ed25519([7; 32])), Known::Changed);
        assert_eq!(known(&file, "10.0.2.2", 2222, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "10.0.2.2", 22, &PublicKey::Ed25519(key)), Known::Unknown);
        assert_eq!(known(&file, "example.net", 22, &PublicKey::Ed25519(key)), Known::Unknown);
        // A hash one bit off, a short salt, a field cut short, a list:
        // none of them names anything.
        for field in [
            "|1|HzyJAEh4qPXoNZctbTfkB6i9hlQ=|M1jfYaS2KxuyESoGoqWKgOTiQkI=",
            "|1|HzyJAEh4qPXoNZctbTfkB6i9hg==|M1jfYaS2KxuyESoGoqWKgOTiQkE=",
            "|1|HzyJAEh4qPXoNZctbTfkB6i9hlQ=",
            "|1|HzyJAEh4qPXoNZctbTfkB6i9hlQ=|M1jfYaS2KxuyESoGoqWKgOTiQkE=,example.org",
        ] {
            assert!(!names(field, "example.org"), "{field}");
        }
    }

    #[test]
    fn patterns_with_stars_questions_and_nots() {
        let key = [7u8; 32];
        let file = alloc::format!(
            "*.example.org,!bad.example.org {}\n10.0.2.? {}\n[10.0.2.2]:* {}\n",
            public_line(&key),
            public_line(&key),
            public_line(&key)
        );
        assert_eq!(known(&file, "www.example.org", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "WWW.Example.org", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "example.org", 22, &PublicKey::Ed25519(key)), Known::Unknown);
        assert_eq!(known(&file, "bad.example.org", 22, &PublicKey::Ed25519(key)), Known::Unknown);
        assert_eq!(known(&file, "10.0.2.9", 22, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "10.0.2.10", 22, &PublicKey::Ed25519(key)), Known::Unknown);
        assert_eq!(known(&file, "10.0.2.2", 2222, &PublicKey::Ed25519(key)), Known::Yes);
        assert_eq!(known(&file, "10.0.2.3", 2222, &PublicKey::Ed25519(key)), Known::Unknown);
        for (pattern, name, yes) in [
            ("*", "", true),
            ("", "", true),
            ("", "a", false),
            ("a*", "a", true),
            ("*a", "ba", true),
            ("*a", "ab", false),
            ("a*b*c", "aXbYbZc", true),
            ("a*b*c", "aXbYbZ", false),
            ("**?", "x", true),
            ("?", "", false),
            ("a?c", "abc", true),
            ("*.*.*", "a..", true),
        ] {
            assert_eq!(like(pattern.as_bytes(), name.as_bytes()), yes, "{pattern} {name}");
        }
        // Only `!` patterns: nothing is named.
        assert!(!names("!bad", "good"));
    }
}
