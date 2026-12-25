//! The system disk's user key slots (K109, k109-1): an encrypted volume
//! whose master key each user's password opens, from a slot block in the
//! clear past the seal tree, which the superblock names.
//!
//! Argon2id is the caller's (TaajFS has none): here a stand-in `derive`
//! that counts its runs and records the costs it was asked for, so the
//! tests can say "one run per log-in, whatever the name" (TheJat-WSL's
//! review, point 3) and "never with costs read from a changed block"
//! (point 1).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crypto::{Ours, Suite};
use taajfs::device::MemDevice;
use taajfs::format::{block_check, Superblock, FEATURE_ENCRYPTED, FEATURE_USER_SLOTS, SUPER8_SIZE};
use taajfs::seal::{check_user_slots, Crypto, OpenError, Sealed, SlotsReport, VolumeKey};
use taajfs::slots::{self, Costs, SlotBlock, SLOTS_MAX};
use taajfs::{format_encrypted, Volume};

const ID: [u8; 16] = *b"system-disk-id!!";
const NEW: Costs = Costs { passes: 3, memory: 64 * 1024, lanes: 1 };
const DUMMY: Costs = Costs { passes: 3, memory: 64 * 1024, lanes: 1 };

#[derive(Clone)]
struct Test(Rc<Cell<u64>>);

impl Test {
    fn new() -> Test {
        Test(Rc::new(Cell::new(0x1234_5678_9abc_def1)))
    }
}

impl Crypto for Test {
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Ours::chacha20poly1305_seal(key, &[0; 12], aad, data)
    }
    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Ours::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
    }
    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
        Ours::blake2b(out, key, data).expect("1 to 64 bytes");
    }
    fn random(&mut self, out: &mut [u8]) {
        for chunk in out.chunks_mut(8) {
            let mut z = self.0.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
            self.0.set(z);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
        }
    }
}

/// The stand-in Argon2id: BLAKE2b of the password keyed by the salt and
/// costs; every run recorded.
#[derive(Default, Clone)]
struct Derive {
    runs: Rc<RefCell<Vec<Costs>>>,
}

impl Derive {
    fn key(password: &str, costs: &Costs, salt: &[u8; 16]) -> [u8; 32] {
        let mut key_input = salt.to_vec();
        key_input.extend_from_slice(&costs.passes.to_le_bytes());
        key_input.extend_from_slice(&costs.memory.to_le_bytes());
        key_input.extend_from_slice(&costs.lanes.to_le_bytes());
        let mut out = [0u8; 32];
        Ours::blake2b(&mut out, &key_input, password.as_bytes()).unwrap();
        out
    }

    fn runs(&self) -> Vec<Costs> {
        self.runs.borrow().clone()
    }
}

type Disk = Sealed<MemDevice, Test>;

trait CloneBlocks {
    fn clone_blocks(&self) -> MemDevice;
}

impl CloneBlocks for MemDevice {
    fn clone_blocks(&self) -> MemDevice {
        MemDevice { blocks: self.blocks.clone(), writes_left: None }
    }
}

fn salt(n: u8) -> [u8; 16] {
    [n; 16]
}

/// A new encrypted system disk of `blocks`, its first user `name`.
fn made(blocks: u32, name: &str, password: &str) -> Volume<Disk> {
    let mut c = Test::new();
    let mut master = [0u8; 32];
    c.random(&mut master);
    let key = Derive::key(password, &NEW, &salt(1));
    let mut sealed = Sealed::create_with_users(MemDevice::new(blocks), c, u64::from(blocks), &master, ID, name, &key, NEW, salt(1)).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    let v = Volume::mount(sealed).unwrap();
    assert!(v.encrypted());
    assert!(v.device().has_user_slots());
    v
}

/// The disk opened by `name` and `password`.
fn unlock(disk: MemDevice, name: &str, password: &str, derive: &Derive) -> Result<Disk, OpenError> {
    let runs = derive.runs.clone();
    Sealed::open_user(disk, Test::new(), name, DUMMY, move |costs, salt| {
        runs.borrow_mut().push(*costs);
        Derive::key(password, costs, salt)
    })
}

fn mounted(disk: MemDevice, name: &str, password: &str) -> Volume<Disk> {
    Volume::mount(unlock(disk, name, password, &Derive::default()).unwrap()).unwrap()
}

fn disk(v: Volume<Disk>) -> MemDevice {
    v.into_device().into_inner()
}

/// Committed until no slot change is left to write: at most two
/// commits (the first may only catch the other superblock up).
fn commit(v: &mut Volume<Disk>) {
    for _ in 0..2 {
        v.commit_superblock().unwrap();
        if !v.device().user_slots_pending() {
            return;
        }
    }
    panic!("a slot change still pending after two commits");
}

/// A user's slot added (or their password changed), committed.
fn set(v: &mut Volume<Disk>, name: &str, password: &str, n: u8) {
    set_costs(v, name, password, n, NEW);
}

fn set_costs(v: &mut Volume<Disk>, name: &str, password: &str, n: u8, costs: Costs) {
    let key = Derive::key(password, &costs, &salt(n));
    v.device_mut().set_user_slot(name, &key, costs, salt(n)).unwrap();
    commit(v);
}

fn raw(disk: &MemDevice) -> Vec<u8> {
    disk.blocks.iter().flat_map(|b| b.iter().copied()).collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// The superblock with the highest generation, and its number.
fn newest(disk: &MemDevice) -> (u32, Superblock) {
    let a = Superblock::parse(&disk.blocks[0]);
    let b = Superblock::parse(&disk.blocks[1]);
    if b.generation > a.generation { (1, b) } else { (0, a) }
}

#[test]
fn a_user_unlocks_the_disk_with_their_password_and_nothing_is_in_the_clear() {
    let mut v = made(2048, "ann", "sesame-ann");
    v.make_directory("etc").unwrap();
    v.put("etc/users", b"ann:1000:admin:$argon2id$...").unwrap();
    v.put("home-note.txt", b"plain words no thief may read").unwrap();
    let d = disk(v);
    // The feature is on both superblocks the volume wrote.
    let (_, sb) = newest(&d);
    assert_eq!(sb.features() & (FEATURE_ENCRYPTED | FEATURE_USER_SLOTS), FEATURE_ENCRYPTED | FEATURE_USER_SLOTS);
    // Nothing in the clear: not the files, not the user's name.
    let bytes = raw(&d);
    for clear in [&b"plain words no thief"[..], b"ann:1000", b"etc", b"sesame-ann", b"ann\0"] {
        assert!(!contains(&bytes, clear), "{:?} in the clear", String::from_utf8_lossy(clear));
    }
    // The right password: one Argon2id run, with the slot's costs.
    let derive = Derive::default();
    let mut v = Volume::mount(unlock(d.clone_blocks(), "ann", "sesame-ann", &derive).unwrap()).unwrap();
    assert_eq!(derive.runs(), vec![NEW]);
    let file = v.lookup("home-note.txt").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"plain words no thief may read");
    let mut sealed = v.into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // Not by a key: its slot 1 is the users' binding.
    assert!(matches!(Sealed::open(d.clone_blocks(), Test::new(), |_, _, _| Some([0; 32])), Err(OpenError::WrongKey(_))));
}

