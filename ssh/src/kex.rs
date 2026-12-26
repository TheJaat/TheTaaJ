//! The key exchange (RFC 4253 sections 7 and 8, as RFC 8731 and
//! draft-ietf-sshm-mlkem-hybrid-kex use it): each side's KEXINIT lists
//! what it speaks, the client's first choice the server also has is
//! taken, the client sends its ephemeral key, the server its own and its
//! host key's signature on the exchange hash H; both make the shared
//! secret K, and the keys from K and H.
//!
//!   - **mlkem768x25519-sha256** (OpenSSH 9.9's default): the client's
//!     key is an ML-KEM-768 encapsulation key and an X25519 key,
//!     `ek || x25519`; the server's reply its ciphertext and X25519 key,
//!     `ct || x25519`. K is SHA-256(K_mlkem || K_x25519), sent in the
//!     hash and the keys' derivation as a string;
//!   - **curve25519-sha256** (RFC 8731; and its older name
//!     curve25519-sha256@libssh.org): X25519 alone, K the 32 bytes of
//!     its result as a number, an mpint. A result of zero is refused.
//!
//! And **strict key exchange** (OpenSSH 9.6, against the "Terrapin"
//! prefix truncation, CVE-2023-48795): the client names
//! kex-strict-c-v00@openssh.com among its methods; when the server names
//! kex-strict-s-v00@openssh.com, the first key exchange takes no other
//! message than its own (else the connection ends), and each side's
//! sequence number goes back to 0 after its NEWKEYS.

use alloc::string::String;
use alloc::vec::Vec;

use crypto::mlkem::{DecapsulationKey, CT, EK};
use crypto::{ct, Suite};

use crate::wire::{self, Reader};
use crate::Error;

pub const KEXINIT: u8 = 20;
pub const NEWKEYS: u8 = 21;
pub const KEX_ECDH_INIT: u8 = 30;
pub const KEX_ECDH_REPLY: u8 = 31;

pub const MLKEM768X25519: &str = "mlkem768x25519-sha256";
pub const CURVE25519: &str = "curve25519-sha256";
pub const CURVE25519_LIBSSH: &str = "curve25519-sha256@libssh.org";
pub const STRICT_CLIENT: &str = "kex-strict-c-v00@openssh.com";
pub const STRICT_SERVER: &str = "kex-strict-s-v00@openssh.com";
pub const CHACHA: &str = "chacha20-poly1305@openssh.com";
pub const GCM: &str = "aes256-gcm@openssh.com";

/// In order of preference.
const KEX_METHODS: &str = "mlkem768x25519-sha256,curve25519-sha256,curve25519-sha256@libssh.org";
/// The host key types a client takes, in its order (ssh-ecdsa-1: ECDSA
/// on P-256 after Ed25519, as OpenSSH's own order has them).
pub const HOST_KEYS: &str = "ssh-ed25519,ecdsa-sha2-nistp256";
const CIPHERS: &str = "chacha20-poly1305@openssh.com,aes256-gcm@openssh.com";
/// Never used: both ciphers are AEAD, which have no separate MAC (RFC
/// 5647 5.1; OpenSSH chooses none). Named only so that a server which
/// insists on agreeing on one finds one.
const MACS: &str = "hmac-sha2-256-etm@openssh.com";

/// What the two sides agreed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Negotiated {
    pub method: Method,
    /// Client to server, and server to client.
    pub out: Cipher,
    pub into: Cipher,
    pub strict: bool,
    /// The host key type agreed (`keys::ED25519` or `keys::ECDSA_P256`):
    /// the server signs with its key of this type, and the client takes
    /// no other (RFC 4253 7.1).
    pub host_key: &'static str,
    /// The server sent a guess of its first key exchange packet after
    /// its KEXINIT, and guessed wrong: the next packet is passed over
    /// (7). (Never, from OpenSSH: in these methods the client speaks
    /// first.)
    pub skip_guess: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    MlKem768X25519,
    Curve25519,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::MlKem768X25519 => MLKEM768X25519,
            Method::Curve25519 => CURVE25519,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cipher {
    ChaCha,
    Gcm,
}

