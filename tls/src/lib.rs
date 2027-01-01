//! TLS 1.3 (RFC 8446; K37): a connection's two ends, client and server,
//! as bytes in and bytes out - no channels, no clock, no randomness of
//! its own: whoever uses it gives it the bytes that came, sends the
//! bytes it has, and gives it random bytes and the time to start with.
//! So all of it runs on the host, against RFC 8448's trace and against
//! OpenSSL, and on the machine over `taaj::net`'s TCP.
//!
//! What it speaks:
//!
//!   - **key exchange**: X25519MLKEM768 (post-quantum ML-KEM-768 and
//!     X25519 together, mlkem-1), X25519 and P-256 (secp256r1, tls-4). A
//!     client offers all three in that order, with shares of the first
//!     two; a HelloRetryRequest for P-256 is answered with a P-256 share.
//!     A server takes any, in that order of preference;
//!   - **cipher suites**: TLS_AES_128_GCM_SHA256 and
//!     TLS_CHACHA20_POLY1305_SHA256, in that order;
//!   - **certificates**: the server's chain checked up to a trust anchor
//!     (`x509`), with Ed25519, ECDSA (P-256, P-384) and RSA (2048 to
//!     4096 bits) keys; the server's CertificateVerify by Ed25519,
//!     ECDSA or RSA-PSS (tls-2). As a server, it signs with Ed25519;
//!   - after the handshake: application data, KeyUpdate both ways (and
//!     one sent before 2^24 records under a key), NewSessionTicket taken
//!     and passed over, close_notify.
//!
//!   - **client certificates** (k218-eap-1): a client given a
//!     `ClientIdentity` answers a CertificateRequest with its chain and a
//!     CertificateVerify by Ed25519 or ECDSA P-256, signed through a
//!     `Signer` - the private key may stay with whoever keeps it (the
//!     keyring); without one, or asked for schemes its key has none of, it
//!     sends an empty Certificate, as the standard allows. A server made
//!     with `server_asking_client` sends a CertificateRequest and checks
//!     the client's chain (`Anchors::check_client`) and signature;
//!   - **the exporter** (7.5): `export`, and RFC 9190's EAP-TLS key
//!     material and Method-Id from it.
//!
//! What it does not: pre-shared keys, resumption and 0-RTT; sending a
//! HelloRetryRequest (a server answers only a share it was sent); a
//! client key of RSA; post-handshake authentication; a server with an RSA
//! key of its own; record padding. Each, met, ends the connection with an
//! alert that says so.
//!
//! The cryptography is a `crypto::Suite`'s: ours or the audited
//! libraries', by naming one (`Connection<crypto::Audited>`).

#![cfg_attr(not(test), no_std)]

extern crate alloc;

/// The C names (taaj/tls.h, k235-web-1).
#[cfg(feature = "c")]
pub mod c;
pub mod codec;
pub mod keyfile;
pub mod keys;
pub mod tls12;
pub mod x509;

use alloc::string::String;
use alloc::vec::Vec;
use core::marker::PhantomData;

use codec::{Reader, Writer};
use crypto::rsa::Digest;
use crypto::Suite;
use keys::{Cipher, Protection, HASH};

pub use x509::{Anchors, PublicKey};

// Record content types (5.1).
pub const CHANGE_CIPHER_SPEC: u8 = 20;
pub const ALERT: u8 = 21;
pub const HANDSHAKE: u8 = 22;
pub const APPLICATION_DATA: u8 = 23;

// Handshake message types (4; and TLS 1.2's, RFC 5246 7.4).
const HELLO_REQUEST: u8 = 0;
const CLIENT_HELLO: u8 = 1;
const SERVER_HELLO: u8 = 2;
const NEW_SESSION_TICKET: u8 = 4;
const ENCRYPTED_EXTENSIONS: u8 = 8;
const CERTIFICATE: u8 = 11;
const SERVER_KEY_EXCHANGE: u8 = 12;
const CERTIFICATE_REQUEST: u8 = 13;
const SERVER_HELLO_DONE: u8 = 14;
const CERTIFICATE_VERIFY: u8 = 15;
const CLIENT_KEY_EXCHANGE: u8 = 16;
const FINISHED: u8 = 20;
const KEY_UPDATE: u8 = 24;

// Extensions (4.2).
const SERVER_NAME: u16 = 0;
const SUPPORTED_GROUPS: u16 = 10;
const SIGNATURE_ALGORITHMS: u16 = 13;
/// RFC 7301.
const ALPN: u16 = 16;
/// RFC 7627 (TLS 1.2).
const EXTENDED_MASTER_SECRET: u16 = 23;
/// RFC 5746 (TLS 1.2).
const RENEGOTIATION_INFO: u16 = 0xFF01;
/// RFC 8422 (TLS 1.2).
const EC_POINT_FORMATS: u16 = 11;
/// TLS 1.2's extensions: illegal in a TLS 1.3 server's messages (4.2).
const TLS12_ONLY: [u16; 3] = [EXTENDED_MASTER_SECRET, RENEGOTIATION_INFO, EC_POINT_FORMATS];
const PRE_SHARED_KEY: u16 = 41;
const SUPPORTED_VERSIONS: u16 = 43;
const KEY_SHARE: u16 = 51;
const COOKIE: u16 = 44;

const TLS13: u16 = 0x0304;
/// TLS 1.2's version (RFC 5246), and TLS 1.3's legacy_version.
const TLS12: u16 = 0x0303;
const LEGACY_VERSION: u16 = TLS12;
/// TLS_EMPTY_RENEGOTIATION_INFO_SCSV (RFC 5746, 3.3) and
/// TLS_FALLBACK_SCSV (RFC 7507): cipher suite codes that are signals.
const EMPTY_RENEGOTIATION_SCSV: u16 = 0x00FF;
const FALLBACK_SCSV: u16 = 0x5600;
const X25519: u16 = 0x001D;
const SECP256R1: u16 = 0x0017;
/// ML-KEM-768 and X25519 together (draft-ietf-tls-ecdhe-mlkem): a
/// client's share is ML-KEM's encapsulation key then its X25519 key, a
/// server's ML-KEM's ciphertext then its X25519 key, and the secret
/// ML-KEM's then X25519's.
const X25519MLKEM768: u16 = 0x11EC;
/// The groups a client offers, in its order of preference, and a server
/// takes (4.2.7).
const GROUPS: [u16; 3] = [X25519MLKEM768, X25519, SECP256R1];
/// The sizes of the hybrid's shares.
const HYBRID_CLIENT_SHARE: usize = crypto::mlkem::EK + 32;
const HYBRID_SERVER_SHARE: usize = crypto::mlkem::CT + 32;
/// The handshake message that stands for the first ClientHello in the
/// transcript after a HelloRetryRequest (4.4.1).
const MESSAGE_HASH: u8 = 254;
const ED25519: u16 = 0x0807;
/// The signature schemes a `Signer` may sign a client's CertificateVerify
/// with (4.2.3).
pub mod scheme {
    pub const ED25519: u16 = super::ED25519;
    pub const ECDSA_P256_SHA256: u16 = super::ECDSA_P256_SHA256;
}
/// What a server asks a client's CertificateVerify to be signed with:
/// what it can check (k218-eap-1).
const CLIENT_SCHEMES: [u16; 6] = [ED25519, ECDSA_P256_SHA256, ECDSA_P384_SHA384, RSA_PSS_RSAE_SHA256, RSA_PSS_RSAE_SHA384, RSA_PSS_RSAE_SHA512];
// The other signature schemes (4.2.3): ECDSA on a curve with its hash,
// RSA-PSS with an rsaEncryption key, and PKCS #1 v1.5 - for certificates
// only, never a CertificateVerify.
const ECDSA_P256_SHA256: u16 = 0x0403;
const ECDSA_P384_SHA384: u16 = 0x0503;
const RSA_PSS_RSAE_SHA256: u16 = 0x0804;
const RSA_PSS_RSAE_SHA384: u16 = 0x0805;
const RSA_PSS_RSAE_SHA512: u16 = 0x0806;
const RSA_PKCS1_SHA256: u16 = 0x0401;
const RSA_PKCS1_SHA384: u16 = 0x0501;
const RSA_PKCS1_SHA512: u16 = 0x0601;
/// What a client offers in signature_algorithms. Without
/// signature_algorithms_cert, the list is also what certificates may be
/// signed with (4.2.3), so PKCS #1 v1.5 is in it: the public web's RSA
/// chains are.
const SIGNATURE_SCHEMES: [u16; 9] = [
    ED25519,
    ECDSA_P256_SHA256,
    ECDSA_P384_SHA384,
    RSA_PSS_RSAE_SHA256,
    RSA_PSS_RSAE_SHA384,
    RSA_PSS_RSAE_SHA512,
    RSA_PKCS1_SHA256,
    RSA_PKCS1_SHA384,
    RSA_PKCS1_SHA512,
];

/// A ServerHello whose random is this is a HelloRetryRequest (4.1.3).
const RETRY_RANDOM: [u8; 32] = [
    0xCF, 0x21, 0xAD, 0x74, 0xE5, 0x9A, 0x61, 0x11, 0xBE, 0x1D, 0x8C, 0x02, 0x1E, 0x65, 0xB8, 0x91, 0xC2, 0xA2, 0x11, 0x16, 0x7A, 0xBB,
    0x8C, 0x5E, 0x07, 0x9E, 0x09, 0xE2, 0xC8, 0xA8, 0x33, 0x9C,
];

/// EAP-TLS's method type (RFC 5216), the exporter's context in RFC 9190.
const EAP_TLS: u8 = 13;

/// The most bytes of content in a record (5.1).
pub const RECORD_MAX: usize = 1 << 14;
/// The most a handshake message may be here: a chain of certificates
/// fits many times over.
pub const MESSAGE_MAX: usize = 1 << 16;
/// How many random bytes a client needs (its random, its session id,
/// its X25519 secret, the seed of a P-256 secret should a
/// HelloRetryRequest ask for one, and ML-KEM's 64-byte seed) and a server
/// (its random, the seed of its secret in X25519 or P-256, and ML-KEM's
/// encapsulation randomness).
pub const CLIENT_RANDOM: usize = 192;
pub const SERVER_RANDOM: usize = 96;

/// Alerts (6): what went wrong, as the standard names it. In TLS 1.3
/// every alert but close_notify (and user_canceled, which comes before
/// one) ends the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alert {
    CloseNotify = 0,
    UnexpectedMessage = 10,
    BadRecordMac = 20,
    RecordOverflow = 22,
    HandshakeFailure = 40,
    BadCertificate = 42,
    UnsupportedCertificate = 43,
    CertificateExpired = 45,
    CertificateUnknown = 46,
    IllegalParameter = 47,
    UnknownCa = 48,
    DecodeError = 50,
    DecryptError = 51,
    ProtocolVersion = 70,
    InternalError = 80,
    /// A client that did not offer TLS 1.3 said it had fallen back to a
    /// lower version (RFC 7507; tls12-1).
    InappropriateFallback = 86,
    UserCanceled = 90,
    /// Renegotiation asked for, refused (RFC 5246 7.2.2; tls12-1): a
    /// warning, the connection goes on.
    NoRenegotiation = 100,
    MissingExtension = 109,
    UnsupportedExtension = 110,
    /// A server that requires a client's certificate got none (k218-eap-1).
    CertificateRequired = 116,
    /// ALPN: none of the client's protocols is one the server speaks
    /// (RFC 7301 3.2; tls12-1).
    NoApplicationProtocol = 120,
}

