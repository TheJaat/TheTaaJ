//! AES key wrap (RFC 3394, NIST SP 800-38F's KW): a key encrypted under
//! another, with an integrity check in its first 8 bytes. WPA2's
//! access point hands its group key (GTK) to a station wrapped this way
//! under the KEK of their pairwise keys.

use crate::aes::Aes;
use crate::Error;

/// The integrity check value every wrapped key starts with, unwrapped.
const IV: [u8; 8] = [0xa6; 8];

/// Wraps `key` (a whole number of 8-byte blocks, at least two) into
/// `out`, 8 bytes longer.
pub fn wrap(kek: &Aes, key: &[u8], out: &mut [u8]) -> Result<(), Error> {
    if key.len() < 16 || key.len() % 8 != 0 || out.len() != key.len() + 8 {
        return Err(Error::Length);
    }
    let n = key.len() / 8;
    let mut a = IV;
    out[8..].copy_from_slice(key);
    let mut block = [0u8; 16];
    for j in 0..6 {
        for i in 1..=n {
            block[..8].copy_from_slice(&a);
            block[8..].copy_from_slice(&out[8 * i..8 * i + 8]);
            kek.encrypt(&mut block);
            let t = (n * j + i) as u64;
            a = (u64::from_be_bytes(block[..8].try_into().expect("8 bytes")) ^ t).to_be_bytes();
            out[8 * i..8 * i + 8].copy_from_slice(&block[8..]);
        }
    }
    out[..8].copy_from_slice(&a);
    crate::ct::wipe(&mut block);
    Ok(())
}

/// Unwraps `wrapped` into `out`, 8 bytes shorter. `Forged` if the
/// check value is not what it must be: a wrong KEK, or a changed key -
/// and `out` is then zeros.
pub fn unwrap(kek: &Aes, wrapped: &[u8], out: &mut [u8]) -> Result<(), Error> {
    if wrapped.len() < 24 || wrapped.len() % 8 != 0 || out.len() + 8 != wrapped.len() {
        return Err(Error::Length);
    }
    let n = out.len() / 8;
    let mut a: [u8; 8] = wrapped[..8].try_into().expect("8 bytes");
    out.copy_from_slice(&wrapped[8..]);
    let mut block = [0u8; 16];
    for j in (0..6).rev() {
        for i in (1..=n).rev() {
            let t = (n * j + i) as u64;
            block[..8].copy_from_slice(&(u64::from_be_bytes(a) ^ t).to_be_bytes());
            block[8..].copy_from_slice(&out[8 * (i - 1)..8 * i]);
            kek.decrypt(&mut block);
            a.copy_from_slice(&block[..8]);
            out[8 * (i - 1)..8 * i].copy_from_slice(&block[8..]);
        }
    }
    crate::ct::wipe(&mut block);
    if !crate::ct::equal(&a, &IV) {
        crate::ct::wipe(out);
        return Err(Error::Forged);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn rfc_3394s_examples() {
        let kek: Vec<u8> = (0..32).collect();
        let data = bytes("00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
        for (kek_length, data_length, wrapped) in [
            (16, 16, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"),
            (24, 16, "96778b25ae6ca435f92b5b97c050aed2468ab8a17ad84e5d"),
            (32, 16, "64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7"),
            (24, 24, "031d33264e15d33268f24ec260743edce1c6c7ddee725a936ba814915c6762d2"),
            (32, 24, "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1"),
            (32, 32, "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21"),
        ] {
            let aes = Aes::new(&kek[..kek_length]).unwrap();
            let mut out = vec![0u8; data_length + 8];
            wrap(&aes, &data[..data_length], &mut out).unwrap();
            assert_eq!(out, bytes(wrapped), "KEK {kek_length}, key {data_length}");
            let mut back = vec![0u8; data_length];
            unwrap(&aes, &out, &mut back).unwrap();
            assert_eq!(back, &data[..data_length]);
        }
    }

    #[test]
    fn a_changed_or_misplaced_wrap_is_refused() {
        let aes = Aes::new(&[1; 16]).unwrap();
        let mut wrapped = [0u8; 24];
        wrap(&aes, &[9; 16], &mut wrapped).unwrap();
        for at in 0..24 {
            let mut changed = wrapped;
            changed[at] ^= 0x10;
            let mut out = [0x55u8; 16];
            assert_eq!(unwrap(&aes, &changed, &mut out), Err(Error::Forged), "byte {at}");
            assert_eq!(out, [0; 16], "nothing of a forged key is left");
        }
        let other = Aes::new(&[2; 16]).unwrap();
        assert_eq!(unwrap(&other, &wrapped, &mut [0; 16]), Err(Error::Forged));
        assert_eq!(wrap(&aes, &[0; 8], &mut [0; 16]), Err(Error::Length));
        assert_eq!(wrap(&aes, &[0; 20], &mut [0; 28]), Err(Error::Length));
        assert_eq!(unwrap(&aes, &wrapped[..16], &mut [0; 8]), Err(Error::Length));
        assert_eq!(unwrap(&aes, &wrapped, &mut [0; 8]), Err(Error::Length));
    }
}
