//! Per-user keys on an encrypted volume (K184, k184-2): a directory given
//! a user's key, and every file made in it, has its data sealed with that
//! key - readable and writable only while it is loaded, reported as
//! Locked (never as damage) while it is not; everything else, names and
//! sizes included, under the volume's key as before.

use std::cell::Cell;
use std::rc::Rc;

use crypto::{Ours, Suite};
use taajfs::device::{BlockDevice, MemDevice};
use taajfs::format::{FEATURE_USER_KEYS, TYPE_DIR};
use taajfs::seal::{Crypto, Sealed, WRAPPED_SIZE};
use taajfs::{format_encrypted, format_encrypted_with, Error, Volume};

const ID: [u8; 16] = *b"userkeys-vol-id!";
const KEY_NAME: &str = "test key";
const WRAPPING: [u8; 32] = [7; 32];
const ANN: u16 = 1001;
const BOB: u16 = 1002;
const ANN_KEY: [u8; 32] = [0xA1; 32];
const BOB_KEY: [u8; 32] = [0xB0; 32];

#[derive(Clone)]
struct Test(Rc<Cell<u64>>);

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

fn wrap(crypto: &mut Test, master: &[u8; 32]) -> [u8; WRAPPED_SIZE] {
    let mut out = [0u8; WRAPPED_SIZE];
    crypto.random(&mut out[..24]);
    let mut key = [0u8; 32];
    Ours::blake2b(&mut key, &WRAPPING, &out[..24]).unwrap();
    out[24..56].copy_from_slice(master);
    let tag = Ours::chacha20poly1305_seal(&key, &[0; 12], b"TaajFS master key", &mut out[24..56]);
    out[56..].copy_from_slice(&tag);
    out
}

fn unwrap(wrapped: &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    Ours::blake2b(&mut key, &WRAPPING, &wrapped[..24]).unwrap();
    let mut master: [u8; 32] = wrapped[24..56].try_into().unwrap();
    let tag: [u8; 16] = wrapped[56..].try_into().unwrap();
    Ours::chacha20poly1305_open(&key, &[0; 12], b"TaajFS master key", &mut master, &tag).ok()?;
    Some(master)
}

type Disk = Sealed<MemDevice, Test>;

fn crypto() -> Test {
    Test(Rc::new(Cell::new(0x1234_5678_9abc_def1)))
}

/// A new encrypted volume, with per-user keys if `user_keys`.
fn made(crypto: &Test, user_keys: bool) -> Volume<Disk> {
    let mut c = crypto.clone();
    let mut master = [0u8; 32];
    c.random(&mut master);
    let wrapped = wrap(&mut c, &master);
    let mut sealed = Sealed::create(MemDevice::new(2048), c, 2048, &master, ID, KEY_NAME, &wrapped).unwrap();
    let total = sealed.blocks();
    if user_keys {
        sealed.start_user_keys().unwrap();
        format_encrypted_with(&mut sealed, total, ID, FEATURE_USER_KEYS).unwrap();
    } else {
        format_encrypted(&mut sealed, total, ID).unwrap();
    }
    Volume::mount(sealed).unwrap()
}

fn remounted(crypto: &Test, v: Volume<Disk>) -> Volume<Disk> {
    let disk = v.into_device().into_inner();
    let sealed = Sealed::open(disk, crypto.clone(), |name, _, wrapped| (name == KEY_NAME).then(|| unwrap(wrapped)).flatten()).unwrap();
    Volume::mount(sealed).unwrap()
}

fn read(v: &mut Volume<Disk>, path: &str) -> Result<Vec<u8>, Error> {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let file = v.list_in(dir)?.into_iter().find(|f| f.name == name).ok_or(Error::NotFound)?;
    v.read_all(&file)
}

