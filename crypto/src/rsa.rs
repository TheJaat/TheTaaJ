//! RSA signatures, checked (RFC 8017): PKCS #1 v1.5 (certificates) and
//! PSS (TLS 1.3's CertificateVerify, `rsa_pss_rsae_*`). Public keys
//! only: no private-key operation here, so nothing secret to keep from a
//! timing - every value is the signer's public key, the message and the
//! signature, and the arithmetic is plain.
//!
//! Keys of 2048 to 4096 bits, with an odd public exponent of at most 32
//! bits (65537 in practice). Smaller keys are refused: they are breakable,
//! and no certificate authority has issued them since 2013.
//!
//! PKCS #1 v1.5 is checked by building the whole block the signature must
//! open to - 00 01 FF...FF 00, the hash's DigestInfo, the hash - and
//! comparing every byte. The opened block is never parsed: parsing it
//! is how verifiers have accepted forgeries (Bleichenbacher's 2006
//! attack on e = 3, and its many returns).

use alloc::vec;
use alloc::vec::Vec;

use crate::sha2::{Sha256, Sha384, Sha512};
use crate::Error;

/// The sizes of key allowed, in bits.
pub const MIN_BITS: usize = 2048;
pub const MAX_BITS: usize = 4096;

/// The hash a signature is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Digest {
    Sha256,
    Sha384,
    Sha512,
}

impl Digest {
    pub fn length(self) -> usize {
        match self {
            Digest::Sha256 => 32,
            Digest::Sha384 => 48,
            Digest::Sha512 => 64,
        }
    }

    /// The hash of `data`: its first `length()` bytes.
    pub fn hash(self, data: &[u8]) -> [u8; 64] {
        self.hash_parts(&[data])
    }

    fn hash_parts(self, parts: &[&[u8]]) -> [u8; 64] {
        let mut out = [0u8; 64];
        match self {
            Digest::Sha256 => {
                let mut hash = Sha256::new();
                parts.iter().for_each(|part| hash.update(part));
                out[..32].copy_from_slice(&hash.finish());
            }
            Digest::Sha384 => {
                let mut hash = Sha384::new();
                parts.iter().for_each(|part| hash.update(part));
                out[..48].copy_from_slice(&hash.finish());
            }
            Digest::Sha512 => {
                let mut hash = Sha512::new();
                parts.iter().for_each(|part| hash.update(part));
                out = hash.finish();
            }
        }
        out
    }

    /// DER of the DigestInfo before the hash (RFC 8017 9.2, note 1): the
    /// algorithm's OID with NULL parameters, and the OCTET STRING's tag
    /// and length.
    fn digest_info(self) -> &'static [u8] {
        match self {
            Digest::Sha256 => &[0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20],
            Digest::Sha384 => &[0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00, 0x04, 0x30],
            Digest::Sha512 => &[0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00, 0x04, 0x40],
        }
    }

    /// MGF1 (RFC 8017 B.2.1) over `seed`, XORed into `out`.
    fn mgf1_xor(self, seed: &[u8], out: &mut [u8]) {
        for (counter, chunk) in out.chunks_mut(self.length()).enumerate() {
            let block = self.hash_parts(&[seed, &(counter as u32).to_be_bytes()]);
            for (byte, mask) in chunk.iter_mut().zip(block) {
                *byte ^= mask;
            }
        }
    }
}

/// An RSA public key, ready for Montgomery arithmetic mod n.
#[derive(Clone, Debug)]
pub struct PublicKey {
    /// n, as 32-bit limbs, lowest first.
    n: Vec<u32>,
    /// -n^-1 mod 2^32.
    n_inverse: u32,
    /// R^2 mod n, R = 2^(32 limbs).
    r2: Vec<u32>,
    e: u32,
    bits: usize,
    /// n's length in bytes: every signature's.
    bytes: usize,
}

fn strip(bytes: &[u8]) -> &[u8] {
    let zeros = bytes.iter().take_while(|&&b| b == 0).count();
    &bytes[zeros..]
}

