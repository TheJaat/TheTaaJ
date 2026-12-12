//! A file's names one at a time (ntfs-4): hard links made by ntfs-3g,
//! removed and renamed by ours one name at a time, the record freed only
//! with the last; DOS 8.3 names (made by ntfs-3g, as Windows makes them)
//! taken away with the long names they go with, never left behind - and
//! none made for new names, as ntfs-3g makes none. Checked by ntfs-3g
//! (its link count is the record's own, DOS names counted) and ntfsfix
//! -n; a cut at every write of each change leaves a volume ntfs-3g mounts
//! with no name lost.

mod common;

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use common::*;
use ntfs::{Error, MemDevice, Ntfs};

extern "C" {
    fn setxattr(path: *const std::ffi::c_char, name: *const std::ffi::c_char, value: *const std::ffi::c_void, size: usize, flags: std::ffi::c_int) -> std::ffi::c_int;
}

/// Gives `path` (on an ntfs-3g mount) the DOS 8.3 name `short`, as
/// Windows would have made it: ntfs-3g's system.ntfs_dos_name.
fn dos_name(path: &Path, short: &str) {
    let path = CString::new(path.as_os_str().as_bytes()).unwrap();
    let name = CString::new("system.ntfs_dos_name").unwrap();
    // SAFETY: both strings are NUL-terminated and outlive the call; the
    // value is `short`'s bytes, its length given.
    let r = unsafe { setxattr(path.as_ptr(), name.as_ptr(), short.as_ptr().cast(), short.len(), 0) };
    assert_eq!(r, 0, "setxattr system.ntfs_dos_name {short}: {}", std::io::Error::last_os_error());
}

/// The content of the hard-linked file: past a record, so it has
/// clusters to give back.
fn content() -> Vec<u8> {
    bytes(9000, 3)
}

fn fill(root: &Path) {
    fs::create_dir(root.join("d")).unwrap();
    fs::create_dir(root.join("e")).unwrap();
    fs::write(root.join("kept.txt"), b"left alone").unwrap();
    // One file, three names: a, b, d/c.
    fs::write(root.join("a"), content()).unwrap();
    fs::hard_link(root.join("a"), root.join("b")).unwrap();
    fs::hard_link(root.join("a"), root.join("d/c")).unwrap();
    // Long names with DOS names beside them; one with a hard link too.
    fs::write(root.join("Long name file.txt"), b"long").unwrap();
    dos_name(&root.join("Long name file.txt"), "LONGNA~1.TXT");
    fs::write(root.join("Linked long name.txt"), b"linked").unwrap();
    dos_name(&root.join("Linked long name.txt"), "LINKED~1.TXT");
    fs::hard_link(root.join("Linked long name.txt"), root.join("d/second")).unwrap();
    fs::create_dir(root.join("Long directory name")).unwrap();
    fs::write(root.join("Long directory name/inside"), b"inside").unwrap();
    dos_name(&root.join("Long directory name"), "LONGDI~1");
}

/// ntfs-3g's link count of `path`: the record's own.
fn nlink(root: &Path, path: &str) -> u64 {
    fs::metadata(root.join(path)).unwrap().nlink()
}

#[test]
fn names_go_one_at_a_time() {
    if !have_tools() {
        return;
    }
    let dir = scratch("links");
    let image = make(&dir, &["-c", "4096"], 16, &fill);
    // As ntfs-3g made them: the record counts DOS names among its links.
    let counts = with_ntfs3g(&dir, &image, &mut |r| (nlink(r, "a"), nlink(r, "Long name file.txt"), nlink(r, "d/second"))).unwrap();
    assert_eq!(counts, (3, 2, 3));
    let mut v = Ntfs::mount(MemDevice(image)).unwrap();
    v.set_clock(|| 1_765_432_100_000_000_000);
    let root = v.lookup("").unwrap();
    let d = v.lookup("d").unwrap();
    let e = v.lookup("e").unwrap();
    let a = v.lookup("a").unwrap();
    // Found by its DOS name too (as Windows finds it).
    assert_eq!(v.lookup("LONGNA~1.TXT").unwrap(), v.lookup("Long name file.txt").unwrap());
    assert_eq!(v.stat(a).unwrap().links, 3);
    // Hard links: one name out; one renamed across directories; renamed
    // onto another of its own names: nothing changes.
    v.remove(root, "b").unwrap();
    assert_eq!(v.stat(a).unwrap().links, 2);
    v.rename(d, "c", e, "c moved").unwrap();
    v.rename(root, "a", e, "c moved").unwrap();
    assert_eq!(v.stat(a).unwrap().links, 2);
    assert_eq!(v.lookup("a").unwrap(), a);
    // A long name renamed: its DOS name goes with it.
    v.rename(root, "Long name file.txt", e, "renamed.txt").unwrap();
    assert_eq!(v.lookup("LONGNA~1.TXT"), Err(Error::NotFound));
    assert_eq!(v.stat_path("e/renamed.txt").unwrap().links, 1);
    // A directory renamed by its DOS name: both its names go.
    v.rename(root, "LONGDI~1", root, "short dir").unwrap();
    assert_eq!(v.lookup("Long directory name"), Err(Error::NotFound));
    assert_eq!(v.lookup("LONGDI~1"), Err(Error::NotFound));
    // A long name removed, a hard link kept: its DOS name goes too.
    v.remove(root, "Linked long name.txt").unwrap();
    assert_eq!(v.lookup("LINKED~1.TXT"), Err(Error::NotFound));
    // New names: none with a DOS name (ntfs-3g's link count says).
    let new = v.create(root, "A new long file name.txt").unwrap();
    v.write(new, 0, b"new").unwrap();
    for n in [root, d, e] {
        v.check_directory(n).unwrap();
    }
    v.flush().unwrap();
    let image = v.into_device().0;
    let seen = with_ntfs3g(&dir, &image, &mut |r| {
        (
            listed(r, "").unwrap(),
            listed(r, "d").unwrap(),
            listed(r, "e").unwrap(),
            (nlink(r, "a"), nlink(r, "e/c moved"), nlink(r, "e/renamed.txt"), nlink(r, "d/second"), nlink(r, "A new long file name.txt")),
            (fs::read(r.join("e/c moved")).unwrap(), fs::read(r.join("d/second")).unwrap(), fs::read(r.join("short dir/inside")).unwrap()),
        )
    })
    .unwrap();
    assert_eq!(seen.0, ["A new long file name.txt", "a", "d", "e", "kept.txt", "short dir"]);
    assert_eq!(seen.1, ["second"]);
    assert_eq!(seen.2, ["c moved", "renamed.txt"]);
    assert_eq!(seen.3, (2, 2, 1, 1, 1));
    assert_eq!(seen.4, (content(), b"linked".to_vec(), b"inside".to_vec()));
    let (ok, said, free_mid) = ntfsfix_and_free(&dir, &image);
    assert!(ok, "ntfsfix -n: {said}");
    // The last names: the record and its clusters free only then.
    let mut v = Ntfs::mount(MemDevice(image)).unwrap();
    let root = v.lookup("").unwrap();
    let e = v.lookup("e").unwrap();
    v.remove(e, "c moved").unwrap();
    assert_eq!(v.stat(a).unwrap().links, 1);
    v.flush().unwrap();
    let image = v.into_device().0;
    let (_, _, free_one_left) = ntfsfix_and_free(&dir, &image);
    assert_eq!(free_one_left, free_mid, "clusters given back while a name was left");
    let mut v = Ntfs::mount(MemDevice(image)).unwrap();
    v.remove(root, "a").unwrap();
    v.flush().unwrap();
    let image = v.into_device().0;
    let (ok, said, free_after) = ntfsfix_and_free(&dir, &image);
    assert!(ok, "ntfsfix -n: {said}");
    // a's three clusters back.
    assert_eq!(free_after, free_mid + 3);
    let gone = with_ntfs3g(&dir, &image, &mut |r| (r.join("a").exists(), listed(r, "e").unwrap())).unwrap();
    assert_eq!(gone, (false, vec!["renamed.txt".to_string()]));
    fs::remove_dir_all(&dir).unwrap();
}

