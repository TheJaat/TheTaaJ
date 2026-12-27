//! The system disk's lock (K109, k109-2; `docs/design/disk-encryption.md`):
//! an encrypted system disk with user slots, opened by a user's password
//! at the log-in, and its slots kept as users are made, changed and
//! removed.
//!
//! The file service serves two names of `idl/files_unlock.idl`.
//! - `files.unlock`: init's shell, which is the log-in, takes Unlock.
//! - `files.slots`: init's shell and an administrator's session take
//!   SlotAdd and SlotRemove.
//!
//! Both take State. The service decodes the messages (`protocols`). This
//! is what it does with them, tested on the host: the statuses, the
//! checks on a name and a password, and the changes to the slots. The
//! slots themselves are TaajFS's (`taajfs::slots`, `seal::Sealed`).
//!
//! Argon2id is given, as `derive`: it runs where the caller can afford
//! 64 MiB, and nothing here depends on how. It may find no 64 MiB to be
//! had at that moment (None): the answer is then MEMORY, never WRONG -
//! the log-in says to try again and the password is not counted against
//! the user - and nothing is opened or written with a key not derived.
//! The password is never kept: it goes to `derive`, and the caller wipes
//! its copy.

use taajfs::seal::{Crypto, OpenError, Sealed, VolumeKey};
use taajfs::slots::{Costs, NEW_COSTS};
use taajfs::{BlockDevice, Cache};

use crate::disk::DiskStore;

/// What every request is answered (`idl/files_unlock.idl`).
pub const OK: u8 = 0;
/// Not on this channel, or the disk is already unlocked.
pub const REFUSED: u8 = 1;
/// A wrong name or password: the same for both, after the same work.
pub const WRONG: u8 = 2;
/// The slots or the volume were changed or damaged (the log says which).
pub const DAMAGED: u8 = 3;
/// All 32 slots are in use.
pub const FULL: u8 = 4;
/// The last slot is never removed: no password would open the disk.
pub const LAST: u8 = 5;
/// No slot by that name.
pub const NO_SUCH: u8 = 6;
/// The disk is not encrypted with user slots.
pub const PLAIN: u8 = 7;
/// The disk is not unlocked yet.
pub const LOCKED: u8 = 8;
/// The disk failed the write.
pub const DISK: u8 = 9;
/// Not a name of 1 to 64 bytes, or a password of 1 to 1024.
pub const BAD: u8 = 10;
/// The password's Argon2id could not have its memory at that moment
/// (64 MiB of the service's): nothing opened or written; try again.
pub const MEMORY: u8 = 11;

/// State's answer: what the disk is.
pub const STATE_PLAIN: u8 = 0;
pub const STATE_LOCKED: u8 = 1;
pub const STATE_UNLOCKED: u8 = 2;

/// The longest name: a user's name (users-3) is shorter.
pub const NAME_MAX: usize = 64;
/// The longest password taken. Argon2id takes any length, but a message
/// that big is no password.
pub const PASSWORD_MAX: usize = 1024;

/// The status's words, for the log and the shell.
pub fn describe(status: u8) -> &'static str {
    match status {
        OK => "done",
        REFUSED => "not asked on this name, or the disk is already unlocked",
        WRONG => "wrong name or password",
        DAMAGED => "the disk's user slots are damaged or were changed",
        FULL => "every user slot is in use",
        LAST => "the last user slot is never removed",
        NO_SUCH => "no user slot by that name",
        PLAIN => "the disk is not encrypted",
        LOCKED => "the disk is locked until someone logs in",
        DISK => "the disk failed the write",
        BAD => "a name of 1 to 64 bytes and a password of 1 to 1024",
        MEMORY => "no memory for the password's check just now (64 MiB): try again",
        _ => "an answer this program does not know",
    }
}

