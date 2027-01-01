//! The disk's encryption (K109's `k109-3`: an installed disk encrypted
//! by default, unlocked at the log-in by the first user's password).
//!
//! What the installer makes is what `tfstool mkfs --encrypt=users` makes
//! crypt-root64-test's disk with: a random 32-byte master key, a random
//! volume id (never all zeros), one user slot - the first user's name's
//! tag, a random salt, `taajfs::slots::NEW_COSTS` (Argon2id, 64 MiB, 3
//! passes, 1 lane) - holding the master key wrapped under
//! Argon2id(password), then an empty encrypted TaajFS in it.
//!
//! Every secret (`Keys`) is made before anything is written - Argon2id
//! needs 64 MiB, and a machine without them says so with the disk as it
//! was - and wiped when dropped. The password is never kept: only the
//! key Argon2id made from it, until the slot is written.

use alloc::string::String;

use taajfs::seal::{Crypto, Sealed};
use taajfs::slots::Costs;
use taajfs::BlockDevice;

/// Whether the disk is encrypted. The installer's default; Plain only by
/// the window's two presses, or `install --plain`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protection {
    Encrypted,
    Plain,
}

/// The slot's costs: a new slot's, as useradd's and tfstool's.
pub const COSTS: Costs = taajfs::slots::NEW_COSTS;

/// Why the secrets could not be made. Nothing was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysError {
    /// The kernel gave no random bytes.
    NoRandom,
    /// Argon2id could not have its memory.
    NoMemory,
}

impl KeysError {
    pub fn text(self) -> &'static str {
        match self {
            KeysError::NoRandom => "the system gave no random numbers for the disk's keys",
            KeysError::NoMemory => "there was not enough memory to make the disk's key from the password (Argon2id needs 64 MiB)",
        }
    }
}

/// The new volume's secrets, made before anything is written; wiped
/// when dropped (after `create`, which takes them).
pub struct Keys {
    master: [u8; 32],
    volume_id: [u8; 16],
    salt: [u8; 16],
    /// Argon2id(password, salt, COSTS): what wraps the master key.
    wrap: [u8; 32],
}

impl Drop for Keys {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.master);
        crypto::ct::wipe(&mut self.wrap);
    }
}

impl Keys {
    /// The secrets for a volume `password` unlocks. `random` fills with
    /// the system's random bytes (false: none); `derive` runs Argon2id
    /// (None: no memory) - `taaj::sealed::derive` on TheTaaJ.
    pub fn prepare(
        password: &[u8],
        random: &mut dyn FnMut(&mut [u8]) -> bool,
        derive: &mut dyn FnMut(&[u8], &Costs, &[u8; 16]) -> Option<[u8; 32]>,
    ) -> Result<Keys, KeysError> {
        let mut keys = Keys { master: [0; 32], volume_id: [0; 16], salt: [0; 16], wrap: [0; 32] };
        if !random(&mut keys.master) || !random(&mut keys.volume_id) || !random(&mut keys.salt) {
            return Err(KeysError::NoRandom);
        }
        // All zeros is no volume id (taajfs refuses it), nor a master
        // key: a random source that gave zeros gave nothing.
        if keys.volume_id == [0; 16] || keys.master == [0; 32] {
            return Err(KeysError::NoRandom);
        }
        keys.wrap = derive(password, &COSTS, &keys.salt).ok_or(KeysError::NoMemory)?;
        Ok(keys)
    }

    /// The volume id the new volume will have.
    pub fn volume_id(&self) -> [u8; 16] {
        self.volume_id
    }
}