fn raw(v: &Volume<Disk>) -> Vec<u8> {
    v.device().inner_ref().blocks.iter().flat_map(|b| b.iter().copied()).collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// ann's home with her key, a file in it (big enough for data blocks,
/// and a small one that would otherwise be inline), and a public file.
fn homes(crypto: &Test) -> Volume<Disk> {
    let mut v = made(crypto, true);
    assert!(v.has_user_keys());
    v.device_mut().add_user_key(ANN, &ANN_KEY);
    v.make_directory("home").unwrap();
    v.make_directory("home/ann").unwrap();
    v.set_key("home/ann", ANN).unwrap();
    v.put("home/ann/diary.txt", &b"ann's diary, page one. ".repeat(400)).unwrap();
    v.put("home/ann/note", b"short and keyed").unwrap();
    v.make_directory("home/ann/sub").unwrap();
    v.put("home/ann/sub/deep", &b"deep in ann's home ".repeat(300)).unwrap();
    v.put("public.txt", &b"anyone may read this ".repeat(300)).unwrap();
    v
}

#[test]
fn a_keyed_directory_seals_its_files_with_the_users_key_and_they_open_only_while_it_is_loaded() {
    let crypto = crypto();
    let mut v = homes(&crypto);
    assert_eq!(v.metadata("home/ann").unwrap().key, ANN);
    assert_eq!(v.metadata("home/ann/diary.txt").unwrap().key, ANN, "a file made in it takes its key");
    assert_eq!(v.metadata("home/ann/sub").unwrap().key, ANN, "so does a directory");
    assert_eq!(v.metadata("home/ann/sub/deep").unwrap().key, ANN);
    assert_eq!(v.metadata("public.txt").unwrap().key, 0);
    assert_eq!(v.metadata("home").unwrap().key, 0);
    assert_eq!(read(&mut v, "home/ann/note").unwrap(), b"short and keyed");

    // ann logs out: her key let go, and what is cached forgotten.
    assert!(v.device_mut().remove_user_key(ANN));
    v.device_mut().forget_cached();
    assert!(matches!(read(&mut v, "home/ann/diary.txt"), Err(Error::Locked)));
    assert!(matches!(read(&mut v, "home/ann/note"), Err(Error::Locked)), "a small keyed file is not inline");
    assert!(matches!(read(&mut v, "home/ann/sub/deep"), Err(Error::Locked)));
    assert!(matches!(v.write_at("home/ann/diary.txt", 0, b"overwritten"), Err(Error::Locked)));
    assert!(matches!(v.put("home/ann/new", b"by someone else"), Err(Error::Locked)), "nothing is made in it sealed with another key");
    // Names, sizes and the rest of the volume: as before.
    let names: Vec<String> = v.list_in("home/ann").unwrap().into_iter().map(|f| f.name).collect();
    assert_eq!(names.len(), 3);
    assert_eq!(v.metadata("home/ann/diary.txt").unwrap().size, 23 * 400);
    assert_eq!(read(&mut v, "public.txt").unwrap(), b"anyone may read this ".repeat(300));
    v.put("public2.txt", b"still writable").unwrap();

    // A wrong key does not open them; hers does again.
    v.device_mut().add_user_key(ANN, &BOB_KEY);
    v.device_mut().forget_cached();
    assert!(read(&mut v, "home/ann/diary.txt").is_err());
    v.device_mut().add_user_key(ANN, &ANN_KEY);
    v.device_mut().forget_cached();
    assert_eq!(read(&mut v, "home/ann/diary.txt").unwrap(), b"ann's diary, page one. ".repeat(400));
    v.write_at("home/ann/diary.txt", 0, b"ANN'S").unwrap();
    assert!(read(&mut v, "home/ann/diary.txt").unwrap().starts_with(b"ANN'S diary"));
}

#[test]
fn across_a_remount_the_keys_hold_and_the_volume_key_alone_opens_nothing_of_hers() {
    let crypto = crypto();
    let v = homes(&crypto);
    let mut v = remounted(&crypto, v);
    assert!(v.has_user_keys());
    // Mounted with the volume's key only: names, not her data.
    assert_eq!(v.metadata("home/ann/diary.txt").unwrap().key, ANN);
    assert!(matches!(read(&mut v, "home/ann/diary.txt"), Err(Error::Locked)));
    assert_eq!(read(&mut v, "public.txt").unwrap(), b"anyone may read this ".repeat(300));
    v.device_mut().add_user_key(ANN, &ANN_KEY);
    assert_eq!(read(&mut v, "home/ann/sub/deep").unwrap(), b"deep in ann's home ".repeat(300));
    // The disk holds none of it in the clear.
    let bytes = raw(&v);
    for clear in [&b"ann's diary"[..], b"short and keyed", b"deep in ann", b"anyone may read"] {
        assert!(!contains(&bytes, clear), "{:?} is on the disk in the clear", String::from_utf8_lossy(clear));
    }
}

#[test]
fn a_users_blocks_are_sealed_with_their_key_not_the_volumes() {
    // Ann's blocks open with her key and not without it; bob's key, loaded
    // too, opens only his: each user's data key is their own.
    let crypto = crypto();
    let mut v = homes(&crypto);
    v.device_mut().add_user_key(BOB, &BOB_KEY);
    v.make_directory("home/bob").unwrap();
    v.set_key("home/bob", BOB).unwrap();
    v.put("home/bob/plans", &b"bob's plans ".repeat(500)).unwrap();
    v.device_mut().remove_user_key(ANN);
    v.device_mut().forget_cached();
    assert!(matches!(read(&mut v, "home/ann/diary.txt"), Err(Error::Locked)));
    assert_eq!(read(&mut v, "home/bob/plans").unwrap(), b"bob's plans ".repeat(500));
    v.device_mut().remove_user_key(BOB);
    v.device_mut().forget_cached();
    assert!(matches!(read(&mut v, "home/bob/plans"), Err(Error::Locked)));
}

#[test]
fn a_scrub_with_a_key_absent_reports_no_damage() {
    let crypto = crypto();
    let v = homes(&crypto);
    let mut v = remounted(&crypto, v);
    v.allow_copies().unwrap();
    let mut scrub = v.scrub_start().unwrap();
    loop {
        match v.scrub_step(&mut scrub, 64) {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => panic!("the scrub stopped at a locked block: {error:?}"),
        }
    }
    let counts = scrub.counts();
    assert_eq!(counts.lost, 0, "a locked block is not lost: {counts:?}");
}

#[test]
fn what_cannot_have_a_key_is_refused() {
    let crypto = crypto();
    // A volume made without them.
    let mut plain = made(&crypto, false);
    assert!(!plain.has_user_keys());
    plain.make_directory("home").unwrap();
    assert!(plain.set_key("home", ANN).is_err());
    // Not a directory, or not empty.
    let mut v = homes(&crypto);
    assert!(matches!(v.set_key("public.txt", ANN), Err(Error::NotDirectory)));
    assert!(matches!(v.set_key("home", ANN), Err(Error::NotEmpty)));
    assert_eq!(v.metadata("home").unwrap().kind, TYPE_DIR);
    // Not made smaller: a user's blocks would move.
    assert!(matches!(v.resize(1000), Err(Error::Encrypted(_))));
    // Per-user keys are chosen when a volume is made, not after.
    let mut sealed = v.into_device();
    assert!(sealed.start_user_keys().is_err());
}


#[test]
fn through_a_cache_a_users_blocks_are_forgotten_with_their_key() {
    // As the file service mounts a volume: a cache over the sealed device.
    use taajfs::Cache;
    let crypto = crypto();
    let v = homes(&crypto);
    let disk = v.into_device().into_inner();
    let sealed = Sealed::open(disk, crypto.clone(), |name, _, wrapped| (name == KEY_NAME).then(|| unwrap(wrapped)).flatten()).unwrap();
    let mut v = Volume::mount(Cache::new(sealed, 64)).unwrap();
    v.device_mut().device_mut().add_user_key(ANN, &ANN_KEY);
    let note = v.lookup("home/ann/note").unwrap();
    assert_eq!(v.read_all(&note).unwrap(), b"short and keyed");
    v.write_at("home/ann/note", 0, b"SHORT").unwrap();
    // Her key let go, the cache told: nothing of hers from memory.
    v.device_mut().device_mut().remove_user_key(ANN);
    v.device_mut().forget_cached();
    let note = v.lookup("home/ann/note").unwrap();
    assert!(matches!(v.read_all(&note), Err(Error::Locked)));
    assert_eq!(v.device().user_key(ANN), Some(false));
    v.device_mut().device_mut().add_user_key(ANN, &ANN_KEY);
    assert_eq!(v.read_all(&note).unwrap(), b"SHORT and keyed");
}

/// Whether a key is the one loaded for a user (k184-3): the file
/// service's second session of a user must bring the same one.
#[test]
fn a_loaded_users_key_is_told_from_another() {
    let crypto = crypto();
    let mut v = made(&crypto, true);
    let (ann, bob) = (1001u16, 1002u16);
    assert_eq!(v.device_mut().user_key_is(ann, &[0xA1; 32]), None, "none loaded for her yet");
    assert!(v.device_mut().load_user_key(ann, &[0xA1; 32]));
    assert_eq!(v.device_mut().user_key_is(ann, &[0xA1; 32]), Some(true));
    assert_eq!(v.device_mut().user_key_is(ann, &[0xA2; 32]), Some(false));
    let mut one_bit = [0xA1; 32];
    one_bit[31] ^= 1;
    assert_eq!(v.device_mut().user_key_is(ann, &one_bit), Some(false), "one bit off");
    assert_eq!(v.device_mut().user_key_is(bob, &[0xA1; 32]), None, "hers says nothing of his");
    assert!(v.device_mut().drop_user_key(ann));
    assert_eq!(v.device_mut().user_key_is(ann, &[0xA1; 32]), None);
    // A volume without per-user keys: None, always.
    let mut plain = made(&crypto, false);
    assert_eq!(plain.device_mut().user_key_is(ann, &[0xA1; 32]), None);
}

/// A volume with per-user keys grows (grow-crypt-1): no block moves, so
/// ann's files stay sealed with her key - read with it loaded, Locked
/// without - and the blocks added take her key as any other.
#[test]
fn a_volume_with_per_user_keys_grows_and_its_users_files_keep_their_keys() {
    let crypto = crypto();
    let v = homes(&crypto);
    let diary = b"ann's diary, page one. ".repeat(400);
    let mut d = v.into_device().into_inner();
    d.blocks.resize(4096, [0u8; taajfs::format::BLOCK_SIZE]);
    let sealed = Sealed::open(d, crypto.clone(), |name, _, wrapped| (name == KEY_NAME).then(|| unwrap(wrapped)).flatten()).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    v.resize(3000).unwrap();
    assert!(matches!(read(&mut v, "home/ann/diary.txt"), Err(Error::Locked)));
    v.device_mut().add_user_key(ANN, &ANN_KEY);
    assert_eq!(read(&mut v, "home/ann/diary.txt").unwrap(), diary);
    // Her home filled past the old end: those blocks are hers too.
    let big = b"ann's long letter ".repeat(500_000);
    v.put("home/ann/letter.txt", &big).unwrap();
    let mut v = remounted(&crypto, v);
    assert_eq!(v.superblock().total_blocks, 3000);
    assert!(matches!(read(&mut v, "home/ann/letter.txt"), Err(Error::Locked)));
    assert_eq!(read(&mut v, "public.txt").unwrap(), b"anyone may read this ".repeat(300));
    v.device_mut().add_user_key(ANN, &ANN_KEY);
    assert_eq!(read(&mut v, "home/ann/letter.txt").unwrap(), big);
    assert!(!contains(&raw(&v), b"ann's long letter"));
    let report = taajfs::check::check(&mut v.into_device()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}

// ---- an existing home sealed with its user's key (k184-wipe-1) --------

const CAT: u16 = 1003;
const CAT_KEY: [u8; 32] = [0xCA; 32];

/// cat's home made before per-user keys reached it: no key, its files
/// under the volume's. A file bigger than a re-seal's chunk, a small one
/// (inline), an empty one, a directory with a file, a symbolic link, and
/// a directory of bob's sealed with his key.
fn old_home(crypto: &Test) -> Volume<Disk> {
    let mut v = made(crypto, true);
    v.make_directory("home").unwrap();
    v.make_directory("home/cat").unwrap();
    v.put("home/cat/big", &big()).unwrap();
    v.put("home/cat/small", b"a little of cat's").unwrap();
    v.put("home/cat/empty", b"").unwrap();
    v.make_directory("home/cat/docs").unwrap();
    v.put("home/cat/docs/letter", &b"dear cat, ".repeat(700)).unwrap();
    v.symlink("home/cat/link", b"docs/letter").unwrap();
    v.device_mut().add_user_key(BOB, &BOB_KEY);
    v.make_directory("home/cat/bobs").unwrap();
    v.set_key("home/cat/bobs", BOB).unwrap();
    v.put("home/cat/bobs/his", b"bob's, in cat's home").unwrap();
    // One of bob's moved out of his directory: a file with his key
    // straight in cat's home, which her re-seal must leave as it is.
    v.put("home/cat/bobs/loose", &b"bob's, moved ".repeat(800)).unwrap();
    v.rename("home/cat/bobs/loose", "home/cat/loose").unwrap();
    v.device_mut().remove_user_key(BOB);
    v.set_times("home/cat/big", None, Some(1_234_567_890)).unwrap();
    v
}

fn big() -> Vec<u8> {
    (0..300 * 1024u32).map(|i| (i % 251) as u8).collect()
}

/// Steps until done; how many it took.
fn finish(v: &mut Volume<Disk>, reseal: &mut taajfs::Reseal) -> usize {
    for steps in 1..1000 {
        if v.reseal_step(reseal).unwrap() {
            return steps;
        }
    }
    panic!("the re-seal never ended");
}

/// Each 4 KiB of the file at `path` refused as Locked: every block of it
/// is sealed with a key not loaded.
fn every_block_locked(v: &mut Volume<Disk>, path: &str) {
    let file = v.lookup(path).unwrap();
    let mut buffer = [0u8; 4096];
    let mut offset = 0;
    while offset < file.size {
        assert!(matches!(v.read_at(&file, offset, &mut buffer), Err(Error::Locked)), "{path} at {offset} opened without its key");
        offset += 4096;
    }
}

#[test]
fn an_existing_home_is_sealed_with_its_users_key_a_file_a_step() {
    let crypto = crypto();
    let mut v = old_home(&crypto);
    assert_eq!(v.metadata("home/cat/big").unwrap().key, 0);
    v.device_mut().add_user_key(CAT, &CAT_KEY);
    let mut reseal = v.reseal_begin("/home/cat/", CAT).unwrap().expect("not sealed yet");
    assert_eq!((reseal.user(), reseal.home()), (CAT, "home/cat"));
    // The home takes the key at once: what is made in it meanwhile is
    // sealed with it from the start.
    assert_eq!(v.metadata("home/cat").unwrap().key, CAT);
    v.put("home/cat/made-meanwhile", b"new during the re-seal").unwrap();
    assert_eq!(v.metadata("home/cat/made-meanwhile").unwrap().key, CAT);
    // The record is hidden.
    assert!(v.list_in("").unwrap().iter().all(|f| f.name == "home"), "{:?}", v.list_in("").unwrap());
    let steps = finish(&mut v, &mut reseal);
    assert!(steps >= 9, "a file or directory a step: {steps}");
    assert_eq!(reseal.files, 4, "big, small, empty, letter");
    assert_eq!(reseal.others, 2, "bob's directory and file, left as they are");
    for path in ["home/cat/big", "home/cat/small", "home/cat/empty", "home/cat/docs", "home/cat/docs/letter"] {
        assert_eq!(v.metadata(path).unwrap().key, CAT, "{path}");
    }
    assert_eq!(v.metadata("home/cat/bobs").unwrap().key, BOB);
    assert_eq!(v.metadata("home/cat/bobs/his").unwrap().key, BOB);
    assert_eq!(v.metadata("home/cat/loose").unwrap().key, BOB);
    every_block_locked(&mut v, "home/cat/loose");
    assert_eq!(v.metadata("home/cat/big").unwrap().modified, 1_234_567_890, "its time kept");
    assert_eq!(read(&mut v, "home/cat/big").unwrap(), big());
    assert_eq!(read(&mut v, "home/cat/small").unwrap(), b"a little of cat's");
    assert_eq!(read(&mut v, "home/cat/empty").unwrap(), b"");
    assert_eq!(v.read_link("home/cat/link").unwrap(), b"docs/letter");
    // Done: asked again, nothing to do and nothing written.
    let generation = v.superblock().generation;
    assert!(v.reseal_begin("home/cat", CAT).unwrap().is_none());
    assert_eq!(v.superblock().generation, generation);
    // Across a remount, and with cat logged out: every block of hers
    // locked; the names and sizes there; the rest of the volume as before.
    let mut v = remounted(&crypto, v);
    for path in ["home/cat/big", "home/cat/small", "home/cat/docs/letter", "home/cat/made-meanwhile"] {
        every_block_locked(&mut v, path);
    }
    assert_eq!(v.metadata("home/cat/big").unwrap().size, 300 * 1024);
    v.device_mut().add_user_key(CAT, &CAT_KEY);
    v.device_mut().add_user_key(BOB, &BOB_KEY);
    let report = taajfs::check::check(v.device_mut()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(read(&mut v, "home/cat/docs/letter").unwrap(), b"dear cat, ".repeat(700));
    assert!(v.reseal_begin("home/cat", CAT).unwrap().is_none(), "done across the remount too");
}

#[test]
fn a_reseal_cut_at_any_write_leaves_each_file_whole_and_the_next_log_in_finishes_it() {
    let crypto = crypto();
    let start = old_home(&crypto).into_device().into_inner();
    let open = |disk: MemDevice| {
        let sealed = Sealed::open(disk, crypto.clone(), |name, _, wrapped| (name == KEY_NAME).then(|| unwrap(wrapped)).flatten()).unwrap();
        let mut v = Volume::mount(sealed).unwrap();
        v.device_mut().add_user_key(CAT, &CAT_KEY);
        // Bob's too, for the check: it reads every block.
        v.device_mut().add_user_key(BOB, &BOB_KEY);
        v
    };
    let copy = |disk: &MemDevice| MemDevice { blocks: disk.blocks.clone(), writes_left: None };
    // How many writes the whole re-seal takes.
    let mut whole = copy(&start);
    whole.writes_left = Some(usize::MAX);
    let mut v = open(whole);
    let mut reseal = v.reseal_begin("home/cat", CAT).unwrap().unwrap();
    finish(&mut v, &mut reseal);
    let total = usize::MAX - v.into_device().into_inner().writes_left.unwrap();
    assert!(total > 10, "{total}");
    let mut sealed_some = 0;
    for allowed in (0..total).step_by(if total > 200 { 3 } else { 1 }) {
        let mut cut = copy(&start);
        cut.writes_left = Some(allowed);
        let mut v = open(cut);
        if let Ok(Some(mut reseal)) = v.reseal_begin("home/cat", CAT) {
            while let Ok(false) = v.reseal_step(&mut reseal) {}
        }
        let mut cut = v.into_device().into_inner();
        cut.writes_left = None;
        let mut v = open(cut);
        let report = taajfs::check::check(v.device_mut()).unwrap();
        assert!(report.problems.is_empty(), "cut after {allowed}: {:?}", report.problems);
        // Every file whole, whichever key it has.
        assert_eq!(read(&mut v, "home/cat/big").unwrap(), big(), "cut after {allowed}");
        assert_eq!(read(&mut v, "home/cat/docs/letter").unwrap(), b"dear cat, ".repeat(700), "cut after {allowed}");
        sealed_some += usize::from(v.metadata("home/cat/big").unwrap().key == CAT);
        // The next log-in finishes it, and then every block is hers.
        if let Some(mut reseal) = v.reseal_begin("home/cat", CAT).unwrap() {
            finish(&mut v, &mut reseal);
        }
        assert!(v.reseal_begin("home/cat", CAT).unwrap().is_none(), "cut after {allowed}: done");
        v.device_mut().remove_user_key(CAT);
        v.device_mut().forget_cached();
        for path in ["home/cat/big", "home/cat/small", "home/cat/docs/letter"] {
            every_block_locked(&mut v, path);
        }
    }
    assert!(sealed_some > 0, "some cuts came after the big file's commit");
}

#[test]
fn a_reseal_is_refused_where_it_cannot_be_and_waits_for_a_key_let_go() {
    let crypto = crypto();
    let mut v = old_home(&crypto);
    // No key loaded: Locked, nothing written.
    let generation = v.superblock().generation;
    assert!(matches!(v.reseal_begin("home/cat", CAT), Err(Error::Locked)));
    assert_eq!(v.superblock().generation, generation);
    v.device_mut().add_user_key(CAT, &CAT_KEY);
    assert!(matches!(v.reseal_begin("home/cat/big", CAT), Err(Error::NotDirectory)));
    assert!(matches!(v.reseal_begin("", CAT), Err(Error::BadSize)), "never the root");
    assert!(matches!(v.reseal_begin("home/cat", 0), Err(Error::BadSize)));
    assert!(matches!(v.reseal_begin("home/cat/bobs", CAT), Err(Error::Exists)), "another user's directory");
    assert!(matches!(v.reseal_begin("home/none", CAT), Err(Error::NotFound)));
    let mut plain = made(&crypto, false);
    plain.make_directory("d").unwrap();
    assert!(plain.reseal_begin("d", CAT).is_err());
    // Her key let go mid-walk (her last session ended): Locked, and the
    // record keeps it owed although her home has her key.
    let mut reseal = v.reseal_begin("home/cat", CAT).unwrap().unwrap();
    assert!(!v.reseal_step(&mut reseal).unwrap());
    v.device_mut().remove_user_key(CAT);
    assert!(matches!(v.reseal_step(&mut reseal), Err(Error::Locked)));
    assert_eq!(v.metadata("home/cat").unwrap().key, CAT);
    v.device_mut().add_user_key(CAT, &CAT_KEY);
    let mut again = v.reseal_begin("home/cat", CAT).unwrap().expect("still owed: the record names it");
    finish(&mut v, &mut again);
    assert_eq!(again.files, 4);
    assert!(v.reseal_begin("home/cat", CAT).unwrap().is_none());
}

/// A file's re-seal that fails half way - the disk full - commits none of
/// it: the file keeps the disk's key, whole, and the next log-in (room
/// made) seals it. Committed half, its key would say done while its
/// first blocks only were sealed with hers.
#[test]
fn a_reseal_that_runs_out_of_room_leaves_the_file_as_it_was_for_the_next_try() {
    let crypto = crypto();
    let mut v = made(&crypto, true);
    v.make_directory("home").unwrap();
    v.make_directory("home/cat").unwrap();
    v.put("home/cat/big", &big()).unwrap();
    v.make_directory("fill").unwrap();
    let mut filled = 0;
    while v.put(&format!("fill/{filled}"), &[7u8; 4 * 4096]).is_ok() {
        filled += 1;
    }
    assert!(filled > 10, "{filled}");
    // Room for the re-seal's start, not for a whole chunk of the file.
    for n in 0..4 {
        let _ = v.delete(&format!("fill/{n}"));
    }
    let _ = v.delete(&format!("fill/{filled}"));
    v.device_mut().add_user_key(CAT, &CAT_KEY);
    let mut reseal = v.reseal_begin("home/cat", CAT).unwrap().expect("begun");
    let failed = loop {
        match v.reseal_step(&mut reseal) {
            Ok(false) => {}
            Ok(true) => panic!("sealed with no room for it"),
            Err(error) => break error,
        }
    };
    assert!(!matches!(failed, Error::Locked), "{failed:?}");
    assert_eq!(v.metadata("home/cat/big").unwrap().key, 0, "not said to be hers half sealed");
    assert_eq!(read(&mut v, "home/cat/big").unwrap(), big());
    let mut v = remounted(&crypto, v);
    let report = taajfs::check::check(v.device_mut()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(v.metadata("home/cat/big").unwrap().key, 0);
    // Room made; her next log-in finishes it.
    for n in 4..filled {
        v.delete(&format!("fill/{n}")).unwrap();
    }
    v.device_mut().add_user_key(CAT, &CAT_KEY);
    let mut again = v.reseal_begin("home/cat", CAT).unwrap().expect("still owed");
    finish(&mut v, &mut again);
    assert_eq!(again.files, 1);
    v.device_mut().remove_user_key(CAT);
    v.device_mut().forget_cached();
    every_block_locked(&mut v, "home/cat/big");
}
