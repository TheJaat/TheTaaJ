//! The exFAT reader against volumes made here, by a builder that shares
//! none of the reader's code: its own checksums, hash, up-case table
//! and layout, written from the specification. `tools/exfat-check.sh`
//! holds the builder's volumes to exfatprogs' fsck.exfat (set
//! EXFAT_SAMPLES to a directory and they are written there), and the
//! reader to volumes mkfs.exfat makes.

use super::*;
use crate::device::MemDisk;
use std::string::ToString;

use super::make::*;

/// The builder's volumes as disks - and, with EXFAT_SAMPLES set to a
/// directory, written there for tools/exfat-check.sh (one table only:
/// exfatprogs' fsck has no second table - TexFAT's - to check).
trait Build {
    fn build(self, root: &[Node]) -> MemDisk;
    fn build_counted(self, root: &[Node]) -> (MemDisk, u32);
}

impl Build for Builder {
    fn build(self, root: &[Node]) -> MemDisk {
        self.build_counted(root).0
    }

    fn build_counted(self, root: &[Node]) -> (MemDisk, u32) {
        let one = self.fats == 1;
        let (image, used) = self.image_counted(root);
        if let Some(dir) = std::env::var("EXFAT_SAMPLES").ok().filter(|_| one) {
            SAMPLE.with(|n| {
                let k = n.get();
                n.set(k + 1);
                let name = std::thread::current().name().unwrap_or("sample").replace("::", "-");
                std::fs::write(format!("{dir}/{name}-{k}.img"), &image).unwrap();
            });
        }
        (MemDisk { bytes: image, writes_left: None }, used)
    }
}

std::thread_local! {
    static SAMPLE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}


fn read_all(v: &mut ExFat<MemDisk>, path: &str) -> Vec<u8> {
    let entry = v.find(path).unwrap();
    let mut out = vec![0xEE; entry.size as usize];
    assert_eq!(v.read(path, 0, &mut out).unwrap(), out.len());
    out
}

