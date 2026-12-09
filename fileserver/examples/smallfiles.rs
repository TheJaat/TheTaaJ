//! smallfiles - J115's workload on the host: what TaajFS's own code
//! costs for small files, with no disk and no messages under it. The
//! same steps as fsbench's `small SIZE COUNT` on TheTaaJ, sent to the
//! store the way `fs` sends them:
//!   made:      OPEN with CREATE and TRUNCATE (a WRITE of nothing at the
//!              end, which makes the file), then WRITE at 0 (C's write)
//!   looked up: STAT, in a mixed order (`Store::stat_all`, what STAT
//!              asks the store: the inode read too)
//!   read:      READ, 64 KiB at a time, to the end
//!   removed:   REMOVE
//! on the store `fs` serves from (DiskStore over a cache of 256 blocks),
//! over a disk in memory that counts blocks and flushes. The times are
//! the file system's work alone: put beside Linux's ext4 on the same
//! host (`tools/smallfiles/smallfiles.c`), and beside fsbench's times on
//! TheTaaJ, they say how much of TheTaaJ's time is TaajFS's code, and how
//! much the messages and the disk.
//!
//!   cargo run --release --example smallfiles [SIZE COUNT]
//!
//! With no arguments: sizes 0, 100 and one block (4 KiB) of bytes, 1000
//! and 10000 files.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use fileserver::protocol::APPEND;
use fileserver::{DiskStore, Store};
use taajfs::cache::Cache;
use taajfs::device::{BlockDevice, DeviceError, MemDevice};
use taajfs::format::{Block, BLOCK_SIZE};

/// The volume: 256 MiB, as smallfiles-test's disk.
const BLOCKS: u32 = 65536;
/// fs's smallest cache (on a machine of 512 MiB it has about 3300
/// blocks: smallfiles-2). The smallest shows what a miss costs.
const CACHE_BLOCKS: usize = 256;

#[derive(Default)]
struct Counts {
    reads: Cell<u64>,
    writes: Cell<u64>,
    flushes: Cell<u64>,
}

struct Counting {
    inner: MemDevice,
    counts: Rc<Counts>,
}

impl BlockDevice for Counting {
    fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        self.counts.reads.set(self.counts.reads.get() + 1);
        self.inner.read_block(number, buffer)
    }
    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        self.counts.writes.set(self.counts.writes.get() + 1);
        self.inner.write_block(number, buffer)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.counts.flushes.set(self.counts.flushes.get() + 1);
        self.inner.flush()
    }
}

type Disk = DiskStore<Cache<Counting>>;

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|error| panic!("{what}: {error:?}"))
}

/// One step over every file: mean microseconds, blocks written, flushes
/// and blocks read per file.
struct Step {
    us: f64,
    writes: f64,
    flushes: f64,
    reads: f64,
}

fn step(store: &mut Disk, counts: &Counts, count: usize, mut each: impl FnMut(&mut Disk, usize)) -> Step {
    let (w, f, r) = (counts.writes.get(), counts.flushes.get(), counts.reads.get());
    let start = Instant::now();
    for n in 0..count {
        each(store, n);
    }
    let us = start.elapsed().as_secs_f64() * 1e6 / count as f64;
    let per = |a: u64, b: u64| (a - b) as f64 / count as f64;
    Step { us, writes: per(counts.writes.get(), w), flushes: per(counts.flushes.get(), f), reads: per(counts.reads.get(), r) }
}

fn run(size: usize, count: usize) {
    let counts = Rc::new(Counts::default());
    let mut device = Counting { inner: MemDevice::new(BLOCKS), counts: counts.clone() };
    ok(taajfs::volume::format(&mut device, BLOCKS), "format");
    let mut store: Disk = ok(DiskStore::mount(Cache::new(device, CACHE_BLOCKS)), "mount");
    let data = vec![0x5au8; size];
    ok(store.make_directory("d"), "mkdir");
    let name = |n: usize| format!("d/f{n:05}");
    let made = step(&mut store, &counts, count, |s, n| {
        ok(s.write(&name(n), APPEND, &[]), "create");
        if size > 0 {
            ok(s.write(&name(n), 0, &data), "write");
        }
    });
    let looked = step(&mut store, &counts, count, |s, n| {
        ok(s.stat_all(&name(n * 7919 % count), true), "stat");
    });
    let mut buffer = vec![0u8; 64 << 10];
    let read = step(&mut store, &counts, count, |s, n| {
        let mut offset = 0;
        loop {
            let got = ok(s.read(&name(n), offset, &mut buffer), "read");
            if got == 0 {
                break;
            }
            offset += got as u64;
        }
        assert_eq!(offset, size as u64);
    });
    let removed = step(&mut store, &counts, count, |s, n| {
        ok(s.remove(&name(n)), "remove");
    });
    let row = |what: &str, s: &Step| format!("{what} {:.1} us ({:.1} written, {:.1} flushes, {:.1} read)", s.us, s.writes, s.flushes, s.reads);
    println!(
        "smallfiles: small {size} B x {count} (TaajFS on the host, a disk in memory): {}; {}; {}; {}",
        row("made", &made),
        row("looked up", &looked),
        row("read", &read),
        row("removed", &removed)
    );
}

fn main() {
    let arguments: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    if let [size, count] = arguments[..] {
        run(size, count);
        return;
    }
    for count in [1000, 10000] {
        for size in [0, 100, BLOCK_SIZE] {
            run(size, count);
        }
    }
}