/// The encrypted volume made on `inner` (`device_blocks` of TaajFS's
/// blocks) for user `name`: its seals and slot, then an empty TaajFS in
/// it. The keys are wiped when this returns, whatever it returns. The
/// device comes back ready to be mounted (`taajfs::Volume::mount`).
pub fn create<D: BlockDevice, C: Crypto>(inner: D, crypto: C, device_blocks: u64, keys: Keys, name: &str) -> Result<Sealed<D, C>, String> {
    if !COSTS.bounded() {
        return Err(String::from("the slot's costs are out of bounds"));
    }
    let mut sealed = Sealed::create_with_users(inner, crypto, device_blocks, &keys.master, keys.volume_id, name, &keys.wrap, COSTS, keys.salt)
        .map_err(|error| alloc::format!("making the encryption: {error:?}"))?;
    let id = keys.volume_id;
    drop(keys);
    let blocks = sealed.blocks();
    taajfs::format_encrypted(&mut sealed, blocks, id).map_err(|error| alloc::format!("making the encrypted TaajFS: {error}"))?;
    Ok(sealed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use crypto::{Ours as Chosen, Suite};
    use taajfs::seal::OpenError;
    use taajfs::{MemDevice, Volume};

    /// The crypto TheTaaJ's TaajCrypto is, on the host; random bytes
    /// from a counter.
    struct Host(u8);

    impl Crypto for Host {
        fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
            Chosen::chacha20poly1305_seal(key, &[0; 12], aad, data)
        }
        fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
            Chosen::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
        }
        fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
            Chosen::blake2b(out, key, data).unwrap();
        }
        fn random(&mut self, out: &mut [u8]) {
            for b in out {
                self.0 = self.0.wrapping_add(1);
                *b = self.0;
            }
        }
    }

    fn derive(password: &[u8], costs: &Costs, salt: &[u8; 16]) -> Option<[u8; 32]> {
        let mut out = [0u8; 32];
        let params = crypto::argon2::Params { passes: costs.passes, memory: costs.memory, lanes: costs.lanes };
        crypto::argon2::argon2id(params, password, salt, &[], &[], &mut out).ok()?;
        Some(out)
    }

    fn counting() -> impl FnMut(&mut [u8]) -> bool {
        let mut n = 0u8;
        move |out: &mut [u8]| {
            for b in out {
                n = n.wrapping_add(7);
                *b = n;
            }
            true
        }
    }

    #[test]
    fn the_costs_are_a_new_slot_s_and_bounded() {
        assert_eq!(COSTS, taajfs::slots::NEW_COSTS);
        assert!(COSTS.bounded());
        assert_eq!((COSTS.memory, COSTS.passes, COSTS.lanes), (64 * 1024, 3, 1));
    }

    #[test]
    fn keys_need_random_bytes_and_memory_and_are_made_before_anything() {
        let mut none = |_: &mut [u8]| false;
        assert_eq!(Keys::prepare(b"x", &mut none, &mut |_, _, _| Some([1; 32])).err(), Some(KeysError::NoRandom));
        let mut zeros = |out: &mut [u8]| {
            out.fill(0);
            true
        };
        assert_eq!(Keys::prepare(b"x", &mut zeros, &mut |_, _, _| Some([1; 32])).err(), Some(KeysError::NoRandom));
        assert_eq!(Keys::prepare(b"x", &mut counting(), &mut |_, _, _| None).err(), Some(KeysError::NoMemory));
        let mut asked = Vec::new();
        let keys = Keys::prepare(b"Tulip7grove", &mut counting(), &mut |password, costs, salt| {
            asked.push((password.to_vec(), *costs, *salt));
            Some([5; 32])
        })
        .unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].0.as_slice(), asked[0].1), (&b"Tulip7grove"[..], COSTS));
        assert_eq!(asked[0].2, keys.salt, "Argon2id ran with the slot's own salt");
        assert_ne!(keys.volume_id(), [0; 16]);
    }

    /// The installed disk's volume, made by `create` on a memory device:
    /// it opens with the first user's password as the file service opens
    /// it (`open_user`), holds what was written, and opens with no other
    /// password or name.
    #[test]
    fn the_volume_opens_with_the_user_s_password_and_no_other() {
        let blocks = 2048u64;
        let keys = Keys::prepare(b"Tulip7grove", &mut counting(), &mut derive).unwrap();
        let id = keys.volume_id();
        let sealed = create(MemDevice::new(blocks as u32), Host(1), blocks, keys, "ada").unwrap();
        let mut volume = Volume::mount(sealed).unwrap();
        volume.make_directory("etc").unwrap();
        volume.put("etc/users", b"ada:1000:admin:x\n").unwrap();
        let device = volume.into_device().into_inner();

        let opened = Sealed::open_user(device, Host(50), "ada", COSTS, |costs, salt| derive(b"Tulip7grove", costs, salt).unwrap()).map_err(|_| "ada's password did not open it").unwrap();
        assert_eq!(opened.volume_id(), id);
        let mut volume = Volume::mount(opened).unwrap();
        let file = volume.lookup("etc/users").unwrap();
        assert_eq!(volume.read_all(&file).unwrap(), b"ada:1000:admin:x\n");
        let device = volume.into_device().into_inner();

        let wrong = Sealed::open_user(device, Host(60), "ada", COSTS, |costs, salt| derive(b"tulip7grove", costs, salt).unwrap());
        let Err(OpenError::WrongKey(_)) = wrong.as_ref().map(|_| ()) else { panic!("another password opened it") };
    }

    #[test]
    fn a_device_too_small_or_a_user_of_no_name_is_refused() {
        let keys = Keys::prepare(b"Tulip7grove", &mut counting(), &mut |_, _, _| Some([3; 32])).unwrap();
        assert!(create(MemDevice::new(4), Host(1), 4, keys, "ada").is_err());
        let keys = Keys::prepare(b"Tulip7grove", &mut counting(), &mut |_, _, _| Some([3; 32])).unwrap();
        assert!(create(MemDevice::new(2048), Host(1), 2048, keys, "").is_err());
    }
}