fn names(v: &mut ExFat<MemDisk>, path: &str) -> Vec<String> {
    let mut names: Vec<String> = v.list(path).unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

const LONG: &str = "a name of more than fifteen units, in three entries and more - dé jà vu 😀";

fn tree() -> Vec<Node> {
    vec![
        file("empty", Vec::new(), Layout::Chained),
        file("small.txt", b"hello, exFAT".to_vec(), Layout::Contiguous),
        file("contiguous", bytes(9000, 1), Layout::Contiguous),
        file("chained", bytes(9000, 2), Layout::Chained),
        file("fragmented", bytes(13000, 3), Layout::Fragmented),
        Node::File { name: "half written".to_string(), data: bytes(6000, 4), valid: Some(1000), layout: Layout::Chained, read_only: true },
        file(LONG, b"long".to_vec(), Layout::Contiguous),
        file("àbc", b"lower".to_vec(), Layout::Contiguous),
        dir("docs", vec![file("a", b"A".to_vec(), Layout::Chained), dir("deeper", vec![dir("deepest", vec![file("z", bytes(5000, 7), Layout::Fragmented)])])]),
        dir("empty dir", Vec::new()),
    ]
}

/// The tree on a volume of 512-byte sectors and 1 KiB clusters, so
/// files and the root span several.
fn volume() -> ExFat<MemDisk> {
    ExFat::mount(Builder::new(9, 1, 200).build(&tree())).unwrap()
}

#[test]
fn a_volume_lists_and_reads_as_it_was_made() {
    let mut v = volume();
    assert_eq!(v.label(), "TAAJ STICK");
    assert_eq!(v.serial(), 0x1234_ABCD);
    assert!(!v.dirty());
    assert_eq!(v.cluster_bytes(), 1024);
    assert_eq!(v.clusters(), 200);
    let mut want: Vec<String> = ["empty", "small.txt", "contiguous", "chained", "fragmented", "half written", LONG, "àbc", "docs", "empty dir"].iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(names(&mut v, ""), want);
    assert_eq!(names(&mut v, "/"), want);
    assert_eq!(read_all(&mut v, "small.txt"), b"hello, exFAT");
    assert_eq!(read_all(&mut v, "contiguous"), bytes(9000, 1));
    assert_eq!(read_all(&mut v, "chained"), bytes(9000, 2));
    assert_eq!(read_all(&mut v, "fragmented"), bytes(13000, 3));
    assert_eq!(read_all(&mut v, "empty"), b"");
    assert_eq!(read_all(&mut v, LONG), b"long");
    assert_eq!(read_all(&mut v, "docs/deeper/deepest/z"), bytes(5000, 7));
    assert_eq!(names(&mut v, "docs"), ["a", "deeper"]);
    assert!(names(&mut v, "empty dir").is_empty());
    // Past what was written: zeros, to the length.
    let mut want = bytes(1000, 4);
    want.resize(6000, 0);
    assert_eq!(read_all(&mut v, "half written"), want);
    let entry = v.find("half written").unwrap();
    assert!(entry.read_only && !entry.directory && entry.size == 6000);
    assert_eq!(entry.modified, STAMP_UNIX);
    assert!(v.find("docs").unwrap().directory);
    assert!(v.find("").unwrap().directory);
}

#[test]
fn reads_at_any_offset_cross_clusters_and_stop_at_the_end() {
    let mut v = volume();
    let all = bytes(13000, 3);
    // Backwards too: the chain is followed again from its start.
    for (offset, len) in [(0, 1), (1023, 2), (1024, 1024), (5000, 3000), (12999, 10), (100, 12000), (3, 0), (9000, 5)] {
        let mut out = vec![0; len];
        let n = v.read("fragmented", offset as u64, &mut out).unwrap();
        let end = (offset + len).min(all.len());
        assert_eq!(&out[..n], &all[offset..end], "{offset} {len}");
    }
    let mut out = [0u8; 8];
    assert_eq!(v.read("fragmented", 13000, &mut out).unwrap(), 0);
    assert_eq!(v.read("fragmented", u64::MAX, &mut out).unwrap(), 0);
    // A read straddling what was written: data, then zeros.
    let mut out = vec![0xEE; 100];
    assert_eq!(v.read("half written", 950, &mut out).unwrap(), 100);
    assert_eq!(&out[..50], &bytes(1000, 4)[950..]);
    assert!(out[50..].iter().all(|&b| b == 0));
}

#[test]
fn names_are_found_without_case_by_the_volumes_table() {
    let mut v = volume();
    assert_eq!(read_all(&mut v, "SMALL.TXT"), b"hello, exFAT");
    assert_eq!(read_all(&mut v, "ÀBC"), b"lower");
    assert_eq!(read_all(&mut v, "Docs/DEEPER/deepest/Z"), bytes(5000, 7));
    assert_eq!(v.find("àBC").unwrap().name, "àbc", "the name as written");
    assert!(matches!(v.find("nope"), Err(Error::NotFound)));
    assert!(matches!(v.find("small.txt/x"), Err(Error::NotDirectory)));
    assert!(matches!(v.list("small.txt"), Err(Error::NotDirectory)));
    assert!(matches!(v.read("docs", 0, &mut [0; 4]), Err(Error::IsDirectory)));
    assert!(matches!(v.find("docs/.."), Err(Error::Name)));
    assert!(matches!(v.find(&"x".repeat(256)), Err(Error::Name)));
}

#[test]
fn free_clusters_are_what_the_bitmap_leaves() {
    // 203 clusters: the last byte of the bitmap is partly past the end,
    // and those bits are set - they are not clusters.
    let mut b = Builder::new(9, 1, 203);
    b.label = "";
    let (mut disk, used) = b.build_counted(&tree());
    let heap = u32_at(&disk.bytes, 88) as usize * 512;
    disk.bytes[heap + 25] |= 0xF8;
    let mut v = ExFat::mount(disk).unwrap();
    assert_eq!(v.label(), "");
    assert_eq!(v.free_clusters().unwrap(), 203 - used);
}

#[test]
fn big_sectors_big_clusters_and_a_second_live_table() {
    for (sector, spc, fats, second) in [(12, 0, 1, false), (12, 2, 2, true), (9, 6, 2, false), (10, 3, 2, true)] {
        let mut b = Builder::new(sector, spc, 120);
        b.fats = fats;
        b.second_active = second;
        let mut v = ExFat::mount(b.build(&tree())).unwrap_or_else(|e| panic!("{sector} {spc} {fats}: {e}"));
        assert_eq!(v.cluster_bytes(), 1 << (sector + spc));
        assert_eq!(read_all(&mut v, "fragmented"), bytes(13000, 3), "{sector} {spc}");
        assert_eq!(read_all(&mut v, "docs/deeper/deepest/z"), bytes(5000, 7));
        assert_eq!(names(&mut v, "").len(), 10);
    }
}

#[test]
fn a_root_of_many_clusters_and_a_directory_of_many_names() {
    let many: Vec<Node> = (0..300).map(|i| file(&format!("file number {i:03} with a longer name"), vec![i as u8; 3], Layout::Contiguous)).collect();
    let root: Vec<Node> = (0..40).map(|i| file(&format!("r{i}"), Vec::new(), Layout::Chained)).chain([dir("many", many)]).collect();
    let mut v = ExFat::mount(Builder::new(9, 0, 2000).build(&root)).unwrap();
    assert_eq!(v.list("").unwrap().len(), 41);
    assert_eq!(v.list("many").unwrap().len(), 300);
    assert_eq!(read_all(&mut v, "many/FILE NUMBER 299 WITH A LONGER NAME"), [43u8; 3]);
}

// ---- damage -------------------------------------------------------------

/// A built volume's bytes, changed by `damage`, mounted and walked: the
/// first error.
fn damaged(damage: impl FnOnce(&mut Vec<u8>, &Layout0)) -> Result<(), Error> {
    let disk = Builder::new(9, 1, 200).build(&tree());
    let layout = Layout0::of(&disk.bytes);
    let mut bytes = disk.bytes;
    damage(&mut bytes, &layout);
    let mut v = ExFat::mount(MemDisk { bytes, writes_left: None })?;
    walk_all(&mut v, "")
}

/// Every name listed, every file read.
fn walk_all(v: &mut ExFat<MemDisk>, path: &str) -> Result<(), Error> {
    for entry in v.list(path)? {
        let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
        if entry.directory {
            walk_all(v, &full)?;
        } else {
            let mut out = vec![0; entry.size.min(1 << 20) as usize];
            v.read_entry(&entry, 0, &mut out)?;
        }
    }
    Ok(())
}

/// Where a built volume's parts are, read from its boot sector.
struct Layout0 {
    fat: usize,
    heap: usize,
    cluster: usize,
    root: usize,
}

impl Layout0 {
    fn of(bytes: &[u8]) -> Layout0 {
        let sector = 1 << bytes[108];
        let cluster = sector << bytes[109];
        Layout0 { fat: u32_at(bytes, 80) as usize * sector, heap: u32_at(bytes, 88) as usize * sector, cluster, root: u32_at(bytes, 96) as usize }
    }

    fn at(&self, cluster: usize) -> usize {
        self.heap + (cluster - 2) * self.cluster
    }

    /// The byte offset of the entry set of `name` in the root.
    fn find(&self, bytes: &[u8], name: &str) -> usize {
        let units: Vec<u8> = name.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let root = self.at(self.root);
        (0..self.cluster * 8).step_by(32).map(|o| root + o).find(|&o| bytes[o] == 0x85 && bytes[o + 64] == 0xC1 && bytes[o + 66..o + 66 + units.len().min(30)] == units[..units.len().min(30)]).expect("the name's set")
    }
}

/// Rewrites the set checksum of the set at `at` after a change.
fn reseal(bytes: &mut [u8], at: usize) {
    let count = 1 + bytes[at + 1] as usize;
    let sum = spec_sum16(&bytes[at..at + 32 * count], &[2, 3]);
    bytes[at + 2..at + 4].copy_from_slice(&sum.to_le_bytes());
}

fn says(result: Result<(), Error>, words: &str) {
    match result {
        Err(Error::Corrupt(what)) if what.contains(words) => {}
        other => panic!("wanted damage saying {words:?}, got {other:?}"),
    }
}

#[test]
fn a_damaged_boot_region_is_read_from_its_backup() {
    damaged(|b, _| b[100] ^= 1).unwrap();
    // Both: refused, saying the main one's fault.
    says(damaged(|b, _| {
        b[100] ^= 1;
        b[512 * 12 + 100] ^= 1;
    }), "checksum");
    // The flags and the percent in use are outside the checksum.
    damaged(|b, _| b[112] = 50).unwrap();
    let mut v = ExFat::mount({
        let mut d = Builder::new(9, 1, 200).build(&tree());
        d.bytes[106] |= 2;
        d
    })
    .unwrap();
    assert!(v.dirty());
    assert!(v.find("docs").is_ok());
    // Not exFAT at all; too small to be one.
    assert!(matches!(ExFat::mount(MemDisk::new(64)), Err(Error::NotFat(_))));
    assert!(matches!(ExFat::mount(MemDisk { bytes: Vec::new(), writes_left: None }), Err(Error::NotFat(_))));
    let mut fat32 = MemDisk::new(70_000);
    crate::boot::format(&mut fat32, None, 1, "X").unwrap();
    assert!(matches!(ExFat::mount(fat32), Err(Error::NotFat(_))));
}

#[test]
fn a_boot_sector_that_does_not_hold_together_is_refused() {
    // Each change resealed: the checksum is right, the numbers are not.
    let seal = |b: &mut Vec<u8>| {
        let sum = spec_sum32(&b[..11 * 512], &[106, 107, 112]);
        for w in b[11 * 512..12 * 512].chunks_exact_mut(4) {
            w.copy_from_slice(&sum.to_le_bytes());
        }
        let main = b[..12 * 512].to_vec();
        b[12 * 512..24 * 512].copy_from_slice(&main);
    };
    for (what, at, value, words) in [
        ("a sector of 8 KiB", 108usize, 13u32, "sector or cluster size"),
        ("clusters of 64 MiB", 109, 17, "sector or cluster size"),
        ("three tables", 110, 3, "one table nor two"),
        ("revision 2", 105, 2, "revision"),
    ] {
        let r = damaged(|b, _| {
            b[at] = value as u8;
            seal(b);
        });
        match r {
            Err(Error::Corrupt(w)) if w.contains(words) => {}
            other => panic!("{what}: {other:?}"),
        }
    }
    says(damaged(|b, _| {
        b[92..96].copy_from_slice(&100_000u32.to_le_bytes());
        seal(b);
    }), "do not fit");
    says(damaged(|b, _| {
        let long = u64_at(b, 72) * 2;
        b[72..80].copy_from_slice(&long.to_le_bytes());
        // (The heap then fits; the device does not.)
        seal(b);
    }), "longer than its device");
    says(damaged(|b, _| {
        b[96..100].copy_from_slice(&500u32.to_le_bytes());
        seal(b);
    }), "root directory's cluster");
}

#[test]
fn damaged_entries_and_chains_are_refused_with_what_is_wrong() {
    // A set's checksum.
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        b[at + 40] ^= 1;
    }), "checksum");
    // A name not its hash (the set resealed).
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        // (Not 'C': the hash is of the name in capitals.)
        b[at + 66] = b'x';
        reseal(b, at);
    }), "name hash");
    // A first cluster outside the volume.
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        b[at + 52..at + 56].copy_from_slice(&9999u32.to_le_bytes());
        reseal(b, at);
    }), "outside the volume");
    // A length the volume cannot hold; a written length past it.
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        b[at + 56..at + 64].copy_from_slice(&(1u64 << 40).to_le_bytes());
        reseal(b, at);
    }), "longer than the volume");
    says(damaged(|b, l| {
        let at = l.find(b, "small.txt");
        b[at + 40..at + 48].copy_from_slice(&100u64.to_le_bytes());
        reseal(b, at);
    }), "written length");
    // A contiguous file running off the end.
    says(damaged(|b, l| {
        let at = l.find(b, "contiguous");
        b[at + 52..at + 56].copy_from_slice(&199u32.to_le_bytes());
        reseal(b, at);
    }), "past the volume's end");
    // A chain that ends early, or leaves the volume, or meets a bad one.
    for (value, words) in [(0xFFFF_FFFFu32, "ends before"), (7777, "outside the volume"), (0xFFFF_FFF7, "marked bad")] {
        says(damaged(|b, l| {
            let first = u32_at(b, l.find(b, "chained") + 52) as usize;
            b[l.fat + 4 * first..l.fat + 4 * first + 4].copy_from_slice(&value.to_le_bytes());
        }), words);
    }
    // The root's chain looping.
    says(damaged(|b, l| {
        let mut c = l.root;
        loop {
            let next = u32_at(b, l.fat + 4 * c);
            if next == 0xFFFF_FFFF {
                break;
            }
            c = next as usize;
        }
        b[l.fat + 4 * c..l.fat + 4 * c + 4].copy_from_slice(&(l.root as u32).to_le_bytes());
    }), "loops");
    // A file's cluster the bitmap says is free.
    says(damaged(|b, l| {
        let first = u32_at(b, l.find(b, "fragmented") + 52) as usize - 2;
        // The bitmap is the heap's first cluster (the builder's order).
        b[l.heap + first / 8] &= !(1 << (first % 8));
    }), "bitmap says is free");
    // The up-case table not its checksum.
    says(damaged(|b, l| {
        let root = l.at(l.root);
        let entry = (0..8).map(|i| root + 32 * i).find(|&o| b[o] == 0x82).unwrap();
        let table = u32_at(b, entry + 20) as usize;
        b[l.at(table) + 20] ^= 1;
    }), "up-case table");
    // A stream entry missing; a name entry missing; a stray secondary.
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        b[at + 32] = 0xC1;
        reseal(b, at);
    }), "stream entry");
    says(damaged(|b, l| {
        let at = l.find(b, LONG);
        b[at + 96] = 0xC0;
        reseal(b, at);
    }), "name entries");
    // A set whose primary is deleted and its secondaries not (a delete cut
    // off between its two writes): the secondaries are passed over, and
    // the rest is read.
    assert_eq!(
        damaged(|b, l| {
            let at = l.find(b, "chained");
            b[at] = 0x05;
        }),
        Ok(())
    );
    // A critical entry of a kind not known.
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        b[at] = 0x86;
    }), "critical entry");
}