#[test]
fn a_wrong_password_and_an_unknown_name_are_refused_alike_after_one_run() {
    let mut v = made(1024, "ann", "sesame-ann");
    set(&mut v, "bob", "bobs-pass", 2);
    let d = disk(v);
    for (name, password, why) in [
        ("ann", "wrong", "a wrong password"),
        ("ann", "", "an empty password"),
        ("bob", "sesame-ann", "another user's password"),
        ("nobody", "sesame-ann", "an unknown name"),
        ("Ann", "sesame-ann", "a name in another case"),
        ("", "sesame-ann", "no name"),
    ] {
        let derive = Derive::default();
        let got = unlock(d.clone_blocks(), name, password, &derive);
        assert!(matches!(got, Err(OpenError::WrongKey(_))), "{why}: {:?}", got.err());
        assert_eq!(derive.runs().len(), 1, "{why}: one Argon2id run");
        assert_eq!(derive.runs()[0], if ["nobody", "Ann", ""].contains(&name) { DUMMY } else { NEW }, "{why}");
    }
    // Both users open it.
    for (name, password) in [("ann", "sesame-ann"), ("bob", "bobs-pass")] {
        let derive = Derive::default();
        assert!(unlock(d.clone_blocks(), name, password, &derive).is_ok(), "{name}");
        assert_eq!(derive.runs().len(), 1);
    }
}

#[test]
fn users_are_added_changed_and_removed_and_the_last_is_kept() {
    let mut v = made(1024, "ann", "one");
    set(&mut v, "bob", "two", 2);
    assert_eq!(v.device().user_slots(), 2);
    // A password changed: the old refused, the new opens.
    set(&mut v, "bob", "three", 3);
    assert_eq!(v.device().user_slots(), 2, "changed, not added");
    let d = disk(v);
    assert!(unlock(d.clone_blocks(), "bob", "two", &Derive::default()).is_err());
    assert!(unlock(d.clone_blocks(), "bob", "three", &Derive::default()).is_ok());
    // Removed: refused from then on; the other still opens.
    let mut v = mounted(d, "bob", "three");
    v.device_mut().remove_user_slot("ann").unwrap();
    assert_eq!(v.device_mut().remove_user_slot("ann"), Err("no user slot by that name"));
    commit(&mut v);
    // The last is never removed.
    assert!(v.device_mut().remove_user_slot("bob").is_err());
    assert_eq!(v.device().user_slots(), 1);
    // Nor its binding taken for a key's slot.
    assert!(v.device_mut().remove_key("users").is_err());
    assert!(v.device_mut().add_key("a key", &[0; 72]).is_err());
    let d = disk(v);
    assert!(unlock(d.clone_blocks(), "ann", "one", &Derive::default()).is_err());
    assert!(unlock(d.clone_blocks(), "bob", "three", &Derive::default()).is_ok());
}

#[test]
fn every_slot_fills_and_one_more_is_refused() {
    let mut v = made(1024, "u0", "p0");
    for n in 1..SLOTS_MAX {
        let key = Derive::key(&format!("p{n}"), &NEW, &salt(n as u8));
        v.device_mut().set_user_slot(&format!("u{n}"), &key, NEW, salt(n as u8)).unwrap();
    }
    commit(&mut v);
    assert_eq!(v.device().user_slots(), SLOTS_MAX);
    assert_eq!(v.device_mut().set_user_slot("one-more", &[1; 32], NEW, salt(1)), Err("every user slot is in use"));
    // Out-of-bounds costs are refused when set, too.
    assert!(v.device_mut().set_user_slot("u1", &[1; 32], Costs { lanes: 2, ..NEW }, salt(1)).is_err());
    let d = disk(v);
    for n in [0, 17, SLOTS_MAX - 1] {
        assert!(unlock(d.clone_blocks(), &format!("u{n}"), &format!("p{n}"), &Derive::default()).is_ok(), "u{n}");
    }
}

/// The binding's bytes in superblock `number`'s key slot 1.
fn binding_of(disk: &MemDevice, number: usize) -> slots::Binding {
    slots::Binding::from_bytes(disk.blocks[number][184 + 64..184 + 136].try_into().unwrap()).unwrap()
}

/// A superblock's slot 1 binding replaced, its CRCs set again as anyone
/// without the key can (the MAC cannot be).
fn forge_binding(disk: &mut MemDevice, number: usize, binding: &slots::Binding) {
    let block = &mut disk.blocks[number];
    if !Superblock::block_is_valid(block) {
        // Never written (a new volume's second): nothing to forge.
        return;
    }
    block[184 + 64..184 + 136].copy_from_slice(&binding.to_bytes());
    let check = block_check(&block[..SUPER8_SIZE - 4]);
    block[SUPER8_SIZE - 4..SUPER8_SIZE].copy_from_slice(&check.to_le_bytes());
    let at = taajfs::format::VOLUME_ID_AT + 16;
    let check = block_check(&block[..at]);
    block[at..at + 4].copy_from_slice(&check.to_le_bytes());
    assert!(Superblock::block_is_valid(block));
}

#[test]
fn an_older_slot_block_put_back_is_refused_before_any_run() {
    // Ann's old password, and Bob a user, at first; then Ann's changed
    // and Bob removed.
    let mut v = made(1024, "ann", "old");
    set(&mut v, "bob", "bobs", 2);
    let old = disk(v);
    let old_binding = binding_of(&old, newest(&old).0 as usize);
    let old_block = old.blocks[old_binding.place() as usize];
    let mut v = mounted(old.clone_blocks(), "ann", "old");
    set(&mut v, "ann", "new", 3);
    v.device_mut().remove_user_slot("bob").unwrap();
    v.commit_superblock().unwrap();
    let new = disk(v);
    // The old block put back over both places: not the superblock's.
    let mut back = new.clone_blocks();
    let places = binding_of(&new, newest(&new).0 as usize).places;
    for p in places {
        back.blocks[p as usize] = old_block;
    }
    for (name, password) in [("bob", "bobs"), ("ann", "old"), ("ann", "new")] {
        let derive = Derive::default();
        assert!(matches!(unlock(back.clone_blocks(), name, password, &derive), Err(OpenError::Damaged(_))), "{name}/{password}");
        assert!(derive.runs().is_empty(), "no Argon2id run for a block that is not the superblock's");
    }
    // And the superblocks' bindings forged to name the old block too:
    // it gets as far as a run, and the superblock's MAC refuses it.
    let mut forged = back.clone_blocks();
    for number in 0..2 {
        forge_binding(&mut forged, number, &slots::Binding { places, ..old_binding });
    }
    let derive = Derive::default();
    assert!(matches!(unlock(forged.clone_blocks(), "bob", "bobs", &derive), Err(OpenError::Damaged(_))));
    assert_eq!(derive.runs().len(), 1);
    // The old block with its generation made the current one's: its
    // hash is not the superblock's, so refused before any run. (Without
    // the hash check, its generation alone would pass.)
    let current = binding_of(&new, newest(&new).0 as usize);
    let mut regenerated = old_block;
    regenerated[12..20].copy_from_slice(&current.generation.to_le_bytes());
    let mut back = new.clone_blocks();
    for p in places {
        back.blocks[p as usize] = regenerated;
    }
    let derive = Derive::default();
    assert!(matches!(unlock(back, "bob", "bobs", &derive), Err(OpenError::Damaged(_))));
    assert!(derive.runs().is_empty(), "a block whose hash is not the superblock's: no run");
    // Only the newest superblock forged, to name the old block put in
    // the spare place; the other superblock whole, naming the current
    // block. The forged one is tried first (its generation), so Bob's
    // removed slot opens the key - and then the superblock its MAC
    // chooses names another block: refused. Without that last check,
    // a removed user would be let in.
    let (number, _) = newest(&new);
    let mut forged = new.clone_blocks();
    let spare = current.places[usize::from(1 - current.current)];
    forged.blocks[spare as usize] = old_block;
    let mut sc = Test::new();
    let old_hash = slots::hash(&mut sc, &old_block);
    let names_old = slots::Binding { places: current.places, current: 1 - current.current, generation: old_binding.generation, hash: old_hash };
    forge_binding(&mut forged, number as usize, &names_old);
    let other = 1 - number as usize;
    assert!(Superblock::block_is_valid(&forged.blocks[other]), "the other superblock is a whole one");
    let derive = Derive::default();
    let got = unlock(forged.clone_blocks(), "bob", "bobs", &derive);
    assert!(matches!(got, Err(OpenError::Damaged(_))), "a removed user let in: {:?}", got.as_ref().err());
    assert_eq!(derive.runs().len(), 1);
    // Ann's new password, the same disk: the forged superblock names a
    // block where her slot holds the old one, so it is refused too, but
    // the disk is not lost: a superblock put right opens it.
    assert!(unlock(forged.clone_blocks(), "ann", "new", &Derive::default()).is_err());
    assert!(unlock(new.clone_blocks(), "ann", "new", &Derive::default()).is_ok());
    // The whole disk put back is an older disk, as K184 says.
    assert!(unlock(old.clone_blocks(), "bob", "bobs", &Derive::default()).is_ok());
}

