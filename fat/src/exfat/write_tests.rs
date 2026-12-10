//! Writing exFAT, against a model: every change made on volumes the
//! tests' builder makes (which shares no code with the writer), the
//! volume read back and compared, its clusters counted, and - with
//! EXFAT_SAMPLES set - written out for `tools/exfat-check.sh` to hold to
//! fsck.exfat and dump.exfat:
//!
//!   written-NAME.img   a volume after a run of changes, flushed; with
//!                      written-NAME.tree (its files, as `fattool exfat
//!                      tree` prints them) and written-NAME.free (the
//!                      clusters the model says are free)
//!   crash/cut-K.img    the volume of a run of changes cut off after its
//!                      Kth sector write

use super::make::{dir, file, Builder, Layout, Node};
use super::*;
use crate::device::MemDisk;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use std::format;

const NOW: u64 = 1_765_000_000; // 2025-12-06 05:46:40 UTC

fn clock() -> u64 {
    NOW * 1_000_000_000 + 370_000_000
}

fn disk(image: Vec<u8>) -> MemDisk {
    MemDisk { bytes: image, writes_left: None }
}

fn mount(disk: MemDisk) -> ExFat<MemDisk> {
    let mut v = ExFat::mount(disk).unwrap();
    v.set_clock(clock);
    v
}

/// An empty volume of `clusters` clusters of 1 KiB, 512-byte sectors.
fn empty(clusters: u32) -> ExFat<MemDisk> {
    mount(disk(Builder::new(9, 1, clusters).image(&[])))
}

fn read_all(v: &mut ExFat<MemDisk>, path: &str) -> Vec<u8> {
    let entry = v.find(path).unwrap();
    let mut out = vec![0xEE; entry.size as usize];
    assert_eq!(v.read(path, 0, &mut out).unwrap(), out.len(), "{path}");
    out
}