#[test]
fn every_other_damage_is_named() {
    // The root's own entries: label (0), bitmap (32), up-case table (64).
    let root = |l: &Layout0| l.at(l.root);
    says(damaged(|b, l| {
        let r = root(l);
        let bitmap: Vec<u8> = b[r + 32..r + 64].to_vec();
        let free = r + 96 + 32 * 60;
        // (A second bitmap entry after the sets; a whole set's room is free there.)
        b.copy_within(r + 96..free, r + 128);
        b[r + 96..r + 128].copy_from_slice(&bitmap);
    }), "two allocation bitmaps");
    says(damaged(|b, l| {
        let r = root(l);
        b.copy_within(r + 96..r + 96 + 32 * 60, r + 128);
        b.copy_within(r + 64..r + 96, r + 96);
    }), "two up-case tables");
    says(damaged(|b, l| b[root(l) + 1] = 12), "label is longer");
    says(damaged(|b, l| {
        let r = root(l) + 32;
        b[r + 24..r + 32].copy_from_slice(&3u64.to_le_bytes());
    }), "bitmap is shorter");
    says(damaged(|b, l| {
        let r = root(l) + 64;
        b[r + 24..r + 32].copy_from_slice(&127u64.to_le_bytes());
    }), "up-case table's length");
    // A set: its name's length 0; a primary entry inside it; a '/' in
    // its name; a length with no clusters; a directory not of clusters.
    let set = |b: &mut Vec<u8>, l: &Layout0, name: &str, change: &dyn Fn(&mut [u8])| {
        let at = l.find(b, name);
        change(&mut b[at..at + 32 * 8]);
        reseal(b, at);
    };
    says(damaged(|b, l| set(b, l, "chained", &|s| s[35] = 0)), "or empty");
    says(damaged(|b, l| set(b, l, "small.txt", &|s| {
        s[1] = 3;
        s[96] = 0x85;
    })), "not one of its own");
    says(damaged(|b, l| set(b, l, "chained", &|s| {
        s[68] = b'/';
        // (The hash made to match: the name is now "c/ained".)
        let units: Vec<u8> = "C/AINED".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let hash = spec_sum16(&units, &[]);
        s[36..38].copy_from_slice(&hash.to_le_bytes());
    })), "character no name may");
    says(damaged(|b, l| set(b, l, "chained", &|s| s[33] = 0)), "length and no clusters");
    says(damaged(|b, l| set(b, l, "docs", &|s| {
        s[40..48].copy_from_slice(&100u64.to_le_bytes());
        s[56..64].copy_from_slice(&100u64.to_le_bytes());
    })), "whole number of clusters");
    // The boot region past the device's end: a 4 KiB-sector volume cut
    // to less than its twelve sectors.
    let mut disk = Builder::new(12, 0, 60).build(&[]);
    disk.bytes.truncate((1 << 12) * 6);
    assert!(matches!(ExFat::mount(disk), Err(Error::Corrupt(w)) if w.contains("too small for its boot region")));
    // An up-case table past every unit: a run that crosses the end, and
    // a unit after the last one.
    for units in [[0xFFFFu16, 0xFFFE, 0xFFFF, 5], [0xFFFF, 0xFFFF, 0xFFFF, 2]] {
        let long: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        assert!(matches!(expand_upcase(&long), Err(Error::Corrupt(w)) if w.contains("more than every")));
    }
    // A directory of no length lists nothing; the device comes back.
    let mut v = volume();
    let empty = Stream { first: 0, length: 0, valid: 0, contiguous: false };
    assert!(v.entries(&empty).unwrap().is_empty());
    assert_eq!(v.into_device().bytes.len() % 512, 0);
}

