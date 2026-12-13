//! TheTaaJ's own ISO 9660 writer (J24): a directory made a bootable CD
//! image, in place of xorriso - so that TheTaaJ can make its own image
//! (J25) - and reproducible to the byte.
//!
//! What it writes, in 2 KiB blocks:
//!
//! - **0-15, the system area**: zeros; or, for a hybrid image, a master
//!   boot record (the bootloader's `mbr.bin`, its first 432 bytes) with
//!   the BIOS boot image's place at 0x1B0, the disk signature at 0x1B8
//!   and a partition table.
//! - **16 on, the volume descriptors**: the primary one; El Torito's boot
//!   record, if the image boots; the terminator.
//! - **For a hybrid image, a second set** at the partition's own block 16
//!   (absolute 32), with its own copy of the path tables and directories
//!   addressed from the partition's start - as xorriso's
//!   `-partition_offset 16` writes them - so that partition 1 is itself
//!   an ISO 9660 file system another system can mount.
//! - **The boot catalog** (El Torito), shown as `/BOOT.CAT`: the BIOS
//!   entry (no emulation, 4 sectors loaded, as stage1 wants) and, if
//!   given, a UEFI one.
//! - The path tables, the directories, then every file's bytes, each on
//!   a block of its own, in path order.
//! - **After the ISO, appended partitions** (the EFI system partition,
//!   a stick's TaajFS), each from a 1 MiB boundary, as partitions 2 on.
//!
//! **Names** are ISO 9660's: upper case, d-characters (`A-Z 0-9 _`) and
//! one dot, a file's ending in `;1`. TheTaaJ's BIOS loader looks for
//! `STAGE2.BIN` and `KERNEL/KERNEL.ELF` by exactly those names. A name
//! that cannot be written so, or two that become one, are refused, not
//! changed.
//!
//! **Dates** are "not given" unless a time is passed (SOURCE_DATE_EPOCH):
//! two runs on the same files are the same bytes.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::Path;

pub const BLOCK: usize = 2048;
const SECTOR: u64 = 512;
/// Where the volume descriptors start (blocks).
const DESCRIPTORS: u64 = 16;
/// A partition offset's blocks: xorriso's 16, partition 1 from 32 KiB.
pub const PARTITION_OFFSET: u64 = 16;
/// Partitions start and end on 1 MiB, in 512-byte sectors (xorriso's
/// "cyl-align-all" with 64 heads and 32 sectors).
const ALIGN: u64 = 2048;
const HEADS: u64 = 64;
const SECTORS_PER_TRACK: u64 = 32;
/// What of the MBR file is boot code: up to the boot image's place.
pub const MBR_CODE: usize = 0x1B0;
/// The longest d-character name ISO 9660 level 3 allows (with `;1`).
const NAME_MAX: usize = 30;
/// Directories at most this deep (ISO 9660's 8 levels).
const DEPTH_MAX: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// A file or directory name ISO 9660 cannot hold.
    BadName(String),
    /// Two names that become one.
    SameName(String, String),
    /// Directories nested deeper than ISO 9660 allows.
    TooDeep(String),
    /// A boot image named that is not a file in the tree.
    NoBootImage(String),
    /// Bigger than ISO 9660's 32-bit sizes, or a partition table's.
    TooBig(String),
    /// A partition type of 0, or a number out of 2 to 4, or twice.
    BadPartition(String),
    /// The MBR file is not 512 bytes ending in 0x55 0xAA.
    BadMbr,
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::BadName(name) => write!(f, "{name}: not a name ISO 9660 can hold (A-Z, 0-9, _ and one dot; at most 30)"),
            Error::SameName(a, b) => write!(f, "{a} and {b} are the same name in ISO 9660"),
            Error::TooDeep(path) => write!(f, "{path}: deeper than ISO 9660's 8 levels"),
            Error::NoBootImage(path) => write!(f, "{path}: no such file in the tree, to boot"),
            Error::TooBig(what) => write!(f, "{what}: too big"),
            Error::BadPartition(what) => write!(f, "{what}"),
            Error::BadMbr => write!(f, "the MBR file is not 512 bytes ending in 0x55 0xAA"),
            Error::Io(what) => write!(f, "{what}"),
        }
    }
}