/// Big-endian bytes to `limbs` limbs, lowest first (the bytes fit).
fn to_limbs(bytes: &[u8], limbs: usize) -> Vec<u32> {
    let mut out = vec![0u32; limbs];
    for (i, &byte) in bytes.iter().rev().enumerate() {
        out[i / 4] |= u32::from(byte) << (8 * (i % 4));
    }
    out
}

/// Whether a >= b (equal lengths).
fn at_least(a: &[u32], b: &[u32]) -> bool {
    for (x, y) in a.iter().rev().zip(b.iter().rev()) {
        if x != y {
            return x > y;
        }
    }
    true
}

/// a -= b (equal lengths); the borrow out.
fn subtract(a: &mut [u32], b: &[u32]) -> bool {
    let mut borrow = 0u64;
    for (x, &y) in a.iter_mut().zip(b) {
        let v = u64::from(*x).wrapping_sub(u64::from(y)).wrapping_sub(borrow);
        *x = v as u32;
        borrow = (v >> 63) & 1;
    }
    borrow != 0
}

impl PublicKey {
    /// From the modulus and exponent as big-endian bytes (leading zeros,
    /// as DER's INTEGERs have, allowed). BadKey for a modulus that is
    /// even or not of 2048 to 4096 bits, or an exponent that is even,
    /// below 3 or over 32 bits.
    pub fn new(modulus: &[u8], exponent: &[u8]) -> Result<PublicKey, Error> {
        let (bits, e) = PublicKey::check(modulus, exponent)?;
        let modulus = strip(modulus);
        let limbs = modulus.len().div_ceil(4);
        let n = to_limbs(modulus, limbs);
        // n^-1 mod 2^32 by Newton's iteration (each step doubles the
        // bits right), then negated.
        let mut inverse = 1u32;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u32.wrapping_sub(n[0].wrapping_mul(inverse)));
        }
        let mut key = PublicKey { n, n_inverse: inverse.wrapping_neg(), r2: Vec::new(), e, bits, bytes: modulus.len() };
        // R^2 mod n: 1 doubled 2 * 32 * limbs times, mod n.
        let mut value = vec![0u32; limbs];
        value[0] = 1;
        for _ in 0..2 * 32 * limbs {
            let mut carry = 0u32;
            for limb in value.iter_mut() {
                let top = *limb >> 31;
                *limb = *limb << 1 | carry;
                carry = top;
            }
            if carry != 0 || at_least(&value, &key.n) {
                subtract(&mut value, &key.n);
            }
        }
        key.r2 = value;
        Ok(key)
    }

    /// The checks of `new` alone, without its arithmetic (R^2 mod n):
    /// for reading certificates, which may be many. The key's bits and
    /// exponent.
    pub fn check(modulus: &[u8], exponent: &[u8]) -> Result<(usize, u32), Error> {
        let modulus = strip(modulus);
        let exponent = strip(exponent);
        let bits = match modulus.first() {
            Some(&top) => modulus.len() * 8 - top.leading_zeros() as usize,
            None => 0,
        };
        if !(MIN_BITS..=MAX_BITS).contains(&bits) || modulus.last().is_none_or(|&low| low & 1 == 0) {
            return Err(Error::BadKey);
        }
        if exponent.is_empty() || exponent.len() > 4 {
            return Err(Error::BadKey);
        }
        let e = exponent.iter().fold(0u32, |e, &b| e << 8 | u32::from(b));
        if e < 3 || e & 1 == 0 {
            return Err(Error::BadKey);
        }
        Ok((bits, e))
    }

    pub fn bits(&self) -> usize {
        self.bits
    }

    /// a b / R mod n (CIOS).
    fn multiply(&self, a: &[u32], b: &[u32]) -> Vec<u32> {
        let n = &self.n;
        let l = n.len();
        let mut t = vec![0u32; l + 2];
        for &bi in b {
            let mut carry = 0u64;
            for j in 0..l {
                let v = u64::from(t[j]) + u64::from(a[j]) * u64::from(bi) + carry;
                t[j] = v as u32;
                carry = v >> 32;
            }
            let v = u64::from(t[l]) + carry;
            t[l] = v as u32;
            t[l + 1] = (v >> 32) as u32;
            let m = t[0].wrapping_mul(self.n_inverse);
            let v = u64::from(t[0]) + u64::from(m) * u64::from(n[0]);
            let mut carry = v >> 32;
            for j in 1..l {
                let v = u64::from(t[j]) + u64::from(m) * u64::from(n[j]) + carry;
                t[j - 1] = v as u32;
                carry = v >> 32;
            }
            let v = u64::from(t[l]) + carry;
            t[l - 1] = v as u32;
            t[l] = t[l + 1] + (v >> 32) as u32;
            t[l + 1] = 0;
        }
        let high = t[l];
        t.truncate(l);
        if high != 0 || at_least(&t, n) {
            subtract(&mut t, n);
        }
        t
    }

    /// The signature opened: s^e mod n, as many bytes as n. Forged if
    /// the signature is not exactly n's length or not below n (RFC 8017
    /// 8.2.2 and RSAVP1).
    pub(crate) fn open(&self, signature: &[u8]) -> Result<Vec<u8>, Error> {
        if signature.len() != self.bytes {
            return Err(Error::Forged);
        }
        let l = self.n.len();
        let s = to_limbs(signature, l);
        if at_least(&s, &self.n) {
            return Err(Error::Forged);
        }
        let base = self.multiply(&s, &self.r2);
        let mut result = base.clone();
        for i in (0..31 - self.e.leading_zeros()).rev() {
            result = self.multiply(&result, &result);
            if self.e >> i & 1 == 1 {
                result = self.multiply(&result, &base);
            }
        }
        let mut one = vec![0u32; l];
        one[0] = 1;
        let plain = self.multiply(&result, &one);
        let mut out = vec![0u8; self.bytes];
        for (i, byte) in out.iter_mut().rev().enumerate() {
            *byte = (plain[i / 4] >> (8 * (i % 4))) as u8;
        }
        Ok(out)
    }

    /// PKCS #1 v1.5 (RSASSA-PKCS1-v1_5, RFC 8017 8.2.2): `signature` over
    /// a message whose `digest` hash is `hashed`.
    pub fn verify_pkcs1(&self, digest: Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        if hashed.len() != digest.length() {
            return Err(Error::Parameters);
        }
        let opened = self.open(signature)?;
        let info = digest.digest_info();
        // 00 01 FF.. 00 DigestInfo hash; at least 8 FFs (k is 256 or more,
        // so there are always over 180).
        let mut expected = vec![0xffu8; self.bytes];
        expected[0] = 0;
        expected[1] = 1;
        let tail = info.len() + hashed.len();
        let at = self.bytes - tail;
        expected[at - 1] = 0;
        expected[at..at + info.len()].copy_from_slice(info);
        expected[at + info.len()..].copy_from_slice(hashed);
        if crate::ct::equal(&opened, &expected) {
            Ok(())
        } else {
            Err(Error::Forged)
        }
    }

    /// PSS (RSASSA-PSS, RFC 8017 8.1.2 and EMSA-PSS-VERIFY, 9.1.2), with
    /// MGF1 over the same hash and a salt as long as the hash - as TLS 1.3
    /// requires (RFC 8446, 4.2.3).
    pub fn verify_pss(&self, digest: Digest, hashed: &[u8], signature: &[u8]) -> Result<(), Error> {
        if hashed.len() != digest.length() {
            return Err(Error::Parameters);
        }
        let opened = self.open(signature)?;
        pss_opened(&opened, self.bits, digest, hashed)
    }

    /// n's length in bytes.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// EMSA-PSS-VERIFY (RFC 8017 9.1.2) on a signature already opened to