fn names(v: &mut ExFat<MemDisk>, path: &str) -> Vec<String> {
    let mut names: Vec<String> = v.list(path).unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

// ---- the model ------------------------------------------------------------

/// Paths to what they are: a directory (None), or a file's bytes.
type Model = BTreeMap<String, Option<Vec<u8>>>;

/// Everything on the volume, read.
fn snapshot(v: &mut ExFat<MemDisk>) -> Model {
    let mut out = Model::new();
    let mut todo = vec![String::new()];
    while let Some(path) = todo.pop() {
        for entry in v.list(&path).unwrap() {
            let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
            if entry.directory {
                out.insert(full.clone(), None);
                todo.push(full);
            } else {
                let mut data = vec![0u8; entry.size as usize];
                assert_eq!(v.read_entry(&entry, 0, &mut data).unwrap(), data.len());
                out.insert(full, Some(data));
            }
        }
    }
    out
}

/// Every cluster each file, directory and the root holds, found from
/// their entries (not the bitmap): each must be marked used in the
/// bitmap, and none held twice unless `shared_ok` (a move cut off between
/// its two writes). How many there are.
fn clusters_held(v: &mut ExFat<MemDisk>, shared_ok: bool) -> u64 {
    let mut seen = BTreeSet::new();
    let root = v.root_stream();
    let root_bytes = v.chain_length(root.first).unwrap();
    let mut streams = vec![(Stream { length: root_bytes, valid: root_bytes, ..root }, String::from("/"))];
    let mut todo = vec![String::new()];
    while let Some(path) = todo.pop() {
        for entry in v.list(&path).unwrap() {
            let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
            if entry.directory {
                todo.push(full.clone());
            }
            streams.push((entry.stream, full));
        }
    }
    for (stream, path) in streams {
        let count = stream.length.div_ceil(v.cluster_bytes());
        for cluster in v.clusters_of(&stream, 0, count).unwrap() {
            assert!(v.allocated(cluster).unwrap(), "{path}: cluster {cluster} is free in the bitmap");
            assert!(seen.insert(cluster) || shared_ok, "{path}: cluster {cluster} is held twice");
        }
    }
    seen.len() as u64
}

/// The clusters the bitmap and the up-case table hold: what a volume
/// uses but for its root, files and directories.
fn system_clusters(v: &mut ExFat<MemDisk>) -> u64 {
    let used = u64::from(v.clusters()) - u64::from(v.free_clusters().unwrap());
    used - clusters_held(v, false)
}

#[derive(Clone, Debug)]
enum Op {
    Write(String, u64, Vec<u8>),
    Truncate(String, u64),
    Mkdir(String),
    Remove(String),
    Rename(String, String),
    Touch(String),
    Flush,
}

fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

fn is_dir(model: &Model, path: &str) -> bool {
    path.is_empty() || matches!(model.get(path), Some(None))
}

/// Whether the op should succeed on the model's volume; if so, done to
/// the model.
fn apply(model: &mut Model, op: &Op) -> bool {
    match op {
        Op::Write(path, offset, data) => {
            if !is_dir(model, parent(path)) || is_dir(model, path) {
                return false;
            }
            let bytes = model.entry(path.clone()).or_insert_with(|| Some(Vec::new())).as_mut().unwrap();
            if !data.is_empty() {
                let end = *offset as usize + data.len();
                if bytes.len() < end {
                    bytes.resize(end, 0);
                }
                bytes[*offset as usize..end].copy_from_slice(data);
            }
            true
        }
        Op::Truncate(path, length) => {
            if !is_dir(model, parent(path)) || is_dir(model, path) {
                return false;
            }
            model.entry(path.clone()).or_insert_with(|| Some(Vec::new())).as_mut().unwrap().resize(*length as usize, 0);
            true
        }
        Op::Mkdir(path) => {
            if !is_dir(model, parent(path)) || model.contains_key(path) {
                return false;
            }
            model.insert(path.clone(), None);
            true
        }
        Op::Remove(path) => {
            let inside = format!("{path}/");
            if !model.contains_key(path) || model.keys().any(|k| k.starts_with(&inside)) {
                return false;
            }
            model.remove(path);
            true
        }
        Op::Rename(from, to) => {
            let inside = format!("{from}/");
            if from == to {
                return model.contains_key(from);
            }
            if !model.contains_key(from) || !is_dir(model, parent(to)) || model.contains_key(to) || to.starts_with(&inside) {
                return false;
            }
            let moved: Vec<(String, Option<Vec<u8>>)> =
                model.iter().filter(|(k, _)| *k == from || k.starts_with(&inside)).map(|(k, v)| (k.clone(), v.clone())).collect();
            for (k, value) in moved {
                model.remove(&k);
                model.insert(format!("{to}{}", &k[from.len()..]), value);
            }
            true
        }
        Op::Touch(path) => model.contains_key(path),
        Op::Flush => true,
    }
}

fn run(v: &mut ExFat<MemDisk>, op: &Op) -> Result<(), Error> {
    match op {
        Op::Write(path, offset, data) => v.write(path, *offset, data).map(|_| ()),
        Op::Truncate(path, length) => v.truncate(path, *length),
        Op::Mkdir(path) => v.make_directory(path),
        Op::Remove(path) => v.remove(path),
        Op::Rename(from, to) => v.rename(from, to),
        Op::Touch(path) => v.touch(path),
        Op::Flush => v.flush(),
    }
}

/// A small generator, so that a run can be made again from its seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Random changes: names from a few (one long, needing three name
/// entries), two levels deep; sizes from nothing to many clusters.
fn random_ops(seed: u64, count: usize) -> Vec<Op> {
    let mut r = Random(seed);
    let long = "a name of more than fifteen units, to need three name entries";
    // And two of 255 units: sets of 19 entries, longer than a sector.
    let longest = "x".repeat(255);
    let widest = "é".repeat(255);
    let pick = |r: &mut Random| -> String {
        let names = ["a", "b", "c", "d", "dir", "e", long, &longest, &widest];
        let mut path = String::from(names[r.below(names.len() as u64) as usize]);
        if r.below(3) == 0 {
            path = format!("{}/{path}", ["dir", "d", "c"][r.below(3) as usize]);
        }
        path
    };
    let data = |r: &mut Random| -> Vec<u8> {
        let len = [0, 1, 100, 1023, 1024, 1025, 3000, 9000][r.below(8) as usize];
        let seed = r.next() as u8;
        (0..len).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect()
    };
    (0..count)
        .map(|_| match r.below(20) {
            0..=5 => {
                let offset = [0, 0, 500, 1024, 5000][r.below(5) as usize];
                Op::Write(pick(&mut r), offset, data(&mut r))
            }
            6..=7 => Op::Truncate(pick(&mut r), [0, 10, 1024, 2500, 12_000][r.below(5) as usize]),
            8..=10 => Op::Mkdir(pick(&mut r)),
            11..=13 => Op::Remove(pick(&mut r)),
            14..=16 => Op::Rename(pick(&mut r), pick(&mut r)),
            17 => Op::Touch(pick(&mut r)),
            _ => Op::Flush,
        })
        .collect()
}

/// A model's tree as `fattool IMAGE exfat tree` prints a volume's.
fn tree_text(model: &Model) -> String {
    let mut out = String::new();
    for (path, value) in model {
        match value {
            None => out.push_str(&format!("d {path}\n")),
            Some(data) => out.push_str(&format!("f {path} {}\n", data.len())),
        }
    }
    out
}

fn sample_dir() -> Option<String> {
    std::env::var("EXFAT_SAMPLES").ok()
}

/// The volume, and what the model says of it, for exfat-check.sh.
fn write_sample(name: &str, v: &mut ExFat<MemDisk>, model: &Model, base: u64) {
    if let Some(dir) = sample_dir() {
        let held = clusters_held(v, false);
        let free = u64::from(v.clusters()) - base - held;
        std::fs::write(format!("{dir}/written-{name}.tree"), tree_text(model)).unwrap();
        std::fs::write(format!("{dir}/written-{name}.free"), format!("{free}\n")).unwrap();
        std::fs::write(format!("{dir}/written-{name}.img"), &v.device.bytes).unwrap();
    }
}

/// `ops` on the volume and the model together; the volume compared with
/// the model as it goes, its clusters counted at the end, mounted again.
fn against_model(mut v: ExFat<MemDisk>, ops: &[Op], name: &str) -> ExFat<MemDisk> {
    let base = system_clusters(&mut v);
    let mut model = snapshot(&mut v);
    let mut done = 0;
    for (n, op) in ops.iter().enumerate() {
        let wanted = apply(&mut model.clone(), op);
        let got = run(&mut v, op);
        assert_eq!(got.is_ok(), wanted, "op {n} {op:?}: {got:?}");
        if wanted {
            apply(&mut model, op);
            done += 1;
        }
        if n % 10 == 0 || n + 1 == ops.len() {
            assert_eq!(snapshot(&mut v), model, "after op {n} {op:?}");
        }
    }
    // (A run in which little succeeds tests little.)
    assert!(done * 3 >= ops.len(), "{name}: only {done} of {} changes could be made", ops.len());
    v.flush().unwrap();
    // Every cluster used is held by one file, and none is lost.
    let held = clusters_held(&mut v, false);
    let used = u64::from(v.clusters()) - u64::from(v.free_clusters().unwrap());
    assert_eq!(used, base + held, "clusters marked used that no file holds, or the other way");
    let mut v = mount(v.into_device());
    assert!(!v.dirty(), "flushed, the volume is marked clean");
    assert_eq!(snapshot(&mut v), model);
    write_sample(name, &mut v, &model, base);
    v
}

// ---- the changes, one at a time -------------------------------------------

#[test]
fn files_are_made_written_cut_and_removed() {
    let mut v = empty(300);
    let free = v.free_clusters().unwrap();
    assert_eq!(v.write("hello.txt", 0, b"hello, exFAT"), Ok(12));
    assert_eq!(read_all(&mut v, "hello.txt"), b"hello, exFAT");
    // Past the end: the gap reads as zeros.
    assert_eq!(v.write("hello.txt", 3000, b"far"), Ok(3003));
    let data = read_all(&mut v, "hello.txt");
    assert_eq!(&data[..12], b"hello, exFAT");
    assert!(data[12..3000].iter().all(|&b| b == 0));
    assert_eq!(&data[3000..], b"far");
    // Cut, and grown again: what was past the cut reads as zeros.
    v.truncate("hello.txt", 5).unwrap();
    assert_eq!(read_all(&mut v, "hello.txt"), b"hello");
    v.truncate("hello.txt", 2000).unwrap();
    let data = read_all(&mut v, "hello.txt");
    assert_eq!(&data[..5], b"hello");
    assert!(data[5..].iter().all(|&b| b == 0), "the grown part is past what was written");
    let e = v.find("hello.txt").unwrap();
    assert_eq!((e.stream.length, e.stream.valid), (2000, 5));
    // An empty write makes an empty file; truncate makes one too.
    assert_eq!(v.write("empty", 0, b""), Ok(0));
    v.truncate("sized", 1500).unwrap();
    assert_eq!(read_all(&mut v, "sized"), vec![0; 1500]);
    v.touch("sized").unwrap();
    // Removed: their clusters free again.
    for name in ["hello.txt", "empty", "sized"] {
        v.remove(name).unwrap();
    }
    assert_eq!(v.free_clusters().unwrap(), free);
    assert!(names(&mut v, "").is_empty());
    // What cannot be.
    assert_eq!(v.remove("missing"), Err(Error::NotFound));
    assert_eq!(v.remove(""), Err(Error::Name));
    assert_eq!(v.touch("missing"), Err(Error::NotFound));
    assert_eq!(v.write("no/such", 0, b"x"), Err(Error::NotFound));
    assert_eq!(v.write("bad:name", 0, b"x"), Err(Error::Name));
    assert_eq!(v.write("", 0, b"x"), Err(Error::IsDirectory));
    assert_eq!(v.make_directory(".."), Err(Error::Name));
    assert_eq!(v.write(&"x".repeat(256), 0, b"x"), Err(Error::Name));
    assert_eq!(v.write("tab\there", 0, b"x"), Err(Error::Name));
    v.write(&"x".repeat(255), 0, b"longest").unwrap();
    assert_eq!(read_all(&mut v, &"X".repeat(255)), b"longest");
}

#[test]
fn directories_are_made_moved_and_removed() {
    let mut v = empty(300);
    let base = system_clusters(&mut v);
    v.make_directory("docs").unwrap();
    v.make_directory("docs/deep").unwrap();
    v.write("docs/deep/note", 0, b"note").unwrap();
    assert_eq!(v.make_directory("docs"), Err(Error::Exists));
    assert_eq!(v.make_directory("DOCS"), Err(Error::Exists), "names without case");
    assert_eq!(v.write("docs", 0, b"x"), Err(Error::IsDirectory));
    assert_eq!(v.truncate("docs", 0), Err(Error::IsDirectory));
    assert_eq!(v.write("docs/deep/note/x", 0, b"x"), Err(Error::NotDirectory));
    assert_eq!(v.remove("docs"), Err(Error::NotEmpty));
    // Across directories, and into itself.
    v.rename("docs/deep", "deep").unwrap();
    assert_eq!(names(&mut v, ""), ["deep", "docs"]);
    assert_eq!(read_all(&mut v, "deep/note"), b"note");
    assert_eq!(v.rename("deep", "deep/inner"), Err(Error::IntoItself));
    v.make_directory("deep/inner").unwrap();
    assert_eq!(v.rename("deep", "deep/inner/x"), Err(Error::IntoItself));
    assert_eq!(v.rename("deep/note", "docs"), Err(Error::Exists));
    assert_eq!(v.rename("missing", "x"), Err(Error::NotFound));
    assert_eq!(v.rename("", "x"), Err(Error::Name));
    assert_eq!(v.rename("deep/note", "nowhere/note"), Err(Error::NotFound));
    // Within a directory, and in other letters only.
    v.rename("deep/note", "deep/Note.txt").unwrap();
    v.rename("deep/Note.txt", "deep/NOTE.TXT").unwrap();
    assert_eq!(names(&mut v, "deep"), ["NOTE.TXT", "inner"]);
    v.rename("deep/note.txt", "deep/NOTE.TXT").unwrap();
    v.touch("deep").unwrap();
    v.remove("deep/inner").unwrap();
    v.remove("deep/note.txt").unwrap();
    v.remove("deep").unwrap();
    v.remove("docs").unwrap();
    assert!(names(&mut v, "").is_empty());
    let used = u64::from(v.clusters()) - u64::from(v.free_clusters().unwrap());
    assert_eq!(used, base + clusters_held(&mut v, false), "nothing lost");
}

#[test]
fn names_are_compared_by_the_volumes_up_case_table() {
    let mut v = empty(100);
    v.write("àbc", 0, b"lower").unwrap();
    assert_eq!(read_all(&mut v, "ÀBC"), b"lower");
    assert_eq!(v.make_directory("ÀBC"), Err(Error::Exists));
    v.write("ÀBC", 0, b"UPPER").unwrap();
    assert_eq!(names(&mut v, ""), ["àbc"], "the name is kept as it was first written");
    let e = v.find("àbc").unwrap();
    assert_eq!(e.stream.length, 5);
    // The hash on the disk is of the name in capitals.
    assert_eq!(u16_at(&e.set, ENTRY + 4), name_hash(&[0xC0, u16::from(b'B'), u16::from(b'C')]));
}

#[test]
fn a_file_stays_in_a_row_while_it_can_and_is_chained_when_it_cannot() {
    let mut v = empty(100);
    v.write("a", 0, &[1; 2048]).unwrap();
    let a = v.find("a").unwrap();
    assert!(a.stream.contiguous, "a new file in a row");
    v.write("a", 2048, &[2; 1024]).unwrap();
    let grown = v.find("a").unwrap();
    assert!(grown.stream.contiguous && grown.stream.first == a.stream.first, "grown in place");
    // Something right after it: it can no longer grow in place.
    v.write("b", 0, &[3; 1024]).unwrap();
    assert_eq!(v.find("b").unwrap().stream.first, a.stream.first + 3);
    v.write("a", 3072, &[4; 3000]).unwrap();
    let chained = v.find("a").unwrap();
    assert!(!chained.stream.contiguous, "chained now");
    let mut want = vec![1u8; 2048];
    want.extend([2; 1024]);
    want.extend([4; 3000]);
    assert_eq!(read_all(&mut v, "a"), want);
    assert_eq!(read_all(&mut v, "b"), vec![3; 1024]);
    // A chained file grows by its chain; cut, its chain ends where it does.
    v.write("a", 6072, &[5; 2000]).unwrap();
    v.truncate("a", 2500).unwrap();
    assert_eq!(read_all(&mut v, "a"), want[..2500]);
    let a = v.find("a").unwrap();
    let last = v.cluster_at(&a.stream, 2).unwrap();
    assert_eq!(v.next(last).unwrap(), END_OF_CHAIN);
    // No room in a row for a new file: it is chained from the start.
    let mut v = empty(20);
    for n in 0..8u8 {
        v.write(&format!("f{n}"), 0, &[n; 1024]).unwrap();
    }
    for n in (0..8).step_by(2) {
        v.remove(&format!("f{n}")).unwrap();
    }
    let free = v.free_clusters().unwrap() as usize;
    v.write("scattered", 0, &vec![9; free * 1024]).unwrap();
    assert!(!v.find("scattered").unwrap().stream.contiguous);
    assert_eq!(read_all(&mut v, "scattered"), vec![9; free * 1024]);
    assert_eq!(v.free_clusters().unwrap(), 0);
}

#[test]
fn directories_grow_a_cluster_at_a_time_and_sets_stay_in_a_sector() {
    // 512-byte clusters: 16 entries each.
    let mut v = mount(disk(Builder::new(9, 0, 400).image(&[])));
    v.make_directory("many").unwrap();
    for n in 0..40 {
        v.write(&format!("many/file {n:02}"), 0, format!("{n}").as_bytes()).unwrap();
    }
    for n in 0..30 {
        v.write(&format!("root {n:02}"), 0, b"r").unwrap();
    }
    assert!(v.find("many").unwrap().stream.length >= 40 * 3 * 32);
    for n in 0..40 {
        assert_eq!(read_all(&mut v, &format!("many/file {n:02}")), format!("{n}").as_bytes());
    }
    assert_eq!(names(&mut v, "").len(), 31);
    // Every set inside one sector.
    let mut all = v.list("many").unwrap();
    all.extend(v.list("").unwrap());
    for entry in all {
        let (_, at) = entry.place.unwrap();
        let count = entry.set.len() as u64 / 32;
        assert_eq!(at / 512, (at + count * 32 - 1) / 512, "{}", entry.name);
    }
    // A name too long for one sector's set (more than 210 units) still goes.
    let long = "y".repeat(240);
    v.write(&long, 0, b"long").unwrap();
    assert_eq!(read_all(&mut v, &long), b"long");
    // Removed, and their slots used again.
    for n in 0..40 {
        v.remove(&format!("many/file {n:02}")).unwrap();
    }
    let length = v.find("many").unwrap().stream.length;
    for n in 0..40 {
        v.write(&format!("many/again {n:02}"), 0, b"x").unwrap();
    }
    assert_eq!(v.find("many").unwrap().stream.length, length, "the deleted slots were used");
}

#[test]
fn a_full_volume_refuses_and_changes_nothing() {
    let mut v = empty(12);
    let free = v.free_clusters().unwrap() as usize;
    v.write("all", 0, &vec![1; free * 1024]).unwrap();
    v.flush().unwrap();
    let before = v.device.bytes.clone();
    assert_eq!(v.write("more", 0, b"x"), Err(Error::Full));
    assert_eq!(v.write("all", (free * 1024) as u64, b"x"), Err(Error::Full));
    assert_eq!(v.truncate("all", (free * 1024 + 1) as u64), Err(Error::Full));
    assert_eq!(v.make_directory("d"), Err(Error::Full));
    assert!(v.find("more").is_err() && v.find("d").is_err());
    v.flush().unwrap();
    assert_eq!(v.device.bytes, before, "nothing written but the dirty flag, set and cleared");
}

#[test]
fn the_volume_is_marked_dirty_while_it_changes_and_clean_once_flushed() {
    let flags = |v: &ExFat<MemDisk>| u16_at(&v.device.bytes, 106);
    let mut v = empty(100);
    assert_eq!(flags(&v) & VOLUME_DIRTY, 0);
    v.write("a", 0, b"a").unwrap();
    assert_eq!(flags(&v) & VOLUME_DIRTY, VOLUME_DIRTY, "dirty before the first change");
    v.flush().unwrap();
    assert_eq!(flags(&v) & VOLUME_DIRTY, 0);
    // (Mounted again: the boot checksum still holds.)
    let mut v = mount(v.into_device());
    assert!(!v.dirty());
    // Cut off before a flush: dirty when mounted, and this mount does not
    // clear it - only a checker can say the volume is whole.
    v.write("b", 0, b"b").unwrap();
    let mut v = mount(v.into_device());
    assert!(v.dirty());
    v.write("c", 0, b"c").unwrap();
    v.flush().unwrap();
    assert!(mount(v.into_device()).dirty());
}

#[test]
fn times_are_written_and_two_tables_are_not() {
    let mut v = empty(100);
    v.write("a", 0, b"a").unwrap();
    assert_eq!(v.find("a").unwrap().modified, NOW);
    // TexFAT's second table: not written.
    let mut b = Builder::new(9, 1, 100);
    b.fats = 2;
    let mut v = mount(disk(b.image(&[file("x", b"x".to_vec(), Layout::Chained)])));
    assert!(!v.writable());
    assert_eq!(v.write("y", 0, b"y"), Err(Error::ReadOnly));
    assert_eq!(v.remove("x"), Err(Error::ReadOnly));
    assert_eq!(Error::ReadOnly.to_string(), "the volume is not written");
}

#[test]
fn volumes_others_made_are_changed_as_well() {
    // The builder's: files in a row, chained and scattered; one half
    // written; directories.
    let lines: Vec<u8> = (0..9000).map(|i| (i % 251) as u8).collect();
    let tree: Vec<Node> = vec![
        file("chained", lines.clone(), Layout::Chained),
        file("fragmented", lines.clone(), Layout::Fragmented),
        Node::File { name: "half written".into(), data: lines.clone(), valid: Some(1000), layout: Layout::Chained, read_only: false },
        dir("docs", vec![file("a", b"A".to_vec(), Layout::Chained), dir("deeper", vec![])]),
    ];
    let v = mount(disk(Builder::new(9, 1, 300).image(&tree)));
    let ops = vec![
        Op::Write("fragmented".into(), 8990, b"0123456789 and on".to_vec()),
        Op::Write("half written".into(), 500, b"in the written part".to_vec()),
        Op::Write("half written".into(), 3000, b"past it".to_vec()),
        Op::Truncate("chained".into(), 2000),
        Op::Rename("docs/a".into(), "docs/deeper/a".into()),
        Op::Rename("fragmented".into(), "docs/moved".into()),
        Op::Remove("docs/deeper/a".into()),
        Op::Mkdir("docs/deeper/new".into()),
        Op::Write("docs/deeper/new/file".into(), 0, lines[..5000].to_vec()),
    ];
    let mut v = against_model(v, &ops, "others");
    let half = read_all(&mut v, "half written");
    assert!(half[1000..3000].iter().all(|&b| b == 0), "between the written part and the write: zeros");
}

#[test]
fn a_long_random_run_matches_the_model() {
    for (seed, clusters, cluster_shift) in [(7, 600, 1), (99, 600, 1), (12345, 2000, 0), (2026, 300, 3)] {
        let v = mount(disk(Builder::new(9, cluster_shift, clusters).image(&[])));
        against_model(v, &random_ops(seed, 400), &format!("random-{seed}"));
    }
}

// ---- cut off --------------------------------------------------------------

/// A run of changes on a volume with files on it, flushed at its end.
fn crash_run() -> (Vec<u8>, Vec<Op>) {
    let lines: Vec<u8> = (0..6000).map(|i| (i % 253) as u8).collect();
    let tree: Vec<Node> = vec![
        file("kept", lines.clone(), Layout::Chained),
        file("in a row", lines.clone(), Layout::Contiguous),
        file("to cut", lines.clone(), Layout::Fragmented),
        dir("docs", vec![file("old", b"old".to_vec(), Layout::Chained)]),
    ];
    let image = Builder::new(9, 1, 200).image(&tree);
    let ops = vec![
        Op::Write("new".into(), 0, lines[..3000].to_vec()),
        Op::Write("in a row".into(), 6000, lines[..2500].to_vec()),
        Op::Write("blocker".into(), 0, b"blocks the row".to_vec()),
        Op::Write("in a row".into(), 8500, lines[..3000].to_vec()),
        Op::Truncate("to cut".into(), 1500),
        Op::Mkdir("docs/sub".into()),
        Op::Write("docs/sub/deep".into(), 0, lines[..2000].to_vec()),
        Op::Rename("docs/old".into(), "docs/sub/renamed".into()),
        Op::Rename("new".into(), "docs/new".into()),
        Op::Remove("blocker".into()),
        Op::Write("kept".into(), 100, b"overwritten in place".to_vec()),
        Op::Flush,
    ];
    (image, ops)
}

/// The paths an op changes: cut off in the middle, they may be as they
/// were, or as they were to be, or in between.
fn touched(op: &Op) -> Vec<String> {
    match op {
        Op::Write(p, ..) | Op::Truncate(p, _) | Op::Mkdir(p) | Op::Remove(p) | Op::Touch(p) => vec![p.clone()],
        Op::Rename(a, b) => vec![a.clone(), b.clone()],
        Op::Flush => vec![],
    }
}

#[test]
fn cut_off_after_any_write_a_volume_loses_at_most_clusters() {
    let (base, ops) = crash_run();
    cut_everywhere(&base, &ops, "cut");
}

/// Names of 255 units: sets of 19 entries, longer than a sector - made,
/// moved across directories, written to (their sets rewritten) and
/// removed, cut off after each write.
#[test]
fn cut_off_after_any_write_a_set_longer_than_a_sector_is_whole_or_gone() {
    let long = "L".repeat(255);
    let other = "é".repeat(255);
    let image = Builder::new(9, 1, 200).image(&[file("kept", b"kept".to_vec(), Layout::Chained), dir("docs", vec![])]);
    let ops = vec![
        Op::Write(long.clone(), 0, b"a file with a long name".to_vec()),
        Op::Write("a short one".into(), 0, b"short".to_vec()),
        Op::Rename(long.clone(), format!("docs/{other}")),
        Op::Write(format!("docs/{other}"), 23, b", grown".to_vec()),
        Op::Remove("a short one".into()),
        Op::Remove(format!("docs/{other}")),
        Op::Flush,
    ];
    cut_everywhere(&image, &ops, "long-cut");
}

/// `ops` on `base`, cut off after each of their sector writes: each cut
/// volume readable, its clusters held as they may be, every file the
/// model finished read back; written out for exfat-check.sh as
/// crash/PREFIX-K.img.
fn cut_everywhere(base: &[u8], ops: &[Op], prefix: &str) {
    // How many sector writes the whole run takes.
    let mut v = mount(MemDisk { bytes: base.to_vec(), writes_left: Some(usize::MAX) });
    for op in ops {
        run(&mut v, op).unwrap();
    }
    let total = usize::MAX - v.device.writes_left.unwrap();
    assert!(total > 20, "{total} writes");
    assert!(!mount(MemDisk { bytes: v.into_device().bytes, writes_left: None }).dirty(), "the whole run: clean");
    let samples = sample_dir().map(|d| {
        let dir = format!("{d}/crash");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    });
    let mut cut_in = BTreeMap::new();
    for k in 0..=total {
        let mut v = mount(MemDisk { bytes: base.to_vec(), writes_left: Some(k) });
        let mut model = snapshot(&mut v);
        let mut in_flight = None;
        for (n, op) in ops.iter().enumerate() {
            match run(&mut v, op) {
                Ok(()) => {
                    apply(&mut model, op);
                }
                Err(Error::Device(_)) => {
                    in_flight = Some(n);
                    break;
                }
                Err(error) => panic!("op {n} {op:?}: {error}"),
            }
        }
        // The power back: mounted again, everything readable, every
        // cluster a file holds marked used.
        let mut v = mount(MemDisk { bytes: v.into_device().bytes, writes_left: None });
        let found = snapshot(&mut v);
        let renaming = in_flight.is_some_and(|n| matches!(ops[n], Op::Rename(..)));
        clusters_held(&mut v, renaming);
        // Every file the model has - but what the op in flight touched -
        // reads back as it was finished.
        let skip: Vec<String> = in_flight.map(|n| touched(&ops[n])).unwrap_or_default();
        for (path, value) in &model {
            if skip.iter().any(|s| path == s || path.starts_with(&format!("{s}/"))) {
                continue;
            }
            assert_eq!(found.get(path), Some(value), "cut after write {k} (in op {in_flight:?}): {path}");
        }
        if k > 0 && k < total {
            assert!(v.dirty(), "cut after write {k}: the volume is marked dirty");
        }
        *cut_in.entry(in_flight).or_insert(0) += 1;
        if let Some(dir) = &samples {
            std::fs::write(format!("{dir}/{prefix}-{k:04}.img"), &v.device.bytes).unwrap();
        }
    }
    // Every op was cut off somewhere in it.
    for n in 0..ops.len() {
        assert!(cut_in.contains_key(&Some(n)), "op {n} was never cut: {cut_in:?}");
    }
}

#[test]
fn names_of_64_to_255_units_are_made_read_moved_and_removed() {
    let mut v = empty(400);
    v.make_directory("d").unwrap();
    for (n, unit) in [(64, "a"), (65, "b"), (200, "c"), (255, "d"), (255, "é")] {
        let name = unit.repeat(n);
        v.write(&name, 0, name.as_bytes()).unwrap();
        let entry = v.find(&name.to_uppercase()).unwrap();
        // Its set: a file entry, a stream entry, a name entry per 15.
        assert_eq!(entry.set.len() / ENTRY, 2 + n.div_ceil(15), "{n} {unit}");
        // Its first two entries - what a rewrite writes - in one sector.
        let (_, at) = entry.place.unwrap();
        assert_eq!(at / 512, (at + 63) / 512, "{n} {unit}");
        assert_eq!(read_all(&mut v, &name), name.as_bytes());
        assert!(names(&mut v, "").contains(&name));
        let moved = format!("d/{}", "z".repeat(n));
        v.rename(&name, &moved).unwrap();
        v.write(&moved, name.len() as u64, b"!").unwrap();
        assert_eq!(read_all(&mut v, &moved).len(), name.len() + 1);
        v.remove(&moved).unwrap();
        assert!(names(&mut v, "d").is_empty());
    }
    assert_eq!(v.write(&"e".repeat(256), 0, b"x"), Err(Error::Name));
    v.flush().unwrap();
    let mut v = mount(v.into_device());
    assert_eq!(names(&mut v, ""), ["d"]);
}