/// A file or directory of the tree, by its path's parts (as given).
#[derive(Debug, Clone)]
pub enum Node {
    File(Vec<u8>),
    Directory(BTreeMap<String, Node>),
}

/// What to make.
#[derive(Debug, Default, Clone)]
pub struct Options {
    pub volume: String,
    /// The BIOS boot image's path in the tree (no emulation, 4 sectors).
    pub bios: Option<String>,
    /// The UEFI boot image's path in the tree (a FAT image).
    pub efi: Option<String>,
    /// A hybrid image: the MBR file's bytes (512, with its 0x55 0xAA).
    pub mbr: Option<Vec<u8>>,
    /// Partitions after the ISO: (number 2-4, type, bytes).
    pub append: Vec<(u8, u8, Vec<u8>)>,
    /// Seconds since 1970 for every date, or none given.
    pub time: Option<u64>,
    /// A hybrid image's MBR disk signature (bytes 440-443): what the
    /// loaders hand the kernel as the boot disk's identity, and the USB
    /// stick driver finds the system's stick by (TheTaaJ K78). None, or
    /// 0: one made from the image's own bytes - the same files still
    /// make the same bytes. `mkiso` gives each image a random one.
    pub disk_id: Option<u32>,
}

/// Where a hybrid image's MBR keeps its disk signature.
pub const DISK_SIGNATURE: usize = 0x1B8;