#[test]
fn costs_out_of_bounds_in_a_changed_block_are_never_run() {
    let v = made(1024, "ann", "sesame");
    let d = disk(v);
    let (number, _) = newest(&d);
    let binding = binding_of(&d, number as usize);
    let mut c = Test::new();
    for costs in [
        Costs { memory: 4 * 1024 * 1024, ..NEW },
        Costs { passes: u32::MAX, ..NEW },
        Costs { lanes: 255, ..NEW },
        Costs { passes: 0, ..NEW },
    ] {
        // The slot block changed and the superblock's binding forged to
        // it: all a disk thief can do without the key.
        let mut changed = d.clone_blocks();
        let mut block = SlotBlock::parse(&changed.blocks[binding.place() as usize]).unwrap();
        block.slots[0].costs = costs;
        let bytes = block.to_block(&mut c, &[0; 32]);
        changed.blocks[binding.place() as usize] = bytes;
        let hash = slots::hash(&mut c, &bytes);
        for n in 0..2 {
            forge_binding(&mut changed, n, &slots::Binding { hash, ..binding });
        }
        let derive = Derive::default();
        let got = unlock(changed, "ann", "sesame", &derive);
        assert!(matches!(got, Err(OpenError::Damaged(why)) if why.contains("out of bounds")), "{costs:?}");
        assert_eq!(derive.runs(), vec![DUMMY], "{costs:?}: only the dummy's costs run");
    }
}

#[test]
fn a_cut_at_any_write_of_a_slot_change_leaves_the_old_password_or_the_new() {
    let v = made(1024, "ann", "old");
    let start = disk(v);
    // How many writes the change takes.
    let mut whole = start.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let mut v = mounted(whole, "ann", "old");
    set(&mut v, "ann", "new", 5);
    let mut d = disk(v);
    let total = usize::MAX - d.writes_left.take().unwrap();
    assert!(total >= 2, "the slot block and a superblock at least");
    let (mut olds, mut news) = (0, 0);
    for allowed in 0..=total {
        let mut cut = start.clone_blocks();
        cut.writes_left = Some(allowed);
        let mut v = mounted(cut, "ann", "old");
        let key = Derive::key("new", &NEW, &salt(5));
        v.device_mut().set_user_slot("ann", &key, NEW, salt(5)).unwrap();
        // Up to two commits, as `commit` does, stopping at the first error.
        for _ in 0..2 {
            if v.commit_superblock().is_err() || !v.device().user_slots_pending() {
                break;
            }
        }
        let mut cut = disk(v);
        cut.writes_left = None;
        let old = unlock(cut.clone_blocks(), "ann", "old", &Derive::default()).is_ok();
        let new = unlock(cut.clone_blocks(), "ann", "new", &Derive::default()).is_ok();
        assert!(old != new, "cut after {allowed} of {total}: exactly one password opens it (old {old}, new {new})");
        olds += usize::from(old);
        news += usize::from(new);
        // And the volume opened is sound.
        let password = if old { "old" } else { "new" };
        let mut sealed = unlock(cut, "ann", password, &Derive::default()).unwrap();
        let report = taajfs::check::check(&mut sealed).unwrap();
        assert!(report.problems.is_empty(), "cut after {allowed}: {:?}", report.problems);
    }
    assert!(olds > 0 && news > 0, "both outcomes seen: {olds} old, {news} new");
}

#[test]
fn a_full_volume_and_a_shrunk_one_keep_their_slot_block_whole() {
    // Full: written until there is no room; the slots untouched.
    let mut v = made(1024, "ann", "sesame");
    let mut n = 0;
    while v.put(&format!("fill-{n}"), &vec![n as u8; 40_000]).is_ok() {
        n += 1;
    }
    assert!(n > 10, "some files went in before it was full");
    let d = disk(v);
    let mut v = mounted(d, "ann", "sesame");
    assert!(v.lookup("fill-3").is_ok());
    // Shrunk: the slot block moves with the seal tree, inside the old end.
    for name in (0..n).map(|k| format!("fill-{k}")) {
        let _ = v.delete(&name);
    }
    v.put("kept.txt", b"kept through the shrink").unwrap();
    let old = v.superblock().total_blocks;
    let old_end = v.device().device_end();
    let target = old - 300;
    assert!(target <= v.device().shrink_limit());
    v.resize(target).unwrap();
    assert!(v.device().device_end() <= u64::from(old), "the tree and the slot block inside the old end");
    assert!(v.device().device_end() < old_end);
    let d = disk(v);
    let binding = binding_of(&d, newest(&d).0 as usize);
    assert!(binding.places.iter().all(|&p| p >= u64::from(target) && p < u64::from(old)), "{binding:?}");
    // fsck's check: the older superblock names the old places, the newer
    // the moved ones; both sound.
    let report = clean_slots(&d);
    assert_ne!(report.bindings[0].unwrap().places, report.bindings[1].unwrap().places, "{report:?}");
    assert_eq!(report.notes.len(), 1, "the older superblock, from before the shrink: {report:?}");
    assert!(report.notes[0].contains("from before a resize"), "{report:?}");
    let mut v = mounted(d.clone_blocks(), "ann", "sesame");
    assert_eq!(v.superblock().total_blocks, target);
    let file = v.lookup("kept.txt").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"kept through the shrink");
    let mut sealed = v.into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // A user added after the shrink: in the moved block.
    let mut v = Volume::mount(sealed).unwrap();
    set(&mut v, "bob", "bobs", 2);
    let d = disk(v);
    assert!(unlock(d.clone_blocks(), "bob", "bobs", &Derive::default()).is_ok());
    assert!(unlock(d, "ann", "sesame", &Derive::default()).is_ok());
}

#[test]
fn a_disk_with_user_slots_grows_and_its_slot_block_moves_past_the_new_seal_tree() {
    let mut v = made(1024, "ann", "sesame");
    set(&mut v, "bob", "bobs", 2);
    v.put("kept.txt", b"kept through the grow").unwrap();
    let old = v.superblock().total_blocks;
    let old_end = v.device().device_end();
    let mut d = disk(v);
    d.blocks.resize(2048, [0u8; taajfs::format::BLOCK_SIZE]);
    let mut v = mounted(d, "ann", "sesame");
    // The slot block's two places are past the old tree: a grow must
    // lie past them too.
    assert_eq!(u64::from(v.device().grow_least()), old_end);
    let target = 1700;
    v.resize(target).unwrap();
    assert!(v.device().device_end() <= 2048);
    let d = disk(v);
    let binding = binding_of(&d, newest(&d).0 as usize);
    assert!(binding.places.iter().all(|&p| p >= u64::from(target) + 2 && p < 2048), "{binding:?}");
    assert!(binding.places.iter().all(|&p| p > old_end), "{binding:?} after the old end {old_end}");
    clean_slots(&d);
    // Both users still open it; the file is there; a fsck is clean.
    assert!(unlock(d.clone_blocks(), "bob", "bobs", &Derive::default()).is_ok());
    let mut v = mounted(d, "ann", "sesame");
    assert_eq!(v.superblock().total_blocks, target);
    assert!(target > old);
    let file = v.lookup("kept.txt").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"kept through the grow");
    let mut sealed = v.into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // A user added after the grow: in the moved block.
    let mut v = Volume::mount(sealed).unwrap();
    set(&mut v, "cat", "cats", 3);
    let d = disk(v);
    assert!(unlock(d.clone_blocks(), "cat", "cats", &Derive::default()).is_ok());
    assert!(unlock(d, "ann", "sesame", &Derive::default()).is_ok());
}

