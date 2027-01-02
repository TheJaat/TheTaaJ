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

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;

use alloc::vec::Vec;

use fileserver::unlock as lock;
use fileserver::changes::{Marked, Table};
use fileserver::{DiskStore, LostStore, RamStore};
use protocols::files_unlock as wire;
use taaj::disk::{Disk, DiskError, Region, Window};
use taaj::sealed::TaajCrypto;
use taaj::sync::Mutex;
use taaj::services::{ServiceError, Services};
use taaj::{println, Handle};
use taajfs::format::BLOCK_SIZE;
use taajfs::seal::Sealed;
use taajfs::{BlockDevice, Cache, Error as VolumeError};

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

/// Whether this one answers the tests' CRASH and STALL on its root's
/// channel (`serve::serve_extra`'s `test_requests`): the disk's file
/// service (started with a registry) and the kernel's selftest's (started
/// with nothing past its two channels), which the tests send them to -
/// never /tmp's, the same program started with no registry and its crash
/// record as handle 2, whose channels every session has a way to
/// (k275-chooser-1, the last check).
static TEST_REQUESTS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn test_requests() -> bool {
    TEST_REQUESTS.load(core::sync::atomic::Ordering::Relaxed)
}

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

/// The most blocks the cache may hold: a quarter of fs's memory, from
/// 1 MiB to 1 GiB (j115-9), so that 1000 files of 16 KB fit. full-1222
/// found cargo64's incremental build then no faster than a full one and
/// took it back to a 32nd, up to 16 MiB; j115-11 found why: the cache's
/// map nodes fragmented the heap's first-fit list, and fs walked it on
/// every allocation (12.6 s of fs's CPU in a 13.9 s build). The heap now
/// cuts small blocks from pieces of one size, so the quarter is back.
/// Its arena gets a page only when one is first used; while memory runs
/// low, the serve loop holds it down and gives the pages back
/// (`discard_pages`).
fn cache_blocks() -> usize {
    const MOST: usize = (1 << 30) / BLOCK_SIZE;
    let share = taaj::memory_limit(0) / 4 / BLOCK_SIZE as u64;
    usize::try_from(share).unwrap_or(MOST).clamp(CACHE_LEAST, MOST)
}

/// Whether the machine has room for the cache to grow
/// (`Cache::with_room`, fs-mount-mem-1): not while memory is short - the
/// signal the serve loop gives the cache back on (`CacheKeep`). Past
/// the least it is given (1 MiB), the cache then takes a slot of its own
/// for each new block instead of a new page. Without it, an fs started
/// again under a program that was swapping filled its cache with
/// swapd's first writes - about 400 blocks a MiB - in the few ticks
/// before the serve loop heard memory was short, down to the kernel's
/// reserve; then it waited for memory, swapd waited for it, and memd
/// ended the program (r2-test-1's hole B). Room if there is no signal
/// to look at.
fn room() -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    /// The pressure handle: 0 until first asked; NONE if there is none.
    static PRESSURE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    const NONE: u64 = u64::MAX;
    let mut pressure = PRESSURE.load(Relaxed);
    if pressure == 0 {
        pressure = taaj::memory_pressure().unwrap_or(NONE);
        PRESSURE.store(pressure, Relaxed);
    }
    pressure == NONE || !matches!(taaj::poll(&[pressure]), Ok(Some(_)))
}

/// The least the cache is held to while memory is short, in blocks: as
/// `cache_blocks`'s least, and the serve loop's CACHE_FLOOR.
const CACHE_LEAST: usize = (1 << 20) / BLOCK_SIZE;