/// A signature from the image's bytes (FNV-1a), never 0: an image with
/// no signature given still has one, the same for the same files.
pub fn signature_of(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811C_9DC5;
    for &byte in bytes {
        hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    hash.max(1)
}

/// The tree in `dir`, read from the disk.
pub fn read_tree(dir: &Path) -> Result<Node, Error> {
    let mut entries = BTreeMap::new();
    let listing = fs::read_dir(dir).map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
    for entry in listing {
        let entry = entry.map_err(|e| Error::Io(format!("{}: {e}", dir.display())))?;
        let name = entry.file_name().into_string().map_err(|n| Error::BadName(n.to_string_lossy().into_owned()))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
        let kind = if kind.is_symlink() { fs::metadata(&path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?.file_type() } else { kind };
        let node = if kind.is_dir() {
            read_tree(&path)?
        } else {
            Node::File(fs::read(&path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?)
        };
        entries.insert(name, node);
    }
    Ok(Node::Directory(entries))
}

/// `name` as ISO 9660 writes it: upper case, the file's `;1` added.
pub fn iso_name(name: &str, directory: bool) -> Result<String, Error> {
    let upper = name.to_ascii_uppercase();
    let dots = upper.bytes().filter(|&b| b == b'.').count();
    let fits = !upper.is_empty()
        && upper.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
        && if directory { dots == 0 } else { dots <= 1 && upper != "." }
        && upper.len() + if directory { 0 } else { 2 } <= NAME_MAX
        && !upper.starts_with('.');
    if !fits {
        return Err(Error::BadName(name.to_string()));
    }
    Ok(if directory { upper } else { format!("{upper};1") })
}

/// A directory as laid out: its ISO names, sorted as ISO 9660 sorts them.
struct Dir {
    parent: usize,
    /// Its ISO name ("" for the root).
    name: String,
    /// (ISO name, a file's index or a directory's).
    entries: Vec<(String, Entry)>,
    /// Its blocks (its records), and where they are, in each tree.
    blocks: u64,
    at: u64,
    at_partition: u64,
}

#[derive(Clone, Copy)]
enum Entry {
    File(usize),
    Dir(usize),
}

struct File {
    bytes: Vec<u8>,
    at: u64,
}

struct Layout {
    dirs: Vec<Dir>,
    files: Vec<File>,
}

fn layout(root: &Node) -> Result<Layout, Error> {
    let mut layout = Layout { dirs: Vec::new(), files: Vec::new() };
    let Node::Directory(top) = root else { return Err(Error::Io(String::from("the tree is not a directory"))) };
    // Breadth first: the path tables want directories by level, each
    // level's by parent, then name.
    let mut queue = vec![(String::from(""), 0usize, String::new(), top, 1usize)];
    let mut next = 0;
    while next < queue.len() {
        let (path, parent, name, children, depth) = queue[next].clone();
        let index = layout.dirs.len();
        let mut entries: Vec<(String, Entry)> = Vec::new();
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        for (child, node) in children.iter() {
            let child_path = if path.is_empty() { child.clone() } else { format!("{path}/{child}") };
            let directory = matches!(node, Node::Directory(_));
            let iso = iso_name(child, directory).map_err(|_| Error::BadName(child_path.clone()))?;
            // A file `A` and a directory `A` differ only by `;1`.
            let key = iso.trim_end_matches(";1").to_string();
            if let Some(other) = seen.insert(key, child_path.clone()) {
                return Err(Error::SameName(other, child_path));
            }
            match node {
                Node::File(bytes) => {
                    if bytes.len() as u64 > u32::MAX as u64 {
                        return Err(Error::TooBig(child_path));
                    }
                    layout.files.push(File { bytes: bytes.clone(), at: 0 });
                    entries.push((iso, Entry::File(layout.files.len() - 1)));
                }
                Node::Directory(grand) => {
                    if depth + 1 > DEPTH_MAX {
                        return Err(Error::TooDeep(child_path));
                    }
                    // Its number is known once it is laid out: queued now.
                    entries.push((iso.clone(), Entry::Dir(queue.len())));
                    queue.push((child_path, index, iso, grand, depth + 1));
                }
            }
        }
        // ISO 9660's order: by name, as bytes.
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        layout.dirs.push(Dir { parent, name, entries, blocks: 0, at: 0, at_partition: 0 });
        next += 1;
    }
    for index in 0..layout.dirs.len() {
        // "." and "..", then each entry; a record never crosses a block.
        let mut used = record_length(1) * 2;
        let mut blocks = 1;
        for (name, _) in &layout.dirs[index].entries {
            let length = record_length(name.len());
            if used + length > BLOCK {
                blocks += 1;
                used = 0;
            }
            used += length;
        }
        layout.dirs[index].blocks = blocks;
    }
    Ok(layout)
}

/// A directory record's length for a name of `n` bytes: 33, the name,
/// padded to even.
fn record_length(n: usize) -> usize {
    let length = 33 + n;
    length + (length & 1)
}

fn both16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&value.to_be_bytes());
}

fn both32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&value.to_be_bytes());
}

/// A date in a directory record: 7 bytes, or zeros for none.
fn record_date(time: Option<u64>) -> [u8; 7] {
    let Some(time) = time else { return [0; 7] };
    let (year, month, day, hour, minute, second) = civil(time);
    [(year - 1900).min(255) as u8, month as u8, day as u8, hour as u8, minute as u8, second as u8, 0]
}

/// A date in a volume descriptor: 17 bytes, digits; "not given" is all
/// zero digits and a zero.
fn volume_date(time: Option<u64>) -> [u8; 17] {
    let mut out = [b'0'; 17];
    out[16] = 0;
    if let Some(time) = time {
        let (year, month, day, hour, minute, second) = civil(time);
        let text = format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}00");
        out[..16].copy_from_slice(text.as_bytes());
    }
    out
}

/// Seconds since 1970 as (year, month, day, hour, minute, second), UTC.
fn civil(time: u64) -> (u64, u64, u64, u64, u64, u64) {
    let days = time / 86_400;
    let rest = time % 86_400;
    // Howard Hinnant's days-to-civil.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as u64, m as u64, d as u64, rest / 3600, rest % 3600 / 60, rest % 60)
}

