//! Encrypted volumes (K184, version 21): made with a key, mounted with
//! it, refused without it; every block sealed, so a flipped bit anywhere
//! is found (or read from a copy) and never read as data; a cut at every
//! write leaves the volume as before or as after; and no nonce - no
//! block key - is ever used twice, over long runs, remounts, cuts and a
//! cloned disk.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use crypto::{Ours, Suite};
use taajfs::device::{BlockDevice, DeviceError, MemDevice};
use taajfs::format::{Attribute, Block, BLOCK_SIZE, FEATURE_COPIES, FEATURE_ENCRYPTED, TYPE_DIR, TYPE_SYMLINK, VERSION_ENCRYPTED};
use taajfs::seal::{volume_blocks, Crypto, OpenError, Sealed, WRAPPED_SIZE};
use taajfs::{format_encrypted, Error, Volume, Wiped};

const ID: [u8; 16] = *b"sealed-volume-id";
const KEY_NAME: &str = "test key";
const WRAPPING: [u8; 32] = [7; 32];

/// The tests' cryptography: ours, a random source of their own, and a
/// record of every key a seal was made with (one per nonce).
#[derive(Clone)]
struct Test {
    state: Rc<Cell<u64>>,
    stuck: bool,
    keys: Rc<RefCell<HashSet<[u8; 32]>>>,
    repeats: Rc<Cell<u64>>,
    seals: Rc<Cell<u64>>,
}

impl Test {
    fn new() -> Test {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
        Test { state: Rc::new(Cell::new(seed | 1)), stuck: false, keys: Rc::default(), repeats: Rc::default(), seals: Rc::default() }
    }

    /// The same record, with a random source of its own (another
    /// machine's, for a cloned disk) or none at all (`stuck`).
    fn sibling(&self, seed: u64, stuck: bool) -> Test {
        Test { state: Rc::new(Cell::new(seed | 1)), stuck, ..self.clone() }
    }
}

impl Crypto for Test {
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        self.seals.set(self.seals.get() + 1);
        if !self.keys.borrow_mut().insert(*key) {
            self.repeats.set(self.repeats.get() + 1);
        }
        Ours::chacha20poly1305_seal(key, &[0; 12], aad, data)
    }

    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Ours::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
    }

    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
        Ours::blake2b(out, key, data).expect("1 to 64 bytes");
    }

    fn random(&mut self, out: &mut [u8]) {
        if self.stuck {
            out.fill(0);
            return;
        }
        // splitmix64
        for chunk in out.chunks_mut(8) {
            let mut z = self.state.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
            self.state.set(z);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
        }
    }
}

/// The master key wrapped as keyd's seal is: a random nonce of 24, a key
/// for it made from the wrapping key, ChaCha20-Poly1305.
fn wrap(crypto: &mut Test, wrapping: &[u8; 32], master: &[u8; 32]) -> [u8; WRAPPED_SIZE] {
    let mut out = [0u8; WRAPPED_SIZE];
    crypto.random(&mut out[..24]);
    let mut key = [0u8; 32];
    Ours::blake2b(&mut key, wrapping, &out[..24]).unwrap();
    out[24..56].copy_from_slice(master);
    let tag = Ours::chacha20poly1305_seal(&key, &[0; 12], b"TaajFS master key", &mut out[24..56]);
    out[56..].copy_from_slice(&tag);
    out
}

fn unwrap(wrapping: &[u8; 32], wrapped: &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    Ours::blake2b(&mut key, wrapping, &wrapped[..24]).unwrap();
    let mut master: [u8; 32] = wrapped[24..56].try_into().unwrap();
    let tag: [u8; 16] = wrapped[56..].try_into().unwrap();
    Ours::chacha20poly1305_open(&key, &[0; 12], b"TaajFS master key", &mut master, &tag).ok()?;
    Some(master)
}

type Disk = Sealed<MemDevice, Test>;

/// A new encrypted volume on a disk of `blocks`, mounted.
fn made(crypto: &Test, blocks: u64) -> Volume<Disk> {
    let mut c = crypto.clone();
    let mut master = [0u8; 32];
    c.random(&mut master);
    let wrapped = wrap(&mut c, &WRAPPING, &master);
    let mut sealed = Sealed::create(MemDevice::new(blocks), c, blocks, &master, ID, KEY_NAME, &wrapped).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    let v = Volume::mount(sealed).unwrap();
    assert!(v.encrypted());
    assert_eq!(v.superblock().version, VERSION_ENCRYPTED);
    v
}

/// The volume on `disk`, opened with the test's key and mounted.
fn mounted(crypto: &Test, disk: MemDevice) -> taajfs::volume::Result<Volume<Disk>> {
    let sealed = Sealed::open(disk, crypto.clone(), |name, _, wrapped| (name == KEY_NAME).then(|| unwrap(&WRAPPING, wrapped)).flatten())
        .map_err(|e| Error::Corrupt(format!("{e:?}")))?;
    Volume::mount(sealed)
}

fn disk(v: Volume<Disk>) -> MemDevice {
    v.into_device().into_inner()
}

fn pattern(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) ^ (i >> 9) as u8).collect()
}

/// Every file's bytes, and every name, as the volume reads them.
fn tree<D: BlockDevice>(v: &mut Volume<D>) -> taajfs::volume::Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut directories = vec![String::new()];
    while let Some(directory) = directories.pop() {
        for file in v.list_in(&directory)? {
            let path = if directory.is_empty() { file.name.clone() } else { format!("{directory}/{}", file.name) };
            if file.kind == TYPE_DIR {
                out.insert(format!("{path}/"), Vec::new());
                directories.push(path);
            } else if file.kind == TYPE_SYMLINK {
                out.insert(format!("{path} ->"), v.read_link(&path)?);
            } else {
                let bytes = v.read_all(&file)?;
                out.insert(path, bytes);
            }
        }
    }
    Ok(out)
}

/// A volume with every kind of block: directories, a small file, a big
/// one (index blocks), a symbolic link, a hard link (the inode table),
/// attributes; a snapshot; the free map.
fn filled(crypto: &Test) -> Volume<Disk> {
    let mut v = made(crypto, 2048);
    v.make_directory("docs").unwrap();
    v.put("docs/secret.txt", b"the plaintext no disk thief may read").unwrap();
    v.put("big.bin", &pattern(1_300_000, 3)).unwrap();
    v.symlink("docs/to-secret", b"secret.txt").unwrap();
    v.link("docs/secret.txt", "docs/again.txt").unwrap();
    v.set_attribute("docs/secret.txt", Attribute::new("rating", taajfs::format::attribute_type::STRING, b"classified")).unwrap();
    v.snapshot("before").unwrap();
    v.put("docs/after.txt", b"written after the snapshot").unwrap();
    v
}

fn raw(disk: &MemDevice) -> Vec<u8> {
    disk.blocks.iter().flat_map(|b| b.iter().copied()).collect()
}

/// Whether the tests run under `tools/coverage.py` (TAAJ_COVERAGE): the
/// longest run fewer rounds of the same work there (taajfs-tests-1).
fn covering() -> bool {
    std::env::var_os("TAAJ_COVERAGE").is_some()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn an_encrypted_volume_reads_back_what_was_written_and_shows_none_of_it() {
    let crypto = Test::new();
    let mut v = filled(&crypto);
    let expected = tree(&mut v).unwrap();
    assert!(expected.contains_key("docs/again.txt") && expected.contains_key("docs/to-secret ->"));
    let disk = disk(v);
    // On the disk: none of it in the clear.
    let bytes = raw(&disk);
    for clear in [&b"the plaintext no disk"[..], b"secret.txt", b"rating", b"classified", b"written after", b"before", &pattern(1_300_000, 3)[4096..4160]] {
        assert!(!contains(&bytes, clear), "{:?} is on the disk in the clear", String::from_utf8_lossy(clear));
    }
    // Mounted again with the key: all of it, and fsck finds it sound.
    let mut v = mounted(&crypto, disk).unwrap();
    assert_eq!(tree(&mut v).unwrap(), expected);
    assert_eq!(v.attribute("docs/secret.txt", "rating").unwrap().map(|a| a.value), Some(b"classified".to_vec()));
    let mut sealed = v.into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.version, VERSION_ENCRYPTED);
    // Written to after the remount, and again.
    let mut v = Volume::mount(sealed).unwrap();
    v.put("docs/third.txt", b"a third mount").unwrap();
    v.delete("big.bin").unwrap();
    let mut v = mounted(&crypto, disk_of(v)).unwrap();
    let got = tree(&mut v).unwrap();
    assert_eq!(got.get("docs/third.txt").map(Vec::as_slice), Some(&b"a third mount"[..]));
    assert!(!got.contains_key("big.bin"));
    assert_eq!(crypto.repeats.get(), 0);
}

