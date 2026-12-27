//! Certificates (RFC 5280), as far as TLS needs them here, read from DER,
//! and a chain of them checked up to a trust anchor - each signature,
//! each validity, each issuer a CA allowed to be one, and the name the
//! client asked for among the leaf's subject alternative names.
//!
//! The keys and signatures of the public web (tls-2):
//!   - keys: Ed25519 (RFC 8410), ECDSA on P-256 and P-384 (RFC 5480,
//!     uncompressed points only), RSA of 2048 to 4096 bits (RFC 8017);
//!   - signatures: Ed25519, ECDSA with SHA-256, -384 or -512 (RFC 5758),
//!     RSA PKCS #1 v1.5 with SHA-256, -384 or -512 (RFC 4055); RSA-PSS
//!     only in TLS's CertificateVerify, not in certificates.
//! SHA-1 and MD5 signatures, RSA under 2048 bits and other curves are
//! refused (UnsupportedCertificate).
//!
//! What is not understood is refused, not passed over: another key or
//! signature algorithm (UnsupportedCertificate), an extension marked
//! critical that is not one of these (UnsupportedCertificate), DER that
//! is not DER - an indefinite or longer-than-needed length, a tag of more
//! than one byte (BadCertificate).

use alloc::vec::Vec;
use crypto::rsa::Digest;
use crypto::Suite;

use crate::Alert;

/// Ed25519's object identifier, 1.3.101.112.
pub(crate) const ED25519: &[u8] = &[0x2B, 0x65, 0x70];
/// rsaEncryption, 1.2.840.113549.1.1.1, and sha256-, sha384- and
/// sha512WithRSAEncryption (1.1.11, 12, 13).
const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const RSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const RSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C];
const RSA_SHA512: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D];
/// id-ecPublicKey, 1.2.840.10045.2.1; the curves prime256v1
/// (1.2.840.10045.3.1.7) and secp384r1 (1.3.132.0.34); ecdsa-with-SHA256,
/// -384, -512 (1.2.840.10045.4.3.2, 3, 4).
pub(crate) const EC: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
pub(crate) const P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
const P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];
const ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];
const ECDSA_SHA512: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04];
/// DER's NULL: RSA's AlgorithmIdentifiers have it as their parameters.
const NULL: &[u8] = &[0x05, 0x00];
const SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1D, 0x11];
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];
const KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];
const EXT_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25];
const SUBJECT_KEY_ID: &[u8] = &[0x55, 0x1D, 0x0E];
const AUTHORITY_KEY_ID: &[u8] = &[0x55, 0x1D, 0x23];
/// id-kp-serverAuth, 1.3.6.1.5.5.7.3.1; anyExtendedKeyUsage, 2.5.29.37.0.
const SERVER_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
const ANY_EXTENDED_KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x25, 0x00];
/// id-kp-clientAuth (RFC 5280, 4.2.1.12): a TLS client's certificate.
const CLIENT_AUTH: &[u8] = &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];

pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const OID: u8 = 0x06;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BIT_STRING: u8 = 0x03;
pub(crate) const OCTET_STRING: u8 = 0x04;
const BOOLEAN: u8 = 0x01;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;

/// How many certificates a chain may have between the leaf and the
/// anchor.
pub const INTERMEDIATES_MAX: usize = 8;

/// DER, an element at a time.
pub(crate) struct Der<'a> {
    pub(crate) bytes: &'a [u8],
}