fn record(out: &mut Vec<u8>, name: &[u8], at: u64, size: u64, directory: bool, time: Option<u64>) {
    let length = record_length(name.len());
    out.push(length as u8);
    out.push(0); // no extended attributes
    both32(out, at as u32);
    both32(out, size as u32);
    out.extend_from_slice(&record_date(time));
    out.push(if directory { 2 } else { 0 });
    out.push(0); // not interleaved
    out.push(0);
    both16(out, 1); // volume sequence number
    out.push(name.len() as u8);
    out.extend_from_slice(name);
    if out.len() % 2 == 1 {
        out.push(0);
    }
}

/// The blocks of directory `index`, with every address less `base`.
fn directory_blocks(layout: &Layout, index: usize, base: u64, partition: bool, time: Option<u64>) -> Vec<u8> {
    let dir = &layout.dirs[index];
    let at = |d: &Dir| if partition { d.at_partition } else { d.at };
    let mut out = Vec::with_capacity(dir.blocks as usize * BLOCK);
    let mut block = Vec::with_capacity(BLOCK);
    record(&mut block, &[0], at(dir), dir.blocks * BLOCK as u64, true, time);
    let parent = &layout.dirs[dir.parent];
    record(&mut block, &[1], at(parent), parent.blocks * BLOCK as u64, true, time);
    for (name, entry) in &dir.entries {
        let mut one = Vec::new();
        match *entry {
            Entry::File(n) => {
                let file = &layout.files[n];
                record(&mut one, name.as_bytes(), file.at - base, file.bytes.len() as u64, false, time);
            }
            Entry::Dir(n) => {
                let child = &layout.dirs[n];
                record(&mut one, name.as_bytes(), at(child), child.blocks * BLOCK as u64, true, time);
            }
        }
        // A record never crosses a block's end.
        if block.len() + one.len() > BLOCK {
            block.resize(BLOCK, 0);
            out.extend_from_slice(&block);
            block.clear();
        }
        block.extend_from_slice(&one);
    }
    block.resize(BLOCK, 0);
    out.extend_from_slice(&block);
    out
}

/// A path table, little-endian (`big` false) or big-endian.
fn path_table(layout: &Layout, partition: bool, big: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for dir in &layout.dirs {
        let name: &[u8] = if dir.name.is_empty() { &[0] } else { dir.name.as_bytes() };
        out.push(name.len() as u8);
        out.push(0);
        let at = (if partition { dir.at_partition } else { dir.at }) as u32;
        let parent = (dir.parent + 1) as u16;
        if big {
            out.extend_from_slice(&at.to_be_bytes());
            out.extend_from_slice(&parent.to_be_bytes());
        } else {
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&parent.to_le_bytes());
        }
        out.extend_from_slice(name);
        if name.len() % 2 == 1 {
            out.push(0);
        }
    }
    out
}

fn blocks_for(bytes: usize) -> u64 {
    (bytes.div_ceil(BLOCK)).max(1) as u64
}

fn pad_text(out: &mut Vec<u8>, text: &str, length: usize) {
    let bytes = text.as_bytes();
    let n = bytes.len().min(length);
    out.extend_from_slice(&bytes[..n]);
    out.resize(out.len() + length - n, b' ');
}