fn disk_of(v: Volume<Disk>) -> MemDevice {
    disk(v)
}

#[test]
fn a_wrong_key_is_refused_before_anything_is_read() {
    let crypto = Test::new();
    let disk = disk(filled(&crypto));
    // No key for the slot's name, or the wrong one: WrongKey, naming it.
    let none = Sealed::open(disk.clone_blocks(), crypto.clone(), |_, _, _| None);
    assert_eq!(none.err(), Some(OpenError::WrongKey(vec![KEY_NAME.to_string()])));
    let wrong = Sealed::open(disk.clone_blocks(), crypto.clone(), |_, _, wrapped| unwrap(&[8; 32], wrapped));
    assert_eq!(wrong.err(), Some(OpenError::WrongKey(vec![KEY_NAME.to_string()])));
    // A master key that is not this volume's (a slot put there from
    // another): no superblock's MAC holds.
    let other = Sealed::open(disk.clone_blocks(), crypto.clone(), |_, _, _| Some([9; 32]));
    assert!(matches!(other.err(), Some(OpenError::Damaged(_))));
    // Without the seal: the volume is refused by its version, or (read
    // raw) its tree is ciphertext.
    let raw_mount = Volume::mount(disk.clone_blocks());
    assert!(raw_mount.is_err(), "mounted without its key");
    // A volume that is not encrypted: told so.
    let mut plain = MemDevice::new(64);
    taajfs::volume::format17(&mut plain, 64).unwrap();
    assert_eq!(Sealed::open(plain, crypto.clone(), |_, _, _| None).err(), Some(OpenError::NotEncrypted));
}

trait CloneBlocks {
    fn clone_blocks(&self) -> MemDevice;
}

impl CloneBlocks for MemDevice {
    fn clone_blocks(&self) -> MemDevice {
        MemDevice { blocks: self.blocks.clone(), writes_left: None }
    }
}

/// A device that remembers which blocks were read.
struct Reads {
    inner: MemDevice,
    read: Rc<RefCell<HashSet<u64>>>,
}

impl BlockDevice for Reads {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read.borrow_mut().insert(number);
        self.inner.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.inner.write_block(number, buffer)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}

/// What reading the whole volume on `disk` gives: its tree, or the
/// first error.
fn read_whole(crypto: &Test, disk: MemDevice) -> Result<BTreeMap<String, Vec<u8>>, String> {
    read_whole_how(crypto, disk).map(|(t, _)| t)
}

/// `read_whole`, and whether the mount took the older slot for the
/// newer one's root or map (taajfs-fallback-1).
fn read_whole_how(crypto: &Test, disk: MemDevice) -> Result<(BTreeMap<String, Vec<u8>>, bool), String> {
    let mut v = mounted(crypto, disk).map_err(|e| e.to_string())?;
    let fell_back = v.fallen_back().is_some();
    let t = tree(&mut v).map_err(|e| e.to_string())?;
    // The snapshot's names too: its tree is read through its own blocks.
    let mut t = t;
    for directory in ["", "docs"] {
        for file in v.snapshot_list("before", directory).map_err(|e| e.to_string())? {
            t.insert(format!("@before/{directory}/{}", file.name), file.size.to_le_bytes().to_vec());
        }
    }
    Ok((t, fell_back))
}

