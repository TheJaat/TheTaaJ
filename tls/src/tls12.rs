//! TLS 1.2 (RFC 5246; tls12-1), the safe subset only - see
//! docs/design/tls12.md: ECDHE (X25519, P-256) with AEAD suites, the
//! extended master secret (RFC 7627) and the renegotiation indication
//! (RFC 5746) required, no renegotiation, no resumption.
//!
//! This file has the suites, the PRF and the secrets made with it; the
//! handshake is `Connection`'s, in lib.rs's `impl` blocks below.

use crypto::Suite;

use crate::keys::{wipe, Cipher};

/// The hash of a suite: its PRF's HMAC and its transcript's hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha256,
    Sha384,
}

impl Hash {
    pub fn length(self) -> usize {
        match self {
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
        }
    }

    /// The hash of `data`, in the first `length()` bytes.
    pub fn digest<S: Suite>(self, data: &[u8]) -> [u8; 48] {
        let mut out = [0u8; 48];
        match self {
            Hash::Sha256 => out[..32].copy_from_slice(&S::sha256(data)),
            Hash::Sha384 => out = S::sha384(data),
        }
        out
    }

    /// HMAC of `data` with `key`, in the first `length()` bytes.
    fn hmac<S: Suite>(self, key: &[u8], data: &[u8]) -> [u8; 48] {
        let mut out = [0u8; 48];
        match self {
            Hash::Sha256 => out[..32].copy_from_slice(&S::hmac_sha256(key, data)),
            Hash::Sha384 => out = S::hmac_sha384(key, data),
        }
        out
    }
}

/// Who authenticates the key exchange: the server's certificate's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    /// ECDHE_ECDSA: an ECDSA (P-256, P-384) or Ed25519 key (RFC 8422).
    Ecdsa,
    /// ECDHE_RSA: an RSA key.
    Rsa,
}

/// A TLS 1.2 cipher suite this crate speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CipherSuite {
    pub code: u16,
    pub name: &'static str,
    pub cipher: Cipher,
    pub hash: Hash,
    pub auth: Auth,
}

/// The suites, in the order this side prefers them: AES-128-GCM, then
/// ChaCha20-Poly1305 (as TLS 1.3's here), then AES-256-GCM - each with
/// an ECDSA key first.
pub const SUITES: [CipherSuite; 6] = [
    CipherSuite { code: 0xC02B, name: "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256", cipher: Cipher::Aes128Gcm, hash: Hash::Sha256, auth: Auth::Ecdsa },
    CipherSuite { code: 0xC02F, name: "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256", cipher: Cipher::Aes128Gcm, hash: Hash::Sha256, auth: Auth::Rsa },
    CipherSuite { code: 0xCCA9, name: "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256", cipher: Cipher::ChaCha20Poly1305, hash: Hash::Sha256, auth: Auth::Ecdsa },
    CipherSuite { code: 0xCCA8, name: "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256", cipher: Cipher::ChaCha20Poly1305, hash: Hash::Sha256, auth: Auth::Rsa },
    CipherSuite { code: 0xC02C, name: "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384", cipher: Cipher::Aes256Gcm, hash: Hash::Sha384, auth: Auth::Ecdsa },
    CipherSuite { code: 0xC030, name: "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384", cipher: Cipher::Aes256Gcm, hash: Hash::Sha384, auth: Auth::Rsa },
];

pub fn suite(code: u16) -> Option<CipherSuite> {
    SUITES.into_iter().find(|suite| suite.code == code)
}

/// The TLS 1.3 suites' names (B.4), for `Connection::suite_name`.
pub fn name13(cipher: Cipher) -> &'static str {
    match cipher {
        Cipher::Aes128Gcm => "TLS_AES_128_GCM_SHA256",
        Cipher::ChaCha20Poly1305 => "TLS_CHACHA20_POLY1305_SHA256",
        Cipher::Aes256Gcm => "TLS_AES_256_GCM_SHA384",
    }
}