impl<'a> Der<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Der<'a> {
        Der { bytes }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The next element's tag, contents and whole encoding.
    pub(crate) fn element(&mut self) -> Result<(u8, &'a [u8], &'a [u8]), Alert> {
        let bad = Alert::BadCertificate;
        let (&tag, rest) = self.bytes.split_first().ok_or(bad)?;
        if tag & 0x1F == 0x1F {
            return Err(bad); // a tag of more than one byte: none in a certificate
        }
        let (&first, rest) = rest.split_first().ok_or(bad)?;
        let (length, rest) = match first {
            0..=0x7F => (usize::from(first), rest),
            0x81 => {
                let (&n, rest) = rest.split_first().ok_or(bad)?;
                if n < 0x80 {
                    return Err(bad); // not the shortest form
                }
                (usize::from(n), rest)
            }
            0x82 => {
                let bytes = rest.get(..2).ok_or(bad)?;
                let n = usize::from(bytes[0]) << 8 | usize::from(bytes[1]);
                if n < 0x100 {
                    return Err(bad);
                }
                (n, &rest[2..])
            }
            // Indefinite (0x80), or longer than any certificate here.
            _ => return Err(bad),
        };
        let contents = rest.get(..length).ok_or(bad)?;
        let whole_length = self.bytes.len() - rest.len() + length;
        let whole = &self.bytes[..whole_length];
        self.bytes = &rest[length..];
        Ok((tag, contents, whole))
    }

    /// The next element, which must have `tag`: its contents and whole.
    pub(crate) fn expect(&mut self, tag: u8) -> Result<(&'a [u8], &'a [u8]), Alert> {
        match self.element()? {
            (found, contents, whole) if found == tag => Ok((contents, whole)),
            _ => Err(Alert::BadCertificate),
        }
    }

    /// The next element if it has `tag`; else nothing is taken.
    pub(crate) fn optional(&mut self, tag: u8) -> Result<Option<&'a [u8]>, Alert> {
        if self.bytes.first() == Some(&tag) {
            Ok(Some(self.expect(tag)?.0))
        } else {
            Ok(None)
        }
    }

    pub(crate) fn end(&self) -> Result<(), Alert> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(Alert::BadCertificate)
        }
    }
}

/// A signature's algorithm: who checks it, over which hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Ed25519,
    /// ECDSA; the curve is the key's.
    Ecdsa(Digest),
    /// RSA PKCS #1 v1.5 (certificates).
    RsaPkcs1(Digest),
    /// RSA-PSS with MGF1 over the same hash and a salt as long (TLS 1.3's
    /// `rsa_pss_rsae_*`, in CertificateVerify only).
    RsaPss(Digest),
}

/// A public key from a certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublicKey {
    Ed25519([u8; 32]),
    /// x || y.
    P256([u8; 64]),
    P384([u8; 96]),
    /// The modulus and exponent, big-endian, without sign bytes.
    Rsa { modulus: Vec<u8>, exponent: Vec<u8> },
}

/// Whether `signature` by `key` over `message` checks with `algorithm`.
/// A key and an algorithm that do not go together do not check.
pub fn verify<S: Suite>(key: &PublicKey, algorithm: Algorithm, message: &[u8], signature: &[u8]) -> bool {
    let hashed = |digest: Digest| digest.hash(message);
    match (key, algorithm) {
        (PublicKey::Ed25519(key), Algorithm::Ed25519) => signature.try_into().is_ok_and(|signature| S::ed25519_verify(key, message, signature).is_ok()),
        (PublicKey::P256(key), Algorithm::Ecdsa(digest)) => S::ecdsa_p256_verify(key, &hashed(digest)[..digest.length()], signature).is_ok(),
        (PublicKey::P384(key), Algorithm::Ecdsa(digest)) => S::ecdsa_p384_verify(key, &hashed(digest)[..digest.length()], signature).is_ok(),
        (PublicKey::Rsa { modulus, exponent }, Algorithm::RsaPkcs1(digest)) => S::rsa_pkcs1_verify(modulus, exponent, digest, &hashed(digest)[..digest.length()], signature).is_ok(),
        (PublicKey::Rsa { modulus, exponent }, Algorithm::RsaPss(digest)) => S::rsa_pss_verify(modulus, exponent, digest, &hashed(digest)[..digest.length()], signature).is_ok(),
        _ => false,
    }
}