/// n's length, for a key of `bits` bits; the salt as long as the hash.
pub(crate) fn pss_opened(opened: &[u8], bits: usize, digest: Digest, hashed: &[u8]) -> Result<(), Error> {
    let h = digest.length();
    if hashed.len() != h {
        return Err(Error::Parameters);
    }
    let forged = Err(Error::Forged);
    // emBits = modBits - 1, so EM is one byte shorter than n when n's
    // bits are 8k + 1; that top byte must then be zero.
    let em_bits = bits.saturating_sub(1);
    let em_length = em_bits.div_ceil(8);
    let salt_length = h;
    if opened.len() < em_length || opened.len() > em_length + 1 || em_length < h + salt_length + 2 {
        return forged;
    }
    let (top, em) = opened.split_at(opened.len() - em_length);
    if top.iter().any(|&b| b != 0) || em[em_length - 1] != 0xbc {
        return forged;
    }
    let (masked, rest) = em.split_at(em_length - h - 1);
    let hash = &rest[..h];
    // The bits of EM above emBits must be zero.
    let top_mask = 0xffu8 >> (8 * em_length - em_bits);
    if masked[0] & !top_mask != 0 {
        return forged;
    }
    let mut db = masked.to_vec();
    digest.mgf1_xor(hash, &mut db);
    db[0] &= top_mask;
    // DB = zeros, 01, the salt.
    let padding = em_length - h - salt_length - 2;
    if db[..padding].iter().any(|&b| b != 0) || db[padding] != 0x01 {
        return forged;
    }
    let salt = &db[padding + 1..];
    let expected = digest.hash_parts(&[&[0u8; 8], hashed, salt]);
    if crate::ct::equal(&expected[..h], hash) {
        Ok(())
    } else {
        forged
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let text: alloc::string::String = text.split_whitespace().collect();
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    /// A 2048-bit modulus made with OpenSSL (host-rsa.txt's first key when
    /// this test was written; any 2048-bit odd modulus would do).
    const MODULUS: &str = "e880ef334c2e18927ca5b6e797aa2d3b7954314a43e62b4fc2939ccd891356972a695835df52ddc7ff7561804128d3d3765e9ac510755b631ad8ef535801cbcf3a779cc32fc6a175487690e0770a64628994d87e20e7b0ce785b9e3aece963d59bbdd049489fa4554e4b674992ab65bd180ac9175ffd8ac9a2b59de4d87505e081fe1b31f37b30be38b1aa5bdf059112dd6d2eb8ac962a504e7c69c8746a4170b86085f808742497af33c51eedcefbccc24ae8add26e0d166c04deb420c2586e165e65fc4dac58874bdd0b898c227b66045253ac72c15df3be7ff671b40886cbee60fc18b0c290eca036a54cef469817866debcadca4f2c6ffe359658bf71e79";

    #[test]
    fn keys_out_of_range_are_refused() {
        let n = hex(MODULUS);
        assert!(PublicKey::new(&n, &[1, 0, 1]).is_ok());
        assert!(PublicKey::new(&[&[0][..], &n].concat(), &[0, 1, 0, 1]).is_ok(), "DER's leading zeros");
        assert_eq!(PublicKey::new(&n[1..], &[1, 0, 1]).err(), Some(Error::BadKey), "2040 bits");
        assert_eq!(PublicKey::new(&[&[1][..], &[0; 511], &[1]].concat(), &[3]).err(), Some(Error::BadKey), "4097 bits");
        assert!(PublicKey::new(&[&[0x80][..], &[0; 510], &[1]].concat(), &[3]).is_ok(), "4096 bits");
        let mut even = n.clone();
        *even.last_mut().unwrap() &= 0xfe;
        assert_eq!(PublicKey::new(&even, &[1, 0, 1]).err(), Some(Error::BadKey));
        for e in [&[][..], &[1], &[2], &[1, 0, 0], &[1, 0, 0, 0, 1]] {
            assert_eq!(PublicKey::new(&n, e).err(), Some(Error::BadKey), "e = {e:?}");
        }
        assert!(PublicKey::new(&n, &[3]).is_ok());
        assert!(PublicKey::new(&[], &[3]).is_err());
    }
}