/// The PRF (RFC 5246, 5): P_hash(secret, label || seed), `out.len()`
/// bytes - A(0) = label || seed, A(i) = HMAC(secret, A(i - 1)), and the
/// output HMAC(secret, A(i) || label || seed) for i = 1, 2, ...
pub fn prf<S: Suite>(hash: Hash, secret: &[u8], label: &[u8], seed: &[u8], out: &mut [u8]) {
    let n = hash.length();
    let mut label_seed = alloc::vec::Vec::with_capacity(label.len() + seed.len());
    label_seed.extend_from_slice(label);
    label_seed.extend_from_slice(seed);
    let mut a = hash.hmac::<S>(secret, &label_seed);
    let mut input = alloc::vec::Vec::with_capacity(n + label_seed.len());
    for piece in out.chunks_mut(n) {
        input.clear();
        input.extend_from_slice(&a[..n]);
        input.extend_from_slice(&label_seed);
        let mut block = hash.hmac::<S>(secret, &input);
        piece.copy_from_slice(&block[..piece.len()]);
        wipe(&mut block);
        let next = hash.hmac::<S>(secret, &a[..n]);
        wipe(&mut a);
        a = next;
    }
    wipe(&mut a);
    wipe(&mut input);
}

/// The master secret's length (RFC 5246, 8.1).
pub const MASTER: usize = 48;
/// Finished's verify_data (RFC 5246, 7.4.9).
pub const VERIFY: usize = 12;

/// The extended master secret (RFC 7627, 4): PRF(pre_master_secret,
/// "extended master secret", session_hash), the session hash the hash of
/// the handshake's messages through the ClientKeyExchange.
pub fn extended_master_secret<S: Suite>(hash: Hash, pre_master: &[u8], session_hash: &[u8]) -> [u8; MASTER] {
    let mut master = [0u8; MASTER];
    prf::<S>(hash, pre_master, b"extended master secret", session_hash, &mut master);
    master
}

/// A Finished's verify_data (RFC 5246, 7.4.9): PRF(master_secret,
/// "client finished" or "server finished", the hash of the handshake's
/// messages before it).
pub fn finished<S: Suite>(hash: Hash, master: &[u8; MASTER], client: bool, transcript_hash: &[u8]) -> [u8; VERIFY] {
    let mut verify = [0u8; VERIFY];
    let label: &[u8] = if client { b"client finished" } else { b"server finished" };
    prf::<S>(hash, master, label, transcript_hash, &mut verify);
    verify
}

/// The key block (RFC 5246, 6.3): PRF(master_secret, "key expansion",
/// server_random || client_random), cut into the client's and the
/// server's write keys and IVs (AEAD suites have no MAC keys). Wiped when
/// dropped.
pub struct KeyBlock {
    bytes: [u8; 88],
    key: usize,
    iv: usize,
}

impl KeyBlock {
    pub fn new<S: Suite>(suite: &CipherSuite, master: &[u8; MASTER], client_random: &[u8; 32], server_random: &[u8; 32]) -> KeyBlock {
        let (key, iv) = (suite.cipher.key_length(), suite.cipher.iv_length12());
        let mut block = KeyBlock { bytes: [0; 88], key, iv };
        let mut seed = [0u8; 64];
        seed[..32].copy_from_slice(server_random);
        seed[32..].copy_from_slice(client_random);
        prf::<S>(suite.hash, master, b"key expansion", &seed, &mut block.bytes[..2 * (key + iv)]);
        block
    }

    pub fn client_key(&self) -> &[u8] {
        &self.bytes[..self.key]
    }

    pub fn server_key(&self) -> &[u8] {
        &self.bytes[self.key..2 * self.key]
    }

    pub fn client_iv(&self) -> &[u8] {
        &self.bytes[2 * self.key..2 * self.key + self.iv]
    }

    pub fn server_iv(&self) -> &[u8] {
        &self.bytes[2 * self.key + self.iv..2 * (self.key + self.iv)]
    }
}

impl Drop for KeyBlock {
    fn drop(&mut self) {
        wipe(&mut self.bytes);
    }
}

