//! A server's private key, from a file (tls-3): PKCS #8 (RFC 5208 and
//! 5958), as `openssl genpkey` writes it, holding an EC key (RFC 5915) or
//! an Ed25519 one (RFC 8410); or SEC 1's ECPrivateKey (RFC 5915) alone,
//! as `openssl ec` writes it. DER only (PEM is base64 around it).
//!
//! Read strictly, as certificates are (x509's DER): shortest lengths,
//! nothing after; an EC key on P-256 only, its scalar 32 bytes in 1 to
//! n - 1; a public key, if the file has one, the private key's own.

use crate::x509::{Der, BIT_STRING, EC, ED25519, INTEGER, OCTET_STRING, OID, P256, SEQUENCE};
use crate::ServerKey;

/// Why a key file was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// Not PKCS #8 or SEC 1 DER.
    Malformed,
    /// Another algorithm or curve.
    Unsupported,
    /// The private key out of range, or the public key not its own.
    BadKey,
}

fn der<T>(result: Result<T, crate::Alert>) -> Result<T, KeyError> {
    result.map_err(|_| KeyError::Malformed)
}

/// SEC 1's ECPrivateKey: SEQUENCE { INTEGER 1, OCTET STRING key,
/// [0] ECParameters OPTIONAL, [1] BIT STRING publicKey OPTIONAL }.
fn ec_private_key(contents: &[u8], curve_known: bool) -> Result<ServerKey, KeyError> {
    let mut outer = Der::new(contents);
    let (sequence, _) = der(outer.expect(SEQUENCE))?;
    der(outer.end())?;
    let mut fields = Der::new(sequence);
    let (version, _) = der(fields.expect(INTEGER))?;
    if version != [1] {
        return Err(KeyError::Malformed);
    }
    let (private, _) = der(fields.expect(OCTET_STRING))?;
    let private: [u8; 32] = private.try_into().map_err(|_| KeyError::Unsupported)?;
    // The curve: given here, or by PKCS #8's algorithm; P-256's either way.
    match der(fields.optional(0xA0))? {
        Some(parameters) => {
            let mut parameters = Der::new(parameters);
            let (curve, _) = der(parameters.expect(OID))?;
            der(parameters.end())?;
            if curve != P256 {
                return Err(KeyError::Unsupported);
            }
        }
        None if !curve_known => return Err(KeyError::Malformed),
        None => {}
    }
    let public = crypto::ecdsa::public_p256(&private).map_err(|_| KeyError::BadKey)?;
    if let Some(given) = der(fields.optional(0xA1))? {
        let mut given = Der::new(given);
        let (bits, _) = der(given.expect(BIT_STRING))?;
        der(given.end())?;
        // 0 unused bits, uncompressed, the key's own.
        if bits.len() != 66 || bits[0] != 0 || bits[1] != 4 || bits[2..] != public {
            return Err(KeyError::BadKey);
        }
    }
    der(fields.end())?;
    Ok(ServerKey::EcdsaP256(private))
}

/// The key in `file`: PKCS #8 or SEC 1, DER.
pub fn read(file: &[u8]) -> Result<ServerKey, KeyError> {
    let mut outer = Der::new(file);
    let (sequence, _) = der(outer.expect(SEQUENCE))?;
    der(outer.end())?;
    let mut fields = Der::new(sequence);
    let (version, _) = der(fields.expect(INTEGER))?;
    // SEC 1 alone: version 1, then the key as an OCTET STRING.
    if version == [1] && fields.bytes.first() == Some(&OCTET_STRING) {
        return ec_private_key(file, false);
    }
    // PKCS #8: version 0 (or 1, RFC 5958's), the algorithm, the key.
    if version != [0] && version != [1] {
        return Err(KeyError::Malformed);
    }
    let (algorithm, _) = der(fields.expect(SEQUENCE))?;
    let (private, _) = der(fields.expect(OCTET_STRING))?;
    // Attributes ([0]) and RFC 5958's public key ([1]) may follow.
    der(fields.optional(0xA0))?;
    der(fields.optional(0x81))?;
    der(fields.end())?;
    let mut algorithm = Der::new(algorithm);
    let (oid, _) = der(algorithm.expect(OID))?;
    match oid {
        EC => {
            let (curve, _) = der(algorithm.expect(OID))?;
            der(algorithm.end())?;
            if curve != P256 {
                return Err(KeyError::Unsupported);
            }
            ec_private_key(private, true)
        }
        ED25519 => {
            der(algorithm.end())?;
            // CurvePrivateKey ::= OCTET STRING, inside the OCTET STRING.
            let mut inner = Der::new(private);
            let (seed, _) = der(inner.expect(OCTET_STRING))?;
            der(inner.end())?;
            Ok(ServerKey::Ed25519(seed.try_into().map_err(|_| KeyError::Malformed)?))
        }
        _ => Err(KeyError::Unsupported),
    }
}
