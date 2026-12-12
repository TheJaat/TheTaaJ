//! Names on ext4 changed (ext4-3): files and directories made and
//! removed, renamed, linked again - in linear directories and hashed
//! ones (an htree leaf split) - checked by e2fsck -fn (clean) and by
//! debugfs (every name, its links, each file's bytes as ours meant
//! them); a cut after any write of a change leaves it whole or not at
//! all, replayed by e2fsck and by ext4-2.

mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use ext4::{Error, Ext4, MemDevice, ROOT};

fn fill(root: &Path) {
    fs::write(root.join("a.txt"), b"made by mkfs\n").unwrap();
    fs::write(root.join("b.bin"), bytes(50_000, 2)).unwrap();
    fs::create_dir_all(root.join("docs/deep")).unwrap();
    fs::write(root.join("docs/deep/c"), bytes(3000, 3)).unwrap();
    fs::create_dir(root.join("empty")).unwrap();
}

fn fill_big(root: &Path) {
    fill(root);
    fs::create_dir(root.join("big")).unwrap();
    for i in 0..600 {
        fs::write(root.join(format!("big/name number {i:05} of the many")), format!("{i}")).unwrap();
    }
}

fn file(links: u16, bytes: &[u8]) -> (u16, Option<Vec<u8>>) {
    (links, Some(bytes.to_vec()))
}

fn dir(links: u16) -> (u16, Option<Vec<u8>>) {
    (links, None)
}

/// The tree `fill` makes.
fn model() -> Tree {
    let mut t = Tree::new();
    t.insert("a.txt".into(), file(1, b"made by mkfs\n"));
    t.insert("b.bin".into(), file(1, &bytes(50_000, 2)));
    t.insert("docs".into(), dir(3));
    t.insert("docs/deep".into(), dir(2));
    t.insert("docs/deep/c".into(), file(1, &bytes(3000, 3)));
    t.insert("empty".into(), dir(2));
    t
}

