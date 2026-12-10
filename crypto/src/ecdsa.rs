//! ECDSA signatures (FIPS 186-5; SEC 1, 4.1): checked on P-256 and
//! P-384, with the signature in DER as certificates and TLS carry it -
//! public values only - and made on P-256 (tls-3), with a private key.
//!
//! Signing is secret-key code, held to the crate's rules:
//! - the nonce is RFC 6979's, derived from the key and the message by
//!   HMAC-DRBG: no randomness, so no weak random source can leak the key,
//!   and the same key and message always give the same signature;
//! - k G by P-256's constant-time ladder; 1/k by a power with a fixed
//!   exponent; r and s by masked Montgomery arithmetic - no branch and no
//!   memory index depends on the key or the nonce (`make crypto-ct-test`
//!   counts `sign_with`'s and `Nonces::next`'s branches);
//! - the private scalar, the nonce, its inverse and the DRBG's state are
//!   wiped after use.
//! s is not made "low" (s <= n/2): TLS neither asks for it nor refuses a
//! high s, and RFC 6979's examples - and BearSSL's signer, to which these
//! are compared byte for byte - give s as computed.
//!
//! The DER is read strictly (X.690's distinguished rules): one SEQUENCE
//! of two INTEGERs, each in its shortest form, positive, and nothing
//! after. A signature with another encoding of the same r and s is
//! refused, so a signature has one form (no malleability).

use crate::hmac::Hmac;
use crate::p256::{EcPoint, Scalar};
use crate::p384::{EcPoint384, Scalar as Scalar384};
use crate::rsa::Digest;
use crate::sha2::{Sha256, Sha384, Sha512};
use crate::{Error, Hash};
use alloc::vec::Vec;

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

/// HMAC of the pieces under `key`, into `out` (the hash's length).
fn hmac<H: Hash>(key: &[u8], pieces: &[&[u8]], out: &mut [u8]) {
    let mut mac = Hmac::<H>::new(key);
    for piece in pieces {
        mac.update(piece);
    }
    mac.finish_into(out);
}

/// RFC 6979's nonces (3.2) for P-256 (qlen = 256): HMAC-DRBG under the
/// message's own hash, seeded with the private key and the message's
/// hash reduced mod n. Each `next` is the next candidate k in 1..n-1.
struct Nonces {
    digest: Digest,
    key: [u8; 64],
    v: [u8; 64],
}

impl Nonces {
    fn mac(&self, key: &[u8], pieces: &[&[u8]], out: &mut [u8]) {
        match self.digest {
            Digest::Sha256 => hmac::<Sha256>(key, pieces, out),
            Digest::Sha384 => hmac::<Sha384>(key, pieces, out),
            Digest::Sha512 => hmac::<Sha512>(key, pieces, out),
        }
    }

    /// K = HMAC_K(V || byte || x || h1), then V = HMAC_K(V) (steps d-g);
    /// without x and h1 when reseeding after a k refused (step h.3).
    fn update(&mut self, byte: u8, seed: Option<(&[u8; 32], &[u8; 32])>) {
        let length = self.digest.length();
        let mut key = [0u8; 64];
        let (v, k) = (&self.v[..length], &self.key[..length]);
        match seed {
            Some((x, h1)) => self.mac(k, &[v, &[byte], x, h1], &mut key[..length]),
            None => self.mac(k, &[v, &[byte]], &mut key[..length]),
        }
        self.key = key;
        crate::ct::wipe(&mut key);
        let mut v = [0u8; 64];
        self.mac(&self.key[..length], &[&self.v[..length]], &mut v[..length]);
        self.v = v;
        crate::ct::wipe(&mut v);
    }

    fn new(digest: Digest, x: &[u8; 32], h1: &[u8; 32]) -> Nonces {
        let mut nonces = Nonces { digest, key: [0; 64], v: [1; 64] };
        nonces.update(0x00, Some((x, h1)));
        nonces.update(0x01, Some((x, h1)));
        nonces
    }