/// A certificate's signatureAlgorithm: Ed25519 with no parameters (RFC
/// 8410, 3), ECDSA with none (RFC 5758, 3.2), RSA PKCS #1 v1.5 with NULL
/// (RFC 4055, 5). Anything else - SHA-1, MD5, PSS in a certificate - is
/// UnsupportedCertificate.
fn signature_algorithm(contents: &[u8]) -> Result<Algorithm, Alert> {
    let mut der = Der::new(contents);
    let (oid, _) = der.expect(OID)?;
    let parameters = der.bytes;
    let (algorithm, null) = match oid {
        ED25519 => (Algorithm::Ed25519, false),
        ECDSA_SHA256 => (Algorithm::Ecdsa(Digest::Sha256), false),
        ECDSA_SHA384 => (Algorithm::Ecdsa(Digest::Sha384), false),
        ECDSA_SHA512 => (Algorithm::Ecdsa(Digest::Sha512), false),
        RSA_SHA256 => (Algorithm::RsaPkcs1(Digest::Sha256), true),
        RSA_SHA384 => (Algorithm::RsaPkcs1(Digest::Sha384), true),
        RSA_SHA512 => (Algorithm::RsaPkcs1(Digest::Sha512), true),
        _ => return Err(Alert::UnsupportedCertificate),
    };
    let expected: &[u8] = if null { NULL } else { &[] };
    if parameters != expected {
        return Err(Alert::BadCertificate);
    }
    Ok(algorithm)
}

/// A DER INTEGER that must be positive: its value's bytes, without the
/// sign byte (and refused if that byte was not needed).
fn positive(contents: &[u8]) -> Result<&[u8], Alert> {
    match contents {
        [] => Err(Alert::BadCertificate),
        [first, ..] if first & 0x80 != 0 => Err(Alert::BadCertificate),
        [0, second, ..] if second & 0x80 == 0 => Err(Alert::BadCertificate),
        [0, rest @ ..] if !rest.is_empty() => Ok(rest),
        _ => Ok(contents),
    }
}

/// A SubjectPublicKeyInfo's key, from its algorithm and its BIT STRING.
fn public_key(algorithm: &[u8], bits: &[u8]) -> Result<PublicKey, Alert> {
    let mut der = Der::new(algorithm);
    let (oid, _) = der.expect(OID)?;
    let key = whole_bits(bits)?;
    let bad = Alert::BadCertificate;
    match oid {
        ED25519 => {
            der.end()?;
            Ok(PublicKey::Ed25519(key.try_into().map_err(|_| bad)?))
        }
        RSA => {
            if der.bytes != NULL {
                return Err(bad);
            }
            // RSAPublicKey ::= SEQUENCE { modulus INTEGER, publicExponent INTEGER }
            let mut outer = Der::new(key);
            let (sequence, _) = outer.expect(SEQUENCE)?;
            outer.end()?;
            let mut integers = Der::new(sequence);
            let modulus = positive(integers.expect(INTEGER)?.0)?;
            let exponent = positive(integers.expect(INTEGER)?.0)?;
            integers.end()?;
            // 2048 to 4096 bits, odd, a small odd exponent: else refused.
            crypto::rsa::PublicKey::check(modulus, exponent).map_err(|_| Alert::UnsupportedCertificate)?;
            Ok(PublicKey::Rsa { modulus: modulus.to_vec(), exponent: exponent.to_vec() })
        }
        EC => {
            let (curve, _) = der.expect(OID)?;
            der.end()?;
            // Uncompressed points only (RFC 5480, 2.2: compressed ones are
            // allowed, and nobody sends them).
            let (&form, point) = key.split_first().ok_or(bad)?;
            if form != 0x04 {
                return Err(Alert::UnsupportedCertificate);
            }
            match curve {
                P256 => {
                    let point: [u8; 64] = point.try_into().map_err(|_| bad)?;
                    crypto::p256::EcPoint::from_bytes(&point).ok_or(bad)?;
                    Ok(PublicKey::P256(point))
                }
                P384 => {
                    let point: [u8; 96] = point.try_into().map_err(|_| bad)?;
                    crypto::p384::EcPoint384::from_bytes(&point).ok_or(bad)?;
                    Ok(PublicKey::P384(point))
                }
                _ => Err(Alert::UnsupportedCertificate),
            }
        }
        _ => Err(Alert::UnsupportedCertificate),
    }
}

