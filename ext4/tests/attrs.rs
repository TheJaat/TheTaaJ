//! What else a file has (ext4-4, ext4-5): symbolic links made fast and
//! slow; mode, owner and times set; a file removed while open kept in the
//! orphan file (the list without one, or with it full), then freed (by
//! us, by e2fsck, by our next mount); orphans another writer left in the
//! orphan file freed at our mount; a file
//! with an extended attributes block - one block shared by two files -
//! removed. Checked by e2fsck -fn and debugfs, on mkfs.ext4's defaults,
//! on metadata_csum,64bit asked for, and without an orphan file; a cut at
//! every write of each.

mod common;

use std::fs;
use std::path::Path;

use common::*;
use ext4::{Error, Ext4, MemDevice, ROOT};

/// mkfs.ext4's defaults (an orphan file among them), metadata_csum and
/// 64bit asked for, and one without an orphan file (the orphan list).
const VOLUMES: [(&str, &[&str]); 3] = [
    ("default", &[]),
    ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"]),
    ("no-orphan-file", &["-O", "^orphan_file"]),
];

/// The superblock's first orphan on the list, and whether orphan_present
/// is set.
fn orphan_marks(image: &[u8]) -> (u32, bool) {
    let at = |o: usize| u32::from_le_bytes(image[1024 + o..1024 + o + 4].try_into().unwrap());
    (at(0xE8), at(0x64) & 0x10000 != 0)
}

fn fill(root: &Path) {
    fs::write(root.join("a.txt"), b"made by mkfs\n").unwrap();
    fs::write(root.join("b.bin"), bytes(50_000, 2)).unwrap();
    fs::create_dir(root.join("d")).unwrap();
}

/// debugfs's `stat` of `path`.
fn stat(d: &Path, image: &[u8], path: &str) -> String {
    debugfs(d, image, &format!("stat \"{path}\"\n"))
}