    /// The next k (step h): V = HMAC_K(V) until 256 bits are had; taken if
    /// 1 <= k < n, else K and V moved on and tried again. (Refused about
    /// once in 2^32 keys: only then does the time differ.)
    #[inline(never)]
    fn next(&mut self) -> Scalar {
        let length = self.digest.length();
        loop {
            let mut t = [0u8; 32];
            let mut filled = 0;
            while filled < 32 {
                let mut v = [0u8; 64];
                self.mac(&self.key[..length], &[&self.v[..length]], &mut v[..length]);
                self.v = v;
                let take = length.min(32 - filled);
                t[filled..filled + take].copy_from_slice(&self.v[..take]);
                filled += take;
            }
            // Checked by mask; the one branch is the RFC's own: take k or
            // try again.
            let (mut k, valid) = Scalar::from_bytes_checked(&t);
            crate::ct::wipe(&mut t);
            if core::hint::black_box(valid) != 0 {
                return k;
            }
            k.wipe();
            self.update(0x00, None);
        }
    }
}

impl Drop for Nonces {
    fn drop(&mut self) {
        crate::ct::wipe(&mut self.key);
        crate::ct::wipe(&mut self.v);
    }
}

/// r and s for the private scalar d, the message's e and the nonce k:
/// r = (k G).x mod n, s = (e + r d) / k mod n. Constant time: the ladder,
/// a fixed power for 1/k, masked arithmetic.
#[inline(never)]
fn sign_with(d: &Scalar, e: &Scalar, k: &Scalar) -> Option<(Scalar, Scalar)> {
    // (k is in 1..n-1, so k G is never the identity.)
    let point = EcPoint::generator().multiply(k).to_bytes()?;
    let r = Scalar::reduce(&point[..32]);
    let mut inverse = k.invert();
    let s = inverse.mul(e.add(r.mul(*d)));
    inverse.wipe();
    Some((r, s))
}

/// The public key x || y of a P-256 private key (32 bytes, 1 to n - 1).
pub fn public_p256(private: &[u8; 32]) -> Result<[u8; 64], Error> {
    let mut d = Scalar::from_bytes(private).filter(|d| !d.is_zero()).ok_or(Error::BadKey)?;
    let public = EcPoint::generator().multiply(&d).to_bytes();
    d.wipe();
    public.ok_or(Error::BadKey)
}

/// Signs a message whose `digest` hash is `hashed` with a P-256 private
/// key: r || s, 32 bytes each (RFC 6979's deterministic nonce, under the
/// same hash). BadKey for a key not in 1 to n - 1.
pub fn sign_p256(private: &[u8; 32], hashed: &[u8], digest: Digest) -> Result<[u8; 64], Error> {
    if hashed.len() != digest.length() {
        return Err(Error::Parameters);
    }
    let mut d = Scalar::from_bytes(private).filter(|d| !d.is_zero()).ok_or(Error::BadKey)?;
    // bits2int: the hash's leftmost 256 bits; mod n, it is both e and
    // RFC 6979's h1 (bits2octets).
    let e = Scalar::reduce(&hashed[..32]);
    let mut nonces = Nonces::new(digest, private, &e.to_bytes());
    loop {
        let mut k = nonces.next();
        let signed = sign_with(&d, &e, &k);
        k.wipe();
        // r or s zero: about once in 2^256; the next k then (3.4).
        if let Some((r, s)) = signed.filter(|(r, s)| !r.is_zero() && !s.is_zero()) {
            d.wipe();
            let mut out = [0u8; 64];
            out[..32].copy_from_slice(&r.to_bytes());
            out[32..].copy_from_slice(&s.to_bytes());
            return Ok(out);
        }
    }
}

