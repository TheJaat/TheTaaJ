//! ECDSA signatures, checked (FIPS 186-5, 6.4.2; SEC 1, 4.1.4): P-256
//! and P-384, with the signature in DER as certificates and TLS carry it. Public
//! values only - the key, the message, the signature - so nothing here
//! is secret.
//!
//! The DER is read strictly (X.690's distinguished rules): one SEQUENCE
//! of two INTEGERs, each in its shortest form, positive, and nothing
//! after. A signature with another encoding of the same r and s is
//! refused, so a signature has one form (no malleability).

use crate::p256::{EcPoint, Scalar};
use crate::p384::{EcPoint384, Scalar as Scalar384};
use crate::Error;

/// The INTEGERs of a DER ECDSA-Sig-Value, `SEQUENCE { r INTEGER, s
/// INTEGER }`: each value's bytes without its sign byte. Forged for
/// anything not in DER, or a value of more than `size` bytes.
pub fn der_signature(signature: &[u8], size: usize) -> Result<(&[u8], &[u8]), Error> {
    let forged = Error::Forged;
    let (&tag, rest) = signature.split_first().ok_or(forged)?;
    let (&length, rest) = rest.split_first().ok_or(forged)?;
    // Two INTEGERs of at most 67 bytes each fit in a short length:
    // P-256's and P-384's always do.
    if tag != 0x30 || length >= 0x80 || usize::from(length) != rest.len() {
        return Err(forged);
    }
    let mut rest = rest;
    let mut integer = || -> Result<&[u8], Error> {
        let (&tag, after) = rest.split_first().ok_or(forged)?;
        let (&length, after) = after.split_first().ok_or(forged)?;
        let length = usize::from(length);
        if tag != 0x02 || length >= 0x80 || length == 0 || after.len() < length {
            return Err(forged);
        }
        let (value, after) = after.split_at(length);
        rest = after;
        // Negative; or a zero byte that was not needed.
        if value[0] & 0x80 != 0 || (value.len() > 1 && value[0] == 0 && value[1] & 0x80 == 0) {
            return Err(forged);
        }
        let value = if value[0] == 0 { &value[1..] } else { value };
        if value.len() > size {
            return Err(forged);
        }
        Ok(value)
    };
    let r = integer()?;
    let s = integer()?;
    if !rest.is_empty() {
        return Err(forged);
    }
    Ok((r, s))
}

/// A value of at most 32 bytes as a scalar: None unless 1 to n - 1.
fn scalar(value: &[u8]) -> Option<Scalar> {
    let mut bytes = [0u8; 32];
    bytes[32 - value.len()..].copy_from_slice(value);
    Scalar::from_bytes(&bytes).filter(|s| !s.is_zero())
}

/// Checks a P-256 ECDSA signature (DER) by the key x || y over a message
/// whose hash is `hashed` (any SHA-2: a hash longer than 32 bytes is cut
/// to its leftmost 32, as the standard says).
pub fn verify_p256(public: &[u8; 64], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
    let key = EcPoint::from_bytes(public).ok_or(Error::BadKey)?;
    let (r, s) = der_signature(signature, 32)?;
    let raw = |value: &[u8]| {
        let mut out = [0u8; 32];
        out[32 - value.len()..].copy_from_slice(value);
        out
    };
    verify_p256_raw(&key, hashed, &raw(r), &raw(s))
}

/// The check itself, with r and s as 32 bytes each.
pub fn verify_p256_raw(key: &EcPoint, hashed: &[u8], r: &[u8; 32], s: &[u8; 32]) -> Result<(), Error> {
    if hashed.is_empty() {
        return Err(Error::Parameters);
    }
    let r = scalar(r).ok_or(Error::Forged)?;
    let s = scalar(s).ok_or(Error::Forged)?;
    let e = Scalar::reduce(&hashed[..hashed.len().min(32)]);
    let w = s.invert();
    let point = EcPoint::generator().multiply(&e.mul(w)).add(&key.multiply(&r.mul(w)));
    let x = point.to_bytes().ok_or(Error::Forged)?;
    if Scalar::reduce(&x[..32]).equal(r) {
        Ok(())
    } else {
        Err(Error::Forged)
    }
}