#[test]
fn symbolic_links_are_made_fast_and_slow() {
    if !have_tools() {
        return;
    }
    for (name, args) in VOLUMES {
        let d = scratch(&format!("a-links-{name}"));
        let image = make(&d, args, 32, &fill);
        features(&d, name, &image);
        let free = Ext4::mount(MemDevice(image.clone())).unwrap().free_blocks();
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let fast_target = b"a.txt";
        let slow_target = "a directory/".repeat(10).into_bytes();
        let fast = v.symlink(ROOT, b"fast", fast_target).unwrap();
        let sub = v.lookup("d").unwrap();
        let slow = v.symlink(sub, b"slow", &slow_target).unwrap();
        assert_eq!(v.symlink(ROOT, b"fast", b"x"), Err(Error::Exists));
        assert_eq!(v.symlink(ROOT, b"empty", b""), Err(Error::Name));
        assert_eq!(v.read_link(fast).unwrap(), fast_target);
        assert_eq!(v.read_link(slow).unwrap(), slow_target);
        assert_eq!(v.free_blocks(), free - 1, "{name}: one block, the slow link's");
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        let s = stat(&d, &image, "fast");
        assert!(s.contains("Type: symlink") && s.contains("Fast link dest: \"a.txt\""), "{name}: {s}");
        let s = stat(&d, &image, "d/slow");
        assert!(s.contains("Type: symlink") && s.contains(&format!("Size: {}", slow_target.len())) && s.contains("EXTENTS:"), "{name}: {s}");
        // Removed: the slow one's block given back.
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let slow = v.lookup("d/slow").unwrap();
        assert_eq!(v.read_link(slow).unwrap(), slow_target, "{name}: ours, mounted again");
        v.unlink(ROOT, b"fast").unwrap();
        v.unlink(sub, b"slow").unwrap();
        assert_eq!(v.free_blocks(), free);
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn after removing them: {said}");
        fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn mode_owner_and_times_are_set() {
    if !have_tools() {
        return;
    }
    for (name, args) in VOLUMES {
        let d = scratch(&format!("a-meta-{name}"));
        let mut v = Ext4::mount(MemDevice(make(&d, args, 32, &fill))).unwrap();
        v.set_clock(|| 1_765_432_100_000_000_000);
        let a = v.lookup("a.txt").unwrap();
        let dir = v.lookup("d").unwrap();
        v.set_mode(a, 0o4751).unwrap();
        v.set_mode(dir, 0o700).unwrap();
        v.set_owner(a, 70_000, 1234).unwrap();
        v.set_times(a, Some(1_234_567_890_123_456_789), Some(1_600_000_000_987_654_321)).unwrap();
        v.set_times(dir, None, Some(5_000_000_000_000_000_000)).unwrap();
        let s = v.stat(a).unwrap();
        assert_eq!((s.mode & 0o7777, s.owner, s.group), (0o4751, 70_000, 1234));
        assert_eq!(s.modified.as_nanoseconds(), 1_600_000_000_987_654_321);
        assert_eq!(s.accessed.as_nanoseconds(), 1_234_567_890_123_456_789);
        assert_eq!(s.changed.as_nanoseconds(), 1_765_432_100_000_000_000);
        // Past 2038: the epoch bits.
        assert_eq!(v.stat(dir).unwrap().modified.as_nanoseconds(), 5_000_000_000_000_000_000);
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        let s = stat(&d, &image, "a.txt");
        assert!(s.contains("Mode:  04751") && s.contains("User: 70000") && s.contains("Group:  1234"), "{name}: {s}");
        assert!(s.contains("mtime: 0x5f5e1000:eb79a2c4") || s.contains("0x5f5e1000"), "{name}: {s}");
        let s = stat(&d, &image, "d");
        assert!(s.contains("Type: directory") && s.contains("Mode:  0700"), "{name}: {s}");
        fs::remove_dir_all(&d).unwrap();
    }
}

/// The volume's free counts, as a fresh mount reads them.
fn counts(image: &[u8]) -> (u64, u32) {
    let v = Ext4::mount(MemDevice(image.to_vec())).unwrap();
    (v.free_blocks(), v.free_inodes())
}

#[test]
fn a_file_removed_while_open_stays_until_let_go() {
    if !have_tools() {
        return;
    }
    for (name, args) in VOLUMES {
        let d = scratch(&format!("a-orphan-{name}"));
        let start = make(&d, args, 32, &fill);
        let before = counts(&start);
        let mut v = Ext4::mount(MemDevice(start.clone())).unwrap();
        let n = v.create(ROOT, b"open", 0o644).unwrap();
        v.write(n, 0, &bytes(30_000, 4)).unwrap();
        // Removed while open: no name, its bytes still read.
        assert_eq!(v.orphan(ROOT, b"open").unwrap(), n);
        assert_eq!(v.lookup("open"), Err(Error::NotFound));
        let with_file = name != "no-orphan-file";
        let mut out = vec![0u8; 30_000];
        assert_eq!(v.read(n, 0, &mut out).unwrap(), 30_000);
        assert_eq!(out, bytes(30_000, 4));
        v.write(n, 30_000, b"written after its name went").unwrap();
        let held = v.into_device().0;
        // In the orphan file (orphan_present set, the list empty), or on
        // the list.
        let expected = if with_file { (0, true) } else { (n, false) };
        assert_eq!(orphan_marks(&held), expected, "{name}: where the orphan is kept");
        // Cut off now (the power, the service): e2fsck frees it from the
        // orphan list, and so does our next mount.
        let (fixed, code, said) = fsck_fix(&d, &held);
        assert!(code <= 1, "{name}: e2fsck -fy: {said}");
        assert!(said.contains("orphan"), "{name}: e2fsck did not see the orphan: {said}");
        let (clean, said) = fsck(&d, &fixed);
        assert!(clean, "{name}: e2fsck -fn after -fy: {said}");
        assert_eq!(counts(&fixed), before, "{name}: e2fsck gave it all back");
        let ours = Ext4::mount(MemDevice(held.clone())).unwrap();
        assert_eq!(ours.read_only_because(), None);
        let ours = ours.into_device().0;
        let (clean, said) = fsck(&d, &ours);
        assert!(clean, "{name}: e2fsck -fn after our mount cleared it: {said}");
        assert_eq!(counts(&ours), before, "{name}: our mount gave it all back");
        assert_eq!(orphan_marks(&ours), (0, false), "{name}: our mount emptied the orphan file and list");
        // Let go: freed.
        let mut v = Ext4::mount(MemDevice(start.clone())).unwrap();
        let n = v.create(ROOT, b"open", 0o644).unwrap();
        v.write(n, 0, &bytes(30_000, 4)).unwrap();
        let m = v.create(ROOT, b"second", 0o644).unwrap();
        v.orphan(ROOT, b"open").unwrap();
        v.orphan(ROOT, b"second").unwrap();
        v.release_orphan(n).unwrap();
        v.release_orphan(m).unwrap();
        let image = v.into_device().0;
        assert_eq!(orphan_marks(&image), (0, false), "{name}: let go, nothing left an orphan");
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn after letting go: {said}");
        assert_eq!(counts(&image), before);
        // Given a name again (a rename that failed, put back); and one
        // name of two taken: nothing kept aside.
        let mut v = Ext4::mount(MemDevice(start.clone())).unwrap();
        let n = v.create(ROOT, b"open", 0o644).unwrap();
        v.write(n, 0, b"kept").unwrap();
        v.orphan(ROOT, b"open").unwrap();
        v.adopt(n, ROOT, b"back").unwrap();
        let b = v.lookup("b.bin").unwrap();
        let dir = v.lookup("d").unwrap();
        v.link(b, dir, b"b again").unwrap();
        assert_eq!(v.orphan(ROOT, b"b.bin").unwrap(), b);
        v.release_orphan(b).unwrap();
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn after putting back: {said}");
        let got = dump(&d, &image, &["back", "d/b again", "b.bin"]);
        assert_eq!(got["back"].as_deref(), Some(&b"kept"[..]));
        assert_eq!(got["d/b again"].as_deref(), Some(&bytes(50_000, 2)[..]));
        assert_eq!(got["b.bin"], None);
        fs::remove_dir_all(&d).unwrap();
    }
}

/// `image` with an extended attribute too big for the inode on `a.txt`
/// and `b.bin` sharing the block it is in (refcount 2), as Linux's
/// mbcache shares identical ones: debugfs's ea_set makes the block, the
/// rest set by hand. Its block number.
fn shared_attributes(d: &Path, image: &[u8]) -> (Vec<u8>, u64) {
    let value = d.join("value");
    fs::write(&value, vec![b'v'; 1500]).unwrap();
    let path = d.join("xattr.img");
    fs::write(&path, image).unwrap();
    let run = |script: &str| {
        let out = std::process::Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__").args(["-w", "-R", script]).arg(&path).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
    };
    run(&format!("ea_set -f {} a.txt user.big", value.display()));
    let s = run("stat a.txt");
    let acl: u64 = s.split("File ACL: ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    assert!(acl != 0, "debugfs put the attribute in the inode: {s}");
    let s = run("stat b.bin");
    let blocks: u64 = s.split("Blockcount: ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    run(&format!("sif b.bin file_acl {acl}"));
    let sectors = 4096 / 512;
    run(&format!("sif b.bin blocks {}", blocks + sectors));
    let mut bytes = fs::read(&path).unwrap();
    let at = (acl * 4096) as usize;
    bytes[at + 4..at + 8].copy_from_slice(&2u32.to_le_bytes());
    // Its checksum (metadata_csum): the volume's seed, the block's number,
    // the block with the checksum as 0.
    let sb = &bytes[1024..2048];
    let seed = if u32::from_le_bytes(sb[0x60..0x64].try_into().unwrap()) & 0x2000 != 0 { u32::from_le_bytes(sb[0x270..0x274].try_into().unwrap()) } else { ext4::crc32c(!0, &sb[0x68..0x78]) };
    bytes[at + 0x10..at + 0x14].fill(0);
    let sum = ext4::crc32c(ext4::crc32c(seed, &acl.to_le_bytes()), &bytes[at..at + 4096]);
    bytes[at + 0x10..at + 0x14].copy_from_slice(&sum.to_le_bytes());
    fs::remove_file(&path).unwrap();
    (bytes, acl)
}

#[test]
fn a_shared_extended_attributes_block_is_counted_down_then_freed() {
    if !have_tools() {
        return;
    }
    for (name, args) in VOLUMES {
        let d = scratch(&format!("a-xattr-{name}"));
        let start = make(&d, args, 32, &fill);
        let (image, acl) = shared_attributes(&d, &start);
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: the shared block, made by hand, is not one e2fsck takes: {said}");
        let free = counts(&image).0;
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        v.unlink(ROOT, b"a.txt").unwrap();
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn, one user left: {said}");
        let s = stat(&d, &image, "b.bin");
        assert!(s.contains(&format!("File ACL: {acl}")), "{name}: {s}");
        assert_eq!(counts(&image).0, free + 1, "{name}: a.txt's one block, not the shared one");
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        v.unlink(ROOT, b"b.bin").unwrap();
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn, the block freed: {said}");
        assert_eq!(counts(&image).0, free + 1 + 13 + 1, "{name}: b.bin's 13 blocks and the attributes'");
        fs::remove_dir_all(&d).unwrap();
    }
}

/// `start`, with `count` files made and removed while open.
fn orphaned(start: &[u8], count: usize) -> (Ext4<MemDevice>, Vec<u32>) {
    let mut v = Ext4::mount(MemDevice(start.to_vec())).unwrap();
    let mut numbers = Vec::new();
    for i in 0..count {
        let name = format!("open-{i}");
        let n = v.create(ROOT, name.as_bytes(), 0o644).unwrap();
        v.write(n, 0, b"held").unwrap();
        assert_eq!(v.orphan(ROOT, name.as_bytes()).unwrap(), n);
        numbers.push(n);
    }
    (v, numbers)
}

#[test]
fn a_full_orphan_file_hands_the_next_orphan_to_the_list() {
    if !have_tools() {
        return;
    }
    // 1 KiB blocks and a one-block orphan file: 254 slots.
    let d = scratch("a-orphan-full");
    let start = make(&d, &["-b", "1024", "-N", "600", "-E", "orphan_file_size=1k"], 16, &fill);
    let before = counts(&start);
    let (v, numbers) = orphaned(&start, 255);
    let held = v.into_device().0;
    // The 255th went to the list: the file is full, orphan_present set.
    assert_eq!(orphan_marks(&held), (numbers[254], true));
    let (fixed, code, said) = fsck_fix(&d, &held);
    assert!(code <= 1, "e2fsck -fy: {said}");
    assert_eq!(said.matches("Clearing orphaned inode").count(), 255, "e2fsck freed every orphan, from the file and the list: {said}");
    let (clean, said) = fsck(&d, &fixed);
    assert!(clean, "e2fsck -fn after -fy: {said}");
    assert_eq!(counts(&fixed), before);
    let ours = Ext4::mount(MemDevice(held)).unwrap();
    assert_eq!(ours.read_only_because(), None);
    let ours = ours.into_device().0;
    let (clean, said) = fsck(&d, &ours);
    assert!(clean, "e2fsck -fn after our mount freed them: {said}");
    assert_eq!(counts(&ours), before);
    assert_eq!(orphan_marks(&ours), (0, false));
    // Let go one by one: the list's first, then the file's evens from
    // the end, then its odds from the start; orphan_present stays until
    // the last slot is empty.
    let (mut v, numbers) = orphaned(&start, 255);
    v.release_orphan(numbers[254]).unwrap();
    let evens = (0..254).rev().filter(|i| i % 2 == 0);
    let odds = (0..254).filter(|i| i % 2 == 1);
    for (k, i) in evens.chain(odds).enumerate() {
        v.release_orphan(numbers[i]).unwrap();
        if k == 252 {
            let image = v.into_device().0;
            assert_eq!(orphan_marks(&image), (0, true), "one left in the file");
            v = Ext4::mount(MemDevice(image)).unwrap();
            // That mount freed the last one itself.
            break;
        }
    }
    let image = v.into_device().0;
    assert_eq!(orphan_marks(&image), (0, false));
    let (clean, said) = fsck(&d, &image);
    assert!(clean, "e2fsck -fn after letting all go: {said}");
    assert_eq!(counts(&image), before);
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn orphans_another_writer_left_in_the_orphan_file_are_freed_at_mount() {
    if !have_tools() {
        return;
    }
    for (name, args) in &VOLUMES[..2] {
        let d = scratch(&format!("a-orphan-theirs-{name}"));
        let start = make(&d, args, 32, &fill);
        let before = counts(&start);
        // As Linux leaves it when cut with a file open: the file's name
        // gone, its links 0, its number in the orphan file's first block,
        // that block's checksum set, orphan_present set.
        let path = d.join("theirs.img");
        fs::write(&path, &start).unwrap();
        let run = |script: &str| {
            let out = std::process::Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__").args(["-w", "-R", script]).arg(&path).output().unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
        };
        let n: u32 = run("stat b.bin").split("Inode: ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
        run("unlink b.bin");
        run(&format!("sif <{n}> links_count 0"));
        let block: u64 = run("bmap <12> 0").lines().find_map(|l| l.trim().parse().ok()).unwrap();
        let generation: u32 = run("stat <12>").split("Generation: ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
        run("feature orphan_present");
        let mut bytes = fs::read(&path).unwrap();
        let at = (block * 4096) as usize;
        bytes[at..at + 4].copy_from_slice(&n.to_le_bytes());
        let seed = u32::from_le_bytes(bytes[1024 + 0x270..1024 + 0x274].try_into().unwrap());
        let parts: [&[u8]; 4] = [&12u32.to_le_bytes(), &generation.to_le_bytes(), &block.to_le_bytes(), &bytes[at..at + 4096 - 8]];
        let sum = parts.iter().fold(seed, |sum, part| ext4::crc32c(sum, part));
        bytes[at + 4092..at + 4096].copy_from_slice(&sum.to_le_bytes());
        fs::remove_file(&path).unwrap();
        // e2fsck reads it as an orphan (so the slot and checksum are as
        // Linux's), and our mount frees it as e2fsck does.
        let (fixed, _, said) = fsck_fix(&d, &bytes);
        assert!(said.contains(&format!("Clearing orphaned inode {n} ")), "{name}: e2fsck did not take it for an orphan: {said}");
        let ours = Ext4::mount(MemDevice(bytes)).unwrap();
        assert_eq!(ours.read_only_because(), None, "{name}");
        let ours = ours.into_device().0;
        let (clean, said) = fsck(&d, &ours);
        assert!(clean, "{name}: e2fsck -fn after our mount: {said}");
        assert_eq!(counts(&ours), counts(&fixed), "{name}: our mount and e2fsck gave back the same");
        assert!(counts(&ours).0 > before.0, "{name}: b.bin's blocks given back");
        assert_eq!(orphan_marks(&ours), (0, false));
        // orphan_present with nothing in the file: cleared at mount.
        fs::write(&path, &start).unwrap();
        run("feature orphan_present");
        let marked = fs::read(&path).unwrap();
        assert!(orphan_marks(&marked).1);
        let ours = Ext4::mount(MemDevice(marked)).unwrap().into_device().0;
        assert_eq!(orphan_marks(&ours), (0, false));
        let (clean, said) = fsck(&d, &ours);
        assert!(clean, "{name}: e2fsck -fn, orphan_present cleared: {said}");
        fs::remove_dir_all(&d).unwrap();
    }
}

type Op = fn(&mut Ext4<Cut>) -> Result<(), Error>;

#[test]
fn a_cut_at_any_write_of_these_changes_leaves_them_whole_or_not_at_all() {
    if !have_tools() {
        return;
    }
    for (name, args) in VOLUMES {
        let d = scratch(&format!("a-cut-{name}"));
        let (image, _) = shared_attributes(&d, &make(&d, args, 32, &fill));
        let cases: [(&str, Op); 6] = [
            ("a fast link made", |v| v.symlink(ROOT, b"link", b"a.txt").map(drop)),
            ("a slow link made", |v| v.symlink(ROOT, b"link", &[b'x'; 300]).map(drop)),
            ("its mode and owner set", |v| {
                let a = v.lookup("a.txt")?;
                v.set_owner(a, 5, 6)?;
                v.set_mode(a, 0o600)
            }),
            ("removed, with a shared attributes block", |v| v.unlink(ROOT, b"a.txt")),
            ("removed while open, then let go", |v| {
                let n = v.orphan(ROOT, b"b.bin")?;
                v.release_orphan(n)
            }),
            ("removed while open", |v| v.orphan(ROOT, b"b.bin").map(drop)),
        ];
        for (what, op) in cases {
            let what = format!("{name}: {what}");
            let mut whole = Ext4::mount(Cut { bytes: image.clone(), allowed: usize::MAX, writes: 0 }).unwrap();
            op(&mut whole).unwrap_or_else(|e| panic!("{what}: {e}"));
            let after_bytes = whole.into_device();
            let total = after_bytes.writes;
            let before = ours_tree(image.clone());
            let after = ours_tree(after_bytes.bytes);
            // (Mode and owner are not in the tree: that case is checked
            // by e2fsck alone.)
            for allowed in 0..total {
                let mut v = Ext4::mount(Cut { bytes: image.clone(), allowed, writes: 0 }).unwrap();
                let _ = op(&mut v);
                let cut = v.into_device().bytes;
                let replayed = ours_tree(cut.clone());
                assert!(replayed == before || replayed == after, "{what}, cut after {allowed} of {total}: ext4-2's replay is neither before nor after");
                // A cut that leaves the volume clean (after a commit's
                // checkpoint): our mount writes it, freeing any orphan,
                // and e2fsck -fn finds nothing to say.
                let ours = Ext4::mount(MemDevice(cut.clone())).unwrap();
                if ours.read_only_because().is_none() {
                    let (clean, said) = fsck(&d, &ours.into_device().0);
                    assert!(clean, "{what}, cut after {allowed} of {total}: e2fsck -fn after our mount: {said}");
                }
                let (fixed, code, said) = fsck_fix(&d, &cut);
                assert!(code <= 1, "{what}, cut after {allowed} of {total}: e2fsck -fy exit {code}: {said}");
                let (clean, said) = fsck(&d, &fixed);
                assert!(clean, "{what}, cut after {allowed} of {total}: e2fsck -fn after -fy: {said}");
                let theirs = theirs(&d, &fixed);
                assert!(theirs == before || theirs == after, "{what}, cut after {allowed} of {total}: e2fsck's replay is neither before nor after");
            }
            println!("{what}: {total} writes, each cut");
        }
        fs::remove_dir_all(&d).unwrap();
    }
}