#[test]
fn a_flipped_bit_in_any_block_is_found_or_read_from_a_copy_and_never_read_as_data() {
    for copies in [false, true] {
        let crypto = Test::new();
        let mut v = filled(&crypto);
        if copies {
            v.allow_copies().unwrap();
        }
        // The last two commits leave the same files, so that a superblock
        // damaged and passed over for the other slot reads the same.
        v.set_attribute("big.bin", Attribute::new("n", taajfs::format::attribute_type::STRING, b"1")).unwrap();
        v.set_attribute("big.bin", Attribute::new("n", taajfs::format::attribute_type::STRING, b"2")).unwrap();
        let total = v.superblock().total_blocks;
        let files = tree(&mut v).unwrap();
        let disk = disk(v);
        let expected = read_whole(&crypto, disk.clone_blocks()).unwrap();
        // Which blocks the whole volume's reading reaches.
        let read = Rc::new(RefCell::new(HashSet::new()));
        let sealed = Sealed::open(Reads { inner: disk.clone_blocks(), read: read.clone() }, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
        let mut whole = Volume::mount(sealed).unwrap();
        // What the mount reads of the older slot's tree (to keep it for
        // repairs) is not needed to read the volume: not counted.
        read.borrow_mut().retain(|&n| n < 2);
        assert_eq!(tree(&mut whole).unwrap(), files);
        for directory in ["", "docs"] {
            whole.snapshot_list("before", directory).unwrap();
        }
        let mut reached: HashSet<u64> = read.borrow().clone();
        // A block never written reads as zeros, whatever is there: the
        // volume reads one (its device's last block, to find its size).
        let mut sealed = whole.into_device();
        reached.retain(|&n| n < 2 || n >= total || sealed.written(n).unwrap());
        let mut kinds = BTreeMap::new();
        let mut found = 0;
        // Under coverage, a quarter of those besides the superblocks: every
        // kind is still damaged, many of each.
        let sample = if covering() { 4 } else { 1 };
        for number in 0..disk.blocks.len() as u64 {
            let live = reached.contains(&number);
            // Every block the reading reaches, the superblocks and the
            // whole seal tree; one in eight of the rest.
            if !live && number >= 2 && number < total && number % (8 * sample) != 0 {
                continue;
            }
            if (live || number >= total) && number >= 2 && number % sample != 0 {
                continue;
            }
            let mut damaged = disk.clone_blocks();
            let byte = (number as usize * 7919) % BLOCK_SIZE;
            damaged.blocks[number as usize][byte] ^= 1 << (number % 8);
            let kind = match number {
                0 | 1 => "superblock",
                n if n >= total => "seal tree",
                _ if live => "block in use",
                _ => "free block",
            };
            match read_whole_how(&crypto, damaged) {
                Ok((got, fell_back)) => {
                    assert_eq!(got, expected, "copies {copies}: block {number} ({kind}) damaged: read as other data");
                    // A block in use is read only through its seal: it
                    // passed only from its copy - or the newer slot's root
                    // or map, its seal not holding, passed the mount to the
                    // older slot, whose tree reads the same (taajfs-
                    // fallback-1).
                    if kind == "block in use" && !copies && !fell_back {
                        panic!("block {number}, in use, damaged and read without an error");
                    }
                }
                Err(_) => found += 1,
            }
            *kinds.entry(kind).or_insert(0) += 1;
        }
        println!("copies {copies}: {kinds:?} damaged, {found} found (the rest read from a copy, another slot, or unused)");
        assert!(found > 0);
        assert_eq!(crypto.repeats.get(), 0);
    }
}

/// A change cut after `allowed` writes: the disk then.
fn cut(crypto: &Test, start: &MemDevice, allowed: usize, change: &dyn Fn(&mut Volume<Disk>) -> taajfs::volume::Result<()>) -> MemDevice {
    let mut disk = start.clone_blocks();
    disk.writes_left = Some(allowed);
    if let Ok(mut v) = mounted(crypto, disk) {
        let _ = change(&mut v);
        let mut d = disk_of(v);
        d.writes_left = None;
        return d;
    }
    unreachable!("the mount itself writes nothing")
}

#[test]
fn a_cut_at_any_write_leaves_the_volume_as_before_or_as_after() {
    let crypto = Test::new();
    let start = disk(filled(&crypto));
    let cases: [(&str, &dyn Fn(&mut Volume<Disk>) -> taajfs::volume::Result<()>); 5] = [
        ("a file made", &|v| v.put("new.txt", b"made in one commit")),
        ("a big file written", &|v| v.put("docs/big2.bin", &pattern(300_000, 9))),
        ("a file removed", &|v| v.delete("big.bin")),
        ("a directory moved", &|v| v.rename("docs", "papers")),
        ("copies made", &|v| v.allow_copies()),
    ];
    for (what, change) in cases {
        let before = read_whole(&crypto, start.clone_blocks()).unwrap();
        let mut whole = start.clone_blocks();
        whole.writes_left = Some(usize::MAX);
        let mut v = mounted(&crypto, whole).unwrap();
        change(&mut v).unwrap();
        let after = tree(&mut v).unwrap();
        let mut d = disk_of(v);
        let total = usize::MAX - d.writes_left.take().unwrap();
        for allowed in 0..total {
            let got = read_whole(&crypto, cut(&crypto, &start, allowed, change)).unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: {e}"));
            assert!(got == before || got == after, "{what}, cut after {allowed} of {total}: neither before nor after");
        }
        // And the volume cut is written on: a fsck finds it sound.
        let mut v = mounted(&crypto, cut(&crypto, &start, total / 2, change)).unwrap();
        v.put("after-the-cut.txt", b"written on").unwrap();
        let mut sealed = v.into_device();
        let report = taajfs::check::check(&mut sealed).unwrap();
        assert!(report.problems.is_empty(), "{what}: {:?}", report.problems);
        println!("{what}: {total} writes, each cut");
    }
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

#[test]
fn no_block_key_is_used_twice_over_long_runs_remounts_cuts_and_a_cloned_disk() {
    let crypto = Test::new();
    let mut v = made(&crypto, 4096);
    // A long run (over a hundred thousand seals): many commits rewriting the same few blocks (copy on
    // write gives the same addresses out again and again).
    // (Under coverage, 2,500 rounds: tens of thousands of seals.)
    let rounds = if covering() { 2_500 } else { 12_000u32 };
    for round in 0..rounds {
        v.put(&format!("f{}", round % 7), &pattern(20_000 + (round as usize % 5) * 4096, round as u8)).unwrap();
    }
    let mut disk = disk(v);
    // Remounts, each with writes, and cuts among them.
    for round in 0..30u32 {
        if round % 3 == 0 {
            disk.writes_left = Some(5 + round as usize);
        }
        let mut v = mounted(&crypto, disk).unwrap();
        let _ = v.put("again", &pattern(50_000, round as u8));
        disk = disk_of(v);
        disk.writes_left = None;
    }
    // A cloned disk, both copies mounted on machines of their own.
    let clone = disk.clone_blocks();
    for (seed, d) in [(11, disk.clone_blocks()), (12, clone)] {
        let other = crypto.sibling(seed, false);
        let mut v = mounted(&other, d).unwrap();
        for i in 0..20 {
            v.put("on-the-clone", &pattern(30_000, i)).unwrap();
        }
    }
    // A random source that gives only zeros: still no repeat in a mount,
    // nor across mounts of the same disk (each mount id differs).
    let stuck = crypto.sibling(0, true);
    let mut d = disk;
    for round in 0..5 {
        let mut v = mounted(&stuck, d).unwrap();
        for i in 0..10 {
            v.put("stuck", &pattern(10_000, i + round)).unwrap();
        }
        d = disk_of(v);
    }
    println!("{} seals, {} keys, {} repeats", crypto.seals.get(), crypto.keys.borrow().len(), crypto.repeats.get());
    assert!(crypto.seals.get() > u64::from(rounds) * 8);
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

#[test]
fn what_an_encrypted_volume_does_not_do_it_says() {
    let crypto = Test::new();
    let mut v = made(&crypto, 512);
    // Grown past its device: the seal tree for 600 blocks has no room.
    assert!(matches!(v.resize(600), Err(Error::Device(_))), "grown");
    assert_eq!(v.superblock().total_blocks, made(&crypto, 512).superblock().total_blocks);
    assert!(matches!(v.trim(), Err(Error::Encrypted(_))));
    assert_ne!(v.superblock().features() & FEATURE_ENCRYPTED, 0);
    // With TRIM asked for, it runs.
    let mut sealed = v.into_device();
    sealed.allow_discards(true);
    let mut v = Volume::mount(sealed).unwrap();
    v.put("x", b"y").unwrap();
    v.delete("x").unwrap();
    assert!(v.trim().is_ok());
    // A device too small for its seal tree; the tree's size, with its
    // two copies (about 3.1%).
    assert_eq!(volume_blocks(7), None);
    let (blocks, region) = volume_blocks(1 << 20).unwrap();
    assert!(blocks + region <= 1 << 20 && region < (1 << 20) / 30, "{blocks} {region}");
}

#[test]
fn through_a_cache_blocks_go_in_runs_and_a_scrub_mends_a_damaged_copy() {
    use taajfs::Cache;
    let crypto = Test::new();
    let mut v = filled(&crypto);
    v.allow_copies().unwrap();
    let expected = tree(&mut v).unwrap();
    let disk = disk(v);
    // Mounted as the file service mounts it: a cache over the sealed
    // device, which reads and writes runs of blocks.
    let open = |disk: MemDevice| {
        let sealed = Sealed::open(disk, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
        Volume::mount(Cache::new(sealed, 64)).unwrap()
    };
    let mut v = open(disk);
    assert_eq!(tree(&mut v).unwrap(), expected);
    let big = pattern(2_000_000, 7);
    v.put("bigger.bin", &big).unwrap();
    let file = v.lookup("bigger.bin").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), big);
    let total = v.superblock().total_blocks;
    let mut disk = v.into_device().into_device().into_inner();
    let mut v = open(disk.clone_blocks());
    let file = v.lookup("bigger.bin").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), big);
    // A metadata block damaged on the disk (the root directory, the
    // superblock's root): the scrub reads it from the medium, finds the
    // seal does not hold, and writes it again from its copy.
    let root = v.superblock().root_dir;
    drop(v);
    disk.blocks[root as usize][100] ^= 0x40;
    let mut v = open(disk);
    let mut scrub = v.scrub_start().unwrap();
    while !v.scrub_step(&mut scrub, 64).unwrap() {}
    let counts = scrub.counts();
    assert!(counts.mended >= 1 && counts.lost == 0, "{counts:?}");
    let mut sealed = v.into_device().into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // Blocks outside the volume's sealed ones are not the volume's to
    // read or write through the seal.
    let mut block = [0u8; BLOCK_SIZE];
    assert!(sealed.read_block(total, &mut block).is_err());
    assert!(sealed.write_block(total + 5, &block).is_err());
    assert!(sealed.write_blocks(total - 1, &[0u8; 2 * BLOCK_SIZE]).is_err());
    assert_eq!(sealed.key_names(), vec![KEY_NAME.to_string()]);
    assert_eq!(BlockDevice::blocks(&mut sealed), Some(total));
}

#[test]
fn a_new_encrypted_volume_refuses_what_it_cannot_be() {
    let crypto = Test::new();
    let wrapped = [0u8; WRAPPED_SIZE];
    let make = |id: [u8; 16], name: &str, blocks: u64| Sealed::create(MemDevice::new(blocks), crypto.clone(), blocks, &[1; 32], id, name, &wrapped).err();
    assert!(matches!(make([0; 16], KEY_NAME, 64), Some(OpenError::Damaged(_))), "no volume id");
    assert!(matches!(make(ID, "", 64), Some(OpenError::Damaged(_))), "no key name");
    assert!(matches!(make(ID, &"k".repeat(65), 64), Some(OpenError::Damaged(_))), "a key name too long");
    assert!(matches!(make(ID, KEY_NAME, 4), Some(OpenError::Damaged(_))), "too small");
    // A disk that cannot be read: its error, as the device gave it.
    let device_error: OpenError = DeviceError::new("x").into();
    assert!(matches!(device_error, OpenError::Device(_)));
}