impl Alert {
    /// What it says, in a few words.
    pub fn describe(self) -> &'static str {
        match self {
            Alert::CloseNotify => "closed",
            Alert::UnexpectedMessage => "a message out of turn",
            Alert::BadRecordMac => "a record that was changed, or not made with the key",
            Alert::RecordOverflow => "a record too long",
            Alert::HandshakeFailure => "nothing both sides can speak",
            Alert::BadCertificate => "a certificate that is not good, or not for this name",
            Alert::UnsupportedCertificate => "a certificate of a kind not understood (Ed25519, ECDSA P-256 and P-384, RSA 2048 to 4096 bits here)",
            Alert::CertificateExpired => "a certificate not valid now",
            Alert::CertificateUnknown => "a certificate not accepted",
            Alert::IllegalParameter => "a value not allowed there",
            Alert::UnknownCa => "a certificate signed by no one trusted",
            Alert::DecodeError => "a message that does not read",
            Alert::DecryptError => "a signature or Finished that does not check",
            Alert::ProtocolVersion => "not a TLS version spoken here (1.3, or 1.2 where asked for)",
            Alert::InternalError => "a fault of its own",
            Alert::InappropriateFallback => "a fallback to an older TLS than both sides speak",
            Alert::UserCanceled => "given up",
            Alert::NoRenegotiation => "renegotiation, which is refused",
            Alert::MissingExtension => "an extension it must have is missing",
            Alert::UnsupportedExtension => "an extension it did not ask for",
            Alert::CertificateRequired => "no certificate from a client that must have one",
            Alert::NoApplicationProtocol => "no application protocol both sides speak (ALPN)",
        }
    }
}

/// Why a connection ended, or cannot do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// This side found the fault, and told the other with this alert.
    Sent(Alert),
    /// The other side ended it with this alert (its number).
    Received(u8),
    /// Application data before the handshake is done.
    NotReady,
    /// Written after close(); or a TLS 1.2 connection's AES-GCM key has
    /// sealed all it may (1.2 has no KeyUpdate), so it ended with
    /// close_notify: a new connection is needed.
    Closed,
    /// Not on this connection: the exporter and EAP-TLS's keys on a TLS
    /// 1.2 one (tls12-1).
    Unsupported,
}

/// A connection's TLS version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Tls12,
    Tls13,
}

/// What a client offers beyond `ClientConfig` (tls12-1).
#[derive(Clone, Debug, Default)]
pub struct ClientOptions {
    /// Offer TLS 1.2 as well as 1.3 (1.3 is always offered, and
    /// preferred).
    pub tls12: bool,
    /// The application protocols offered (ALPN, RFC 7301), in the
    /// client's order: each 1 to 255 bytes, none twice. Empty: none.
    pub alpn: Vec<Vec<u8>>,
}

/// What a server takes beyond `ServerConfig` (tls12-1).
#[derive(Clone, Debug, Default)]
pub struct ServerOptions {
    /// Take TLS 1.2 from a client that does not offer 1.3.
    pub tls12: bool,
    /// The application protocols it speaks (ALPN), in its order of
    /// preference: the first a client offered is chosen; a client that
    /// offers only others is refused (no_application_protocol). Empty: a
    /// client's list is passed over.
    pub alpn: Vec<Vec<u8>>,
}

/// Whether `list` is one ALPN may hold: 1 to 255 bytes a name, none
/// twice, the whole under its 2-byte length.
pub fn alpn_ok(list: &[Vec<u8>]) -> bool {
    let total: usize = list.iter().map(|name| 1 + name.len()).sum();
    let distinct = list.iter().enumerate().all(|(n, name)| !list[..n].contains(name));
    list.iter().all(|name| (1..=255).contains(&name.len())) && distinct && total <= 0xFFFF - 2
}

/// A list of protocol names as ALPN's extension holds them (RFC 7301
/// 3.1): none empty, and at least one.
fn alpn_names(data: &[u8]) -> Result<Vec<&[u8]>, Alert> {
    let mut reader = Reader::new(data);
    let mut list = reader.vec16()?;
    reader.end()?;
    let mut names = Vec::new();
    while !list.is_empty() {
        let name = list.vec8()?.rest();
        if name.is_empty() {
            return Err(Alert::DecodeError);
        }
        names.push(name);
    }
    if names.is_empty() {
        return Err(Alert::DecodeError);
    }
    Ok(names)
}

/// A server's ALPN answer to `offered`: exactly one name, one offered.
fn alpn_answer(offered: &[Vec<u8>], data: &[u8]) -> Result<Vec<u8>, Alert> {
    match alpn_names(data)?[..] {
        [name] if offered.iter().any(|ours| ours == name) => Ok(name.to_vec()),
        _ => Err(Alert::IllegalParameter),
    }
}

/// A server's ALPN answer: the extension, with the one name chosen.
fn write_alpn(w: &mut Writer, name: &[u8]) {
    w.u16(ALPN);
    w.vector(2, |w| w.vector(2, |w| w.vector(1, |w| w.bytes(name))));
}

/// A server's choice among a client's ALPN list: its first that the
/// client offered. None if the client sent none or the server has none;
/// no_application_protocol if neither has one the other does.
fn alpn_choose(ours: &[Vec<u8>], data: Option<&[u8]>) -> Result<Option<Vec<u8>>, Alert> {
    let Some(data) = data else { return Ok(None) };
    let theirs = alpn_names(data)?;
    if ours.is_empty() {
        return Ok(None);
    }
    ours.iter().find(|name| theirs.contains(&name.as_slice())).map(|name| Some(name.clone())).ok_or(Alert::NoApplicationProtocol)
}

/// Whom a client trusts to say who a server is.
pub enum Trust {
    /// A chain that ends at one of these, for the name asked for.
    Anchors(Anchors),
    /// Anyone, unchecked: only this crate's test of RFC 8448's trace,
    /// whose certificate is RSA's.
    #[cfg(test)]
    Anyone,
}

pub struct ClientConfig {
    /// The server's name, as the certificate must say it (a DNS name or
    /// an IPv4 address); sent as server_name if it is a DNS name.
    pub name: String,
    pub trust: Trust,
    /// Seconds since 1970, for the certificates' validity.
    pub now: i64,
    /// CLIENT_RANDOM random bytes, from the kernel's generator.
    pub random: [u8; CLIENT_RANDOM],
}

pub struct ServerConfig {
    /// Its certificates, DER, the leaf first, whose public key is `key`'s.
    pub chain: Vec<Vec<u8>>,
    /// The leaf's private key.
    pub key: ServerKey,
    pub random: [u8; SERVER_RANDOM],
}

/// A server's private key: what its CertificateVerify is signed with.
#[derive(Clone)]
pub enum ServerKey {
    /// RFC 8032's 32-byte seed; signs with `ed25519`.
    Ed25519([u8; 32]),
    /// A P-256 scalar (1 to n - 1, big-endian); signs with
    /// `ecdsa_secp256r1_sha256` (tls-3) - the certificates most clients
    /// expect. `keyfile` reads one from PKCS #8 or SEC 1.
    EcdsaP256([u8; 32]),
}

impl ServerKey {
    /// The signature scheme it signs with.
    fn scheme(&self) -> u16 {
        match self {
            ServerKey::Ed25519(_) => ED25519,
            ServerKey::EcdsaP256(_) => ECDSA_P256_SHA256,
        }
    }

    /// Overwrites the key with zeros.
    pub fn wipe(&mut self) {
        match self {
            ServerKey::Ed25519(key) | ServerKey::EcdsaP256(key) => keys::wipe(key),
        }
    }
}

/// A CertificateVerify's signature (4.4.3) by `key` over `content`.
fn sign_with<S: Suite>(key: &ServerKey, content: &[u8]) -> Option<Vec<u8>> {
    match key {
        ServerKey::Ed25519(seed) => Some(S::ed25519_sign(seed, content).to_vec()),
        ServerKey::EcdsaP256(scalar) => {
            let hashed = S::sha256(content);
            let raw = S::ecdsa_p256_sign(scalar, &hashed, Digest::Sha256).ok()?;
            Some(crypto::ecdsa::encode_der(&raw))
        }
    }
}

/// What signs a client's CertificateVerify (k218-eap-1): its private key
/// kept wherever its keeper wants - the keyring, which signs and never
/// hands the key over - and asked once a handshake.
pub trait Signer {
    /// The scheme it signs with: `scheme::ED25519` or
    /// `scheme::ECDSA_P256_SHA256`. It must be the leaf's key's.
    fn scheme(&self) -> u16;
    /// The signature over `content`, the whole of what 4.4.3 signs (an
    /// ECDSA signer hashes it with SHA-256 and gives the signature in
    /// DER). None if its keeper refuses: the handshake ends.
    fn sign(&mut self, content: &[u8]) -> Option<Vec<u8>>;
}

/// A `Signer` with the key in hand: for tests, and for a key its owner
/// keeps itself.
pub struct KeySigner<S: Suite> {
    key: ServerKey,
    _suite: PhantomData<S>,
}

impl<S: Suite> KeySigner<S> {
    pub fn new(key: ServerKey) -> KeySigner<S> {
        KeySigner { key, _suite: PhantomData }
    }
}

impl<S: Suite> Drop for KeySigner<S> {
    fn drop(&mut self) {
        self.key.wipe();
    }
}

impl<S: Suite> Signer for KeySigner<S> {
    fn scheme(&self) -> u16 {
        self.key.scheme()
    }

    fn sign(&mut self, content: &[u8]) -> Option<Vec<u8>> {
        sign_with::<S>(&self.key, content)
    }
}

/// A client's certificates and what signs for its leaf's key.
pub struct ClientIdentity {
    /// DER, the leaf first.
    pub chain: Vec<Vec<u8>>,
    pub signer: alloc::boxed::Box<dyn Signer>,
}

/// How a server that asks for a client's certificate checks it.
pub struct ClientCheck {
    /// Whom it trusts to say who a client is.
    pub anchors: Anchors,
    /// Seconds since 1970.
    pub now: i64,
    /// A client that sends none is refused (certificate_required); else
    /// it goes on unauthenticated, and `client_certificate` says so.
    pub required: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    // A client's.
    WaitServerHello,
    /// After a HelloRetryRequest: the second ClientHello sent.
    WaitSecondServerHello,
    WaitEncryptedExtensions,
    WaitCertificateOrRequest,
    WaitCertificate,
    WaitCertificateVerify,
    WaitServerFinished,
    // A server's.
    WaitClientHello,
    /// After a CertificateRequest (k218-eap-1).
    WaitClientCertificate,
    WaitClientCertificateVerify,
    WaitClientFinished,
    // TLS 1.2's (tls12-1), a client's: after the ServerHello, the
    // server's Certificate, its ServerKeyExchange, then a
    // CertificateRequest or ServerHelloDone (after a CertificateRequest,
    // ServerHelloDone alone); its ChangeCipherSpec once our Finished is
    // sent, then its Finished.
    WaitCertificate12,
    WaitServerKeyExchange12,
    WaitServerHelloDone12,
    WaitServerHelloDoneAfterRequest12,
    WaitServerChangeCipherSpec12,
    WaitServerFinished12,
    // A server's: the ClientKeyExchange, then its ChangeCipherSpec (only
    // once the master secret is made), then its Finished.
    WaitClientKeyExchange12,
    WaitClientChangeCipherSpec12,
    WaitClientFinished12,
    // Either's.
    Connected,
    Failed(Error),
}

