//! ext4 written (ext4-3): files' bytes in place, past their end, into
//! holes; files cut and grown - on volumes mkfs.ext4 makes with its
//! default features and others, checked after by e2fsck -fn (clean) and
//! by debugfs (each file byte for byte as ours meant it). A cut after any
//! write of a change leaves a volume that ext4-2's replay and e2fsck's
//! both bring to the change whole or not at all.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use common::*;
use ext4::{Error, Ext4, MemDevice};

fn fill(root: &Path) {
    fs::write(root.join("small.txt"), b"hello from the host\n").unwrap();
    fs::write(root.join("big.bin"), bytes(700_000, 1)).unwrap();
    fs::write(root.join("empty"), b"").unwrap();
    fs::write(root.join("tiny"), b"x").unwrap();
    let sparse = fs::File::create(root.join("sparse")).unwrap();
    sparse.set_len(2_000_000).unwrap();
    use std::os::unix::fs::FileExt;
    sparse.write_all_at(b"in the middle", 1_000_000).unwrap();
    fs::create_dir(root.join("d")).unwrap();
    fs::write(root.join("d/inner"), bytes(5000, 9)).unwrap();
}

const PATHS: [&str; 7] = ["small.txt", "big.bin", "empty", "tiny", "sparse", "d/inner", "frag"];

/// What each file holds as made.
fn model() -> BTreeMap<String, Vec<u8>> {
    let mut m = BTreeMap::new();
    m.insert("small.txt".into(), b"hello from the host\n".to_vec());
    m.insert("big.bin".into(), bytes(700_000, 1));
    m.insert("empty".into(), Vec::new());
    m.insert("tiny".into(), b"x".to_vec());
    let mut sparse = vec![0u8; 2_000_000];
    sparse[1_000_000..1_000_013].copy_from_slice(b"in the middle");
    m.insert("sparse".into(), sparse);
    m.insert("d/inner".into(), bytes(5000, 9));
    m
}

fn put(m: &mut BTreeMap<String, Vec<u8>>, name: &str, offset: usize, data: &[u8]) {
    let f = m.entry(name.to_string()).or_default();
    if f.len() < offset + data.len() {
        f.resize(offset + data.len(), 0);
    }
    f[offset..offset + data.len()].copy_from_slice(data);
}

/// The changes, on `v`, and on the model `m`.
fn changes(v: &mut Ext4<MemDevice>, m: &mut BTreeMap<String, Vec<u8>>, block: usize) {
    let w = |v: &mut Ext4<MemDevice>, m: &mut BTreeMap<String, Vec<u8>>, name: &str, offset: usize, data: &[u8]| {
        let n = v.lookup(name).unwrap();
        v.write(n, offset as u64, data).unwrap_or_else(|e| panic!("writing {name} at {offset}: {e}"));
        put(m, name, offset, data);
    };
    let t = |v: &mut Ext4<MemDevice>, m: &mut BTreeMap<String, Vec<u8>>, name: &str, size: usize| {
        let n = v.lookup(name).unwrap();
        v.truncate(n, size as u64).unwrap_or_else(|e| panic!("cutting {name} to {size}: {e}"));
        m.get_mut(name).unwrap().resize(size, 0);
    };
    // In place, within a block and across blocks.
    w(v, m, "big.bin", 1000, &bytes(5000, 50));
    w(v, m, "small.txt", 6, b"FROM");
    // Past the end: appended, and after a gap (a hole between).
    w(v, m, "small.txt", 20, b"and more, appended\n");
    w(v, m, "empty", 3 * block + 100, b"after a hole");
    // Into a hole in the middle.
    w(v, m, "sparse", 500_000, &bytes(10_000, 7));
    // Cut: within a block (its tail zeroed), and to nothing; grown with
    // a hole; then written past the old end.
    t(v, m, "big.bin", 300_001);
    t(v, m, "d/inner", 0);
    t(v, m, "tiny", 100_000);
    w(v, m, "tiny", 50_000, b"in the grown part");
    w(v, m, "big.bin", 300_001, b"after the cut");
}

