//! fscpu - TaajFS's own work on TheTaaJ's CPU, with no file service
//! (J115, j115-6): committime's FS=1 (fileserver/examples) as a program
//! here. The store `fs` serves from (DiskStore, a cache of 256 blocks)
//! over a disk in memory, each file made as `fs` makes it for open
//! (O_CREAT), write, close: the changes held, OPEN's stat, the empty
//! write that makes the file, the stat answered; then the WRITE and the
//! commit. No request, no channel, no disk: what this takes beside the
//! host's committime is what the machine itself costs for the same code.
//!
//!   fscpu [FILES] [cold] [cache=BLOCKS] [blocks=BLOCKS]
//!
//! 1000 files if not said, a cache of 256 blocks (fs's least) over a
//! volume of 8192 (more for many files); `cache=` and `blocks=` as fs
//! has them on a machine ("[fs] ready: ... a cache of N blocks").
//!
//! With `cold`, 4 MiB are read and written before each file, not timed:
//! the CPU's caches and TLB as `fs` finds them, the client having run
//! between two requests.
//!
//! Each size twice: the store called as above, then the OPEN as `fs`
//! answers it - the request decoded and served by `Nodes::open`, the
//! node closed after the commit - to tell the table's part from the
//! store's.
//!
//! Says, for files of 0 B, 100 B and 4 KiB, the median and 90th
//! percentile in microseconds of the last 100 files: OPEN, then WRITE
//! and the commit.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use fileserver::nodes::{Nodes, ROOT};
use fileserver::protocol::{open, Request, APPEND, MESSAGE_MAX, OPEN};
use fileserver::{DiskStore, Store};
use taaj::println;
use taajfs::cache::Cache;
use taajfs::device::MemDevice;

taaj::program!(main);

/// fs's least cache.
const CACHE_BLOCKS: usize = 256;

/// The number after `key=` among the arguments.
fn given(arguments: &[alloc::string::String], key: &str) -> Option<usize> {
    arguments.iter().find_map(|word| word.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// The median and 90th percentile of `times` (nanoseconds), in tenths of
/// a microsecond.
fn spread(times: &mut [u64]) -> (u64, u64) {
    times.sort_unstable();
    (times[times.len() / 2] / 100, times[times.len() * 9 / 10] / 100)
}

fn tenths(value: u64) -> alloc::string::String {
    format!("{}.{}", value / 10, value % 10)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let files = arguments.first().and_then(|n| n.parse::<usize>().ok()).unwrap_or(1000).max(100);
    let mut sweep = if arguments.iter().any(|word| word == "cold") { vec![0u8; 4 << 20] } else { Vec::new() };
    let blocks = given(&arguments, "blocks").map_or(8192u32.max(files as u32 * 4), |blocks| blocks as u32);
    let cache = given(&arguments, "cache").unwrap_or(CACHE_BLOCKS);
    let cold = if sweep.is_empty() { "" } else { ", the caches swept before each" };
    println!("fscpu: {files} files, each as fs makes it{cold}, a cache of {cache} blocks over {blocks}; the last 100, us median / p90");
    for (size, through_nodes) in [(0usize, false), (0, true), (100, false), (100, true), (4096, false), (4096, true)] {
        let mut device = MemDevice::new(blocks);
        if taajfs::volume::format(&mut device, blocks).is_err() {
            println!("fscpu: cannot format");
            return 1;
        }
        let Ok(mut store) = DiskStore::mount(Cache::new(device, cache)) else {
            println!("fscpu: cannot mount");
            return 1;
        };
        if store.make_directory("small").is_err() {
            println!("fscpu: cannot make small");
            return 1;
        }
        let mut nodes = Nodes::new(&mut store);
        let (mut message, mut reply) = ([0u8; MESSAGE_MAX], [0u8; MESSAGE_MAX]);
        let data = vec![b'x'; size];
        let (mut opens, mut writes) = (Vec::with_capacity(files), Vec::with_capacity(files));
        for n in 0..files {
            let name = format!("small/f{n:05}");
            for byte in sweep.iter_mut().step_by(64) {
                *byte = byte.wrapping_add(1);
            }
            let start = taaj::monotonic_ns();
            store.hold();
            let (made, node) = if through_nodes {
                let flags = open::READ | open::WRITE | open::CREATE;
                let Some(length) = Request::new(OPEN, &name, flags).encode(&mut message) else {
                    println!("fscpu: the request does not fit");
                    return 1;
                };
                let (_, node) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
                (node.is_some(), node)
            } else {
                let fresh = store.stat(&name).is_err();
                (fresh && store.write(&name, APPEND, &[]).is_ok() && store.stat(&name).is_ok(), None)
            };
            let opened = taaj::monotonic_ns();
            let written = size == 0 || store.write(&name, 0, &data).is_ok();
            let committed = store.commit_held().is_ok();
            let done = taaj::monotonic_ns();
            if let Some(node) = node {
                nodes.close(&mut store, node);
            }
            if !(made && written && committed) {
                println!("fscpu: file {n} of {size} B failed");
                return 1;
            }
            opens.push(opened - start);
            writes.push(done - opened);
        }
        // The mean of all, as fs's own times are (a sum over a count).
        let open_mean = opens.iter().sum::<u64>() / files as u64 / 100;
        let write_mean = writes.iter().sum::<u64>() / files as u64 / 100;
        let (open_median, open_p90) = spread(&mut opens[files - 100..]);
        let (write_median, write_p90) = spread(&mut writes[files - 100..]);
        println!(
            "fscpu: {size} B{}: OPEN {} / {} (mean of all {}), WRITE and the commit {} / {} (mean of all {})",
            if through_nodes { ", through Nodes" } else { "" },
            tenths(open_median),
            tenths(open_p90),
            tenths(open_mean),
            tenths(write_median),
            tenths(write_p90),
            tenths(write_mean)
        );
    }
    0
}