/// The last 8 bytes of a TLS 1.3 server's random when it negotiates TLS
/// 1.2 (RFC 8446, 4.1.3), and when it negotiates 1.1 or below.
pub const DOWNGRADE_12: [u8; 8] = *b"DOWNGRD\x01";
pub const DOWNGRADE_11: [u8; 8] = *b"DOWNGRD\x00";

// The handshake (RFC 5246 7.3-7.4), as `Connection`'s.

use alloc::vec::Vec;

use crate::codec::{Reader, Writer};
use crate::keys::Protection;
use crate::x509::{self, Algorithm, PublicKey};
use crate::*;
use crypto::rsa::Digest;

/// TLS 1.2's named_curve ECParameters (RFC 8422 5.4).
const NAMED_CURVE: u8 = 3;
/// ec_point_formats' uncompressed (RFC 8422 5.1.2).
const UNCOMPRESSED: u8 = 0;

/// A ServerKeyExchange's signature (RFC 8422 5.4; RFC 5246 7.4.1.4.1)
/// by `key` with `scheme` over `content`: a scheme the client offered,
/// of the leaf's key, of the suite's kind. In 1.2 an ECDSA scheme names
/// its hash, not its curve.
fn check_signature12<S: Suite>(auth: Auth, key: &PublicKey, scheme: u16, content: &[u8], signature: &[u8]) -> Result<(), Alert> {
    let algorithm = match (auth, scheme, key) {
        (Auth::Ecdsa, ED25519, PublicKey::Ed25519(_)) => Algorithm::Ed25519,
        (Auth::Ecdsa, ECDSA_P256_SHA256, PublicKey::P256(_) | PublicKey::P384(_)) => Algorithm::Ecdsa(Digest::Sha256),
        (Auth::Ecdsa, ECDSA_P384_SHA384, PublicKey::P256(_) | PublicKey::P384(_)) => Algorithm::Ecdsa(Digest::Sha384),
        (Auth::Rsa, RSA_PSS_RSAE_SHA256, PublicKey::Rsa { .. }) => Algorithm::RsaPss(Digest::Sha256),
        (Auth::Rsa, RSA_PSS_RSAE_SHA384, PublicKey::Rsa { .. }) => Algorithm::RsaPss(Digest::Sha384),
        (Auth::Rsa, RSA_PSS_RSAE_SHA512, PublicKey::Rsa { .. }) => Algorithm::RsaPss(Digest::Sha512),
        (Auth::Rsa, RSA_PKCS1_SHA256, PublicKey::Rsa { .. }) => Algorithm::RsaPkcs1(Digest::Sha256),
        (Auth::Rsa, RSA_PKCS1_SHA384, PublicKey::Rsa { .. }) => Algorithm::RsaPkcs1(Digest::Sha384),
        (Auth::Rsa, RSA_PKCS1_SHA512, PublicKey::Rsa { .. }) => Algorithm::RsaPkcs1(Digest::Sha512),
        _ => return Err(Alert::IllegalParameter),
    };
    if !x509::verify::<S>(key, algorithm, content, signature) {
        return Err(Alert::DecryptError);
    }
    Ok(())
}

/// A 1.2 Certificate's chain (RFC 5246 7.4.2): no context, no
/// extensions a certificate. None of them empty, and at least one.
fn read_chain(body: &[u8]) -> Result<Vec<&[u8]>, Alert> {
    let mut reader = Reader::new(body);
    let mut list = reader.vec24()?;
    reader.end()?;
    let mut chain = Vec::new();
    while !list.is_empty() {
        let certificate = list.vec24()?.rest();
        if certificate.is_empty() {
            return Err(Alert::DecodeError);
        }
        chain.push(certificate);
    }
    if chain.is_empty() {
        return Err(Alert::DecodeError);
    }
    Ok(chain)
}

/// An ec_point_formats list (RFC 8422 5.1.2): it must hold uncompressed.
fn point_formats_ok(data: &[u8]) -> Result<(), Alert> {
    let mut reader = Reader::new(data);
    let list = reader.vec8()?.rest();
    reader.end()?;
    if list.is_empty() {
        return Err(Alert::DecodeError);
    }
    if !list.contains(&UNCOMPRESSED) {
        return Err(Alert::IllegalParameter);
    }
    Ok(())
}