impl Cipher {
    pub fn name(self) -> &'static str {
        match self {
            Cipher::ChaCha => CHACHA,
            Cipher::Gcm => GCM,
        }
    }

    /// Bytes of key, and of IV, the cipher takes from the exchange.
    pub fn key_length(self) -> usize {
        match self {
            Cipher::ChaCha => 64,
            Cipher::Gcm => 32,
        }
    }

    pub fn iv_length(self) -> usize {
        match self {
            Cipher::ChaCha => 0,
            Cipher::Gcm => 12,
        }
    }
}

/// Our KEXINIT's payload, with its 16 random bytes; the host key types
/// in HOST_KEYS' order.
pub fn kexinit(cookie: &[u8; 16]) -> Vec<u8> {
    init(cookie, STRICT_CLIENT, HOST_KEYS)
}

/// Our KEXINIT's payload with the host key types `host_keys`
/// (`host_key_order`'s).
pub fn kexinit_with(cookie: &[u8; 16], host_keys: &str) -> Vec<u8> {
    init(cookie, STRICT_CLIENT, host_keys)
}

/// The client's host key types, those `known` (the types known_hosts
/// already holds for this host: `keys::known_types`) first, as OpenSSH
/// orders them (ssh-ecdsa-1): a host known by its ECDSA key alone is
/// asked for that one, not an Ed25519 key it would have to refuse as
/// changed. Each in HOST_KEYS' order within its part; with none known,
/// HOST_KEYS itself. Names this ssh does not know are passed over.
pub fn host_key_order(known: &[&str]) -> String {
    let all = HOST_KEYS.split(',');
    let first = all.clone().filter(|name| known.contains(name));
    let rest = all.filter(|name| !known.contains(name));
    first.chain(rest).collect::<Vec<_>>().join(",")
}

/// The server's KEXINIT (sshd-1): the same lists, the server's strict
/// marker, and the types of the host keys it has (`host_keys`, its order
/// of preference: ssh-ecdsa-1).
pub fn server_kexinit(cookie: &[u8; 16], host_keys: &str) -> Vec<u8> {
    init(cookie, STRICT_SERVER, host_keys)
}

/// A host key type's name as this crate's own constant: None for one it
/// does not speak.
fn host_key_type(name: &str) -> Option<&'static str> {
    [crate::keys::ED25519, crate::keys::ECDSA_P256].into_iter().find(|ours| *ours == name)
}

fn init(cookie: &[u8; 16], strict: &str, host_keys: &str) -> Vec<u8> {
    let mut out = Vec::new();
    wire::byte(&mut out, KEXINIT);
    out.extend_from_slice(cookie);
    let mut methods = Vec::from(KEX_METHODS.as_bytes());
    methods.push(b',');
    methods.extend_from_slice(strict.as_bytes());
    wire::string(&mut out, &methods);
    wire::string(&mut out, host_keys.as_bytes());
    for list in [CIPHERS, CIPHERS, MACS, MACS, "none", "none", "", ""] {
        wire::string(&mut out, list.as_bytes());
    }
    wire::boolean(&mut out, false);
    wire::u32(&mut out, 0);
    out
}

/// The server's KEXINIT against ours. NoCommon names what the two
/// have no method of in common.
pub fn negotiate(theirs: &[u8]) -> Result<Negotiated, Error> {
    negotiate_with(theirs, HOST_KEYS)
}

/// The same, our host key types `host_keys` (`host_key_order`'s), in
/// their order.
pub fn negotiate_with(theirs: &[u8], host_keys: &str) -> Result<Negotiated, Error> {
    let lists = Lists::read(theirs)?;
    // Ours are the client's: in our order.
    let choose = |ours: &str, theirs: &str| wire::choose(ours, theirs).and_then(static_name);
    agree(&lists, choose, STRICT_SERVER, host_keys)
}

/// The client's KEXINIT against the server's (sshd-1): the same
/// methods, but in the client's order of preference - the first of its
/// list that the server has (RFC 4253 7.1).
/// `host_keys` are the types of the server's own host keys.
pub fn negotiate_server(theirs: &[u8], host_keys: &str) -> Result<Negotiated, Error> {
    let lists = Lists::read(theirs)?;
    let choose = |ours: &str, theirs: &str| theirs.split(',').find(|name| ours.split(',').any(|our| our == *name)).and_then(static_name);
    agree(&lists, choose, STRICT_CLIENT, host_keys)
}