#[test]
fn a_disk_with_no_user_slots_is_not_opened_by_a_name() {
    // A plain volume: not encrypted.
    let mut plain = MemDevice::new(256);
    taajfs::format_volume(&mut plain, 256).unwrap();
    assert!(matches!(unlock(plain, "ann", "x", &Derive::default()), Err(OpenError::NotEncrypted)));
    // A key's encrypted volume (K184's): not by a name either.
    let mut c = Test::new();
    let master = [3u8; 32];
    let mut sealed = Sealed::create(MemDevice::new(512), c.clone(), 512, &master, ID, "a key", &[0; 72]).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    v.put("x", b"y").unwrap();
    let d = v.into_device().into_inner();
    let derive = Derive::default();
    assert!(matches!(unlock(d, "ann", "x", &derive), Err(OpenError::NotEncrypted)));
    assert!(derive.runs().is_empty());
    // Too small a device, bad costs, no name: refused at once.
    assert!(Sealed::create_with_users(MemDevice::new(8), Test::new(), 8, &master, ID, "ann", &[1; 32], NEW, salt(1)).is_err());
    assert!(Sealed::create_with_users(MemDevice::new(512), Test::new(), 512, &master, ID, "ann", &[1; 32], Costs { lanes: 4, ..NEW }, salt(1)).is_err());
    assert!(Sealed::create_with_users(MemDevice::new(512), Test::new(), 512, &master, ID, "", &[1; 32], NEW, salt(1)).is_err());
    assert!(Sealed::create_with_users(MemDevice::new(512), Test::new(), 512, &master, [0; 16], "ann", &[1; 32], NEW, salt(1)).is_err());
}


#[test]
fn a_file_service_tells_a_locked_disk_and_tries_again_with_the_same_device() {
    let mut v = made(1024, "ann", "sesame");
    v.put("x", b"y").unwrap();
    let mut d = disk(v);
    assert!(taajfs::seal::holds_user_slots(&mut d));
    // Wrong, then right, on one device: it comes back with each error.
    let derive = Derive::default();
    let runs = derive.runs.clone();
    let wrong = Sealed::try_open_user(d, Test::new(), "ann", DUMMY, |costs, salt| {
        runs.borrow_mut().push(*costs);
        Derive::key("not it", costs, salt)
    });
    let Err((OpenError::WrongKey(_), d)) = wrong else { panic!("a wrong password opened it") };
    let unknown = Sealed::try_open_user(d, Test::new(), "zed", DUMMY, |costs, salt| Derive::key("sesame", costs, salt));
    let Err((OpenError::WrongKey(_), d)) = unknown else { panic!("an unknown name opened it") };
    let sealed = Sealed::try_open_user(d, Test::new(), "ann", DUMMY, |costs, salt| Derive::key("sesame", costs, salt));
    let mut v = Volume::mount(sealed.ok().expect("the right password")).unwrap();
    let file = v.lookup("x").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"y");
    assert_eq!(derive.runs().len(), 1);
    // A plain volume and an empty device hold none.
    let mut plain = MemDevice::new(256);
    taajfs::format_volume(&mut plain, 256).unwrap();
    assert!(!taajfs::seal::holds_user_slots(&mut plain));
    assert!(!taajfs::seal::holds_user_slots(&mut MemDevice::new(16)));
    // Nor a key's encrypted volume.
    let mut sealed = Sealed::create(MemDevice::new(512), Test::new(), 512, &[3; 32], ID, "a key", &[0; 72]).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    let mut keyed = Volume::mount(sealed).unwrap().into_device().into_inner();
    assert!(!taajfs::seal::holds_user_slots(&mut keyed));
}

#[test]
fn after_slot_changes_in_a_row_a_newest_superblock_gone_bad_opens_the_older_state() {
    // TheJat-WSL 174, point 1: every slot block either superblock names
    // stays on the disk - also when a second change in a row is cut
    // between its slot block and its superblock. The newest superblock's
    // sector then goes bad: the older state must open.
    let passwords = ["one", "two", "three"];
    let mut v = made(1024, "ann", "one");
    set(&mut v, "ann", "two", 2);
    let start = disk(v);
    let mut whole = start.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let mut v = mounted(whole, "ann", "two");
    set(&mut v, "ann", "three", 3);
    let mut d = disk(v);
    let total = usize::MAX - d.writes_left.take().unwrap();
    for allowed in 0..=total {
        let mut cut = start.clone_blocks();
        cut.writes_left = Some(allowed);
        let mut v = mounted(cut, "ann", "two");
        let key = Derive::key("three", &NEW, &salt(3));
        v.device_mut().set_user_slot("ann", &key, NEW, salt(3)).unwrap();
        for _ in 0..2 {
            if v.commit_superblock().is_err() || !v.device().user_slots_pending() {
                break;
            }
        }
        let mut cut = disk(v);
        cut.writes_left = None;
        // Both superblocks' slot blocks are there.
        for number in 0..2 {
            let b = binding_of(&cut, number);
            let copy = &cut.blocks[usize::try_from(b.place()).unwrap()];
            assert_eq!(slots::hash(&mut Test::new(), copy), b.hash, "cut after {allowed} of {total}: superblock {number}'s slot block is there");
        }
        // And fsck's check finds nothing wrong at any cut.
        clean_slots(&cut);
        let (newest_number, _) = newest(&cut);
        let mut rotten = cut.clone_blocks();
        rotten.blocks[newest_number as usize].fill(0);
        let opened: Vec<&str> = passwords.iter().copied().filter(|p| unlock(rotten.clone_blocks(), "ann", p, &Derive::default()).is_ok()).collect();
        // Its key opens. (Not checked here: whether the older superblock's
        // tree is still whole - the volume's matter, not the slots'.)
        assert_eq!(opened.len(), 1, "cut after {allowed} of {total}, then the newest superblock lost: one older state opens (opened by {opened:?})");
    }
}

#[test]
fn a_change_waits_one_commit_only_while_the_other_superblock_is_behind() {
    let mut v = made(1024, "ann", "one");
    // Mounted afresh: the first change is written by the first commit
    // when both superblocks name the same copy, else by the second.
    set(&mut v, "bob", "b", 2);
    let key = Derive::key("c", &NEW, &salt(3));
    v.device_mut().set_user_slot("cat", &key, NEW, salt(3)).unwrap();
    v.commit_superblock().unwrap();
    assert!(v.device().user_slots_pending(), "right after a change, the other superblock is behind: the next one waits");
    v.commit_superblock().unwrap();
    assert!(!v.device().user_slots_pending(), "written by the second commit");
    // A commit of nothing between changes catches it up: then one commit.
    v.commit_superblock().unwrap();
    let key = Derive::key("d", &NEW, &salt(4));
    v.device_mut().set_user_slot("dan", &key, NEW, salt(4)).unwrap();
    v.commit_superblock().unwrap();
    assert!(!v.device().user_slots_pending());
    let d = disk(v);
    for (name, password) in [("ann", "one"), ("bob", "b"), ("cat", "c"), ("dan", "d")] {
        assert!(unlock(d.clone_blocks(), name, password, &Derive::default()).is_ok(), "{name}");
    }
}

