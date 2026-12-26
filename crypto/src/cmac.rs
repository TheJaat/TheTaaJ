//! AES-CMAC (NIST SP 800-38B, RFC 4493): a message authentication code
//! from the block cipher alone - CBC over the message, its last block
//! first mixed with one of two subkeys (whole, or padded), so that no
//! message is a prefix-extension of another. WPA2's MIC for its
//! SHA-256 key managements (AKM 6) and WPA3's, and 802.11w's BIP.

use crate::aes::Aes;

/// x * 2 in CMAC's GF(2^128): a shift, and 0x87 back in if a bit fell
/// out - chosen by a mask, not a branch.
fn double(block: [u8; 16]) -> [u8; 16] {
    let value = u128::from_be_bytes(block);
    let carry = 0u128.wrapping_sub(value >> 127);
    ((value << 1) ^ (0x87 & carry)).to_be_bytes()
}

/// The tag of `message` under `aes`'s key.
pub fn cmac(aes: &Aes, message: &[u8]) -> [u8; 16] {
    let mut zero = [0u8; 16];
    aes.encrypt(&mut zero);
    let k1 = double(zero);
    let k2 = double(k1);
    crate::ct::wipe(&mut zero);
    // Every block but the last through CBC; the last (an empty message
    // has one, all padding) with a subkey.
    let blocks = message.len().div_ceil(16).max(1);
    let mut x = [0u8; 16];
    for chunk in message.chunks(16).take(blocks - 1) {
        for (x, m) in x.iter_mut().zip(chunk) {
            *x ^= m;
        }
        aes.encrypt(&mut x);
    }
    let last = &message[16 * (blocks - 1)..];
    let mut final_block = [0u8; 16];
    final_block[..last.len()].copy_from_slice(last);
    let subkey = if last.len() == 16 {
        k1
    } else {
        final_block[last.len()] = 0x80;
        k2
    };
    for ((x, m), k) in x.iter_mut().zip(final_block).zip(subkey) {
        *x ^= m ^ k;
    }
    aes.encrypt(&mut x);
    x
}

/// Whether `tag` is `message`'s, compared in constant time.
pub fn verify(aes: &Aes, message: &[u8], tag: &[u8]) -> bool {
    let mine = cmac(aes, message);
    !tag.is_empty() && tag.len() <= 16 && crate::ct::equal(&mine[..tag.len()], tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn rfc_4493s_examples() {
        let aes = Aes::new(&bytes("2b7e151628aed2a6abf7158809cf4f3c")).unwrap();
        let mut zero = [0u8; 16];
        aes.encrypt(&mut zero);
        assert_eq!(double(zero).to_vec(), bytes("fbeed618357133667c85e08f7236a8de"));
        assert_eq!(double(double(zero)).to_vec(), bytes("f7ddac306ae266ccf90bc11ee46d513b"));
        let message = bytes(
            "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710",
        );
        for (length, tag) in [
            (0, "bb1d6929e95937287fa37d129b756746"),
            (16, "070a16b46b4d4144f79bdd9dd04a287c"),
            (40, "dfa66747de9ae63030ca32611497c827"),
            (64, "51f0bebf7e3b9d92fc49741779363cfe"),
        ] {
            assert_eq!(cmac(&aes, &message[..length]).to_vec(), bytes(tag), "{length} bytes");
            assert!(verify(&aes, &message[..length], &bytes(tag)));
        }
        let mut wrong = bytes("070a16b46b4d4144f79bdd9dd04a287c");
        wrong[15] ^= 1;
        assert!(!verify(&aes, &message[..16], &wrong));
        assert!(!verify(&aes, &message[..16], &[]));
    }

    /// NIST SP 800-38B's AES-256 examples (D.3; the same four message
    /// lengths): CMAC with a 256-bit key, which BIP-CMAC-256 is
    /// (k218-wifi-3).
    #[test]
    fn sp_800_38bs_aes_256_examples() {
        let aes = Aes::new(&bytes("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4")).unwrap();
        let message = bytes(
            "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710",
        );
        for (length, tag) in [
            (0, "028962f61b7bf89efc6b551f4667d983"),
            (16, "28a7023f452e8f82bd4bf28d8c37c35c"),
            (40, "aaf3d8f1de5640c232f5b169b9c911e6"),
            (64, "e1992190549f6ed5696a2c056c315410"),
        ] {
            assert_eq!(cmac(&aes, &message[..length]).to_vec(), bytes(tag), "{length} bytes");
        }
    }
}