/// r || s (32 bytes each) as DER: SEQUENCE { INTEGER r, INTEGER s }, each
/// in its shortest form, with a zero byte before a high bit.
pub fn encode_der(raw: &[u8; 64]) -> Vec<u8> {
    let integer = |value: &[u8]| {
        let value = &value[value.iter().take_while(|&&b| b == 0).count().min(value.len() - 1)..];
        let mut out = alloc::vec![0x02];
        let pad = value[0] & 0x80 != 0;
        out.push((value.len() + usize::from(pad)) as u8);
        if pad {
            out.push(0);
        }
        out.extend_from_slice(value);
        out
    };
    let (r, s) = (integer(&raw[..32]), integer(&raw[32..]));
    let mut out = alloc::vec![0x30, (r.len() + s.len()) as u8];
    out.extend_from_slice(&r);
    out.extend_from_slice(&s);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// RFC 6979, A.2.5: P-256's key, and for SHA-256, -384 and -512 and
    /// the messages "sample" and "test", k, r and s.
    const KEY: &str = "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721";
    const PUBLIC: &str = "60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB67903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299";
    const A_2_5: [(Digest, &str, &str, &str, &str); 6] = [
        (Digest::Sha256, "sample", "A6E3C57DD01ABE90086538398355DD4C3B17AA873382B0F24D6129493D8AAD60", "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716", "F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8"),
        (Digest::Sha384, "sample", "09F634B188CEFD98E7EC88B1AA9852D734D0BC272F7D2A47DECC6EBEB375AAD4", "0EAFEA039B20E9B42309FB1D89E213057CBF973DC0CFC8F129EDDDC800EF7719", "4861F0491E6998B9455193E34E7B0D284DDD7149A74B95B9261F13ABDE940954"),
        (Digest::Sha512, "sample", "5FA81C63109BADB88C1F367B47DA606DA28CAD69AA22C4FE6AD7DF73A7173AA5", "8496A60B5E9B47C825488827E0495B0E3FA109EC4568FD3F8D1097678EB97F00", "2362AB1ADBE2B8ADF9CB9EDAB740EA6049C028114F2460F96554F61FAE3302FE"),
        (Digest::Sha256, "test", "D16B6AE827F17175E040871A1C7EC3500192C4C92677336EC2537ACAEE0008E0", "F1ABB023518351CD71D881567B1EA663ED3EFCF6C5132B354F28D3B0B7D38367", "019F4113742A2B14BD25926B49C649155F267E60D3814B4C0CC84250E46F0083"),
        (Digest::Sha384, "test", "16AEFFA357260B04B1DD199693960740066C1A8F3E8EDD79070AA914D361B3B8", "83910E8B48BB0C74244EBDF7F07A1C5413D61472BD941EF3920E623FBCCEBEB6", "8DDBEC54CF8CD5874883841D712142A56A8D0F218F5003CB0296B6B509619F2C"),
        (Digest::Sha512, "test", "6915D11632ACA3C40D5D51C08DAF9C555933819548784480E93499000D9F0B7F", "461D93F31B6540894788FD206C07CFA0CC35F46FA3C91816FFF1040AD1581A04", "39AF9F15DE0DB8D97E72719C74820D304CE5226E32DEDAE67519E840D1194E55"),
    ];

    #[test]
    fn rfc_6979s_examples_exactly() {
        let key: [u8; 32] = hex(KEY).try_into().unwrap();
        assert_eq!(public_p256(&key).unwrap().to_vec(), hex(PUBLIC));
        for (digest, message, k, r, s) in A_2_5 {
            let hashed = &digest.hash(message.as_bytes())[..digest.length()];
            // The nonce itself, then the signature.
            let e = Scalar::reduce(&hashed[..32]);
            let mut nonces = Nonces::new(digest, &key, &e.to_bytes());
            assert_eq!(nonces.next().to_bytes().to_vec(), hex(k), "{digest:?} {message}: k");
            let signature = sign_p256(&key, hashed, digest).unwrap();
            assert_eq!(signature.to_vec(), [hex(r), hex(s)].concat(), "{digest:?} {message}");
            // It checks, in DER.
            let public: [u8; 64] = hex(PUBLIC).try_into().unwrap();
            assert_eq!(verify_p256(&public, hashed, &encode_der(&signature)), Ok(()));
        }
    }

    #[test]
    fn signing_refuses_and_encodes() {
        let hashed = [7u8; 32];
        assert_eq!(sign_p256(&[0; 32], &hashed, Digest::Sha256), Err(Error::BadKey), "0");
        assert_eq!(sign_p256(&[0xff; 32], &hashed, Digest::Sha256), Err(Error::BadKey), "above n");
        assert_eq!(sign_p256(&[1; 32], &hashed[..31], Digest::Sha256), Err(Error::Parameters));
        assert_eq!(public_p256(&[0; 32]), Err(Error::BadKey));
        // The key 1: the public key is G.
        let mut one = [0u8; 32];
        one[31] = 1;
        assert_eq!(public_p256(&one).unwrap(), EcPoint::generator().to_bytes().unwrap());
        // DER: a high bit gets a zero byte; leading zeros go.
        let mut raw = [0u8; 64];
        raw[0] = 0x80;
        raw[63] = 0x05;
        let der = encode_der(&raw);
        assert_eq!(der[..4], [0x30, 0x26, 0x02, 0x21]);
        assert_eq!(der[4], 0x00);
        assert_eq!(der[der.len() - 3..], [0x02, 0x01, 0x05]);
        assert_eq!(der_signature(&der, 32), Ok((&raw[..32], &[5][..])));
        assert_eq!(encode_der(&[0; 64]), [0x30, 0x06, 0x02, 0x01, 0x00, 0x02, 0x01, 0x00]);
    }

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