/// The places of every piece of the committed seal tree on `disk`, in
/// each copy.
fn pieces(crypto: &Test, disk: &MemDevice) -> Vec<Vec<u64>> {
    let mut sealed = Sealed::open(disk.clone_blocks(), crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    sealed.committed_pieces().unwrap()
}

fn scrub_seals(crypto: &Test, disk: MemDevice) -> (taajfs::seal::SealCounts, MemDevice) {
    let mut sealed = Sealed::open(disk, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let counts = sealed.scrub_seals().unwrap();
    (counts, sealed.into_inner())
}

#[test]
fn a_damaged_seal_tree_piece_is_read_from_its_copy_and_mended_by_the_scrub() {
    let crypto = Test::new();
    let start = disk(filled(&crypto));
    let expected = read_whole(&crypto, start.clone_blocks()).unwrap();
    let all = pieces(&crypto, &start);
    assert!(all.len() >= 3 && all.iter().all(|p| p.len() == 2), "{all:?}");
    let (clean, _) = scrub_seals(&crypto, start.clone_blocks());
    assert_eq!((clean.pieces, clean.mended, clean.lost), (all.len() as u64, 0, 0));
    let (mut both_found, mut both_read) = (0, 0);
    for piece in &all {
        // Every copy combination short of all: each copy alone damaged.
        for damaged in 0..piece.len() {
            let mut disk = start.clone_blocks();
            disk.blocks[piece[damaged] as usize][777] ^= 0x10;
            // Read as before: from the other copy.
            assert_eq!(read_whole(&crypto, disk.clone_blocks()).as_ref(), Ok(&expected), "piece {piece:?}, copy {damaged} damaged");
            // The scrub finds it and writes it again from the other.
            let (counts, mended) = scrub_seals(&crypto, disk);
            assert_eq!((counts.mended, counts.lost), (1, 0), "piece {piece:?}, copy {damaged}");
            assert_eq!(mended.blocks[piece[damaged] as usize], start.blocks[piece[damaged] as usize], "mended as it was");
            let (again, _) = scrub_seals(&crypto, mended);
            assert_eq!((again.mended, again.lost), (0, 0));
        }
        // All of them: what is under it is lost - an error, never data.
        let mut disk = start.clone_blocks();
        for &at in piece {
            disk.blocks[at as usize][777] ^= 0x10;
        }
        match read_whole(&crypto, disk.clone_blocks()) {
            Ok(got) => {
                assert_eq!(got, expected, "piece {piece:?} lost and read as other data");
                both_read += 1;
            }
            Err(_) => both_found += 1,
        }
        let (counts, _) = scrub_seals(&crypto, disk);
        assert!(counts.lost >= 1, "piece {piece:?}: all copies damaged, and the scrub did not say so");
    }
    println!("{} pieces; with every copy damaged, {both_found} found, {both_read} held only blocks not read", all.len());
    assert!(both_found > 0);
}

#[test]
fn the_volumes_scrub_mends_the_seal_tree_too_and_a_cut_mend_leaves_it_whole() {
    let crypto = Test::new();
    let mut v = filled(&crypto);
    v.allow_copies().unwrap();
    let start = disk(v);
    let expected = read_whole(&crypto, start.clone_blocks()).unwrap();
    let all = pieces(&crypto, &start);
    // One copy of every other piece damaged, alternating copies.
    let mut damaged = start.clone_blocks();
    let mut count = 0;
    for (n, piece) in all.iter().enumerate().step_by(2) {
        damaged.blocks[piece[n / 2 % 2] as usize][5] ^= 1;
        count += 1;
    }
    // The volume's scrub (J116) ends with the seal tree's.
    let mut v = mounted(&crypto, damaged.clone_blocks()).unwrap();
    let mut scrub = v.scrub_start().unwrap();
    while !v.scrub_step(&mut scrub, 32).unwrap() {}
    let counts = scrub.counts();
    // Those the volume's reads came to were mended as they were read
    // (from the good copy); the scrub mended the rest.
    let as_read = v.device().seal_copies().1;
    assert!(counts.mended + as_read == count && counts.lost == 0, "{counts:?}, {as_read} as read, {count} damaged");
    let after = disk(v);
    let (again, _) = scrub_seals(&crypto, after.clone_blocks());
    assert_eq!((again.mended, again.lost), (0, 0));
    // A scrub of the seal tree cut at every write: the volume reads as
    // it did, and a scrub after the cut finishes the mending.
    let (whole, _) = {
        let mut d = damaged.clone_blocks();
        d.writes_left = Some(usize::MAX);
        let (c, d) = scrub_seals(&crypto, d);
        (usize::MAX - d.writes_left.unwrap(), c)
    };
    assert_eq!(whole as u64, count);
    for allowed in 0..whole {
        let mut d = damaged.clone_blocks();
        d.writes_left = Some(allowed);
        let mut sealed = Sealed::open(d, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
        assert!(sealed.scrub_seals().is_err(), "the cut was not felt");
        let mut d = sealed.into_inner();
        d.writes_left = None;
        assert_eq!(read_whole(&crypto, d.clone_blocks()).as_ref(), Ok(&expected), "cut after {allowed} of {whole} writes");
        let (rest, _) = scrub_seals(&crypto, d);
        assert_eq!((rest.mended, rest.lost), (count - allowed as u64, 0));
    }
}

#[test]
fn a_volume_with_one_copy_of_its_seal_tree_still_opens_and_works() {
    let crypto = Test::new();
    let mut c = crypto.clone();
    let mut master = [0u8; 32];
    c.random(&mut master);
    let wrapped = wrap(&mut c, &WRAPPING, &master);
    let mut sealed = Sealed::create_with_copies(MemDevice::new(1024), c, 1024, &master, ID, KEY_NAME, &wrapped, 1).unwrap();
    let total = sealed.blocks();
    assert!(total > volume_blocks(1024).unwrap().0, "one copy takes less room");
    format_encrypted(&mut sealed, total, ID).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    v.put("one.txt", b"one copy").unwrap();
    let mut v = mounted(&crypto, disk(v)).unwrap();
    assert_eq!(v.device().seal_copies().0, 1);
    v.put("two.txt", b"written again").unwrap();
    let mut v = mounted(&crypto, disk(v)).unwrap();
    let got = tree(&mut v).unwrap();
    assert_eq!(got.get("one.txt").map(Vec::as_slice), Some(&b"one copy"[..]));
    assert_eq!(got.get("two.txt").map(Vec::as_slice), Some(&b"written again"[..]));
    assert_eq!(v.device().seal_copies().0, 1);
    assert!(Sealed::create_with_copies(MemDevice::new(64), crypto.clone(), 64, &master, ID, KEY_NAME, &wrapped, 3).is_err());
}

/// The volume on `disk` opened with the key `wrapping`, if it opens.
fn opens_with(crypto: &Test, disk: &MemDevice, wrapping: &[u8; 32]) -> Option<BTreeMap<String, Vec<u8>>> {
    let sealed = Sealed::open(disk.clone_blocks(), crypto.clone(), |_, _, w| unwrap(wrapping, w)).ok()?;
    let mut v = Volume::mount(sealed).ok()?;
    tree(&mut v).ok()
}

#[test]
fn rekey_moves_the_volume_to_a_new_key_and_a_cut_anywhere_leaves_a_key_that_opens_it() {
    use taajfs::seal::rekey;
    const NEW: [u8; 32] = [42; 32];
    let crypto = Test::new();
    let start = disk(filled(&crypto));
    let expected = opens_with(&crypto, &start, &WRAPPING).unwrap();
    // The master key, wrapped under the new key, as tfstool rekey does.
    let master = {
        let mut found = None;
        let _ = Sealed::open(start.clone_blocks(), crypto.clone(), |_, _, w| {
            found = unwrap(&WRAPPING, w);
            found
        });
        found.unwrap()
    };
    let mut c = crypto.clone();
    let wrapped = wrap(&mut c, &NEW, &master);
    let run = |disk: MemDevice| {
        let sealed = Sealed::open(disk, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
        let mut v = Volume::mount(sealed).unwrap();
        let result = rekey(&mut v, KEY_NAME, "new key", &wrapped);
        (result, disk_of(v))
    };
    // Whole: the new key opens it, the old one no longer.
    let mut whole = start.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let (result, mut done) = run(whole);
    result.unwrap();
    let writes = usize::MAX - done.writes_left.take().unwrap();
    assert_eq!(opens_with(&crypto, &done, &NEW).as_ref(), Some(&expected));
    assert_eq!(opens_with(&crypto, &done, &WRAPPING), None, "the old key still opens it");
    let names = Sealed::open(done.clone_blocks(), crypto.clone(), |_, _, w| unwrap(&NEW, w)).unwrap().key_names();
    assert_eq!(names, vec!["new key".to_string()]);
    // Cut at every write: one key or the other opens it, and reads it.
    for allowed in 0..writes {
        let mut d = start.clone_blocks();
        d.writes_left = Some(allowed);
        let (result, mut d) = run(d);
        assert!(result.is_err(), "cut after {allowed}: not felt");
        d.writes_left = None;
        let old = opens_with(&crypto, &d, &WRAPPING);
        let new = opens_with(&crypto, &d, &NEW);
        assert!(old.is_some() || new.is_some(), "cut after {allowed} of {writes}: no key opens the volume");
        for got in [old, new].into_iter().flatten() {
            assert_eq!(got, expected, "cut after {allowed} of {writes}");
        }
    }
    println!("rekey: {writes} writes, each cut");
    // What is refused: the last slot emptied, a third key, the same name.
    let sealed = Sealed::open(done, crypto.clone(), |_, _, w| unwrap(&NEW, w)).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    assert!(matches!(rekey(&mut v, "new key", "new key", &wrapped), Err(Error::Encrypted(_))));
    assert!(v.device_mut().remove_key("new key").is_err(), "the last slot emptied");
    v.device_mut().add_key("second", &wrapped).unwrap();
    assert!(v.device_mut().add_key("third", &wrapped).is_err(), "a third slot");
    assert!(v.device_mut().add_key("second", &wrapped).is_err(), "a name twice");
    assert!(v.device_mut().remove_key("nobody").is_err());
    // And the volume id, which binds every seal, is not changed.
    assert!(matches!(v.set_volume_id([9; 16]), Err(Error::Encrypted(_))));
}

/// Snapshots, writable clones and roll backs (snap-2) on an encrypted
/// volume: every tree's blocks are the device's, so the seal tree covers
/// them all - a clone's and a kept tree's read back after a remount,
/// a cut anywhere in clone, write and roll back leaves the live tree as
/// before or as after and the volume sound, the seal tree's scrub finds
/// nothing wrong, and nothing is in the clear.
#[test]
fn snapshots_clones_and_roll_backs_on_an_encrypted_volume() {
    let crypto = Test::new();
    let start = disk(filled(&crypto));
    let change = |v: &mut Volume<Disk>| -> taajfs::volume::Result<()> {
        v.clone_snapshot("before", "trial")?;
        v.in_clone("trial", |v| {
            v.put("docs/secret.txt", b"rewritten in the clone, sealed")?;
            v.put("trial.bin", &pattern(70_000, 5))
        })?;
        v.roll_back_keeping("before", Some("undone"))
    };
    let before = read_whole(&crypto, start.clone_blocks()).unwrap();
    let mut whole = start.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let mut v = mounted(&crypto, whole).unwrap();
    change(&mut v).unwrap();
    let after = tree(&mut v).unwrap();
    assert_ne!(before, after, "the roll back changed the live tree");
    let mut d = disk_of(v);
    let total = usize::MAX - d.writes_left.take().unwrap();
    for allowed in 0..total {
        let cut_disk = cut(&crypto, &start, allowed, &change);
        let got = read_whole(&crypto, cut_disk.clone_blocks()).unwrap_or_else(|e| panic!("cut after {allowed} of {total}: {e}"));
        assert!(got == before || got == after, "cut after {allowed} of {total}: neither before nor after");
        let mut sealed = mounted(&crypto, cut_disk).unwrap().into_device();
        let report = taajfs::check::check(&mut sealed).unwrap();
        assert!(report.problems.is_empty(), "cut after {allowed} of {total}: {:?}", report.problems);
    }
    // Whole: remounted, each tree as it was left.
    let mut v = mounted(&crypto, d).unwrap();
    let secret = v.lookup("docs/secret.txt").unwrap();
    assert_eq!(v.read_all(&secret).unwrap(), b"the plaintext no disk thief may read");
    assert!(v.lookup("docs/after.txt").is_err(), "rolled back to before it");
    let kept = v.snapshot_lookup("undone", "docs/after.txt").unwrap();
    let mut out = vec![0; kept.size as usize];
    v.snapshot_read_at(&kept, 0, &mut out).unwrap();
    assert_eq!(out, b"written after the snapshot");
    let clone = v
        .in_clone("trial", |v| {
            let file = v.lookup("docs/secret.txt")?;
            let secret = v.read_all(&file)?;
            let file = v.lookup("trial.bin")?;
            let bin = v.read_all(&file)?;
            Ok((secret, bin))
        })
        .unwrap();
    assert_eq!(clone, (b"rewritten in the clone, sealed".to_vec(), pattern(70_000, 5)));
    // Deleted, the clone's blocks are free, and the volume sound.
    let free = v.free_blocks();
    v.delete_clone("trial").unwrap();
    assert!(v.free_blocks() >= free + 18, "{} {free}", v.free_blocks());
    let d = disk(v);
    for text in [&b"rewritten in the clone"[..], b"written after the snapshot", b"the plaintext no disk"] {
        assert!(!contains(&raw(&d), text), "{} in the clear", String::from_utf8_lossy(text));
    }
    let (counts, d) = scrub_seals(&crypto, d);
    assert_eq!((counts.mended, counts.lost), (0, 0), "{counts:?}");
    let mut sealed = mounted(&crypto, d).unwrap().into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

/// An encrypted volume with blocks in use near its end (`filled`, then
/// a file written after a filler that is removed): what a shrink must
/// move, its seal tree after.
fn high(crypto: &Test) -> MemDevice {
    let mut v = filled(crypto);
    v.put("filler.bin", &pattern(4_500_000, 5)).unwrap();
    v.put("docs/high.bin", &pattern(200_000, 6)).unwrap();
    v.delete("filler.bin").unwrap();
    disk(v)
}

/// The volume's size, as the superblock the mount took says.
fn size_of(crypto: &Test, disk: &MemDevice) -> u64 {
    mounted(crypto, disk.clone_blocks()).unwrap().superblock().total_blocks
}

#[test]
fn an_encrypted_volume_shrinks_its_seal_tree_moved_inside_the_old_end() {
    let crypto = Test::new();
    let start = high(&crypto);
    let before = read_whole(&crypto, start.clone_blocks()).unwrap();
    let mut v = mounted(&crypto, start.clone_blocks()).unwrap();
    let old = v.superblock().total_blocks;
    let most = v.device().shrink_limit();
    assert!(most < old && most > old - 100, "the seal tree's room: {most} of {old}");
    // Too little smaller: refused, and nothing changed; nor grown by
    // too little for the new tree to lie past the old (grow-crypt-1).
    assert!(matches!(v.resize(most + 1), Err(Error::SealRoom(m)) if m == most));
    let least = v.device().grow_least();
    assert!(matches!(v.resize(old + 10), Err(Error::SealGrowth(l)) if l == least));
    assert_eq!(v.superblock().total_blocks, old);
    // Over blocks in use: they are moved, then the tree.
    let target = 1200;
    v.resize(target).unwrap();
    assert_eq!(v.superblock().total_blocks, target);
    assert_eq!(v.device().blocks(), target);
    assert!(v.device().device_end() <= u64::from(old), "the new tree inside the old end");
    v.put("docs/after-shrink.txt", b"written at the new size").unwrap();
    let d = disk(v);
    // Remounted: the new size, the same files, a fsck clean.
    assert_eq!(size_of(&crypto, &d), target);
    let mut got = read_whole(&crypto, d.clone_blocks()).unwrap();
    assert_eq!(got.remove("docs/after-shrink.txt").as_deref(), Some(&b"written at the new size"[..]));
    assert_eq!(got, before);
    let mut sealed = mounted(&crypto, d.clone_blocks()).unwrap().into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // The seal tree's pieces all after the new end, in both copies,
    // and every one whole (a scrub mends none, loses none).
    for places in pieces(&crypto, &d) {
        assert!(places.iter().all(|&p| p >= target && u64::from(p) < u64::from(old)), "{places:?}");
    }
    let (counts, d) = scrub_seals(&crypto, d);
    assert!(counts.pieces > 0);
    assert_eq!((counts.mended, counts.lost), (0, 0));
    // A wrong key is still refused, before anything is read.
    assert_eq!(opens_with(&crypto, &d, &[9; 32]), None);
    assert!(matches!(
        Sealed::open(d.clone_blocks(), crypto.clone(), |_, _, w| unwrap(&[9; 32], w)),
        Err(OpenError::WrongKey(_))
    ));
    // Smaller again, from the new size: the tree moves once more.
    let mut v = mounted(&crypto, d).unwrap();
    let again = v.device().shrink_limit() - 50;
    v.resize(again).unwrap();
    let d = disk(v);
    assert_eq!(size_of(&crypto, &d), again);
    let mut got = read_whole(&crypto, d).unwrap();
    got.remove("docs/after-shrink.txt");
    assert_eq!(got, before);
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

#[test]
fn a_cut_at_every_write_of_an_encrypted_shrink_leaves_the_old_size_or_the_new() {
    let crypto = Test::new();
    let start = high(&crypto);
    let before = read_whole(&crypto, start.clone_blocks()).unwrap();
    let old = size_of(&crypto, &start);
    let target = 1200;
    let shrink: &dyn Fn(&mut Volume<Disk>) -> taajfs::volume::Result<()> = &|v| v.resize(target);
    let mut whole = start.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let mut v = mounted(&crypto, whole).unwrap();
    shrink(&mut v).unwrap();
    let mut d = disk_of(v);
    let total = usize::MAX - d.writes_left.take().unwrap();
    let mut sizes = BTreeMap::new();
    for allowed in 0..=total {
        let d = cut(&crypto, &start, allowed, shrink);
        let size = size_of(&crypto, &d);
        assert!(size == old || size == target, "cut after {allowed} of {total}: {size} blocks");
        *sizes.entry(size).or_insert(0) += 1;
        let got = read_whole(&crypto, d.clone_blocks()).unwrap_or_else(|e| panic!("cut after {allowed} of {total}: {e}"));
        assert_eq!(got, before, "cut after {allowed} of {total}");
        // Every few cuts, and around the switch, the volume cut is
        // written on, shrunk again (or still), and found sound.
        if allowed % 16 == 0 || allowed + 3 >= total {
            let mut v = mounted(&crypto, d).unwrap();
            v.put("after-the-cut.txt", b"written on").unwrap();
            v.resize(target).unwrap();
            let mut sealed = v.into_device();
            let report = taajfs::check::check(&mut sealed).unwrap();
            assert!(report.problems.is_empty(), "cut after {allowed}: {:?}", report.problems);
            let mut v = Volume::mount(sealed).unwrap();
            assert_eq!(v.superblock().total_blocks, target);
            assert_eq!(tree(&mut v).unwrap().get("after-the-cut.txt").map(Vec::as_slice), Some(&b"written on"[..]));
        }
    }
    println!("an encrypted shrink: {total} writes, each cut: {sizes:?}");
    assert!(sizes.get(&old).is_some() && sizes.get(&target).is_some());
    assert!(total > 50, "blocks past the new end moved, then the seal tree: {total} writes");
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

#[test]
fn an_encrypted_volume_with_copies_or_one_seal_copy_shrinks_too() {
    let crypto = Test::new();
    // Metadata copies (version 16): dropped, the volume shrunk, made
    // again at their new places.
    let mut v = mounted(&crypto, high(&crypto)).unwrap();
    v.allow_copies().unwrap();
    let before = tree(&mut v).unwrap();
    v.resize(1500).unwrap();
    let d = disk(v);
    let mut v = mounted(&crypto, d).unwrap();
    assert_eq!(v.superblock().total_blocks, 1500);
    assert_ne!(v.superblock().features() & FEATURE_COPIES, 0);
    assert_eq!(tree(&mut v).unwrap(), before);
    let mut sealed = v.into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let d_after = sealed.into_inner();
    // Through a cache, as the file service mounts it: shrunk again, the
    // writes held in the cache before the superblock that switches.
    let sealed = Sealed::open(d_after, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let mut v = Volume::mount(taajfs::Cache::new(sealed, 64)).unwrap();
    v.put("through-the-cache.txt", b"held, then sealed").unwrap();
    v.resize(1300).unwrap();
    v.put("after.txt", b"after the second shrink").unwrap();
    let d = v.into_device().into_device().into_inner();
    let mut v = mounted(&crypto, d).unwrap();
    assert_eq!(v.superblock().total_blocks, 1300);
    let got = tree(&mut v).unwrap();
    assert_eq!(got.get("through-the-cache.txt").map(Vec::as_slice), Some(&b"held, then sealed"[..]));
    assert_eq!(got.get("docs/high.bin"), before.get("docs/high.bin"));
    let report = taajfs::check::check(&mut v.into_device()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // A seal tree of one copy (crypto version 1) stays one.
    let mut c = crypto.clone();
    let mut master = [0u8; 32];
    c.random(&mut master);
    let wrapped = wrap(&mut c, &WRAPPING, &master);
    let mut sealed = Sealed::create_with_copies(MemDevice::new(1024), c, 1024, &master, ID, KEY_NAME, &wrapped, 1).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    v.put("one.txt", &pattern(100_000, 1)).unwrap();
    v.resize(600).unwrap();
    let mut v = mounted(&crypto, disk(v)).unwrap();
    assert_eq!(v.superblock().total_blocks, 600);
    assert_eq!(v.device().seal_copies().0, 1);
    assert_eq!(tree(&mut v).unwrap().get("one.txt"), Some(&pattern(100_000, 1)));
}

/// `disk` on a device `blocks` long: the volume as it was, the device
/// grown under it (a disk image made longer, a partition moved out).
fn on_bigger(disk: &MemDevice, blocks: usize) -> MemDevice {
    let mut d = disk.clone_blocks();
    d.blocks.resize(blocks, [0u8; BLOCK_SIZE]);
    d
}

#[test]
fn an_encrypted_volume_grows_its_seal_tree_written_past_the_old_one() {
    let crypto = Test::new();
    let start = on_bigger(&disk(filled(&crypto)), 4096);
    let before = read_whole(&crypto, start.clone_blocks()).unwrap();
    let old_pieces = pieces(&crypto, &start);
    let mut v = mounted(&crypto, start.clone_blocks()).unwrap();
    let old = v.superblock().total_blocks;
    let least = v.device().grow_least();
    assert_eq!(u64::from(least), v.device().device_end(), "past the old tree");
    assert!(least > old && least < old + 100, "{least} after {old}");
    // Too little bigger: refused, nothing changed. Past the device: no room.
    assert!(matches!(v.resize(least - 1), Err(Error::SealGrowth(l)) if l == least));
    assert!(matches!(v.resize(4000), Err(Error::Device(_))), "the tree for 4000 blocks is past 4096");
    assert_eq!(v.superblock().total_blocks, old);
    // What it may grow to, as the file service's growfs asks.
    let most = BlockDevice::blocks(v.device_mut()).unwrap();
    assert_eq!(Some(most), volume_blocks(4096).map(|(total, _)| total));
    let target = 3000;
    let free = v.free_blocks();
    v.resize(target).unwrap();
    assert_eq!(v.superblock().total_blocks, target);
    assert_eq!(v.device().blocks(), target);
    assert!(v.free_blocks() >= free + (target - old), "{} free, {free} before", v.free_blocks());
    // The new room used: more than the old volume held in all.
    v.put("docs/after-grow.bin", &pattern(9_000_000, 8)).unwrap();
    let d = disk(v);
    assert!(d.blocks[usize::try_from(least).unwrap()..3000].iter().any(|b| b.iter().any(|&x| x != 0)), "the old tree's blocks written as the volume's");
    // Remounted: the new size, the same files, a fsck clean.
    assert_eq!(size_of(&crypto, &d), target);
    let mut got = read_whole(&crypto, d.clone_blocks()).unwrap();
    assert_eq!(got.remove("docs/after-grow.bin"), Some(pattern(9_000_000, 8)));
    assert_eq!(got, before);
    let mut sealed = mounted(&crypto, d.clone_blocks()).unwrap().into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // Every piece of the new tree after the new end, every copy whole;
    // nothing of the old tree's places reused by the new one.
    let new_pieces = pieces(&crypto, &d);
    for places in &new_pieces {
        assert!(places.iter().all(|&p| p >= target && u64::from(p) < 4096), "{places:?}");
    }
    assert!(old_pieces.iter().flatten().all(|p| !new_pieces.iter().flatten().any(|q| q == p)));
    let (counts, d) = scrub_seals(&crypto, d);
    assert!(counts.pieces > 0);
    assert_eq!((counts.mended, counts.lost), (0, 0));
    for text in [&b"the plaintext no disk"[..], &pattern(9_000_000, 8)[8192..8256]] {
        assert!(!contains(&raw(&d), text), "{} in the clear", String::from_utf8_lossy(text));
    }
    assert_eq!(opens_with(&crypto, &d, &[9; 32]), None);
    // Grown again, as far as the device holds; then made smaller again.
    let mut v = mounted(&crypto, d).unwrap();
    let most = BlockDevice::blocks(v.device_mut()).unwrap();
    assert!(most > v.device().grow_least(), "{most}");
    v.resize(most).unwrap();
    assert!(v.device().device_end() <= 4096);
    assert_eq!(BlockDevice::blocks(v.device_mut()), Some(most), "nothing more to grow to");
    v.delete("docs/after-grow.bin").unwrap();
    let smaller = v.device().shrink_limit() - 20;
    v.resize(smaller).unwrap();
    let d = disk(v);
    assert_eq!(size_of(&crypto, &d), smaller);
    assert_eq!(read_whole(&crypto, d).unwrap(), before);
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

#[test]
fn a_cut_at_every_write_of_an_encrypted_grow_leaves_the_old_size_or_the_new() {
    let crypto = Test::new();
    // Blocks in use up to the end: every leaf of the tree written.
    let start = on_bigger(&high(&crypto), 4096);
    let least = mounted(&crypto, start.clone_blocks()).unwrap().device().grow_least();
    // The least grow - the new tree just past the old one's last place -
    // and a bigger one.
    for target in [least, 3000] {
        cut_through_a_grow(&crypto, &start, target);
    }
}

fn cut_through_a_grow(crypto: &Test, start: &MemDevice, target: u64) {
    let crypto = crypto.clone();
    let start = start.clone_blocks();
    let before = read_whole(&crypto, start.clone_blocks()).unwrap();
    let old = size_of(&crypto, &start);
    let grow: &dyn Fn(&mut Volume<Disk>) -> taajfs::volume::Result<()> = &|v| v.resize(target);
    let mut whole = start.clone_blocks();
    whole.writes_left = Some(usize::MAX);
    let mut v = mounted(&crypto, whole).unwrap();
    grow(&mut v).unwrap();
    let mut d = disk_of(v);
    let total = usize::MAX - d.writes_left.take().unwrap();
    let mut sizes = BTreeMap::new();
    for allowed in 0..=total {
        let d = cut(&crypto, &start, allowed, grow);
        let size = size_of(&crypto, &d);
        assert!(size == old || size == target, "cut after {allowed} of {total}: {size} blocks");
        *sizes.entry(size).or_insert(0) += 1;
        let got = read_whole(&crypto, d.clone_blocks()).unwrap_or_else(|e| panic!("cut after {allowed} of {total}: {e}"));
        assert_eq!(got, before, "cut after {allowed} of {total}");
        // Every few cuts, and around the switch: written on, grown again
        // (or still), and found sound.
        if allowed % 8 == 0 || allowed + 3 >= total {
            let mut v = mounted(&crypto, d).unwrap();
            v.put("after-the-cut.txt", b"written on").unwrap();
            v.resize(target).unwrap();
            let mut sealed = v.into_device();
            let report = taajfs::check::check(&mut sealed).unwrap();
            assert!(report.problems.is_empty(), "cut after {allowed}: {:?}", report.problems);
            let mut v = Volume::mount(sealed).unwrap();
            assert_eq!(v.superblock().total_blocks, target);
            assert_eq!(tree(&mut v).unwrap().get("after-the-cut.txt").map(Vec::as_slice), Some(&b"written on"[..]));
        }
    }
    println!("an encrypted grow to {target}: {total} writes, each cut: {sizes:?}");
    assert!(sizes.get(&old).is_some() && sizes.get(&target).is_some());
    assert!(total >= 20, "every leaf and node of the new tree, in both copies: {total} writes");
    assert_eq!(crypto.repeats.get(), 0, "a block key used twice");
}

/// Grown past a node of the seal tree (102 leaves, 13056 blocks) and so
/// a level more: the new tree's nodes made whole, none read from the
/// old tree's places for leaves it never had.
#[test]
fn an_encrypted_volume_grows_past_a_node_of_its_seal_tree_and_gains_a_level() {
    let crypto = Test::new();
    let start = on_bigger(&disk(filled(&crypto)), 16384);
    let before = read_whole(&crypto, start.clone_blocks()).unwrap();
    let mut v = mounted(&crypto, start).unwrap();
    let pieces_before = v.device_mut().committed_pieces().unwrap().len();
    v.resize(15000).unwrap();
    // The same leaves written, now under two nodes and a root above them.
    assert_eq!(v.device_mut().committed_pieces().unwrap().len(), pieces_before + 2, "a level more");
    v.put("docs/grown.txt", b"past a node of the seal tree").unwrap();
    let d = disk(v);
    assert_eq!(size_of(&crypto, &d), 15000);
    let mut got = read_whole(&crypto, d.clone_blocks()).unwrap();
    assert_eq!(got.remove("docs/grown.txt").as_deref(), Some(&b"past a node of the seal tree"[..]));
    assert_eq!(got, before);
    let (counts, d) = scrub_seals(&crypto, d);
    assert_eq!((counts.mended, counts.lost), (0, 0));
    let mut sealed = mounted(&crypto, d).unwrap().into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}

/// A device that cannot say how many blocks it holds (an image file):
/// a grow it has no room for is refused by reading the new tree's last
/// block, before anything is written.
#[test]
fn a_grow_with_no_room_on_a_device_that_cannot_say_its_size_writes_nothing() {
    let crypto = Test::new();
    let start = on_bigger(&disk(filled(&crypto)), 4096);
    let failing = Failing { inner: start.clone_blocks(), bad: HashSet::new() };
    let sealed = Sealed::open(failing, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    let old = v.superblock().total_blocks;
    // It cannot say: no growth offered (growfs then needs a number).
    assert_eq!(BlockDevice::blocks(v.device_mut()), Some(old));
    // The tree for 4000 blocks ends past 4096.
    assert!(matches!(v.resize(4000), Err(Error::Device(_))));
    assert_eq!(v.superblock().total_blocks, old);
    let after = v.into_device().into_inner().inner;
    assert!(after.blocks == start.blocks, "a refused grow wrote to the device");
    // With room, the same device grows.
    let failing = Failing { inner: after, bad: HashSet::new() };
    let sealed = Sealed::open(failing, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    v.resize(3000).unwrap();
    assert_eq!(v.superblock().total_blocks, 3000);
}

#[test]
fn an_encrypted_volume_with_copies_or_one_seal_copy_grows_too() {
    let crypto = Test::new();
    // Metadata copies (version 16): dropped, the volume grown, made again.
    let mut v = mounted(&crypto, on_bigger(&disk(filled(&crypto)), 4096)).unwrap();
    v.allow_copies().unwrap();
    let before = tree(&mut v).unwrap();
    v.resize(3200).unwrap();
    let d = disk(v);
    let mut v = mounted(&crypto, d).unwrap();
    assert_eq!(v.superblock().total_blocks, 3200);
    assert_ne!(v.superblock().features() & FEATURE_COPIES, 0);
    assert_eq!(tree(&mut v).unwrap(), before);
    let mut sealed = v.into_device();
    let report = taajfs::check::check(&mut sealed).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // Through a cache, as the file service mounts it, with writes held.
    let d = sealed.into_inner();
    let sealed = Sealed::open(on_bigger(&d, 6000), crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let mut v = Volume::mount(taajfs::Cache::new(sealed, 64)).unwrap();
    v.put("through-the-cache.txt", b"held, then sealed").unwrap();
    v.resize(4500).unwrap();
    v.put("after.txt", b"after the second grow").unwrap();
    let d = v.into_device().into_device().into_inner();
    let mut v = mounted(&crypto, d).unwrap();
    assert_eq!(v.superblock().total_blocks, 4500);
    let got = tree(&mut v).unwrap();
    assert_eq!(got.get("through-the-cache.txt").map(Vec::as_slice), Some(&b"held, then sealed"[..]));
    assert_eq!(got.get("after.txt").map(Vec::as_slice), Some(&b"after the second grow"[..]));
    assert_eq!(got.get("big.bin"), before.get("big.bin"));
    let report = taajfs::check::check(&mut v.into_device()).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    // A seal tree of one copy (crypto version 1) stays one.
    let mut c = crypto.clone();
    let mut master = [0u8; 32];
    c.random(&mut master);
    let wrapped = wrap(&mut c, &WRAPPING, &master);
    let mut sealed = Sealed::create_with_copies(MemDevice::new(1024), c, 1024, &master, ID, KEY_NAME, &wrapped, 1).unwrap();
    let total = sealed.blocks();
    format_encrypted(&mut sealed, total, ID).unwrap();
    let mut v = Volume::mount(sealed).unwrap();
    v.put("one.txt", &pattern(100_000, 1)).unwrap();
    let d = on_bigger(&disk(v), 2048);
    let mut v = mounted(&crypto, d).unwrap();
    v.resize(1800).unwrap();
    let mut v = mounted(&crypto, disk(v)).unwrap();
    assert_eq!(v.superblock().total_blocks, 1800);
    assert_eq!(v.device().seal_copies().0, 1);
    assert_eq!(tree(&mut v).unwrap().get("one.txt"), Some(&pattern(100_000, 1)));
}

/// A disk some of whose blocks cannot be read (taajfs-tests-1).
struct Failing {
    inner: MemDevice,
    bad: HashSet<u64>,
}

impl BlockDevice for Failing {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        if self.bad.contains(&number) {
            return Err(DeviceError::new("an unreadable sector"));
        }
        self.inner.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.inner.write_block(number, buffer)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}

#[test]
fn a_seal_tree_piece_unreadable_in_one_copy_is_read_from_the_other_and_in_both_is_the_disks_error() {
    let crypto = Test::new();
    let start = disk(filled(&crypto));
    let expected = tree(&mut mounted(&crypto, start.clone_blocks()).unwrap()).unwrap();
    let places = pieces(&crypto, &start);
    let open = |bad: HashSet<u64>| {
        let failing = Failing { inner: start.clone_blocks(), bad };
        Volume::mount(Sealed::open(failing, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap())
    };
    // Every piece's first copy unreadable: all of it read from the second.
    let mut v = open(places.iter().map(|p| p[0]).collect()).unwrap();
    assert_eq!(tree(&mut v).unwrap(), expected);
    // Both copies of every leaf unreadable: what is under them is not
    // read - an error the disk gave, never other data.
    let leaves: HashSet<u64> = places.iter().flatten().copied().collect();
    match open(leaves) {
        Err(Error::Device(error)) => assert!(error.to_string().contains("unreadable"), "{error}"),
        Err(other) => panic!("not the disk's error: {other}"),
        Ok(mut v) => match tree(&mut v) {
            Err(Error::Device(error)) => assert!(error.to_string().contains("unreadable"), "{error}"),
            other => panic!("read with its seal tree unreadable: {other:?}"),
        },
    }
    // One copy unreadable and the other not opening: still the disk's
    // error - the unread copy may be whole, so it is not damage, and a
    // mount must not pass a slot over for it (taajfs-fallback-1).
    let mut damaged = start.clone_blocks();
    for piece in &places {
        damaged.blocks[piece[1] as usize][7] ^= 1;
    }
    // The scrub, on the same disk: each such piece counted lost, and it
    // goes on - it does not stop at the first (as it did before). Every
    // copy unread: the disk's error still.
    let unread: HashSet<u64> = places.iter().map(|p| p[0]).collect();
    let mut sealed = Sealed::open(Failing { inner: damaged.clone_blocks(), bad: unread.clone() }, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let counts = sealed.scrub_seals().expect("the scrub goes on past a piece unread in one copy");
    assert!(counts.lost >= 1, "{counts:?}");
    let all: HashSet<u64> = places.iter().flatten().copied().collect();
    let mut sealed = Sealed::open(Failing { inner: start.clone_blocks(), bad: all }, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    assert!(sealed.scrub_seals().is_err(), "no copy of the root read: the disk's error");
    let failing = Failing { inner: damaged, bad: unread };
    match Sealed::open(failing, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).map(Volume::mount) {
        Err(_) => {}
        Ok(Err(Error::Device(error))) => assert!(error.to_string().contains("unreadable"), "{error}"),
        Ok(Err(other)) => panic!("not the disk's error: {other}"),
        Ok(Ok(mut v)) => {
            assert!(v.fallen_back().is_none(), "fell back for an unread copy: {:?}", v.fallen_back());
            match tree(&mut v) {
                Err(Error::Device(error)) => assert!(error.to_string().contains("unreadable"), "{error}"),
                other => panic!("read with one copy unread, the other damaged: {other:?}"),
            }
        }
    }
}

#[test]
fn what_the_sealed_device_passes_through_or_refuses() {
    let crypto = Test::new();
    let v = made(&crypto, 512);
    let mut d = disk(v);
    let total = Sealed::open(d.clone_blocks(), crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap().blocks();
    // A block never written reads as zeros, whatever the disk holds.
    let never = total - 1;
    d.blocks[never as usize] = [0xAB; BLOCK_SIZE];
    let mut sealed = Sealed::open(d.clone_blocks(), crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    assert!(!sealed.written(never).unwrap());
    let mut block = [0x11u8; BLOCK_SIZE];
    sealed.read_block(never, &mut block).unwrap();
    assert_eq!(block, [0; BLOCK_SIZE]);
    assert_eq!(sealed.volume_id(), ID);
    assert_eq!(sealed.cache_counts(), None);
    // The superblocks: read in a run as one by one, and from the medium.
    let mut both = vec![0u8; 2 * BLOCK_SIZE];
    sealed.read_blocks(0, &mut both).unwrap();
    let (mut a, mut b, mut medium) = ([0u8; BLOCK_SIZE], [0u8; BLOCK_SIZE], [0u8; BLOCK_SIZE]);
    sealed.read_block(0, &mut a).unwrap();
    sealed.read_block(1, &mut b).unwrap();
    sealed.read_medium(0, &mut medium).unwrap();
    assert_eq!((&both[..BLOCK_SIZE], &both[BLOCK_SIZE..]), (&a[..], &b[..]));
    assert_eq!(medium, a);
    // Discards off (the default on an encrypted volume): none reaches
    // the disk.
    sealed.discard(10, 4).unwrap();
    assert!(!sealed.discards());
    // A key's name that is not one: refused, the slots as they were.
    assert!(sealed.add_key("", &[0; WRAPPED_SIZE]).is_err());
    assert!(sealed.add_key("nul\0inside", &[0; WRAPPED_SIZE]).is_err());
    assert_eq!(sealed.key_names(), vec![KEY_NAME.to_string()]);
    // A superblock of another size than the seal tree's, unasked:
    // refused, block 0 as it was; a shrink past the room it has, too.
    let before = sealed.into_inner().blocks[0];
    let mut sealed = Sealed::open(d.clone_blocks(), crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let mut whole = taajfs::format::empty_block();
    sealed.read_block(0, &mut whole).unwrap();
    let mut sb = taajfs::format::Superblock::parse(&whole);
    sb.total_blocks = total - 50;
    let forged = sb.sealed().to_block();
    assert!(taajfs::format::Superblock::block_is_valid(&forged));
    assert!(sealed.write_block(0, &forged).is_err());
    assert!(sealed.shrink_to(sealed.shrink_limit() + 1).is_err());
    assert!(sealed.shrink_to(7).is_err());
    assert_eq!(sealed.into_inner().blocks[0], before);
    // Key slots through a cache, as the file service holds the device.
    let sealed = Sealed::open(d, crypto.clone(), |_, _, w| unwrap(&WRAPPING, w)).unwrap();
    let mut cached = taajfs::Cache::new(sealed, 8);
    use taajfs::seal::KeySlots;
    KeySlots::add_key(&mut cached, "second", &[3; WRAPPED_SIZE]).unwrap();
    assert_eq!(cached.device_mut().key_names(), vec![KEY_NAME.to_string(), "second".to_string()]);
    KeySlots::remove_key(&mut cached, "second").unwrap();
    assert_eq!(cached.device_mut().key_names(), vec![KEY_NAME.to_string()]);
}

/// k184-rest-4: a wiped removal on an encrypted volume is the removal
/// only, and says so (Sealed), not that it wiped.
#[test]
fn a_wiped_removal_on_an_encrypted_volume_says_it_only_removed() {
    let crypto = Test::new();
    let mut v = made(&crypto, 2048);
    v.put("disk.key", &pattern(32, 9)).unwrap();
    assert_eq!(v.delete_wiped("disk.key").unwrap(), Wiped::Sealed);
    assert!(v.lookup("disk.key").is_err());
    // Begun (k184-wipe-1): the same, nothing owed.
    v.put("other.key", &pattern(32, 8)).unwrap();
    assert_eq!(v.delete_wiped_begin("other.key").unwrap(), taajfs::WipeBegun::Sealed);
    assert!(v.lookup("other.key").is_err());
    assert!(v.wipe_owed_start().unwrap().is_none());
    let mut v = mounted(&crypto, disk(v)).unwrap();
    assert!(v.lookup("disk.key").is_err());
    assert_eq!(v.wipe_owed().unwrap(), None);
}

#[test]
fn an_encrypted_volume_is_not_grown_past_max_blocks17_nor_raised_to_26() {
    // Version 26 (fs-pool-1) is never an encrypted volume's: its MAC
    // does not cover the generation's high word, its seals keep u32
    // generations. A grow past where 26 begins is refused, with its own
    // error, before anything is written.
    let crypto = Test::new();
    let mut v = made(&crypto, 1024);
    v.put("kept.txt", b"before").unwrap();
    let before = disk(v);
    let mut v = mounted(&crypto, before.clone_blocks()).unwrap();
    let total = v.superblock().total_blocks;
    assert!(matches!(v.resize(taajfs::format::MAX_BLOCKS17 + 1), Err(Error::Encrypted(_))));
    assert!(matches!(v.allow_big(), Err(Error::Encrypted(_))));
    assert_eq!((v.superblock().total_blocks, v.superblock().version), (total, VERSION_ENCRYPTED));
    assert_eq!(raw(&disk(v)), raw(&before), "nothing written");
    let mut v = mounted(&crypto, before).unwrap();
    let file = v.lookup("kept.txt").unwrap();
    assert_eq!(v.read_all(&file).unwrap(), b"before");
}