#[test]
fn a_name_with_no_slot_takes_as_long_as_a_real_slot_made_at_other_costs() {
    // TheJat-WSL 174, point 2: slots at costs other than the dummy's.
    let older = Costs { passes: 2, memory: 16 * 1024, lanes: 1 };
    assert_ne!(older, DUMMY);
    let mut v = made(1024, "ann", "one");
    set_costs(&mut v, "ann", "one", 2, older);
    set_costs(&mut v, "bob", "two", 3, older);
    let d = disk(v);
    for name in ["nobody", "Ann", "", "someone else"] {
        let derive = Derive::default();
        assert!(matches!(unlock(d.clone_blocks(), name, "x", &derive), Err(OpenError::WrongKey(_))), "{name}");
        assert_eq!(derive.runs(), vec![older], "{name:?}: one run, at a real slot's costs, not the dummy's");
    }
}

#[test]
fn a_newest_superblock_with_a_bad_mac_opens_at_the_older_one_with_no_second_run_and_its_slots_kept() {
    // TheJat-WSL 177: a newest superblock gone bad but still looking whole
    // before the key (only its MAC broken) must not lock its users out.
    let mut v = made(1024, "ann", "a");
    set(&mut v, "bob", "b", 2);
    set(&mut v, "cat", "c", 3);
    // The last change: bob removed.
    v.device_mut().remove_user_slot("bob").unwrap();
    commit(&mut v);
    let d = disk(v);
    let (newest_number, _) = newest(&d);
    let older = binding_of(&d, 1 - newest_number as usize);
    let newer = binding_of(&d, newest_number as usize);
    assert_ne!(older, newer, "the two superblocks name two copies");
    let mut rotten = d.clone_blocks();
    // A byte of its MAC (bytes 456 to 488 of the block).
    rotten.blocks[newest_number as usize][460] ^= 0x01;
    // ann's slot unwraps the master key from the newest copy: one run,
    // and the volume opens at the older superblock.
    let derive = Derive::default();
    let opened = unlock(rotten.clone_blocks(), "ann", "a", &derive);
    assert!(opened.is_ok(), "ann is not locked out: {:?}", opened.as_ref().err());
    assert_eq!(derive.runs().len(), 1, "no second Argon2id run");
    let sealed = opened.unwrap();
    assert!(sealed.user_slots_pending(), "the newer slots are to be written again");
    assert_eq!(sealed.user_slots(), 2, "the newer copy's slots: ann and cat, bob still removed");
    // bob, removed by the change whose superblock went bad, stays out.
    let derive = Derive::default();
    assert!(unlock(rotten.clone_blocks(), "bob", "b", &derive).is_err(), "a removed user is not brought back");
    assert_eq!(derive.runs().len(), 1);
    // A wrong password: one run, refused, as on a whole disk.
    let derive = Derive::default();
    assert!(unlock(rotten.clone_blocks(), "ann", "wrong", &derive).is_err());
    assert_eq!(derive.runs().len(), 1);
    // Mounted and committed: the slots are written again, and the disk
    // opens as a whole one, for ann and cat, never bob.
    let mut v = Volume::mount(sealed).unwrap();
    commit(&mut v);
    assert!(!v.device().user_slots_pending());
    let d = disk(v);
    for (name, password, opens) in [("ann", "a", true), ("cat", "c", true), ("bob", "b", false)] {
        let derive = Derive::default();
        assert_eq!(unlock(d.clone_blocks(), name, password, &derive).is_ok(), opens, "{name} after the repair");
        assert_eq!(derive.runs().len(), 1, "{name}: one run");
    }
}

/// fsck's check of the slot block (K109): with no key, it must be clean.
fn clean_slots(disk: &MemDevice) -> SlotsReport {
    let report = check_user_slots(&mut disk.clone_blocks(), &mut Test::new()).expect("a disk with user slots");
    assert!(report.is_clean(), "{:?}", report.problems);
    assert!(!report.macs_checked);
    report
}

/// A superblock changed as anyone without the key can: its CRCs set again
/// (its MAC cannot be).
fn forge(disk: &mut MemDevice, number: usize, change: impl FnOnce(&mut [u8])) {
    let block = &mut disk.blocks[number];
    change(&mut block[..]);
    let check = block_check(&block[..SUPER8_SIZE - 4]);
    block[SUPER8_SIZE - 4..SUPER8_SIZE].copy_from_slice(&check.to_le_bytes());
    let at = taajfs::format::VOLUME_ID_AT + 16;
    let check = block_check(&block[..at]);
    block[at..at + 4].copy_from_slice(&check.to_le_bytes());
    assert!(Superblock::block_is_valid(block));
}

/// The copy a superblock names replaced by `bytes`, and the binding's
/// hash forged to match, as anyone without the key can.
fn forge_copy(disk: &mut MemDevice, number: usize, bytes: &[u8; 4096]) {
    let mut binding = binding_of(disk, number);
    disk.blocks[usize::try_from(binding.place()).unwrap()] = *bytes;
    binding.hash = slots::hash(&mut Test::new(), bytes);
    forge_binding(disk, number, &binding);
}

fn problems(disk: &MemDevice) -> Vec<String> {
    check_user_slots(&mut disk.clone_blocks(), &mut Test::new()).expect("a disk with user slots").problems
}

fn says(problems: &[String], words: &str) -> bool {
    problems.iter().any(|p| p.contains(words))
}

#[test]
fn fsck_checks_a_sound_slot_block_and_with_the_key_its_macs() {
    // A plain volume and an encrypted one with a key: no slot block.
    let mut plain = MemDevice::new(256);
    taajfs::format_volume(&mut plain, 256).unwrap();
    assert_eq!(check_user_slots(&mut plain, &mut Test::new()), None);
    let mut v = made(1024, "ann", "a");
    // Fresh: one superblock written, one slot.
    let report = clean_slots(&disk_of(&mut v));
    assert_eq!(report.slots, 1);
    set(&mut v, "bob", "b", 2);
    set(&mut v, "cat", "c", 3);
    let d = disk(v);
    let report = clean_slots(&d);
    assert_eq!(report.slots, 3);
    let (newest_number, _) = newest(&d);
    assert_eq!(report.newest, newest_number as usize);
    assert_eq!(report.bindings[newest_number as usize], Some(binding_of(&d, newest_number as usize)));
    assert!(report.bindings.iter().all(Option::is_some));
    // Opened: the MACs checked too.
    let mut sealed = unlock(d.clone_blocks(), "bob", "b", &Derive::default()).unwrap();
    let opened = sealed.check_user_slots().unwrap();
    assert!(opened.macs_checked && opened.is_clean(), "{opened:?}");
    assert_eq!(opened.slots, 3);
    // A volume with a key's slot, not users': None, open or not.
    let mut keyed = Sealed::create(MemDevice::new(512), Test::new(), 512, &[7; 32], ID, "key-file", &[1; 72]).unwrap();
    let total = keyed.blocks();
    format_encrypted(&mut keyed, total, ID).unwrap();
    assert_eq!(keyed.check_user_slots(), None);
    assert_eq!(check_user_slots(&mut keyed.into_inner(), &mut Test::new()), None);
}

/// The disk of a mounted volume, copied, the volume kept.
fn disk_of(v: &mut Volume<Disk>) -> MemDevice {
    v.device().inner_ref().clone_blocks()
}