#[test]
fn benign_and_deleted_entries_are_passed_over() {
    let disk = Builder::new(9, 1, 200).build(&tree());
    let layout = Layout0::of(&disk.bytes);
    let mut b = disk.bytes;
    // Deleted: every entry of the set with its in-use bit clear.
    let at = layout.find(&b, "chained");
    for i in 0..3 {
        b[at + 32 * i] &= 0x7F;
    }
    // A benign primary entry - a volume GUID - over the deleted set's
    // first entry: passed over, and the deleted secondaries after it.
    let deleted = layout.find_deleted(&b);
    b[deleted] = 0xA0;
    b[deleted + 1] = 0;
    let mut v = ExFat::mount(MemDisk { bytes: b, writes_left: None }).unwrap();
    assert!(!names(&mut v, "").contains(&"chained".to_string()));
    assert_eq!(names(&mut v, "").len(), 9);
    assert!(matches!(v.find("chained"), Err(Error::NotFound)));
    walk_all(&mut v, "").unwrap();
}

impl Layout0 {
    /// The first entry of a deleted set in the root (type 0x05).
    fn find_deleted(&self, bytes: &[u8]) -> usize {
        let root = self.at(self.root);
        (0..self.cluster * 8).step_by(32).map(|o| root + o).find(|&o| bytes[o] == 0x05).expect("a deleted set")
    }
}