/// The cache's hook for blocks it let go (`Cache::with_discard`): their
/// pages given back to the machine (MEMORY_DISCARD), zeros when next
/// touched. Not given back if the kernel refuses: they are only kept,
/// as before.
fn discard_pages(start: *mut u8, length: usize) {
    let _ = taaj::memory_discard(start, length as u64);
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

/// Where fs's table of changes is kept (j115-rest-1): its clients' kept
/// answers go on being told of changes by the next fs, which serves
/// their private roots again from the hold.
const CHANGES: &str = "changes";

/// How many times the table kept in the hold is asked for.
const TAKE_TRIES: usize = 3;

/// The table of changes this fs marks its store's changes in, and its
/// memory object (`fileserver::changes`; the files protocol's CHANGES):
/// with a hold, the one the fs before kept there, or a new one kept
/// there now - and handed out only if the hold says it has it, because a
/// client's private root outlives this process only through the hold,
/// and a table it maps must outlive it too, or nobody would mark changes
/// in it again. Without a hold a private root goes with this process
/// (the client sees its channel closed and keeps nothing more), so a
/// new table is safe. None if no memory could be had.
///
/// One for the whole process, made at the first ask: the store served
/// changes (locked, then unlocked; K109), the table must not - a client
/// given it while one store was served keeps it after.
fn changes_table(hold: Option<&taaj::hold::Hold>) -> Option<(Table, Handle)> {
    static TABLE: Mutex<Option<Option<(Table, Handle)>>> = Mutex::new(None);
    let mut kept = TABLE.lock();
    *kept.get_or_insert_with(|| first_changes_table(hold))
}

fn first_changes_table(hold: Option<&taaj::hold::Hold>) -> Option<(Table, Handle)> {
    let bytes = fileserver::changes::BYTES as u64;
    let map = |memory: Handle| -> Option<*mut u64> {
        if taaj::memory_size(memory).ok()? < bytes {
            return None;
        }
        taaj::memory_map(memory, true).ok().map(|at| at.cast::<u64>())
    };
    if let Some(hold) = hold {
        // A table kept by an fs before: its clients' private roots are
        // kept too, and served again by this one - so it must be this
        // table that is marked, or they would answer from what they kept
        // forever. A new one only once the hold has said, in so many
        // words, that it keeps none (`take_answered`): an answer that did
        // not come (init's queue full, a wait cut short) is asked again,
        // and if none comes, or the table kept cannot be had, this fs
        // ends, to be started again, rather than serve private roots
        // whose kept answers nobody marks.
        let mut none_kept = false;
        for _ in 0..TAKE_TRIES {
            match hold.take_answered(CHANGES) {
                Ok(Some((_, handles))) => {
                    let mut handles = handles.into_iter();
                    let memory = handles.next();
                    for other in handles {
                        let _ = taaj::close(other);
                    }
                    let Some(memory) = memory else { continue };
                    // SAFETY: mapped writable, BYTES at least, kept as long
                    // as this process lives; only tables touch it.
                    if let Some(table) = map(memory).and_then(|at| unsafe { Table::adopt(at) }) {
                        return Some((table, memory));
                    }
                    let _ = taaj::close(memory);
                }
                Ok(None) => {
                    none_kept = true;
                    break;
                }
                Err(_) => {}
            }
        }
        if !none_kept {
            println!("[fs] the table of changes kept in the hold cannot be taken back: ending, to be started again");
            taaj::exit(3);
        }
    }
    let memory = taaj::memory_create(bytes).ok()?;
    // SAFETY: a new object, mapped writable, zeros, BYTES at least, kept
    // as long as this process lives.
    let Some(table) = map(memory).and_then(|at| unsafe { Table::fresh(at, true) }) else {
        let _ = taaj::close(memory);
        return None;
    };
    if let Some(hold) = hold {
        hold.keep(CHANGES, &[], &[memory]);
        // Handed out only if the hold says it has it. (If it has, and did
        // not say so, the next fs takes it back and marks it: no client
        // holds it.)
        if !hold.list_answered(CHANGES).is_ok_and(|names| names.iter().any(|name| name == CHANGES)) {
            println!("[fs] the table of changes could not be kept in the hold: none handed out");
            return None;
        }
    }
    Some((table, memory))
}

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
    drain_hold(hold.channel());
    let (bytes, _) = hold.take(REFUSED)?;
    let word = |at: usize| Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?));
    Some((word(0)?, word(8)?))
}

/// What was found on the disk.
enum Mounted {
    /// A volume, mounted.
    Plain(DiskStore<Cache<DiskDevice>>),
    /// An encrypted system disk opened by users' passwords (K109): locked
    /// until a log-in. Its sectors, and whether it takes discards.
    Locked(DiskDevice, u64, Option<(u32, u32)>),
}