/// Whether a request's name and password may be used. Each is refused
/// before any Argon2id work: nothing about the disk is told by it.
pub fn valid(name: &str, password: Option<&[u8]>) -> bool {
    (1..=NAME_MAX).contains(&name.len()) && !name.contains('\0') && password.is_none_or(|p| (1..=PASSWORD_MAX).contains(&p.len()))
}

/// What an open that failed is answered.
pub fn open_status(error: &OpenError) -> u8 {
    match error {
        OpenError::WrongKey(_) => WRONG,
        OpenError::NotEncrypted => PLAIN,
        OpenError::Damaged(_) => DAMAGED,
        OpenError::Device(_) => DISK,
    }
}

/// The locked disk opened by `name`'s `password`: the volume's device
/// unlocked, or the status and the device again for the next try. One
/// `derive` run whatever the name (`Sealed::try_open_user`), with a new
/// slot's costs for a name with no slot. A run that had no memory
/// (`derive` None, for a real slot's run or a name's with none alike) is
/// MEMORY whatever the open made of the key put in its place: so no
/// disk is ever opened by anything but a password's Argon2id, and a
/// user is not told "wrong" for the machine's want of memory.
pub fn unlock<D: BlockDevice, C: Crypto>(
    device: D,
    crypto: C,
    name: &str,
    password: &[u8],
    mut derive: impl FnMut(&[u8], &Costs, &[u8; 16]) -> Option<[u8; 32]>,
) -> Result<Sealed<D, C>, (u8, Option<&'static str>, D)> {
    if !valid(name, Some(password)) {
        return Err((BAD, None, device));
    }
    let mut short = false;
    let opened = Sealed::try_open_user(device, crypto, name, NEW_COSTS, |costs, salt| {
        derive(password, costs, salt).unwrap_or_else(|| {
            short = true;
            [0; 32]
        })
    });
    match opened {
        Ok(sealed) if short => Err((MEMORY, None, sealed.into_inner())),
        Ok(sealed) => Ok(sealed),
        Err((_, device)) if short => Err((MEMORY, None, device)),
        Err((error, device)) => {
            let why = match error {
                OpenError::Damaged(why) => Some(why),
                _ => None,
            };
            Err((open_status(&error), why, device))
        }
    }
}

/// The name in the file service's hold (K146) under which it keeps the
/// unlocked disk's key (k109key-1): `VolumeKey`'s bytes, the volume id
/// and the master key. init keeps a service's hold for that service's
/// process only, in memory: gone when the machine stops.
pub const KEPT_KEY: &str = "volume.key";

/// Why a key kept did not open the disk, and whether to forget it.
#[derive(Debug, PartialEq, Eq)]
pub struct NotReopened {
    pub why: &'static str,
    /// False only when the disk could not be read: the key may be right,
    /// and the next start tries it again. Every other refusal is final
    /// for this key - another disk, another master key, an older state.
    pub forget: bool,
}

/// The locked disk opened again with the key kept in the service's hold
/// (k109key-1): no password asked and no Argon2id run. On any refusal
/// the device is given back, and the service starts locked and asks for
/// a log-in as before - a wrong key never mounts anything
/// (`Sealed::try_open_user_with_key`). The key is never in `why`.
pub fn reopen<D: BlockDevice, C: Crypto>(device: D, crypto: C, kept: &[u8]) -> Result<Sealed<D, C>, (NotReopened, D)> {
    let Some(key) = VolumeKey::read(kept) else {
        return Err((NotReopened { why: "what is kept is not a key this service keeps", forget: true }, device));
    };
    Sealed::try_open_user_with_key(device, crypto, &key).map_err(|(error, device)| {
        let not = match error {
            OpenError::WrongKey(_) => NotReopened { why: "it is another disk's key", forget: true },
            OpenError::NotEncrypted => NotReopened { why: "the disk has no user slots", forget: true },
            OpenError::Damaged(why) => NotReopened { why, forget: true },
            OpenError::Device(_) => NotReopened { why: "the disk could not be read", forget: false },
        };
        (not, device)
    })
}