/// The ECDHE secret and our point for `group`, from a 32-byte seed: X25519's
/// key itself, or P-256's pair made from it (`p256_keypair`). The peer's
/// point must be the group's size and form; one that gives no secret
/// (X25519's zeros, a point off P-256) is illegal_parameter.
fn ecdhe<S: Suite>(group: u16, seed: &[u8; 32], peer: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Alert> {
    match group {
        X25519 => {
            let peer: [u8; 32] = peer.try_into().map_err(|_| Alert::IllegalParameter)?;
            let shared = S::x25519_shared(seed, &peer).map_err(|_| Alert::IllegalParameter)?;
            Ok((shared.to_vec(), S::x25519_public(seed).to_vec()))
        }
        SECP256R1 => {
            let peer: &[u8; 65] = peer.try_into().map_err(|_| Alert::IllegalParameter)?;
            let (secret, public) = p256_keypair::<S>(seed).ok_or(Alert::InternalError)?;
            let shared = S::p256_ecdh_uncompressed(secret.as_bytes(), peer).map_err(|_| Alert::IllegalParameter)?;
            let mut ours = alloc::vec![4u8];
            ours.extend_from_slice(&public);
            Ok((shared.to_vec(), ours))
        }
        _ => Err(Alert::IllegalParameter),
    }
}

impl<S: Suite> Connection<S> {
    fn suite12(&self) -> Result<CipherSuite, Alert> {
        self.suite12.ok_or(Alert::InternalError)
    }

    /// The hash of the transcript so far, with the suite's hash.
    fn hash12(&self) -> Result<Vec<u8>, Alert> {
        let hash = self.suite12()?.hash;
        Ok(hash.digest::<S>(&self.transcript)[..hash.length()].to_vec())
    }

    /// From the pre-master secret (wiped) and the transcript through the
    /// ClientKeyExchange: the extended master secret, and the key block.
    fn master12(&mut self, pre_master: &mut [u8]) -> Result<KeyBlock, Alert> {
        let suite = self.suite12()?;
        let session_hash = self.hash12()?;
        self.master12 = extended_master_secret::<S>(suite.hash, pre_master, &session_hash);
        wipe(pre_master);
        Ok(KeyBlock::new::<S>(&suite, &self.master12, &self.client_random, &self.server_random))
    }

    /// Both Finished done: nothing of the handshake is kept.
    fn forget12(&mut self) {
        wipe(&mut self.master12);
        self.transcript = Vec::new();
        self.state = State::Connected;
    }

    // The client's side.

    /// A ServerHello without supported_versions: TLS 1.2, if offered.
    pub(crate) fn server_hello12(&mut self, whole: &[u8], random: [u8; 32], session_id: usize, code: u16, compression: u8, extensions: &[(u16, &[u8])]) -> Result<(), Alert> {
        let after_retry = self.state == State::WaitSecondServerHello;
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        if !client.tls12 {
            return Err(Alert::ProtocolVersion);
        }
        // Only as the first ServerHello, never a HelloRetryRequest's
        // (4.1.4: a 1.3 one has supported_versions).
        if after_retry || random == RETRY_RANDOM {
            return Err(Alert::IllegalParameter);
        }
        // The downgrade sentinel (RFC 8446 4.1.3): 1.3 was offered.
        if !client.only12 && (random[24..] == DOWNGRADE_12 || random[24..] == DOWNGRADE_11) {
            return Err(Alert::IllegalParameter);
        }
        // Not compared with ours (some servers echo it), but at most 32.
        if session_id > 32 {
            return Err(Alert::DecodeError);
        }
        let suite = suite(code).ok_or(Alert::IllegalParameter)?;
        if compression != 0 {
            return Err(Alert::IllegalParameter);
        }
        let (mut ems, mut ri, mut alpn) = (false, false, None);
        for &(kind, data) in extensions {
            if !client.offered.contains(&kind) {
                return Err(Alert::UnsupportedExtension);
            }
            match kind {
                SERVER_NAME if data.is_empty() => {}
                SERVER_NAME => return Err(Alert::DecodeError),
                EXTENDED_MASTER_SECRET if data.is_empty() => ems = true,
                EXTENDED_MASTER_SECRET => return Err(Alert::DecodeError),
                // An empty renegotiated_connection (RFC 5746 3.4).
                RENEGOTIATION_INFO if data == [0] => ri = true,
                RENEGOTIATION_INFO => return Err(Alert::HandshakeFailure),
                EC_POINT_FORMATS => point_formats_ok(data)?,
                ALPN => alpn = Some(alpn_answer(&client.alpn, data)?),
                _ => return Err(Alert::UnsupportedExtension),
            }
        }
        // Both required (RFC 7627 5.3, RFC 5746 3.4: the client's choice).
        if !ems || !ri {
            return Err(Alert::HandshakeFailure);
        }
        // The 1.3 secrets are not needed: ML-KEM's key wipes itself.
        client.mlkem = None;
        client.p256 = None;
        self.version = Some(Version::Tls12);
        self.suite12 = Some(suite);
        self.cipher = suite.cipher;
        self.server_random = random;
        self.alpn = alpn;
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitCertificate12;
        Ok(())
    }

    pub(crate) fn certificate12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let chain = read_chain(&whole[4..])?;
        let auth = self.suite12()?.auth;
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        // The same check, with the same name and time, as 1.3's.
        let key = match &client.trust {
            Trust::Anchors(anchors) => anchors.check::<S>(&chain, &client.name, client.now)?,
            #[cfg(test)]
            Trust::Anyone => return Err(Alert::InternalError),
        };
        let fits = match auth {
            Auth::Ecdsa => matches!(key, PublicKey::P256(_) | PublicKey::P384(_) | PublicKey::Ed25519(_)),
            Auth::Rsa => matches!(key, PublicKey::Rsa { .. }),
        };
        if !fits {
            return Err(Alert::IllegalParameter);
        }
        client.key = Some(key);
        client.chain = chain.iter().map(|der| der.to_vec()).collect();
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitServerKeyExchange12;
        Ok(())
    }

    pub(crate) fn server_key_exchange12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let body = &whole[4..];
        let mut reader = Reader::new(body);
        if reader.u8()? != NAMED_CURVE {
            return Err(Alert::IllegalParameter);
        }
        let group = reader.u16()?;
        let point = reader.vec8()?.rest();
        let params = &body[..3 + 1 + point.len()];
        let scheme = reader.u16()?;
        let signature = reader.vec16()?.rest();
        reader.end()?;
        // A group offered for 1.2, its point of its size and form.
        let form_ok = match group {
            X25519 => point.len() == 32,
            SECP256R1 => point.len() == 65 && point[0] == 4,
            _ => false,
        };
        if !form_ok {
            return Err(Alert::IllegalParameter);
        }
        if !SIGNATURE_SCHEMES.contains(&scheme) {
            return Err(Alert::IllegalParameter);
        }
        let mut content = Vec::with_capacity(64 + params.len());
        content.extend_from_slice(&self.client_random);
        content.extend_from_slice(&self.server_random);
        content.extend_from_slice(params);
        let auth = self.suite12()?.auth;
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        let key = client.key.as_ref().ok_or(Alert::InternalError)?;
        check_signature12::<S>(auth, key, scheme, &content, signature)?;
        client.server_share = Some((group, point.to_vec()));
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitServerHelloDone12;
        Ok(())
    }

    /// A 1.2 CertificateRequest (7.4.4), read whole: answered with an
    /// empty Certificate (7.4.6) - client certificates are 1.3's here.
    pub(crate) fn certificate_request12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        if reader.vec8()?.is_empty() {
            return Err(Alert::DecodeError);
        }
        let schemes = reader.vec16()?.rest();
        if schemes.is_empty() || schemes.len() % 2 != 0 {
            return Err(Alert::DecodeError);
        }
        let mut authorities = reader.vec16()?;
        while !authorities.is_empty() {
            if authorities.vec16()?.is_empty() {
                return Err(Alert::DecodeError);
            }
        }
        reader.end()?;
        if let Side::Client(client) = &mut self.side {
            client.requested12 = true;
        }
        self.transcript.extend_from_slice(whole);
        self.state = State::WaitServerHelloDoneAfterRequest12;
        Ok(())
    }

    /// ServerHelloDone: our flight - an empty Certificate if one was
    /// asked for, the ClientKeyExchange, ChangeCipherSpec, Finished.
    pub(crate) fn server_hello_done12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        if whole.len() != 4 {
            return Err(Alert::DecodeError);
        }
        self.transcript.extend_from_slice(whole);
        let Side::Client(client) = &mut self.side else { return Err(Alert::InternalError) };
        let (group, point) = client.server_share.take().ok_or(Alert::InternalError)?;
        let seed = if group == X25519 { client.secret } else { client.p256_seed };
        let result = ecdhe::<S>(group, &seed, &point);
        let mut seed = seed;
        wipe(&mut seed);
        keys::wipe(&mut client.secret);
        keys::wipe(&mut client.p256_seed);
        let requested = client.requested12;
        let (mut pre_master, ours) = result?;
        let mut flight = Vec::new();
        if requested {
            flight.extend_from_slice(&message(CERTIFICATE, &[0, 0, 0]));
        }
        let mut w = Writer::new();
        w.vector(1, |w| w.bytes(&ours));
        flight.extend_from_slice(&message(CLIENT_KEY_EXCHANGE, &w.bytes));
        self.transcript.extend_from_slice(&flight);
        let block = self.master12(&mut pre_master)?;
        let cipher = self.cipher;
        let write = Protection::new12(cipher, block.client_key(), block.client_iv()).ok_or(Alert::InternalError)?;
        self.pending_read = Some(Protection::new12(cipher, block.server_key(), block.server_iv()).ok_or(Alert::InternalError)?);
        drop(block);
        self.plain_record(HANDSHAKE, &flight);
        self.plain_record(CHANGE_CIPHER_SPEC, &[1]);
        self.write = Some(write);
        let verify = finished::<S>(self.suite12()?.hash, &self.master12, true, &self.hash12()?);
        let finished = message(FINISHED, &verify);
        self.transcript.extend_from_slice(&finished);
        self.seal_handshake(&finished)?;
        self.state = State::WaitServerChangeCipherSpec12;
        Ok(())
    }

    pub(crate) fn server_finished12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let expected = finished::<S>(self.suite12()?.hash, &self.master12, false, &self.hash12()?);
        if !crypto::ct::equal(&whole[4..], &expected) {
            return Err(Alert::DecryptError);
        }
        self.forget12();
        Ok(())
    }

    /// One TLS 1.2 record (RFC 5246 6.2): ChangeCipherSpec only where it
    /// is due; once the read side has switched, every record opened.
    pub(crate) fn record12(&mut self, header: &[u8; 5], body: &mut [u8]) -> Result<(), Alert> {
        let mid_message = !self.messages.is_empty();
        if header[0] == CHANGE_CIPHER_SPEC {
            let next = match self.state {
                State::WaitServerChangeCipherSpec12 => State::WaitServerFinished12,
                State::WaitClientChangeCipherSpec12 => State::WaitClientFinished12,
                _ => return Err(Alert::UnexpectedMessage),
            };
            if body != [1] || mid_message || self.read.is_some() {
                return Err(Alert::UnexpectedMessage);
            }
            self.read = Some(self.pending_read.take().ok_or(Alert::InternalError)?);
            self.warnings = 0;
            self.state = next;
            return Ok(());
        }
        let length = match self.read.as_mut() {
            Some(read) => read.open::<S>(header, body)?.1,
            None => body.len(),
        };
        let content = &body[..length];
        let kind = header[0];
        if kind != ALERT {
            self.warnings = 0;
        }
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

    // The server's side.

    /// A ClientHello that settles on TLS 1.2 (docs/design/tls12.md): our
    /// ServerHello, Certificate, ServerKeyExchange and ServerHelloDone.
    pub(crate) fn client_hello12(&mut self, whole: &[u8], client_random: [u8; 32], offered: &[u16], compression: &[u8], extensions: &[(u16, &[u8])]) -> Result<(), Alert> {
        let find = |kind: u16| extensions.iter().find(|&&(found, _)| found == kind).map(|&(_, data)| data);
        let list16 = |data: Option<&[u8]>| -> Result<Vec<u16>, Alert> {
            let mut reader = Reader::new(data.ok_or(Alert::HandshakeFailure)?);
            let mut list = reader.vec16()?;
            reader.end()?;
            let mut values = Vec::new();
            while !list.is_empty() {
                values.push(list.u16()?);
            }
            Ok(values)
        };
        let Side::Server(server) = &self.side else { return Err(Alert::InternalError) };
        // A client that fell back from a version we speak (RFC 7507).
        if offered.contains(&FALLBACK_SCSV) && server.tls13 {
            return Err(Alert::InappropriateFallback);
        }
        if !compression.contains(&0) {
            return Err(Alert::IllegalParameter);
        }
        // The extended master secret (RFC 7627 5.3), required.
        match find(EXTENDED_MASTER_SECRET) {
            Some([]) => {}
            Some(_) => return Err(Alert::DecodeError),
            None => return Err(Alert::HandshakeFailure),
        }
        // The renegotiation indication (RFC 5746 3.6), required: the
        // extension, empty, or the SCSV.
        match find(RENEGOTIATION_INFO) {
            Some([0]) => {}
            Some(_) => return Err(Alert::HandshakeFailure),
            None if offered.contains(&EMPTY_RENEGOTIATION_SCSV) => {}
            None => return Err(Alert::HandshakeFailure),
        }
        if let Some(data) = find(EC_POINT_FORMATS) {
            point_formats_ok(data)?;
        }
        // Without signature_algorithms 1.2 means SHA-1: refused.
        let scheme = server.key.scheme();
        if !list16(find(SIGNATURE_ALGORITHMS))?.contains(&scheme) {
            return Err(Alert::HandshakeFailure);
        }
        let groups = list16(find(SUPPORTED_GROUPS))?;
        let group = [X25519, SECP256R1].into_iter().find(|group| groups.contains(group)).ok_or(Alert::HandshakeFailure)?;
        // A P-256 key's curve must be one the client takes (RFC 8422 5.3).
        if matches!(server.key, ServerKey::EcdsaP256(_)) && !groups.contains(&SECP256R1) {
            return Err(Alert::HandshakeFailure);
        }
        let suite = SUITES.into_iter().find(|suite| suite.auth == Auth::Ecdsa && offered.contains(&suite.code)).ok_or(Alert::HandshakeFailure)?;
        let chosen = alpn_choose(&server.alpn, find(ALPN))?;
        let mut server_random = server.random;
        // A server that speaks 1.3 says it chose 1.2 (RFC 8446 4.1.3).
        if server.tls13 {
            server_random[24..].copy_from_slice(&DOWNGRADE_12);
        }
        let ours = ecdhe_public::<S>(group, &server.secret)?;

        self.version = Some(Version::Tls12);
        self.suite12 = Some(suite);
        self.cipher = suite.cipher;
        self.client_random = client_random;
        self.server_random = server_random;
        self.alpn = chosen.clone();
        self.transcript.extend_from_slice(whole);

        let mut w = Writer::new();
        w.u16(TLS12);
        w.bytes(&server_random);
        w.vector(1, |_| {});
        w.u16(suite.code);
        w.u8(0);
        w.vector(2, |w| {
            w.u16(EXTENDED_MASTER_SECRET);
            w.vector(2, |_| {});
            w.u16(RENEGOTIATION_INFO);
            w.vector(2, |w| w.vector(1, |_| {}));
            if let Some(name) = &chosen {
                write_alpn(w, name);
            }
        });
        let mut flight = message(SERVER_HELLO, &w.bytes);
        let Side::Server(server) = &self.side else { return Err(Alert::InternalError) };
        let mut w = Writer::new();
        w.vector(3, |w| {
            for certificate in &server.chain {
                w.vector(3, |w| w.bytes(certificate));
            }
        });
        if w.bytes.len() > MESSAGE_MAX {
            return Err(Alert::InternalError);
        }
        flight.extend_from_slice(&message(CERTIFICATE, &w.bytes));
        let mut params = Writer::new();
        params.u8(NAMED_CURVE);
        params.u16(group);
        params.vector(1, |w| w.bytes(&ours));
        let mut content = Vec::with_capacity(64 + params.bytes.len());
        content.extend_from_slice(&client_random);
        content.extend_from_slice(&server_random);
        content.extend_from_slice(&params.bytes);
        let signature = sign_with::<S>(&server.key, &content).ok_or(Alert::InternalError)?;
        let mut w = Writer::new();
        w.bytes(&params.bytes);
        w.u16(scheme);
        w.vector(2, |w| w.bytes(&signature));
        flight.extend_from_slice(&message(SERVER_KEY_EXCHANGE, &w.bytes));
        flight.extend_from_slice(&message(SERVER_HELLO_DONE, &[]));
        self.transcript.extend_from_slice(&flight);
        self.plain_record(HANDSHAKE, &flight);
        if let Side::Server(server) = &mut self.side {
            server.group12 = group;
            keys::wipe(&mut server.mlkem_random);
        }
        self.state = State::WaitClientKeyExchange12;
        Ok(())
    }

    /// The ClientKeyExchange (RFC 8422 5.7): the master secret and keys;
    /// the client's ChangeCipherSpec may come only now.
    pub(crate) fn client_key_exchange12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let mut reader = Reader::new(&whole[4..]);
        let point = reader.vec8()?.rest();
        reader.end()?;
        let Side::Server(server) = &mut self.side else { return Err(Alert::InternalError) };
        let group = server.group12;
        if group == SECP256R1 && point.first() != Some(&4) {
            return Err(Alert::IllegalParameter);
        }
        let result = ecdhe::<S>(group, &server.secret, point);
        keys::wipe(&mut server.secret);
        let (mut pre_master, _) = result?;
        self.transcript.extend_from_slice(whole);
        let block = self.master12(&mut pre_master)?;
        self.pending_read = Some(Protection::new12(self.cipher, block.client_key(), block.client_iv()).ok_or(Alert::InternalError)?);
        self.state = State::WaitClientChangeCipherSpec12;
        Ok(())
    }

    /// The client's Finished: ours, after our ChangeCipherSpec.
    pub(crate) fn client_finished12(&mut self, whole: &[u8]) -> Result<(), Alert> {
        let hash = self.suite12()?.hash;
        let expected = finished::<S>(hash, &self.master12, true, &self.hash12()?);
        if !crypto::ct::equal(&whole[4..], &expected) {
            return Err(Alert::DecryptError);
        }
        self.transcript.extend_from_slice(whole);
        let suite = self.suite12()?;
        let block = KeyBlock::new::<S>(&suite, &self.master12, &self.client_random, &self.server_random);
        let write = Protection::new12(self.cipher, block.server_key(), block.server_iv()).ok_or(Alert::InternalError)?;
        drop(block);
        let verify = finished::<S>(hash, &self.master12, false, &self.hash12()?);
        self.plain_record(CHANGE_CIPHER_SPEC, &[1]);
        self.write = Some(write);
        self.seal_handshake(&message(FINISHED, &verify))?;
        self.forget12();
        Ok(())
    }
}

/// Our public point for `group` from a 32-byte seed, as `ecdhe` makes it
/// (before the peer's point is known).
fn ecdhe_public<S: Suite>(group: u16, seed: &[u8; 32]) -> Result<Vec<u8>, Alert> {
    match group {
        X25519 => Ok(S::x25519_public(seed).to_vec()),
        _ => {
            let (_, public) = p256_keypair::<S>(seed).ok_or(Alert::InternalError)?;
            let mut ours = alloc::vec![4u8];
            ours.extend_from_slice(&public);
            Ok(ours)
        }
    }
}