/// The primary volume descriptor.
fn primary(volume: &str, blocks: u64, root: &[u8], table_size: usize, l_table: u64, m_table: u64, time: Option<u64>) -> Vec<u8> {
    let mut out = Vec::with_capacity(BLOCK);
    out.push(1);
    out.extend_from_slice(b"CD001");
    out.push(1);
    out.push(0);
    pad_text(&mut out, "", 32); // system
    pad_text(&mut out, volume, 32);
    out.extend_from_slice(&[0; 8]);
    both32(&mut out, blocks as u32);
    out.extend_from_slice(&[0; 32]);
    both16(&mut out, 1); // volume set size
    both16(&mut out, 1); // sequence number
    both16(&mut out, BLOCK as u16);
    both32(&mut out, table_size as u32);
    out.extend_from_slice(&(l_table as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(m_table as u32).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(root);
    pad_text(&mut out, "", 128); // volume set
    pad_text(&mut out, "", 128); // publisher
    pad_text(&mut out, "", 128); // data preparer
    pad_text(&mut out, "THETAAJ MKISO", 128); // application
    pad_text(&mut out, "", 37 * 3); // copyright, abstract, bibliographic files
    for _ in 0..4 {
        // created, modified, expires (none), effective
        out.extend_from_slice(&volume_date(time));
    }
    out.push(1); // file structure version
    out.resize(BLOCK, 0);
    out
}

fn terminator() -> Vec<u8> {
    let mut out = vec![255];
    out.extend_from_slice(b"CD001");
    out.push(1);
    out.resize(BLOCK, 0);
    out
}

fn boot_record(catalog: u64) -> Vec<u8> {
    let mut out = vec![0];
    out.extend_from_slice(b"CD001");
    out.push(1);
    let mut system = b"EL TORITO SPECIFICATION".to_vec();
    system.resize(32, 0);
    out.extend_from_slice(&system);
    out.extend_from_slice(&[0; 32]);
    out.extend_from_slice(&(catalog as u32).to_le_bytes());
    out.resize(BLOCK, 0);
    out
}

/// El Torito's catalog: the validation entry, the BIOS entry (default),
/// and a UEFI section if there is an EFI image. (at, 512-byte sectors).
fn catalog(bios: Option<(u64, u16)>, efi: Option<(u64, u16)>) -> Vec<u8> {
    let mut out = Vec::with_capacity(BLOCK);
    let mut validation = [0u8; 32];
    validation[0] = 1; // header
    validation[1] = 0; // x86
    validation[30] = 0x55;
    validation[31] = 0xAA;
    // The words sum to zero.
    let sum = validation.chunks(2).fold(0u16, |sum, w| sum.wrapping_add(u16::from_le_bytes([w[0], w[1]])));
    let check = 0u16.wrapping_sub(sum);
    validation[28..30].copy_from_slice(&check.to_le_bytes());
    out.extend_from_slice(&validation);
    let entry = |out: &mut Vec<u8>, bootable: bool, at: u64, sectors: u16| {
        let mut e = [0u8; 32];
        e[0] = if bootable { 0x88 } else { 0 };
        e[1] = 0; // no emulation
        e[2..4].copy_from_slice(&0u16.to_le_bytes()); // load segment: 0x7C0
        e[4] = 0;
        e[6..8].copy_from_slice(&sectors.to_le_bytes());
        e[8..12].copy_from_slice(&(at as u32).to_le_bytes());
        out.extend_from_slice(&e);
    };
    match bios {
        Some((at, sectors)) => entry(&mut out, true, at, sectors),
        None => entry(&mut out, false, 0, 0),
    }
    if let Some((at, sectors)) = efi {
        let mut header = [0u8; 32];
        header[0] = 0x91; // the last section
        header[1] = 0xEF; // UEFI
        header[2..4].copy_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&header);
        entry(&mut out, true, at, sectors);
    }
    out.resize(BLOCK, 0);
    out
}

fn chs(sector: u64) -> [u8; 3] {
    let cylinder = sector / (HEADS * SECTORS_PER_TRACK);
    if cylinder > 1023 {
        return [0xFE, 0xFF, 0xFF];
    }
    let head = (sector / SECTORS_PER_TRACK) % HEADS;
    let s = sector % SECTORS_PER_TRACK + 1;
    [head as u8, (s as u8) | (((cylinder >> 8) as u8) << 6), cylinder as u8]
}

fn partition_entry(active: bool, kind: u8, start: u64, count: u64) -> [u8; 16] {
    let mut e = [0u8; 16];
    e[0] = if active { 0x80 } else { 0 };
    e[1..4].copy_from_slice(&chs(start));
    e[4] = kind;
    e[5..8].copy_from_slice(&chs(start + count - 1));
    e[8..12].copy_from_slice(&(start as u32).to_le_bytes());
    e[12..16].copy_from_slice(&(count as u32).to_le_bytes());
    e
}

fn find_file(layout: &Layout, path: &str) -> Option<usize> {
    let mut dir = 0;
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    for (n, part) in parts.iter().enumerate() {
        let last = n == parts.len() - 1;
        let want = iso_name(part, !last).ok()?;
        match layout.dirs[dir].entries.iter().find(|(name, _)| *name == want)?.1 {
            Entry::File(file) if last => return Some(file),
            Entry::Dir(next) if !last => dir = next,
            _ => return None,
        }
    }
    None
}

/// The image of `root` as `options` say.
pub fn make(root: &Node, options: &Options) -> Result<Vec<u8>, Error> {
    let mut root = root.clone();
    let booting = options.bios.is_some() || options.efi.is_some();
    // The catalog is a file of the tree, as xorriso shows it.
    if booting {
        if let Node::Directory(entries) = &mut root {
            if entries.keys().any(|k| k.eq_ignore_ascii_case("boot.cat")) {
                return Err(Error::SameName(String::from("boot.cat"), String::from("the boot catalog")));
            }
            entries.insert(String::from("BOOT.CAT"), Node::File(vec![0; BLOCK]));
        }
    }
    let mut layout = layout(&root)?;
    let hybrid = options.mbr.is_some();
    if let Some(mbr) = &options.mbr {
        if mbr.len() != SECTOR as usize || mbr[510..512] != [0x55, 0xAA] {
            return Err(Error::BadMbr);
        }
    }
    let mut numbers = Vec::new();
    for (number, kind, bytes) in &options.append {
        if !(2..=4).contains(number) || *kind == 0 || numbers.contains(number) {
            return Err(Error::BadPartition(format!("partition {number}, type {kind:#x}: a number from 2 to 4, once each, and a type")));
        }
        if bytes.is_empty() {
            return Err(Error::BadPartition(format!("partition {number} is empty")));
        }
        numbers.push(*number);
    }
    if !options.append.is_empty() && !hybrid {
        return Err(Error::BadPartition(String::from("partitions are appended to a hybrid image only (an MBR)")));
    }

    // Where everything goes.
    let mut at = DESCRIPTORS;
    let primary_at = at;
    at += 1;
    let boot_record_at = booting.then(|| {
        at += 1;
        at - 1
    });
    let terminator_at = at;
    at += 1;
    let second_at = hybrid.then(|| {
        let second = DESCRIPTORS + PARTITION_OFFSET;
        assert!(at <= second, "the first descriptors fit before the second set");
        at = second + 2; // its primary descriptor and terminator
        second
    });
    let catalog_at = booting.then(|| {
        at += 1;
        at - 1
    });
    let table_size = path_table(&layout, false, false).len();
    let table_blocks = blocks_for(table_size);
    let (l_table, m_table) = (at, at + table_blocks);
    at += 2 * table_blocks;
    for dir in layout.dirs.iter_mut() {
        dir.at = at;
        at += dir.blocks;
    }
    let partition_tables = hybrid.then(|| {
        let tables = (at, at + table_blocks);
        at += 2 * table_blocks;
        tables
    });
    if hybrid {
        for dir in layout.dirs.iter_mut() {
            dir.at_partition = at - PARTITION_OFFSET;
            at += dir.blocks;
        }
    }
    for file in layout.files.iter_mut() {
        file.at = at;
        at += blocks_for(file.bytes.len());
    }
    // A hybrid image ends where partition 1 ends, on 1 MiB.
    let mut blocks = at;
    if hybrid {
        let sectors = blocks * BLOCK as u64 / SECTOR;
        let end = sectors.div_ceil(ALIGN) * ALIGN;
        blocks = end * SECTOR / BLOCK as u64;
    }
    if blocks * BLOCK as u64 > u32::MAX as u64 * BLOCK as u64 {
        return Err(Error::TooBig(String::from("the image")));
    }

    // The boot images: where they are, and how many 512-byte sectors.
    let bios = match &options.bios {
        Some(path) => {
            let file = find_file(&layout, path).ok_or_else(|| Error::NoBootImage(path.clone()))?;
            Some((layout.files[file].at, 4u16))
        }
        None => None,
    };
    let efi = match &options.efi {
        Some(path) => {
            let file = find_file(&layout, path).ok_or_else(|| Error::NoBootImage(path.clone()))?;
            let sectors = (layout.files[file].bytes.len() as u64).div_ceil(SECTOR).min(u16::MAX as u64) as u16;
            Some((layout.files[file].at, sectors))
        }
        None => None,
    };
    if let Some(catalog_at) = catalog_at {
        let file = find_file(&layout, "BOOT.CAT").expect("the catalog was put in the root");
        layout.files[file].bytes = catalog(bios, efi);
        layout.files[file].at = catalog_at;
    }

    // Written.
    let mut image = vec![0u8; (blocks as usize) * BLOCK];
    let put = |image: &mut Vec<u8>, block: u64, bytes: &[u8]| {
        let start = block as usize * BLOCK;
        image[start..start + bytes.len()].copy_from_slice(bytes);
    };
    let root_record = |partition: bool| {
        let mut out = Vec::new();
        let dir = &layout.dirs[0];
        record(&mut out, &[0], if partition { dir.at_partition } else { dir.at }, dir.blocks * BLOCK as u64, true, options.time);
        out
    };
    put(&mut image, primary_at, &primary(&options.volume, blocks, &root_record(false), table_size, l_table, m_table, options.time));
    if let (Some(at), Some(catalog_at)) = (boot_record_at, catalog_at) {
        put(&mut image, at, &boot_record(catalog_at));
    }
    put(&mut image, terminator_at, &terminator());
    put(&mut image, l_table, &path_table(&layout, false, false));
    put(&mut image, m_table, &path_table(&layout, false, true));
    for index in 0..layout.dirs.len() {
        put(&mut image, layout.dirs[index].at, &directory_blocks(&layout, index, 0, false, options.time));
    }
    if let (Some(second), Some((l, m))) = (second_at, partition_tables) {
        let partition_blocks = blocks - PARTITION_OFFSET;
        put(&mut image, second, &primary(&options.volume, partition_blocks, &root_record(true), table_size, l - PARTITION_OFFSET, m - PARTITION_OFFSET, options.time));
        put(&mut image, second + 1, &terminator());
        put(&mut image, l, &path_table(&layout, true, false));
        put(&mut image, m, &path_table(&layout, true, true));
        for index in 0..layout.dirs.len() {
            put(&mut image, layout.dirs[index].at_partition + PARTITION_OFFSET, &directory_blocks(&layout, index, PARTITION_OFFSET, true, options.time));
        }
    }
    for file in &layout.files {
        put(&mut image, file.at, &file.bytes);
    }

    if let Some(mbr) = &options.mbr {
        let mut sector = [0u8; 512];
        sector[..MBR_CODE].copy_from_slice(&mbr[..MBR_CODE]);
        // Where the BIOS image is, in 512-byte sectors (mbr.asm reads it).
        let stage1 = bios.map_or(0, |(at, _)| at * (BLOCK as u64 / SECTOR));
        sector[0x1B0..0x1B8].copy_from_slice(&stage1.to_le_bytes());
        let start = PARTITION_OFFSET * (BLOCK as u64 / SECTOR);
        let end = blocks * BLOCK as u64 / SECTOR;
        let mut table = vec![partition_entry(true, 0x17, start, end - start)];
        let mut next = end;
        let mut appended = Vec::new();
        let mut sorted = options.append.clone();
        sorted.sort_by_key(|(number, _, _)| *number);
        for (number, kind, bytes) in &sorted {
            let first = next.div_ceil(ALIGN) * ALIGN;
            let count = (bytes.len() as u64).div_ceil(SECTOR);
            if first + count > u32::MAX as u64 {
                return Err(Error::TooBig(format!("partition {number}")));
            }
            while table.len() + 1 < *number as usize {
                table.push([0; 16]);
            }
            table.push(partition_entry(false, *kind, first, count));
            appended.push((first, bytes));
            next = first + count;
        }
        for (n, entry) in table.iter().enumerate() {
            sector[0x1BE + 16 * n..0x1BE + 16 * (n + 1)].copy_from_slice(entry);
        }
        sector[510] = 0x55;
        sector[511] = 0xAA;
        // The disk signature: given, or from what is on the disk (the
        // ISO, the MBR as written so far, the appended partitions).
        let signature = match options.disk_id.filter(|&id| id != 0) {
            Some(id) => id,
            None => {
                let mut hash = signature_of(&sector);
                hash ^= signature_of(&image[512..]).rotate_left(7);
                for (_, bytes) in &appended {
                    hash ^= signature_of(bytes).rotate_left(13);
                }
                hash.max(1)
            }
        };
        sector[DISK_SIGNATURE..DISK_SIGNATURE + 4].copy_from_slice(&signature.to_le_bytes());
        image[..512].copy_from_slice(&sector);
        for (first, bytes) in appended {
            let start = (first * SECTOR) as usize;
            if image.len() < start {
                image.resize(start, 0);
            }
            image.extend_from_slice(bytes);
        }
        // The disk ends on a whole sector.
        let whole = image.len().div_ceil(SECTOR as usize) * SECTOR as usize;
        image.resize(whole, 0);
    }
    Ok(image)
}

/// The image written to `out`.
pub fn write(path: &Path, image: &[u8]) -> Result<(), Error> {
    let mut file = fs::File::create(path).map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
    file.write_all(image).map_err(|e| Error::Io(format!("{}: {e}", path.display())))
}

/// Reading an image back as TheTaaJ's BIOS loader does: `path` (ISO
/// names, without `;1`) from the descriptor at block `descriptors`, every
/// address `base` blocks after the start. For the tests, and `mkiso
/// --check`.
pub fn read_file(image: &[u8], descriptors: u64, base: u64, path: &str) -> Option<Vec<u8>> {
    let block = |n: u64| image.get(((n + base) as usize) * BLOCK..((n + base) as usize + 1) * BLOCK);
    let pvd = block(descriptors)?;
    if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
        return None;
    }
    let u32le = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as u64;
    let (mut at, mut size) = (u32le(pvd, 156 + 2), u32le(pvd, 156 + 10));
    let parts: Vec<&str> = path.split('/').collect();
    for (n, part) in parts.iter().enumerate() {
        let mut found = None;
        for b in 0..size.div_ceil(BLOCK as u64) {
            let data = block(at + b)?;
            let mut off = 0;
            while off < BLOCK && data[off] != 0 {
                let length = data[off] as usize;
                let name_len = data[off + 32] as usize;
                let name = std::str::from_utf8(&data[off + 33..off + 33 + name_len]).ok()?;
                let name = name.split(';').next().unwrap_or(name);
                if name == *part {
                    found = Some((u32le(data, off + 2), u32le(data, off + 10), data[off + 25] & 2 != 0));
                }
                off += length;
            }
        }
        let (next_at, next_size, directory) = found?;
        if directory != (n < parts.len() - 1) {
            return None;
        }
        at = next_at;
        size = next_size;
    }
    let start = ((at + base) as usize) * BLOCK;
    image.get(start..start + size as usize).map(<[u8]>::to_vec)
}

/// A number as the command line gives it: decimal, or hex after 0x.
pub fn number(text: &str) -> Option<u64> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// --disk-id's number: 32 bits, and not 0 (0 is "no signature").
pub fn disk_id(text: &str) -> Option<u32> {
    number(text).and_then(|n| u32::try_from(n).ok()).filter(|&n| n != 0)
}

/// A random disk signature, never 0: the system's random bytes, or
/// where there are none, the time and the process mixed.
pub fn random_id() -> u32 {
    use std::io::Read;
    let mut bytes = [0u8; 4];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_ok() && bytes != [0; 4] {
        return u32::from_le_bytes(bytes);
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    signature_of(&[nanos.to_le_bytes().as_slice(), &std::process::id().to_le_bytes()].concat())
}

#[cfg(test)]
mod tests;
