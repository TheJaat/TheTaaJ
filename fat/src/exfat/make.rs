//! exFAT volumes made from a tree of files (J119): the tests' builder,
//! and `exfatmake`'s, which makes the disk mnt-test serves at /mnt. It
//! shares none of the reader's code - its own checksums, hash, up-case
//! table and layout, written from the specification - so the reader is
//! held to the specification, not to itself. `tools/exfat-check.sh`
//! holds what it makes to exfatprogs' fsck.exfat.
//!
//! Built for the tests, and with the feature `make`.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// How a file's clusters lie.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// One after another, with no links in the table (NoFatChain).
    Contiguous,
    /// One after another, linked in the table.
    Chained,
    /// Linked, a free cluster between each two.
    Fragmented,
}

pub enum Node {
    File { name: String, data: Vec<u8>, valid: Option<u64>, layout: Layout, read_only: bool },
    Dir { name: String, children: Vec<Node>, layout: Layout },
}

pub fn file(name: &str, data: Vec<u8>, layout: Layout) -> Node {
    Node::File { name: name.into(), data, valid: None, layout, read_only: false }
}

pub fn dir(name: &str, children: Vec<Node>) -> Node {
    Node::Dir { name: name.into(), children, layout: Layout::Chained }
}

pub fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(29).wrapping_add(seed) ^ (i >> 9) as u8).collect()
}

// ---- the builder's own arithmetic, from the specification ---------------

pub(super) fn spec_upcase(unit: u16) -> u16 {
    match unit {
        0x61..=0x7A => unit - 0x20,
        0xE0..=0xFE if unit != 0xF7 => unit - 0x20,
        0xFF => 0x178,
        _ => unit,
    }
}

/// The compressed table of `spec_upcase`.
pub(super) fn spec_table() -> Vec<u8> {
    let mut units: Vec<u16> = vec![0xFFFF, 0x61];
    units.extend((0x61..=0x7A).map(spec_upcase));
    units.extend([0xFFFF, 0xE0 - 0x7B]);
    units.extend((0xE0..=0xFF).map(spec_upcase));
    units.extend([0xFFFF, 0xFF00]);
    units.iter().flat_map(|u| u.to_le_bytes()).collect()
}

pub(super) fn spec_sum32(bytes: &[u8], skip: &[usize]) -> u32 {
    let mut sum: u32 = 0;
    for (i, b) in bytes.iter().enumerate() {
        if !skip.contains(&i) {
            sum = (if sum & 1 == 1 { 0x8000_0000u32 } else { 0 }).wrapping_add(sum >> 1).wrapping_add(u32::from(*b));
        }
    }
    sum
}

pub(super) fn spec_sum16(bytes: &[u8], skip: &[usize]) -> u16 {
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
pub const STAMP: u32 = (44 << 25) | (3 << 21) | (5 << 16) | (10 << 11) | (20 << 5) | 15;
pub const STAMP_UNIX: u64 = 1_709_630_431;

pub struct Builder {
    sector_shift: u32,
    /// Sectors per cluster, as a power of two.
    spc_shift: u32,
    clusters: u32,
    /// One table and bitmap, or two (TexFAT's).
    pub fats: u8,
    /// With two: the second is the live one.
    pub second_active: bool,
    pub label: &'static str,
    fat: Vec<u32>,
    bitmap: Vec<u8>,
    next: u32,
    heap: Vec<u8>,
}

impl Builder {
    /// A volume of `1 << sector_shift`-byte sectors, `1 << spc_shift`
    /// sectors a cluster, and `clusters` clusters.
    pub fn new(sector_shift: u32, spc_shift: u32, clusters: u32) -> Builder {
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

    pub fn file_set(&self, name: &str, attributes: u16, first: u32, length: u64, valid: u64, layout: Layout) -> Vec<u8> {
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

    /// The volume's bytes, `root` in its root directory.
    pub fn image(self, root: &[Node]) -> Vec<u8> {
        self.image_counted(root).0
    }

    /// The volume, and how many clusters it uses.
    pub fn image_counted(mut self, root: &[Node]) -> (Vec<u8>, u32) {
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
        let used = self.bitmap.iter().map(|b| b.count_ones()).sum();
        (image, used)
    }
}

pub fn name_of(node: &Node) -> &str {
    match node {
        Node::File { name, .. } | Node::Dir { name, .. } => name,
    }
}
