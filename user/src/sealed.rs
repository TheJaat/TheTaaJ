//! Encrypted TaajFS volumes on TheTaaJ (K184): the cryptography a
//! sealed volume is given - `crypto::Chosen` (K180: real secrets) and
//! the kernel's random bytes - and the master key unwrapped from a key
//! slot as keyd's seal wraps it (and tfstool's `sealed::wrap`).

use alloc::vec::Vec;

use crypto::{Chosen, Suite};
use taajfs::seal::{Crypto, WRAPPED_SIZE};

/// What a wrapped master key is bound to, with the volume id.
pub const WRAP_AAD: &[u8] = b"TaajFS master key";

/// `crypto::Chosen`, and the kernel's random bytes.
pub struct TaajCrypto;

impl Crypto for TaajCrypto {
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Chosen::chacha20poly1305_seal(key, &[0; 12], aad, data)
    }

    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Chosen::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
    }

    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
        Chosen::blake2b(out, key, data).expect("1 to 64 bytes");
    }

    fn random(&mut self, out: &mut [u8]) {
        crate::random(out).expect("the kernel's random bytes");
    }
}

/// keyring's random source: the kernel's.
pub struct KernelRandom;

impl keyring::Random for KernelRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), keyring::Error> {
        crate::random(out).map_err(|_| keyring::Error::Random)
    }
}

/// A key slot whose name starts so is keyd's (tfs-crypt-4): its master
/// key is wrapped under the kept key named by the rest ("keyd:disk": the
/// key ring's `disk`), which keyd opens and mnt never sees.
pub const KEYD_SLOT: &str = "keyd:";

/// The key slot whose master key is wrapped under the system ring's key
/// derived for this volume (k184-rest-2: keyring's WrapVolume and
/// UnwrapVolume) - no kept key named: the volume's id names it. Made by
/// `mkvol --encrypt`; opens only on the machine whose ring made it.
pub const KEYD_VOLUME_SLOT: &str = "keyd-volume";

/// What a master key is wrapped bound to: WRAP_AAD, then the volume id.
pub fn aad(volume_id: &[u8; 16]) -> Vec<u8> {
    [WRAP_AAD, volume_id].concat()
}

/// The master key a slot wraps, if `key` is its key.
pub fn unwrap(key: &[u8; 32], volume_id: &[u8; 16], wrapped: &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]> {
    let master = keyring::open::<Chosen>(&keyring::Secret::new(*key), &aad(volume_id), wrapped).ok()?;
    master.try_into().ok()
}

/// `master` wrapped under `key` for the volume `volume_id`.
pub fn wrap(key: &[u8; 32], volume_id: &[u8; 16], master: &[u8; 32]) -> Option<[u8; WRAPPED_SIZE]> {
    let sealed = keyring::seal::<Chosen>(&keyring::Secret::new(*key), &aad(volume_id), master, &mut KernelRandom).ok()?;
    sealed.try_into().ok()
}

/// Argon2id over `password` with a user slot's costs and salt (K109): the
/// key its master key is wrapped under. The crypto crate's (RFC 9106's
/// vectors), as users-3 checks passwords with; the costs are bounded by
/// TaajFS before they get here (64 MiB for a new slot, 256 MiB at most),
/// and the memory is the caller's - the file service's, at a log-in.
/// None if that memory cannot be had at that moment (k109-repair-1): the
/// caller answers MEMORY, and opens and writes nothing with it. Before,
/// the memory's failure panicked (fs ended mid-unlock), and this error
/// path gave all zeros, which a slot change would have wrapped the disk's
/// master key under.
pub fn derive(password: &[u8], costs: &taajfs::slots::Costs, salt: &[u8; 16]) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    let params = crypto::argon2::Params { passes: costs.passes, memory: costs.memory, lanes: costs.lanes };
    match crypto::argon2::argon2id(params, password, salt, &[], &[], &mut out) {
        Ok(()) => Some(out),
        Err(_) => {
            out.fill(0);
            None
        }
    }
}
