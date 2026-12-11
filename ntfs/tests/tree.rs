//! A directory's index written as a B+ tree (ntfs-3): names made until
//! its root moves into blocks, its blocks split and the tree grows a
//! level; then taken out until blocks borrow, merge and the tree is a root
//! again - checked as it goes by the crate's own walk (order, every leaf
//! as deep) and by ntfs-3g's listing and reading, and ntfsfix -n. A cut
//! at every write of each kind of change leaves a volume ntfs-3g mounts
//! and lists. Directories made, removed and renamed, and files renamed
//! within and across directories, the same way.

mod common;

use std::collections::BTreeSet;
use std::fs;

use common::*;
use ntfs::{Error, MemDevice, Ntfs};

/// A long name for `n`: long enough that a block holds a dozen or so.
fn long_name(n: u32) -> String {
    format!("{n:05} a name long enough that an index block holds few of them, so it splits {}", n % 7)
}

/// 0..count in an order that is not the index's.
fn scrambled(count: u32, seed: u32) -> Vec<u32> {
    let mut v: Vec<u32> = (0..count).collect();
    let mut x = seed | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        v.swap(i, (x as usize) % (i + 1));
    }
    v
}

fn fill(root: &std::path::Path) {
    // $MFT grown by ntfs-3g (ours does not grow it): 1200 records made
    // and given back.
    fs::create_dir(root.join("scratch")).unwrap();
    for n in 0..1200 {
        fs::write(root.join(format!("scratch/{n}")), b"").unwrap();
    }
    fs::remove_dir_all(root.join("scratch")).unwrap();
    fs::create_dir(root.join("d")).unwrap();
    fs::create_dir(root.join("other")).unwrap();
    fs::write(root.join("kept.txt"), b"left alone").unwrap();
}