/// Asks for the disk and mounts its volume. `say`: the lines about it
/// printed - not by the looks for a lost disk, one a second.
fn open(say: bool) -> Result<Mounted, NoVolume> {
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
fn mount(disk: Handle, say: bool) -> Result<Mounted, NoVolume> {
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
    // An encrypted system disk (K109): mounted once a log-in unlocks it.
    if taajfs::seal::holds_user_slots(&mut region) {
        return Ok(Mounted::Locked(region, sectors, discards));
    }
    match DiskStore::mount(Cache::new(region, cache_blocks()).with_discard(discard_pages).with_room(CACHE_LEAST, room)) {
        Ok(store) => ready(store, sectors, discards, say).map(Mounted::Plain),
        Err(error @ (VolumeError::Device(_) | VolumeError::Corrupt(_) | VolumeError::Checksum(_))) => {
            Err(NoVolume::Unknown(format!("cannot use the TaajFS volume on the disk ({error})")))
        }
        Err(error) => Err(NoVolume::None(format!("no TaajFS volume on the disk ({error})"))),
    }
}

/// A volume mounted, made ready to serve: if it fits the disk, its clock,
/// its id's source and discards set.
fn ready<D: BlockDevice>(mut store: DiskStore<D>, sectors: u64, discards: Option<(u32, u32)>, say: bool) -> Result<DiskStore<D>, NoVolume> {
    if store.total_blocks() * SECTORS_PER_BLOCK > sectors {
        return Err(NoVolume::None(format!("the volume says it has {} blocks; the disk is smaller", store.total_blocks())));
    }
    // The older superblock slot taken (taajfs-fallback-1): said whatever
    // `say` is, before anything is written - the first commit goes over
    // the slot passed over, and this line is what is left of it.
    if let Some(why) = store.fallen_back() {
        println!("[fs] TAAJFS FELL BACK TO THE OLDER SUPERBLOCK SLOT: {why}");
    }
    // A file's time is the machine's (TaajFS version 6): the real-time
    // clock at boot, and the counter since.
    store.set_clock(taaj::realtime_ns);
    // A volume with no id (volid-1) is given one at its first change,
    // from the kernel's random source - not at mount.
    store.set_volume_id_source(new_volume_id);
    // Blocks freed are told to a disk that takes discards, once no tree
    // a crash could fall back to needs them.
    if let Some((granularity, max)) = discards {
        if say {
            println!("[fs] the disk takes discards: units of {granularity} sectors, up to {max} a request");
        }
        store.set_discard(true);
        // Told while no request comes (j115-commit-2): the serve loop's
        // `discard_step`, not each commit's.
        store.set_discard_later(true);
    }
    Ok(store)
}

/// The encrypted system disk, opened by a log-in, mounted and made ready
/// (the key kept's open mounts with `DiskStore::mount_newest`: no older
/// state without a password).
fn mount_unlocked(sealed: Sealed<DiskDevice, TaajCrypto>, sectors: u64, discards: Option<(u32, u32)>) -> Result<DiskStore<Cache<Sealed<DiskDevice, TaajCrypto>>>, NoVolume> {
    match DiskStore::mount(Cache::new(sealed, cache_blocks()).with_discard(discard_pages).with_room(CACHE_LEAST, room)) {
        Ok(store) => ready(store, sectors, discards, true),
        Err(error) => Err(NoVolume::Unknown(format!("cannot use the TaajFS volume the log-in unlocked ({error})"))),
    }
}

// ---- the disk's key in fs's hold (k109key-1) --------------------------
//
// Once a log-in has unlocked the system disk, its key (the volume id and
// the master key, `taajfs::seal::VolumeKey`) is kept in fs's hold, so
// that fs, started again after a crash or a `service restart`, opens the
// disk with no password asked. init keeps a hold for its service's own
// process (the hold channel it made for it), in keeper's memory, never
// on a disk. The messages are the keeper protocol's (abi::keeper), as
// `taaj::hold::Hold` sends them, but from buffers wiped once used: the
// key is in this process's memory only while it is sent or tried. It is
// never printed.

/// Bytes wiped so that the compiler keeps the writes.
fn wipe(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned, exclusive reference.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// A keeper request for `name` with `data` into `out`: its length.
fn hold_request(out: &mut [u8], op: u8, name: &str, data: &[u8]) -> usize {
    let n = 2 + name.len() + data.len();
    out[0] = op;
    out[1] = name.len() as u8;
    out[2..2 + name.len()].copy_from_slice(name.as_bytes());
    out[2 + name.len()..n].copy_from_slice(data);
    n
}

/// The unlocked disk's key kept in the hold, with the generation the
/// volume is at (k109key-2). True if sent, or owed and sent when init
/// has room. Through `Hold`, in order with its owed keeps and forgets
/// (keeper-leak-1's second review: a raw KEEP went ahead of an owed
/// FORGET of the key, which then let the new key go). `Hold` wipes the
/// copies it makes.
fn keep_key(hold: &taaj::hold::Hold, sealed: &Sealed<DiskDevice, TaajCrypto>) -> bool {
    let mut key = [0u8; taajfs::seal::VolumeKey::SIZE];
    if !lock::key_to_keep(sealed, &mut key) {
        return false;
    }
    let kept = hold.keep_checked(lock::KEPT_KEY, &key, &[]);
    wipe(&mut key);
    if !kept {
        println!("[fs] the disk's key could not be kept: a restart of fs will ask for a log-in");
    }
    kept
}

/// Every message waiting on the hold's channel read and wiped, before a
/// TAKE (k109key-2): the keeper protocol has no request ids, so an
/// answer that came after its wait gave up (or after an fs killed while
/// waiting) would be read as the next TAKE's - the key's bytes as
/// another name's, out of step from then on.
fn drain_hold(hold: Handle) {
    let mut stale = [0u8; 1 + abi::keeper::DATA_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    while let Ok((_, count)) = taaj::receive_until(hold, &mut stale, &mut handles, taaj::ticks()) {
        for &handle in &handles[..count] {
            let _ = taaj::close(handle);
        }
    }
    wipe(&mut stale);
}

/// The disk opened with the key kept in the hold, if one is kept and
/// opens it; else the device back, and a key that is not this disk's
/// forgotten. The reply's bytes are wiped once tried.
fn reopen_kept(hold: &taaj::hold::Hold, device: DiskDevice) -> Result<Sealed<DiskDevice, TaajCrypto>, DiskDevice> {
    // A keep or forget of the key still owed (keeper-leak-1): init's
    // answer would be of before it. Asked for a log-in instead.
    hold.flush_owed();
    if hold.owes(lock::KEPT_KEY) {
        return Err(device);
    }
    drain_hold(hold.channel());
    let mut request = [0u8; 2 + abi::keeper::NAME_MAX];
    let n = hold_request(&mut request, abi::keeper::TAKE, lock::KEPT_KEY, &[]);
    // Waiting for room in init's queue, within the answer's time
    // (keeper-leak-1: init serves the holds in turn).
    let until = taaj::ticks() + taaj::ANSWER_WAIT;
    loop {
        match taaj::send(hold.channel(), &request[..n], &[]) {
            Ok(()) => break,
            Err(taaj::Error::QueueFull) if taaj::ticks() < until && taaj::wait_writable(hold.channel(), Some(until)).unwrap_or(false) => {}
            Err(_) => return Err(device),
        }
    }
    let mut reply = [0u8; 1 + abi::keeper::DATA_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let kept = match taaj::receive_until(hold.channel(), &mut reply, &mut handles, until) {
        Ok((n, count)) => {
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            (n >= 1 && reply[0] == abi::keeper::OK).then_some(n)
        }
        Err(_) => None,
    };
    let Some(n) = kept else {
        wipe(&mut reply);
        return Err(device);
    };
    let opened = lock::reopen(device, TaajCrypto, &reply[1..n]);
    wipe(&mut reply);
    opened.map_err(|(not, device)| {
        println!("[fs] the key kept in fs's hold did not open the disk ({}): asking for a log-in", not.why);
        if not.forget {
            hold.forget(lock::KEPT_KEY);
        }
        device
    })
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[fs] started without a request channel");
        return 1;
    };
    // SIGTERM caught (write-batch-1): init stops this service so - at a
    // switch-off, a reset, `service stop` or `restart` - and writes are
    // answered before their commit now, so the request loop commits what
    // it holds and flushes the disk before it ends, instead of the TERM
    // ending it wherever it is (`serve::STOPPED`). Its waits end for the
    // TERM (`taaj::stop::port_wait`); every other wait goes on as before.
    if !(taaj::stop::catch() && taaj::stop::serve_here()) {
        println!("[fs] SIGTERM cannot be caught here: a stop ends this service at once, and writes held for their commit are lost with it");
    }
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
    TEST_REQUESTS.store(registry.is_some() || taaj::startup_handle(2).is_none(), core::sync::atomic::Ordering::Relaxed);
    // The system disk's lock (K109): files.unlock and files.slots, after
    // the hold among fs's grants. Only fs's own: /tmp's (the same program)
    // is started with no registry, and has none of them.
    let names = LockNames::new(registry.and(taaj::startup_handle(5)), registry.and(taaj::startup_handle(6)));
    // The kernel's clean-pages handle (clean-pager-1), fs's last grant
    // (startup handle 7): big files paged (MAP_PAGED). /tmp's fs and a
    // test's have none, and copy.
    serve::clean_right("fs", registry.and(taaj::startup_handle(7)), registry.is_some());
    // How long mounting took: what a full volume costs at every boot
    // (TheTaaJ J70, the file-system benchmark, measures it).
    let started = taaj::monotonic_ns();
    let hold = taaj::hold::Hold::find();
    let why = match open(true) {
        Ok(Mounted::Plain(store)) => {
            // No encrypted disk: no key to keep for it (k109key-1).
            if let Some(hold) = hold.as_ref() {
                hold.forget(lock::KEPT_KEY);
            }
            let mut plain = Plain(names);
            return serve_disk(store, started, hold.as_ref(), requests, look, &mut plain);
        }
        Ok(Mounted::Locked(region, sectors, discards)) => 'locked: {
            let mut region = region;
            if let Some(hold) = hold.as_ref() {
                hold.keep(SERVED, &[], &[]);
                // Started again after a log-in unlocked the disk (k109key-1):
                // opened with the key kept in the hold, no password asked.
                match reopen_kept(hold, region) {
                    Ok(sealed) => {
                        println!("[fs] the disk opened again with the key kept in fs's hold: no log-in asked (k109key-1)");
                        // The newest state only (taajfs-fallback-1): a key
                        // kept never opens an older one - a newest slot
                        // that does not mount goes to a log-in, whose
                        // password open may take the older slot.
                        match DiskStore::mount_newest(Cache::new(sealed, cache_blocks()).with_discard(discard_pages).with_room(CACHE_LEAST, room)) {
                            Ok(store) => match ready(store, sectors, discards, true) {
                                Ok(store) => return serve_disk(store, started, Some(hold), requests, look, &mut Unlocked::new(names.clone(), Some(hold))),
                                Err(why) => {
                                    hold.forget(lock::KEPT_KEY);
                                    break 'locked why;
                                }
                            },
                            Err((cache, error)) => {
                                println!("[fs] the key kept opens a disk whose newest state cannot be used ({error}): a log-in decides (taajfs-fallback-1)");
                                hold.forget(lock::KEPT_KEY);
                                region = cache.into_device().into_inner();
                            }
                        }
                    }
                    Err(back) => region = back,
                }
            }
            println!("[fs] the disk is encrypted: every request is answered Locked until a log-in unlocks it (K109)");
            let mut unlocking = Unlocking::new(names.clone(), region);
            // Locked: every request refused, the watchdog's ping answered,
            // and files.unlock heard on the same loop. (No suspends held:
            // nothing is written.)
            let code = serve::serve_extra("fs", &mut Marked::new(LostStore::locked(|| false), changes_table(hold.as_ref())), requests, look, None, Some(&mut unlocking), test_requests());
            if code != serve::EXTRA_END {
                return code;
            }
            let Some(sealed) = unlocking.opened.take() else { return 2 };
            // The key kept for the next start of this service (k109key-1).
            if let Some(hold) = hold.as_ref() {
                keep_key(hold, &sealed);
            }
            let started = taaj::monotonic_ns();
            match mount_unlocked(sealed, sectors, discards) {
                Ok(store) => {
                    let mut unlocked = Unlocked::new(unlocking.names.clone(), hold.as_ref());
                    return serve_disk(store, started, hold.as_ref(), requests, look, &mut unlocked);
                }
                Err(why) => {
                    if let Some(hold) = hold.as_ref() {
                        hold.forget(lock::KEPT_KEY);
                    }
                    why
                }
            }
        }
        Err(why) => why,
    };
    // No disk, or something else on it: the key kept, if any, is not for
    // it (k109key-1). One that cannot be read now keeps it.
    if let (Some(hold), NoVolume::None(_)) = (hold.as_ref(), &why) {
        hold.forget(lock::KEPT_KEY);
    }
    let served = hold.as_ref().is_some_and(|hold| {
        drain_hold(hold.channel());
        hold.take(SERVED).is_some()
    });
    let mut plain = Plain(names);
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
            // Real times for /tmp's files (libc-conf-1): utimensat's and
            // every change's, so they order rightly.
            let mut memory = RamStore::new();
            memory.set_clock(taaj::realtime_ns);
            serve::serve_extra("fs", &mut Marked::new(memory, changes_table(hold.as_ref())), requests, look, None, Some(&mut plain), test_requests())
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
            serve::serve_extra("fs", &mut Marked::new(LostStore::new(back), changes_table(hold.as_ref())), requests, look, Some(hold_suspends), Some(&mut plain), test_requests())
        }
    }
}