#[test]
fn a_set_with_a_vendors_benign_secondary_reads() {
    let mut set = Builder::new(9, 1, 200).file_set("vendor", 0x20, 0, 0, 0, Layout::Chained);
    // One more secondary: benign (0xE0), counted and summed in.
    set.push(0xE0);
    set.extend([0u8; 31]);
    set[1] += 1;
    let sum = spec_sum16(&set, &[2, 3]);
    set[2..4].copy_from_slice(&sum.to_le_bytes());
    // Over the set of an empty file "x", in a root with room after it.
    let mut disk = Builder::new(9, 1, 200).build(&[file("x", Vec::new(), Layout::Chained)]);
    let layout = Layout0::of(&disk.bytes);
    let at = layout.find(&disk.bytes, "x");
    disk.bytes[at..at + set.len()].copy_from_slice(&set);
    let mut v = ExFat::mount(disk).unwrap();
    assert_eq!(names(&mut v, ""), ["vendor"]);
    // Made critical (0xC2, not a name), it is refused.
    let mut disk = Builder::new(9, 1, 200).build(&[file("x", Vec::new(), Layout::Chained)]);
    set[96] = 0xC2;
    let sum = spec_sum16(&set, &[2, 3]);
    set[2..4].copy_from_slice(&sum.to_le_bytes());
    disk.bytes[at..at + set.len()].copy_from_slice(&set);
    let mut v = ExFat::mount(disk).unwrap();
    says(v.list("").map(|_| ()), "critical entry");
}

