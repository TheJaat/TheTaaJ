//! The exFAT reader against volumes made here, by a builder that shares
//! none of the reader's code: its own checksums, hash, up-case table
//! and layout, written from the specification. `tools/exfat-check.sh`
//! holds the builder's volumes to exfatprogs' fsck.exfat (set
//! EXFAT_SAMPLES to a directory and they are written there), and the
//! reader to volumes mkfs.exfat makes.

use super::*;
use crate::device::MemDisk;
use std::string::ToString;

/// How a file's clusters lie.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Layout {
    /// One after another, with no links in the table (NoFatChain).
    Contiguous,
    /// One after another, linked in the table.
    Chained,
    /// Linked, a free cluster between each two.
    Fragmented,
}

enum Node {
    File { name: String, data: Vec<u8>, valid: Option<u64>, layout: Layout, read_only: bool },
    Dir { name: String, children: Vec<Node>, layout: Layout },
}

fn file(name: &str, data: Vec<u8>, layout: Layout) -> Node {
    Node::File { name: name.to_string(), data, valid: None, layout, read_only: false }
}

fn dir(name: &str, children: Vec<Node>) -> Node {
    Node::Dir { name: name.to_string(), children, layout: Layout::Chained }
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(29).wrapping_add(seed) ^ (i >> 9) as u8).collect()
}

// ---- the builder's own arithmetic, from the specification ---------------

fn spec_upcase(unit: u16) -> u16 {
    match unit {
        0x61..=0x7A => unit - 0x20,
        0xE0..=0xFE if unit != 0xF7 => unit - 0x20,
        0xFF => 0x178,
        _ => unit,
    }
}