/// A name of one of our lists as the list's own `&'static str`.
fn static_name(name: &str) -> Option<&'static str> {
    [KEX_METHODS, CIPHERS, "none", HOST_KEYS].into_iter().flat_map(|list| list.split(',')).find(|ours| *ours == name)
}

/// The lists of a KEXINIT, as the other side sent them.
struct Lists<'a> {
    methods: &'a str,
    host_keys: &'a str,
    ciphers_out: &'a str,
    ciphers_in: &'a str,
    compression_out: &'a str,
    compression_in: &'a str,
    follows: bool,
}

impl<'a> Lists<'a> {
    fn read(theirs: &'a [u8]) -> Result<Lists<'a>, Error> {
        let mut r = Reader::new(theirs);
        if r.byte()? != KEXINIT {
            return Err(Error::Malformed);
        }
        r.bytes(16)?;
        let methods = r.names()?;
        let host_keys = r.names()?;
        let ciphers_out = r.names()?;
        let ciphers_in = r.names()?;
        let _macs_out = r.names()?;
        let _macs_in = r.names()?;
        let compression_out = r.names()?;
        let compression_in = r.names()?;
        let _languages_out = r.names()?;
        let _languages_in = r.names()?;
        let follows = r.boolean()?;
        let _reserved = r.u32()?;
        r.end()?;
        Ok(Lists { methods, host_keys, ciphers_out, ciphers_in, compression_out, compression_in, follows })
    }
}

/// What two KEXINITs agree on, `choose` picking from one of our lists
/// and theirs in the client's order; strict if theirs has `strict`, the
/// other side's marker.
fn agree(lists: &Lists, choose: impl Fn(&str, &str) -> Option<&'static str>, strict: &str, our_host_keys: &str) -> Result<Negotiated, Error> {
    let Lists { methods, host_keys, ciphers_out, ciphers_in, compression_out, compression_in, follows } = *lists;
    let method = match choose(KEX_METHODS, methods).ok_or(Error::NoCommon("key exchange method"))? {
        MLKEM768X25519 => Method::MlKem768X25519,
        _ => Method::Curve25519,
    };
    let host_key = choose(our_host_keys, host_keys).and_then(host_key_type).ok_or(Error::NoCommon("host key type (this ssh knows ssh-ed25519 and ecdsa-sha2-nistp256)"))?;
    let cipher = |list| match choose(CIPHERS, list) {
        Some(CHACHA) => Ok(Cipher::ChaCha),
        Some(_) => Ok(Cipher::Gcm),
        None => Err(Error::NoCommon("cipher")),
    };
    let (out, into) = (cipher(ciphers_out)?, cipher(ciphers_in)?);
    for list in [compression_out, compression_in] {
        choose("none", list).ok_or(Error::NoCommon("compression (this ssh compresses nothing)"))?;
    }
    // A guess is right only if it is both lists' first.
    fn first(list: &str) -> &str {
        list.split(',').next().unwrap_or("")
    }
    let guessed = first(methods) == method.name() || (method == Method::Curve25519 && first(methods) == CURVE25519_LIBSSH);
    let skip_guess = follows && !(guessed && first(host_keys) == host_key);
    let strict = methods.split(',').any(|name| name == strict);
    Ok(Negotiated { method, out, into, strict, host_key, skip_guess })
}

/// The server's half of the exchange (sshd-1), from the client's Q_C:
/// its Q_S, and K encoded as the hash takes it. `x25519` and `mlkem`
/// are random. BadShare for a share of the wrong length, an ML-KEM key
/// that is not one, or an X25519 key that makes the all-zero secret.
pub fn server_share<S: Suite>(method: Method, theirs: &[u8], x25519: &[u8; 32], mlkem: &[u8; 32]) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let public = S::x25519_public(x25519);
    let mut k = Vec::new();
    match method {
        Method::Curve25519 => {
            let theirs: &[u8; 32] = theirs.try_into().map_err(|_| Error::BadShare)?;
            let mut shared = S::x25519_shared(x25519, theirs).map_err(|_| Error::BadShare)?;
            wire::mpint(&mut k, &shared);
            ct::wipe(&mut shared);
            Ok((public.to_vec(), k))
        }
        Method::MlKem768X25519 => {
            if theirs.len() != EK + 32 {
                return Err(Error::BadShare);
            }
            let (ek, their_x25519) = theirs.split_at(EK);
            let ek: &[u8; EK] = ek.try_into().expect("EK bytes");
            let their_x25519: &[u8; 32] = their_x25519.try_into().expect("32 bytes");
            let mut both = [0u8; 64];
            both[32..].copy_from_slice(&S::x25519_shared(x25519, their_x25519).map_err(|_| Error::BadShare)?);
            let (mut k_pq, ciphertext) = S::mlkem768_encapsulate(ek, mlkem).map_err(|_| {
                ct::wipe(&mut both);
                Error::BadShare
            })?;
            both[..32].copy_from_slice(&k_pq);
            ct::wipe(&mut k_pq);
            let mut hashed = S::sha256(&both);
            ct::wipe(&mut both);
            wire::string(&mut k, &hashed);
            ct::wipe(&mut hashed);
            let mut share = ciphertext.to_vec();
            share.extend_from_slice(&public);
            Ok((share, k))
        }
    }
}

