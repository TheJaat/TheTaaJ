//! HKDF (RFC 5869): keys from a secret that is not one - a shared secret
//! from X25519, a password's hash - in two steps. Extract makes a
//! pseudorandom key of it (HMAC with the salt as key); expand makes as
//! many bytes as are wanted from that, each kind of key told apart by
//! its `info`.

use crate::hmac::Hmac;
use crate::{Error, Hash};

/// The pseudorandom key from `ikm`, into `prk` (H's output long). An
/// empty salt is H's output of zeros, as the RFC says.
pub fn extract<H: Hash>(salt: &[u8], ikm: &[u8], prk: &mut [u8]) {
    let zeros = [0u8; 64];
    let salt = if salt.is_empty() { &zeros[..H::OUTPUT] } else { salt };
    let mut mac = Hmac::<H>::new(salt);
    mac.update(ikm);
    mac.finish_into(&mut prk[..H::OUTPUT]);
}

/// `okm.len()` bytes from `prk` for `info`: at most 255 of H's outputs.
pub fn expand<H: Hash>(prk: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
    if okm.len() > 255 * H::OUTPUT {
        return Err(Error::Length);
    }
    let mut previous = [0u8; 64];
    let mut previous_length = 0;
    for (n, chunk) in okm.chunks_mut(H::OUTPUT).enumerate() {
        // T(n) = HMAC(PRK, T(n-1) || info || n), n from 1.
        let mut mac = Hmac::<H>::new(prk);
        mac.update(&previous[..previous_length]);
        mac.update(info);
        mac.update(&[(n + 1) as u8]);
        mac.finish_into(&mut previous[..H::OUTPUT]);
        previous_length = H::OUTPUT;
        chunk.copy_from_slice(&previous[..chunk.len()]);
    }
    crate::ct::wipe(&mut previous);
    Ok(())
}

/// Both steps: `okm.len()` bytes of key from `ikm`.
pub fn hkdf<H: Hash>(salt: &[u8], ikm: &[u8], info: &[u8], okm: &mut [u8]) -> Result<(), Error> {
    let mut prk = [0u8; 64];
    extract::<H>(salt, ikm, &mut prk);
    let result = expand::<H>(&prk[..H::OUTPUT], info, okm);
    crate::ct::wipe(&mut prk);
    result
}
