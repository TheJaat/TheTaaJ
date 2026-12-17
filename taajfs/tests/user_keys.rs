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
