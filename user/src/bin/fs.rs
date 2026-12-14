//! fs - the file service: files on the disk, for whoever holds a
//! channel to it.
//!
//! Startup handles, from init:
//!   1  the request channel (receive only). Every client sends on the
//!      other end; each request carries the end of a channel to reply on.
//!   2  a second request channel, for reading only: the same requests,
//!      but any that would change a file is refused. Which channel a
//!      client holds is its permission - there is nothing to check but
//!      where the request came from.
//!   3  the channel to the registry, on which fs asks for the one
//!      service it uses: "disk", the block driver's request channel
//!
//! With a disk that holds a TaajFS volume, files live there: each
//! request is one copy-on-write commit, on the disk before the reply goes
//! out, and they survive restarts of this service and reboots of the
//! machine. With no disk - or one with no volume on it - files live in
//! this process's memory, and go with it.
//!
//! A disk that cannot say what is on it is not one of those
//! (disk-gone-1): nor is any disk this service has served files from
//! since the machine started, whatever is wrong with it now. Then every
//! request is answered with an error, and the disk tried again once a
//! second (`LostStore`).
//!
//! It never formats a disk: a disk with something else on it is not
//! this service's to erase. Volumes are made with tfstool, on the host.
//!
//! Between TaajFS and the disk sits a block cache (taajfs::Cache): the
//! blocks every request needs again - the directory, the tree above it -
//! are read from the disk once. Writes are held back until the volume
//! flushes (write-back, J78) - before and after each superblock - so a
//! commit is still on the disk before the request is answered.
//!
//! A commit costs the same whether it adds a byte or a megabyte - the
//! new inode, directories and superblock are written either way - so
//! this service makes as few as it can: a WRITE_FROM brings up to 1 MiB
//! in a memory object, one commit; and the messages waiting on an
//! output stream are gathered and added to the file together, one
//! commit for all of them, not one each.
//!
//! All the logic - the protocol, both stores, the mapping onto TaajFS -
//! is in the `fileserver` crate, tested on the host. This program only
//! connects it to channels: requests in, and disk sectors out.
//!
//! Streams (protocol::STREAM_OUT, STREAM_IN): a file as a program's
//! output or input. The request brings one end of a channel, which this
//! service then watches with its request channels: what arrives on it is
//! added to the file, or the file's bytes are sent on it, until it
//! closes. Before any request is answered, every output stream is
//! emptied into its file: a program that waited for another to end, and
//! then reads what it wrote, finds all of it there.
//!
//! Open files (protocol::OPEN, J60): a client may open a file or a
//! directory, and gets a channel of its own to it - this service keeps
//! the other end, and watches it with the rest. Which node each channel
//! stands for, and the paths that follow renames and removals, are the
//! `fileserver` crate's (`Nodes`); here a channel is only matched to its
//! node, and a node let go when its channel closes. The two request
//! channels above are the root, open to change and open to read: every
//! channel speaks the same protocol.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use fileserver::{DiskStore, LostStore, RamStore};
use taaj::disk::{Disk, DiskError, Region, Window};
use taaj::services::{ServiceError, Services};
use taaj::{println, Handle};
use taajfs::format::BLOCK_SIZE;
use taajfs::{Cache, Error as VolumeError};

// The request loop, shared with dev (J65).
#[path = "common/serve.rs"]
mod serve;

taaj::program!(main);