/// A volume served: its files, and the lock's names by `extra`.
fn serve_disk<D: BlockDevice>(
    mut store: DiskStore<Cache<D>>,
    started: u64,
    hold: Option<&taaj::hold::Hold>,
    requests: Handle,
    look: Option<Handle>,
    extra: &mut dyn serve::Extra<Marked<DiskStore<Cache<D>>>>,
) -> i64 {
    let took = taaj::monotonic_ns() - started;
    if let Some(hold) = hold {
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
    // Each suspend held until what is held is committed and the disk
    // flushed (fs-suspend-1). No power.watch (an older system, a test
    // without power): served as before.
    let last = hold.and_then(last_rest);
    if let Some((until, _)) = last.filter(|&(until, _)| taaj::ticks() < until) {
        REST_UNTIL.store(until, core::sync::atomic::Ordering::Relaxed);
        store.rest_while(resting);
        println!("[fs] the disk refused a write: files are only read for {} s, then a write is tried again", (until - taaj::ticks()).div_ceil(100));
    }
    // Every change marked for clients' kept answers (j115-rest-1).
    let mut store = Marked::new(store, changes_table(hold));
    let code = serve::serve_extra("fs", &mut store, requests, look, Some(hold_suspends), Some(extra), test_requests());
    if code == serve::CANNOT_WRITE && taaj::disk::driver_stopped() {
        // The driver died under the write (killed, crashed): init starts
        // another, and the next service writes as soon as it answers. A
        // rest would only refuse writes that would work - kill64-test's
        // killcheck gave up after 20 tries, with rests of 10, 20 and 40 s.
        println!("[fs] the disk's driver stopped: the next one is not left to rest");
    } else if code == serve::CANNOT_WRITE {
        if let Some(hold) = hold {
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
    code
}

// ---- the system disk's lock (K109, idl/files_unlock.idl) ------------

/// files.unlock and files.slots, as fs was given them.
#[derive(Clone)]
struct LockNames {
    unlock: Option<Handle>,
    /// Both, as the serve loop reads them (`serve::Extra::channels`).
    list: Vec<Handle>,
}

/// Which name a request came on.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Unlock,
    Slots,
}

impl LockNames {
    fn new(unlock: Option<Handle>, slots: Option<Handle>) -> LockNames {
        LockNames { unlock, list: unlock.into_iter().chain(slots).collect() }
    }

    fn on(&self, index: usize) -> On {
        if self.list.get(index).copied() == self.unlock { On::Unlock } else { On::Slots }
    }
}

/// A request's answer: its status and data, on its answer channel, which
/// is then closed - as are any other handles it brought.
fn answer(handles: &[Handle], status: u8, data: &[u8]) {
    let mut out = [0u8; 64];
    if let (Some(&to), Some(n)) = (handles.first(), wire::Answer { status, data }.encode(&mut out)) {
        let _ = taaj::send(to, &out[..n], &[]);
    }
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// The requests every state answers alike: Version and State. True if
/// it was one of them.
fn common(request: &Option<wire::Request>, handles: &[Handle], state: u8) -> bool {
    match request {
        Some(wire::Request::Version(_)) => answer(handles, lock::OK, &wire::VERSION.to_le_bytes()),
        Some(wire::Request::State(_)) => answer(handles, lock::OK, &[state]),
        None => answer(handles, lock::BAD, &[]),
        _ => return false,
    }
    true
}

/// A disk with no lock: plain, in memory, or not there.
struct Plain(LockNames);

impl<S> serve::Extra<S> for Plain {
    fn channels(&self) -> &[Handle] {
        &self.0.list
    }

    fn served(&mut self, _: &mut S, _: usize, message: &[u8], handles: &[Handle]) -> bool {
        let request = wire::Request::decode(message);
        if !common(&request, handles, lock::STATE_PLAIN) {
            answer(handles, lock::PLAIN, &[]);
        }
        false
    }
}

/// What an unlock leaves: the disk opened, or why not and the device
/// back; and how long it took, in ms (logged: how near the watchdog's
/// 4 s a run on the loop would have come).
type Opened = (Result<Sealed<DiskDevice, TaajCrypto>, (u8, Option<&'static str>, DiskDevice)>, u64);

/// One unlock's place, shared with the thread that runs it.
enum Run {
    /// Not taken yet: the device, the name and the password.
    Asked(DiskDevice, String, Vec<u8>),
    /// Done.
    Done(Opened),
    Taken,
}

/// The longest queue of log-ins waiting for a run (one is normal: two
/// terminals at once at most).
const WAITING_MAX: usize = 4;

/// The disk locked: Unlock on files.unlock opens it - once.
///
/// Argon2id at 64 MiB and 3 passes runs on a thread of its own: on this
/// loop it would leave the watchdog's ping unanswered for as long as it
/// takes - under emulation (TCG, every AArch64 run) near the 4 s fs is
/// given before it is stopped and started again, locked, and the log-in
/// would see only "could not be unlocked". The loop answers every
/// request meanwhile (Locked), and hears the thread's end on a channel of
/// its own, the last of `channels`.
struct Unlocking {
    names: LockNames,
    /// The names' channels, then `done`'s receiving end.
    channels: Vec<Handle>,
    /// Where a run's thread says it is done (None: no channel - each
    /// unlock runs on the loop, as it would without threads).
    done: Option<(Handle, Handle)>,
    /// The disk, while no log-in has opened it and no run has it.
    device: Option<DiskDevice>,
    /// The run under way: its thread, its place, and the reply channels
    /// of the log-in that asked.
    running: Option<(taaj::thread::JoinHandle, Arc<Mutex<Run>>, Vec<Handle>)>,
    /// Log-ins that asked during a run: their reply channels, names and
    /// passwords (wiped once used).
    waiting: VecDeque<(Vec<Handle>, String, Vec<u8>)>,
    /// It, opened: what the next loop serves.
    opened: Option<Sealed<DiskDevice, TaajCrypto>>,
}

impl Unlocking {
    fn new(names: LockNames, device: DiskDevice) -> Unlocking {
        let done = taaj::channel_create().ok();
        let channels = names.list.iter().copied().chain(done.map(|(_, receiving)| receiving)).collect();
        Unlocking { names, channels, done, device: Some(device), running: None, waiting: VecDeque::new(), opened: None }
    }

    /// Starts the unlock a log-in asked for, or puts it in the queue
    /// behind the run under way. True if the disk is open now (an
    /// unlock run on the loop).
    fn ask(&mut self, reply: Vec<Handle>, name: String, password: Vec<u8>) -> bool {
        if self.running.is_some() {
            if self.waiting.len() < WAITING_MAX {
                self.waiting.push_back((reply, name, password));
            } else {
                let mut password = password;
                password.fill(0);
                answer(&reply, lock::LOCKED, &[]);
            }
            return false;
        }
        let Some(device) = self.device.take() else {
            let mut password = password;
            password.fill(0);
            answer(&reply, lock::DAMAGED, &[]);
            return false;
        };
        let place = Arc::new(Mutex::new(Run::Asked(device, name, password)));
        if let Some((sending, _)) = self.done {
            let theirs = place.clone();
            // 256 KiB: block buffers of 4 KiB beside Argon2id's own (its
            // 64 MiB is on the heap); reserved, paid for only as touched.
            let thread = taaj::thread::spawn_with(256 * 1024, move || {
                let run = core::mem::replace(&mut *theirs.lock(), Run::Taken);
                if let Run::Asked(device, name, password) = run {
                    let opened = unlock_with(device, &name, password);
                    *theirs.lock() = Run::Done(opened);
                }
                let _ = taaj::send(sending, &[1], &[]);
            });
            if let Ok(thread) = thread {
                self.running = Some((thread, place, reply));
                return false;
            }
        }
        // No thread (or no channel to hear it): on the loop. The work
        // given to a spawn that failed is dropped, but the device is in
        // the place, not in it.
        let run = core::mem::replace(&mut *place.lock(), Run::Taken);
        let Run::Asked(device, name, password) = run else { return false };
        let opened = unlock_with(device, &name, password);
        self.finish(reply, opened)
    }

    /// A run's end: its log-in answered, and the next one waiting
    /// started. True if the disk is open.
    fn finish(&mut self, reply: Vec<Handle>, (opened, ms): Opened) -> bool {
        match opened {
            Ok(sealed) => {
                println!("[fs] a log-in unlocked the disk (in {ms} ms, the loop answering meanwhile)");
                self.opened = Some(sealed);
                answer(&reply, lock::OK, &[]);
                // Those waiting: the disk is open - REFUSED, which the
                // log-in takes as "unlocked meanwhile", and goes on to
                // the user list's own check.
                for (reply, _, mut password) in self.waiting.drain(..) {
                    password.fill(0);
                    answer(&reply, lock::REFUSED, &[]);
                }
                true
            }
            Err((status, why, device)) => {
                self.device = Some(device);
                if let Some(why) = why {
                    println!("[fs] the disk's user slots: {why}");
                }
                println!("[fs] a log-in did not unlock the disk: {} (in {ms} ms)", lock::describe(status));
                answer(&reply, status, &[]);
                match self.waiting.pop_front() {
                    Some((reply, name, password)) => self.ask(reply, name, password),
                    None => false,
                }
            }
        }
    }
}

/// One Argon2id run, whatever the name (64 MiB of this service's
/// memory, for the time it takes), then the password wiped. The name is
/// not logged. If the 64 MiB cannot be had then, the answer is MEMORY
/// (k109-repair-1): the log-in says to try again, and nothing opens.
fn unlock_with(device: DiskDevice, name: &str, mut password: Vec<u8>) -> Opened {
    let started = taaj::monotonic_ns();
    let opened = lock::unlock(device, TaajCrypto, name, &password, taaj::sealed::derive);
    password.fill(0);
    (opened, (taaj::monotonic_ns() - started) / 1_000_000)
}

impl Drop for Unlocking {
    fn drop(&mut self) {
        if let Some((sending, receiving)) = self.done {
            let _ = taaj::close(sending);
            let _ = taaj::close(receiving);
        }
    }
}

impl<S> serve::Extra<S> for Unlocking {
    fn channels(&self) -> &[Handle] {
        &self.channels
    }

    fn served(&mut self, _: &mut S, index: usize, message: &[u8], handles: &[Handle]) -> bool {
        // The run's thread, done.
        if index == self.names.list.len() {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            let Some((thread, place, reply)) = self.running.take() else { return false };
            thread.join();
            let run = core::mem::replace(&mut *place.lock(), Run::Taken);
            return match run {
                Run::Done(opened) => self.finish(reply, opened),
                // Never: the thread leaves Done before it says so.
                _ => {
                    answer(&reply, lock::DAMAGED, &[]);
                    false
                }
            };
        }
        let request = wire::Request::decode(message);
        if common(&request, handles, lock::STATE_LOCKED) {
            return false;
        }
        let Some(wire::Request::Unlock(unlock)) = request.filter(|_| self.names.on(index) == On::Unlock) else {
            // A slot is changed only once the disk is open; Unlock only
            // on files.unlock.
            let status = if matches!(request, Some(wire::Request::Unlock(_))) { lock::REFUSED } else { lock::LOCKED };
            answer(handles, status, &[]);
            return false;
        };
        self.ask(handles.to_vec(), String::from(unlock.name), unlock.password.to_vec())
    }
}

/// The disk unlocked: its slots kept on files.slots.
struct Unlocked {
    names: LockNames,
    /// The hold's channel, and the generation of the key last kept there
    /// (k109key-2): kept again after each commit that moved it, so that
    /// an image of the disk copied before that commit and written back
    /// is refused at fs's next start. A KEEP is one message, no answer,
    /// 59 bytes; a commit is at least two writes and a flush of the disk.
    hold: Option<(taaj::hold::Hold, u64)>,
}

impl Unlocked {
    fn new(names: LockNames, hold: Option<&taaj::hold::Hold>) -> Unlocked {
        // The key was kept at the open: its generation is the volume's.
        // The same hold, found again (its owed keeps and forgets are the
        // process's, not each `Hold`'s).
        Unlocked { names, hold: hold.and_then(|_| taaj::hold::Hold::find()).map(|hold| (hold, 0)) }
    }
}

impl serve::Extra<Marked<DiskStore<Cache<Sealed<DiskDevice, TaajCrypto>>>>> for Unlocked {
    fn channels(&self) -> &[Handle] {
        &self.names.list
    }

    fn between(&mut self, store: &mut Marked<DiskStore<Cache<Sealed<DiskDevice, TaajCrypto>>>>) {
        let Some((hold, kept)) = self.hold.as_mut() else { return };
        // (The cache's device behind its lock, J78: held for these two
        // looks only.)
        let device = store.inner().device().device();
        let sealed = &*device;
        let now = sealed.generation();
        if now > *kept && keep_key(hold, sealed) {
            *kept = now;
        }
    }

    fn served(&mut self, store: &mut Marked<DiskStore<Cache<Sealed<DiskDevice, TaajCrypto>>>>, index: usize, message: &[u8], handles: &[Handle]) -> bool {
        // A user slot added or taken changes no path's answer (the
        // volume's key is the same, k109); one that failed is marked
        // below.
        // (The store itself taken only for a slot's change: taking it
        // spoils the window's intent log, fs-meta-1.)
        let marked = store;
        let request = wire::Request::decode(message);
        if common(&request, handles, lock::STATE_UNLOCKED) {
            return false;
        }
        let on_slots = self.names.on(index) == On::Slots;
        let status = match request {
            Some(wire::Request::SlotAdd(add)) if on_slots => {
                let mut salt = [0u8; 16];
                taajfs::seal::Crypto::random(&mut TaajCrypto, &mut salt);
                lock::add_slot(marked.inner_mut(), add.name, add.password, salt, taaj::sealed::derive)
            }
            Some(wire::Request::SlotRemove(remove)) if on_slots => lock::remove_slot(marked.inner_mut(), remove.name),
            // Unlock (unlocked already), or a slot asked for on files.unlock.
            _ => lock::REFUSED,
        };
        if status != lock::OK && status != lock::REFUSED {
            // A slot not changed may have failed in its commit, and the
            // changes held with it lost (j115-rest-1).
            marked.changed_all();
            println!("[fs] a user slot was not changed: {}", lock::describe(status));
        }
        answer(handles, status, &[]);
        false
    }
}