/// A BIT STRING of whole bytes: its bytes.
fn whole_bits(contents: &[u8]) -> Result<&[u8], Alert> {
    match contents.split_first() {
        Some((0, bits)) => Ok(bits),
        _ => Err(Alert::BadCertificate),
    }
}

/// A time (4.1.2.5): UTCTime YYMMDDHHMMSSZ (years 1950 to 2049) or
/// GeneralizedTime YYYYMMDDHHMMSSZ, as seconds since 1970.
fn time(tag: u8, contents: &[u8]) -> Result<i64, Alert> {
    let bad = Alert::BadCertificate;
    let digits = |from: usize, n: usize| -> Result<i64, Alert> {
        let field = contents.get(from..from + n).ok_or(bad)?;
        field.iter().try_fold(0i64, |value, &digit| if digit.is_ascii_digit() { Ok(value * 10 + i64::from(digit - b'0')) } else { Err(bad) })
    };
    let (year, at) = match (tag, contents.len()) {
        (UTC_TIME, 13) => {
            let year = digits(0, 2)?;
            (if year < 50 { 2000 + year } else { 1900 + year }, 2)
        }
        (GENERALIZED_TIME, 15) => (digits(0, 4)?, 4),
        _ => return Err(bad),
    };
    if contents.last() != Some(&b'Z') {
        return Err(bad);
    }
    let (month, day) = (digits(at, 2)?, digits(at + 2, 2)?);
    let (hour, minute, second) = (digits(at + 4, 2)?, digits(at + 6, 2)?, digits(at + 8, 2)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(bad),
    };
    if day < 1 || day > days_in_month || hour > 23 || minute > 59 || second > 59 {
        return Err(bad);
    }
    // Days from 1970-01-01 to the date (the civil-from-days inverse).
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * m + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Ok(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// What a certificate says, as far as checking a chain needs.
#[derive(Debug)]
pub struct Certificate<'a> {
    /// The part that is signed, whole.
    pub signed: &'a [u8],
    pub algorithm: Algorithm,
    pub signature: &'a [u8],
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    pub not_before: i64,
    pub not_after: i64,
    pub key: PublicKey,
    /// From basicConstraints: whether it may sign certificates, and how
    /// many intermediates may follow it.
    pub ca: bool,
    pub path_length: Option<u8>,
    /// From keyUsage, if it has one: digitalSignature and keyCertSign.
    pub key_usage: Option<(bool, bool)>,
    /// From extKeyUsage, if it has one: whether it allows a TLS server.
    pub server_auth: Option<bool>,
    /// From extKeyUsage, if it has one: whether it allows a TLS client
    /// (k218-eap-1: a client's certificate, as an EAP-TLS server checks it).
    pub client_auth: Option<bool>,
    /// Its subject alternative names: DNS names and IPv4 addresses.
    pub names: Vec<&'a [u8]>,
    pub addresses: Vec<[u8; 4]>,
}

impl<'a> Certificate<'a> {
    pub fn parse(der: &'a [u8]) -> Result<Certificate<'a>, Alert> {
        let mut outer = Der::new(der);
        let (certificate, _) = outer.expect(SEQUENCE)?;
        outer.end()?;
        let mut parts = Der::new(certificate);
        let (tbs, signed) = parts.expect(SEQUENCE)?;
        let (algorithm, _) = parts.expect(SEQUENCE)?;
        let signature_algorithm = signature_algorithm(algorithm)?;
        let (bits, _) = parts.expect(BIT_STRING)?;
        let signature = whole_bits(bits)?;
        parts.end()?;

        let mut tbs = Der::new(tbs);
        // Version 3 (2), the only one with extensions; absent is version 1.
        let version = match tbs.optional(0xA0)? {
            Some(explicit) => {
                let mut inner = Der::new(explicit);
                let (number, _) = inner.expect(INTEGER)?;
                inner.end()?;
                // Version 1 is said by leaving the field out (DER).
                match number {
                    [1] => 2,
                    [2] => 3,
                    _ => return Err(Alert::BadCertificate),
                }
            }
            None => 1,
        };
        tbs.expect(INTEGER)?; // the serial number
        let (inner_algorithm, _) = tbs.expect(SEQUENCE)?;
        if inner_algorithm != algorithm {
            return Err(Alert::BadCertificate);
        }
        let (_, issuer) = tbs.expect(SEQUENCE)?;
        let (validity, _) = tbs.expect(SEQUENCE)?;
        let mut validity = Der::new(validity);
        let (tag, contents, _) = validity.element()?;
        let not_before = time(tag, contents)?;
        let (tag, contents, _) = validity.element()?;
        let not_after = time(tag, contents)?;
        validity.end()?;
        let (_, subject) = tbs.expect(SEQUENCE)?;
        let (key_info, _) = tbs.expect(SEQUENCE)?;
        let mut key_info = Der::new(key_info);
        let (key_algorithm, _) = key_info.expect(SEQUENCE)?;
        let (key_bits, _) = key_info.expect(BIT_STRING)?;
        let key = public_key(key_algorithm, key_bits)?;
        key_info.end()?;
        // The unique identifiers of versions 2 and 3: not used.
        tbs.optional(0x81)?;
        tbs.optional(0x82)?;
        let mut certificate = Certificate {
            signed,
            algorithm: signature_algorithm,
            signature,
            issuer,
            subject,
            not_before,
            not_after,
            key,
            ca: false,
            path_length: None,
            key_usage: None,
            server_auth: None,
            client_auth: None,
            names: Vec::new(),
            addresses: Vec::new(),
        };
        if let Some(explicit) = tbs.optional(0xA3)? {
            if version != 3 {
                return Err(Alert::BadCertificate);
            }
            let mut inner = Der::new(explicit);
            let (list, _) = inner.expect(SEQUENCE)?;
            inner.end()?;
            certificate.extensions(list)?;
        }
        tbs.end()?;
        Ok(certificate)
    }

    fn extensions(&mut self, list: &'a [u8]) -> Result<(), Alert> {
        let mut list = Der::new(list);
        let mut seen: Vec<&[u8]> = Vec::new();
        while !list.is_empty() {
            let (extension, _) = list.expect(SEQUENCE)?;
            let mut extension = Der::new(extension);
            let (oid, _) = extension.expect(OID)?;
            let critical = match extension.optional(BOOLEAN)? {
                Some([0xFF]) => true,
                // DER leaves the default (false) out.
                Some(_) => return Err(Alert::BadCertificate),
                None => false,
            };
            let (value, _) = extension.expect(OCTET_STRING)?;
            extension.end()?;
            if seen.contains(&oid) {
                return Err(Alert::BadCertificate);
            }
            seen.push(oid);
            match oid {
                SUBJECT_ALT_NAME => self.alternative_names(value)?,
                BASIC_CONSTRAINTS => {
                    let mut outer = Der::new(value);
                    let (constraints, _) = outer.expect(SEQUENCE)?;
                    outer.end()?;
                    let mut constraints = Der::new(constraints);
                    self.ca = match constraints.optional(BOOLEAN)? {
                        Some([0xFF]) => true,
                        Some(_) => return Err(Alert::BadCertificate),
                        None => false,
                    };
                    if let Some(length) = constraints.optional(INTEGER)? {
                        self.path_length = match length {
                            &[n] if n < 0x80 => Some(n),
                            _ => return Err(Alert::BadCertificate),
                        };
                    }
                    constraints.end()?;
                }
                KEY_USAGE => {
                    let mut outer = Der::new(value);
                    let (bits, _) = outer.expect(BIT_STRING)?;
                    outer.end()?;
                    let (&unused, bytes) = bits.split_first().ok_or(Alert::BadCertificate)?;
                    if unused > 7 || bytes.is_empty() {
                        return Err(Alert::BadCertificate);
                    }
                    // Bit 0 is the first byte's highest: digitalSignature;
                    // bit 5, keyCertSign.
                    self.key_usage = Some((bytes[0] & 0x80 != 0, bytes[0] & 0x04 != 0));
                }
                EXT_KEY_USAGE => {
                    let mut outer = Der::new(value);
                    let (purposes, _) = outer.expect(SEQUENCE)?;
                    outer.end()?;
                    let mut purposes = Der::new(purposes);
                    let (mut server, mut client) = (false, false);
                    while !purposes.is_empty() {
                        let (purpose, _) = purposes.expect(OID)?;
                        server |= purpose == SERVER_AUTH || purpose == ANY_EXTENDED_KEY_USAGE;
                        client |= purpose == CLIENT_AUTH || purpose == ANY_EXTENDED_KEY_USAGE;
                    }
                    self.server_auth = Some(server);
                    self.client_auth = Some(client);
                }
                SUBJECT_KEY_ID | AUTHORITY_KEY_ID => {}
                // Not understood: passed over unless it must not be.
                _ if critical => return Err(Alert::UnsupportedCertificate),
                _ => {}
            }
        }
        Ok(())
    }

    fn alternative_names(&mut self, value: &'a [u8]) -> Result<(), Alert> {
        let mut outer = Der::new(value);
        let (names, _) = outer.expect(SEQUENCE)?;
        outer.end()?;
        let mut names = Der::new(names);
        while !names.is_empty() {
            match names.element()? {
                // dNSName, [2] IA5String.
                (0x82, name, _) => {
                    if !name.is_ascii() {
                        return Err(Alert::BadCertificate);
                    }
                    self.names.push(name);
                }
                // iPAddress, [7]: four bytes for IPv4 (sixteen, IPv6's,
                // are passed over: no name here is one).
                (0x87, address, _) => {
                    if let Ok(address) = <[u8; 4]>::try_from(address) {
                        self.addresses.push(address);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether it may be used at `now` (seconds since 1970).
    fn current(&self, now: i64) -> bool {
        self.not_before <= now && now <= self.not_after
    }

    /// Whether `key` made this one's signature.
    fn signed_by<S: Suite>(&self, key: &PublicKey) -> bool {
        verify::<S>(key, self.algorithm, self.signed, self.signature)
    }

    /// Whether `name` - a DNS name, or an IPv4 address written as one -
    /// is one of its subject alternative names (RFC 6125: no falling back
    /// on the common name; a wildcard only as the whole first label, for
    /// exactly one label, under at least two).
    pub fn names_host(&self, name: &str) -> bool {
        if let Some(address) = ipv4(name) {
            return self.addresses.contains(&address);
        }
        let name = name.strip_suffix('.').unwrap_or(name).as_bytes();
        if name.is_empty() || name.split(|&b| b == b'.').any(<[u8]>::is_empty) {
            return false;
        }
        self.names.iter().any(|&pattern| {
            let pattern = pattern.strip_suffix(b".").unwrap_or(pattern);
            match pattern.strip_prefix(b"*.") {
                Some(rest) if rest.iter().filter(|&&b| b == b'.').count() >= 1 && !rest.contains(&b'*') => match name.iter().position(|&b| b == b'.') {
                    Some(dot) => name[dot + 1..].eq_ignore_ascii_case(rest),
                    None => false,
                },
                _ => !pattern.contains(&b'*') && pattern.eq_ignore_ascii_case(name),
            }
        })
    }
}

/// `text` as an IPv4 address, if it is one: four decimal numbers, each
/// below 256, with no leading zeros.
fn ipv4(text: &str) -> Option<[u8; 4]> {
    let mut address = [0u8; 4];
    let mut parts = text.split('.');
    for byte in address.iter_mut() {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 3 || (part.len() > 1 && part.starts_with('0')) || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *byte = part.parse().ok()?;
    }
    parts.next().is_none().then_some(address)
}

/// The certificates a client trusts (each DER): a server's chain
/// must end at one of them - or be one of them, a certificate pinned.
pub struct Anchors {
    roots: Vec<Vec<u8>>,
}

impl Anchors {
    /// Each must be a certificate this module reads.
    pub fn new(roots: Vec<Vec<u8>>) -> Result<Anchors, Alert> {
        for root in &roots {
            Certificate::parse(root)?;
        }
        Ok(Anchors { roots })
    }

    /// Checks a server's chain (DER, the leaf first) for `name` at `now`
    /// (seconds since 1970): the leaf's key, to check its CertificateVerify
    /// with.
    pub fn check<S: Suite>(&self, chain: &[&[u8]], name: &str, now: i64) -> Result<PublicKey, Alert> {
        self.check_chain::<S>(chain, now, |leaf| {
            if !leaf.names_host(name) {
                return Err(Alert::BadCertificate);
            }
            if leaf.key_usage.is_some_and(|(signature, _)| !signature) || leaf.server_auth == Some(false) {
                return Err(Alert::UnsupportedCertificate);
            }
            Ok(())
        })
    }

    /// Checks a client's chain (DER, the leaf first) at `now`, as a server
    /// that asked for one does (k218-eap-1): no name, but a leaf that may
    /// sign and, if it says what it is for, is for a TLS client.
    pub fn check_client<S: Suite>(&self, chain: &[&[u8]], now: i64) -> Result<PublicKey, Alert> {
        self.check_chain::<S>(chain, now, |leaf| {
            if leaf.key_usage.is_some_and(|(signature, _)| !signature) || leaf.client_auth == Some(false) {
                return Err(Alert::UnsupportedCertificate);
            }
            Ok(())
        })
    }

    /// A chain up to an anchor, its leaf current and passed by `leaf_fits`.
    fn check_chain<S: Suite>(&self, chain: &[&[u8]], now: i64, leaf_fits: impl Fn(&Certificate) -> Result<(), Alert>) -> Result<PublicKey, Alert> {
        let (leaf_der, others) = chain.split_first().ok_or(Alert::BadCertificate)?;
        let leaf = Certificate::parse(leaf_der)?;
        if !leaf.current(now) {
            return Err(Alert::CertificateExpired);
        }
        leaf_fits(&leaf)?;
        // A certificate pinned: the leaf itself is trusted.
        if self.roots.iter().any(|root| root == leaf_der) {
            return Ok(leaf.key);
        }
        let anchors: Vec<Certificate> = self.roots.iter().filter_map(|root| Certificate::parse(root).ok()).collect();
        let mut below = leaf;
        // How many intermediates are below the certificate looked at next.
        let mut intermediates = 0usize;
        let mut used = [false; INTERMEDIATES_MAX];
        loop {
            // An anchor that signed it.
            // As an issuer, an anchor must be a CA: a pinned leaf trusts
            // only itself (above), never what its key signs.
            let anchored = anchors.iter().any(|anchor| {
                anchor.subject == below.issuer
                    && anchor.ca
                    && anchor.key_usage.is_none_or(|(_, sign_certificates)| sign_certificates)
                    && anchor.current(now)
                    && anchor.path_length.is_none_or(|most| intermediates <= usize::from(most))
                    && below.signed_by::<S>(&anchor.key)
            });
            if anchored {
                return Ok(Certificate::parse(leaf_der)?.key);
            }
            if intermediates == INTERMEDIATES_MAX {
                return Err(Alert::UnknownCa);
            }
            // Else one of the others sent, a CA that signed it.
            let next = others.iter().take(INTERMEDIATES_MAX).enumerate().find_map(|(n, der)| {
                if used[n] {
                    return None;
                }
                let issuer = Certificate::parse(der).ok()?;
                let fit = issuer.subject == below.issuer
                    && issuer.ca
                    && issuer.key_usage.is_none_or(|(_, sign_certificates)| sign_certificates)
                    && issuer.current(now)
                    && issuer.path_length.is_none_or(|most| intermediates <= usize::from(most))
                    && below.signed_by::<S>(&issuer.key);
                fit.then_some((n, issuer))
            });
            match next {
                Some((n, issuer)) => {
                    used[n] = true;
                    below = issuer;
                    intermediates += 1;
                }
                None => return Err(Alert::UnknownCa),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_seconds_since_1970() {
        assert_eq!(time(UTC_TIME, b"700101000000Z"), Ok(0));
        assert_eq!(time(UTC_TIME, b"491231235959Z"), Ok(2_524_607_999), "UTCTime's 49 is 2049");
        assert_eq!(time(UTC_TIME, b"500101000000Z"), Ok(-631_152_000), "and 50 is 1950");
        assert_eq!(time(GENERALIZED_TIME, b"20240229120000Z"), Ok(1_709_208_000), "a leap day");
        assert_eq!(time(GENERALIZED_TIME, b"20230229120000Z"), Err(Alert::BadCertificate), "not a leap year");
        assert_eq!(time(GENERALIZED_TIME, b"21000229120000Z"), Err(Alert::BadCertificate), "nor is 2100");
        assert_eq!(time(GENERALIZED_TIME, b"20000229120000Z"), Ok(951_825_600), "2000 is");
        assert_eq!(time(UTC_TIME, b"7001010000000"), Err(Alert::BadCertificate), "no Z");
        assert_eq!(time(UTC_TIME, b"70010100000Z"), Err(Alert::BadCertificate), "short");
        assert_eq!(time(UTC_TIME, b"7001010a0000Z"), Err(Alert::BadCertificate));
        assert_eq!(time(UTC_TIME, b"701301000000Z"), Err(Alert::BadCertificate), "month 13");
        assert_eq!(time(GENERALIZED_TIME, b"700101000000Z"), Err(Alert::BadCertificate), "the wrong kind for its length");
    }

    #[test]
    fn der_lengths_must_be_the_shortest() {
        assert!(Der::new(&[0x30, 0x81, 0x05, 1, 2, 3, 4, 5]).element().is_err(), "0x81 for a length under 128");
        assert!(Der::new(&[0x30, 0x80, 0, 0]).element().is_err(), "indefinite");
        assert!(Der::new(&[0x1F, 0x01, 0]).element().is_err(), "a long tag");
        assert!(Der::new(&[0x30, 0x03, 1]).element().is_err(), "short");
        let mut der = Der::new(&[0x04, 0x01, 9, 0x05, 0x00]);
        assert_eq!(der.element().unwrap(), (0x04, &[9][..], &[0x04, 0x01, 9][..]));
        assert_eq!(der.element().unwrap(), (0x05, &[][..], &[0x05, 0x00][..]));
        assert!(der.is_empty());
    }

    #[test]
    fn ipv4_addresses_are_told_from_names() {
        assert_eq!(ipv4("10.0.2.2"), Some([10, 0, 2, 2]));
        assert_eq!(ipv4("10.0.2"), None);
        assert_eq!(ipv4("10.0.2.2.1"), None);
        assert_eq!(ipv4("10.0.2.256"), None);
        assert_eq!(ipv4("10.0.02.2"), None);
        assert_eq!(ipv4("example.com"), None);
    }
}