/// What only a client keeps.
struct ClientSide {
    name: String,
    trust: Trust,
    now: i64,
    secret: [u8; 32],
    /// Its random, for a second ClientHello (4.1.2: the same).
    random: [u8; 32],
    /// The seed of a P-256 secret (`p256_keypair`), until one is made or
    /// the server has chosen X25519.
    p256_seed: [u8; 32],
    /// The P-256 secret, made for a HelloRetryRequest that asked for it.
    p256: Option<crypto::p256::SecretKey>,
    /// ML-KEM-768's decapsulation key, for the X25519MLKEM768 share.
    mlkem: Option<crypto::mlkem::DecapsulationKey>,
    /// The groups its latest ClientHello sent a share of: the ServerHello
    /// must choose one, and a HelloRetryRequest may not ask for one.
    sent: Vec<u16>,
    /// The HelloRetryRequest's cipher suite, once there was one (only
    /// one may come, 4.1.4).
    retry: Option<u16>,
    session_id: Vec<u8>,
    /// The server's key, once its chain is checked.
    key: Option<x509::PublicKey>,
    /// The context of a CertificateRequest, if the server sent one, and
    /// the signature schemes it takes.
    requested: Option<Vec<u8>>,
    schemes: Vec<u16>,
    /// What it answers a CertificateRequest with, if it has a certificate.
    identity: Option<ClientIdentity>,
    /// The extensions its ClientHello offered: the only ones a server
    /// may answer with (4.2).
    offered: Vec<u16>,
    /// TLS 1.2 offered too (tls12-1); and, for this crate's tests alone,
    /// TLS 1.2 only - a ClientHello as a 1.2 client sends it.
    tls12: bool,
    only12: bool,
    /// The ALPN protocols offered.
    alpn: Vec<Vec<u8>>,
    /// The server's chain as it sent it, once it checked.
    chain: Vec<Vec<u8>>,
    /// TLS 1.2: the server's ECDHE group and point, from its
    /// ServerKeyExchange; whether it sent a CertificateRequest.
    server_share: Option<(u16, Vec<u8>)>,
    requested12: bool,
}

/// The extensions a client of this crate offers.
const OFFERED: [u16; 5] = [SERVER_NAME, SUPPORTED_GROUPS, SIGNATURE_ALGORITHMS, SUPPORTED_VERSIONS, KEY_SHARE];
/// Extensions that may not be in EncryptedExtensions, offered or not (4.2's
/// table): what belongs to the hellos, and to resumption.
const NOT_ENCRYPTED: [u16; 8] = [SIGNATURE_ALGORITHMS, SUPPORTED_VERSIONS, KEY_SHARE, PRE_SHARED_KEY, 42, 44, 45, 47];

struct ServerSide {
    chain: Vec<Vec<u8>>,
    key: ServerKey,
    random: [u8; 32],
    secret: [u8; 32],
    /// ML-KEM's encapsulation randomness, for an X25519MLKEM768 share.
    mlkem_random: [u8; 32],
    /// The client's application traffic secret, once the server's
    /// Finished is sent; its keys once the client's Finished checks.
    client_traffic: [u8; HASH],
    /// A client's certificate asked for, and how it is checked.
    check: Option<ClientCheck>,
    /// The client's chain, once it checks, and its leaf's key, until its
    /// CertificateVerify checks.
    client_chain: Vec<Vec<u8>>,
    client_key: Option<x509::PublicKey>,
    /// TLS 1.2 taken (tls12-1); TLS 1.3 taken - false only in this
    /// crate's tests, for a 1.2-only server.
    tls12: bool,
    tls13: bool,
    /// The ALPN protocols it speaks, in its order.
    alpn: Vec<Vec<u8>>,
    /// TLS 1.2: the ECDHE group it chose.
    group12: u16,
}

enum Side {
    Client(ClientSide),
    Server(ServerSide),
}

impl Drop for Side {
    fn drop(&mut self) {
        match self {
            Side::Client(client) => {
                keys::wipe(&mut client.secret);
                keys::wipe(&mut client.p256_seed);
            }
            Side::Server(server) => {
                server.key.wipe();
                keys::wipe(&mut server.secret);
                keys::wipe(&mut server.mlkem_random);
                keys::wipe(&mut server.client_traffic);
            }
        }
    }
}

/// One end of a TLS 1.3 connection.
pub struct Connection<S: Suite> {
    side: Side,
    state: State,
    cipher: Cipher,
    /// Every handshake message so far, for their hash.
    transcript: Vec<u8>,
    /// The handshake traffic secrets, until both Finished are done.
    client_handshake: [u8; HASH],
    server_handshake: [u8; HASH],
    master: [u8; HASH],
    /// The exporter master secret (7.1), from the transcript to the
    /// server's Finished.
    exporter: [u8; HASH],
    read: Option<Protection>,
    write: Option<Protection>,
    /// Bytes that came and are not yet a whole record.
    incoming: Vec<u8>,
    /// Handshake bytes not yet a whole message.
    messages: Vec<u8>,
    /// What is to be sent.
    outgoing: Vec<u8>,
    /// Application data that came: `plaintext[taken..]` not yet read.
    plaintext: Vec<u8>,
    taken: usize,
    /// close_notify sent; received.
    closed: bool,
    peer_closed: bool,
    /// A client's: its `Signer` refused to sign the CertificateVerify
    /// (k218-eap-2), so that a caller can tell that from TLS's own
    /// internal_error.
    signer_refused: bool,
    /// The version, once the ServerHello settled it.
    version: Option<Version>,
    /// The ALPN protocol agreed, if any.
    alpn: Option<Vec<u8>>,
    /// TLS 1.2 (tls12-1): the suite, both randoms, the master secret
    /// (until both Finished check), the peer's keys until its
    /// ChangeCipherSpec, the warnings taken in a row, the AES blocks
    /// sealed under the write key (AES-GCM's bound), and whether that
    /// bound was reached (close_notify sent, writes refused).
    suite12: Option<tls12::CipherSuite>,
    client_random: [u8; 32],
    server_random: [u8; 32],
    master12: [u8; tls12::MASTER],
    pending_read: Option<Protection>,
    warnings: u8,
    blocks12: u64,
    worn_out: bool,
    _suite: PhantomData<S>,
}

impl<S: Suite> Drop for Connection<S> {
    fn drop(&mut self) {
        keys::wipe(&mut self.client_handshake);
        keys::wipe(&mut self.server_handshake);
        keys::wipe(&mut self.master);
        keys::wipe(&mut self.exporter);
        keys::wipe(&mut self.master12);
    }
}

/// The content a CertificateVerify signs (4.4.3).
fn verify_content(role: &[u8], transcript_hash: &[u8; HASH]) -> Vec<u8> {
    let mut content = alloc::vec![0x20u8; 64];
    content.extend_from_slice(role);
    content.push(0);
    content.extend_from_slice(transcript_hash);
    content
}

/// A key share of ours: X25519's public key; P-256's point x || y,
/// sent uncompressed (4.2.8.2); or X25519MLKEM768's, its two parts one
/// after the other.
enum Share {
    X25519([u8; 32]),
    P256([u8; 64]),
    Hybrid(Vec<u8>),
}

impl Share {
    fn write(&self, w: &mut Writer) {
        match self {
            Share::X25519(public) => {
                w.u16(X25519);
                w.vector(2, |w| w.bytes(public));
            }
            Share::P256(public) => {
                w.u16(SECP256R1);
                w.vector(2, |w| {
                    w.u8(4);
                    w.bytes(public);
                });
            }
            Share::Hybrid(public) => {
                w.u16(X25519MLKEM768);
                w.vector(2, |w| w.bytes(public));
            }
        }
    }
}

/// A client's shares of the groups in `client.sent`, in that order. A
/// P-256 key pair is made the first time one is asked for (only a
/// HelloRetryRequest asks, and only one may come).
fn client_shares<S: Suite>(client: &mut ClientSide) -> Result<Vec<Share>, Alert> {
    let mut shares = Vec::new();
    for group in client.sent.clone() {
        shares.push(match group {
            X25519 => Share::X25519(S::x25519_public(&client.secret)),
            X25519MLKEM768 => {
                let dk = client.mlkem.as_ref().ok_or(Alert::InternalError)?;
                let mut share = dk.encapsulation_key().to_vec();
                share.extend_from_slice(&S::x25519_public(&client.secret));
                Share::Hybrid(share)
            }
            _ => {
                let (secret, public) = p256_keypair::<S>(&client.p256_seed).ok_or(Alert::InternalError)?;
                keys::wipe(&mut client.p256_seed);
                client.p256 = Some(secret);
                Share::P256(public)
            }
        });
    }
    Ok(shares)
}

/// A P-256 key pair (`crypto::p256::keypair`) from 32 random bytes: its
/// draws are SHA-256(seed || n), n = 0, 1, ..., so that a draw out of
/// range (about once in 2^32) is followed by another. None only if 32 in
/// a row are refused.
fn p256_keypair<S: Suite>(seed: &[u8; 32]) -> Option<(crypto::p256::SecretKey, [u8; 64])> {
    let mut n = 0u8;
    crypto::p256::keypair(&mut || {
        let mut input = [0u8; 33];
        input[..32].copy_from_slice(seed);
        input[32] = n;
        n = n.wrapping_add(1);
        let draw = S::sha256(&input);
        keys::wipe(&mut input);
        draw
    })
}

/// A CertificateVerify's `signature` by `key` with `scheme` over
/// `content`: the scheme must be one for CertificateVerify and of the
/// leaf's key - an ECDSA scheme names its curve.
fn check_signature<S: Suite>(key: &x509::PublicKey, scheme: u16, content: &[u8], signature: &[u8]) -> Result<(), Alert> {
    use x509::{Algorithm, PublicKey};
    let algorithm = match (scheme, key) {
        (ED25519, PublicKey::Ed25519(_)) => Algorithm::Ed25519,
        (ECDSA_P256_SHA256, PublicKey::P256(_)) => Algorithm::Ecdsa(Digest::Sha256),
        (ECDSA_P384_SHA384, PublicKey::P384(_)) => Algorithm::Ecdsa(Digest::Sha384),
        (RSA_PSS_RSAE_SHA256, PublicKey::Rsa { .. }) => Algorithm::RsaPss(Digest::Sha256),
        (RSA_PSS_RSAE_SHA384, PublicKey::Rsa { .. }) => Algorithm::RsaPss(Digest::Sha384),
        (RSA_PSS_RSAE_SHA512, PublicKey::Rsa { .. }) => Algorithm::RsaPss(Digest::Sha512),
        _ => return Err(Alert::IllegalParameter),
    };
    if !x509::verify::<S>(key, algorithm, content, signature) {
        return Err(Alert::DecryptError);
    }
    Ok(())
}

/// The AES blocks a TLS 1.2 record of `length` bytes costs its key: the
/// content's, and one for the tag (RFC 8446 5.5's counting).
fn blocks12(length: usize) -> u64 {
    length.div_ceil(16) as u64 + 1
}

/// The most AES blocks a TLS 1.2 connection seals under one AES-GCM key:
/// RFC 8446 5.5's bound is about 2^34.5.
const BLOCKS_PER_KEY12: u64 = 1 << 34;

/// A handshake message: its type, its length (3) and `body`.
fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + body.len());
    out.push(kind);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(body);
    out
}