/// The client's half of the exchange, until the server's reply.
pub enum Ephemeral {
    Curve { secret: [u8; 32], public: [u8; 32] },
    Hybrid { decapsulation: alloc::boxed::Box<DecapsulationKey>, encapsulation: alloc::boxed::Box<[u8; EK]>, secret: [u8; 32], public: [u8; 32] },
}

impl Drop for Ephemeral {
    fn drop(&mut self) {
        match self {
            Ephemeral::Curve { secret, .. } | Ephemeral::Hybrid { secret, .. } => ct::wipe(secret),
        }
    }
}

impl Ephemeral {
    /// From 32 random bytes (X25519), and 64 more for ML-KEM.
    pub fn new<S: Suite>(method: Method, x25519: [u8; 32], mlkem: &[u8; 64]) -> Ephemeral {
        let public = S::x25519_public(&x25519);
        match method {
            Method::Curve25519 => Ephemeral::Curve { secret: x25519, public },
            Method::MlKem768X25519 => {
                let (decapsulation, encapsulation) = S::mlkem768_keypair(mlkem);
                Ephemeral::Hybrid { decapsulation: alloc::boxed::Box::new(decapsulation), encapsulation: alloc::boxed::Box::new(encapsulation), secret: x25519, public }
            }
        }
    }

    /// Q_C: what KEX_ECDH_INIT sends.
    pub fn share(&self) -> Vec<u8> {
        match self {
            Ephemeral::Curve { public, .. } => public.to_vec(),
            Ephemeral::Hybrid { encapsulation, public, .. } => {
                let mut out = encapsulation.to_vec();
                out.extend_from_slice(public);
                out
            }
        }
    }

    /// K, encoded as the hash takes it, from the server's Q_S. BadShare
    /// for a share of the wrong length, or an X25519 key that makes the
    /// all-zero secret.
    pub fn shared<S: Suite>(&self, theirs: &[u8]) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        match self {
            Ephemeral::Curve { secret, .. } => {
                let theirs: &[u8; 32] = theirs.try_into().map_err(|_| Error::BadShare)?;
                let mut k = S::x25519_shared(secret, theirs).map_err(|_| Error::BadShare)?;
                wire::mpint(&mut out, &k);
                ct::wipe(&mut k);
            }
            Ephemeral::Hybrid { decapsulation, secret, .. } => {
                if theirs.len() != CT + 32 {
                    return Err(Error::BadShare);
                }
                let (ciphertext, x25519) = theirs.split_at(CT);
                let ciphertext: &[u8; CT] = ciphertext.try_into().expect("CT bytes");
                let x25519: &[u8; 32] = x25519.try_into().expect("32 bytes");
                let mut both = [0u8; 64];
                both[32..].copy_from_slice(&S::x25519_shared(secret, x25519).map_err(|_| Error::BadShare)?);
                both[..32].copy_from_slice(&S::mlkem768_decapsulate(decapsulation, ciphertext));
                let mut k = S::sha256(&both);
                ct::wipe(&mut both);
                wire::string(&mut out, &k);
                ct::wipe(&mut k);
            }
        }
        Ok(out)
    }
}