/// Checks a P-384 ECDSA signature (DER) by the key x || y (96 bytes)
/// over a message whose hash is `hashed` (cut to its leftmost 48 bytes
/// if longer).
pub fn verify_p384(public: &[u8; 96], hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
    let key = EcPoint384::from_bytes(public).ok_or(Error::BadKey)?;
    if hashed.is_empty() {
        return Err(Error::Parameters);
    }
    let (r, s) = der_signature(signature, 48)?;
    let value = |bytes: &[u8]| {
        let mut out = [0u8; 48];
        out[48 - bytes.len()..].copy_from_slice(bytes);
        Scalar384::from_bytes(&out).filter(|s| !s.is_zero())
    };
    let r = value(r).ok_or(Error::Forged)?;
    let s = value(s).ok_or(Error::Forged)?;
    let e = Scalar384::reduce(&hashed[..hashed.len().min(48)]);
    let w = s.invert();
    let point = EcPoint384::generator().multiply(&e.mul(w)).add(&key.multiply(&r.mul(w)));
    let x = point.to_bytes().ok_or(Error::Forged)?;
    if Scalar384::reduce(&x[..48]) == r {
        Ok(())
    } else {
        Err(Error::Forged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn der_is_read_strictly() {
        let good = [0x30, 0x06, 0x02, 0x01, 0x05, 0x02, 0x01, 0x07];
        assert_eq!(der_signature(&good, 32), Ok((&[5][..], &[7][..])));
        // A sign byte where needed, and taken off.
        assert_eq!(der_signature(&[0x30, 0x07, 0x02, 0x02, 0x00, 0x80, 0x02, 0x01, 0x07], 32), Ok((&[0x80][..], &[7][..])));
        for bad in [
            &[0x30, 0x07, 0x02, 0x02, 0x00, 0x05, 0x02, 0x01, 0x07][..], // a zero byte not needed
            &[0x30, 0x06, 0x02, 0x01, 0x85, 0x02, 0x01, 0x07],           // negative
            &[0x30, 0x05, 0x02, 0x00, 0x02, 0x01, 0x07],                 // empty
            &[0x30, 0x07, 0x02, 0x01, 0x05, 0x02, 0x01, 0x07, 0x00],     // something after
            &[0x30, 0x06, 0x02, 0x01, 0x05, 0x02, 0x01, 0x07, 0x00],     // after the SEQUENCE
            &[0x30, 0x81, 0x06, 0x02, 0x01, 0x05, 0x02, 0x01, 0x07],     // a long length
            &[0x31, 0x06, 0x02, 0x01, 0x05, 0x02, 0x01, 0x07],           // a SET
            &[0x30, 0x06, 0x04, 0x01, 0x05, 0x02, 0x01, 0x07],           // not an INTEGER
            &[0x30, 0x03, 0x02, 0x01, 0x05],                             // one INTEGER
            &[0x30, 0x06, 0x02, 0x02, 0x05, 0x02, 0x01, 0x07],           // a length past its end
            &[0x30],
            &[],
        ] {
            assert_eq!(der_signature(bad, 32), Err(Error::Forged), "{bad:02x?}");
        }
        // Longer than the curve's size.
        let mut long = alloc::vec![0x30, 0x26, 0x02, 0x21];
        long.extend_from_slice(&[0x11; 33]);
        long.extend_from_slice(&[0x02, 0x01, 0x07]);
        assert_eq!(der_signature(&long, 32), Err(Error::Forged));
    }

    #[test]
    fn r_and_s_must_be_in_range() {
        let key = EcPoint::generator();
        let n = [
            0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
        ];
        let one = {
            let mut one = [0u8; 32];
            one[31] = 1;
            one
        };
        for (r, s) in [([0; 32], one), (one, [0; 32]), (n, one), (one, n), ([0xff; 32], one)] {
            assert_eq!(verify_p256_raw(&key, &[1; 32], &r, &s), Err(Error::Forged));
        }
        assert_eq!(verify_p256_raw(&key, &[], &one, &one), Err(Error::Parameters));
        assert_eq!(verify_p256(&[0; 64], &[1; 32], &[0x30, 0x06, 0x02, 0x01, 0x05, 0x02, 0x01, 0x07]), Err(Error::BadKey));
    }
}