#[test]
fn fsck_finds_each_kind_of_damage_to_the_slot_block() {
    let mut v = made(1024, "ann", "a");
    set(&mut v, "bob", "b", 2);
    set(&mut v, "cat", "c", 3);
    let d = disk(v);
    let (newest_number, _) = newest(&d);
    let n = newest_number as usize;
    let place = usize::try_from(binding_of(&d, n).place()).unwrap();

    // One byte of the copy changed: not the one named.
    let mut bad = d.clone_blocks();
    bad.blocks[place][100] ^= 1;
    let found = problems(&bad);
    assert!(says(&found, "is not the one it names"), "{found:?}");
    assert_eq!(found.len(), 1, "{found:?}");

    // The copy unreadable as slots, the hash forged to match.
    let mut bad = d.clone_blocks();
    forge_copy(&mut bad, n, &[0u8; 4096]);
    assert!(says(&problems(&bad), "not a slot block"), "{:?}", problems(&bad));

    // Changed slots, the hash forged: costs out of bounds, a tag twice,
    // bytes set past the last slot, a generation the binding does not
    // name, and no slot at all - each said.
    let block = SlotBlock::parse(&d.blocks[place]).unwrap();
    let mut changed = block.clone();
    changed.slots[1].costs.memory = 4 * 1024 * 1024;
    changed.slots[2].tag = changed.slots[0].tag;
    let mut bytes = changed.to_block(&mut Test::new(), &[0; 32]);
    bytes[24 + 3 * 124 + 5] = 9;
    let mut bad = d.clone_blocks();
    forge_copy(&mut bad, n, &bytes);
    let found = problems(&bad);
    assert!(says(&found, "slot 1's Argon2id costs are out of bounds"), "{found:?}");
    assert!(says(&found, "slots 0 and 2 have one tag"), "{found:?}");
    assert!(says(&found, "bytes past its 3 slots are not zeros"), "{found:?}");
    assert_eq!(found.len(), 3, "{found:?}");
    let mut bad = d.clone_blocks();
    forge_copy(&mut bad, n, &SlotBlock { generation: block.generation + 5, slots: block.slots.clone() }.to_block(&mut Test::new(), &[0; 32]));
    assert!(says(&problems(&bad), &format!("is generation {}, not the {} it names", block.generation + 5, block.generation)), "{:?}", problems(&bad));
    let mut bad = d.clone_blocks();
    forge_copy(&mut bad, n, &SlotBlock { generation: block.generation, slots: Vec::new() }.to_block(&mut Test::new(), &[0; 32]));
    assert!(says(&problems(&bad), "holds no slot"), "{:?}", problems(&bad));

    // The binding's places not after the seal tree.
    let mut bad = d.clone_blocks();
    let mut moved = binding_of(&d, n);
    moved.places = [moved.places[0] - 10, moved.places[1] - 10];
    forge_binding(&mut bad, n, &moved);
    assert!(says(&problems(&bad), "not the two blocks after the seal tree"), "{:?}", problems(&bad));
    // Past the device's end.
    let mut bad = d.clone_blocks();
    let mut past = binding_of(&d, n);
    past.places = [5000, 5001];
    forge_binding(&mut bad, n, &past);
    assert!(says(&problems(&bad), "past the device's end"), "{:?}", problems(&bad));
    // A binding that does not read (spare bytes set).
    let mut bad = d.clone_blocks();
    forge(&mut bad, n, |b| b[184 + 64 + 71] = 1);
    assert!(says(&problems(&bad), "its binding of the slot block does not read"), "{:?}", problems(&bad));
    // The users' key slot without the feature, and the feature without it.
    let mut bad = d.clone_blocks();
    forge(&mut bad, n, |b| b[184] = b'U');
    assert!(says(&problems(&bad), "lacks the user-slots feature") || says(&problems(&bad), "key slot 1 is not the users'"), "{:?}", problems(&bad));
    // The older superblock naming a newer copy than the newest.
    let mut bad = d.clone_blocks();
    let mut ahead = binding_of(&d, 1 - n);
    ahead.generation = binding_of(&d, n).generation + 1;
    forge_binding(&mut bad, 1 - n, &ahead);
    assert!(says(&problems(&bad), "the older, names a newer slot block"), "{:?}", problems(&bad));

    // The older superblock's copy (the fallback) changed, its hash forged:
    // with no key, only the structure is checked, and it holds; opened,
    // its MAC does not.
    let older_place = usize::try_from(binding_of(&d, 1 - n).place()).unwrap();
    let older = SlotBlock::parse(&d.blocks[older_place]).unwrap();
    let mut bad = d.clone_blocks();
    forge_copy(&mut bad, 1 - n, &older.to_block(&mut Test::new(), &[1; 32]));
    clean_slots(&bad);
    let mut sealed = unlock(bad, "ann", "a", &Derive::default()).unwrap();
    let opened = sealed.check_user_slots().unwrap();
    assert!(opened.macs_checked);
    assert_eq!(opened.problems.len(), 1, "{opened:?}");
    assert!(says(&opened.problems, &format!("superblock {}: the copy at {older_place}: its MAC does not hold", if n == 0 { 'B' } else { 'A' })), "{opened:?}");
}

// ---- the key kept across a file service's restart (k109key-1) --------

/// The disk's key as the file service keeps it in its hold: opened by
/// `name` and `password`, `volume_key`'s bytes.
fn kept_bytes(disk: &MemDevice, name: &str, password: &str) -> [u8; VolumeKey::SIZE] {
    let sealed = unlock(disk.clone_blocks(), name, password, &Derive::default()).unwrap();
    let key = sealed.volume_key().expect("a volume with user slots has a key to keep");
    assert_eq!(key.volume_id(), ID);
    let mut out = [0u8; VolumeKey::SIZE];
    key.write(&mut out);
    out
}

fn reopen(disk: MemDevice, kept: &[u8]) -> Result<Disk, (OpenError, MemDevice)> {
    let key = VolumeKey::read(kept).expect("a kept key's bytes");
    Sealed::try_open_user_with_key(disk, Test::new(), &key)
}

#[test]
fn a_kept_key_opens_the_disk_again_with_no_password_and_its_slots_still_change() {
    let mut v = made(1024, "ann", "a");
    v.put("note", b"read after the restart").unwrap();
    set(&mut v, "bob", "b", 2);
    let d = disk(v);
    let kept = kept_bytes(&d, "ann", "a");
    // Opened with it: no Argon2id run (there is no derive to run), the
    // files and the slots there.
    let sealed = reopen(d.clone_blocks(), &kept).ok().expect("the kept key opens the disk");
    assert!(sealed.has_user_slots());
    assert_eq!(sealed.user_slots(), 2);
    let mut v = Volume::mount(sealed).unwrap();
    let file = v.lookup("note").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"read after the restart");
    // Slots change as after a password's open: cat added, bob removed.
    set(&mut v, "cat", "c", 3);
    v.device_mut().remove_user_slot("bob").unwrap();
    commit(&mut v);
    v.put("note2", b"written after").unwrap();
    let d = disk(v);
    clean_slots(&d);
    for (name, password, opens) in [("ann", "a", true), ("cat", "c", true), ("bob", "b", false)] {
        assert_eq!(unlock(d.clone_blocks(), name, password, &Derive::default()).is_ok(), opens, "{name}");
    }
    // A password changed, a user removed: the master key is the same, so
    // the key kept still opens (as the running service could).
    let sealed = reopen(d.clone_blocks(), &kept).ok().expect("the key outlives slot changes");
    let mut v = Volume::mount(sealed).unwrap();
    let file = v.lookup("note2").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"written after");
    // The key itself is on the disk nowhere.
    assert!(!contains(&raw(&d), &kept[1 + 16..]), "the master key in the clear on the disk");
}

#[test]
fn a_kept_key_that_is_not_this_disks_is_refused_and_the_device_given_back() {
    let d = disk(made(1024, "ann", "a"));
    let kept = kept_bytes(&d, "ann", "a");
    // Another master key for this disk's id (a disk made again with the
    // same id): no MAC holds.
    let mut other = kept;
    other[1 + 16] ^= 1;
    let Err((OpenError::Damaged(_), back)) = reopen(d.clone_blocks(), &other) else { panic!("another master key opened the disk") };
    // The device is given back whole: the password opens it then.
    assert!(unlock(back, "ann", "a", &Derive::default()).is_ok());
    // Another disk's key: its volume id differs - refused before any MAC.
    let mut elsewhere = kept;
    elsewhere[1] ^= 1;
    assert!(matches!(reopen(d.clone_blocks(), &elsewhere), Err((OpenError::WrongKey(_), _))), "another disk's key");
    // Bytes that are not a key this version writes.
    assert!(VolumeKey::read(&kept[..VolumeKey::SIZE - 1]).is_none(), "too short");
    assert!(VolumeKey::read(&[kept.as_slice(), &[0]].concat()).is_none(), "too long");
    let mut later = kept;
    later[0] = VolumeKey::VERSION + 1;
    assert!(VolumeKey::read(&later).is_none(), "another version");
    assert!(VolumeKey::read(&[]).is_none(), "nothing kept");
    // A disk with no user slots: no key to keep, and none opens it.
    let mut sealed = Sealed::create(MemDevice::new(1024), Test::new(), 1024, &[3; 32], ID, "k", &[0; 72]).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    assert!(sealed.volume_key().is_none());
    let plain = Volume::mount(sealed).unwrap().into_device().into_inner();
    assert!(matches!(reopen(plain, &kept), Err((OpenError::NotEncrypted, _))));
}