/// The compressed table of `spec_upcase`.
fn spec_table() -> Vec<u8> {
    let mut units: Vec<u16> = vec![0xFFFF, 0x61];
    units.extend((0x61..=0x7A).map(spec_upcase));
    units.extend([0xFFFF, 0xE0 - 0x7B]);
    units.extend((0xE0..=0xFF).map(spec_upcase));
    units.extend([0xFFFF, 0xFF00]);
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

fn spec_sum32(bytes: &[u8], skip: &[usize]) -> u32 {
    let mut sum: u32 = 0;
    for (i, b) in bytes.iter().enumerate() {
        if !skip.contains(&i) {
            sum = (if sum & 1 == 1 { 0x8000_0000u32 } else { 0 }).wrapping_add(sum >> 1).wrapping_add(u32::from(*b));
        }
    }
    sum
}

fn spec_sum16(bytes: &[u8], skip: &[usize]) -> u16 {
    let mut sum: u16 = 0;
    for (i, b) in bytes.iter().enumerate() {
        if !skip.contains(&i) {
            sum = (if sum & 1 == 1 { 0x8000u16 } else { 0 }).wrapping_add(sum >> 1).wrapping_add(u16::from(*b));
        }
    }
    sum
}

/// 2024-03-05 10:20:30, plus 150 hundredths, written one hour east of
/// UTC: 09:20:31 UTC.
const STAMP: u32 = (44 << 25) | (3 << 21) | (5 << 16) | (10 << 11) | (20 << 5) | 15;
const STAMP_UNIX: u64 = 1_709_630_431;

struct Builder {
    sector_shift: u32,
    /// Sectors per cluster, as a power of two.
    spc_shift: u32,
    clusters: u32,
    fats: u8,
    second_active: bool,
    label: &'static str,
    fat: Vec<u32>,
    bitmap: Vec<u8>,
    next: u32,
    heap: Vec<u8>,
}

impl Builder {
    fn new(sector_shift: u32, spc_shift: u32, clusters: u32) -> Builder {
        Builder {
            sector_shift,
            spc_shift,
            clusters,
            fats: 1,
            second_active: false,
            label: "TAAJ STICK",
            fat: vec![0; clusters as usize + 2],
            bitmap: vec![0; (clusters as usize).div_ceil(8)],
            next: 2,
            heap: vec![0; (clusters as usize) << (sector_shift + spc_shift)],
        }
    }

    fn cluster(&self) -> usize {
        1 << (self.sector_shift + self.spc_shift)
    }

    fn alloc(&mut self, count: usize, layout: Layout) -> Vec<u32> {
        let mut got = Vec::new();
        for _ in 0..count {
            let c = self.next;
            assert!(c < self.clusters + 2, "the test volume is too small");
            self.bitmap[(c - 2) as usize / 8] |= 1 << ((c - 2) % 8);
            got.push(c);
            self.next += if layout == Layout::Fragmented { 2 } else { 1 };
        }
        if layout != Layout::Contiguous {
            for pair in got.windows(2) {
                self.fat[pair[0] as usize] = pair[1];
            }
            if let Some(&last) = got.last() {
                self.fat[last as usize] = 0xFFFF_FFFF;
            }
        }
        got
    }

    fn put(&mut self, clusters: &[u32], data: &[u8]) {
        let size = self.cluster();
        for (i, chunk) in data.chunks(size).enumerate() {
            let at = (clusters[i] as usize - 2) * size;
            self.heap[at..at + chunk.len()].copy_from_slice(chunk);
        }
    }

    /// Clusters for `data` (at least one), written.
    fn store(&mut self, data: &[u8], layout: Layout) -> u32 {
        if data.is_empty() {
            return 0;
        }
        let clusters = self.alloc(data.len().div_ceil(self.cluster()), layout);
        self.put(&clusters, data);
        clusters[0]
    }

    fn file_set(&self, name: &str, attributes: u16, first: u32, length: u64, valid: u64, layout: Layout) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let names = units.len().div_ceil(15);
        let mut set = vec![0u8; 32 * (2 + names)];
        set[0] = 0x85;
        set[1] = (1 + names) as u8;
        set[4..6].copy_from_slice(&attributes.to_le_bytes());
        set[12..16].copy_from_slice(&STAMP.to_le_bytes());
        set[21] = 150;
        set[23] = 0x80 | 4;
        let s = &mut set[32..64];
        s[0] = 0xC0;
        s[1] = if length > 0 { 1 } else { 0 } | if layout == Layout::Contiguous && length > 0 { 2 } else { 0 };
        s[3] = units.len() as u8;
        let up: Vec<u8> = units.iter().flat_map(|&u| spec_upcase(u).to_le_bytes()).collect();
        s[4..6].copy_from_slice(&spec_sum16(&up, &[]).to_le_bytes());
        s[8..16].copy_from_slice(&valid.to_le_bytes());
        s[20..24].copy_from_slice(&first.to_le_bytes());
        s[24..32].copy_from_slice(&length.to_le_bytes());
        for (n, chunk) in units.chunks(15).enumerate() {
            let e = &mut set[64 + 32 * n..96 + 32 * n];
            e[0] = 0xC1;
            for (i, u) in chunk.iter().enumerate() {
                e[2 + 2 * i..4 + 2 * i].copy_from_slice(&u.to_le_bytes());
            }
        }
        let sum = spec_sum16(&set, &[2, 3]);
        set[2..4].copy_from_slice(&sum.to_le_bytes());
        set
    }

    /// The entries of a directory of `children`, their data stored.
    fn directory(&mut self, children: &[Node]) -> Vec<u8> {
        let mut entries = Vec::new();
        for child in children {
            match child {
                Node::File { name, data, valid, layout, read_only } => {
                    let first = self.store(data, *layout);
                    let length = data.len() as u64;
                    let valid = valid.unwrap_or(length);
                    let attributes = 0x20 | if *read_only { 1 } else { 0 };
                    entries.extend(self.file_set(name, attributes, first, length, valid, *layout));
                }
                Node::Dir { name, children, layout } => {
                    let (first, length) = self.store_directory(children, *layout);
                    entries.extend(self.file_set(name, 0x10, first, length, length, *layout));
                }
            }
        }
        entries
    }

    /// A subdirectory: its clusters taken first (so its children's
    /// follow), its entries written after.
    fn store_directory(&mut self, children: &[Node], layout: Layout) -> (u32, u64) {
        let size = self.cluster();
        let need = children.iter().map(|c| 32 * (2 + name_of(c).encode_utf16().count().div_ceil(15))).sum::<usize>().max(1);
        let clusters = self.alloc(need.div_ceil(size), layout);
        let entries = self.directory(children);
        self.put(&clusters, &entries);
        (clusters[0], (clusters.len() * size) as u64)
    }

    fn build(self, root: &[Node]) -> MemDisk {
        self.build_counted(root).0
    }

    /// The volume, and how many clusters it uses.
    fn build_counted(mut self, root: &[Node]) -> (MemDisk, u32) {
        let size = self.cluster();
        let sector = 1usize << self.sector_shift;
        // The bitmap (one per table), the up-case table, then the root.
        let bitmap_bytes = self.bitmap.len();
        let bitmaps: Vec<u32> = (0..self.fats).map(|_| self.alloc(bitmap_bytes.div_ceil(size), Layout::Chained)[0]).collect();
        let table = spec_table();
        let table_first = self.store(&table, Layout::Chained);
        let mut special = Vec::new();
        let label: Vec<u16> = self.label.encode_utf16().collect();
        let mut e = [0u8; 32];
        e[0] = 0x83;
        e[1] = label.len() as u8;
        for (i, u) in label.iter().enumerate() {
            e[2 + 2 * i..4 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
        special.extend(e);
        for (n, &first) in bitmaps.iter().enumerate() {
            let mut e = [0u8; 32];
            e[0] = 0x81;
            e[1] = n as u8;
            e[20..24].copy_from_slice(&first.to_le_bytes());
            e[24..32].copy_from_slice(&(bitmap_bytes as u64).to_le_bytes());
            special.extend(e);
        }
        let mut e = [0u8; 32];
        e[0] = 0x82;
        e[4..8].copy_from_slice(&spec_sum32(&table, &[]).to_le_bytes());
        e[20..24].copy_from_slice(&table_first.to_le_bytes());
        e[24..32].copy_from_slice(&(table.len() as u64).to_le_bytes());
        special.extend(e);
        let need = special.len() + root.iter().map(|c| 32 * (2 + name_of(c).encode_utf16().count().div_ceil(15))).sum::<usize>();
        let root_clusters = self.alloc(need.div_ceil(size), Layout::Chained);
        let mut entries = special;
        entries.extend(self.directory(root));
        self.put(&root_clusters, &entries);
        // The bitmap last: everything is allocated now.
        let map = self.bitmap.clone();
        for &first in &bitmaps {
            let clusters: Vec<u32> = {
                let mut c = vec![first];
                while self.fat[*c.last().unwrap() as usize] != 0xFFFF_FFFF {
                    c.push(self.fat[*c.last().unwrap() as usize]);
                }
                c
            };
            self.put(&clusters, &map);
        }
        // The layout: boot regions, the table(s), the heap.
        let fat_offset = 32u32;
        let fat_length = ((self.clusters as usize + 2) * 4).div_ceil(sector) as u32;
        let spc = 1u32 << self.spc_shift;
        let heap_offset = (fat_offset + fat_length * u32::from(self.fats)).div_ceil(spc) * spc;
        let total = heap_offset as u64 + (u64::from(self.clusters) << self.spc_shift);
        let mut image = vec![0u8; total as usize * sector];
        let mut boot = vec![0u8; 12 * sector];
        boot[0..3].copy_from_slice(&[0xEB, 0x76, 0x90]);
        boot[3..11].copy_from_slice(b"EXFAT   ");
        boot[72..80].copy_from_slice(&total.to_le_bytes());
        boot[80..84].copy_from_slice(&fat_offset.to_le_bytes());
        boot[84..88].copy_from_slice(&fat_length.to_le_bytes());
        boot[88..92].copy_from_slice(&heap_offset.to_le_bytes());
        boot[92..96].copy_from_slice(&self.clusters.to_le_bytes());
        boot[96..100].copy_from_slice(&root_clusters[0].to_le_bytes());
        boot[100..104].copy_from_slice(&0x1234_ABCDu32.to_le_bytes());
        boot[104..106].copy_from_slice(&[0, 1]);
        boot[106..108].copy_from_slice(&u16::from(self.second_active).to_le_bytes());
        boot[108] = self.sector_shift as u8;
        boot[109] = self.spc_shift as u8;
        boot[110] = self.fats;
        boot[111] = 0x80;
        boot[510] = 0x55;
        boot[511] = 0xAA;
        for s in 1..=8 {
            boot[(s + 1) * sector - 2..(s + 1) * sector].copy_from_slice(&[0x55, 0xAA]);
        }
        let sum = spec_sum32(&boot[..11 * sector], &[106, 107, 112]);
        for word in boot[11 * sector..].chunks_exact_mut(4) {
            word.copy_from_slice(&sum.to_le_bytes());
        }
        image[..12 * sector].copy_from_slice(&boot);
        image[12 * sector..24 * sector].copy_from_slice(&boot);
        let mut fat = self.fat.clone();
        fat[0] = 0xFFFF_FFF8;
        fat[1] = 0xFFFF_FFFF;
        let fat_bytes: Vec<u8> = fat.iter().flat_map(|e| e.to_le_bytes()).collect();
        // With two tables and the second live, the first is left empty:
        // a reader of the wrong one would find nothing.
        let live = if self.fats == 2 && self.second_active { 1 } else { 0 };
        for n in 0..u32::from(self.fats) {
            if self.fats == 2 && n != live && self.second_active {
                continue;
            }
            let at = (fat_offset + n * fat_length) as usize * sector;
            image[at..at + fat_bytes.len()].copy_from_slice(&fat_bytes);
        }
        let heap = heap_offset as usize * sector;
        image[heap..heap + self.heap.len()].copy_from_slice(&self.heap);
        // (exfatprogs' fsck has no second table - TexFAT's - to check.)
        if let Some(dir) = std::env::var("EXFAT_SAMPLES").ok().filter(|_| self.fats == 1) {
            SAMPLE.with(|n| {
                let k = n.get();
                n.set(k + 1);
                let name = std::thread::current().name().unwrap_or("sample").replace("::", "-");
                std::fs::write(format!("{dir}/{name}-{k}.img"), &image).unwrap();
            });
        }
        let used = self.bitmap.iter().map(|b| b.count_ones()).sum();
        (MemDisk { bytes: image, writes_left: None }, used)
    }
}

std::thread_local! {
    static SAMPLE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn name_of(node: &Node) -> &str {
    match node {
        Node::File { name, .. } | Node::Dir { name, .. } => name,
    }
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
    says(damaged(|b, l| {
        let at = l.find(b, "chained");
        b[at] = 0x05;
    }), "no primary entry");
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