/// The key to keep in the hold once a log-in unlocked the disk, written
/// into `out` (`VolumeKey::write`), which the caller sends, then wipes.
/// False on a volume without user slots: nothing to keep.
pub fn key_to_keep<D: BlockDevice, C: Crypto>(sealed: &Sealed<D, C>, out: &mut [u8; VolumeKey::SIZE]) -> bool {
    match sealed.volume_key() {
        Some(key) => {
            key.write(out);
            true
        }
        None => false,
    }
}

/// `name`'s slot made, or its password changed: the master key wrapped
/// under `password`'s Argon2id with a new slot's costs and `salt` (new
/// and random, the caller's), and committed before the answer. A run
/// that had no memory (`derive` None) is MEMORY, and nothing is written:
/// the master key is never wrapped under a key not derived.
pub fn add_slot<D: BlockDevice, C: Crypto>(
    store: &mut DiskStore<Cache<Sealed<D, C>>>,
    name: &str,
    password: &[u8],
    salt: [u8; 16],
    derive: impl FnOnce(&[u8], &Costs, &[u8; 16]) -> Option<[u8; 32]>,
) -> u8 {
    if !valid(name, Some(password)) {
        return BAD;
    }
    if !store.device().device().has_user_slots() {
        return PLAIN;
    }
    let Some(mut wrap_key) = derive(password, &NEW_COSTS, &salt) else { return MEMORY };
    let changed = store.change_device(|cache| cache.device_mut().set_user_slot(name, &wrap_key, NEW_COSTS, salt), |cache| cache.device().user_slots_pending());
    wrap_key.fill(0);
    match changed {
        Ok(Ok(())) => OK,
        Ok(Err("every user slot is in use")) => FULL,
        Ok(Err(_)) => BAD,
        Err(_) => DISK,
    }
}