#[test]
fn a_kept_key_never_opens_an_older_state_where_a_password_would_fall_back() {
    // As TheJat-WSL 177's test: the newest superblock's MAC broken. A
    // password opens the older superblock (one rotten sector must not
    // lock users out); the kept key does not - the service asks for a
    // password, whose open decides.
    let mut v = made(1024, "ann", "a");
    set(&mut v, "bob", "b", 2);
    v.device_mut().remove_user_slot("bob").unwrap();
    commit(&mut v);
    let d = disk(v);
    let kept = kept_bytes(&d, "ann", "a");
    let (n, _) = newest(&d);
    let mut rotten = d.clone_blocks();
    rotten.blocks[n as usize][460] ^= 0x01;
    assert!(unlock(rotten.clone_blocks(), "ann", "a", &Derive::default()).is_ok(), "a password falls back");
    assert!(matches!(reopen(rotten.clone_blocks(), &kept), Err((OpenError::Damaged(_), _))), "the kept key does not");
    // The newest superblock's slot block changed (its hash forged so the
    // older one's copy is read): refused too.
    let place = usize::try_from(binding_of(&d, n as usize).place()).unwrap();
    let mut changed = d.clone_blocks();
    changed.blocks[place][24 + 28] ^= 1;
    assert!(reopen(changed, &kept).is_err(), "a changed slot block");
    // The whole disk still opens with it.
    assert!(reopen(d.clone_blocks(), &kept).is_ok());
    // A commit with no slot change: both superblocks name one copy, so
    // the older one's MAC alone decides which state opens. The newest's
    // MAC broken: a password opens the older state; the key does not.
    let mut v = Volume::mount(reopen(d.clone_blocks(), &kept).ok().unwrap()).unwrap();
    v.put("later", b"in the newest state only").unwrap();
    v.commit_superblock().unwrap();
    let d = disk(v);
    let (n, _) = newest(&d);
    assert_eq!(binding_of(&d, 0), binding_of(&d, 1), "both superblocks name one copy");
    let mut rotten = d.clone_blocks();
    rotten.blocks[n as usize][460] ^= 0x01;
    assert!(unlock(rotten.clone_blocks(), "ann", "a", &Derive::default()).is_ok(), "a password falls back");
    assert!(matches!(reopen(rotten, &kept), Err((OpenError::Damaged(_), _))), "the kept key opens no older state");
}

/// A disk whose block `bad` cannot be read (a sector gone, a driver
/// restarting): every other read and write as `MemDevice`'s.
struct Unreadable {
    disk: MemDevice,
    bad: u32,
}

impl taajfs::BlockDevice for Unreadable {
    fn read_block(&mut self, number: u32, buffer: &mut taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        if number == self.bad {
            return Err(taajfs::DeviceError::new("unreadable"));
        }
        self.disk.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u32, buffer: &taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        self.disk.write_block(number, buffer)
    }
    fn flush(&mut self) -> Result<(), taajfs::DeviceError> {
        Ok(())
    }
}

#[test]
fn a_whole_image_copied_before_the_key_was_kept_and_written_back_is_refused() {
    // k109key-2: an earlier copy of the whole disk, written back while
    // the machine runs, then fs made to restart. Its MACs hold under the
    // same master key; only the generation the key was kept at tells it.
    let mut v = made(1024, "ann", "a");
    v.put("note", b"first").unwrap();
    let early = disk(v);
    // Unlocked later, after more commits: the key kept then.
    let mut v = mounted(early.clone_blocks(), "ann", "a");
    v.put("note", b"second").unwrap();
    v.put("more", b"later").unwrap();
    let late = disk(v);
    let kept = kept_bytes(&late, "ann", "a");
    let floor = VolumeKey::read(&kept).unwrap().generation();
    assert_eq!(floor, newest(&late).1.generation, "kept at the newest generation");
    assert!(newest(&early).1.generation < floor);
    // The early image: refused with the key, opened by the password.
    assert!(matches!(reopen(early.clone_blocks(), &kept), Err((OpenError::Damaged(_), _))), "an earlier image opened with the key");
    assert!(unlock(early.clone_blocks(), "ann", "a", &Derive::default()).is_ok());
    // The disk as it was kept, and newer: opened.
    assert!(reopen(late.clone_blocks(), &kept).is_ok());
    let mut v = Volume::mount(reopen(late.clone_blocks(), &kept).ok().unwrap()).unwrap();
    v.put("newer", b"x").unwrap();
    // A key taken from this mount after its commits carries the newer
    // generation (fs keeps it again after each): the late image is now
    // older than it, and refused.
    let again = v.device().volume_key().unwrap();
    assert_eq!(again.generation(), newest(&disk_ref(&v)).1.generation);
    let mut rekept = [0u8; VolumeKey::SIZE];
    again.write(&mut rekept);
    let newer = disk(v);
    assert!(reopen(newer, &rekept).is_ok());
    assert!(matches!(reopen(late, &rekept), Err((OpenError::Damaged(_), _))), "the image from the first keep, after the second");
}

/// The disk under a mounted volume, copied.
fn disk_ref(v: &Volume<Disk>) -> MemDevice {
    v.device().inner_ref().clone_blocks()
}

#[test]
fn a_slot_block_that_cannot_be_read_is_a_disk_error_not_damage() {
    // k109key-2: the newest superblock's slot block unreadable. A read
    // error keeps the key (fs tries it at its next start); damage does not.
    let mut v = made(1024, "ann", "a");
    set(&mut v, "bob", "b", 2);
    let d = disk(v);
    let kept = kept_bytes(&d, "ann", "a");
    let (n, _) = newest(&d);
    let place = u32::try_from(binding_of(&d, n as usize).place()).unwrap();
    let key = VolumeKey::read(&kept).unwrap();
    let opened = Sealed::try_open_user_with_key(Unreadable { disk: d.clone_blocks(), bad: place }, Test::new(), &key);
    assert!(matches!(opened, Err((OpenError::Device(_), _))), "the newest copy unreadable: {:?}", opened.as_ref().err().map(|e| &e.0));
    // Both copies unreadable: a password's open says Device too.
    let other = u32::try_from(binding_of(&d, 1 - n as usize).place()).unwrap();
    assert_ne!(other, place);
    let mut both = d.clone_blocks();
    both.blocks[other as usize].fill(0xAA);
    let opened = Sealed::try_open_user(Unreadable { disk: both, bad: place }, Test::new(), "ann", DUMMY, |c, s| Derive::key("a", c, s));
    assert!(matches!(opened, Err((OpenError::Device(_), _))), "{:?}", opened.as_ref().err().map(|e| &e.0));
    // Readable again: the key opens.
    assert!(reopen(d, &kept).is_ok());
}

// ---- fsck's repair of the slot block (k109-repair-1) ------------------

/// A disk of three users, a file, and both superblocks naming two copies.
fn three_users() -> MemDevice {
    let mut v = made(1024, "ann", "a");
    v.put("note", b"kept through the repair").unwrap();
    set(&mut v, "bob", "b", 2);
    set(&mut v, "cat", "c", 3);
    disk(v)
}