fn at(v: &mut Ext4<MemDevice>, path: &str) -> u32 {
    v.lookup(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn names_are_made_removed_renamed_and_linked() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &[][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"][..]), ("1k", &["-b", "1024"][..]), ("no-csum", &["-O", "^metadata_csum"][..]), ("32bit", &["-O", "^64bit,^metadata_csum"][..])] {
        let d = scratch(&format!("n-{name}"));
        let image = make(&d, args, 32, &fill);
        features(&d, name, &image);
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        assert_eq!(v.read_only_because(), None, "{name}");
        v.set_clock(|| 1_765_432_100_123_456_789);
        let mut m = model();
        let root = ROOT;
        // Made: a file, written; a directory, with a file in it.
        let n = v.create(root, b"new file", 0o644).unwrap();
        v.write(n, 0, b"written after it was made").unwrap();
        m.insert("new file".into(), file(1, b"written after it was made"));
        let sub = v.make_directory(root, b"sub", 0o755).unwrap();
        let inner = v.create(sub, b"inner", 0o600).unwrap();
        v.write(inner, 0, &bytes(9000, 5)).unwrap();
        m.insert("sub".into(), dir(2));
        m.insert("sub/inner".into(), file(1, &bytes(9000, 5)));
        assert_eq!(v.create(root, b"sub", 0o644), Err(Error::Exists));
        assert_eq!(v.make_directory(root, b"a.txt", 0o755), Err(Error::Exists));
        assert_eq!(v.create(root, b"..", 0o644), Err(Error::Name));
        // A directory in a directory: the parent's links.
        let docs = at(&mut v, "docs");
        v.make_directory(docs, b"more", 0o755).unwrap();
        m.insert("docs/more".into(), dir(2));
        m.get_mut("docs").unwrap().0 = 4;
        // Removed: a file; an empty directory; not one with names in it.
        v.unlink(root, b"a.txt").unwrap();
        m.remove("a.txt");
        assert_eq!(v.unlink(root, b"a.txt"), Err(Error::NotFound));
        assert_eq!(v.unlink(root, b"sub"), Err(Error::IsDirectory));
        assert_eq!(v.remove_directory(root, b"sub"), Err(Error::NotEmpty));
        v.remove_directory(root, b"empty").unwrap();
        m.remove("empty");
        // Linked: two names, one file; one taken away, the other keeps it.
        let b = at(&mut v, "b.bin");
        v.link(b, sub, b"b again").unwrap();
        v.link(b, root, b"b third").unwrap();
        v.unlink(root, b"b third").unwrap();
        m.insert("b.bin".into(), file(2, &bytes(50_000, 2)));
        m.insert("sub/b again".into(), file(2, &bytes(50_000, 2)));
        assert_eq!(v.link(sub, root, b"x"), Err(Error::IsDirectory));
        // Renamed: in its directory; to another; a directory to another
        // (its ".." and the links); over a file; over an empty directory;
        // not into itself.
        v.rename(root, b"new file", root, b"renamed").unwrap();
        let f = m.remove("new file").unwrap();
        m.insert("renamed".into(), f);
        v.rename(root, b"renamed", sub, b"moved").unwrap();
        let f = m.remove("renamed").unwrap();
        m.insert("sub/moved".into(), f);
        v.rename(docs, b"deep", sub, b"deep").unwrap();
        for p in ["deep", "deep/c"] {
            let f = m.remove(&format!("docs/{p}")).unwrap();
            m.insert(format!("sub/{p}"), f);
        }
        m.get_mut("docs").unwrap().0 = 3;
        m.get_mut("sub").unwrap().0 = 3;
        let deep = at(&mut v, "sub/deep");
        assert_eq!(v.rename(root, b"sub", deep, b"loop"), Err(Error::IntoItself));
        assert_eq!(v.rename(root, b"sub", sub, b"loop"), Err(Error::IntoItself));
        v.rename(sub, b"inner", sub, b"moved").unwrap();
        m.remove("sub/inner").map(|f| m.insert("sub/moved".into(), f));
        v.make_directory(root, b"target", 0o755).unwrap();
        assert_eq!(v.rename(sub, b"moved", root, b"target"), Err(Error::IsDirectory));
        assert_eq!(v.rename(root, b"target", sub, b"moved"), Err(Error::NotDirectory));
        v.rename(docs, b"more", root, b"target").unwrap();
        m.remove("docs/more");
        m.insert("target".into(), dir(2));
        m.get_mut("docs").unwrap().0 = 2;
        assert_eq!(v.rename(root, b"docs", root, b"target"), Ok(()));
        m.remove("docs");
        // The root's links: ".", "..", lost+found's, docs gone, sub and
        // target.
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        assert_eq!(theirs(&d, &image), m, "{name}: debugfs");
        assert_eq!(ours_tree(image), m, "{name}: ours, mounted again");
        fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn hashed_directories_take_names_and_split_their_leaves() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &[][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"][..]), ("1k", &["-b", "1024"][..]), ("no-csum", &["-O", "^metadata_csum"][..])] {
        let d = scratch(&format!("n-htree-{name}"));
        let image = index(&d, &make(&d, args, 32, &fill_big));
        features(&d, name, &image);
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let big = at(&mut v, "big");
        assert!(v.directory_hash(big).unwrap().is_some(), "{name}: e2fsck -D did not hash it");
        let blocks_before = v.stat(big).unwrap().size;
        let mut m = ours_tree(v.into_device().0);
        let mut v = Ext4::mount(MemDevice(fs::read(d.join("fix.img")).unwrap())).unwrap();
        // Many names more (leaves split), and some taken out.
        for i in 0..900 {
            let n = v.create(big, format!("added later, number {i}").as_bytes(), 0o644).unwrap();
            if i % 100 == 0 {
                v.write(n, 0, format!("{i}").as_bytes()).unwrap();
                m.insert(format!("big/added later, number {i}"), file(1, format!("{i}").as_bytes()));
            } else {
                m.insert(format!("big/added later, number {i}"), file(1, b""));
            }
        }
        for i in (0..600).step_by(3) {
            v.unlink(big, format!("name number {i:05} of the many").as_bytes()).unwrap();
            m.remove(&format!("big/name number {i:05} of the many"));
        }
        v.make_directory(big, b"a directory too", 0o755).unwrap();
        m.insert("big/a directory too".into(), dir(2));
        m.get_mut("big").unwrap().0 += 1;
        assert!(v.stat(big).unwrap().size > blocks_before, "{name}: no leaf was split");
        for i in (1..600).step_by(3) {
            v.lookup(&format!("big/name number {i:05} of the many")).unwrap();
        }
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        let htree = debugfs(&d, &image, "htree big\n");
        assert!(!htree.contains("not a hashed") && !htree.contains("rror"), "{name}: {htree}");
        assert_eq!(theirs(&d, &image), m, "{name}: debugfs");
        assert_eq!(ours_tree(image), m, "{name}: ours");
        fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn a_directory_past_one_block_is_hashed_as_linux_does() {
    if !have_tools() {
        return;
    }
    // With dir_index, a directory that outgrows its one block is made
    // hashed (ext4-4); without it, it grows by blocks, linear.
    for (name, args, hashed) in [("default", &[][..], true), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"][..], true), ("no-dir_index", &["-O", "^dir_index"][..], false)] {
        let d = scratch(&format!("n-linear-{name}"));
        let image = make(&d, args, 32, &fill);
        features(&d, name, &image);
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let mut m = model();
        let sub = v.make_directory(ROOT, b"many", 0o755).unwrap();
        m.insert("many".into(), dir(2));
        for i in 0..600 {
            v.create(sub, format!("file {i}").as_bytes(), 0o644).unwrap();
            m.insert(format!("many/file {i}"), file(1, b""));
            if i == 10 {
                assert_eq!(v.directory_hash(sub).unwrap(), None, "{name}: one block, linear");
            }
        }
        assert!(v.stat(sub).unwrap().size > 4096);
        assert_eq!(v.directory_hash(sub).unwrap().is_some(), hashed, "{name}");
        for i in (0..600).step_by(2) {
            v.unlink(sub, format!("file {i}").as_bytes()).unwrap();
            m.remove(&format!("many/file {i}"));
        }
        for i in (1..600).step_by(2) {
            v.lookup(&format!("many/file {i}")).unwrap();
        }
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        if hashed {
            let htree = debugfs(&d, &image, "htree many\n");
            assert!(htree.contains("Root node dump") && !htree.contains("rror"), "{name}: {htree}");
        }
        assert_eq!(theirs(&d, &image), m, "{name}");
        assert_eq!(ours_tree(image), m, "{name}: ours");
        fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn files_debugfs_made_are_changed_and_removed() {
    if !have_tools() {
        return;
    }
    let d = scratch("n-debugfs");
    let image = make(&d, &[], 32, &fill);
    // Linux's own code (debugfs's write, mkdir) makes them.
    let host = d.join("hostfile.src");
    fs::write(&host, bytes(20_000, 8)).unwrap();
    let path = d.join("debugfs-made.img");
    fs::write(&path, &image).unwrap();
    let out = std::process::Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__")
        .args(["-w", "-R"])
        .arg(format!("write {} hostfile", host.display()))
        .arg(&path)
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = std::process::Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__").args(["-w", "-R", "mkdir made-by-debugfs"]).arg(&path).output().unwrap();
    assert!(out.status.success());
    let image = fs::read(&path).unwrap();
    let mut v = Ext4::mount(MemDevice(image)).unwrap();
    assert_eq!(v.read_only_because(), None);
    let mut m = model();
    let f = at(&mut v, "hostfile");
    v.write(f, 19_990, b"0123456789 and on past its end").unwrap();
    let mut want = bytes(20_000, 8);
    want.truncate(19_990);
    want.extend_from_slice(b"0123456789 and on past its end");
    let mb = at(&mut v, "made-by-debugfs");
    v.rename(ROOT, b"hostfile", mb, b"moved").unwrap();
    m.insert("made-by-debugfs".into(), dir(2));
    m.insert("made-by-debugfs/moved".into(), file(1, &want));
    let image = v.into_device().0;
    let (clean, said) = fsck(&d, &image);
    assert!(clean, "e2fsck -fn: {said}");
    assert_eq!(theirs(&d, &image), m);
    let mut v = Ext4::mount(MemDevice(image)).unwrap();
    v.unlink(mb, b"moved").unwrap();
    v.remove_directory(ROOT, b"made-by-debugfs").unwrap();
    let image = v.into_device().0;
    let (clean, said) = fsck(&d, &image);
    assert!(clean, "e2fsck -fn after removing them: {said}");
    assert_eq!(theirs(&d, &image), model());
    fs::remove_dir_all(&d).unwrap();
}

type Op = fn(&mut Ext4<Cut>) -> Result<(), Error>;

/// The filler name that splits a leaf (see the cut test).
static SPLITTER: AtomicUsize = AtomicUsize::new(0);
/// The name that makes a linear directory hashed.
static FLATTENER: AtomicUsize = AtomicUsize::new(0);

/// `op` cut after each of its writes: each cut volume, replayed by
/// ext4-2 and by e2fsck -fy (then clean by e2fsck -fn), holds the tree as
/// before the change or as after it, every name.
fn cut_everywhere(d: &Path, what: &str, start: &[u8], op: Op) -> usize {
    let mut whole = Ext4::mount(Cut { bytes: start.to_vec(), allowed: usize::MAX, writes: 0 }).unwrap();
    op(&mut whole).unwrap_or_else(|e| panic!("{what}: {e}"));
    let after = whole.into_device();
    let total = after.writes;
    let before = ours_tree(start.to_vec());
    let after = ours_tree(after.bytes);
    assert_ne!(before, after, "{what}: the change changed nothing");
    for allowed in 0..total {
        let mut v = Ext4::mount(Cut { bytes: start.to_vec(), allowed, writes: 0 }).unwrap();
        let _ = op(&mut v);
        let cut = v.into_device().bytes;
        let replayed = ours_tree(cut.clone());
        assert!(replayed == before || replayed == after, "{what}, cut after {allowed} of {total}: ext4-2's replay is neither before nor after");
        let (fixed, code, said) = fsck_fix(d, &cut);
        assert!(code <= 1, "{what}, cut after {allowed} of {total}: e2fsck -fy exit {code}: {said}");
        let (clean, said) = fsck(d, &fixed);
        assert!(clean, "{what}, cut after {allowed} of {total}: e2fsck -fn after -fy: {said}");
        let theirs = theirs(d, &fixed);
        assert!(theirs == before || theirs == after, "{what}, cut after {allowed} of {total}: e2fsck's replay is neither before nor after");
    }
    total
}

#[test]
fn a_cut_at_any_write_of_a_name_change_leaves_it_whole_or_not_at_all() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &[][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit"][..]), ("journal-v3", &[][..])] {
        let d = scratch(&format!("n-cut-{name}"));
        let mut start = index(&d, &make(&d, args, 32, &fill_big));
        if name == "journal-v3" {
            start = journal_v3(&d, &start);
        }
        features(&d, name, &start);
        // The filler whose name splits a leaf of big: the volume made with
        // those before it, so the change is that one name.
        let mut v = Ext4::mount(MemDevice(start.clone())).unwrap();
        let big = v.lookup("big").unwrap();
        let size = v.stat(big).unwrap().size;
        let mut k = 0;
        loop {
            v.create(big, format!("filler {k}").as_bytes(), 0o644).unwrap();
            if v.stat(big).unwrap().size != size {
                break;
            }
            k += 1;
        }
        SPLITTER.store(k, Ordering::Relaxed);
        // And the name that makes docs/deep (one block, linear) hashed.
        let deep = v.lookup("docs/deep").unwrap();
        let mut f = 0;
        loop {
            v.create(deep, format!("flat {f}").as_bytes(), 0o644).unwrap();
            if v.directory_hash(deep).unwrap().is_some() {
                break;
            }
            f += 1;
        }
        FLATTENER.store(f, Ordering::Relaxed);
        let mut v = Ext4::mount(MemDevice(start)).unwrap();
        for k in 0..k {
            v.create(big, format!("filler {k}").as_bytes(), 0o644).unwrap();
        }
        for f in 0..f {
            v.create(deep, format!("flat {f}").as_bytes(), 0o644).unwrap();
        }
        let image = v.into_device().0;
        let cases: [(&str, Op); 9] = [
            ("a directory made hashed", |v| {
                let deep = v.lookup("docs/deep")?;
                v.create(deep, format!("flat {}", FLATTENER.load(Ordering::Relaxed)).as_bytes(), 0o644).map(drop)
            }),
            ("a file made", |v| v.create(ROOT, b"made", 0o644).map(drop)),
            ("a directory made", |v| v.make_directory(ROOT, b"made", 0o755).map(drop)),
            ("a file removed", |v| v.unlink(ROOT, b"b.bin")),
            ("a directory removed", |v| v.remove_directory(ROOT, b"empty")),
            ("a directory moved", |v| {
                let docs = v.lookup("docs")?;
                let empty = v.lookup("empty")?;
                v.rename(docs, b"deep", empty, b"deeper")
            }),
            ("renamed over a file", |v| v.rename(ROOT, b"a.txt", ROOT, b"b.bin")),
            ("linked", |v| {
                let b = v.lookup("b.bin")?;
                let docs = v.lookup("docs")?;
                v.link(b, docs, b"b linked")
            }),
            ("a hashed directory's leaf split", |v| {
                let big = v.lookup("big")?;
                // (Split: as the filler loop above found.)
                v.create(big, format!("filler {}", SPLITTER.load(Ordering::Relaxed)).as_bytes(), 0o644).map(drop)
            }),
        ];
        for (what, op) in cases {
            cut_everywhere(&d, &format!("{name}: {what}"), &image, op);
        }
        fs::remove_dir_all(&d).unwrap();
    }
}

/// A long name: few to a leaf, so the index fills soon.
fn long_name(i: usize) -> Vec<u8> {
    format!("{i:06} {}", "long name, so that few fit in a leaf ".repeat(6)).into_bytes()
}

/// How many blocks directory `number` has.
fn blocks_of(v: &mut Ext4<MemDevice>, number: u32) -> u64 {
    v.stat(number).unwrap().size / v.block_size()
}

#[test]
fn a_big_directory_gets_a_second_index_level_and_splits_its_index_blocks() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &["-N", "12000"][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit", "-N", "12000"][..])] {
        let d = scratch(&format!("n-levels-{name}"));
        let image = make(&d, args, 48, &fill);
        features(&d, name, &image);
        let started = std::time::Instant::now();
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let mut m = model();
        let huge = v.make_directory(ROOT, b"huge", 0o755).unwrap();
        m.insert("huge".into(), dir(2));
        // Made hashed past its first block; a level more when its root
        // is full (each create that grows it by two blocks - a leaf and
        // an index block - split an index block or added a level).
        let mut index_changes = 0;
        let mut i = 0;
        while index_changes < 2 {
            let before = blocks_of(&mut v, huge);
            v.create(huge, &long_name(i), 0o644).unwrap_or_else(|e| panic!("{name}: name {i}: {e}"));
            m.insert(format!("huge/{}", String::from_utf8(long_name(i)).unwrap()), file(1, b""));
            if blocks_of(&mut v, huge) == before + 2 {
                index_changes += 1;
            }
            i += 1;
            assert!(i < 11_000, "{name}: no second level by 11000 names");
        }
        println!("{name}: {i} names, {} blocks, in {:?}", blocks_of(&mut v, huge), started.elapsed());
        // Every name found through the index, some taken out.
        for k in (0..i).step_by(7) {
            v.unlink(huge, &long_name(k)).unwrap();
            m.remove(&format!("huge/{}", String::from_utf8(long_name(k)).unwrap()));
        }
        for k in (1..i).step_by(7) {
            assert!(v.lookup(&format!("huge/{}", String::from_utf8(long_name(k)).unwrap())).is_ok(), "{name}: name {k}");
        }
        let image = v.into_device().0;
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        // debugfs's own walk of the index: a level under the root, and
        // the root leading to two index blocks (one was split).
        let htree = debugfs(&d, &image, "htree huge\n");
        assert!(htree.contains("Indirect levels: 1"), "{name}: {}", &htree[..htree.len().min(600)]);
        let root_entries = htree.lines().find(|l| l.starts_with("Number of entries (count):")).unwrap();
        assert!(root_entries.ends_with(" 2"), "{name}: {root_entries}");
        assert_eq!(theirs(&d, &image), m, "{name}: debugfs");
        assert_eq!(ours_tree(image), m, "{name}: ours");
        fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn large_dir_gives_a_third_level_and_without_it_a_full_index_says_so() {
    if !have_tools() {
        return;
    }
    // 1 KiB blocks: a root of 123 entries over blocks of 126, so a third
    // level (large_dir) comes at some 15,500 leaves - three long names
    // to a leaf, fewer once split.
    for (name, args) in [("large_dir", &["-b", "1024", "-O", "large_dir", "-N", "50000"][..]), ("no-large_dir", &["-b", "1024", "-N", "50000"][..])] {
        let d = scratch(&format!("n-largedir-{name}"));
        let image = make(&d, args, 72, &fill);
        features(&d, name, &image);
        let started = std::time::Instant::now();
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        let huge = v.make_directory(ROOT, b"huge", 0o755).unwrap();
        let mut i = 0;
        let outcome = loop {
            match v.create(huge, &long_name(i), 0o644) {
                Ok(_) => {}
                Err(error) => break Err(error),
            }
            i += 1;
            if v.directory_levels(huge).unwrap() == Some(2) {
                break Ok(());
            }
            assert!(i < 48_000, "{name}: neither a third level nor Full by 48000 names");
        };
        println!("{name}: {i} names, {} blocks, {outcome:?}, in {:?}", blocks_of(&mut v, huge), started.elapsed());
        if name == "large_dir" {
            assert_eq!(outcome, Ok(()));
        } else {
            assert_eq!(outcome, Err(Error::Full), "{name}: Linux's \"Directory index full\"");
            assert_eq!(v.directory_levels(huge).unwrap(), Some(1));
        }
        // A few more taken out and put back; every name there.
        for k in (0..i).step_by(1000) {
            v.unlink(huge, &long_name(k)).unwrap();
        }
        // The counts kept in memory are the volume's (a create refused
        // Full gives back what it had taken).
        let counts = (v.free_blocks(), v.free_inodes());
        let image = v.into_device().0;
        let again = Ext4::mount(MemDevice(image.clone())).unwrap();
        assert_eq!(counts, (again.free_blocks(), again.free_inodes()), "{name}: free counts");
        let (clean, said) = fsck(&d, &image);
        assert!(clean, "{name}: e2fsck -fn: {said}");
        let listed = names(&d, &image, "huge");
        let mut want: Vec<String> = (0..i).filter(|k| k % 1000 != 0).map(|k| String::from_utf8(long_name(k)).unwrap()).collect();
        want.sort();
        assert_eq!(listed.len(), want.len(), "{name}: debugfs's count");
        assert!(listed == want, "{name}: debugfs's names");
        let mut v = Ext4::mount(MemDevice(image)).unwrap();
        for k in (1..i).step_by(997) {
            assert!(v.lookup(&format!("huge/{}", String::from_utf8(long_name(k)).unwrap())).is_ok(), "{name}: name {k}");
        }
        fs::remove_dir_all(&d).unwrap();
    }
}

/// The names in `huge` as ours lists them, sorted.
fn ours_names(image: Vec<u8>) -> Vec<String> {
    let mut v = Ext4::mount(MemDevice(image)).unwrap();
    let huge = v.lookup("huge").unwrap();
    let mut names: Vec<String> = v.list(huge).unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

/// Which name's create adds a level, and which splits an index block
/// (see the cut test below).
static LEVEL_ADDER: AtomicUsize = AtomicUsize::new(0);
static NODE_SPLITTER: AtomicUsize = AtomicUsize::new(0);

#[test]
fn a_cut_at_any_write_of_an_index_change_loses_no_name() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("default", &["-N", "12000"][..]), ("csum-64bit", &["-b", "4096", "-O", "metadata_csum,64bit", "-N", "12000"][..])] {
        let d = scratch(&format!("n-levels-cut-{name}"));
        let start = make(&d, args, 48, &fill);
        // The first create that grows huge by two blocks adds a level; the
        // second splits the index block under the root.
        let mut v = Ext4::mount(MemDevice(start.clone())).unwrap();
        let huge = v.make_directory(ROOT, b"huge", 0o755).unwrap();
        let mut found = Vec::new();
        let mut i = 0;
        while found.len() < 2 {
            let before = blocks_of(&mut v, huge);
            v.create(huge, &long_name(i), 0o644).unwrap();
            if blocks_of(&mut v, huge) == before + 2 {
                found.push(i);
            }
            i += 1;
        }
        LEVEL_ADDER.store(found[0], Ordering::Relaxed);
        NODE_SPLITTER.store(found[1], Ordering::Relaxed);
        for (what, upto, op) in [
            ("a level more", found[0], (|v| {
                let huge = v.lookup("huge")?;
                v.create(huge, &long_name(LEVEL_ADDER.load(Ordering::Relaxed)), 0o644).map(drop)
            }) as Op),
            ("an index block split", found[1], |v| {
                let huge = v.lookup("huge")?;
                v.create(huge, &long_name(NODE_SPLITTER.load(Ordering::Relaxed)), 0o644).map(drop)
            }),
        ] {
            let mut v = Ext4::mount(MemDevice(start.clone())).unwrap();
            let huge = v.make_directory(ROOT, b"huge", 0o755).unwrap();
            for k in 0..upto {
                v.create(huge, &long_name(k), 0o644).unwrap();
            }
            let image = v.into_device().0;
            let mut whole = Ext4::mount(Cut { bytes: image.clone(), allowed: usize::MAX, writes: 0 }).unwrap();
            op(&mut whole).unwrap();
            let after = whole.into_device();
            let total = after.writes;
            let before = ours_names(image.clone());
            let after = ours_names(after.bytes);
            assert_eq!(after.len(), before.len() + 1, "{name}: {what}");
            for allowed in 0..total {
                let mut v = Ext4::mount(Cut { bytes: image.clone(), allowed, writes: 0 }).unwrap();
                let _ = op(&mut v);
                let cut = v.into_device().bytes;
                let replayed = ours_names(cut.clone());
                assert!(replayed == before || replayed == after, "{name}: {what}, cut after {allowed} of {total}: ext4-2's replay is neither before nor after");
                let (fixed, code, said) = fsck_fix(&d, &cut);
                assert!(code <= 1, "{name}: {what}, cut after {allowed} of {total}: e2fsck -fy exit {code}: {said}");
                let (clean, said) = fsck(&d, &fixed);
                assert!(clean, "{name}: {what}, cut after {allowed} of {total}: e2fsck -fn after -fy: {said}");
                let theirs = names(&d, &fixed, "huge");
                assert!(theirs == before || theirs == after, "{name}: {what}, cut after {allowed} of {total}: e2fsck's replay is neither before nor after");
            }
            println!("{name}: {what}: {total} writes, each cut");
        }
        fs::remove_dir_all(&d).unwrap();
    }
}