impl<S: Suite> Connection<S> {
    fn new(side: Side, state: State) -> Connection<S> {
        Connection {
            side,
            state,
            cipher: Cipher::Aes128Gcm,
            transcript: Vec::new(),
            client_handshake: [0; HASH],
            server_handshake: [0; HASH],
            master: [0; HASH],
            exporter: [0; HASH],
            read: None,
            write: None,
            incoming: Vec::new(),
            messages: Vec::new(),
            outgoing: Vec::new(),
            plaintext: Vec::new(),
            taken: 0,
            closed: false,
            peer_closed: false,
            signer_refused: false,
            version: None,
            alpn: None,
            suite12: None,
            client_random: [0; 32],
            server_random: [0; 32],
            master12: [0; tls12::MASTER],
            pending_read: None,
            warnings: 0,
            blocks12: 0,
            worn_out: false,
            _suite: PhantomData,
        }
    }

    /// A client: its ClientHello is ready to send at once (`take_output`).
    /// None if the name cannot be one a certificate has.
    pub fn client(config: ClientConfig) -> Option<Connection<S>> {
        Connection::client_with(config, None, ClientOptions::default(), false)
    }

    /// A client with options (tls12-1): TLS 1.2 offered beside 1.3, ALPN.
    /// None, as `client`, or if the ALPN list is not one `alpn_ok` takes.
    pub fn client_with_options(config: ClientConfig, options: ClientOptions) -> Option<Connection<S>> {
        if !alpn_ok(&options.alpn) {
            return None;
        }
        Connection::client_with(config, None, options, false)
    }

    /// A client with a certificate (k218-eap-1), sent if the server asks
    /// for one. None, as `client`, or if the chain is empty, its leaf does
    /// not read, or the signer's scheme is not the leaf's key's.
    pub fn client_with_identity(config: ClientConfig, identity: ClientIdentity) -> Option<Connection<S>> {
        let leaf = x509::Certificate::parse(identity.chain.first()?).ok()?;
        let fits = matches!((identity.signer.scheme(), &leaf.key), (ED25519, x509::PublicKey::Ed25519(_)) | (ECDSA_P256_SHA256, x509::PublicKey::P256(_)));
        if !fits || identity.chain.iter().any(|der| der.is_empty() || der.len() >= 1 << 24) {
            return None;
        }
        Connection::client_with(config, Some(identity), ClientOptions::default(), false)
    }