/// The exchange hash H (8; RFC 8731 3.1): of the two versions (without
/// their CR LF), the two KEXINIT payloads, the server's host key blob,
/// the two shares, and K as encoded.
#[allow(clippy::too_many_arguments)]
pub fn exchange_hash<S: Suite>(client_version: &[u8], server_version: &[u8], client_init: &[u8], server_init: &[u8], host_key: &[u8], client_share: &[u8], server_share: &[u8], k: &[u8]) -> [u8; 32] {
    let mut data = Vec::new();
    for field in [client_version, server_version, client_init, server_init, host_key, client_share, server_share] {
        wire::string(&mut data, field);
    }
    data.extend_from_slice(k);
    let hash = S::sha256(&data);
    ct::wipe(&mut data);
    hash
}

/// One key (7.2): HASH(K || H || letter || session_id), then as long as
/// more is needed, HASH(K || H || all so far) after it.
pub fn derive<S: Suite>(k: &[u8], h: &[u8; 32], letter: u8, session_id: &[u8; 32], out: &mut [u8]) {
    let mut material = Vec::new();
    let mut input = Vec::new();
    input.extend_from_slice(k);
    input.extend_from_slice(h);
    input.push(letter);
    input.extend_from_slice(session_id);
    while material.len() < out.len() {
        let mut digest = S::sha256(&input);
        material.extend_from_slice(&digest);
        ct::wipe(&mut digest);
        ct::wipe(&mut input);
        input.clear();
        input.extend_from_slice(k);
        input.extend_from_slice(h);
        input.extend_from_slice(&material);
    }
    out.copy_from_slice(&material[..out.len()]);
    ct::wipe(&mut material);
    ct::wipe(&mut input);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server_init(methods: &str, ciphers: &str, follows: bool) -> Vec<u8> {
        let mut out = alloc::vec![KEXINIT];
        out.extend_from_slice(&[0; 16]);
        for list in [methods, "rsa-sha2-512,ssh-ed25519", ciphers, ciphers, "hmac-sha2-256", "hmac-sha2-256", "none,zlib@openssh.com", "none", "", ""] {
            wire::string(&mut out, list.as_bytes());
        }
        wire::boolean(&mut out, follows);
        wire::u32(&mut out, 0);
        out
    }

    #[test]
    fn the_clients_order_wins() {
        let n = negotiate(&server_init("curve25519-sha256,mlkem768x25519-sha256,kex-strict-s-v00@openssh.com", "aes256-gcm@openssh.com,chacha20-poly1305@openssh.com", false)).unwrap();
        assert_eq!(n, Negotiated { method: Method::MlKem768X25519, out: Cipher::ChaCha, into: Cipher::ChaCha, strict: true, host_key: crate::keys::ED25519, skip_guess: false });
        let n = negotiate(&server_init("curve25519-sha256@libssh.org", "aes256-gcm@openssh.com", false)).unwrap();
        assert_eq!(n, Negotiated { method: Method::Curve25519, out: Cipher::Gcm, into: Cipher::Gcm, strict: false, host_key: crate::keys::ED25519, skip_guess: false });
        // A guess of the wrong method, and of the right one.
        assert!(negotiate(&server_init("diffie-hellman-group14-sha256,curve25519-sha256", CHACHA, true)).unwrap().skip_guess);
        assert!(negotiate(&server_init("ecdh-sha2-nistp256", CHACHA, false)) == Err(Error::NoCommon("key exchange method")));
        assert!(negotiate(&server_init(CURVE25519, "aes128-ctr", false)) == Err(Error::NoCommon("cipher")));
    }

    /// The server's choice (sshd-1): the client's first that it has,
    /// whatever the server's own order; strict if the client's marker.
    #[test]
    fn the_server_chooses_in_the_clients_order() {
        let client = |methods: &str, ciphers: &str| {
            let mut out = alloc::vec![KEXINIT];
            out.extend_from_slice(&[0; 16]);
            for list in [methods, "rsa-sha2-512,ssh-ed25519", ciphers, ciphers, "hmac-sha2-256", "hmac-sha2-256", "zlib@openssh.com,none", "none", "", ""] {
                wire::string(&mut out, list.as_bytes());
            }
            wire::boolean(&mut out, false);
            wire::u32(&mut out, 0);
            out
        };
        let n = negotiate_server(&client("curve25519-sha256,mlkem768x25519-sha256,ext-info-c,kex-strict-c-v00@openssh.com", "aes256-gcm@openssh.com,chacha20-poly1305@openssh.com"), HOST_KEYS).unwrap();
        assert_eq!(n, Negotiated { method: Method::Curve25519, out: Cipher::Gcm, into: Cipher::Gcm, strict: true, host_key: crate::keys::ED25519, skip_guess: false });
        // The server's marker from a client means nothing.
        let n = negotiate_server(&client("mlkem768x25519-sha256,kex-strict-s-v00@openssh.com", CHACHA), HOST_KEYS).unwrap();
        assert_eq!((n.method, n.strict), (Method::MlKem768X25519, false));
        assert_eq!(negotiate_server(&client("ecdh-sha2-nistp256", CHACHA), HOST_KEYS), Err(Error::NoCommon("key exchange method")));
        // Our own KEXINITs agree with each other, strict both ways.
        let n = negotiate_server(&kexinit(&[1; 16]), HOST_KEYS).unwrap();
        assert!(n.strict);
        assert!(negotiate(&server_kexinit(&[1; 16], HOST_KEYS)).unwrap().strict);
    }

    /// ssh-ecdsa-1: the host key type, in the client's order, among the
    /// server's own keys alone; a client needs one it knows.
    #[test]
    fn host_key_types_are_agreed() {
        let with = |host_keys: &str| {
            let mut out = alloc::vec![KEXINIT];
            out.extend_from_slice(&[0; 16]);
            for list in [CURVE25519, host_keys, CHACHA, CHACHA, "", "", "none", "none", "", ""] {
                wire::string(&mut out, list.as_bytes());
            }
            wire::boolean(&mut out, false);
            wire::u32(&mut out, 0);
            out
        };
        use crate::keys::{ECDSA_P256, ED25519};
        // The client: its own order, whatever the server's.
        assert_eq!(negotiate(&with("ecdsa-sha2-nistp256,ssh-ed25519")).unwrap().host_key, ED25519);
        assert_eq!(negotiate(&with("rsa-sha2-512,ecdsa-sha2-nistp256")).unwrap().host_key, ECDSA_P256);
        assert_eq!(negotiate(&with("rsa-sha2-512,ecdsa-sha2-nistp384")), Err(Error::NoCommon("host key type (this ssh knows ssh-ed25519 and ecdsa-sha2-nistp256)")));
        // The server: the client's order, among the keys it has.
        assert_eq!(negotiate_server(&with("ecdsa-sha2-nistp256,ssh-ed25519"), "ssh-ed25519,ecdsa-sha2-nistp256").unwrap().host_key, ECDSA_P256);
        assert_eq!(negotiate_server(&with("ecdsa-sha2-nistp256,ssh-ed25519"), "ssh-ed25519").unwrap().host_key, ED25519);
        assert_eq!(negotiate_server(&with("ssh-ed25519"), "ecdsa-sha2-nistp256").map(|n| n.host_key), Err(Error::NoCommon("host key type (this ssh knows ssh-ed25519 and ecdsa-sha2-nistp256)")));
        // A name that merely starts like ours is not ours.
        assert!(negotiate_server(&with("ecdsa-sha2-nistp256-cert-v01@openssh.com"), HOST_KEYS).is_err());
        assert!(negotiate_server(&with("ssh-ed25519"), "").is_err());
        // Our KEXINITs list what they are given.
        assert_eq!(negotiate(&server_kexinit(&[1; 16], "ecdsa-sha2-nistp256")).unwrap().host_key, ECDSA_P256);
    }

    #[test]
    fn a_kexinit_cut_short_or_with_more_is_malformed() {
        let whole = server_init(CURVE25519, CHACHA, false);
        for cut in 0..whole.len() {
            assert_eq!(negotiate(&whole[..cut]), Err(Error::Malformed), "cut at {cut}");
        }
        let mut longer = whole.clone();
        longer.push(0);
        assert_eq!(negotiate(&longer), Err(Error::Malformed));
    }

    #[test]
    fn ours_parses_as_theirs_would() {
        let ours = kexinit(&[5; 16]);
        // Our own KEXINIT, read as a server's: we agree with ourselves,
        // without strictness (we name the client's marker, not the server's).
        let n = negotiate(&ours).unwrap();
        assert_eq!((n.method, n.out, n.strict), (Method::MlKem768X25519, Cipher::ChaCha, false));
    }
}