/// What a repaired disk must be: its slot block clean with no key and
/// with it, both copies sound, three slots, each password opening it,
/// the volume clean and its file whole.
fn repaired_whole(d: &MemDevice, what: &str) {
    let report = check_user_slots(&mut d.clone_blocks(), &mut Test::new()).unwrap();
    assert!(report.is_clean(), "{what}: {:?}", report.problems);
    assert!(report.bindings.iter().all(Option::is_some), "{what}: both superblocks name a copy");
    for (name, password) in [("ann", "a"), ("bob", "b"), ("cat", "c")] {
        let mut sealed = unlock(d.clone_blocks(), name, password, &Derive::default()).unwrap_or_else(|e| panic!("{what}: {name}: {e:?}"));
        let opened = sealed.check_user_slots().unwrap();
        assert!(opened.macs_checked && opened.is_clean(), "{what}: {opened:?}");
        assert_eq!(opened.slots, 3, "{what}");
        let report = taajfs::check::check(&mut sealed).unwrap();
        assert!(report.problems.is_empty(), "{what}: {:?}", report.problems);
    }
    let mut v = mounted(d.clone_blocks(), "cat", "c");
    let file = v.lookup("note").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"kept through the repair", "{what}");
}

/// `d` opened by bob, its slot block written again; the commits it took.
fn rewrite(d: &MemDevice) -> (MemDevice, u32) {
    let mut v = mounted(d.clone_blocks(), "bob", "b");
    let before = v.device().generation();
    assert_eq!(v.rewrite_user_slots().unwrap(), true);
    assert!(!v.device().user_slots_pending());
    let after = v.device().generation();
    (disk(v), after - before)
}

#[test]
fn fsck_repair_writes_the_slot_block_again_from_each_damage_a_password_still_opens() {
    let d = three_users();
    let (n, _) = newest(&d);
    let n = n as usize;
    let older_place = usize::try_from(binding_of(&d, 1 - n).place()).unwrap();
    // Sound already: written again all the same. The older superblock
    // names the older copy, so the first commit catches it up and the
    // second writes the new copy where neither then names one.
    let (sound, commits) = rewrite(&d);
    repaired_whole(&sound, "sound");
    assert_eq!(commits, 2);
    // Both superblocks naming one copy (just after a catch-up): one commit.
    let mut v = mounted(d.clone_blocks(), "bob", "b");
    v.commit_superblock().unwrap();
    let caught_up = disk(v);
    assert_eq!(binding_of(&caught_up, 0), binding_of(&caught_up, 1));
    let (once, commits) = rewrite(&caught_up);
    repaired_whole(&once, "caught up");
    assert_eq!(commits, 1);

    let older = SlotBlock::parse(&d.blocks[older_place]).unwrap();
    let damages: Vec<(&str, Box<dyn Fn(&mut MemDevice)>)> = vec![
        ("the older copy's byte changed", Box::new(move |bad: &mut MemDevice| bad.blocks[older_place][100] ^= 1)),
        ("the older copy under another key, its hash forged", Box::new(move |bad: &mut MemDevice| forge_copy(bad, 1 - n, &older.to_block(&mut Test::new(), &[1; 32])))),
        ("the older superblock's binding unreadable", Box::new(move |bad: &mut MemDevice| forge(bad, 1 - n, |b| b[184 + 64 + 71] = 1))),
        (
            "the older superblock naming a newer copy",
            Box::new(move |bad: &mut MemDevice| {
                let mut ahead = binding_of(bad, 1 - n);
                ahead.generation = binding_of(bad, n).generation + 1;
                forge_binding(bad, 1 - n, &ahead);
            }),
        ),
        ("the older copy zeroed", Box::new(move |bad: &mut MemDevice| bad.blocks[older_place] = [0; 4096])),
    ];
    for (what, damage) in damages {
        let mut bad = d.clone_blocks();
        damage(&mut bad);
        let mut opened = unlock(bad.clone_blocks(), "bob", "b", &Derive::default()).unwrap();
        assert!(!opened.check_user_slots().unwrap().is_clean(), "{what}: the damage is found before the repair");
        let (fixed, commits) = rewrite(&bad);
        assert!((1..=2).contains(&commits), "{what}: {commits} commits");
        repaired_whole(&fixed, what);
        // Written by this open: the newest copy is a new generation.
        let (m, _) = newest(&fixed);
        assert!(binding_of(&fixed, m as usize).generation > binding_of(&d, n).generation, "{what}");
    }
}

#[test]
fn a_repair_of_a_disk_with_no_slot_block_writes_nothing() {
    let mut keyed = Sealed::create(MemDevice::new(512), Test::new(), 512, &[7; 32], ID, "key-file", &[1; 72]).unwrap();
    let total = keyed.blocks();
    format_encrypted(&mut keyed, total, ID).unwrap();
    let mut v = Volume::mount(keyed).unwrap();
    let before = disk_ref(&v);
    assert_eq!(v.rewrite_user_slots().unwrap(), false);
    assert_eq!(disk_ref(&v).blocks, before.blocks, "nothing written");
    let mut plain = MemDevice::new(256);
    taajfs::format_volume(&mut plain, 256).unwrap();
    let mut v = Volume::mount(plain).unwrap();
    assert_eq!(v.rewrite_user_slots().unwrap(), false);
}

#[test]
fn a_repair_through_the_block_cache_reaches_the_slot_block() {
    // The file service's stack: the cache over the sealed disk.
    let d = three_users();
    let (n, _) = newest(&d);
    let older_place = usize::try_from(binding_of(&d, 1 - n as usize).place()).unwrap();
    let mut bad = d.clone_blocks();
    bad.blocks[older_place][7] ^= 1;
    let sealed = unlock(bad, "ann", "a", &Derive::default()).unwrap();
    let mut v = Volume::mount(taajfs::Cache::new(sealed, 64)).unwrap();
    assert_eq!(v.rewrite_user_slots().unwrap(), true);
    let mut cache = v.into_device();
    let after = taajfs::BlockDevice::check_own_slots(&mut cache).expect("the cache passes the check on");
    assert!(after.is_clean() && after.macs_checked, "{after:?}");
    repaired_whole(&cache.into_device().into_inner(), "through the cache");
}

#[test]
fn a_cut_at_any_write_of_a_slot_repair_leaves_a_disk_every_password_opens() {
    let d = three_users();
    let (n, _) = newest(&d);
    let older_place = usize::try_from(binding_of(&d, 1 - n as usize).place()).unwrap();
    let mut bad = d.clone_blocks();
    bad.blocks[older_place][100] ^= 1;
    // How many writes the repair takes.
    let mut whole = bad.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let mut v = mounted(whole, "bob", "b");
    v.rewrite_user_slots().unwrap();
    let mut done = disk(v);
    let total = usize::MAX - done.writes_left.take().unwrap();
    assert!(total >= 3, "two superblocks and a copy at least: {total}");
    let mut repaired = 0;
    for allowed in 0..=total {
        let mut cut = bad.clone_blocks();
        cut.writes_left = Some(allowed);
        let mut v = mounted(cut, "bob", "b");
        let _ = v.rewrite_user_slots();
        let mut cut = disk(v);
        cut.writes_left = None;
        for (name, password) in [("ann", "a"), ("bob", "b"), ("cat", "c")] {
            let mut sealed = unlock(cut.clone_blocks(), name, password, &Derive::default()).unwrap_or_else(|e| panic!("cut after {allowed} of {total}: {name}: {e:?}"));
            let report = taajfs::check::check(&mut sealed).unwrap();
            assert!(report.problems.is_empty(), "cut after {allowed}: {:?}", report.problems);
        }
        if check_user_slots(&mut cut.clone_blocks(), &mut Test::new()).unwrap().is_clean() {
            repaired += 1;
            repaired_whole(&cut, &format!("cut after {allowed}"));
        }
    }
    assert!(repaired >= 1, "the whole repair leaves it clean");
}