    /// `only12`: a TLS 1.2 client, for this crate's tests of a server.
    fn client_with(config: ClientConfig, identity: Option<ClientIdentity>, options: ClientOptions, only12: bool) -> Option<Connection<S>> {
        let name = config.name.strip_suffix('.').unwrap_or(&config.name);
        let labels_ok = name.split('.').all(|label| !label.is_empty() && label.len() <= 63);
        if name.is_empty() || name.len() > 253 || !labels_ok || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_') {
            return None;
        }
        let mut random = config.random;
        let mut seed: [u8; 64] = random[128..].try_into().ok()?;
        let dk = (!only12).then(|| S::mlkem768_keypair(&seed).0);
        keys::wipe(&mut seed);
        let tls12 = options.tls12 || only12;
        let mut offered = OFFERED.to_vec();
        if tls12 {
            offered.extend_from_slice(&TLS12_ONLY);
        }
        if !options.alpn.is_empty() {
            offered.push(ALPN);
        }
        let mut side = ClientSide {
            name: String::from(name),
            trust: config.trust,
            now: config.now,
            secret: random[64..96].try_into().ok()?,
            random: random[..32].try_into().ok()?,
            p256_seed: random[96..128].try_into().ok()?,
            p256: None,
            mlkem: dk,
            // The hybrid's share and X25519's, for servers without ML-KEM
            // (without them a HelloRetryRequest would cost a round trip).
            // None from a 1.2 client.
            sent: if only12 { Vec::new() } else { alloc::vec![X25519MLKEM768, X25519] },
            retry: None,
            session_id: random[32..64].to_vec(),
            key: None,
            requested: None,
            schemes: Vec::new(),
            identity,
            offered,
            tls12,
            only12,
            alpn: options.alpn,
            chain: Vec::new(),
            server_share: None,
            requested12: false,
        };
        let client_random = side.random;
        let shares = client_shares::<S>(&mut side).ok()?;
        let mut connection = Connection::new(Side::Client(side), State::WaitServerHello);
        connection.client_random = client_random;
        let hello = connection.client_hello(&shares, None);
        keys::wipe(&mut random);
        connection.transcript.extend_from_slice(&hello);
        connection.plain_record(HANDSHAKE, &hello);
        Some(connection)
    }

    /// A server, waiting for a ClientHello. None if the chain's leaf is not
    /// a certificate whose key is `seed`'s.
    pub fn server(config: ServerConfig) -> Option<Connection<S>> {
        Connection::server_with(config, None, ServerOptions::default(), true)
    }

    /// A server with options (tls12-1): TLS 1.2 taken from a client that
    /// does not offer 1.3, ALPN. None, as `server`, or if the ALPN list is
    /// not one `alpn_ok` takes.
    pub fn server_with_options(mut config: ServerConfig, options: ServerOptions) -> Option<Connection<S>> {
        if !alpn_ok(&options.alpn) {
            config.key.wipe();
            return None;
        }
        Connection::server_with(config, None, options, true)
    }

    /// A server that asks the client for its certificate (k218-eap-1), and
    /// checks it by `check`.
    pub fn server_asking_client(config: ServerConfig, check: ClientCheck) -> Option<Connection<S>> {
        Connection::server_with(config, Some(check), ServerOptions::default(), true)
    }

    /// `tls13` false: a TLS 1.2-only server, for this crate's tests.
    fn server_with(mut config: ServerConfig, check: Option<ClientCheck>, options: ServerOptions, tls13: bool) -> Option<Connection<S>> {
        let leaf = x509::Certificate::parse(config.chain.first()?).ok()?;
        // The leaf's key must be the private key's: a server that signed
        // with another would be refused by every client.
        let public = match &config.key {
            ServerKey::Ed25519(seed) => Some(x509::PublicKey::Ed25519(S::ed25519_public(seed))),
            ServerKey::EcdsaP256(scalar) => crypto::ecdsa::public_p256(scalar).ok().map(x509::PublicKey::P256),
        };
        if public.as_ref() != Some(&leaf.key) || config.chain.iter().any(|der| der.is_empty() || der.len() >= 1 << 24) {
            config.key.wipe();
            return None;
        }
        let mut random = config.random;
        let side = ServerSide {
            chain: config.chain,
            key: config.key.clone(),
            random: random[..32].try_into().ok()?,
            secret: random[32..64].try_into().ok()?,
            mlkem_random: random[64..].try_into().ok()?,
            client_traffic: [0; HASH],
            check,
            client_chain: Vec::new(),
            client_key: None,
            tls12: options.tls12 || !tls13,
            tls13,
            alpn: options.alpn,
            group12: 0,
        };
        keys::wipe(&mut random);
        config.key.wipe();
        Some(Connection::new(Side::Server(side), State::WaitClientHello))
    }

    /// Whether the handshake is done: application data may go both ways.
    pub fn is_connected(&self) -> bool {
        self.state == State::Connected
    }

    /// Why it ended, if it ended with a fault.
    pub fn error(&self) -> Option<Error> {
        match self.state {
            State::Failed(error) => Some(error),
            _ => None,
        }
    }

    /// The other side said close_notify: nothing more will come.
    pub fn peer_closed(&self) -> bool {
        self.peer_closed
    }

    /// The cipher suite agreed (once it is).
    pub fn cipher(&self) -> Cipher {
        self.cipher
    }

    /// A client's: whether the handshake ended because its `Signer`
    /// refused to sign the CertificateVerify (an internal_error alert was
    /// sent), rather than for a fault of TLS's own (k218-eap-2).
    pub fn signer_refused(&self) -> bool {
        self.signer_refused
    }

    /// A server's: the client's certificate chain (DER, the leaf first),
    /// once it checked; empty if none was asked for or sent.
    pub fn client_certificate(&self) -> &[Vec<u8>] {
        match &self.side {
            Side::Server(server) if self.state == State::Connected => &server.client_chain,
            _ => &[],
        }
    }

    /// The TLS version, once connected.
    pub fn version(&self) -> Option<Version> {
        self.version.filter(|_| self.state == State::Connected)
    }

    /// The IANA name of the cipher suite agreed, once connected.
    pub fn suite_name(&self) -> Option<&'static str> {
        match self.version()? {
            Version::Tls13 => Some(tls12::name13(self.cipher)),
            Version::Tls12 => self.suite12.map(|suite| suite.name),
        }
    }

    /// The application protocol agreed by ALPN, once connected; None if
    /// none was.
    pub fn alpn(&self) -> Option<&[u8]> {
        self.alpn.as_deref().filter(|_| self.state == State::Connected)
    }

    /// A client's: the server's certificates (DER, the leaf first) as it
    /// sent them, once connected - a chain that checked. Empty before, and
    /// on a server (see `client_certificate`).
    pub fn peer_certificates(&self) -> &[Vec<u8>] {
        match &self.side {
            Side::Client(client) if self.state == State::Connected => &client.chain,
            _ => &[],
        }
    }

    /// Whether a TLS 1.2 connection's AES-GCM write key has sealed all it
    /// may: close_notify was sent, writes are refused, reading goes on.
    pub fn worn_out(&self) -> bool {
        self.worn_out
    }

    /// The exporter (7.5): `out.len()` bytes for `label` and `context`,
    /// the same at both ends of this connection and at no other. Only once
    /// connected. `label` at most 249 bytes, `out` at most 8160.
    pub fn export(&self, label: &[u8], context: &[u8], out: &mut [u8]) -> Result<(), Error> {
        match self.state {
            State::Failed(error) => return Err(error),
            State::Connected if self.version == Some(Version::Tls12) => return Err(Error::Unsupported),
            State::Connected => {}
            _ => return Err(Error::NotReady),
        }
        let mut secret = keys::derive_secret::<S>(&self.exporter, label, &S::sha256(&[]));
        keys::expand_label::<S>(&secret, b"exporter", &S::sha256(context), out);
        keys::wipe(&mut secret);
        Ok(())
    }

    /// EAP-TLS's keys with TLS 1.3 (RFC 9190, 2.3): the 128 bytes of
    /// Key_Material, the MSK its first 64, the EMSK the rest.
    pub fn eap_tls_key_material(&self) -> Result<[u8; 128], Error> {
        let mut out = [0u8; 128];
        self.export(b"EXPORTER_EAP_TLS_Key_Material", &[EAP_TLS], &mut out)?;
        Ok(out)
    }

    /// EAP-TLS's Method-Id with TLS 1.3 (RFC 9190, 2.3): 64 bytes.
    pub fn eap_tls_method_id(&self) -> Result<[u8; 64], Error> {
        let mut out = [0u8; 64];
        self.export(b"EXPORTER_EAP_TLS_Method-Id", &[EAP_TLS], &mut out)?;
        Ok(out)
    }

    /// The bytes to send, taken.
    pub fn take_output(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.outgoing)
    }

    /// Whether there are bytes to send.
    pub fn wants_write(&self) -> bool {
        !self.outgoing.is_empty()
    }

    /// Application data that came, up to `out.len()` bytes of it: how
    /// many. 0 if none is there now.
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let there = &self.plaintext[self.taken..];
        let n = there.len().min(out.len());
        out[..n].copy_from_slice(&there[..n]);
        self.taken += n;
        if self.taken == self.plaintext.len() {
            self.plaintext.clear();
            self.taken = 0;
        }
        n
    }

    /// Whether application data is waiting to be read.
    pub fn readable(&self) -> usize {
        self.plaintext.len() - self.taken
    }

    /// Application data, sealed into records to send.
    pub fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        match self.state {
            State::Failed(error) => return Err(error),
            State::Connected if self.closed => return Err(Error::Closed),
            State::Connected => {}
            _ => return Err(Error::NotReady),
        }
        // TLS 1.2 has no KeyUpdate: an AES-GCM key that would pass its
        // bound ends the writing side first (docs/design/tls12.md).
        let gcm = self.write.as_ref().is_some_and(|write| matches!(write.cipher(), Cipher::Aes128Gcm | Cipher::Aes256Gcm));
        if self.version == Some(Version::Tls12) && gcm {
            let needed: u64 = data.chunks(RECORD_MAX).map(|piece| blocks12(piece.len())).sum();
            if self.blocks12.saturating_add(needed) > BLOCKS_PER_KEY12 {
                self.worn_out = true;
                self.close();
                return Err(Error::Closed);
            }
        }
        for piece in data.chunks(RECORD_MAX) {
            self.seal(APPLICATION_DATA, piece)?;
        }
        Ok(())
    }

    /// close_notify, sent: nothing more will be written. What the other
    /// side still sends may be read.
    pub fn close(&mut self) {
        if !self.closed && !matches!(self.state, State::Failed(_)) {
            self.closed = true;
            let _ = self.send_alert(Alert::CloseNotify);
        }
    }

    /// Bytes that came from the other side: every whole record among
    /// them (and those before) taken in. What it says to answer is then
    /// in `take_output`; application data, for `read`.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if let State::Failed(error) = self.state {
            return Err(error);
        }
        // After close_notify, nothing more is read (6.1).
        if self.peer_closed {
            return Ok(());
        }
        self.incoming.extend_from_slice(bytes);
        let mut at = 0;
        let result = loop {
            let Some(header) = self.incoming.get(at..at + 5) else { break Ok(()) };
            let header: [u8; 5] = header.try_into().unwrap_or([0; 5]);
            let length = usize::from(u16::from_be_bytes([header[3], header[4]]));
            // A protected record may be 256 bytes longer than its
            // content; one in the clear, not (5.1, 5.2).
            // In TLS 1.2 every record is protected once the read side has
            // switched (tls12-1).
            let protected = self.read.is_some() && (header[0] == APPLICATION_DATA || self.version == Some(Version::Tls12));
            if length > RECORD_MAX + if protected { 256 } else { 0 } {
                break Err(Alert::RecordOverflow);
            }
            if self.incoming.len() < at + 5 + length {
                break Ok(());
            }
            let mut body = self.incoming[at + 5..at + 5 + length].to_vec();
            at += 5 + length;
            let handled = self.record(&header, &mut body);
            keys::wipe(&mut body);
            if let Err(alert) = handled {
                break Err(alert);
            }
            if self.peer_closed || matches!(self.state, State::Failed(_)) {
                break Ok(());
            }
        };
        self.incoming.drain(..at.min(self.incoming.len()));
        match result {
            Ok(()) => match self.state {
                State::Failed(error) => Err(error),
                _ => Ok(()),
            },
            Err(alert) => Err(self.fail(alert)),
        }
    }

    /// Ends the connection over `alert`: said to the other side.
    fn fail(&mut self, alert: Alert) -> Error {
        let _ = self.send_alert(alert);
        let error = Error::Sent(alert);
        self.state = State::Failed(error);
        self.incoming.clear();
        self.messages.clear();
        error
    }

    fn send_alert(&mut self, alert: Alert) -> Result<(), Error> {
        let level = if matches!(alert, Alert::CloseNotify | Alert::UserCanceled | Alert::NoRenegotiation) { 1 } else { 2 };
        let body = [level, alert as u8];
        if self.write.is_some() {
            self.seal(ALERT, &body)
        } else {
            self.plain_record(ALERT, &body);
            Ok(())
        }
    }

    /// A record not protected: the hellos, and alerts before keys.
    fn plain_record(&mut self, kind: u8, content: &[u8]) {
        for piece in content.chunks(RECORD_MAX) {
            // A ClientHello's legacy_record_version is 0x0301, for old
            // middleboxes; 0x0303 after (5.1).
            let version = if kind == HANDSHAKE && self.state == State::WaitServerHello { 1 } else { 3 };
            self.outgoing.extend_from_slice(&[kind, 3, version]);
            self.outgoing.extend_from_slice(&(piece.len() as u16).to_be_bytes());
            self.outgoing.extend_from_slice(piece);
        }
    }

    /// A protected record of `kind`: the write keys moved on first if
    /// they have protected as many as they may.
    fn seal(&mut self, kind: u8, content: &[u8]) -> Result<(), Error> {
        if self.version == Some(Version::Tls12) {
            let Some(write) = self.write.as_mut() else { return Err(Error::Sent(Alert::InternalError)) };
            if matches!(write.cipher(), Cipher::Aes128Gcm | Cipher::Aes256Gcm) {
                self.blocks12 += blocks12(content.len());
            }
            return write.seal::<S>(kind, content, &mut self.outgoing).map_err(Error::Sent);
        }
        if kind == APPLICATION_DATA && self.write.as_ref().is_some_and(|write| write.sequence() >= keys::RECORDS_PER_KEY) {
            self.seal(HANDSHAKE, &message(KEY_UPDATE, &[0]))?;
            if let Some(write) = self.write.as_mut() {
                write.update::<S>();
            }
        }
        let Some(write) = self.write.as_mut() else { return Err(Error::Sent(Alert::InternalError)) };
        write.seal::<S>(kind, content, &mut self.outgoing).map_err(Error::Sent)
    }

    /// Handshake messages, sealed in as few records as they fit.
    fn seal_handshake(&mut self, bytes: &[u8]) -> Result<(), Alert> {
        for piece in bytes.chunks(RECORD_MAX) {
            self.seal(HANDSHAKE, piece).map_err(|_| Alert::InternalError)?;
        }
        Ok(())
    }

    fn handshaking(&self) -> bool {
        !matches!(self.state, State::Connected | State::Failed(_))
    }

    /// One record.
    fn record(&mut self, header: &[u8; 5], body: &mut [u8]) -> Result<(), Alert> {
        if self.version == Some(Version::Tls12) {
            return self.record12(header, body);
        }
        // The warnings passed over in front of a ServerHello (`alert`)
        // are counted in a row, as record12 counts them.
        if header[0] != ALERT {
            self.warnings = 0;
        }
        // A handshake message begun goes on in the next record, with
        // nothing else between (5.1).
        let mid_message = !self.messages.is_empty();
        match header[0] {
            // Sent by middleboxes' friends (D.4): one byte, 1, during the
            // handshake, unprotected; passed over.
            CHANGE_CIPHER_SPEC => {
                let begun = !matches!(self.state, State::WaitClientHello);
                if body != [1] || !self.handshaking() || !begun || mid_message {
                    return Err(Alert::UnexpectedMessage);
                }
                Ok(())
            }
            APPLICATION_DATA => {
                let Some(read) = self.read.as_mut() else { return Err(Alert::UnexpectedMessage) };
                let (kind, length) = read.open::<S>(header, body)?;
                let content = &body[..length];
                if mid_message && kind != HANDSHAKE {
                    return Err(Alert::UnexpectedMessage);
                }
                match kind {
                    HANDSHAKE => self.handshake_bytes(content),
                    ALERT => self.alert(content),
                    APPLICATION_DATA if self.state == State::Connected => {
                        self.plaintext.extend_from_slice(content);
                        Ok(())
                    }
                    _ => Err(Alert::UnexpectedMessage),
                }
            }
            // Unprotected: only before there are keys to read with - but
            // an alert may come in the clear from a peer that failed before
            // it had them, during the handshake: its reason is kept.
            HANDSHAKE if self.read.is_none() => self.handshake_bytes(body),
            ALERT if !mid_message && (self.read.is_none() || self.handshaking()) => self.alert(body),
            _ => Err(Alert::UnexpectedMessage),
        }
    }

    fn alert(&mut self, content: &[u8]) -> Result<(), Alert> {
        let &[level, description] = content else { return Err(Alert::DecodeError) };
        // TLS 1.2 (tls12-1): a warning unrecognized_name, which misconfigured
        // servers send, or user_canceled, passed over - at most 4 in a row.
        // The warning comes from such a server in front of its ServerHello
        // too (OpenSSL 1.0's, as it reads the ClientHello): passed over
        // then by a client that offered 1.2 - only before the first: after
        // a HelloRetryRequest only 1.3 can follow. The certificate is
        // checked for the name all the same.
        let unrecognized_name = level == 1 && description == 112;
        let before_hello12 = self.state == State::WaitServerHello && matches!(&self.side, Side::Client(client) if client.tls12);
        if (self.version == Some(Version::Tls12) && (unrecognized_name || description == 90)) || (before_hello12 && unrecognized_name) {
            self.warnings += 1;
            return if self.warnings > 4 { Err(Alert::UnexpectedMessage) } else { Ok(()) };
        }
        match description {
            0 => {
                self.peer_closed = true;
                Ok(())
            }
            // Given up: a close_notify follows; nothing ends yet.
            90 => Ok(()),
            _ => {
                self.state = State::Failed(Error::Received(description));
                self.incoming.clear();
                Ok(())
            }
        }
    }

    /// The warning no_renegotiation, sent - unless close_notify was:
    /// nothing is sealed after it (RFC 5246 7.2.1).
    fn refuse_renegotiation(&mut self) -> Result<(), Alert> {
        if self.closed {
            return Ok(());
        }
        self.send_alert(Alert::NoRenegotiation).map_err(|_| Alert::InternalError)
    }

    /// Handshake bytes: each whole message among them handled.
    fn handshake_bytes(&mut self, content: &[u8]) -> Result<(), Alert> {
        if content.is_empty() {
            return Err(Alert::UnexpectedMessage);
        }
        self.messages.extend_from_slice(content);
        loop {
            if self.messages.len() < 4 {
                return Ok(());
            }
            let length = usize::from(self.messages[1]) << 16 | usize::from(self.messages[2]) << 8 | usize::from(self.messages[3]);
            if length > MESSAGE_MAX {
                return Err(Alert::DecodeError);
            }
            if self.messages.len() < 4 + length {
                return Ok(());
            }
            let whole: Vec<u8> = self.messages.drain(..4 + length).collect();
            let changed_read = self.handle(&whole)?;
            // Messages may not span a change of keys (5.1).
            if changed_read && !self.messages.is_empty() {
                return Err(Alert::UnexpectedMessage);
            }
            if matches!(self.state, State::Failed(_)) {
                return Ok(());
            }
        }
    }

    /// One handshake message, whole. Returns whether the keys it is read
    /// with changed.
    fn handle(&mut self, whole: &[u8]) -> Result<bool, Alert> {
        let kind = whole[0];
        let body = &whole[4..];
        match (self.state, kind) {
            (State::WaitServerHello | State::WaitSecondServerHello, SERVER_HELLO) => self.server_hello(whole),
            (State::WaitCertificate12, CERTIFICATE) => self.certificate12(whole).map(|()| false),
            (State::WaitServerKeyExchange12, SERVER_KEY_EXCHANGE) => self.server_key_exchange12(whole).map(|()| false),
            (State::WaitServerHelloDone12, CERTIFICATE_REQUEST) => self.certificate_request12(whole).map(|()| false),
            (State::WaitServerHelloDone12 | State::WaitServerHelloDoneAfterRequest12, SERVER_HELLO_DONE) => self.server_hello_done12(whole).map(|()| false),
            (State::WaitServerFinished12, FINISHED) => self.server_finished12(whole).map(|()| false),
            (State::WaitClientKeyExchange12, CLIENT_KEY_EXCHANGE) => self.client_key_exchange12(whole).map(|()| false),
            (State::WaitClientFinished12, FINISHED) => self.client_finished12(whole).map(|()| false),
            // Renegotiation, refused (RFC 5746; tls12-1): a server's
            // HelloRequest or a client's ClientHello after a 1.2 handshake
            // is answered with a warning and passed over - never put in a
            // transcript (RFC 5246 7.4.1.1).
            (State::Connected, HELLO_REQUEST) if self.version == Some(Version::Tls12) && matches!(self.side, Side::Client(_)) => {
                if !body.is_empty() {
                    return Err(Alert::DecodeError);
                }
                self.refuse_renegotiation()?;
                Ok(false)
            }
            (State::Connected, CLIENT_HELLO) if self.version == Some(Version::Tls12) && matches!(self.side, Side::Server(_)) => {
                self.refuse_renegotiation()?;
                Ok(false)
            }
            (State::WaitEncryptedExtensions, ENCRYPTED_EXTENSIONS) => {
                let mut reader = Reader::new(body);
                let extensions = codec::extensions(&mut reader)?;
                reader.end()?;
                let Side::Client(client) = &self.side else { return Err(Alert::InternalError) };
                for &(kind, data) in &extensions {
                    if NOT_ENCRYPTED.contains(&kind) || TLS12_ONLY.contains(&kind) {
                        return Err(Alert::IllegalParameter);
                    }
                    if !client.offered.contains(&kind) {
                        return Err(Alert::UnsupportedExtension);
                    }
                    // server_name, answered: empty (RFC 6066, 3).
                    if kind == SERVER_NAME && !data.is_empty() {
                        return Err(Alert::DecodeError);
                    }
                }
                let answer = extensions.iter().find(|&&(kind, _)| kind == ALPN).map(|&(_, data)| alpn_answer(&client.alpn, data)).transpose()?;
                self.alpn = answer;
                self.transcript.extend_from_slice(whole);
                self.state = State::WaitCertificateOrRequest;
                Ok(false)
            }
            (State::WaitCertificateOrRequest, CERTIFICATE_REQUEST) => {
                let mut reader = Reader::new(body);
                let context = reader.vec8()?.rest().to_vec();
                let extensions = codec::extensions(&mut reader)?;
                reader.end()?;
                // During the handshake its context is empty, and it says
                // which signatures it takes (4.3.2).
                if !context.is_empty() {
                    return Err(Alert::IllegalParameter);
                }
                let Some(&(_, algorithms)) = extensions.iter().find(|&&(kind, _)| kind == SIGNATURE_ALGORITHMS) else {
                    return Err(Alert::MissingExtension);
                };
                let mut reader = Reader::new(algorithms);
                let mut list = reader.vec16()?;
                reader.end()?;
                let mut schemes = Vec::new();
                while !list.is_empty() {
                    schemes.push(list.u16()?);
                }
                if schemes.is_empty() {
                    return Err(Alert::DecodeError);
                }
                if let Side::Client(client) = &mut self.side {
                    client.requested = Some(context);
                    client.schemes = schemes;
                }
                self.transcript.extend_from_slice(whole);
                self.state = State::WaitCertificate;
                Ok(false)
            }
            (State::WaitCertificateOrRequest | State::WaitCertificate, CERTIFICATE) => self.server_certificate(whole).map(|()| false),
            (State::WaitCertificateVerify, CERTIFICATE_VERIFY) => self.certificate_verify(whole).map(|()| false),
            (State::WaitServerFinished, FINISHED) => self.server_finished(whole).map(|()| true),
            (State::WaitClientHello, CLIENT_HELLO) => self.client_hello_came(whole).map(|()| true),
            (State::WaitClientCertificate, CERTIFICATE) => self.client_certificate_came(whole).map(|()| false),
            (State::WaitClientCertificateVerify, CERTIFICATE_VERIFY) => self.client_certificate_verify(whole).map(|()| false),
            (State::WaitClientFinished, FINISHED) => self.client_finished(whole).map(|()| true),
            (State::Connected, NEW_SESSION_TICKET) if matches!(self.side, Side::Client(_)) && self.version == Some(Version::Tls13) => {
                // Resumption is not done here: read, and passed over.
                let mut reader = Reader::new(body);
                reader.take(8)?; // lifetime, age_add
                reader.vec8()?;
                if reader.vec16()?.is_empty() {
                    return Err(Alert::DecodeError);
                }
                codec::extensions(&mut reader)?;
                reader.end()?;
                Ok(false)
            }
            (State::Connected, KEY_UPDATE) if self.version == Some(Version::Tls13) => {
                let requested = match body {
                    [0] => false,
                    [1] => true,
                    [_] => return Err(Alert::IllegalParameter),
                    _ => return Err(Alert::DecodeError),
                };
                if let Some(read) = self.read.as_mut() {
                    read.update::<S>();
                }
                // Asked for one back: sent under the old key, then the new.
                if requested && !self.closed {
                    self.seal(HANDSHAKE, &message(KEY_UPDATE, &[0])).map_err(|_| Alert::InternalError)?;
                    if let Some(write) = self.write.as_mut() {
                        write.update::<S>();
                    }
                }
                Ok(true)
            }
            _ => Err(Alert::UnexpectedMessage),
        }
    }

    fn transcript_hash(&self) -> [u8; HASH] {
        S::sha256(&self.transcript)
    }

    /// The handshake secrets from the shared secret, and the keys of the
    /// handshake's protected part: the transcript now ends with the
    /// ServerHello.
    /// The handshake keys from the key exchange's secret, which is wiped.
    fn handshake_keys(&mut self, shared: &mut [u8]) {
        let mut handshake = keys::handshake_secret::<S>(shared);
        keys::wipe(shared);
        let hash = self.transcript_hash();
        self.client_handshake = keys::derive_secret::<S>(&handshake, b"c hs traffic", &hash);
        self.server_handshake = keys::derive_secret::<S>(&handshake, b"s hs traffic", &hash);
        self.master = keys::master_secret::<S>(&handshake);
        keys::wipe(&mut handshake);
        let (mine, theirs) = match self.side {
            Side::Client(_) => (self.client_handshake, self.server_handshake),
            Side::Server(_) => (self.server_handshake, self.client_handshake),
        };
        self.write = Some(Protection::new::<S>(self.cipher, &mine));
        self.read = Some(Protection::new::<S>(self.cipher, &theirs));
    }

    // The client's side.

    /// A ClientHello with `shares`: the first, or the second, after a
    /// HelloRetryRequest - the same but for the share asked for and the
    /// cookie, if it sent one (4.1.2).
    fn client_hello(&self, shares: &[Share], cookie: Option<&[u8]>) -> Vec<u8> {
        let Side::Client(client) = &self.side else { return Vec::new() };
        let mut w = Writer::new();
        w.u16(LEGACY_VERSION);
        w.bytes(&client.random);
        w.vector(1, |w| w.bytes(&client.session_id));
        w.vector(2, |w| {
            if !client.only12 {
                for cipher in Cipher::ALL {
                    w.u16(cipher.code());
                }
            }
            if client.tls12 {
                for suite in tls12::SUITES {
                    w.u16(suite.code);
                }
            }
        });
        w.vector(1, |w| w.u8(0));
        w.vector(2, |w| {
            // server_name: a DNS name only, never an address (RFC 6066, 3).
            if !client.name.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                w.u16(SERVER_NAME);
                w.vector(2, |w| {
                    w.vector(2, |w| {
                        w.u8(0);
                        w.vector(2, |w| w.bytes(client.name.as_bytes()));
                    })
                });
            }
            w.u16(SUPPORTED_GROUPS);
            w.vector(2, |w| {
                w.vector(2, |w| {
                    for group in GROUPS {
                        // A 1.2 client has no use for a 1.3 group.
                        if !(client.only12 && group == X25519MLKEM768) {
                            w.u16(group);
                        }
                    }
                })
            });
            w.u16(SIGNATURE_ALGORITHMS);
            w.vector(2, |w| {
                w.vector(2, |w| {
                    for scheme in SIGNATURE_SCHEMES {
                        w.u16(scheme);
                    }
                })
            });
            // A 1.2 client (this crate's tests) sends neither: as the 1.2
            // clients before 1.3 did.
            if !client.only12 {
                w.u16(SUPPORTED_VERSIONS);
                w.vector(2, |w| {
                    w.vector(1, |w| {
                        w.u16(TLS13);
                        if client.tls12 {
                            w.u16(TLS12);
                        }
                    })
                });
                w.u16(KEY_SHARE);
                w.vector(2, |w| {
                    w.vector(2, |w| {
                        for share in shares {
                            share.write(w);
                        }
                    })
                });
            }
            if let Some(cookie) = cookie {
                w.u16(COOKIE);
                w.vector(2, |w| w.vector(2, |w| w.bytes(cookie)));
            }
            // TLS 1.2's (tls12-1): the extended master secret (empty), the
            // renegotiation indication (an empty renegotiated_connection),
            // uncompressed points only.
            if client.tls12 {
                w.u16(EXTENDED_MASTER_SECRET);
                w.vector(2, |_| {});
                w.u16(RENEGOTIATION_INFO);
                w.vector(2, |w| w.vector(1, |_| {}));
                w.u16(EC_POINT_FORMATS);
                w.vector(2, |w| w.vector(1, |w| w.u8(0)));
            }
            if !client.alpn.is_empty() {
                w.u16(ALPN);
                w.vector(2, |w| {
                    w.vector(2, |w| {
                        for name in &client.alpn {
                            w.vector(1, |w| w.bytes(name));
                        }
                    })
                });
            }
        });
        message(CLIENT_HELLO, &w.bytes)
    }

    /// A ServerHello, or a HelloRetryRequest (a ServerHello with
    /// RETRY_RANDOM).
    /// Returns whether the keys it is read with changed (1.3's do).
    fn server_hello(&mut self, whole: &[u8]) -> Result<bool, Alert> {
        let mut reader = Reader::new(&whole[4..]);
        if reader.u16()? != LEGACY_VERSION {
            return Err(Alert::ProtocolVersion);
        }
        let random = reader.take(32)?;
        let session_id = reader.vec8()?.rest();
        let cipher = reader.u16()?;
        let compression = reader.u8()?;
        // A 1.2 ServerHello may end here, with no extensions at all.
        let extensions = if reader.is_empty() { Vec::new() } else { codec::extensions(&mut reader)? };
        reader.end()?;
        match extensions.iter().find(|&&(kind, _)| kind == SUPPORTED_VERSIONS) {
            Some(&(_, data)) if data == [0x03, 0x04] => {}
            // Another version in it - 0x0303 too (4.2.1).
            Some(_) => return Err(Alert::IllegalParameter),
            None => {
                let random: [u8; 32] = random.try_into().map_err(|_| Alert::DecodeError)?;
                return self.server_hello12(whole, random, session_id.len(), cipher, compression, &extensions).map(|()| false);
            }
        }
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        if session_id != client.session_id.as_slice() || compression != 0 {
            return Err(Alert::IllegalParameter);
        }
        let suite = Cipher::from_code(cipher).ok_or(Alert::IllegalParameter)?;
        if random == RETRY_RANDOM {
            return self.hello_retry(whole, cipher, &extensions).map(|()| false);
        }
        // After a HelloRetryRequest: its cipher suite (4.1.4). The group:
        // one the ClientHello sent a share of.
        if client.retry.is_some_and(|asked| asked != cipher) {
            return Err(Alert::IllegalParameter);
        }
        let mut chosen = None;
        for &(kind, data) in &extensions {
            match kind {
                SUPPORTED_VERSIONS => {}
                KEY_SHARE => {
                    let mut share = Reader::new(data);
                    let group = share.u16()?;
                    if !client.sent.contains(&group) {
                        return Err(Alert::IllegalParameter);
                    }
                    chosen = Some((group, share.vec16()?.rest()));
                    share.end()?;
                }
                // TLS 1.2's and EncryptedExtensions' own: not here (4.2).
                kind if TLS12_ONLY.contains(&kind) || kind == ALPN => return Err(Alert::IllegalParameter),
                // Not offered (pre_shared_key among them): not to be sent.
                _ => return Err(Alert::UnsupportedExtension),
            }
        }
        let (group, public) = chosen.ok_or(Alert::MissingExtension)?;
        let mut shared = match group {
            X25519 => {
                let public: [u8; 32] = public.try_into().map_err(|_| Alert::IllegalParameter)?;
                S::x25519_shared(&client.secret, &public).map_err(|_| Alert::IllegalParameter)?.to_vec()
            }
            SECP256R1 => {
                // 65 bytes, 04 || x || y, only (4.2.8.2); the shared
                // secret is x (7.4.2).
                let public: &[u8; 65] = public.try_into().map_err(|_| Alert::IllegalParameter)?;
                let secret = client.p256.as_ref().ok_or(Alert::InternalError)?;
                S::p256_ecdh_uncompressed(secret.as_bytes(), public).map_err(|_| Alert::IllegalParameter)?.to_vec()
            }
            _ => {
                // ML-KEM's ciphertext, then X25519's key; the secret
                // ML-KEM's, then X25519's. A ciphertext that is not ours
                // gives a secret the server does not have (implicit
                // rejection): the Finished then fails, as it should.
                if public.len() != HYBRID_SERVER_SHARE {
                    return Err(Alert::IllegalParameter);
                }
                let (ciphertext, x25519) = public.split_at(crypto::mlkem::CT);
                let x25519: [u8; 32] = x25519.try_into().map_err(|_| Alert::IllegalParameter)?;
                let ciphertext: &[u8; crypto::mlkem::CT] = ciphertext.try_into().map_err(|_| Alert::IllegalParameter)?;
                let mut ecdh = S::x25519_shared(&client.secret, &x25519).map_err(|_| Alert::IllegalParameter)?;
                let dk = client.mlkem.as_ref().ok_or(Alert::InternalError)?;
                let mut kem = S::mlkem768_decapsulate(dk, ciphertext);
                let mut shared = kem.to_vec();
                shared.extend_from_slice(&ecdh);
                keys::wipe(&mut kem);
                keys::wipe(&mut ecdh);
                shared
            }
        };
        keys::wipe(&mut client.secret);
        keys::wipe(&mut client.p256_seed);
        client.p256 = None;
        client.mlkem = None;
        client.session_id = Vec::new();
        self.cipher = suite;
        self.version = Some(Version::Tls13);
        self.transcript.extend_from_slice(whole);
        self.handshake_keys(&mut shared);
        self.state = State::WaitEncryptedExtensions;
        Ok(true)
    }

    /// A HelloRetryRequest (4.1.4): the server wants a share of another
    /// group, or a cookie back, or both. Answered with a second
    /// ClientHello. Refused: a second one; one asking for a group not
    /// offered or the one already shared; one that would change nothing.
    fn hello_retry(&mut self, whole: &[u8], cipher: u16, extensions: &[(u16, &[u8])]) -> Result<(), Alert> {
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        if client.retry.is_some() {
            return Err(Alert::UnexpectedMessage);
        }
        let (mut asked, mut cookie) = (None, None);
        for &(kind, data) in extensions {
            let mut reader = Reader::new(data);
            match kind {
                // 0x0304, checked above.
                SUPPORTED_VERSIONS => {
                    reader.u16()?;
                }
                // The selected group alone, no share (4.2.8).
                KEY_SHARE => asked = Some(reader.u16()?),
                COOKIE => {
                    let value = reader.vec16()?.rest();
                    if value.is_empty() {
                        return Err(Alert::DecodeError);
                    }
                    cookie = Some(value.to_vec());
                }
                kind if TLS12_ONLY.contains(&kind) || kind == ALPN => return Err(Alert::IllegalParameter),
                _ => return Err(Alert::UnsupportedExtension),
            }
            reader.end()?;
        }
        // A group not offered, or one already shared; or nothing asked.
        if asked.is_some_and(|group| !GROUPS.contains(&group) || client.sent.contains(&group)) || (asked.is_none() && cookie.is_none()) {
            return Err(Alert::IllegalParameter);
        }
        client.retry = Some(cipher);
        // The share asked for alone; or, for a cookie alone, the same
        // shares again.
        if let Some(group) = asked {
            client.sent = alloc::vec![group];
            client.mlkem = None;
        }
        let shares = client_shares::<S>(client)?;
        // The transcript: the first ClientHello becomes the hash of it
        // (4.4.1), then the HelloRetryRequest.
        let first = self.transcript_hash();
        self.transcript = message(MESSAGE_HASH, &first);
        self.transcript.extend_from_slice(whole);
        let hello = self.client_hello(&shares, cookie.as_deref());
        // legacy_record_version 0x0303 from here (5.1).
        self.state = State::WaitSecondServerHello;
        self.transcript.extend_from_slice(&hello);
        self.plain_record(HANDSHAKE, &hello);
        Ok(())
    }

    fn server_certificate(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        if !reader.vec8()?.is_empty() {
            return Err(Alert::IllegalParameter);
        }
        let mut list = reader.vec24()?;
        reader.end()?;
        let mut chain: Vec<&[u8]> = Vec::new();
        while !list.is_empty() {
            let certificate = list.vec24()?.rest();
            list.vec16()?;
            if certificate.is_empty() {
                return Err(Alert::DecodeError);
            }
            chain.push(certificate);
        }
        if chain.is_empty() {
            return Err(Alert::DecodeError);
        }
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        let key = match &client.trust {
            Trust::Anchors(anchors) => anchors.check::<S>(&chain, &client.name, client.now)?,
            #[cfg(test)]
            Trust::Anyone => x509::PublicKey::Ed25519([0; 32]),
        };
        client.key = Some(key);
        client.chain = chain.iter().map(|der| der.to_vec()).collect();
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitCertificateVerify;
        Ok(())
    }

    fn certificate_verify(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        let scheme = reader.u16()?;
        let signature = reader.vec16()?.rest();
        reader.end()?;
        let content = verify_content(b"TLS 1.3, server CertificateVerify", &self.transcript_hash());
        let Side::Client(client) = &self.side else { return Err(Alert::InternalError) };
        match &client.trust {
            Trust::Anchors(_) => {
                let key = client.key.as_ref().ok_or(Alert::InternalError)?;
                check_signature::<S>(key, scheme, &content, signature)?;
            }
            #[cfg(test)]
            Trust::Anyone => {}
        }
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitServerFinished;
        Ok(())
    }

    fn server_finished(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let expected = keys::finished::<S>(&self.server_handshake, &self.transcript_hash());
        if !crypto::ct::equal(&whole[4..], &expected) {
            return Err(Alert::DecryptError);
        }
        self.transcript.extend_from_slice(whole);
        let hash = self.transcript_hash();
        let mut client_traffic = keys::derive_secret::<S>(&self.master, b"c ap traffic", &hash);
        let mut server_traffic = keys::derive_secret::<S>(&self.master, b"s ap traffic", &hash);
        self.exporter = keys::derive_secret::<S>(&self.master, b"exp master", &hash);
        self.read = Some(Protection::new::<S>(self.cipher, &server_traffic));
        // The client's flight, under its handshake keys: if a certificate
        // was asked for, its chain and CertificateVerify - or an empty
        // Certificate, without one or a scheme the server takes - then its
        // Finished.
        let mut flight = Vec::new();
        let asked = match &mut self.side {
            Side::Client(client) => client.requested.take().map(|context| {
                let identity = client.identity.take().filter(|identity| client.schemes.contains(&identity.signer.scheme()));
                (context, identity)
            }),
            Side::Server(_) => None,
        };
        if let Some((context, mut identity)) = asked {
            let mut w = Writer::new();
            w.vector(1, |w| w.bytes(&context));
            w.vector(3, |w| {
                for certificate in identity.iter().flat_map(|identity| identity.chain.iter()) {
                    w.vector(3, |w| w.bytes(certificate));
                    w.vector(2, |_| {});
                }
            });
            if w.bytes.len() > MESSAGE_MAX {
                return Err(Alert::InternalError);
            }
            let certificate = message(CERTIFICATE, &w.bytes);
            self.transcript.extend_from_slice(&certificate);
            flight.extend_from_slice(&certificate);
            if let Some(identity) = identity.as_mut() {
                let content = verify_content(b"TLS 1.3, client CertificateVerify", &self.transcript_hash());
                let Some(signature) = identity.signer.sign(&content) else {
                    self.signer_refused = true;
                    return Err(Alert::InternalError);
                };
                let mut w = Writer::new();
                w.u16(identity.signer.scheme());
                w.vector(2, |w| w.bytes(&signature));
                let verify = message(CERTIFICATE_VERIFY, &w.bytes);
                self.transcript.extend_from_slice(&verify);
                flight.extend_from_slice(&verify);
            }
        }
        let finished = keys::finished::<S>(&self.client_handshake, &self.transcript_hash());
        let finished = message(FINISHED, &finished);
        self.transcript.extend_from_slice(&finished);
        flight.extend_from_slice(&finished);
        self.seal_handshake(&flight)?;
        self.write = Some(Protection::new::<S>(self.cipher, &client_traffic));
        keys::wipe(&mut client_traffic);
        keys::wipe(&mut server_traffic);
        self.forget_handshake();
        self.state = State::Connected;
        Ok(())
    }

    fn forget_handshake(&mut self) {
        keys::wipe(&mut self.client_handshake);
        keys::wipe(&mut self.server_handshake);
        keys::wipe(&mut self.master);
        self.transcript = Vec::new();
    }

    // The server's side.

    fn client_hello_came(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        // legacy_version: only where supported_versions is not there (4.2.1).
        let legacy = reader.u16()?;
        let client_random: [u8; 32] = reader.take(32)?.try_into().map_err(|_| Alert::DecodeError)?;
        let session_id = reader.vec8()?.rest();
        if session_id.len() > 32 {
            return Err(Alert::IllegalParameter);
        }
        let mut suites = reader.vec16()?;
        let mut offered = Vec::new();
        while !suites.is_empty() {
            offered.push(suites.u16()?);
        }
        let compression = reader.vec8()?.rest();
        // A 1.2 ClientHello may end here, with no extensions.
        let extensions = if reader.is_empty() { Vec::new() } else { codec::extensions(&mut reader)? };
        reader.end()?;
        let find = |kind: u16| extensions.iter().find(|&&(found, _)| found == kind).map(|&(_, data)| data);
        let Side::Server(server) = &self.side else { return Err(Alert::InternalError) };
        let (take12, take13) = (server.tls12, server.tls13);
        let tls13 = match find(SUPPORTED_VERSIONS) {
            Some(data) => {
                let mut reader = Reader::new(data);
                let mut versions = reader.vec8()?;
                reader.end()?;
                let (mut has13, mut has12) = (false, false);
                while !versions.is_empty() {
                    match versions.u16()? {
                        TLS13 => has13 = true,
                        TLS12 => has12 = true,
                        _ => {}
                    }
                }
                if has13 && take13 {
                    true
                } else if has12 && take12 {
                    false
                } else {
                    return Err(Alert::ProtocolVersion);
                }
            }
            None if legacy >= TLS12 && take12 => false,
            None => return Err(Alert::ProtocolVersion),
        };
        if !tls13 {
            return self.client_hello12(whole, client_random, &offered, compression, &extensions);
        }
        if compression != [0] {
            return Err(Alert::IllegalParameter);
        }
        // pre_shared_key, if there, is the last (4.2.11).
        if extensions.iter().position(|&(kind, _)| kind == PRE_SHARED_KEY).is_some_and(|at| at + 1 != extensions.len()) {
            return Err(Alert::IllegalParameter);
        }
        let chosen = alpn_choose(&server.alpn, find(ALPN))?;
        self.cipher = Cipher::ALL.into_iter().find(|cipher| offered.contains(&cipher.code())).ok_or(Alert::HandshakeFailure)?;
        let list16 = |data: Option<&[u8]>| -> Result<Vec<u16>, Alert> {
            let mut reader = Reader::new(data.ok_or(Alert::MissingExtension)?);
            let mut list = reader.vec16()?;
            reader.end()?;
            let mut values = Vec::new();
            while !list.is_empty() {
                values.push(list.u16()?);
            }
            Ok(values)
        };
        // The scheme of the server's key must be one the client takes.
        let Side::Server(server) = &self.side else { return Err(Alert::InternalError) };
        if !list16(find(SIGNATURE_ALGORITHMS))?.contains(&server.key.scheme()) {
            return Err(Alert::HandshakeFailure);
        }
        let supported = list16(find(SUPPORTED_GROUPS))?;
        if !supported.iter().any(|group| GROUPS.contains(group)) {
            return Err(Alert::HandshakeFailure);
        }
        let mut shares = Reader::new(find(KEY_SHARE).ok_or(Alert::MissingExtension)?);
        let mut list = shares.vec16()?;
        shares.end()?;
        let (mut groups, mut x25519, mut p256, mut hybrid) = (Vec::new(), None, None, None);
        while !list.is_empty() {
            let group = list.u16()?;
            let key = list.vec16()?.rest();
            // One share a group, and only of groups it says it supports
            // (4.2.8).
            if groups.contains(&group) || !supported.contains(&group) {
                return Err(Alert::IllegalParameter);
            }
            groups.push(group);
            match group {
                X25519 => x25519 = Some(<[u8; 32]>::try_from(key).map_err(|_| Alert::IllegalParameter)?),
                SECP256R1 => p256 = Some(<[u8; 65]>::try_from(key).map_err(|_| Alert::IllegalParameter)?),
                X25519MLKEM768 => hybrid = Some(<[u8; HYBRID_CLIENT_SHARE]>::try_from(key).map_err(|_| Alert::IllegalParameter)?),
                _ => {}
            }
        }
        let session_id = session_id.to_vec();
        let Side::Server(server) = &mut self.side else { return Err(Alert::InternalError) };
        // X25519MLKEM768's share if it came, else X25519's, else P-256's.
        // A group supported with no share: a HelloRetryRequest would ask
        // for one - not sent here.
        let (mut shared, our_share) = if let Some(public) = hybrid {
            // The client's encapsulation key, then its X25519 key: a key
            // that fails ML-KEM's check (a coefficient >= q), or an X25519
            // key that gives zeros, refused.
            let (ek, x25519) = public.split_at(crypto::mlkem::EK);
            let ek: &[u8; crypto::mlkem::EK] = ek.try_into().map_err(|_| Alert::IllegalParameter)?;
            let x25519: [u8; 32] = x25519.try_into().map_err(|_| Alert::IllegalParameter)?;
            let mut ecdh = S::x25519_shared(&server.secret, &x25519).map_err(|_| Alert::IllegalParameter)?;
            let (mut kem, ciphertext) = S::mlkem768_encapsulate(ek, &server.mlkem_random).map_err(|_| Alert::IllegalParameter)?;
            let mut shared = kem.to_vec();
            shared.extend_from_slice(&ecdh);
            keys::wipe(&mut kem);
            keys::wipe(&mut ecdh);
            let mut ours = ciphertext.to_vec();
            ours.extend_from_slice(&S::x25519_public(&server.secret));
            (shared, Share::Hybrid(ours))
        } else if let Some(public) = x25519 {
            let shared = S::x25519_shared(&server.secret, &public).map_err(|_| Alert::IllegalParameter)?;
            (shared.to_vec(), Share::X25519(S::x25519_public(&server.secret)))
        } else if let Some(public) = p256 {
            let (secret, ours) = p256_keypair::<S>(&server.secret).ok_or(Alert::InternalError)?;
            let shared = S::p256_ecdh_uncompressed(secret.as_bytes(), &public).map_err(|_| Alert::IllegalParameter)?;
            (shared.to_vec(), Share::P256(ours))
        } else {
            return Err(Alert::HandshakeFailure);
        };
        keys::wipe(&mut server.secret);
        keys::wipe(&mut server.mlkem_random);
        let random = server.random;
        self.version = Some(Version::Tls13);
        self.transcript.extend_from_slice(whole);

        // ServerHello, in the clear.
        let mut w = Writer::new();
        w.u16(LEGACY_VERSION);
        w.bytes(&random);
        w.vector(1, |w| w.bytes(&session_id));
        w.u16(self.cipher.code());
        w.u8(0);
        w.vector(2, |w| {
            w.u16(SUPPORTED_VERSIONS);
            w.vector(2, |w| w.u16(TLS13));
            w.u16(KEY_SHARE);
            w.vector(2, |w| our_share.write(w));
        });
        let hello = message(SERVER_HELLO, &w.bytes);
        self.transcript.extend_from_slice(&hello);
        self.plain_record(HANDSHAKE, &hello);
        self.handshake_keys(&mut shared);

        // EncryptedExtensions (ALPN's answer, or none), Certificate,
        // CertificateVerify, Finished: protected.
        let mut w = Writer::new();
        w.vector(2, |w| {
            if let Some(name) = &chosen {
                write_alpn(w, name);
            }
        });
        self.alpn = chosen;
        let mut flight = message(ENCRYPTED_EXTENSIONS, &w.bytes);
        self.transcript.extend_from_slice(&flight);
        let Side::Server(server) = &self.side else { return Err(Alert::InternalError) };
        // A client's certificate asked for (4.3.2): an empty context, and
        // the schemes it can check.
        if server.check.is_some() {
            let mut w = Writer::new();
            w.vector(1, |_| {});
            w.vector(2, |w| {
                w.u16(SIGNATURE_ALGORITHMS);
                w.vector(2, |w| {
                    w.vector(2, |w| {
                        for scheme in CLIENT_SCHEMES {
                            w.u16(scheme);
                        }
                    })
                });
            });
            let request = message(CERTIFICATE_REQUEST, &w.bytes);
            self.transcript.extend_from_slice(&request);
            flight.extend_from_slice(&request);
        }
        let mut w = Writer::new();
        w.vector(1, |_| {});
        w.vector(3, |w| {
            for certificate in &server.chain {
                w.vector(3, |w| w.bytes(certificate));
                w.vector(2, |_| {});
            }
        });
        if w.bytes.len() > MESSAGE_MAX {
            return Err(Alert::InternalError);
        }
        let certificate = message(CERTIFICATE, &w.bytes);
        self.transcript.extend_from_slice(&certificate);
        flight.extend_from_slice(&certificate);
        let content = verify_content(b"TLS 1.3, server CertificateVerify", &self.transcript_hash());
        let signature = sign_with::<S>(&server.key, &content).ok_or(Alert::InternalError)?;
        let mut w = Writer::new();
        w.u16(server.key.scheme());
        w.vector(2, |w| w.bytes(&signature));
        let verify = message(CERTIFICATE_VERIFY, &w.bytes);
        self.transcript.extend_from_slice(&verify);
        flight.extend_from_slice(&verify);
        let finished = keys::finished::<S>(&self.server_handshake, &self.transcript_hash());
        let finished = message(FINISHED, &finished);
        self.transcript.extend_from_slice(&finished);
        flight.extend_from_slice(&finished);
        self.seal_handshake(&flight)?;

        // The application traffic secrets: the server's keys now; the
        // client's once its Finished checks.
        let hash = self.transcript_hash();
        let mut server_traffic = keys::derive_secret::<S>(&self.master, b"s ap traffic", &hash);
        let client_traffic = keys::derive_secret::<S>(&self.master, b"c ap traffic", &hash);
        self.exporter = keys::derive_secret::<S>(&self.master, b"exp master", &hash);
        self.write = Some(Protection::new::<S>(self.cipher, &server_traffic));
        keys::wipe(&mut server_traffic);
        let mut asked = false;
        if let Side::Server(server) = &mut self.side {
            server.client_traffic = client_traffic;
            asked = server.check.is_some();
        }
        self.state = if asked { State::WaitClientCertificate } else { State::WaitClientFinished };
        Ok(())
    }

    /// The client's Certificate, asked for: its chain checked, or none -
    /// refused if one is required.
    fn client_certificate_came(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        // Our CertificateRequest's context, empty.
        if !reader.vec8()?.is_empty() {
            return Err(Alert::IllegalParameter);
        }
        let mut list = reader.vec24()?;
        reader.end()?;
        let mut chain: Vec<&[u8]> = Vec::new();
        while !list.is_empty() {
            let certificate = list.vec24()?.rest();
            list.vec16()?;
            if certificate.is_empty() {
                return Err(Alert::DecodeError);
            }
            chain.push(certificate);
        }
        let Side::Server(server) = &mut self.side else { return Err(Alert::InternalError) };
        let check = server.check.as_ref().ok_or(Alert::InternalError)?;
        if chain.is_empty() {
            if check.required {
                return Err(Alert::CertificateRequired);
            }
            self.transcript.extend_from_slice(whole);
            self.state = State::WaitClientFinished;
            return Ok(());
        }
        server.client_key = Some(check.anchors.check_client::<S>(&chain, check.now)?);
        server.client_chain = chain.iter().map(|der| der.to_vec()).collect();
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitClientCertificateVerify;
        Ok(())
    }

    fn client_certificate_verify(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        let scheme = reader.u16()?;
        let signature = reader.vec16()?.rest();
        reader.end()?;
        // Only what the CertificateRequest named.
        if !CLIENT_SCHEMES.contains(&scheme) {
            return Err(Alert::IllegalParameter);
        }
        let content = verify_content(b"TLS 1.3, client CertificateVerify", &self.transcript_hash());
        let Side::Server(server) = &mut self.side else { return Err(Alert::InternalError) };
        let key = server.client_key.take().ok_or(Alert::InternalError)?;
        check_signature::<S>(&key, scheme, &content, signature)?;
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitClientFinished;
        Ok(())
    }

    fn client_finished(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let expected = keys::finished::<S>(&self.client_handshake, &self.transcript_hash());
        if !crypto::ct::equal(&whole[4..], &expected) {
            return Err(Alert::DecryptError);
        }
        let Side::Server(server) = &mut self.side else { return Err(Alert::InternalError) };
        self.read = Some(Protection::new::<S>(self.cipher, &server.client_traffic));
        keys::wipe(&mut server.client_traffic);
        self.forget_handshake();
        self.state = State::Connected;
        Ok(())
    }
}

#[cfg(test)]
mod rfc8448;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests12;