#[test]
fn a_directory_grows_and_shrinks_as_a_b_tree() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("tree-4k", &["-c", "4096"][..]), ("tree-512", &["-c", "512"][..])] {
        let dir = scratch(name);
        let image = make(&dir, args, 32, &fill);
        let (_, _, free_before) = ntfsfix_and_free(&dir, &image);
        let mut v = Ntfs::mount(MemDevice(image)).unwrap();
        v.set_clock(|| 1_765_432_100_000_000_000);
        let d = v.lookup("d").unwrap();
        let mut names = BTreeSet::new();
        let checkpoints = [1usize, 2, 3, 5, 10, 30, 100, 300, 700];
        let mut depths = Vec::new();
        for (count, n) in scrambled(700, 7).into_iter().enumerate() {
            let file = long_name(n);
            v.create(d, &file).unwrap_or_else(|e| panic!("{name}: making {file}: {e}"));
            names.insert(file);
            if checkpoints.contains(&(count + 1)) {
                let (depth, blocks) = v.check_directory(d).unwrap_or_else(|e| panic!("{name}, {} names: {e}", count + 1));
                depths.push((count + 1, depth, blocks));
                for file in names.iter().step_by(7) {
                    assert!(v.lookup(&format!("d/{file}")).is_ok(), "{name}: {file} not found after {} names", count + 1);
                }
            }
        }
        // The root moved into a block, and the tree grew past two levels.
        assert_eq!(depths[0].1, 0, "{name}: {depths:?}");
        assert!(depths.last().unwrap().1 >= 2, "{name}: never three levels deep: {depths:?}");
        let some = v.lookup(&format!("d/{}", long_name(123))).unwrap();
        v.write(some, 0, b"one two three").unwrap();
        v.flush().unwrap();
        let image = v.into_device().0;
        let want: Vec<String> = names.iter().cloned().collect();
        let (got, read) = with_ntfs3g(&dir, &image, &mut |root| (listed(root, "d"), fs::read(root.join("d").join(long_name(123))))).unwrap();
        assert_eq!(got.unwrap(), want, "{name}: ntfs-3g's listing");
        assert_eq!(read.unwrap(), b"one two three");
        let (ok, said, _) = ntfsfix_and_free(&dir, &image);
        assert!(ok, "{name}: ntfsfix -n: {said}");
        // Every name out again, in another order: blocks lend and merge,
        // the tree shrinks to its root.
        let mut v = Ntfs::mount(MemDevice(image)).unwrap();
        let order = scrambled(700, 99);
        let mut deepest = v.check_directory(d).unwrap().0;
        let mut shallower = Vec::new();
        for (count, n) in order.iter().enumerate() {
            let file = long_name(*n);
            v.remove(d, &file).unwrap_or_else(|e| panic!("{name}: removing {file} after {count}: {e}"));
            names.remove(&file);
            if count % 50 == 0 || names.len() < 5 {
                let shape = v.directory_shape(d).unwrap_or_else(|e| panic!("{name}, {} names left: {e}", names.len()));
                let (depth, blocks) = (shape.depth, shape.blocks);
                if depth < deepest && blocks > 0 && shape.root_names > 0 {
                    shallower.push((names.len(), depth, blocks));
                }
                deepest = deepest.max(depth);
                for file in names.iter().step_by(11) {
                    assert!(v.lookup(&format!("d/{file}")).is_ok(), "{name}: {file} lost");
                }
            }
            if count == 349 {
                v.flush().unwrap();
                let half = v.into_device().0;
                let want: Vec<String> = names.iter().cloned().collect();
                let got = with_ntfs3g(&dir, &half, &mut |root| listed(root, "d")).unwrap();
                assert_eq!(got.unwrap(), want, "{name}: ntfs-3g's listing, half taken out");
                v = Ntfs::mount(MemDevice(half)).unwrap();
            }
        }
        assert_eq!(v.check_directory(d).unwrap(), (0, 0), "{name}: not a root again");
        // The tree a level less deep while it still had blocks (ntfs-4).
        assert!(!shallower.is_empty(), "{name}: never shallower with blocks left");
        // The directory itself, then: removed; its blocks given back.
        let root = v.lookup("").unwrap();
        v.remove_directory(root, "d").unwrap();
        v.flush().unwrap();
        let image = v.into_device().0;
        let gone = with_ntfs3g(&dir, &image, &mut |root| (root.join("d").exists(), fs::read(root.join("kept.txt")))).unwrap();
        assert!(!gone.0 && gone.1.unwrap() == b"left alone", "{name}");
        let (ok, said, free_after) = ntfsfix_and_free(&dir, &image);
        assert!(ok, "{name}: ntfsfix -n: {said}");
        // d's blocks and the 123rd file's cluster, all given back.
        assert_eq!(free_after, free_before, "{name}: $Bitmap");
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn directories_and_renames() {
    if !have_tools() {
        return;
    }
    let dir = scratch("tree-dirs");
    let image = make(&dir, &["-c", "4096"], 16, &fill);
    let mut v = Ntfs::mount(MemDevice(image)).unwrap();
    let root = v.lookup("").unwrap();
    let d = v.lookup("d").unwrap();
    let other = v.lookup("other").unwrap();
    // A directory made, a file in it; a deep one.
    let made = v.make_directory(d, "made").unwrap();
    let f = v.create(made, "inside.txt").unwrap();
    v.write(f, 0, b"inside").unwrap();
    let deeper = v.make_directory(made, "deeper").unwrap();
    v.create(deeper, "bottom").unwrap();
    assert_eq!(v.make_directory(d, "MADE"), Err(Error::Exists));
    // Renamed: within a directory, in other letters, across directories,
    // a directory with what is in it.
    v.rename(made, "inside.txt", made, "renamed.txt").unwrap();
    v.rename(made, "renamed.txt", made, "RENAMED.txt").unwrap();
    v.rename(made, "RENAMED.txt", other, "moved.txt").unwrap();
    v.rename(d, "made", other, "made too").unwrap();
    assert_eq!(v.rename(other, "made too", deeper, "inside itself"), Err(Error::IntoItself));
    assert_eq!(v.rename(root, "kept.txt", other, "moved.txt"), Err(Error::Exists));
    // Removed: not while it has names; then, emptied, it is.
    assert_eq!(v.remove_directory(other, "made too"), Err(Error::NotEmpty));
    let made_too = v.lookup("other/made too").unwrap();
    assert_eq!(v.remove_directory(made_too, "deeper"), Err(Error::NotEmpty));
    let deeper = v.lookup("other/made too/deeper").unwrap();
    v.remove(deeper, "bottom").unwrap();
    v.remove_directory(made_too, "deeper").unwrap();
    for n in [d, other, made_too] {
        v.check_directory(n).unwrap();
    }
    v.flush().unwrap();
    let image = v.into_device().0;
    let seen = with_ntfs3g(&dir, &image, &mut |r| (listed(r, "other"), listed(r, "other/made too"), fs::read(r.join("other/moved.txt")), listed(r, "d"))).unwrap();
    assert_eq!(seen.0.unwrap(), ["made too", "moved.txt"]);
    assert_eq!(seen.1.unwrap(), Vec::<String>::new());
    assert_eq!(seen.2.unwrap(), b"inside");
    assert_eq!(seen.3.unwrap(), Vec::<String>::new());
    let (ok, said, _) = ntfsfix_and_free(&dir, &image);
    assert!(ok, "ntfsfix -n: {said}");
    // ntfs-3g writes into the directory ours made.
    let path = dir.join("after.img");
    fs::write(&path, &image).unwrap();
    assert!(std::process::Command::new(tool("ntfs-3g").unwrap()).arg(&path).arg(dir.join("m")).status().unwrap().success());
    for n in 0..40 {
        fs::write(dir.join("m").join(format!("other/made too/theirs {n:02}")), format!("{n}")).unwrap();
    }
    unmount(&dir);
    let mut v = Ntfs::mount(MemDevice(fs::read(&path).unwrap())).unwrap();
    let made_too = v.lookup("other/made too").unwrap();
    assert_eq!(v.list(made_too).unwrap().len(), 40);
    v.check_directory(made_too).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

/// The changes the cut test makes, each on a volume about to need it.
type Op = fn(&mut Ntfs<Cut>) -> Result<(), Error>;

/// The name whose removal makes the tree a level less deep, for its Op.
static SHRINK_AT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[test]
fn a_cut_at_any_write_of_a_tree_change_leaves_a_volume_ntfs_3g_mounts() {
    if !have_tools() {
        return;
    }
    let dir = scratch("tree-cut");
    let image = make(&dir, &["-c", "4096"], 32, &fill);
    // States, made by ours: d with names enough that the next one moves
    // the root into a block; that one more splits a leaf; enough that
    // the next makes the tree a level deeper.
    let state = |count: u32| -> Vec<u8> {
        let mut v = Ntfs::mount(MemDevice(image.clone())).unwrap();
        let d = v.lookup("d").unwrap();
        for n in 0..count {
            v.create(d, &long_name(n * 2)).unwrap();
        }
        v.flush().unwrap();
        v.into_device().0
    };
    // Where each change happens: the count at which one more name changes
    // the tree's shape (blocks, or depth).
    let shape = |bytes: &[u8]| -> (usize, usize) {
        let mut v = Ntfs::mount(MemDevice(bytes.to_vec())).unwrap();
        let d = v.lookup("d").unwrap();
        v.check_directory(d).unwrap()
    };
    let root_names = |bytes: &[u8]| -> usize {
        let mut v = Ntfs::mount(MemDevice(bytes.to_vec())).unwrap();
        let d = v.lookup("d").unwrap();
        v.directory_shape(d).unwrap().root_names
    };
    let mut triggers = Vec::new();
    let mut count = 0u32;
    let mut current = state(0);
    let mut last = shape(&current);
    while triggers.len() < 3 && count < 2000 {
        let mut v = Ntfs::mount(MemDevice(current.clone())).unwrap();
        let d = v.lookup("d").unwrap();
        v.create(d, &long_name(count * 2)).unwrap();
        v.flush().unwrap();
        let next = v.into_device().0;
        let now = shape(&next);
        let kind = if last.1 == 0 && now.1 > 0 {
            Some("the root into a block")
        } else if now.0 > last.0 && last.1 > 0 {
            Some("a level deeper")
        } else if now.1 > last.1 && now.0 == last.0 && last.1 > 0 {
            Some("a leaf split")
        } else {
            None
        };
        if let Some(kind) = kind {
            if !triggers.iter().any(|(k, _)| *k == kind) {
                triggers.push((kind, current.clone()));
            }
        }
        current = next;
        last = now;
        count += 1;
    }
    assert_eq!(triggers.len(), 3, "not every kind of split was reached: {:?}", triggers.iter().map(|t| t.0).collect::<Vec<_>>());
    // A fuller tree, for the changes that take names out.
    while count < 150 {
        let mut v = Ntfs::mount(MemDevice(current)).unwrap();
        let d = v.lookup("d").unwrap();
        v.create(d, &long_name(count * 2)).unwrap();
        v.flush().unwrap();
        current = v.into_device().0;
        count += 1;
    }
    let full = current;
    // The name whose removal leaves the root leading to one block only:
    // the tree a level less deep (ntfs-4), blocks still under it.
    let shrinking = {
        let mut current = full.clone();
        let mut last = shape(&current);
        let mut found = None;
        for n in 0..150 {
            let mut v = Ntfs::mount(MemDevice(current.clone())).unwrap();
            let d = v.lookup("d").unwrap();
            v.remove(d, &long_name(n * 2)).unwrap();
            v.flush().unwrap();
            let next = v.into_device().0;
            let now = shape(&next);
            // Shallower, with blocks still, and the root holding names: the
            // block's names taken up (merging alone leaves the root leading
            // to one block, holding none).
            if now.0 < last.0 && now.1 > 0 && root_names(&next) > 0 {
                found = Some((current, n));
                break;
            }
            current = next;
            last = now;
        }
        found.expect("no removal made the tree shallower")
    };
    let mut cases: Vec<(&str, Vec<u8>, Op)> = triggers.into_iter().map(|(kind, bytes)| (kind, bytes, (|v: &mut Ntfs<Cut>| {
        let d = v.lookup("d")?;
        // As long as the name that set it off, and last as it was.
        v.create(d, &long_name(99_999)).map(drop)
    }) as Op)).collect();
    // Taking out: names from a full tree, until blocks merge.
    cases.push(("a name out, blocks merged", full.clone(), |v| {
        let d = v.lookup("d")?;
        for n in 0..40 {
            v.remove(d, &long_name(n * 2))?;
        }
        Ok(())
    }));
    cases.push(("a name in an inner node out", full.clone(), |v| {
        let d = v.lookup("d")?;
        // Every name: one of them is an inner node's.
        for n in (40..150).step_by(7) {
            v.remove(d, &long_name(n * 2))?;
        }
        Ok(())
    }));
    let (before_shrink, shrink_at) = shrinking;
    SHRINK_AT.store(shrink_at, std::sync::atomic::Ordering::Relaxed);
    cases.push(("the tree a level less deep", before_shrink, |v| {
        let d = v.lookup("d")?;
        v.remove(d, &long_name(SHRINK_AT.load(std::sync::atomic::Ordering::Relaxed) * 2))
    }));
    cases.push(("renamed across directories", full.clone(), |v| {
        let d = v.lookup("d")?;
        let other = v.lookup("other")?;
        v.rename(d, &long_name(10), other, "moved")
    }));
    cases.push(("a directory made and removed", full, |v| {
        let other = v.lookup("other")?;
        v.make_directory(other, "new")?;
        v.remove_directory(other, "new")
    }));
    for (what, start, op) in cases {
        let mut whole = Ntfs::mount(Cut { bytes: start.clone(), allowed: usize::MAX, writes: 0 }).unwrap();
        op(&mut whole).unwrap_or_else(|e| panic!("{what}: {e}"));
        whole.flush().unwrap();
        let whole = whole.into_device();
        let total = whole.writes;
        // The change did what it is named for.
        let (before, after) = (shape(&start), shape(&whole.bytes));
        match what {
            "the root into a block" => assert!(before.1 == 0 && after.1 > 0, "{what}: {before:?} {after:?}"),
            "a leaf split" => assert!(after.1 > before.1 && after.0 == before.0, "{what}: {before:?} {after:?}"),
            "a level deeper" => assert!(after.0 > before.0, "{what}: {before:?} {after:?}"),
            "a name out, blocks merged" => assert!(after.1 < before.1, "{what}: {before:?} {after:?}"),
            "the tree a level less deep" => assert!(after.0 < before.0 && after.1 > 0 && root_names(&whole.bytes) > 0, "{what}: {before:?} {after:?}"),
            _ => {}
        }
        // The names no part of the change takes out: in every cut.
        let names = |bytes: &[u8], at: &str| -> BTreeSet<String> {
            let mut v = Ntfs::mount(MemDevice(bytes.to_vec())).unwrap();
            let d = v.lookup(at).unwrap();
            v.list(d).unwrap().into_iter().map(|e| e.name).collect()
        };
        let kept: BTreeSet<String> = names(&start, "d").intersection(&names(&whole.bytes, "d")).cloned().collect();
        for allowed in 0..total {
            let mut v = Ntfs::mount(Cut { bytes: start.clone(), allowed, writes: 0 }).unwrap();
            let _ = op(&mut v);
            let cut = v.into_device().bytes;
            let listed = with_ntfs3g(&dir, &cut, &mut |root| (listed(root, "d"), fs::read(root.join("kept.txt")), listed(root, "other"))).unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ntfs-3g does not mount it: {e}"));
            let theirs: BTreeSet<String> = listed.0.unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ntfs-3g cannot list d: {e}")).into_iter().collect();
            let lost: Vec<&String> = kept.difference(&theirs).collect();
            assert!(lost.is_empty(), "{what}, cut after {allowed} of {total}: names lost: {lost:?}");
            assert_eq!(listed.1.unwrap(), b"left alone", "{what}, cut after {allowed} of {total}");
            if what == "renamed across directories" {
                // Under one name or the other, or both: never neither.
                assert!(theirs.contains(&long_name(10)) || listed.2.unwrap().contains(&"moved".to_string()), "{what}, cut after {allowed} of {total}: the file has no name");
            }
            let (ok, said, _) = ntfsfix_and_free(&dir, &cut);
            assert!(ok, "{what}, cut after {allowed} of {total}: ntfsfix -n: {said}");
            // Ours mounts it and finds a name no change touched.
            let mut ours = Ntfs::mount(MemDevice(cut)).unwrap();
            assert!(ours.lookup("kept.txt").is_ok());
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// How many names the big directory has.
const BIG: u32 = 3000;

/// A name as long as NTFS allows: an index block holds six.
fn big_name(n: u32) -> String {
    format!("{n:05}{}", "x".repeat(250))
}

/// A big directory (ntfs-4): so many blocks that its block bitmap no
/// longer fits in its record, and moves into a cluster of its own - the
/// directory's own name 254 letters long, so that its record is full
/// enough for that at 641 blocks rather than thousands. Then ntfs-3g
/// writes into it; ours takes every name out again and the directory
/// away, its clusters (blocks and bitmap) all given back. A cut at any
/// write of the move, and of a block freed with its bit outside the
/// record, leaves a volume ntfs-3g mounts.
#[test]
fn a_big_directory_moves_its_block_bitmap_out_of_its_record() {
    if !have_tools() {
        return;
    }
    let dir = scratch("tree-big");
    let image = make(&dir, &["-c", "512"], 32, &|root| {
        // $MFT grown by ntfs-3g: 3300 records made and given back.
        fs::create_dir(root.join("scratch")).unwrap();
        for n in 0..3300 {
            fs::write(root.join(format!("scratch/{n}")), b"").unwrap();
        }
        fs::remove_dir_all(root.join("scratch")).unwrap();
        fs::write(root.join("kept.txt"), b"left alone").unwrap();
    });
    let (_, _, free_before) = ntfsfix_and_free(&dir, &image);
    let big = "D".repeat(254);
    let order = scrambled(BIG, 5);
    // Ours: the names in, until (and past) the bitmap moving out.
    let fill = |count: usize| -> (Vec<u8>, Option<usize>) {
        let mut v = Ntfs::mount(MemDevice(image.clone())).unwrap();
        let root = v.lookup("").unwrap();
        let d = v.make_directory(root, &big).unwrap();
        let mut moved = None;
        for (i, &n) in order.iter().take(count).enumerate() {
            v.create(d, &big_name(n)).unwrap_or_else(|e| panic!("making name {i}: {e}"));
            if moved.is_none() && !v.directory_shape(d).unwrap().bitmap_in_record {
                moved = Some(i);
            }
        }
        v.flush().unwrap();
        (v.into_device().0, moved)
    };
    let (image, moved) = fill(order.len());
    let moved = moved.expect("the block bitmap never moved out of the record");
    let mut v = Ntfs::mount(MemDevice(image)).unwrap();
    let d = v.lookup(&big).unwrap();
    let shape = v.directory_shape(d).unwrap();
    assert!(!shape.bitmap_in_record && shape.blocks > 640, "{shape:?}");
    let image = v.into_device().0;
    // ntfs-3g: every name; then it writes and removes some.
    let want: BTreeSet<String> = order.iter().map(|&n| big_name(n)).collect();
    let got = with_ntfs3g(&dir, &image, &mut |root| listed(root, &big)).unwrap().unwrap();
    assert_eq!(got.len(), BIG as usize);
    assert!(got.iter().all(|n| want.contains(n)));
    let (ok, said, _) = ntfsfix_and_free(&dir, &image);
    assert!(ok, "ntfsfix -n: {said}");
    let path = dir.join("after.img");
    fs::write(&path, &image).unwrap();
    assert!(std::process::Command::new(tool("ntfs-3g").unwrap()).arg(&path).arg(dir.join("m")).status().unwrap().success());
    for n in 0..20 {
        fs::write(dir.join("m").join(&big).join(format!("theirs {n:02}")), b"").unwrap();
    }
    for n in 0..10 {
        fs::remove_file(dir.join("m").join(&big).join(big_name(order[n]))).unwrap();
    }
    unmount(&dir);
    let image = fs::read(&path).unwrap();
    // Ours reads what ntfs-3g did; a block freed with its bit outside the
    // record (the cut case below starts here).
    let mut v = Ntfs::mount(MemDevice(image.clone())).unwrap();
    let d = v.lookup(&big).unwrap();
    assert_eq!(v.list(d).unwrap().len(), BIG as usize + 10);
    assert!(!v.directory_shape(d).unwrap().bitmap_in_record);
    let theirs = image;
    // Every name out, and the directory: all its clusters back.
    let root = v.lookup("").unwrap();
    for n in &order[10..] {
        v.remove(d, &big_name(*n)).unwrap_or_else(|e| panic!("removing {n}: {e}"));
    }
    for n in 0..20 {
        v.remove(d, &format!("theirs {n:02}")).unwrap();
    }
    assert_eq!(v.directory_shape(d).unwrap().depth, 0);
    v.remove_directory(root, &big).unwrap();
    v.flush().unwrap();
    let image = v.into_device().0;
    let (ok, said, free_after) = ntfsfix_and_free(&dir, &image);
    assert!(ok, "ntfsfix -n: {said}");
    assert_eq!(free_after, free_before, "$Bitmap: the directory's blocks and bitmap given back");
    assert!(!with_ntfs3g(&dir, &image, &mut |root| root.join(&big).exists()).unwrap());
    // The cuts: the move, and blocks freed with the bitmap outside.
    let (before_move, _) = fill(moved);
    let cases: Vec<(&str, Vec<u8>, Box<dyn Fn(&mut Ntfs<Cut>) -> Result<(), Error>>)> = vec![
        ("the block bitmap moved out", before_move, Box::new(|v| {
            let d = v.lookup(&"D".repeat(254))?;
            v.create(d, &big_name(order[moved])).map(drop)
        })),
        ("blocks freed, the bitmap outside", theirs, Box::new(|v| {
            let d = v.lookup(&"D".repeat(254))?;
            // 20 names next to each other in the index: blocks emptied.
            for n in (1000..1020).filter(|n| !order[..10].contains(n)) {
                v.remove(d, &big_name(n))?;
            }
            Ok(())
        })),
    ];
    for (what, start, op) in cases {
        let mut whole = Ntfs::mount(Cut { bytes: start.clone(), allowed: usize::MAX, writes: 0 }).unwrap();
        op(&mut whole).unwrap_or_else(|e| panic!("{what}: {e}"));
        whole.flush().unwrap();
        let whole = whole.into_device();
        let total = whole.writes;
        let shape = |bytes: &[u8]| {
            let mut v = Ntfs::mount(MemDevice(bytes.to_vec())).unwrap();
            let d = v.lookup(&big).unwrap();
            v.directory_shape(d).unwrap()
        };
        let (before, after) = (shape(&start), shape(&whole.bytes));
        // No name lost: every name before, but the 20 the second takes out.
        let kept: BTreeSet<String> = {
            let mut v = Ntfs::mount(MemDevice(start.clone())).unwrap();
            let d = v.lookup(&big).unwrap();
            v.list(d).unwrap().into_iter().map(|e| e.name).filter(|n| !(1000..1020).any(|k| *n == big_name(k))).collect()
        };
        match what {
            "the block bitmap moved out" => assert!(before.bitmap_in_record && !after.bitmap_in_record, "{what}: {before:?} {after:?}"),
            _ => assert!(after.blocks < before.blocks && !after.bitmap_in_record, "{what}: {before:?} {after:?}"),
        }
        for allowed in 0..total {
            let mut v = Ntfs::mount(Cut { bytes: start.clone(), allowed, writes: 0 }).unwrap();
            let _ = op(&mut v);
            let cut = v.into_device().bytes;
            let seen = with_ntfs3g(&dir, &cut, &mut |root| (listed(root, &big), fs::read(root.join("kept.txt")))).unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ntfs-3g does not mount it: {e}"));
            let theirs: BTreeSet<String> = seen.0.unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ntfs-3g cannot list: {e}")).into_iter().collect();
            let lost: Vec<&String> = kept.difference(&theirs).collect();
            assert!(lost.is_empty(), "{what}, cut after {allowed} of {total}: ntfs-3g lost {}: {:?}", lost.len(), lost.iter().map(|n| &n[..5]).collect::<Vec<_>>());
            assert_eq!(seen.1.unwrap(), b"left alone");
            let (ok, said, _) = ntfsfix_and_free(&dir, &cut);
            assert!(ok, "{what}, cut after {allowed} of {total}: ntfsfix -n: {said}");
            let mut ours = Ntfs::mount(MemDevice(cut)).unwrap();
            let d = ours.lookup(&big).unwrap();
            // Listed (a cut may leave a name twice, which the tree check
            // would call out of order - never one lost).
            let names = ours.list(d).unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: {e}"));
            let ours: BTreeSet<String> = names.into_iter().map(|e| e.name).collect();
            let lost: Vec<&String> = kept.difference(&ours).collect();
            assert!(lost.is_empty(), "{what}, cut after {allowed} of {total}: ours lost {}: {:?}", lost.len(), lost.iter().map(|n| &n[..5]).collect::<Vec<_>>());
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}
