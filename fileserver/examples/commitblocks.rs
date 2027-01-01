//! commitblocks - what one small file's commit writes, block by block
//! (TheTaaJ J115): which kinds of block, how many of each. Counted on
//! the host, on the store `fs` serves from (DiskStore, on fs's cache of
//! 256 blocks), over a disk in memory that keeps every block written.
//! Each kind is told by the magic a block starts with; a block with none
//! is a file's data (or a block of a kind without one).
//!
//!   cargo run --release --example commitblocks
//!
//! Prints, for files of 100 bytes made one at a time (one commit each,
//! as `smallfiles` makes them on TheTaaJ) in a directory that grows to
//! 1000, the mean blocks of each kind a commit writes - at the start,
//! with 100 files, and with 1000.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use fileserver::{DiskStore, Store};
use taajfs::btree::MAGIC_TREE;
use taajfs::cache::Cache;
use taajfs::device::{BlockDevice, DeviceError, MemDevice};
use taajfs::format::*;

/// The volume: 32 MiB, as fsbench64-test's disk.
const BLOCKS: u32 = 8192;
/// fs's cache.
const CACHE_BLOCKS: usize = 256;

/// The disk, keeping the kind of every block written since `take`.
struct Keeping {
    inner: MemDevice,
    written: Rc<RefCell<Vec<(&'static str, u32)>>>,
    flushes: Rc<RefCell<u64>>,
}

fn kind(number: u32, block: &Block) -> &'static str {
    if number == SUPER_A || number == SUPER_B {
        return "superblock";
    }
    let magic = get_u32(block, 0);
    match magic {
        MAGIC => "directory (MAGIC)",
        MAGIC_DIR8 => "directory",
        HASH_MAGIC | HASH_MAGIC8 => "directory's hash",
        MAGIC_INODE8 | MAGIC_STAMPED | MAGIC_TIMED => "inode",
        MAP_MAGIC | MAP_MAGIC8 | MAP_MAGIC9 => "free map",
        RECORD_MAGIC => "commit record",
        MAGIC_ATTRIBUTES => "attributes",
        MAGIC_QUOTAS => "quotas",
        MAGIC_COMPRESSED => "compressed data",
        MAGIC_INDEX => "index",
        MAGIC_NAMES => "name tree",
        MAGIC_TREE => "tree node",
        _ => "data, or no magic",
    }
}

impl BlockDevice for Keeping {
    fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        self.inner.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        self.written.borrow_mut().push((kind(number, buffer), number));
        self.inner.write_block(number, buffer)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        *self.flushes.borrow_mut() += 1;
        self.inner.flush()
    }
}

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|error| panic!("{what}: {error:?}"))
}

fn main() {
    let written = Rc::new(RefCell::new(Vec::new()));
    let flushes = Rc::new(RefCell::new(0u64));
    let mut device = Keeping { inner: MemDevice::new(BLOCKS), written: written.clone(), flushes: flushes.clone() };
    ok(taajfs::volume::format(&mut device, BLOCKS), "format");
    let mut store = ok(DiskStore::mount(Cache::new(device, CACHE_BLOCKS)), "mount");
    ok(store.make_directory("small"), "mkdir small");
    let data = [b'x'; 100];

    // Windows of files measured: the mean of each kind over the window.
    let windows = [(0usize, 20usize), (100, 120), (980, 1000)];
    let mut table: Vec<(String, BTreeMap<&'static str, f64>, f64)> = Vec::new();
    // Runs: the blocks a commit writes, sorted, in stretches of
    // neighbours - each a request to the disk, as the cache writes them
    // back (`Cache::write_back`; J115, m5: a request costs QEMU ~100 us
    // whatever its size).
    let mut runs: Vec<f64> = vec![0.0; windows.len()];
    for n in 0..1000 {
        let window = windows.iter().find(|&&(a, b)| n >= a && n < b);
        written.borrow_mut().clear();
        let before = *flushes.borrow();
        ok(store.write(&format!("small/f{n:04}"), 0, &data), "write");
        let Some(&(a, b)) = window else { continue };
        let label = format!("files {a}-{b} in the directory");
        if table.last().map(|(l, _, _)| l != &label).unwrap_or(true) {
            table.push((label, BTreeMap::new(), 0.0));
        }
        let entry = table.last_mut().expect("just pushed");
        for (kind, _) in written.borrow().iter() {
            *entry.1.entry(kind).or_insert(0.0) += 1.0 / (b - a) as f64;
        }
        let mut numbers: Vec<u32> = written.borrow().iter().map(|&(_, number)| number).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let stretches = numbers.windows(2).filter(|pair| pair[1] != pair[0] + 1).count() + usize::from(!numbers.is_empty());
        let w = windows.iter().position(|&(x, _)| x == a).expect("a window");
        runs[w] += stretches as f64 / (b - a) as f64;
        entry.2 += (*flushes.borrow() - before) as f64 / (b - a) as f64;
    }
    let mut kinds: Vec<&'static str> = table.iter().flat_map(|(_, m, _)| m.keys().copied()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    print!("| Blocks written for one file of 100 B |");
    for (label, _, _) in &table {
        print!(" {label} |");
    }
    println!();
    println!("|---|{}", "---|".repeat(table.len()));
    for kind in &kinds {
        print!("| {kind} |");
        for (_, counts, _) in &table {
            print!(" {:.1} |", counts.get(kind).copied().unwrap_or(0.0));
        }
        println!();
    }
    print!("| **all** |");
    for (_, counts, _) in &table {
        print!(" **{:.1}** |", counts.values().sum::<f64>());
    }
    println!();
    print!("| runs of neighbouring blocks |");
    for r in &runs {
        print!(" {r:.1} |");
    }
    println!();
    print!("| flushes |");
    for (_, _, f) in &table {
        print!(" {f:.1} |");
    }
    println!();
}
