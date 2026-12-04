//! blocks - the file-system benchmark's exact half (TheTaaJ J70): how
//! many blocks each kind of request writes to the disk, and reads, and
//! how many flushes it asks for. Counted on the host, on the same store
//! `fs` serves from (DiskStore, on a cache of 256 blocks as fs's), over
//! a disk in memory that counts. What each request costs the disk does
//! not depend on the CPU, so it needs no boot: these numbers are the
//! same everywhere, and they are what TaajFS version 7 (J71-J75) is to
//! bring down.
//!
//!   cargo run --release --example blocks
//!
//! Prints a table for the journal.

use std::cell::Cell;
use std::rc::Rc;

use fileserver::protocol::APPEND;
use fileserver::{DiskStore, Store};
use taajfs::cache::Cache;
use taajfs::device::{BlockDevice, DeviceError, MemDevice};
use taajfs::format::Block;

/// The volume: 32 MiB, as fsbench64-test's disk.
const BLOCKS: u32 = 8192;
/// fs's cache.
const CACHE_BLOCKS: usize = 256;

#[derive(Default)]
struct Counts {
    reads: Cell<u64>,
    writes: Cell<u64>,
    flushes: Cell<u64>,
}

/// The disk, counting what reaches it.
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

fn snapshot(counts: &Counts) -> (u64, u64, u64) {
    (counts.writes.get(), counts.flushes.get(), counts.reads.get())
}

/// Runs `request` `times` times (given the round), and prints the mean
/// blocks written, flushes and blocks read per request.
fn measure(store: &mut Disk, counts: &Counts, what: &str, times: usize, mut request: impl FnMut(&mut Disk, usize)) {
    let (w0, f0, r0) = snapshot(counts);
    for round in 0..times {
        request(store, round);
    }
    let (w1, f1, r1) = snapshot(counts);
    let per = |n: u64| n as f64 / times as f64;
    println!("| {what} | {:.1} | {:.1} | {:.1} |", per(w1 - w0), per(f1 - f0), per(r1 - r0));
}

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    result.unwrap_or_else(|error| panic!("{what}: {error:?}"))
}

fn main() {
    let counts = Rc::new(Counts::default());
    let mut device = Counting { inner: MemDevice::new(BLOCKS), counts: counts.clone() };
    ok(taajfs::volume::format(&mut device, BLOCKS), "format");
    let mut store = ok(DiskStore::mount(Cache::new(device, CACHE_BLOCKS)), "mount");
    let kib: Vec<u8> = (0..1024u32).map(|i| i as u8).collect();
    let mib: Vec<u8> = (0..1 << 20).map(|i: u32| (i * 7) as u8).collect();

    println!("| Request | Blocks written | Flushes | Blocks read |");
    println!("|---|---|---|---|");
    ok(store.make_directory("small"), "mkdir small");
    measure(&mut store, &counts, "A new file of 1 KiB (TRUNCATE, then WRITE: what `Files::write` sends)", 200, |s, n| {
        let name = format!("small/f{n:03}");
        let _ = s.truncate(&name, 0);
        ok(s.write(&name, 0, &kib), "write");
    });
    // Group commits (J71): eight programs making a file each at once.
    // Each sends TRUNCATE, waits for its answer, then WRITE, so fs finds
    // the eight TRUNCATEs waiting together, answers them as one group,
    // then the eight WRITEs: two commits for eight files, not sixteen.
    ok(store.make_directory("together"), "mkdir together");
    measure(&mut store, &counts, "A new file of 1 KiB, 8 programs at once (TRUNCATE, then WRITE: each 8 answered as one group), per file", 200, |s, n| {
        if n % 8 == 0 {
            for step in 0..2 {
                s.hold();
                for k in n..n + 8 {
                    let name = format!("together/f{k:03}");
                    if step == 0 {
                        let _ = s.truncate(&name, 0);
                    } else {
                        ok(s.write(&name, 0, &kib), "write");
                    }
                }
                ok(s.commit_held(), "commit");
            }
        }
    });
    measure(&mut store, &counts, "A file of 1 KiB removed, 8 programs at once (one group), per file", 200, |s, n| {
        if n % 8 == 0 {
            s.hold();
            for k in n..n + 8 {
                ok(s.remove(&format!("together/f{k:03}")), "remove");
            }
            ok(s.commit_held(), "commit");
        }
    });
    measure(&mut store, &counts, "1 KiB written over the start of a file of 1 KiB", 200, |s, n| {
        ok(s.write(&format!("small/f{n:03}"), 0, &kib[..512]), "overwrite");
    });
    measure(&mut store, &counts, "1 KiB appended to a growing file", 200, |s, _| {
        ok(s.write("log", APPEND, &kib), "append");
    });
    measure(&mut store, &counts, "A file of 1 KiB removed", 200, |s, n| {
        ok(s.remove(&format!("small/f{n:03}")), "remove");
    });
    measure(&mut store, &counts, "1 MiB written to a new file, in one request (WRITE_FROM)", 8, |s, n| {
        ok(s.write(&format!("big{n}"), 0, &mib), "big write");
    });
    measure(&mut store, &counts, "A file of 1 MiB read, 64 KiB a request", 8, |s, n| {
        let mut buffer = vec![0u8; 64 << 10];
        for piece in 0..16 {
            ok(s.read(&format!("big{n}"), piece * (64 << 10), &mut buffer), "big read");
        }
    });
    ok(store.make_directory("many"), "mkdir many");
    measure(&mut store, &counts, "An empty file made in a directory, up to 2000 names (as `open` with O_CREAT: a WRITE of nothing)", 2000, |s, n| {
        ok(s.write(&format!("many/n{n:04}"), APPEND, &[]), "create");
    });
    measure(&mut store, &counts, "A name looked up in that directory of 2000 (STAT)", 2000, |s, n| {
        ok(s.stat(&format!("many/n{:04}", (n * 7919) % 2000)), "stat");
    });
    measure(&mut store, &counts, "A file renamed in it", 200, |s, n| {
        ok(s.rename(&format!("many/n{n:04}"), &format!("many/r{n:04}")), "rename");
    });
    measure(&mut store, &counts, "A directory made", 50, |s, n| {
        ok(s.make_directory(&format!("d{n:02}")), "mkdir");
    });

    // Mounting: what is read to mount a volume this full, then one
    // filled with files of 1 MiB until it has no room.
    let mount = |store: Disk, what: &str| -> Disk {
        let device = store.into_device().into_device();
        let counts = device.counts.clone();
        let before = snapshot(&counts);
        let store = ok(DiskStore::mount(Cache::new(device, CACHE_BLOCKS)), "mount");
        let after = snapshot(&counts);
        println!("| {what} | {} | {} | {} |", after.0 - before.0, after.1 - before.1, after.2 - before.2);
        store
    };
    let what = format!("Mounting this volume ({} of {BLOCKS} blocks free)", store.free_blocks());
    let mut store = mount(store, &what);
    let mut filled = 0;
    while store.write(&format!("fill{filled:03}"), 0, &mib).is_ok() {
        filled += 1;
    }
    let free = store.free_blocks();
    mount(store, &format!("Mounting it full ({filled} more files of 1 MiB; {free} blocks free)"));
}