const SECTOR: usize = abi::block::SECTOR;
/// How often a disk that cannot be used is tried again, in ticks: 1 s.
const AGAIN: u64 = 100;
const SECTORS_PER_BLOCK: u64 = (BLOCK_SIZE / SECTOR) as u64;
/// Blocks kept in memory: a thirty-second of what this service may use,
/// at least 1 MiB and at most 16 MiB - grown only as blocks are read.
/// 1 MiB (256 blocks) held a small volume's metadata, but not the inodes
/// of a directory of a thousand files: each STAT in it was a read of the
/// disk, half its time (smallfiles-2, J115). On a 512 MiB machine, 3774
/// blocks (about 15 MiB); on 128 MiB, under a fifth of that.
/// The registry channel fs was started with (its startup handle 2: not
/// the one `taaj::services` looks for), for `hold_suspends`.
static REGISTRY: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// A power.watch channel that holds suspends (fs-suspend-1), if power
/// is there to watch: as `taaj::power_watch` makes one (WATCH, with a
/// channel of its own), through fs's own registry channel; then
/// `power_hold`. Why not, said once - power.watch may come later.
fn hold_suspends() -> Option<Handle> {
    static SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    let not_yet = |why: &str| {
        if !SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
            println!("[fs] power.watch not there yet ({why}): asked again once a second");
        }
        None
    };
    let registry = REGISTRY.load(core::sync::atomic::Ordering::Relaxed);
    if registry == 0 {
        return not_yet("no names to ask");
    }
    let watch = match Services::new(registry).lookup("power.watch") {
        Ok(watch) => watch,
        Err(error) => return not_yet(error.describe()),
    };
    let (ours, theirs) = match taaj::channel_create() {
        Ok(pair) => pair,
        Err(_) => {
            let _ = taaj::close(watch);
            return not_yet("no channel");
        }
    };
    let sent = taaj::send(watch, &[abi::power::WATCH], &[theirs]);
    let _ = taaj::close(watch);
    if sent.is_err() {
        let _ = taaj::close(ours);
        let _ = taaj::close(theirs);
        return not_yet("WATCH could not be sent");
    }
    match taaj::power_hold(ours, "fs") {
        Ok(()) => Some(ours),
        Err(_) => {
            let _ = taaj::close(ours);
            not_yet("HOLD could not be sent")
        }
    }
}

fn cache_blocks() -> usize {
    const LEAST: usize = (1 << 20) / BLOCK_SIZE;
    const MOST: usize = (16 << 20) / BLOCK_SIZE;
    let share = taaj::memory_limit(0) / 32 / BLOCK_SIZE as u64;
    (share as usize).clamp(LEAST, MOST)
}

/// The disk as TaajFS sees it: 4 KiB blocks, each one request to the
/// block driver for eight sectors, through a window of shared memory -
/// or a run of neighbouring blocks, a file's data, as few requests as
/// the window allows (32 blocks each). `taaj::disk::Region` (K12's
/// installer uses it too).
type DiskDevice = Region;

/// A new volume id (volid-1): 16 random bytes - all zeros, which gives
/// none this time, if the kernel had none to give.
fn new_volume_id() -> [u8; 16] {
    let mut id = [0u8; 16];
    if taaj::random(&mut id).is_err() {
        id = [0; 16];
    }
    id
}

/// Why no volume was mounted, in words.
enum NoVolume {
    /// There is none: no disk, nothing in the drive, something else on it.
    None(String),
    /// It could not be found out: the disk, its driver or this machine's
    /// memory failed, or the volume is there and damaged.
    Unknown(String),
}

/// The name under which this service's hold says that a volume was
/// mounted since the machine started (disk-gone-1). init keeps it.
const SERVED: &str = "served";

/// The name under which it says that the disk refused a write: until
/// which tick no other is tried, and for how long that was (u64 LE each).
const REFUSED: &str = "refused";
/// How long a disk that refused a write is left alone, in ticks: 10 s,
/// twice as long each time it goes on refusing, a minute at most. Less
/// than 5 ends in 30 s, after which init would give up on this service.
const REST: u64 = 1000;
const REST_MOST: u64 = 6000;
static REST_UNTIL: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn resting() -> bool {
    taaj::ticks() < REST_UNTIL.load(core::sync::atomic::Ordering::Relaxed)
}

/// The last rest this service took, as its hold says: until when, and
/// how long.
fn last_rest(hold: &taaj::hold::Hold) -> Option<(u64, u64)> {
    let (bytes, _) = hold.take(REFUSED)?;
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    Some((word(0)?, word(8)?))
}