type Op = fn(&mut Ntfs<Cut>) -> Result<(), Error>;

#[test]
fn a_cut_at_any_write_of_a_name_change_loses_no_name() {
    if !have_tools() {
        return;
    }
    let dir = scratch("links-cut");
    let image = make(&dir, &["-c", "4096"], 16, &fill);
    let cases: [(&str, Op); 6] = [
        ("one of three names removed", |v| {
            let root = v.lookup("")?;
            v.remove(root, "b")
        }),
        ("a hard link renamed across directories", |v| {
            let (d, e) = (v.lookup("d")?, v.lookup("e")?);
            v.rename(d, "c", e, "c moved")
        }),
        ("a long name and its DOS name renamed", |v| {
            let (root, e) = (v.lookup("")?, v.lookup("e")?);
            v.rename(root, "Long name file.txt", e, "renamed.txt")
        }),
        ("a long name and its DOS name removed, a hard link kept", |v| {
            let root = v.lookup("")?;
            v.remove(root, "Linked long name.txt")
        }),
        ("a directory renamed by its DOS name", |v| {
            let root = v.lookup("")?;
            v.rename(root, "LONGDI~1", root, "short dir")
        }),
        ("all three names removed", |v| {
            let (root, d) = (v.lookup("")?, v.lookup("d")?);
            v.remove(root, "b")?;
            v.remove(d, "c")?;
            v.remove(root, "a")
        }),
    ];
    // Where each file is, by any of its names.
    let places: [&[&str]; 4] = [&["a", "b", "d/c", "e/c moved"], &["Long name file.txt", "e/renamed.txt"], &["Linked long name.txt", "d/second"], &["Long directory name/inside", "short dir/inside"]];
    for (what, op) in cases {
        let mut whole = Ntfs::mount(Cut { bytes: image.clone(), allowed: usize::MAX, writes: 0 }).unwrap();
        op(&mut whole).unwrap_or_else(|e| panic!("{what}: {e}"));
        whole.flush().unwrap();
        let total = whole.into_device().writes;
        for allowed in 0..total {
            let mut v = Ntfs::mount(Cut { bytes: image.clone(), allowed, writes: 0 }).unwrap();
            let _ = op(&mut v);
            let cut = v.into_device().bytes;
            let found = with_ntfs3g(&dir, &cut, &mut |r| {
                for d in ["", "d", "e"] {
                    listed(r, d).unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ntfs-3g cannot list {d:?}: {e}"));
                }
                (places.map(|names| names.iter().any(|n| r.join(n).exists())), fs::read(r.join("kept.txt")).unwrap())
            })
            .unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ntfs-3g does not mount it: {e}"));
            // Every file still named - but the one whose last name went.
            let last = what == "all three names removed";
            assert!(found.0.iter().enumerate().all(|(i, &named)| named || (last && i == 0)), "{what}, cut after {allowed} of {total}: a file with no name: {:?}", found.0);
            assert_eq!(found.1, b"left alone");
            let (ok, said, _) = ntfsfix_and_free(&dir, &cut);
            assert!(ok, "{what}, cut after {allowed} of {total}: ntfsfix -n: {said}");
            let mut ours = Ntfs::mount(MemDevice(cut)).unwrap();
            assert!(ours.lookup("kept.txt").is_ok());
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}
