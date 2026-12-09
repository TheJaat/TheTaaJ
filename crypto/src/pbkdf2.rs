//! PBKDF2 (RFC 8018): a key from a password, made slow by repeating
//! HMAC. WPA2-Personal's PSK is PBKDF2-HMAC-SHA1(passphrase, SSID,
//! 2^12 rounds, 32 bytes). New uses of passwords take Argon2id
//! (`argon2`), which is slow in memory as well as time.

use crate::hmac::Hmac;
use crate::{Error, Hash};

/// The longest output of a `Hash` here.
const MAX_OUTPUT: usize = 64;

/// `out.len()` bytes from `password` and `salt`, by `iterations` rounds
/// of HMAC over `H`. At least one round and one byte.
pub fn pbkdf2<H: Hash>(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) -> Result<(), Error> {
    if iterations == 0 || out.is_empty() || out.len() as u64 > u64::from(u32::MAX) * H::OUTPUT as u64 {
        return Err(Error::Length);
    }
    // The key's two hashes are the same for every round: made once.
    let keyed = Hmac::<H>::new(password);
    let mut u = [0u8; MAX_OUTPUT];
    let mut t = [0u8; MAX_OUTPUT];
    for (index, chunk) in out.chunks_mut(H::OUTPUT).enumerate() {
        let mut mac = keyed.clone();
        mac.update(salt);
        mac.update(&(index as u32 + 1).to_be_bytes());
        mac.finish_into(&mut u[..H::OUTPUT]);
        t[..H::OUTPUT].copy_from_slice(&u[..H::OUTPUT]);
        for _ in 1..iterations {
            let mut mac = keyed.clone();
            mac.update(&u[..H::OUTPUT]);
            mac.finish_into(&mut u[..H::OUTPUT]);
            for (t, u) in t.iter_mut().zip(&u[..H::OUTPUT]) {
                *t ^= u;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
    crate::ct::wipe(&mut u);
    crate::ct::wipe(&mut t);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha1::Sha1;
    use crate::sha2::Sha256;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rfc_6070s_examples() {
        let mut out = [0u8; 20];
        for (rounds, expected) in [
            (1, "0c60c80f961f0e71f3a9b524af6012062fe037a6"),
            (2, "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957"),
            (1 << 12, "4b007901b765489abead49d926f721d065a429c1"),
        ] {
            pbkdf2::<Sha1>(b"password", b"salt", rounds, &mut out).unwrap();
            assert_eq!(hex(&out), expected, "{rounds} rounds");
        }
        // Longer than one output: two blocks.
        let mut long = [0u8; 25];
        pbkdf2::<Sha1>(b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 1 << 12, &mut long).unwrap();
        assert_eq!(hex(&long), "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038");
        // A NUL in both.
        let mut short = [0u8; 16];
        pbkdf2::<Sha1>(b"pass\0word", b"sa\0lt", 1 << 12, &mut short).unwrap();
        assert_eq!(hex(&short), "56fa6aa75548099dcc37d7f03425e0c3");
    }

    #[test]
    fn other_hashes_and_bad_arguments() {
        // RFC 7914's PBKDF2-HMAC-SHA256 example.
        let mut out = [0u8; 64];
        pbkdf2::<Sha256>(b"passwd", b"salt", 1, &mut out).unwrap();
        assert_eq!(&hex(&out)[..32], "55ac046e56e3089fec1691c22544b605");
        assert_eq!(pbkdf2::<Sha1>(b"p", b"s", 0, &mut out), Err(Error::Length));
        assert_eq!(pbkdf2::<Sha1>(b"p", b"s", 1, &mut []), Err(Error::Length));
    }
}