#[test]
fn files_are_written_in_place_grown_and_cut() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &[][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"][..]), ("1k", &["-b", "1024"][..]), ("no-csum", &["-O", "^metadata_csum"][..]), ("ext4-32bit", &["-O", "^64bit,^metadata_csum"][..])] {
        let dir = scratch(&format!("w-{name}"));
        let image = make(&dir, args, 32, &fill);
        features(&dir, name, &image);
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        assert_eq!(v.read_only_because(), None, "{name}");
        v.set_clock(|| 1_765_432_100_123_456_789);
        let block = v.block_size() as usize;
        let mut m = model();
        changes(&mut v, &mut m, block);
        // A file of many extents: every other block, till the tree needs
        // node blocks (and with 1 KiB blocks, two levels of them).
        let frag = v.lookup("d/inner").unwrap();
        for k in 0..400 {
            let data = bytes(block, k as u8);
            v.write(frag, (2 * k * block) as u64, &data).unwrap_or_else(|e| panic!("{name}: frag block {k}: {e}"));
            put(&mut m, "d/inner", 2 * k * block, &data);
        }
        let image = v.into_device().0;
        let (clean, said) = fsck(&dir, &image);
        assert!(clean, "{name}: e2fsck -fn with 400 extents: {said}");
        let got = dump(&dir, &image, &["d/inner"]);
        assert!(got["d/inner"].as_deref() == Some(&m["d/inner"][..]), "{name}: the file of 400 extents");
        // Its tree has node blocks (debugfs's levels): two levels of them
        // with 1 KiB blocks (84 extents a node), one with 4 KiB.
        let tree = debugfs(&dir, &image, "ex d/inner\n");
        let deepest = tree.lines().filter_map(|l| l.trim().split('/').next()?.trim().parse::<u32>().ok()).max().unwrap_or(0);
        assert_eq!(deepest, if block == 1024 { 2 } else { 1 }, "{name}: {tree}");
        // Cut back to one block: the tree back in the inode, its nodes
        // freed.
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        v.truncate(frag, block as u64 + 1).unwrap();
        m.get_mut("d/inner").unwrap().resize(block + 1, 0);
        let image = v.into_device().0;
        let (clean, said) = fsck(&dir, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        let got = dump(&dir, &image, &PATHS[..6]);
        for (path, want) in &m {
            assert_eq!(got[path].as_deref().map(<[u8]>::len), Some(want.len()), "{name}: {path}'s length");
            assert!(got[path].as_deref() == Some(&want[..]), "{name}: {path}'s bytes");
        }
        // Ours reads it back the same, mounted again.
        let mut again = Ext4::mount(MemDevice(image)).unwrap();
        for (path, want) in &m {
            let n = again.lookup(path).unwrap();
            let mut out = vec![0u8; want.len() + 10];
            let k = again.read(n, 0, &mut out).unwrap();
            assert!(k == want.len() && &out[..k] == &want[..], "{name}: ours reads {path}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
    let _ = Error::Full;
}

type Op = fn(&mut Ext4<Cut>) -> Result<(), Error>;

/// Every file of `paths` as ours reads it from `image` (None: not
/// there).
fn ours(image: Vec<u8>, paths: &[&str]) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut v = Ext4::mount(MemDevice(image)).unwrap();
    paths
        .iter()
        .map(|p| {
            let got = v.lookup(p).ok().map(|n| {
                let size = v.stat(n).unwrap().size as usize;
                let mut out = vec![0u8; size];
                v.read(n, 0, &mut out).unwrap();
                out
            });
            (p.to_string(), got)
        })
        .collect()
}

/// Cuts `op` on `start` after each of its writes: each cut volume, as
/// ext4-2's replay reads it and as e2fsck -fy leaves it (then clean by
/// e2fsck -fn), holds every file as before the change or as after it -
/// all of them the one or all the other.
fn cut_everywhere(dir: &Path, what: &str, start: &[u8], op: Op, paths: &[&str]) -> usize {
    let mut whole = Ext4::mount(Cut { bytes: start.to_vec(), allowed: usize::MAX, writes: 0 }).unwrap();
    whole.set_clock(|| 1_765_432_100_000_000_000);
    op(&mut whole).unwrap_or_else(|e| panic!("{what}: {e}"));
    let after = whole.into_device();
    let total = after.writes;
    let before = ours(start.to_vec(), paths);
    let after = ours(after.bytes, paths);
    assert_ne!(before, after, "{what}: the change changed nothing");
    for allowed in 0..total {
        let mut v = Ext4::mount(Cut { bytes: start.to_vec(), allowed, writes: 0 }).unwrap();
        v.set_clock(|| 1_765_432_100_000_000_000);
        let _ = op(&mut v);
        let cut = v.into_device().bytes;
        let replayed = ours(cut.clone(), paths);
        assert!(replayed == before || replayed == after, "{what}, cut after {allowed} of {total}: ext4-2's replay is neither before nor after");
        let (fixed, code, said) = fsck_fix(dir, &cut);
        assert!(code <= 1, "{what}, cut after {allowed} of {total}: e2fsck -fy exit {code}: {said}");
        let (clean, said) = fsck(dir, &fixed);
        assert!(clean, "{what}, cut after {allowed} of {total}: e2fsck -fn after -fy: {said}");
        let theirs = dump(dir, &fixed, paths);
        assert!(theirs == before || theirs == after, "{what}, cut after {allowed} of {total}: e2fsck's replay is neither before nor after");
        // e2fsck -fy changes only what a replay does: nothing was wrong.
        let (_, said) = fsck(dir, &cut);
        assert!(!said.contains("Fix? no") || said.contains("journal") || said.contains("recovery"), "{what}, cut after {allowed} of {total}: e2fsck -fn finds damage: {said}");
    }
    total
}

#[test]
fn a_cut_at_any_write_of_a_file_change_leaves_it_whole_or_not_at_all() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &[][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"][..]), ("1k", &["-b", "1024"][..]), ("journal-v3", &[][..])] {
        let dir = scratch(&format!("w-cut-{name}"));
        let mut image = make(&dir, args, 32, &fill);
        if name == "journal-v3" {
            image = journal_v3(&dir, &image);
        }
        features(&dir, name, &image);
        // d/inner as four extents (every other block): the fifth needs a
        // node block.
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let block = v.block_size();
        let inner = v.lookup("d/inner").unwrap();
        v.truncate(inner, 0).unwrap();
        for k in 0..4 {
            v.write(inner, 2 * k * block, &bytes(block as usize, k as u8)).unwrap();
        }
        let image = v.into_device().0;
        let paths = &PATHS[..6];
        let cases: [(&str, Op); 4] = [
            ("appended", |v| {
                let n = v.lookup("small.txt")?;
                v.write(n, 20, &bytes(9000, 3)).map(drop)
            }),
            ("cut within a block", |v| {
                let n = v.lookup("big.bin")?;
                v.truncate(n, 300_001)
            }),
            ("written in place", |v| {
                let n = v.lookup("big.bin")?;
                v.write(n, 4000, b"in place").map(drop)
            }),
            ("a fifth extent: a node block", |v| {
                let n = v.lookup("d/inner")?;
                let block = v.block_size();
                v.write(n, 8 * block, &bytes(block as usize, 4)).map(drop)
            }),
        ];
        for (what, op) in cases {
            let total = cut_everywhere(&dir, &format!("{name}: {what}"), &image, op, paths);
            assert!(total > 0);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn volumes_not_written_say_why() {
    if !have_tools() {
        return;
    }
    let dir = scratch("w-refused");
    for (args, why) in [
        (&["-O", "^has_journal"][..], "it has no journal (ext2's), and every change here goes through one"),
        (&["-O", "inline_data"][..], "it uses inline_data, which is not written here"),
        (&["-O", "bigalloc", "-C", "16384"][..], "it uses bigalloc, which is not written here"),
    ] {
        let image = make(&dir, args, 32, &fill);
        let mut v = Ext4::mount(MemDevice(image)).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert_eq!(v.read_only_because(), Some(why), "{args:?}");
        let n = v.lookup("small.txt").unwrap();
        assert_eq!(v.write(n, 0, b"x"), Err(Error::ReadOnly(why)));
        assert_eq!(v.truncate(n, 0), Err(Error::ReadOnly(why)));
    }
    // Not cleanly unmounted: its state says so.
    let mut image = make(&dir, &[], 32, &fill);
    image[1024 + 0x3A] &= !1;
    // (metadata_csum: the superblock's checksum set again.)
    let sum = ext4::crc32c(!0, &image[1024..1024 + 0x3FC]);
    image[1024 + 0x3FC..1024 + 0x400].copy_from_slice(&sum.to_le_bytes());
    let v = Ext4::mount(MemDevice(image)).unwrap();
    assert_eq!(v.read_only_because(), Some("it was not unmounted cleanly: e2fsck should check it first"));
    // A device that cannot be written: the store says so.
    let mut v = Ext4::mount(MemDevice(make(&dir, &[], 32, &fill))).unwrap();
    v.set_read_only("the disk is read-only");
    assert_eq!(v.read_only_because(), Some("the disk is read-only"));
    // Ext3's volumes (no extents: files of indirect blocks) are not
    // written; a directory's bytes are not a file's.
    let image = make(&dir, &["-t", "ext3"], 32, &fill);
    let v = Ext4::mount(MemDevice(image)).unwrap();
    assert_eq!(v.read_only_because(), Some("its files are ext3's (no extents feature), mapped by indirect blocks, which are not written here"));
    let mut v = Ext4::mount(MemDevice(make(&dir, &[], 32, &fill))).unwrap();
    let d = v.lookup("d").unwrap();
    assert_eq!(v.write(d, 0, b"x"), Err(Error::IsDirectory));
    fs::remove_dir_all(&dir).unwrap();
}