/// `name`'s slot removed, and committed before the answer. Never the
/// last.
pub fn remove_slot<D: BlockDevice, C: Crypto>(store: &mut DiskStore<Cache<Sealed<D, C>>>, name: &str) -> u8 {
    if !valid(name, None) {
        return BAD;
    }
    if !store.device().device().has_user_slots() {
        return PLAIN;
    }
    match store.change_device(|cache| cache.device_mut().remove_user_slot(name), |cache| cache.device().user_slots_pending()) {
        Ok(Ok(())) => OK,
        Ok(Err("no user slot by that name")) => NO_SUCH,
        Ok(Err(_)) => LAST,
        Err(_) => DISK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use alloc::rc::Rc;
    use alloc::vec::Vec;
    use core::cell::{Cell, RefCell};
    use taajfs::seal::Crypto;
    use taajfs::{format_encrypted, MemDevice, Volume};

    const ID: [u8; 16] = *b"fs-unlock-test!!";

    /// Not cryptography: the logic only. TaajFS's own tests seal with the
    /// real ciphers (taajfs/tests/slots.rs).
    #[derive(Clone)]
    struct Toy(Rc<Cell<u64>>);

    impl Crypto for Toy {
        fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
            let mut tag = [0u8; 16];
            for (i, byte) in data.iter_mut().enumerate() {
                *byte ^= key[i % 32];
                tag[i % 16] = tag[i % 16].wrapping_add(*byte).rotate_left(3);
            }
            for (i, byte) in aad.iter().enumerate() {
                tag[i % 16] ^= byte.wrapping_add(key[i % 32]);
            }
            tag
        }
        fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
            let mut copy = data.to_vec();
            for (i, byte) in copy.iter_mut().enumerate() {
                *byte ^= key[i % 32];
            }
            let mut again = copy.clone();
            if self.seal(key, aad, &mut again) != *tag {
                return false;
            }
            data.copy_from_slice(&copy);
            true
        }
        fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for &b in key.iter().chain([0xff].iter()).chain(data) {
                h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
            for (i, byte) in out.iter_mut().enumerate() {
                h = (h ^ i as u64).wrapping_mul(0x100_0000_01b3);
                *byte = (h >> 32) as u8;
            }
        }
        fn random(&mut self, out: &mut [u8]) {
            for byte in out {
                self.0.set(self.0.get().wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407));
                *byte = (self.0.get() >> 56) as u8;
            }
        }
    }

    fn toy() -> Toy {
        Toy(Rc::new(Cell::new(7)))
    }

    /// The stand-in Argon2id: the password and salt mixed; each run
    /// counted.
    fn derive_counting(runs: &Rc<RefCell<Vec<Costs>>>) -> impl FnMut(&[u8], &Costs, &[u8; 16]) -> Option<[u8; 32]> + '_ {
        move |password, costs, salt| {
            runs.borrow_mut().push(*costs);
            Some(key(password, salt))
        }
    }

    fn key(password: &[u8], salt: &[u8; 16]) -> [u8; 32] {
        let mut out = [0u8; 32];
        toy().blake2b(&mut out, salt, password);
        out
    }

    /// `derive` as a caller passes it: the stand-in, always had.
    fn had(password: &[u8], _: &Costs, salt: &[u8; 16]) -> Option<[u8; 32]> {
        Some(key(password, salt))
    }

    /// A locked disk of `blocks`, its first user `name`.
    fn locked(name: &str, password: &[u8]) -> MemDevice {
        let mut sealed = Sealed::create_with_users(MemDevice::new(1024), toy(), 1024, &[9; 32], ID, name, &key(password, &[1; 16]), NEW_COSTS, [1; 16]).unwrap();
        let total = sealed.blocks();
        format_encrypted(&mut sealed, total, ID).unwrap();
        let mut v = Volume::mount(sealed).unwrap();
        v.put("etc-note", b"inside").unwrap();
        v.into_device().into_inner()
    }

    fn mounted(sealed: Sealed<MemDevice, Toy>) -> DiskStore<Cache<Sealed<MemDevice, Toy>>> {
        DiskStore::mount(Cache::new(sealed, 64)).unwrap()
    }

    #[test]
    fn a_wrong_try_gives_the_device_back_and_the_right_one_opens_it() {
        let runs = Rc::new(RefCell::new(Vec::new()));
        let device = locked("ann", b"pw");
        let Err((WRONG, None, device)) = unlock(device, toy(), "ann", b"no", derive_counting(&runs)) else { panic!("a wrong password") };
        let Err((WRONG, None, device)) = unlock(device, toy(), "zed", b"pw", derive_counting(&runs)) else { panic!("an unknown name") };
        assert_eq!(runs.borrow().len(), 2, "one run each, the unknown name's too");
        assert!(runs.borrow().iter().all(|costs| *costs == NEW_COSTS));
        // Refused before any run: no name, a name too long, no password.
        let long = "n".repeat(NAME_MAX + 1);
        let Err((BAD, _, device)) = unlock(device, toy(), "", b"pw", derive_counting(&runs)) else { panic!() };
        let Err((BAD, _, device)) = unlock(device, toy(), &long, b"pw", derive_counting(&runs)) else { panic!() };
        let Err((BAD, _, device)) = unlock(device, toy(), "ann", b"", derive_counting(&runs)) else { panic!() };
        let Err((BAD, _, device)) = unlock(device, toy(), "ann", &[1; PASSWORD_MAX + 1], derive_counting(&runs)) else { panic!() };
        assert_eq!(runs.borrow().len(), 2);
        let sealed = unlock(device, toy(), "ann", b"pw", derive_counting(&runs)).ok().expect("the right password");
        let mut store = mounted(sealed);
        let mut out = [0u8; 16];
        assert_eq!(store.read("etc-note", 0, &mut out), Ok(6));
        assert_eq!(&out[..6], b"inside");
    }

    #[test]
    fn slots_are_added_changed_and_removed_through_the_store() {
        let sealed = unlock(locked("ann", b"pw"), toy(), "ann", b"pw", had).ok().unwrap();
        let mut store = mounted(sealed);
        // Held changes are committed with the slot: a file written and
        // not yet committed is there after.
        store.hold();
        store.write("held", 0, b"kept").unwrap();
        // Each OK is written before the answer: also a change right
        // after another, which needs a second commit (TheJat-WSL 174).
        let written = |store: &DiskStore<Cache<Sealed<MemDevice, Toy>>>| !store.device().device().user_slots_pending();
        assert_eq!(add_slot(&mut store, "bob", b"bobs", [2; 16], had), OK);
        assert!(written(&store));
        assert_eq!(add_slot(&mut store, "bob", b"", [2; 16], had), BAD);
        assert_eq!(remove_slot(&mut store, "zed"), NO_SUCH);
        assert_eq!(remove_slot(&mut store, "ann"), OK);
        assert!(written(&store));
        assert_eq!(remove_slot(&mut store, "bob"), LAST);
        // A changed password: the old one no longer opens it.
        assert_eq!(add_slot(&mut store, "bob", b"new", [3; 16], had), OK);
        assert!(written(&store));
        let device = store.into_device().into_device().into_inner();
        let Err((WRONG, _, device)) = unlock(device, toy(), "bob", b"bobs", had) else { panic!("the old password") };
        let Err((WRONG, _, device)) = unlock(device, toy(), "ann", b"pw", had) else { panic!("a removed user") };
        let sealed = unlock(device, toy(), "bob", b"new", had).ok().expect("the new password");
        let mut store = mounted(sealed);
        let mut out = [0u8; 8];
        assert_eq!(store.read("held", 0, &mut out), Ok(4));
        // Every slot: the 33rd is refused.
        for n in 1..taajfs::slots::SLOTS_MAX {
            assert_eq!(add_slot(&mut store, &alloc::format!("u{n}"), b"p", [n as u8; 16], had), OK);
        }
        assert_eq!(add_slot(&mut store, "one-more", b"p", [0; 16], had), FULL);
    }

    #[test]
    fn a_plain_disk_has_no_slots_and_no_lock() {
        let mut plain = MemDevice::new(256);
        taajfs::format_volume(&mut plain, 256).unwrap();
        let Err((PLAIN, None, _)) = unlock(plain, toy(), "ann", b"pw", had) else { panic!("a plain disk unlocked") };
        // A key's encrypted volume, served as an encrypted one: no slots.
        let mut sealed = Sealed::create(MemDevice::new(512), toy(), 512, &[3; 32], ID, "a key", &[0; 72]).unwrap();
        let total = sealed.blocks();
        format_encrypted(&mut sealed, total, ID).unwrap();
        let mut store = mounted(sealed);
        assert_eq!(add_slot(&mut store, "ann", b"pw", [1; 16], had), PLAIN);
        assert_eq!(remove_slot(&mut store, "ann"), PLAIN);
    }

    /// A restarted service (k109key-1): the key kept after the log-in's
    /// unlock opens the disk again with no run; whatever else is kept is
    /// refused, the device given back, and a password still opens it.
    #[test]
    fn the_key_kept_after_an_unlock_opens_the_disk_again_and_nothing_else_does() {
        let runs = Rc::new(RefCell::new(Vec::new()));
        let sealed = unlock(locked("ann", b"pw"), toy(), "ann", b"pw", derive_counting(&runs)).ok().expect("the password");
        let mut kept = [0u8; VolumeKey::SIZE];
        assert!(key_to_keep(&sealed, &mut kept));
        let device = mounted(sealed).into_device().into_device().into_inner();
        assert_eq!(runs.borrow().len(), 1);
        // Started again: opened with the key, no run.
        let sealed = reopen(device, toy(), &kept).ok().expect("the kept key");
        assert_eq!(runs.borrow().len(), 1, "no Argon2id run");
        let mut store = mounted(sealed);
        let mut out = [0u8; 16];
        assert_eq!(store.read("etc-note", 0, &mut out), Ok(6));
        assert_eq!(&out[..6], b"inside");
        // Its slots change as after a log-in.
        assert_eq!(add_slot(&mut store, "bob", b"b", [2; 16], had), OK);
        let device = store.into_device().into_device().into_inner();
        // Each wrong thing kept: refused, forgotten, the device back.
        let mut other_master = kept;
        other_master[20] ^= 1;
        let mut other_disk = kept;
        other_disk[1] ^= 1;
        let mut device = device;
        for (bytes, what) in [(&other_master[..], "another master key"), (&other_disk[..], "another disk's key"), (&kept[..10], "a piece of a key"), (&[][..], "nothing")] {
            let Err((not, back)) = reopen(device, toy(), bytes) else { panic!("{what} opened the disk") };
            assert!(not.forget, "{what}: forgotten");
            device = back;
        }
        // Then a log-in, as before: bob's new slot is there.
        assert!(unlock(device, toy(), "bob", b"b", derive_counting(&runs)).is_ok());
        // A disk with no user slots has no key to keep.
        let mut sealed = Sealed::create(MemDevice::new(512), toy(), 512, &[3; 32], ID, "a key", &[0; 72]).unwrap();
        let total = sealed.blocks();
        format_encrypted(&mut sealed, total, ID).unwrap();
        assert!(!key_to_keep(&sealed, &mut [0; VolumeKey::SIZE]));
        let Err((not, _)) = reopen(sealed.into_inner(), toy(), &kept) else { panic!("a disk with no user slots") };
        assert!(not.forget);
    }

    /// The newest commit's root not what was sealed there (one byte of
    /// its ciphertext), the older slot whole (taajfs-fallback-1). The key
    /// kept never opens an older state (k109key-1): its mount refuses,
    /// the device back, nothing written. A password's open decides, and
    /// takes the older slot, saying so.
    #[test]
    fn a_kept_key_never_mounts_an_older_state_and_a_password_may() {
        let sealed = unlock(locked("ann", b"pw"), toy(), "ann", b"pw", had).ok().expect("the password");
        let mut kept = [0u8; VolumeKey::SIZE];
        assert!(key_to_keep(&sealed, &mut kept));
        let mut v = Volume::mount(sealed).unwrap();
        v.put("newest", b"only in the newest commit").unwrap();
        let (root, generation) = (v.superblock().root_dir, v.superblock().generation);
        let mut device = v.into_device().into_inner();
        device.blocks[root as usize][100] ^= 1;
        let before = device.blocks.clone();
        // The key kept: the disk opens (the newest superblock's MAC holds),
        // the mount refuses and hands the device back.
        let sealed = reopen(device, toy(), &kept).ok().expect("the kept key opens the seal");
        let Err((cache, _)) = DiskStore::mount_newest(Cache::new(sealed, 64)) else { panic!("a kept key mounted an older state") };
        let device = cache.into_device().into_inner();
        assert!(device.blocks == before, "the refused mount wrote");
        // The password: the older slot, said.
        let sealed = unlock(device, toy(), "ann", b"pw", had).ok().expect("the password");
        let mut store = mounted(sealed);
        let said = store.fallen_back().expect("fell back").to_string();
        assert!(said.contains(&alloc::format!("(generation {generation}): its root's first block: block {root}")), "{said}");
        let mut out = [0u8; 16];
        assert_eq!(store.read("etc-note", 0, &mut out), Ok(6));
        assert!(store.read("newest", 0, &mut out).is_err());
        // The newest slot whole: the key kept mounts it as before.
        let sealed = unlock(locked("bob", b"pw"), toy(), "bob", b"pw", had).ok().unwrap();
        assert!(key_to_keep(&sealed, &mut kept));
        let device = mounted(sealed).into_device().into_device().into_inner();
        let sealed = reopen(device, toy(), &kept).ok().expect("the kept key");
        let store = DiskStore::mount_newest(Cache::new(sealed, 64)).ok().expect("the newest state");
        assert!(store.fallen_back().is_none());
    }

    #[test]
    fn every_status_has_words_of_its_own() {
        let all: Vec<&str> = (0..=MEMORY).map(describe).collect();
        for (i, words) in all.iter().enumerate() {
            assert!(!all[..i].contains(words), "{i}: {words}");
        }
        assert_eq!(describe(200), "an answer this program does not know");
    }

    /// Argon2id that found no memory (k109-repair-1): MEMORY, for a real
    /// name and an unknown one alike, the device given back, nothing
    /// opened - not even a slot whose key is the zeros put in the run's
    /// place - and the next try with memory opens it.
    #[test]
    fn a_run_with_no_memory_is_memory_never_wrong_and_opens_nothing() {
        let short = |_: &[u8], _: &Costs, _: &[u8; 16]| None;
        let device = locked("ann", b"pw");
        let Err((MEMORY, None, device)) = unlock(device, toy(), "ann", b"pw", short) else { panic!("the right password, no memory") };
        let Err((MEMORY, None, device)) = unlock(device, toy(), "zed", b"pw", short) else { panic!("an unknown name, no memory") };
        // A slot made under the zeros (what k109-2's `derive` gave on its
        // error path): the open it allows is still MEMORY, and the device
        // is given back whole.
        let sealed = unlock(device, toy(), "ann", b"pw", had).ok().unwrap();
        let mut store = mounted(sealed);
        let changed = store.change_device(|cache| cache.device_mut().set_user_slot("zero", &[0; 32], NEW_COSTS, [5; 16]), |cache| cache.device().user_slots_pending());
        assert!(matches!(changed, Ok(Ok(()))));
        let device = store.into_device().into_device().into_inner();
        let Err((MEMORY, None, device)) = unlock(device, toy(), "zero", b"anything", short) else { panic!("a zeros slot opened by a run with no memory") };
        let sealed = unlock(device, toy(), "ann", b"pw", had).ok().expect("with memory, the password opens it");
        let mut store = mounted(sealed);
        let mut out = [0u8; 16];
        assert_eq!(store.read("etc-note", 0, &mut out), Ok(6));
    }

    /// A slot change whose run found no memory writes nothing: the master
    /// key is never wrapped under a key not derived (k109-2's error path
    /// would have wrapped it under the zeros, which anyone holding the
    /// disk could unwrap).
    #[test]
    fn a_slot_change_with_no_memory_writes_nothing() {
        let sealed = unlock(locked("ann", b"pw"), toy(), "ann", b"pw", had).ok().unwrap();
        let mut store = mounted(sealed);
        let before = store.device().device().generation();
        assert_eq!(add_slot(&mut store, "bob", b"bobs", [2; 16], |_, _, _| None), MEMORY);
        assert_eq!(add_slot(&mut store, "ann", b"new", [3; 16], |_, _, _| None), MEMORY);
        assert_eq!(store.device().device().generation(), before, "nothing committed");
        assert_eq!(store.device().device().user_slots(), 1);
        assert!(!store.device().device().user_slots_pending());
        let device = store.into_device().into_device().into_inner();
        let Err((WRONG, _, device)) = unlock(device, toy(), "bob", b"bobs", had) else { panic!("bob was never added") };
        let Err((WRONG, _, device)) = unlock(device, toy(), "ann", b"new", had) else { panic!("ann's password unchanged") };
        unlock(device, toy(), "ann", b"pw", had).ok().expect("ann's old password");
    }
}