/// Asks for the disk and mounts its volume. `say`: the lines about it
/// printed - not by the looks for a lost disk, one a second.
fn open(say: bool) -> Result<DiskStore<Cache<DiskDevice>>, NoVolume> {
    let registry = REGISTRY.load(core::sync::atomic::Ordering::Relaxed);
    if registry == 0 {
        return Err(NoVolume::None(String::from("no disk service")));
    }
    match Services::new(registry).lookup("disk") {
        Ok(disk) => {
            let mounted = mount(disk, say);
            if mounted.is_err() {
                // (Mounted, the volume's device holds it.)
                let _ = taaj::close(disk);
            }
            mounted
        }
        Err(ServiceError::NotFound) => Err(NoVolume::None(String::from("no disk service"))),
        Err(error) => Err(NoVolume::Unknown(format!("cannot ask for the disk: {}", error.describe()))),
    }
}

/// The volume on the disk, if there is one this service can use.
fn mount(disk: Handle, say: bool) -> Result<DiskStore<Cache<DiskDevice>>, NoVolume> {
    let disk = Disk::new(disk);
    let sectors = match disk.info() {
        Ok((sectors, false)) => sectors,
        Ok((_, true)) => return Err(NoVolume::None(String::from("the disk is read-only"))),
        // Nothing in the drive, or no driver: init closes the channel of
        // one it has given up on, as for a controller with no disk.
        Err(error @ (DiskError::Refused(abi::block::NO_MEDIUM) | DiskError::Unreachable(taaj::Error::PeerClosed))) => {
            return Err(NoVolume::None(format!("no disk ({})", error.describe())));
        }
        Err(error) => return Err(NoVolume::Unknown(format!("cannot ask the disk ({})", error.describe()))),
    };
    // The volume: in a TaajFS partition if the disk has a partition
    // table that lists one - an MBR's, or a GPT's (K11) - else the whole
    // disk (taajfs::partition).
    let mut sector0 = [0u8; abi::block::SECTOR];
    if let Err(error) = disk.read(0, &mut sector0) {
        return Err(NoVolume::Unknown(format!("cannot read the disk ({})", error.describe())));
    }
    let mut unread = None;
    let found = taajfs::partition::find_volume(sectors, &mut |lba, out| match disk.read(lba, out) {
        Ok(()) => true,
        Err(error) => {
            unread = Some(error);
            false
        }
    });
    let (start, sectors) = match (found, unread) {
        (Some((first, count)), _) => {
            if say {
                println!("[fs] TaajFS partition: sectors {first} to {}", first + count - 1);
            }
            (first, count)
        }
        // A partition table that could not be read may list one.
        (None, Some(error)) => return Err(NoVolume::Unknown(format!("cannot read the disk's partitions ({})", error.describe()))),
        (None, None) => (0, sectors),
    };
    let window = match Window::new(abi::block::SECTORS_MAX) {
        Ok(window) => window,
        Err(error) => {
            return Err(NoVolume::Unknown(format!("no memory to share with the disk driver ({error:?})")));
        }
    };
    // Whether the disk takes discards (J117): asked once, here.
    let mut region = Region::new(disk, window, start, sectors);
    let discards = region.discard_info();
    match DiskStore::mount(Cache::new(region, cache_blocks())) {
        Ok(mut store) if u64::from(store.total_blocks()) * SECTORS_PER_BLOCK <= sectors => {
            // A file's time is the machine's (TaajFS version 6): the
            // real-time clock at boot, and the counter since.
            store.set_clock(taaj::realtime_ns);
            // A volume with no id (volid-1) is given one at its first
            // change, from the kernel's random source - not at mount.
            store.set_volume_id_source(new_volume_id);
            // Blocks freed are told to a disk that takes discards, once
            // no tree a crash could fall back to needs them.
            if let Some((granularity, max)) = discards {
                if say {
                    println!("[fs] the disk takes discards: units of {granularity} sectors, up to {max} a request");
                }
                store.set_discard(true);
            }
            Ok(store)
        }
        Ok(store) => Err(NoVolume::None(format!("the volume says it has {} blocks; the disk is smaller", store.total_blocks()))),
        Err(error @ (VolumeError::Device(_) | VolumeError::Corrupt(_) | VolumeError::Checksum(_))) => {
            Err(NoVolume::Unknown(format!("cannot use the TaajFS volume on the disk ({error})")))
        }
        Err(error) => Err(NoVolume::None(format!("no TaajFS volume on the disk ({error})"))),
    }
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[fs] started without a request channel");
        return 1;
    };
    let look = taaj::startup_handle(1);
    // The disk driver is asked for by name, on the channel to the
    // registry - if there is one: a test may start this with none, and
    // /tmp's is started with none. (Its third handle is then its record
    // of the requests it died serving, K148: a page of memory, not a
    // channel.)
    let registry = taaj::startup_handle(2).filter(|&handle| taaj::memory_size(handle).is_err());
    if let Some(registry) = registry {
        REGISTRY.store(registry, core::sync::atomic::Ordering::Relaxed);
    }
    // How long mounting took: what a full volume costs at every boot
    // (TheTaaJ J70, the file-system benchmark, measures it).
    let started = taaj::monotonic_ns();
    let hold = taaj::hold::Hold::find();
    let why = match open(true) {
        Ok(mut store) => {
            let took = taaj::monotonic_ns() - started;
            if let Some(hold) = hold.as_ref() {
                hold.keep(SERVED, &[], &[]);
            }
            println!(
                "[fs] ready: TaajFS on the disk, {} of {} blocks free; a cache of {} blocks; mounted in {}.{:03} ms",
                store.free_blocks(),
                store.total_blocks(),
                cache_blocks(),
                took / 1_000_000,
                took / 1000 % 1000
            );
            // Each suspend held until what is held is committed and the
            // disk flushed (fs-suspend-1). No power.watch (an older
            // system, a test without power): served as before.
            let last = hold.as_ref().and_then(last_rest);
            if let Some((until, _)) = last.filter(|&(until, _)| taaj::ticks() < until) {
                REST_UNTIL.store(until, core::sync::atomic::Ordering::Relaxed);
                store.rest_while(resting);
                println!("[fs] the disk refused a write: files are only read for {} s, then a write is tried again", (until - taaj::ticks()).div_ceil(100));
            }
            let code = serve::serve_with("fs", &mut store, requests, look, Some(hold_suspends));
            if code == serve::CANNOT_WRITE {
                if let Some(hold) = hold.as_ref() {
                    // Soon after the last rest: it has not recovered.
                    let now = taaj::ticks();
                    let long = match last {
                        Some((until, long)) if now < until + long => (2 * long).min(REST_MOST),
                        _ => REST,
                    };
                    let bytes = [(now + long).to_le_bytes(), long.to_le_bytes()].concat();
                    hold.keep(REFUSED, &bytes, &[]);
                }
            }
            return code;
        }
        Err(why) => why,
    };
    let served = hold.as_ref().is_some_and(|hold| hold.take(SERVED).is_some());
    match why {
        NoVolume::None(why) if !served => {
            if registry.is_some() {
                println!("[fs] {why}: files in memory only");
            }
            println!(
                "[fs] ready: files in memory, up to {} of {} KiB each, {} MiB in all",
                fileserver::ram::FILES_MAX,
                fileserver::ram::FILE_MAX / 1024,
                fileserver::ram::BYTES_MAX >> 20
            );
            serve::serve("fs", &mut RamStore::new(), requests, look)
        }
        // Not knowing is not the same as there being no disk: to go on
        // with files in memory would hide every file there is, and say
        // of new ones that they are kept.
        NoVolume::None(why) | NoVolume::Unknown(why) => {
            println!("[fs] {why}: every request is answered with an error until the disk can be used again");
            let mut next = taaj::ticks() + AGAIN;
            let back = move || {
                if taaj::ticks() < next {
                    return false;
                }
                let found = open(false).is_ok();
                next = taaj::ticks() + AGAIN;
                found
            };
            // (With power: a suspend is not kept waiting for an answer.)
            serve::serve_with("fs", &mut LostStore::new(back), requests, look, Some(hold_suspends))
        }
    }
}