#[test]
fn no_damage_anywhere_makes_it_panic() {
    // Bytes changed at random, many times over: mounting and walking
    // may fail, and must only fail.
    let base = Builder::new(9, 1, 200).build(&tree()).bytes;
    let layout = Layout0::of(&base);
    let interesting = layout.heap + 30 * layout.cluster;
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..3000 {
        let mut bytes = base.clone();
        for _ in 0..1 + round % 4 {
            // Mostly where the metadata is: boot, tables, the first clusters.
            let at = (random() as usize) % interesting;
            bytes[at] = random() as u8;
        }
        if let Ok(mut v) = ExFat::mount(MemDisk { bytes, writes_left: None }) {
            let _ = walk_all(&mut v, "");
            let _ = v.free_clusters();
        }
    }
}

#[test]
fn checksums_and_hash_are_the_specifications() {
    // The reader's against the builder's, which fsck.exfat checks.
    let table = spec_table();
    assert_eq!(table_checksum(&table), spec_sum32(&table, &[]));
    let some: Vec<u8> = (0..2000).map(|i| (i * 7 % 251) as u8).collect();
    assert_eq!(boot_checksum(&some), spec_sum32(&some, &[106, 107, 112]));
    assert_eq!(set_checksum(&some[..96]), spec_sum16(&some[..96], &[2, 3]));
    let units: Vec<u16> = "ÀBC".encode_utf16().collect();
    let le: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(name_hash(&units), spec_sum16(&le, &[]));
    let expanded = expand_upcase(&table).unwrap();
    assert_eq!(expanded.len(), 65536);
    assert!((0..=0xFFFFu16).all(|u| expanded[usize::from(u)] == spec_upcase(u)));
    assert!(matches!(expand_upcase(&[0xFF, 0xFF]), Err(Error::Corrupt(_))));
    // The last unit's mapping written out, as mkfs.exfat ends its table:
    // 0xFFFF there maps 0xFFFF, and starts no run.
    let ends: Vec<u8> = [0xFFFFu16, 0xFFFF, 0xFFFF].iter().flat_map(|u| u.to_le_bytes()).collect();
    let expanded = expand_upcase(&ends).unwrap();
    assert_eq!((expanded.len(), expanded[0xFFFF], expanded[0x61]), (65536, 0xFFFF, 0x61));
    assert!(matches!(expand_upcase(&[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02, 0x00]), Err(Error::Corrupt(_))));
    // A timestamp: with no offset, the time as written; west of UTC.
    assert_eq!(timestamp(STAMP, 0, 0), STAMP_UNIX + 3600 - 1);
    assert_eq!(timestamp(STAMP, 199, 0x80 | 0x7C), STAMP_UNIX + 3600 + 3600);
}
