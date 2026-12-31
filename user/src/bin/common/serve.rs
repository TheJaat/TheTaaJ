//! The file protocol's server side, as a program runs it: requests on
//! channels in, answers out, and the streams and open files a client
//! asks for (J60) - for any store. `fs` serves the disk or memory with
//! it, `dev` its devices (J65). (Not a program: cargo builds the files
//! directly in src/bin, and each of the two includes this.)
//!
//! The protocol itself, each request's answer, is the `fileserver`
//! crate's, tested on the host; here it is only connected to channels.

use alloc::string::String;
use alloc::vec::Vec;

use fileserver::live::Live;
use fileserver::mapcache::{ceilings, MapCache, MAP_HEADROOM};
use fileserver::locks::{Locks, Outcome};
use fileserver::nodes::{NodeId, ROOT, ROOT_READ_ONLY};
use fileserver::pagerhold::KeptPager;
use fileserver::protocol::{self, Request, Status, MESSAGE_MAX};
use fileserver::watch::{Change, Sent, WatchChannels, Watcher, Watchers, What};
use fileserver::writeback::Commit;
use fileserver::{Access, Nodes, Opened, Store, Stream};
use taaj::{println, Error, Handle};

/// The most bytes a READ_INTO or WRITE_FROM moves by copies, with no
/// mapping (K281, small-power-1): one MEMORY_READ or MEMORY_WRITE's
/// worth. A larger one maps the client's object, as before - its one
/// unmap is small beside a transfer that size.
const COPY_MAX: usize = abi::MEMORY_COPY_MAX as usize;

/// A client's memory object, lent with a READ_INTO or a WRITE_FROM
/// (K281, small-power-1): reached by copies - MEMORY_WRITE or
/// MEMORY_READ through a buffer of this service's - for a transfer of up
/// to COPY_MAX bytes, mapped whole for a larger one. Before, every
/// request mapped the whole object, however little it moved, and the
/// unmap flushed each of its pages from the TLB: memrw-1 measured that
/// on a disk write (a 128 KiB window unmapped for 4.8 KB, 9.6 us, six
/// times the copy). memrw-2 named this, fs's, as the largest of the
/// remaining cases: every file read and write through a window comes
/// here.
struct Lent {
    memory: Handle,
    size: usize,
    buffer: Vec<u8>,
    /// A WRITE_FROM's mapping, while its bytes are being written; taken
    /// away when this is dropped.
    mapped: Option<*mut u8>,
}

/// `Lent`'s buffer, kept from one request to the next (fs-bulk-1): a
/// 64 KiB write no longer takes 64 KiB from the heap, zeroes it and
/// gives it back each time - on TheTaaJ fresh pages, each a fault.
static SPARE: taaj::sync::Mutex<Vec<u8>> = taaj::sync::Mutex::new(Vec::new());

impl Lent {
    /// The object `memory`, or None if its size cannot be had.
    fn new(memory: Handle) -> Option<Lent> {
        let size = usize::try_from(taaj::memory_size(memory).ok()?).ok()?;
        let buffer = core::mem::take(&mut *SPARE.lock());
        Some(Lent { memory, size, buffer, mapped: None })
    }

    /// The buffer, `length` bytes of it: grown with zeroes if it is
    /// shorter (to that length exactly, so a kept one stays within
    /// COPY_MAX), not zeroed again here - a write's bytes fill all of it
    /// (`bytes`); a read zeroes it first (`read_into`).
    fn buffer(&mut self, length: usize) -> &mut [u8] {
        if self.buffer.len() < length {
            self.buffer.reserve_exact(length - self.buffer.len());
            self.buffer.resize(length, 0);
        }
        &mut self.buffer[..length]
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        // Kept for the next request; a larger one than COPY_MAX (no
        // request uses more) let go.
        if self.buffer.capacity() <= COPY_MAX {
            *SPARE.lock() = core::mem::take(&mut self.buffer);
        }
        if let Some(base) = self.mapped.take() {
            let _ = taaj::memory_unmap(base);
        }
    }
}

impl fileserver::IntoMemory for Lent {
    fn size(&self) -> usize {
        self.size
    }

    fn read_into(&mut self, store: &mut impl Store, name: &str, offset: u64, start: usize, end: usize) -> Result<usize, Status> {
        let length = end.checked_sub(start).filter(|_| end <= self.size).ok_or(Status::BadRequest)?;
        if length > COPY_MAX {
            // Plain memory only (paged-hang-fix-1): a paged object -
            // anyone may make one and never answer its faults - would
            // stop this service, and every client of it, at the first
            // byte written. Refused, never touched: BadRequest.
            let base = match taaj::memory_map_plain(self.memory, true) {
                Ok(base) => base,
                Err(error) => {
                    println!("[fs] a READ_INTO's {} bytes could not be mapped: {error:?}", self.size);
                    return Err(not_written(error));
                }
            };
            // SAFETY: the mapping is `size` bytes long, writable, and
            // ours until it is unmapped below; nothing else in this
            // program touches it; `start..end` is within it (checked).
            let into = unsafe { core::slice::from_raw_parts_mut(base, self.size) };
            let read = store.read(name, offset, &mut into[start..end]);
            let _ = taaj::memory_unmap(base);
            return read;
        }
        // Zeroed: the buffer last held another request's bytes - perhaps
        // another client's - and no store need fill what it skips.
        let into = self.buffer(length);
        into.fill(0);
        let n = store.read(name, offset, into)?.min(length);
        // Nothing read (the end of the file, or a window of nothing at
        // the object's end): nothing to copy - MEMORY_WRITE takes no
        // empty copy (InvalidArgument), which fscheck's read at the
        // window's very edge showed.
        if n == 0 {
            return Ok(0);
        }
        // A client's object the call does not take (a paged one) is
        // refused, never mapped (paged-hang-fix-1: its pager could stop
        // this service); so is one it may not write (lent without
        // WRITE) - the file's bytes never reach it.
        taaj::memory_write_or_map(self.memory, start as u64, &self.buffer[..n]).map_err(|error| {
            println!("[fs] a READ_INTO's {n} bytes could not be copied: {error:?}");
            not_written(error)
        })?;
        Ok(n)
    }
}

/// Why a READ_INTO's bytes could not reach the client's object: one
/// lent without WRITE (or sealed) is ReadOnly - read-only to the
/// service - anything else, as before, BadRequest.
fn not_written(error: Error) -> Status {
    match error {
        Error::AccessDenied => Status::ReadOnly,
        _ => Status::BadRequest,
    }
}

impl fileserver::FromMemory for Lent {
    fn bytes(&mut self, start: usize, end: usize) -> Option<&[u8]> {
        let length = end.checked_sub(start).filter(|_| end <= self.size)?;
        if length > COPY_MAX {
            let base = match self.mapped {
                Some(base) => base,
                None => {
                    // Nothing a pager gives (RESIDENT, paged-hang-fix-1):
                    // a paged object is refused, not touched.
                    let base = match taaj::memory_map_resident(self.memory) {
                        Ok(base) => base.cast_mut(),
                        Err(error) => {
                            println!("[fs] a WRITE_FROM's {} bytes could not be mapped: {error:?}", self.size);
                            return None;
                        }
                    };
                    self.mapped = Some(base);
                    base
                }
            };
            // SAFETY: the mapping is `size` bytes long and ours until
            // `self` is dropped (after the write); `start..end` is
            // within it (checked); it is only read.
            return Some(unsafe { &core::slice::from_raw_parts(base, self.size)[start..end] });
        }
        // An empty write copies nothing (MEMORY_READ takes no empty copy).
        // A paged object is refused (paged-hang-fix-1), not mapped.
        if length > 0 {
            if let Err(error) = taaj::memory_read_or_map(self.memory, start as u64, self.buffer(length)) {
                println!("[fs] a WRITE_FROM's {length} bytes could not be copied: {error:?}");
                return None;
            }
        }
        Some(&self.buffer[..length])
    }
}

/// A READ_INTO: the file's bytes, into the memory object the client
/// sent (`Lent`). The reply, or None if the message was not a READ_INTO
/// or the object's size cannot be had (then there is no answer worth
/// sending: the client sees its reply channel closed).
fn read_into(store: &mut impl Store, nodes: &Nodes, node: NodeId, message: &[u8], memory: Handle, reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let mut into = Lent::new(memory)?;
    nodes.serve_into(store, node, message, &mut into, reply)
}

/// A WRITE_FROM: the bytes, from the memory object the client sent
/// (`Lent`). The reply, or None if the object's size cannot be had.
fn write_from(store: &mut impl Store, nodes: &mut Nodes, node: NodeId, message: &[u8], memory: Handle, reply: &mut [u8; MESSAGE_MAX]) -> Option<usize> {
    let mut from = Lent::new(memory)?;
    nodes.serve_from(store, node, message, &mut from, reply)
}

/// A stream this service keeps: the channel it travels on, and what it
/// is.
struct Open {
    channel: Handle,
    /// Its number in the port's keys.
    id: u64,
    stream: Stream,
    /// An input stream whose next message found no room in the channel.
    full: bool,
}

/// Most messages taken from or sent on one stream at a time, so that
/// one busy stream does not keep the requests waiting.
const STREAM_TURN: usize = 64;

/// Most requests answered in one group (J71): one commit for all of
/// them, their answers sent after it. A request waits for the others in
/// its group to be served - at most this many - and then for one commit
/// instead of its own.
const GROUP_MAX: usize = 32;
/// The longest a change answered before its commit waits for it, if no
/// request commits it first: a file made by OPEN (smallfiles-3), a plain
/// write (write-batch-1). `fileserver::writeback` says why 50 ms.
const DEFER_TICKS: u64 = fileserver::writeback::WRITE_BACK_TICKS;

/// Blocks freed are told to the disk (DISCARD) once no request has come
/// for this long (j115-commit-2): 50 ms. Until then they wait, so that
/// no request pays for them, and the holes of many commits side by side
/// go together. See `idle_discards`.
const DISCARD_IDLE_TICKS: u64 = 5;
/// The most discard requests one idle step sends (~100 us each under
/// QEMU): a request that comes meanwhile waits at most for these.
const DISCARD_STEP_RUNS: usize = 4;

/// Discards told while idle so far (j115-commit-2): steps, blocks told,
/// and the disk's DISCARD requests and nanoseconds in them - said with
/// the file service's times.
static IDLE_DISCARDS: [core::sync::atomic::AtomicU64; 4] = [const { core::sync::atomic::AtomicU64::new(0) }; 4];
/// How often a shared file whose pages never settled at its last close
/// is tried again while nothing else comes (the fifth review): 20 ticks,
/// 100 to 200 ms. (After every request and pager message too.)
const LINGER_TICKS: u64 = 20;
/// A file that, there when the service starts, keeps a file made by OPEN
/// (smallfiles-3; on by default since block-arena-1) and a plain write
/// (write-batch-1) from being answered before its commit: every change
/// on the disk when it is answered, as before them.
const NO_DEFER_FILE: &str = "etc/fs-no-defer";

/// A file that, there when the service starts, has a REMOVE held however
/// little room is free (fs-meta-1): a test disk's - every one has far
/// less than `REMOVE_HELD_FREE` free - so that a boot makes a held
/// removal again after the service's crash (boot64-test's survive).
/// The room a held removal leaves is what the store commits and tries
/// again for (`disk::roomier`), so nothing is refused for it.
const HOLD_REMOVES_FILE: &str = "etc/fs-hold-removes";
/// After a DROP_CACHE - hibernate's, just before its snapshot - nothing is
/// held for a later commit for this long (write-batch-1): 2 s, every
/// change committed before its answer, so the memory image never has a
/// change held. A machine resumed from it goes on with that image's file
/// service until init stops it, over a disk that boots since moved on; a
/// commit of something it held then would write by a free map that is
/// no longer the disk's.
const WRITE_THROUGH_AFTER_DROP: u64 = 2 * abi::TICKS_PER_SECOND;

/// An answer kept until its group's commit is on the disk.
struct Answer {
    to: Handle,
    bytes: Vec<u8>,
    /// A handle that goes with it: a MAP's object (J79).
    handle: Option<Handle>,
    /// `to` is the open file's own channel, the request having asked to
    /// be answered there (protocol::HERE, j115-13): it stays open after
    /// the answer, for the file's next request. Otherwise `to` is the
    /// answer channel the request brought, closed once answered.
    here: bool,
}

impl Answer {
    /// Sent - with its handle, if it has one - and let go.
    fn send(self) {
        // A client that gave up has closed its end: nothing to do but
        // let go of what would have gone to it.
        let handles: &[Handle] = match &self.handle {
            Some(handle) => core::slice::from_ref(handle),
            None => &[],
        };
        if taaj::send(self.to, &self.bytes, handles).is_err() {
            if let Some(handle) = self.handle {
                let _ = taaj::close(handle);
            }
        }
        if !self.here {
            let _ = taaj::close(self.to);
        }
    }

    /// Answered with `status` instead, and its handle let go.
    fn refuse(self, status: Status) {
        if let Some(handle) = self.handle {
            let _ = taaj::close(handle);
        }
        let _ = taaj::send(self.to, &[status as u8], &[]);
        if !self.here {
            let _ = taaj::close(self.to);
        }
    }
}

/// Each of `handles` closed: a request's that will not be served.
fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// The channels of open files whose clients closed them during a group
/// (j115-13): closed only once the group's answers are sent. An answer
/// in place may still be on its way to one: closed at once, its number
/// could be given to a handle received later in the same group - a new
/// open file's channel, another client's - and the answer would go
/// there.
fn close_after_answers(closing: &mut Vec<Handle>) {
    for channel in closing.drain(..) {
        let _ = taaj::close(channel);
    }
}

/// What serving one ready channel came to.
enum Served {
    /// An answer, to send once the group is committed.
    Answer(Answer),
    /// Nothing to answer: stream bytes taken, an open file closed, a
    /// message that was not a request.
    Nothing,
    /// A STALL request: its answer, then silence for this many ticks.
    Stall(Answer, u64),
    /// The request channel's last sender is gone: the service ends,
    /// once the group is answered.
    End,
    /// Waiting or receiving failed: the service ends with this code.
    Fail(i64),
}

/// A live query a client asked for (J113): the end of its channel the
/// service keeps, the query and what it finds now.
struct Liver {
    channel: Handle,
    live: Live,
    /// Its name in the hold (K146): "live.KEY".
    key: u64,
    /// As a watch's: OVERFLOWED goes first, once there is room.
    overflowed: bool,
}

/// The sealed copies of files this service keeps for MAP (J79), and
/// how much of them it may have.
struct Maps {
    cache: MapCache<Handle>,
    /// How many of the changes noted (`Nodes::changes`) the cache has
    /// been told of.
    seen: usize,
    /// The most memory this service lets its own count reach by making
    /// a copy (`Maps::room_for`).
    ceiling: u64,
    /// The same for a program's image (protocol::MAP_PROGRAM): the
    /// ceiling and PROGRAM_BUDGET more, under the same headroom.
    program_ceiling: u64,
    /// Ready while the machine's memory runs low (K86): then nothing is
    /// kept. None if there is no such handle: nothing is kept then
    /// either, since there would be no knowing.
    pressure: Option<Handle>,
}

impl Maps {
    fn new() -> Maps {
        let (ceiling, program_ceiling) = ceilings(taaj::memory_used(), taaj::memory_limit(0));
        Maps { cache: MapCache::new(), seen: 0, ceiling, program_ceiling, pressure: taaj::memory_pressure().ok() }
    }

    /// Whether copies may be kept now: memory is not running low.
    fn may_keep(&self) -> bool {
        self.pressure.is_some_and(|pressure| matches!(taaj::object_wait_until(&[pressure], taaj::ticks()), Ok(None)))
    }

    /// Memory running low: every copy kept let go - those nobody else
    /// has go back to the machine.
    fn give_back_if_short(&mut self) {
        if !self.cache.is_empty() && !self.may_keep() {
            let_go(self.cache.clear());
        }
    }

    /// Whether a copy of `size` bytes keeps the service within its
    /// ceiling - its memory counted without the `cache` bytes its block
    /// cache keeps (j115-9: that cache grows with use, and gives back
    /// when memory runs low, on its own). A program's image
    /// (`program`) has the higher ceiling.
    fn room_for(&self, size: u64, cache: u64, program: bool) -> bool {
        let ceiling = if program { self.program_ceiling } else { self.ceiling };
        taaj::memory_used().saturating_sub(cache).checked_add(size).is_some_and(|after| after <= ceiling)
    }
}

/// The block cache kept no bigger than the machine can spare (j115-9):
/// it grows with use up to what the store was made with (fs: a quarter
/// of its memory); when memory runs low (K86's signal) it gives back
/// every clean block past CACHE_FLOOR at once, and is held there until
/// memory is no longer short. At once, because memd lets a program that
/// waits for a page wait only GRACE (50 ms) for memory to come back by
/// itself before it ends one - and fs, a service, is never the one
/// ended. The signal is a handle a port cannot wait on, so a thread of
/// this service waits on it and wakes the loop (`watch_pressure`). Held
/// down, the cache is looked at again - each CACHE_LOOK_BATCHES batches
/// of requests, or at a deadline of the loop's wait when idle - and the
/// limit lifted once memory is not short.
struct CacheKeep {
    /// The channel the watching thread wakes the loop on, under
    /// PRESSURE; None without one (no cache, no signal, no thread).
    heard: Option<Handle>,
    /// This service's own pressure handle, to look at.
    pressure: Option<Handle>,
    /// A limit set: memory was short at the last look.
    limited: bool,
    /// Blocks were given back since the limit was set: said, and its
    /// lifting said too. (A cache already at its floor gives nothing,
    /// and says nothing - memory runs short often on a busy machine.)
    told: bool,
    /// Batches served since the last look, while limited.
    batches: u32,
    /// When to look again if no request comes first, while limited.
    look_at: Option<u64>,
}

/// The least the block cache is held to: 1 MiB, the least fs gives it.
const CACHE_FLOOR: u64 = 1 << 20;
const CACHE_LOOK_BATCHES: u32 = 64;
/// Ticks between looks while held down and idle: a second.
const CACHE_LOOK_IDLE: u64 = abi::TICKS_PER_SECOND;
/// Ticks the watching thread rests after each wake it sends, while
/// memory stays short: the signal stays ready until there is room.
const CACHE_WATCH_REST: u64 = abi::TICKS_PER_SECOND / 10;

impl CacheKeep {
    /// Nothing watched, nothing held down.
    fn none() -> CacheKeep {
        CacheKeep { heard: None, pressure: None, limited: false, told: false, batches: 0, look_at: None }
    }

    /// Watching started if the store keeps a cache (the port made).
    fn new(store: &impl Store) -> CacheKeep {
        let pressure = taaj::memory_pressure().ok();
        let heard = if store.cache_bytes() > 0 { pressure.and_then(|_| watch_pressure()) } else { None };
        if let Some(channel) = heard {
            bind(channel, PRESSURE);
        }
        CacheKeep { heard, pressure, limited: false, told: false, batches: 0, look_at: None }
    }

    /// The deadline for the next look while held down, set if there is
    /// none.
    fn arm(&mut self) {
        if self.limited && self.look_at.is_none() {
            self.look_at = Some(taaj::ticks() + CACHE_LOOK_IDLE);
        }
    }

    /// Looks at the signal: short, every clean block past the floor let
    /// go and the cache held there; not short, a limit set before
    /// lifted.
    fn look(&mut self, name: &str, store: &mut impl Store) {
        self.batches = 0;
        self.look_at = None;
        let Some(pressure) = self.pressure else { return };
        let short = matches!(taaj::poll(&[pressure]), Ok(Some(_)));
        if short {
            let held = store.cache_bytes();
            let gone = store.cache_limit(Some(CACHE_FLOOR));
            if gone > 0 {
                println!("[{name}] memory runs low: the block cache gives back {} of its {} KiB", gone / 1024, held / 1024);
                self.told = true;
            }
            self.limited = true;
        } else if self.limited {
            store.cache_limit(None);
            self.limited = false;
            if core::mem::take(&mut self.told) {
                println!("[{name}] memory is no longer short: the block cache may grow again");
            }
        }
    }
}

/// A thread that waits on the memory-pressure signal (a handle of its
/// own) and, each time it is ready, sends a byte on a channel whose
/// other end is returned, to be bound to the port - then rests
/// CACHE_WATCH_REST before waiting again, since the signal stays ready
/// until there is room. It ends when the loop's end is closed. None if
/// it could not be started: the cache then gives back only when a
/// request finds memory short (`CacheKeep::look` on the request path is
/// only while limited - so not at all; said once).
fn watch_pressure() -> Option<Handle> {
    let pressure = taaj::memory_pressure().ok()?;
    let Ok((sending, receiving)) = taaj::channel_create() else {
        let _ = taaj::close(pressure);
        return None;
    };
    let started = taaj::thread::spawn_with(16 * 1024, move || loop {
        if taaj::object_wait(&[pressure]).is_err() {
            return;
        }
        if matches!(taaj::send(sending, &[1], &[]), Err(Error::PeerClosed)) {
            return;
        }
        taaj::sleep(CACHE_WATCH_REST);
    });
    match started {
        // Left to run as long as the service: dropping the handle does
        // not stop it.
        Ok(_) => Some(receiving),
        Err(error) => {
            println!("[fs] no thread to watch memory ({error:?}): the block cache does not give back when it runs low");
            let _ = taaj::close(sending);
            let _ = taaj::close(receiving);
            let _ = taaj::close(pressure);
            None
        }
    }
}

/// The watching thread's wakes taken, and the cache looked at; the
/// channel bound again. The thread gone (its end closed): no more
/// wakes.
fn pressure_heard<S: Store>(service: &mut Service<S>) -> Served {
    let Some(channel) = service.keep.heard else { return Served::Nothing };
    let mut byte = [0u8; 1];
    while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
        if taaj::receive(channel, &mut byte, &mut []).is_err() {
            let _ = taaj::port_unbind(port(), PRESSURE);
            let _ = taaj::close(channel);
            service.keep.heard = None;
            return Served::Nothing;
        }
    }
    service.keep.look(service.name, service.store);
    bind(channel, PRESSURE);
    Served::Nothing
}

impl Maps {

    /// Every copy the changes noted since the last look make stale,
    /// forgotten.
    fn forget_changed(&mut self, nodes: &Nodes) {
        let changes = nodes.changes();
        let stale = self.cache.forget(changes.get(self.seen..).unwrap_or(changes));
        let_go(stale);
        self.seen = changes.len();
    }
}

/// The handles closed: copies the MAP cache no longer keeps.
fn let_go(handles: Vec<Handle>) {
    for handle in handles {
        let _ = taaj::close(handle);
    }
}

/// DROP_CACHE (fs-cache-2) begun, wherever it came from - a channel
/// (`serve_request`) or a ring (`serve_ring_request`): this service's
/// count of memory before it is served (`fileserver::mapcache::Dropping`).
/// None for any other request.
fn drop_cache_begin(message: &[u8]) -> Option<fileserver::mapcache::Dropping> {
    fileserver::mapcache::Dropping::begin(message, taaj::memory_used)
}

/// The request served (`length` bytes of `reply`): a DROP_CACHE the
/// store allowed lets every copy kept for MAP go too - a copy nobody
/// else holds goes back to the machine - and answers what this service
/// gave back in all. The answer's length.
fn drop_cache_finish(dropping: Option<fileserver::mapcache::Dropping>, maps: &mut Maps, reply: &mut [u8], length: usize) -> usize {
    match dropping {
        Some(dropping) => dropping.finish(&mut maps.cache, let_go, taaj::memory_used, reply, length),
        None => length,
    }
}

/// SHM_OPEN, SHM_SIZE and SHM_UNLINK (J59) answered: the reply's
/// length, and the object to give with it. Only on a root channel (an
/// opened file's own is NotPermitted), and only in a service that keeps
/// /shm (`shared`: the file service's).
fn shm(shared: Option<&mut fileserver::shm::Shared>, access: Access, root: bool, message: &[u8], reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<Handle>) {
    use taaj::rights::{DUPLICATE, READ, TRANSFER, WRITE};
    fn refused(reply: &mut [u8; MESSAGE_MAX], status: Status) -> (usize, Option<Handle>) {
        reply[0] = status as u8;
        (1, None)
    }
    let Some(shared) = shared else { return refused(reply, Status::NotSupported) };
    if !root {
        return refused(reply, Status::NotPermitted);
    }
    let Some(request) = Request::decode(message) else { return refused(reply, Status::BadRequest) };
    // A copy of the object to give: one that may be passed on, and
    // copied (dup, fork) - and written only if writing was asked.
    let give = |object: Handle, write: bool| taaj::duplicate(object, READ | DUPLICATE | TRANSFER | if write { WRITE } else { 0 }).ok();
    match request.op {
        protocol::SHM_OPEN => {
            let mode = match request.data.get(..4) {
                Some(bytes) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                None if request.number & protocol::SHM_CREATE != 0 => return refused(reply, Status::BadRequest),
                None => 0,
            };
            let opened = match shared.open(access, request.name, request.number, mode) {
                Ok(opened) => opened,
                Err(status) => return refused(reply, status),
            };
            let handle = match opened.object {
                Some(object) => match give(object, request.number & protocol::SHM_WRITE != 0) {
                    Some(copy) => Some(copy),
                    None => return refused(reply, Status::Busy),
                },
                None => None,
            };
            // A Described, as STAT's: a file of `size` bytes, its mode;
            // as its stamp the object's id, which SHM_SIZE must bring
            // back (the name may be another object's by then); no times
            // (it is in memory, and never changes size); no `file` -
            // libc numbers it by the id (version 3, k264-3).
            reply[0] = Status::Ok as u8;
            reply[1..9].copy_from_slice(&opened.size.to_le_bytes());
            reply[9] = protocol::Kind::File as u8;
            reply[10..18].copy_from_slice(&opened.id.to_le_bytes());
            reply[18..26].fill(0);
            let meta = protocol::FileMeta { mode: opened.mode, ..protocol::FileMeta::default_for(protocol::Kind::File) };
            meta.write(&mut reply[26..1 + protocol::STAT_SIZE_META]);
            reply[1 + protocol::STAT_SIZE_META..1 + protocol::STAT_SIZE].fill(0);
            (1 + protocol::STAT_SIZE, handle)
        }
        protocol::SHM_SIZE => {
            // Which object: the id its SHM_OPEN answered (8 bytes).
            let Some(id) = request.data.try_into().ok().map(u64::from_le_bytes) else {
                return refused(reply, Status::BadRequest);
            };
            // Made by the file service, so counted against its memory -
            // for as long as anyone holds it, removed or not: at most an
            // eighth of the room it has left (as taaj::images keeps),
            // and never into the room MAP keeps for the service's own
            // work (MAP_HEADROOM), within /shm's own total. A program
            // that makes, maps and removes objects again and again then
            // runs out of /shm long before the service runs out of
            // memory (the review of shm-idl-1).
            let make = |size: u64| {
                let room = taaj::memory_limit(0).saturating_sub(taaj::memory_used()).saturating_sub(MAP_HEADROOM);
                if size > room / 8 {
                    return Err(Status::Full);
                }
                taaj::memory_create(size).map_err(|_| Status::Full)
            };
            let object = shared.size(access, request.name, id, request.number, make);
            match object.map(|object| give(object, true)) {
                Ok(Some(copy)) => {
                    reply[0] = Status::Ok as u8;
                    reply[1..9].copy_from_slice(&request.number.to_le_bytes());
                    (9, Some(copy))
                }
                Ok(None) => refused(reply, Status::Busy),
                Err(status) => refused(reply, status),
            }
        }
        _ => match shared.unlink(access, request.name) {
            Ok(object) => {
                if let Some(object) = object {
                    let _ = taaj::close(object);
                }
                reply[0] = Status::Ok as u8;
                (1, None)
            }
            Err(status) => refused(reply, status),
        },
    }
}

/// A MAP (J79): the copy of the bytes asked for - the one kept, if
/// there is one, or one made now, and kept if it may be - its handle
/// for the answer (to map, read-only or copy-on-write, and to pass on),
/// and the reply. Otherwise the reply alone: why not.
#[allow(clippy::too_many_arguments)] // the pagers' hold, for a paged object (k88-restart-1); a file's shared object (j79-shared-1)
fn map(
    store: &mut impl Store,
    nodes: &Nodes,
    maps: &mut Maps,
    pagers: &mut Pagers,
    shared: &mut fileserver::shared::Shared,
    holder: Option<(u64, NodeId)>,
    hold: Option<&taaj::hold::Hold>,
    node: NodeId,
    message: &[u8],
    reply: &mut [u8; MESSAGE_MAX],
) -> (usize, Option<Handle>) {
    fn refused(reply: &mut [u8; MESSAGE_MAX], status: Status) -> (usize, Option<Handle>) {
        reply[0] = status as u8;
        (1, None)
    }
    // The answer: a handle that may read the copy and be passed on - and
    // never write it, nor could any (sealed).
    fn given(object: Handle, file_bytes: u64, reply: &mut [u8; MESSAGE_MAX]) -> (usize, Option<Handle>) {
        match taaj::duplicate(object, taaj::rights::READ | taaj::rights::DUPLICATE | taaj::rights::TRANSFER) {
            Ok(copy) => {
                reply[0] = Status::Ok as u8;
                reply[1..9].copy_from_slice(&file_bytes.to_le_bytes());
                (9, Some(copy))
            }
            Err(_) => refused(reply, Status::Busy),
        }
    }
    // A store that keeps no copies but can hold its files (j29-paged-2:
    // packages) answers MAP_PAGED of a big file only - paged, never a copy.
    let paged_only = !store.shares_maps();
    if paged_only && !store.holds_files() {
        return refused(reply, Status::NotPermitted);
    }
    // What changed in this group before this request, forgotten first.
    maps.forget_changed(nodes);
    let target = match nodes.map_target(store, node, message, reply) {
        Ok(target) => target,
        Err(length) => return (length, None),
    };
    if paged_only && !target.paged {
        return refused(reply, Status::NotPermitted);
    }
    // Shared (j79-shared-1): the file's one object for every mapping.
    if target.share {
        return map_shared(store, nodes, shared, holder, &target, reply);
    }
    // Not NotPermitted, which the client takes as "no MAPs here" for a
    // while (`Files::map`): a big file's MAP_PAGED may still be answered.
    if paged_only && target.key.size <= protocol::PAGED_MIN {
        return refused(reply, Status::BadRequest);
    }
    if target.cache {
        if let Some((object, file_bytes)) = maps.cache.find(&target.key) {
            return given(object, file_bytes, reply);
        }
    }
    let Some(size) = target.key.length.checked_next_multiple_of(taaj::page_size()) else {
        return refused(reply, Status::BadRequest);
    };
    // A big file, a paged object welcome (J29 part 2): one made now,
    // none of it read - each page from the file as it is now, when
    // touched. Kept as a copy is, counted as no bytes. Where the store
    // cannot hold the file's bytes, or no more pagers may be, a copy
    // instead - if one MAP may be one.
    if target.paged && target.key.size > protocol::PAGED_MIN {
        match make_paged(store, pagers, hold, &target.key.path, target.key.offset, target.file_bytes, size) {
            Ok(object) => {
                let answer = given(object, target.file_bytes, reply);
                // Not kept for a paged-only store (packages): its files'
                // changes are new trees, which the cache never hears of -
                // a kept object would hold its old package's version for
                // nobody. Its asker (imaged) keeps what it uses.
                if target.cache && !paged_only && answer.1.is_some() && maps.may_keep() {
                    let_go(maps.cache.insert_paged(target.key, target.file_bytes, object));
                } else {
                    let _ = taaj::close(object);
                }
                return answer;
            }
            // Not NotPermitted, which a client takes as "no MAPs here" for
            // a while (`Files::map`): copies may still be had.
            Err(Status::NotPermitted) if target.key.length > protocol::MAP_MAX || paged_only => return refused(reply, Status::TooBig),
            Err(status) if target.key.length > protocol::MAP_MAX || paged_only => return refused(reply, status),
            Err(_) => {}
        }
    }
    if target.key.length > protocol::MAP_MAX {
        return refused(reply, Status::TooBig);
    }
    // A copy now: within the service's ceiling - room made, if need be,
    // by letting go of every copy kept (those nobody else has go).
    if !maps.room_for(size, store.cache_bytes(), target.program) {
        let_go(maps.cache.clear());
        if !maps.room_for(size, store.cache_bytes(), target.program) {
            return refused(reply, Status::Busy);
        }
    }
    let (object, file_bytes) = match make_copy(store, &target.key.path, target.key.offset, target.file_bytes, size) {
        Ok(made) => made,
        Err(status) => return refused(reply, status),
    };
    let answer = given(object, file_bytes, reply);
    if target.cache && answer.1.is_some() && maps.may_keep() {
        let_go(maps.cache.insert(target.key, file_bytes, object));
    } else {
        let _ = taaj::close(object);
    }
    answer
}

/// A new memory object of `size` bytes holding `want` bytes of the file
/// at `path` from `offset` - fewer if the file ends sooner - and zeros
/// after them, sealed: its handle, and how many bytes are the file's.
/// No one else has had the object, so no one else could have written
/// it before the seal.
fn make_copy(store: &mut impl Store, path: &str, offset: u64, want: u64, size: u64) -> Result<(Handle, u64), Status> {
    let (Ok(length), Ok(want)) = (usize::try_from(size), usize::try_from(want)) else {
        return Err(Status::TooBig);
    };
    if want > length {
        return Err(Status::BadRequest);
    }
    let object = taaj::memory_create(size).map_err(|_| Status::Busy)?;
    let base = match taaj::memory_map(object, true) {
        Ok(base) => base,
        Err(_) => {
            let _ = taaj::close(object);
            return Err(Status::Busy);
        }
    };
    // SAFETY: the mapping is `length` bytes long, writable, and ours
    // until it is unmapped below; nothing else in this program touches
    // it, and no other program has the object.
    let into = unsafe { core::slice::from_raw_parts_mut(base, length) };
    let mut got = 0;
    let read = loop {
        if got == want {
            break Ok(());
        }
        match store.read(path, offset + got as u64, &mut into[got..want]) {
            Ok(0) => break Ok(()),
            Ok(n) => got += n.min(want - got),
            Err(status) => break Err(status),
        }
    };
    // Sealed only once no mapping may write it: ours goes first.
    let sealed = taaj::memory_unmap(base).is_ok() && taaj::memory_seal(object).is_ok();
    match read {
        Ok(()) if sealed => Ok((object, got as u64)),
        failed => {
            let _ = taaj::close(object);
            Err(failed.err().unwrap_or(Status::Busy))
        }
    }
}

/// The paged objects this service made for MAP_PAGED (J29 part 2,
/// J79). Each is a clean paged object (`abi::pager::CLEAN`): sealed from
/// the start, its pages counted against nobody, given back by the kernel
/// when memory is short and asked for again if touched again. Its pages
/// come from the file as it was when the object was made: the store
/// holds that version (`Store::hold_file`) - written, cut, removed or
/// replaced since, the object's pages are still the old bytes, so a
/// program paged from a file keeps running when the file is written
/// over, and the next start gets the new file. The hold goes when the
/// object does: once nobody has a handle or a mapping of it, the kernel
/// closes its end of the pager channel.
///
/// Each is also left in the service's hold (K146, "pager.ID": the
/// object's pager handle - which holds it weakly, PeerClosed once it has
/// gone - with its file's path, the version held and where the object
/// is in it; `KeptPager`). Should the service end, the kernel finds the
/// objects' pager gone, and their touchers wait for a new one
/// (abi::pager::ORPHAN_WAIT_NS). The service started again takes them
/// back (`take_back_pagers`): for each, the file held again if the disk
/// still has that version, and a new pager channel attached
/// (MEMORY_ATTACH) - the programs run on, never knowing. If the file was
/// written over or removed meanwhile, its old version was kept in the
/// last process's memory alone, and is gone: the kernel is told no pager
/// will come, and a program touching a page not read yet gets SIGBUS.
struct Pagers {
    list: Vec<Pager>,
    /// The next pager's number; never 0.
    next: u64,
    /// Where pages are read to before they are given.
    buffer: Vec<u8>,
}

struct Pager {
    id: u64,
    /// Our end of the channel the kernel sends FILLs on.
    channel: Handle,
    /// The object, through a handle that may supply its pages and does
    /// not keep it alive (no READ: `Object::PagerMemory`).
    memory: Handle,
    /// The store's hold of the file as it was (`Store::hold_file`).
    hold: u64,
    /// Where in the file the object starts, and how many of its bytes
    /// are the file's (the rest zeros).
    offset: u64,
    file_bytes: u64,
    /// The pages given once, a bit each: read ahead only into those not
    /// given yet. A page given and taken back by the kernel is asked for
    /// again on its own.
    given: Vec<u64>,
    /// The file's path when the object was made, and the FILLs answered
    /// and the pages read ahead with them: said when it goes (the boot
    /// test counts them, J29 part 2).
    path: String,
    asked: u64,
    ahead: u64,
}

/// The most paged objects at once: each holds a channel, a port binding
/// and a version of a file.
const PAGERS_MAX: usize = 256;
/// Pages read and given at once for a FILL (J29 part 2): the one asked
/// for and those after it never given yet - a program's code is touched
/// mostly in runs, and one read of 64 KiB costs less than sixteen. 32
/// since mem-fast-3, given in one call (SUPPLY_RUN): 128 KiB, Linux's
/// read-ahead window (VM_READAHEAD_PAGES). A 16 MiB file's first mapping
/// read 5.0 us a page with 16 given one by one, 2.6 with 16 in a run,
/// 1.8 with 64 in a run, no page asked for twice.
const READ_AHEAD: u64 = 32;

impl Pagers {
    fn new() -> Pagers {
        Pagers { list: Vec::new(), next: 1, buffer: Vec::new() }
    }
}

/// The kernel's clean-pages handle (clean-pager-1), 0 if this service
/// was granted none: MEMORY_PAGED's CLEAN asks for it. Set once, before
/// serving (`clean_right`); forgotten if the kernel refuses it.
static CLEAN_RIGHT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The clean-pages handle this service was granted, if any
/// (clean-pager-1: fs, mnt and packages, `grant clean-pages none if
/// clean-pages`). Without it no MAP is answered with a paged object: a
/// big file's MAP is a copy, or TooBig past MAP_MAX, as for a store that
/// cannot hold its files. `expected`: this service should have been
/// granted one (the system's fs, mnt, packages) - started without it,
/// it says so once, so that big programs copied whole, or refused
/// TooBig past one MAP, are not a silent change.
// dev and proc, which share this loop, hold none and never call it.
#[allow(dead_code)]
pub fn clean_right(name: &str, handle: Option<Handle>, expected: bool) {
    if expected && handle.is_none() {
        println!("[{name}] started without the clean-pages handle (clean-pager-1): its big files are copied whole, or TooBig past one MAP - never paged");
    }
    CLEAN_RIGHT.store(handle.unwrap_or(0), core::sync::atomic::Ordering::Relaxed);
}

/// A clean paged object of `size` bytes for `file_bytes` bytes of the
/// file at `path` from `offset`, as it is now, and zeros after (MAP_PAGED,
/// J29 part 2): its handle. The store's hold of the file, the pager's
/// channel bound to the port. NotPermitted where the store cannot hold a
/// file, or this service holds no clean-pages right (clean-pager-1);
/// Busy if it cannot be made now.
fn make_paged(store: &mut impl Store, pagers: &mut Pagers, kept: Option<&taaj::hold::Hold>, path: &str, offset: u64, file_bytes: u64, size: u64) -> Result<Handle, Status> {
    let right = CLEAN_RIGHT.load(core::sync::atomic::Ordering::Relaxed);
    if right == 0 {
        return Err(Status::NotPermitted);
    }
    if pagers.list.len() >= PAGERS_MAX {
        return Err(Status::Busy);
    }
    let (hold, _) = store.hold_file(path)?;
    let made = (|| {
        let id = pagers.next;
        let (ask, channel) = taaj::channel_create().map_err(|_| Status::Busy)?;
        let object = taaj::memory_paged_clean(size, ask, id, right);
        // The kernel's end is the object's: gone with it, which tells us.
        let _ = taaj::close(ask);
        let object = match object {
            Ok(object) => object,
            // Not the clean-pages handle after all (clean-pager-1): said
            // once, and never asked again - files are copied from now on.
            Err(Error::AccessDenied) => {
                let _ = taaj::close(channel);
                CLEAN_RIGHT.store(0, core::sync::atomic::Ordering::Relaxed);
                println!("[serve] the kernel refused this service's clean-pages handle: big files are copied, never paged");
                return Err(Status::NotPermitted);
            }
            Err(_) => {
                let _ = taaj::close(channel);
                return Err(Status::Busy);
            }
        };
        // WRITE to supply its pages; no READ, so that it holds the object
        // weakly (`PagerMemory`); DUPLICATE and TRANSFER so that a copy of
        // it can be left in the hold (k88-restart-1) - without them the
        // hold's copy was refused, and nothing was kept.
        let Ok(memory) = taaj::duplicate(object, taaj::rights::WRITE | taaj::rights::DUPLICATE | taaj::rights::TRANSFER) else {
            close_all(&[object, channel]);
            return Err(Status::Busy);
        };
        let pages = size / taaj::page_size();
        let given = alloc::vec![0u64; pages.div_ceil(64) as usize];
        pagers.next += 1;
        // In the hold (k88-restart-1): for the service started again to
        // find the object, and the version it is of.
        if let (Some(kept), Some(version)) = (kept, store.held_version(hold)) {
            let record = KeptPager { version, offset, file_bytes, size, path: String::from(path) };
            if let Some(bytes) = record.to_bytes() {
                kept.keep(&alloc::format!("pager.{id}"), &bytes, &[memory]);
            }
        }
        pagers.list.push(Pager { id, channel, memory, hold, offset, file_bytes, given, path: String::from(path), asked: 0, ahead: 0 });
        bind(channel, PAGER | id);
        Ok(object)
    })();
    if made.is_err() {
        store.release_hold(hold);
    }
    made
}

/// What came on pager `id`'s channel (J29 part 2): each FILL answered
/// with the page, and those after it not given yet; the object gone - its
/// pager let go, and the store's hold of its file.
fn pager_message(name: &str, store: &mut impl Store, pagers: &mut Pagers, kept: Option<&taaj::hold::Hold>, id: u64) {
    let Some(index) = pagers.list.iter().position(|pager| pager.id == id) else { return };
    let channel = pagers.list[index].channel;
    let mut message = [0u8; abi::pager::HEADER];
    let mut gone = false;
    while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
        match taaj::receive(channel, &mut message, &mut []) {
            Ok((n, _)) => match abi::pager::decode(&message[..n]) {
                Some((abi::pager::FILL, key, offset)) if key == id => {
                    if !fill_pages(store, &mut pagers.list[index], &mut pagers.buffer, offset) {
                        gone = true;
                        break;
                    }
                }
                // Nothing else is sent for a clean object.
                _ => {}
            },
            Err(_) => {
                gone = true;
                break;
            }
        }
    }
    if gone {
        let pager = pagers.list.swap_remove(index);
        let _ = taaj::port_unbind(port(), PAGER | id);
        close_all(&[pager.channel, pager.memory]);
        store.release_hold(pager.hold);
        if let Some(kept) = kept {
            kept.forget(&alloc::format!("pager.{id}"));
        }
        let pages = pager.given.len() as u64 * 64;
        let pages = pages.min(pager.file_bytes.div_ceil(taaj::page_size()));
        println!("[{name}] /{}: its paged object let go: {} of its {pages} pages asked for, {} more read ahead", pager.path, pager.asked, pager.ahead);
        if pagers.list.is_empty() {
            pagers.buffer = Vec::new();
        }
    } else {
        bind(channel, PAGER | id);
    }
}

/// What `take_back_pagers` did: objects given a new pager, objects whose
/// file's version is gone (told no pager will come), and objects that
/// had gone meanwhile (their programs ended).
#[derive(Default)]
struct PagersBack {
    attached: u64,
    gone: u64,
    ended: u64,
}

/// The paged objects the last process left in the hold (k88-restart-1,
/// "pager.ID"), taken back: each file held again if the disk still has
/// the version its object was made from (`Store::hold_again`), and a new
/// pager channel attached to the object (MEMORY_ATTACH) - its touchers,
/// waiting since the last process ended, ask again, and are answered
/// from the version held. Otherwise the kernel is told no pager will
/// come (a touch of a page not read yet: SIGBUS). Each attached again is
/// kept anew under its new number. Before the first request is served,
/// so that nothing written since can have made the version go.
fn take_back_pagers(name: &str, store: &mut impl Store, pagers: &mut Pagers, kept: &taaj::hold::Hold) -> PagersBack {
    let names = kept.list("pager.");
    // Every old name let go before a new one is kept: a new number may
    // be an old one's.
    let mut taken = Vec::new();
    for name in names {
        let record = kept.take(&name);
        kept.forget(&name);
        if let Some(record) = record {
            taken.push(record);
        }
    }
    let mut back = PagersBack::default();
    for (bytes, handles) in taken {
        let (Some(record), &[memory]) = (KeptPager::from_bytes(&bytes), &handles[..]) else {
            println!("[{name}] a paged object's record in the hold not taken back: {} bytes, {} handles", bytes.len(), handles.len());
            close_all(&handles);
            back.gone += 1;
            continue;
        };
        let path = record.path.clone();
        let held = if pagers.list.len() < PAGERS_MAX { store.hold_again(&record.path, &record.version) } else { Err(Status::Busy) };
        let attached = match held {
            Ok((hold, _)) => {
                let attached = attach_pager(store, pagers, kept, memory, hold, record);
                if attached.is_err() {
                    store.release_hold(hold);
                }
                attached.map(|()| true)
            }
            // The version gone (written over, removed): no pager will
            // come - not a 20 s wait for each toucher, then the same.
            Err(status) => {
                println!("[{name}] /{path}: its paged object's file is not the version it was made from ({status:?}): no pager for it");
                taaj::memory_attach(memory, None, 0).map(|()| false)
            }
        };
        match attached {
            Ok(true) => back.attached += 1,
            Ok(false) => {
                let _ = taaj::close(memory);
                back.gone += 1;
            }
            // Gone with its programs meanwhile.
            Err(Error::PeerClosed) => {
                let _ = taaj::close(memory);
                back.ended += 1;
            }
            Err(error) => {
                println!("[{name}] /{path}: its paged object not given a new pager: {error:?}");
                let _ = taaj::memory_attach(memory, None, 0);
                let _ = taaj::close(memory);
                back.gone += 1;
            }
        }
    }
    back
}

/// A new pager for the object `memory` is a pager handle to (taken
/// back from the hold, k88-restart-1): a channel made and attached, the
/// pager noted and bound, and kept in the hold anew. Its pages given are
/// not known: read ahead may give a page there already, which the kernel
/// passes over.
fn attach_pager(store: &mut impl Store, pagers: &mut Pagers, kept: &taaj::hold::Hold, memory: Handle, hold: u64, record: KeptPager) -> Result<(), taaj::Error> {
    let id = pagers.next;
    let (ask, channel) = taaj::channel_create()?;
    let attached = taaj::memory_attach(memory, Some(ask), id);
    let _ = taaj::close(ask);
    if let Err(error) = attached {
        let _ = taaj::close(channel);
        return Err(error);
    }
    pagers.next += 1;
    let pages = record.size / taaj::page_size();
    let given = alloc::vec![0u64; pages.div_ceil(64) as usize];
    let KeptPager { offset, file_bytes, path, .. } = record;
    if let Some(version) = store.held_version(hold) {
        let record = KeptPager { version, offset, file_bytes, size: record.size, path: path.clone() };
        if let Some(bytes) = record.to_bytes() {
            kept.keep(&alloc::format!("pager.{id}"), &bytes, &[memory]);
        }
    }
    pagers.list.push(Pager { id, channel, memory, hold, offset, file_bytes, given, path, asked: 0, ahead: 0 });
    bind(channel, PAGER | id);
    Ok(())
}

/// The page at `offset` of `pager`'s object given, and up to READ_AHEAD -
/// 1 after it never given yet, read from the held file in one read.
/// False once the object is gone.
fn fill_pages(store: &mut impl Store, pager: &mut Pager, buffer: &mut Vec<u8>, offset: u64) -> bool {
    let page = taaj::page_size();
    let pages = pager.given.len() as u64 * 64;
    let first = offset / page;
    if offset % page != 0 || first >= pages {
        return true;
    }
    let is_given = |given: &[u64], n: u64| given[(n / 64) as usize] & (1 << (n % 64)) != 0;
    // Asked for a page given already (mem-fast-3): the toucher reached it
    // while its run was being read, and its FILL came before the run.
    // Read again only if it is gone since (dropped clean: the kernel asks
    // for it again then); a kernel that cannot say reads it as before.
    if is_given(&pager.given, first) {
        match taaj::memory_there(pager.memory, offset) {
            Ok(true) => return true,
            Err(Error::PeerClosed) => return false,
            Ok(false) | Err(_) => {}
        }
    }
    let mut count = 1;
    while count < READ_AHEAD && first + count < pages && !is_given(&pager.given, first + count) && (first + count) * page < pager.file_bytes {
        count += 1;
    }
    let length = (count * page) as usize;
    if buffer.len() < length {
        buffer.resize(length, 0);
    }
    let bytes = &mut buffer[..length];
    bytes.fill(0);
    // The file's bytes of these pages; zeros past them.
    let want = pager.file_bytes.saturating_sub(first * page).min(length as u64) as usize;
    let mut got = 0;
    while got < want {
        match store.read_held(pager.hold, pager.offset + first * page + got as u64, &mut bytes[got..want]) {
            Ok(0) => break,
            Ok(n) => got += n.min(want - got),
            Err(_) => {
                // Cannot be read: whoever waits for the page is ended and
                // told, not left waiting (K294).
                return !matches!(taaj::memory_lose(pager.memory, offset), Err(Error::PeerClosed));
            }
        }
    }
    pager.asked += 1;
    // The whole run in one call (mem-fast-3: a call a page was 5 to 7 us,
    // half a first mapping's time); one page at a time as before from a
    // kernel that has no SUPPLY_RUN, or for what a run left.
    match taaj::memory_supply_run(pager.memory, first * page, bytes) {
        // Fewer than the run's pages handled: one refused for want of
        // memory - the rest when asked.
        Ok((handled, _)) => {
            for at in first..first + handled {
                pager.given[(at / 64) as usize] |= 1 << (at % 64);
            }
            pager.ahead += handled.saturating_sub(1);
            return true;
        }
        Err(Error::PeerClosed) => return false,
        Err(Error::OutOfMemory) => return true,
        Err(_) => {}
    }
    for (n, chunk) in bytes.chunks_exact(page as usize).enumerate() {
        let at = first + n as u64;
        match taaj::memory_supply(pager.memory, at * page, chunk) {
            Ok(()) => {
                pager.given[(at / 64) as usize] |= 1 << (at % 64);
                pager.ahead += u64::from(n > 0);
            }
            Err(Error::PeerClosed) => return false,
            // No memory for more now: the rest when asked.
            Err(_) => break,
        }
    }
    true
}

/// Files mapped shared (j79-shared-1, J79): `fileserver::shared` keeps
/// what the service knows of each; here are its kernel calls, its
/// channels and its turns in the loop.
///
/// The kernel's side of a shared object, as `fileserver::shared` asks for
/// it: MEMORY_SUPPLY - an answer, a loss, SUPPLY_WRITE,
/// SUPPLY_TAKE_DIRTY, SUPPLY_EVICT and SUPPLY_GROW - through the pager's handle
/// (WRITE and PAGER).
struct KernelCalls;

impl fileserver::shared::Kernel for KernelCalls {
    fn write(&mut self, object: u64, offset: u64, bytes: &[u8]) -> (fileserver::shared::Found, u16) {
        match taaj::memory_supply_write(object, offset, bytes) {
            Ok((code, stores)) => (fileserver::shared::Found::from_code(code), stores),
            Err(_) => (fileserver::shared::Found::Gone, 0),
        }
    }
    fn take_dirty(&mut self, object: u64, from: u64, out: &mut [u8]) -> (fileserver::shared::Take, u32) {
        match taaj::memory_take_dirty(object, from, out) {
            Ok((what, page, sent)) => (fileserver::shared::Take::from_answer(what, page), sent),
            // Gone only when the object is (its pager handle's object
            // dropped: PeerClosed); any other refusal is asked again
            // (the sixth review), never taken for settled.
            Err(Error::PeerClosed) => (fileserver::shared::Take::Gone, 0),
            Err(_) => (fileserver::shared::Take::Failed, 0),
        }
    }
    fn supply_page(&mut self, object: u64, offset: u64, bytes: &[u8]) -> fileserver::shared::Supply {
        match taaj::memory_supply_placed(object, offset, bytes) {
            Ok(true) => fileserver::shared::Supply::Placed,
            Ok(false) => fileserver::shared::Supply::NotPlaced,
            Err(Error::PeerClosed) => fileserver::shared::Supply::Gone,
            Err(_) => fileserver::shared::Supply::Refused,
        }
    }
    fn lose_page(&mut self, object: u64, offset: u64) -> bool {
        !matches!(taaj::memory_lose(object, offset), Err(Error::PeerClosed))
    }
    fn grow(&mut self, object: u64, size: u64) -> bool {
        taaj::memory_grow(object, size).is_ok()
    }
    fn drop_clean(&mut self, object: u64, offset: u64) -> fileserver::shared::Evict {
        match taaj::memory_evict(object, offset) {
            Ok(true) => fileserver::shared::Evict::Evicted,
            Ok(false) => fileserver::shared::Evict::Kept,
            Err(Error::PeerClosed) => fileserver::shared::Evict::Gone,
            Err(_) => fileserver::shared::Evict::Kept,
        }
    }
}

/// How many times a shared file's work waits for a page moving, or for
/// its STORE, before it gives up on that page (said): an eviction takes
/// microseconds, so this is never reached but by a kernel that lost one.
const SETTLE_TRIES: u32 = 10_000;

/// The shared objects' paths from their holders' nodes, as they are now
/// (`Shared::follow`): a rename moved them, a removal or a rename over
/// set them aside, a file gone detached its object.
fn shared_follow(nodes: &Nodes, shared: &mut fileserver::shared::Shared) {
    shared.follow(shared_locate(nodes));
    // A parked file removed, set aside or gone (fs-bulk-2): its node goes
    // (closed with the lingering ones', `shared_lingering`), so a removed
    // file's blocks are freed as they would be without it.
    if shared.parked_count() > 0 {
        for index in shared.unpark_stale() {
            let _ = taaj::close(shared.files[index].strong);
        }
    }
}

/// The file parked longest ago unparked (fs-bulk-2): for a place, or
/// for memory. False if none is parked.
fn shared_unpark_oldest(shared: &mut fileserver::shared::Shared) -> bool {
    let Some(index) = shared.oldest_parked() else { return false };
    if shared.unpark(index) {
        let _ = taaj::close(shared.files[index].strong);
    }
    true
}

/// The paths of the files mapped shared, told to the store
/// (`Store::pin_changes`, j115-rest-1). A detached object is written to
/// nothing more: not among them.
fn shared_pins(store: &mut impl Store, shared: &fileserver::shared::Shared) {
    store.pin_changes(&shared.pinned());
}

/// Whether an object's lists may grow by `more` pages: their kernel
/// memory is charged to this service (the fourth review), so within an
/// eighth of what its limit leaves past MAP_HEADROOM
/// (`fileserver::shared::lists_fit`; the fifth review).
fn shared_lists_fit(shared: &fileserver::shared::Shared, more: u64) -> bool {
    fileserver::shared::lists_fit(shared.lists_pages(), more, taaj::memory_limit(0), taaj::memory_used(), MAP_HEADROOM)
}

/// The pages all shared objects may hold (`fileserver::shared::room_pages`).
fn shared_room() -> u64 {
    fileserver::shared::room_pages(taaj::memory_limit(0), MAP_HEADROOM, taaj::page_size())
}

/// A file mapped shared: the request on the open file `holder` (its
/// number in the port's keys, and its node) for `target`, answered - the
/// file's object, the one kept or one made now, its handle for the
/// answer. The node holds it while it is open.
#[allow(clippy::too_many_arguments)]
fn map_shared(
    store: &mut impl Store,
    nodes: &Nodes,
    shared: &mut fileserver::shared::Shared,
    holder: Option<(u64, NodeId)>,
    target: &fileserver::nodes::MapTarget,
    reply: &mut [u8; MESSAGE_MAX],
) -> (usize, Option<Handle>) {
    let refused = |reply: &mut [u8; MESSAGE_MAX], status: Status| {
        reply[0] = status as u8;
        (1, None)
    };
    // Only an open file's channel holds it: a mapping keeps one.
    let Some((key, node)) = holder else { return refused(reply, Status::BadRequest) };
    let page = taaj::page_size();
    shared_follow(nodes, shared);
    let path = &target.key.path;
    let Some(end) = target.key.offset.checked_add(target.key.length).and_then(|end| end.checked_next_multiple_of(page)) else {
        return refused(reply, Status::BadRequest);
    };
    let (index, made) = match shared.find(store, path) {
        // The file's one object (the third review): every mapping of the
        // file shares it, so each page has one copy. A longer mapping
        // makes it longer first; the mappings made before keep theirs.
        Some(index) => {
            if !fileserver::shared::mapping_allowed(target.key.size, end, page) || !shared_lists_fit(shared, (end / page).saturating_sub(shared.files[index].pages)) {
                return refused(reply, Status::Busy);
            }
            if !shared.lengthen(&mut KernelCalls, index, end / page) {
                return refused(reply, Status::Busy);
            }
            (index, false)
        }
        None => {
            let Some(whole) = target.key.size.checked_next_multiple_of(page) else { return refused(reply, Status::TooBig) };
            let size = whole.max(end);
            if size > protocol::PAGED_MAX {
                return refused(reply, Status::TooBig);
            }
            // Far past the file's end: its lists would cost the kernel
            // for nothing (the fourth review). The client copies.
            if !fileserver::shared::mapping_allowed(target.key.size, end, page) || !shared_lists_fit(shared, size / page) {
                return refused(reply, Status::Busy);
            }
            // Room counted in pages there, not sizes: a new object costs
            // nothing until touched, and its pages make room for
            // themselves (`Shared::fill`). Past SHARED_MAX objects of files
            // (or OBJECTS_MAX in all) the client copies, as before.
            // Parked objects give their places first (fs-bulk-2). One let
            // go may still count until its last mapping goes.
            while shared.short_of_live_places(target.reads) && shared_unpark_oldest(shared) {}
            if !shared.room_for_object() || (target.reads && !shared.room_for_read_only_object()) {
                return refused(reply, Status::Busy);
            }
            let id = shared.next_id();
            let Ok((ask, channel)) = taaj::channel_create() else { return refused(reply, Status::Busy) };
            // A file's object: its pages' writes tracked by the kernel,
            // each dirty page sent here (STORE) before it is dropped, a
            // clean one told (DROP); this handle alone has PAGER.
            let object = taaj::memory_paged_flags(size, ask, id, abi::pager::SWAP | abi::pager::FILE);
            // The kernel's end is the object's: gone with it, which tells us.
            let _ = taaj::close(ask);
            let Ok(object) = object else {
                let _ = taaj::close(channel);
                return refused(reply, Status::Busy);
            };
            // The pager's handle: WRITE and PAGER, no READ - it does not
            // keep the object alive.
            let Ok(pager) = taaj::duplicate(object, taaj::rights::WRITE | taaj::rights::PAGER) else {
                close_all(&[object, channel]);
                return refused(reply, Status::Busy);
            };
            let mut file = fileserver::shared::SharedFile::new(id, path, pager, size / page);
            file.strong = object;
            file.channel = channel;
            shared.files.push(file);
            // Pinned below if a writable handle is asked (j115-rest-1,
            // fs-pages-2).
            bind(channel, SHARED | id);
            (shared.files.len() - 1, true)
        }
    };
    // A program's handle: to map, never PAGER - it cannot answer, lose,
    // write or take the object's pages as its pager.
    // No DUPLICATE (the fourth review): the program cannot keep a copy of
    // the handle while it gives one away. TRANSFER stays: the kernel moves
    // a handle in a message only with it, and has no way to take a right
    // away on the way, so the program may still give its one handle away
    // (and close its hold) - the receiver then maps a detached object
    // (journal: Not done).
    // The first writable handle: from now on its mappings write what no
    // request carries - pinned before this answer goes (fs-pages-2: one
    // only ever read through is not; `SharedFile::writable`).
    if shared.give_writable(index, target.write) {
        shared_pins(store, shared);
    }
    let rights = taaj::rights::READ | taaj::rights::TRANSFER | if target.write { taaj::rights::WRITE } else { 0 };
    match taaj::duplicate(shared.files[index].strong, rights) {
        Ok(copy) => {
            shared.hold(index, key, node);
            reply[0] = Status::Ok as u8;
            reply[1..9].copy_from_slice(&target.file_bytes.to_le_bytes());
            (9, Some(copy))
        }
        Err(_) => {
            // Made for this request and held by nobody: not left behind.
            if made {
                let file = shared.files.swap_remove(index);
                let _ = taaj::port_unbind(port(), SHARED | file.id);
                close_all(&[file.channel, file.object, file.strong]);
            } else if shared.unheld(index) {
                // Unparked for this mapping (`give_writable`) and held by
                // nobody: let go, as at a last close.
                shared.let_go(index);
                let _ = taaj::close(shared.files[index].strong);
            }
            refused(reply, Status::Busy)
        }
    }
}

/// Where each node is now, for `Shared::follow` and `Shared::message`.
fn shared_locate(nodes: &Nodes) -> impl FnMut(usize) -> fileserver::shared::Located + '_ {
    |node| match nodes.resolve(node, "") {
        Ok((path, _)) => fileserver::shared::Located::At(path),
        Err(_) => fileserver::shared::Located::Gone,
    }
}

/// Shared file `id` let go here: its object gone (its channel closed).
fn shared_remove(name: &str, shared: &mut fileserver::shared::Shared, id: u64) {
    let Some(index) = shared.index_of(id) else { return };
    // A lingering one's node closed by `shared_lingering` (the sixth review).
    let file = shared.remove(index);
    // What it cost: the boot test wants a 64 MiB mapping touched here
    // and there to have read few of its pages.
    println!("[{name}] /{}: its shared object let go: {} of its {} pages read", file.path, file.given_count(), file.pages);
    let _ = taaj::port_unbind(port(), SHARED | id);
    close_all(&[file.channel, file.object]);
    if file.held {
        let _ = taaj::close(file.strong);
    }
}

/// The FILLs that waited for room, tried again (`Shared::retry_waiting`):
/// after anything that may have made room.
fn shared_retry(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared) {
    if shared.waiting() == 0 {
        return;
    }
    shared_follow(nodes, shared);
    let mut buffer = Vec::new();
    for id in shared.retry_waiting(store, &mut KernelCalls, shared_room(), READ_AHEAD, &mut buffer) {
        shared_remove(name, shared, id);
    }
}

/// What came on shared file `id`'s channel, all of it, each message
/// handled by `Shared::message` - which follows the objects' paths first,
/// whatever request moved them: each FILL answered from the file (and
/// read ahead, within the room, which makes room for it by dropping the
/// oldest pages: a touch is never ended for others' use), each STORE
/// written to it, each DROP counted. False once the object is gone -
/// then it is let go here too.
fn shared_message(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, id: u64) -> bool {
    let Some(index) = shared.index_of(id) else { return false };
    let page = taaj::page_size();
    let channel = shared.files[index].channel;
    let mut message = alloc::vec![0u8; abi::pager::HEADER + page as usize];
    let mut buffer = Vec::new();
    let room = shared_room();
    let mut gone = false;
    while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
        let n = match taaj::receive(channel, &mut message, &mut []) {
            Ok((n, _)) => n,
            // Gone only when the kernel's end closed, the object with it;
            // any other failure leaves the object, and its pages, there,
            // its channel read again at its next wake (the seventh review).
            Err(error) if fileserver::shared::Shared::channel_gone(error) => {
                gone = true;
                break;
            }
            // Too long, or carrying handles: no kernel message is, but one
            // left queued would wake the loop forever (readiness is level,
            // the eighth check) - taken whole and dropped.
            Err(Error::BufferTooSmall) => {
                let mut whole = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                match taaj::receive(channel, &mut whole, &mut handles) {
                    Ok((_, count)) => {
                        close_all(&handles[..count.min(handles.len())]);
                        println!("[{name}] a shared object's message was not a pager's: dropped");
                        continue;
                    }
                    Err(error) => {
                        println!("[{name}] a shared object's message could not be read: {error:?}");
                        break;
                    }
                }
            }
            Err(error) => {
                println!("[{name}] a shared object's message could not be read: {error:?}");
                break;
            }
        };
        let what = match abi::pager::decode(&message[..n]) {
            Some((abi::pager::FILL, key, offset)) if key == id && offset % page == 0 => fileserver::shared::Message::Fill(offset / page),
            Some((abi::pager::STORE, key, offset)) if key == id && offset % page == 0 && n == abi::pager::HEADER + page as usize => {
                fileserver::shared::Message::Store(offset / page, &message[abi::pager::HEADER..n])
            }
            Some((abi::pager::DROP, key, offset)) if key == id && offset % page == 0 => fileserver::shared::Message::Drop(offset / page),
            _ => continue,
        };
        let failed_before = shared.index_of(id).map(|index| shared.files[index].errors());
        if shared.message(store, &mut KernelCalls, shared_locate(nodes), id, what, room, READ_AHEAD, &mut buffer) == fileserver::shared::Filled::Gone {
            gone = true;
            break;
        }
        if let Some(index) = shared.index_of(id).filter(|&index| failed_before.is_some_and(|before| shared.files[index].errors() != before)) {
            println!("[{name}] /{}: a shared page could not be written back: {:?}", shared.files[index].path, shared.files[index].error);
        }
    }
    if gone {
        shared_remove(name, shared, id);
        shared_retry(name, store, nodes, shared);
        return false;
    }
    bind(channel, SHARED | id);
    shared_retry(name, store, nodes, shared);
    true
}

/// The dirty pages of shared file `id` written to the file
/// (`Shared::write_back`), asked again each time a STORE must be read
/// first: its channel read in between, after a moment for an eviction
/// under way to end.
/// False if its pages never settled (a kernel that lost an eviction):
/// then an error is noted on it, so the next fsync or msync(MS_SYNC) is
/// refused (EIO) rather than told all was written (the fourth review).
fn shared_write_back(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, id: u64) -> bool {
    for _ in 0..SETTLE_TRIES {
        let Some(index) = shared.index_of(id) else { return true };
        match shared.write_back(store, &mut KernelCalls, index) {
            Ok(()) => return true,
            Err(_) => {
                taaj::yield_now();
                if !shared_message(name, store, nodes, shared, id) {
                    return true;
                }
            }
        }
    }
    if let Some(index) = shared.index_of(id) {
        shared.never_settled(index);
    }
    println!("[{name}] a shared file's pages never settled: not written back now");
    false
}

/// `length` bytes at `offset` of shared file `id`, as the file has them
/// now, put into its pages there (`Shared::written`), as
/// `shared_write_back` goes about its pages. A page that never settles
/// (a kernel that lost an eviction) is left guarded: its old bytes there
/// never reach the file, though its mappings show them until it goes.
fn shared_written(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, id: u64, offset: u64, length: u64) {
    let mut from = 0;
    for _ in 0..SETTLE_TRIES {
        let Some(index) = shared.index_of(id) else { return };
        match shared.written(store, &mut KernelCalls, index, offset, length, from) {
            Ok(()) => return,
            Err(pending) => {
                from = pending.page;
                taaj::yield_now();
                if !shared_message(name, store, nodes, shared, id) {
                    return;
                }
            }
        }
    }
    println!("[{name}] a shared file's page {from} never settled: a write not put in its mapping");
}

/// The id of the object of the file at `path`, if it is mapped shared.
fn shared_id(store: &mut impl Store, shared: &fileserver::shared::Shared, path: &str) -> Option<u64> {
    shared.of_file(store, path).map(|index| shared.files[index].id)
}

/// Open file `key` closed (its number in the port's keys): each file
/// mapped shared that nobody holds now has its dirty pages written to it,
/// and the service lets go of its object - which goes once no mapping is
/// left either (its channel then closes). True if one lingers through
/// the open file's `node` (`shared_let_go`): the caller keeps the node
/// open then, for `shared_lingering` to close.
fn shared_released(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, key: u64, node: NodeId, may_park: bool) -> bool {
    shared_follow(nodes, shared);
    let free = shared.released(key);
    let ids: Vec<u64> = free.iter().map(|&index| shared.files[index].id).collect();
    // Parked through the node only if it holds just one (fs-bulk-2): a
    // node is closed once, by whichever lets it go.
    let may_park = may_park && ids.len() == 1;
    let mut kept = false;
    for id in ids {
        kept |= shared_let_go(name, store, nodes, shared, id, node, may_park);
    }
    kept
}

/// Shared file `id`, held by nobody now, let go once its dirty pages are
/// written: never before (the fourth review). A write-back that never
/// settled keeps it held through `node`, the last holder's, which the
/// service keeps open (`Shared::linger`; the fifth review): its path is
/// followed through a rename or removal, so its pages never reach a new
/// file of its old name. Its error is told to the next fsync of an open
/// file, and it is tried again after each request and message and on a
/// timer (`shared_lingering`) until it settles. True if it lingers.
fn shared_let_go(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, id: u64, node: NodeId, may_park: bool) -> bool {
    let settled = shared_write_back(name, store, nodes, shared, id);
    let Some(index) = shared.index_of(id) else { return false };
    if !settled {
        shared.linger(index, node);
        return true;
    }
    if shared.files[index].error_untold() {
        // Told to nobody: the last write-back error, which may have been
        // only that pages had not settled then (the sixth review).
        println!("[{name}] /{}: a shared mapping's last write-back error was told to nobody before its last close: {:?}", shared.files[index].path, shared.files[index].error);
    }
    // Only ever read through: parked, its pages kept for the next open
    // (fs-bulk-2) - the oldest parked one unparked first if PARKED_MAX
    // are. The node stays open (true) until it is unparked.
    if may_park && shared.may_park(index) {
        while shared.parked_count() >= fileserver::shared::PARKED_MAX && shared_unpark_oldest(shared) {}
        // Unparking let objects go, never removed one: `index` holds.
        shared.park(index, node);
        return true;
    }
    if shared.files[index].held && shared.files[index].holds.is_empty() {
        shared.let_go(index);
        let _ = taaj::close(shared.files[index].strong);
    }
    false
}

/// The shared files that linger (`shared_let_go`), tried again - once
/// each, not SETTLE_TRIES times: a kernel that lost an eviction must not
/// slow every request. One that settles lingers no more: its node closed
/// (a file removed meanwhile goes then), and let go if nobody holds it.
fn shared_lingering(name: &str, store: &mut impl Store, nodes: &mut Nodes, shared: &mut fileserver::shared::Shared, tried: &mut u64) {
    // Lingering files gone meanwhile (`shared_remove`): their nodes.
    for node in shared.take_closing() {
        nodes.close(store, node);
    }
    let ids: Vec<u64> = (0..shared.files.len()).filter(|&index| shared.lingers(index).is_some()).map(|index| shared.files[index].id).collect();
    // (No system call for the time when none lingers: this runs after
    // every request.)
    if ids.is_empty() {
        return;
    }
    *tried = taaj::ticks();
    for id in ids {
        let Some(index) = shared.index_of(id) else { continue };
        if shared.write_back(store, &mut KernelCalls, index).is_err() {
            continue;
        }
        // Said by its own errors since it began to linger (the seventh
        // review): a page not written (or the object gone, or a kernel
        // at odds: noted too), or all written after all - the note of its
        // never settling said only that they were not written then.
        let file = &shared.files[index];
        if shared.lingering_failed(index) {
            println!("[{name}] /{}: a shared mapping's pages settled after its last close; not all were written: {:?}", file.path, file.error);
        } else if file.error_untold() {
            println!("[{name}] /{}: a shared mapping's pages written after all; the error noted while they were not was told to nobody", file.path);
        } else {
            println!("[{name}] /{}: a shared mapping's pages written after all", file.path);
        }
        let Some(node) = shared.end_linger(index) else { continue };
        if !shared.files[index].held {
            let _ = taaj::close(shared.files[index].strong);
        }
        nodes.close(store, node);
    }
}

/// Whether a shared file lingers (`shared_let_go`): the service's wait
/// then ends in time to try it again (`LINGER_TICKS`).
fn shared_lingers(shared: &fileserver::shared::Shared) -> bool {
    (0..shared.files.len()).any(|index| shared.lingers(index).is_some())
}

/// A request about a file mapped shared (j79-shared-1), noted before it
/// is served so that what it changes is put into the mappings after.
struct SharedTouch {
    path: String,
    /// The file's object when the request came: what its changes go
    /// into, whatever name the file has after it.
    id: u64,
    op: u8,
    number: u64,
    /// A WRITE's or WRITE_FROM's length (`write_length`).
    length: u64,
    /// The file's size before.
    before: u64,
}

/// Before a request is served: if it names a file mapped shared, the
/// dirty pages of its object written to it - the request
/// reads what the mappings wrote - and the request noted (`SharedTouch`).
/// An fsync's STAT (`protocol::STAT_SYNC`) is refused, unserved, with a
/// write-back error noted since the last one (the second).
fn shared_before(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, node: NodeId, key: Option<u64>, message: &[u8]) -> (Option<SharedTouch>, Option<Status>) {
    if shared.is_empty() {
        return (None, None);
    }
    let Some(request) = Request::decode(message) else { return (None, None) };
    let Ok((path, _)) = nodes.resolve(node, request.name) else { return (None, None) };
    shared_follow(nodes, shared);
    let Some(id) = shared_id(store, shared, &path) else { return (None, None) };
    shared_write_back(name, store, nodes, shared, id);
    let refusal = match shared.index_of(id) {
        Some(index) if request.op == protocol::STAT && request.number & protocol::STAT_SYNC != 0 => shared.take_error(index, key),
        _ => None,
    };
    let touch = SharedTouch {
        before: store.size(&path).unwrap_or(0),
        length: fileserver::shared::write_length(request.op, request.data),
        path,
        id,
        op: request.op,
        number: request.number,
    };
    (Some(touch), refusal)
}

/// After the request: the bytes its op changed (`changes`: a write's
/// own, the file's end moved - not judged by its stamp, which a second
/// write in one commit leaves as it was) put into the pages there of
/// each of the file's objects (those it had when the request came; one
/// detached since - the file gone - takes nothing).
fn shared_after(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, touch: SharedTouch) {
    shared_follow(nodes, shared);
    let after = store.size(&touch.path).unwrap_or(0);
    let ranges = fileserver::shared::changes(touch.op, touch.number, touch.length, touch.before, after);
    for &(offset, length) in &ranges {
        shared_written(name, store, nodes, shared, touch.id, offset, length);
    }
}

/// An output stream's bytes about to go into `path` (`take_from`): the
/// dirty pages of a file mapped shared written first, so a page's old
/// bytes past the file's end cannot later go over what the stream adds.
/// Returns the id of its object and the file's size before, for
/// `shared_stream_after`; None if the file is not mapped shared.
fn shared_stream_before(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, path: &str) -> Option<(u64, u64)> {
    if shared.is_empty() {
        return None;
    }
    shared_follow(nodes, shared);
    let id = shared_id(store, shared, path)?;
    shared_write_back(name, store, nodes, shared, id);
    Some((id, store.size(path).unwrap_or(0)))
}

/// The stream's bytes put into the file's pages there: what it grew by.
fn shared_stream_after(name: &str, store: &mut impl Store, nodes: &Nodes, shared: &mut fileserver::shared::Shared, path: &str, (id, before): (u64, u64)) {
    let after = store.size(path).unwrap_or(0);
    for (offset, length) in fileserver::shared::changes(protocol::STREAM_OUT, 0, 0, before, after) {
        shared_written(name, store, nodes, shared, id, offset, length);
    }
}

/// Everything the service keeps between requests.
struct Service<'a, S: Store> {
    name: &'a str,
    /// The service's own channels beside the files' (K109).
    extra: Option<&'a mut dyn Extra<S>>,
    /// Where each request's time goes, if asked (smallfiles-2).
    times: Times,
    /// The power.watch channel this service holds suspends on, if any
    /// (fs-suspend-1).
    power: Option<Handle>,
    /// Whether this group's changes must be on the disk before its
    /// answers go (smallfiles-3, write-batch-1): a request judged Now by
    /// `fileserver::writeback::judge` - fsync's STAT, and every change but
    /// a plain write or an OPEN that made or emptied a file.
    must_commit: bool,
    /// This group made a file with OPEN (`Opened::Made`).
    made: bool,
    /// This group held a plain write, answered before its commit
    /// (write-batch-1).
    wrote: bool,
    /// What is held has a REMOVE in it, held only because the intent log
    /// can make it again (fs-meta-1): its answer waits for the log's
    /// publish, or for the commit - never, as a write may, answered early
    /// with the log unpublished. Until the next commit.
    removed_held: bool,
    /// Whether a file made by OPEN, or a plain write, may be answered
    /// before its commit: unless `NO_DEFER_FILE` is on the store when the
    /// service starts. It makes a small file faster to make (smallfiles-3);
    /// the later requests it slowed in the guest were the block cache's
    /// scattered blocks, gone with its arena (block-arena-1). A write is
    /// held only on a store that says it may (`Store::defers_writes`).
    defer: bool,
    /// `defer` as the start chose it: put back once a lost-writes epoch
    /// not kept at the start is (swap-restart-2, `EPOCH_UNKEPT`).
    defer_wanted: bool,
    /// The room a held REMOVE needs free (`removes_held`): 0 with
    /// HOLD_REMOVES_FILE.
    removes_floor: u64,
    /// What had changes held since the last commit, to tell if a commit
    /// of them fails (write-batch-1, `writeback::Unsaved`).
    unsaved: fileserver::writeback::Unsaved,
    /// The open nodes (numbers in the port's keys) whose changes a commit
    /// of the service before lost (`writeback::LOST_HOLD`): their next
    /// fsync is answered DiskError, once.
    lost: alloc::collections::BTreeSet<u64>,
    /// Until this tick nothing is held (`WRITE_THROUGH_AFTER_DROP`).
    write_through_until: u64,
    /// `writeback::HELD_MARK` is kept in the hold for the writes held
    /// now: the disk's commit number it carries, which a commit moves past.
    marked: Option<u64>,
    store: &'a mut S,
    nodes: Nodes,
    /// The root open to change: requests on it may change files.
    requests: Handle,
    /// The root open to read only, while anyone holds its other end.
    look: Option<Handle>,
    streams: Vec<Open>,
    /// The open files and directories: each its channel, node, and
    /// number in the port's keys.
    opened: Vec<(Handle, NodeId, u64)>,
    /// Open files' channels closed by their clients, to close here once
    /// the group's answers are sent (`close_after_answers`).
    closing: Vec<Handle>,
    /// The watches (J69): each its channel, what it watches, and
    /// whether events were lost on it since the last that went.
    watchers: Watchers,
    /// The live queries (J113).
    lives: Vec<Liver>,
    /// The requests this service died serving (K148), if init keeps a
    /// record for it.
    crashes: Option<servicefile::crashes::Crashes<'static>>,
    /// Where it leaves its clients' channels (K146), if it has a hold:
    /// each open node's and each watch's, taken back when it is started
    /// again.
    hold: Option<taaj::hold::Hold>,
    /// The copies kept for MAP (J79).
    maps: Maps,
    /// The paged objects made for MAP_PAGED (J29 part 2), each filled
    /// from its file as it was when made.
    pagers: Pagers,
    /// The files mapped shared (j79-shared-1, MAP_SHARE), and the request
    /// being served about one of them, if it is.
    shared: fileserver::shared::Shared,
    /// Whether paths were pinned for it (`shared_pins`) at the last look.
    pinned: bool,
    /// The store's `all` as it was at the last request (fs-pages-2):
    /// when it moves, what read-only shared objects hold is dropped.
    all_seen: u64,
    shared_touch: Option<SharedTouch>,
    /// When the shared files that linger were last tried (`shared_lingering`).
    linger_tried: u64,
    /// The block cache held down while memory is short (j115-9).
    keep: CacheKeep,
    /// /shm's shared memory objects (J59): the file service's alone -
    /// None in tmp, dev and proc, which answer NotSupported.
    shm: Option<fileserver::shm::Shared>,
    message: [u8; MESSAGE_MAX],
    reply: [u8; MESSAGE_MAX],
    /// A scrub under way (J116): answered when it is done.
    scrub: Option<Scrubbing>,
    /// A whole-volume trim under way (fstools-1): answered when done.
    trim: Option<Trimming>,
    /// The advisory locks its clients hold (FLOCK, LOCK: `locks`), and
    /// the requests waiting for one: each its token and the channel its
    /// answer goes on when the lock can be had.
    locks: Locks,
    lock_waiters: Vec<(u64, Handle)>,
    /// Users' sessions counted in with a hold (k184-rest-1, K184): the
    /// channel a log-in sent with its USER_KEY_ADD. When its other end
    /// closes - the log-out, or the shell gone without one - the session
    /// is counted out, as a REMOVE would count it.
    sessions: Vec<KeySession>,
    /// The next session's number; never 0.
    next_session: u32,
    /// Sessions counted in without a hold (an ADD of the first form), per
    /// user: only these may be counted out by a REMOVE that names no
    /// session - else a log-out of one session could count out another's,
    /// and the key go while a session still uses it.
    unheld: Vec<(u16, u32)>,
    /// The listeners' ports of named AF_UNIX sockets (unix-named-1,
    /// `fileserver::sockets`): kept for their socket nodes while those
    /// are there, and in the hold, so a service started again keeps
    /// taking their connections.
    ports: fileserver::sockets::Ports,
    /// The rings its clients asked for (K251 step 3, `Ringed`).
    rings: Vec<Ringed>,
    /// Whose turn it is, the port's or a ready ring's - which ring.
    turns: fileserver::rings::Turns,
    /// The answers to requests that came through a ring, kept until
    /// their group's commit as `Answer`s are: the ring's number, the
    /// request's tag, the answer.
    ring_answers: Vec<(u64, u32, Vec<u8>)>,
    /// The open nodes' keeps init's queue had no room for (K146,
    /// hold-rekeep-1): sent again from the loop, never dropped.
    owed: fileserver::held::Owed,
    /// The open nodes not kept in the hold yet (fs-pages-1,
    /// `fileserver::held::Young`): kept once they have aged, or are asked
    /// more than plain reads and writes, or before a commit or a stop;
    /// one closed before that sends init nothing.
    young: fileserver::held::Young,
}

/// A ring for one open node's requests (K251 step 3, k251-rings-1;
/// `fileserver::rings`): the service's memory, granted on that node's
/// channel, each request in it served as on that channel.
struct Ringed {
    /// Its number in the port's keys (RING | id).
    id: u64,
    /// The open node's number in `opened`: the ring goes with it.
    node: u64,
    /// The service's end of the doorbell.
    doorbell: Handle,
    base: *mut u8,
    served: fileserver::rings::Served,
    /// Requests are waiting that it may take: served again at the next
    /// turn of the loop, without a doorbell (none comes while it is
    /// awake).
    ready: bool,
}

impl Drop for Ringed {
    fn drop(&mut self) {
        let _ = taaj::port_unbind(port(), RING | self.id);
        let _ = taaj::close(self.doorbell);
        let _ = taaj::memory_unmap(self.base);
    }
}

/// A user's session held by a channel (k184-rest-1).
struct KeySession {
    channel: Handle,
    user: u16,
    id: u32,
}

/// A trim under way: whom to answer, and how its steps went.
struct Trimming {
    answer: Answer,
    steps: u64,
    longest: u64,
    began: u64,
    /// A wipe (TRIM_ZEROES, k184-rest-1), not a trim.
    wipe: bool,
}

/// Blocks a trim step looks at, at most: a step's discards are few
/// requests to the disk beside a commit (the free runs among them).
const TRIM_BUDGET: u32 = 4096;

/// A wipe step's (k184-rest-1): each free block it looks at is a block
/// written, so far fewer - 1 MiB a step, a few ms between requests (the
/// trim's budget made steps of 66 ms on AArch64 under TCG).
const WIPE_BUDGET: u32 = 256;

/// A scrub under way: whom to answer, and how its steps went.
struct Scrubbing {
    answer: Answer,
    steps: u64,
    /// The longest step, in nanoseconds: how long other requests can
    /// wait behind the scrub.
    longest: u64,
    began: u64,
}

/// Metadata pairs a scrub step reads at most: two block reads each, so a
/// step is short beside a commit (entry 480 measures it).
const SCRUB_BUDGET: usize = 32;

// Every channel the service waits on is bound to one port (K?-port), each
// under a key that says what it is: the root's two, then a kind in the
// high half and a number of its own in the low. A wait costs what is
// ready, not what is open; the open files are no longer bounded by what
// one object_wait takes. A key handed out sleeps until bound again: each
// channel is bound again once it has been served.
const REQUESTS: u64 = 0;
const LOOK: u64 = 1;
/// A stream's channel: messages for an output stream, or its reader gone.
const STREAM: u64 = 1 << 32;
/// An input stream's channel has room again.
const ROOM: u64 = 2 << 32;
/// An open file's or directory's channel.
const NODE: u64 = 3 << 32;
/// A watch's channel: its client closed it, or sent on it (watch-sweep-1).
const WATCH: u64 = 4 << 32;
/// A lock request's answer channel, while it waits (locks-2): its client
/// closing it - a signal cut the wait short - ends the wait. (5: 4 is
/// watch-sweep-1's WATCH; both took 4 on their own bases - night-b7.)
const WAITER: u64 = 5 << 32;
/// The power.watch channel: an event from power (fs-suspend-1). (6:
/// fs-suspend-1 took 5, which locks-2's WAITER has - night-b13.)
const POWER: u64 = 6 << 32;
/// One of the `Extra` channels (K109): the low half is its index.
const EXTRA: u64 = 7 << 32;
/// A user's session's hold (k184-rest-1): the low half is its number.
const SESSION: u64 = 8 << 32;
/// The most sessions held at once: one per log-in, a few per user.
const SESSIONS_MAX: usize = 64;
/// The thread watching memory woke the loop (j115-9): the block cache
/// gives back. (9: k184-rest-2's SESSION has 8 - both took 8 on their
/// own bases, as WAITER and POWER did before: the check below.)
const PRESSURE: u64 = 9 << 32;
/// A paged object's pager channel (J29 part 2, protocol::MAP_PAGED): a
/// FILL for one of its pages, or the object gone. The low half is the
/// pager's number (`Pager::id`), which is also the key the kernel puts
/// in each FILL.
const PAGER: u64 = 10 << 32;
/// A file mapped shared: its object's pager channel (j79-shared-1) - a
/// FILL or a STORE of one of its pages, or the object gone. The low half
/// is its number (`SharedFile::id`), the key in each message.
const SHARED: u64 = 11 << 32;
/// A ring's doorbell (K251 step 3, k251-rings-1): its client wrote
/// requests while the service slept, or read answers that waited for
/// room; or it closed the doorbell. The low half is the ring's number.
/// (12: 10 and 11 are PAGER's and SHARED's - stack-night-2.)
const RING: u64 = 12 << 32;
// Every kind's key its own: two kinds on one key would send one's
// events to the other's arm, unseen (night-b7, night-b13, full-1222).
// A kind added on a branch goes in this list too.
const _: () = {
    let keys = [STREAM, ROOM, NODE, WATCH, WAITER, POWER, EXTRA, SESSION, PRESSURE, PAGER, SHARED, RING];
    let mut i = 0;
    while i < keys.len() {
        assert!(keys[i] & !KIND == 0 && keys[i] != 0, "a kind's key is in the high half");
        let mut j = i + 1;
        while j < keys.len() {
            assert!(keys[i] != keys[j], "two kinds of port event share a key");
            j += 1;
        }
        i += 1;
    }
};
/// The power watch's name in the hold (K146).
const POWER_HOLD: &str = "power";
/// Power not there yet: asked again after this many ticks (a second),
const POWER_TRY: u64 = 100;
/// at most this many times (a minute) - then served without holding.
const POWER_TRIES: u32 = 60;
const KIND: u64 = !0xFFFF_FFFF;

/// The service's port: what closing a stream unbinds it from.
static PORT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// J115 (smallfiles-2): where a request's time goes, step by step - off
/// unless the store has `TIMES_FILE` when the service starts, and then
/// one line per kind of request every `TIMES_EVERY` requests:
///   `[fs] times, STAT x1000: receive N, outputs N, serve N, after N,
///    poll N, commit N, send N, upkeep N, top N us each`
/// (the wait for a request not counted). Off, a step is one test of a
/// bool: no clock is read.
struct Times {
    on: bool,
    /// The request being served: its first byte (its operation), or
    /// CLOSED for an open file's last handle closed.
    op: u8,
    /// When the last step ended.
    mark: u64,
    /// The current request's steps so far: filed under its operation
    /// when it is done (the first step, OUTPUTS, comes before the
    /// operation is known).
    current: [u64; STEPS],
    /// Per operation: how many, and each step's nanoseconds.
    kinds: Vec<(u8, u64, [u64; STEPS])>,
    /// Per operation (in the order of `kinds`): how many were answered
    /// before what was held was committed (smallfiles-3).
    early: Vec<u64>,
    /// The current request was answered so.
    answered_early: bool,
    /// Per operation (in the order of `kinds`): the block cache's reads
    /// that went to the disk while serving it.
    misses: Vec<u64>,
    /// The cache's misses when the current request began.
    missed: u64,
    /// Per operation (in the order of `kinds`): every block read through
    /// the cache while serving it, from memory or not (smallfiles-4).
    reads: Vec<u64>,
    /// The cache's reads, hits and misses, when the current request began.
    read: u64,
    /// Per operation (in the order of `kinds`): the disk's waits while
    /// serving it, per kind (read, write, flush: `taaj::disk::Wait`), as
    /// (nanoseconds, requests) (j115-2).
    waits: Vec<[(u64, u64); taaj::disk::WAIT_KINDS]>,
    /// The disk's waits when the current request began.
    waited: [(u64, u64); taaj::disk::WAIT_KINDS],
    count: u64,
}

/// A file that, there when the service starts, turns the times on.
const TIMES_FILE: &str = "etc/fs-times";
const TIMES_EVERY: u64 = 1000;
/// The steps, in the order the loop takes them.
const STEPS: usize = 9;
const STEP_NAMES: [&str; STEPS] = ["receive", "outputs", "serve", "after", "poll", "commit", "send", "upkeep", "top"];
const RECEIVE: usize = 0;
const OUTPUTS: usize = 1;
const SERVE: usize = 2;
const AFTER: usize = 3;
const POLL: usize = 4;
const COMMIT: usize = 5;
const SEND: usize = 6;
const UPKEEP: usize = 7;
const TOP: usize = 8;
/// `op` for a request that is an open file's channel closing.
const CLOSED: u8 = 0xFF;
/// The exit code of a service whose store could not write its disk.
pub const CANNOT_WRITE: i64 = 3;
/// What `serve_extra` returns when its `Extra` said to end (K109: the
/// disk unlocked, to be served from then on as itself).
pub const EXTRA_END: i64 = 5;
/// What `serve_extra` returns when asked to stop (SIGTERM, caught by a
/// program that called `taaj::stop::catch` - the file service): what it
/// held committed and its disk flushed first (write-batch-1).
pub const STOPPED: i64 = 0;
/// What `serve_extra` returns when asked to stop and what it held could
/// not be committed: its writes are lost (said, and owed to fsync as any
/// failed commit's), but the disk is not left to rest - woken from a
/// suspend to RAM, the disk's driver may not have its device back yet
/// when the stop comes (write-batch-1's review).
pub const STOP_FAILED: i64 = 6;

/// Channels a service serves beside its files' (K109: `files.unlock` and
/// `files.slots`), on the same loop, so that neither waits for the other
/// and the watchdog's ping is answered all along.
pub trait Extra<S> {
    /// The channels (each is read with the store's requests, in turn).
    fn channels(&self) -> &[Handle];
    /// A message on `channels()[index]`, with the handles it brought,
    /// which this answers and closes. True: serving ends, `EXTRA_END`.
    fn served(&mut self, store: &mut S, index: usize, message: &[u8], handles: &[Handle]) -> bool;
    /// Called at the top of the loop, before each wait: after every
    /// group of requests and every commit on its own (fs keeps the
    /// disk's key again when a commit moved its generation, k109key-2).
    fn between(&mut self, _store: &mut S) {}
}

impl Times {
    fn new(on: bool) -> Times {
        taaj::disk::time_waits(on);
        Times { on, op: 0, mark: 0, current: [0; STEPS], kinds: Vec::new(), early: Vec::new(), answered_early: false, misses: Vec::new(), missed: 0, reads: Vec::new(), read: 0, waits: Vec::new(), waited: [(0, 0); taaj::disk::WAIT_KINDS], count: 0 }
    }

    /// The clock starts: a step begins now.
    fn start(&mut self) {
        if self.on {
            self.mark = taaj::monotonic_ns();
        }
    }

    /// The step `step` of the current request ended now.
    fn lap(&mut self, step: usize) {
        if !self.on {
            return;
        }
        let now = taaj::monotonic_ns();
        self.current[step] += now.saturating_sub(self.mark);
        self.mark = now;
    }

    /// One request done (after its TOP step): counted, and every
    /// TIMES_EVERY a line per kind, then counted again from nothing.
    /// `counts`: the store's cache reads so far, (hits, misses).
    fn done(&mut self, name: &str, counts: Option<(u64, u64)>) {
        if !self.on {
            return;
        }
        let (hits, missed) = counts.unwrap_or((0, 0));
        let new_misses = missed.saturating_sub(core::mem::replace(&mut self.missed, missed));
        let new_reads = (hits + missed).saturating_sub(core::mem::replace(&mut self.read, hits + missed));
        let waited = taaj::disk::waits();
        let before = core::mem::replace(&mut self.waited, waited);
        let new_waits: [(u64, u64); taaj::disk::WAIT_KINDS] = core::array::from_fn(|kind| (waited[kind].0.saturating_sub(before[kind].0), waited[kind].1.saturating_sub(before[kind].1)));
        let (op, current) = (self.op, core::mem::replace(&mut self.current, [0; STEPS]));
        if current.iter().all(|&spent| spent == 0) {
            // Not a request: the first lap, or a wake for nothing.
            return;
        }
        let index = match self.kinds.iter().position(|kind| kind.0 == op) {
            Some(index) => index,
            None => {
                self.kinds.push((op, 0, [0; STEPS]));
                self.early.push(0);
                self.misses.push(0);
                self.reads.push(0);
                self.waits.push([(0, 0); taaj::disk::WAIT_KINDS]);
                self.kinds.len() - 1
            }
        };
        self.kinds[index].1 += 1;
        if core::mem::take(&mut self.answered_early) {
            self.early[index] += 1;
        }
        self.misses[index] += new_misses;
        self.reads[index] += new_reads;
        for (total, new) in self.waits[index].iter_mut().zip(new_waits) {
            total.0 += new.0;
            total.1 += new.1;
        }
        for (total, spent) in self.kinds[index].2.iter_mut().zip(current) {
            *total += spent;
        }
        self.count += 1;
        if self.count < TIMES_EVERY {
            return;
        }
        println!("[{name}] times: {} KiB of memory in use; the heap's free list {} blocks long", taaj::memory_used() / 1024, taaj::heap_free_blocks());
        let early = core::mem::take(&mut self.early);
        let misses = core::mem::take(&mut self.misses);
        let reads = core::mem::take(&mut self.reads);
        let waits = core::mem::take(&mut self.waits);
        for (((((op, count, steps), early), misses), reads), waits) in self.kinds.drain(..).zip(early).zip(misses).zip(reads).zip(waits) {
            if count == 0 {
                continue;
            }
            let mut line = alloc::format!("[{name}] times, {} x{count}:", op_name(op));
            for (step, total) in steps.iter().enumerate() {
                let tenths = total / 100 / count;
                line.push_str(&alloc::format!(" {} {}.{}", STEP_NAMES[step], tenths / 10, tenths % 10));
                line.push(if step + 1 < STEPS { ',' } else { ' ' });
            }
            let tenths = misses * 10 / count;
            let all = reads * 10 / count;
            println!(
                "{line}us each; {early} answered before a commit of what was held; {}.{} blocks read each, {}.{} of them from the disk",
                all / 10,
                all % 10,
                tenths / 10,
                tenths % 10
            );
            // The disk's waits within those steps, per request served:
            // microseconds, and requests to the driver (tenths).
            let mut line = alloc::format!("[{name}] times, {} x{count}, the disk:", op_name(op));
            for (kind, (waited, requests)) in ["read", "write", "flush", "discard"].iter().zip(waits) {
                let tenths = waited / 100 / count;
                let per = requests * 10 / count;
                line.push_str(&alloc::format!(" {kind} {}.{} us ({}.{})", tenths / 10, tenths % 10, per / 10, per % 10));
            }
            println!("{line}");
        }
        self.count = 0;
    }
}

/// A request's operation, by name, for the times.
fn op_name(op: u8) -> &'static str {
    match op {
        CLOSED => "CLOSE",
        protocol::STAT => "STAT",
        protocol::READ => "READ",
        protocol::WRITE => "WRITE",
        protocol::TRUNCATE => "TRUNCATE",
        protocol::REMOVE => "REMOVE",
        protocol::OPEN => "OPEN",
        protocol::LIST => "LIST",
        protocol::RENAME => "RENAME",
        protocol::MKDIR => "MKDIR",
        _ => "OTHER",
    }
}

fn port() -> Handle {
    PORT.load(core::sync::atomic::Ordering::Relaxed)
}

/// `channel` bound (again) under `key`, to hear when it has a message.
fn bind(channel: Handle, key: u64) {
    let _ = taaj::port_bind(port(), channel, key, abi::wait::READY);
}

/// Serves `store` until nobody holds the other end of `requests`: the
/// root, open to change; `look`, if given, the root open to read only.
/// `name` is how this service signs what it prints. Returns the exit
/// code.
///
/// Group commits (J71). Once a channel is ready, every request already
/// waiting - on any channel, up to GROUP_MAX - is served before any is
/// answered, with the store holding: their changes go to the disk in
/// one commit, and the answers go out after it, so an answer still
/// means "on the disk". A program alone never waits for a group: its
/// next request comes only after its answer, and a group of one is a
/// commit of one, as before. Many programs at once share commits, and
/// each costs the disk far less (journal entry 226).
// (dev's: fs serves through serve_extra, K109. Each program that takes
// this file in uses one or the other.)
#[allow(dead_code)]
pub fn serve<S: Store>(name: &str, store: &mut S, requests: Handle, look: Option<Handle>) -> i64 {
    serve_extra(name, store, requests, look, None, None, false)
}

/// `serve`, holding suspends (fs-suspend-1): before each, what is held
/// is committed and the device flushed, then Ready (`fileserver::power`).
/// The file service's, for its disk. `find_power` makes a
/// `taaj::power_watch` channel and sends `power_hold` on it; power.watch
/// is served by init only after the services it starts early - the file
/// service among them - so it is asked again once a second (POWER_TRY),
/// up to POWER_TRIES times, until it is there.
///
/// And `extra`'s channels served on the same loop (K109: the system
/// disk's lock, `files.unlock` and `files.slots`).
///
/// `test_requests`: whether the tests' CRASH and STALL are answered, on
/// the root's channel only (`Nodes::test_requests`) - the file service's
/// choice; `serve`'s services (/dev, /system, /proc, /mnt) never.
pub fn serve_extra<'a, S: Store>(
    name: &'a str,
    store: &'a mut S,
    requests: Handle,
    look: Option<Handle>,
    find_power: Option<fn() -> Option<Handle>>,
    extra: Option<&'a mut dyn Extra<S>>,
    test_requests: bool,
) -> i64 {
    // The disk's commit as the last one left it, and its intent log made
    // again (fs-meta-1) - before anything here changes the disk:
    // `Nodes::new` lets go of files removed while open, each a commit of
    // its own, past which neither HELD_MARK nor the log could be read.
    let start_generation = store.committed_generation();
    // The lost-writes epoch (swap-restart-2), decided and kept before
    // anything here commits: the intent log's replay and `Nodes::new`
    // move the disk past HELD_MARK's number, after which a start that
    // died here would leave the next one nothing that says writes were
    // lost (the review of swap-restart-2).
    let early = taaj::hold::Hold::find().map(|hold| epoch_at_start(store, name, &hold, start_generation));
    let log_left = taaj::hold::Hold::find().map_or(LogLeft::Unknown, |hold| intents_taken_back(store, name, &hold));
    let mut nodes = Nodes::new(store);
    nodes.test_requests = test_requests;
    let times = Times::new(store.stat(TIMES_FILE).is_ok());
    let defer = store.stat(NO_DEFER_FILE).is_err();
    let removes_floor = if store.stat(HOLD_REMOVES_FILE).is_ok() {
        println!("[{name}] a removal held however little is free ({HOLD_REMOVES_FILE} is there)");
        0
    } else {
        REMOVE_HELD_FREE
    };
    if !defer {
        println!("[{name}] files made by OPEN and writes answered only after their commit ({NO_DEFER_FILE} is there)");
    } else if store.defers_writes() {
        println!("[{name}] writes held up to {} ms, committed sooner by fsync, sync or any other change", DEFER_TICKS * 1000 / abi::TICKS_PER_SECOND);
    }
    if times.on {
        // A clock read is a system call: what each step's number has in
        // it besides the step.
        let start = taaj::monotonic_ns();
        for _ in 0..1000 {
            core::hint::black_box(taaj::monotonic_ns());
        }
        let read = (taaj::monotonic_ns() - start) / 1000;
        println!("[{name}] times: on ({TIMES_FILE} is there) - a line per kind of request every {TIMES_EVERY}; a clock read costs {read} ns");
    }
    let mut service = Service {
        name,
        extra,
        times,
        power: None,
        must_commit: false,
        made: false,
        wrote: false,
        removed_held: false,
        // Not while the lost-writes epoch is not kept (swap-restart-2).
        defer: defer && !EPOCH_UNKEPT.load(core::sync::atomic::Ordering::Relaxed),
        defer_wanted: defer,
        removes_floor,
        unsaved: fileserver::writeback::Unsaved::new(),
        lost: alloc::collections::BTreeSet::new(),
        write_through_until: 0,
        marked: None,
        store,
        nodes,
        requests,
        look,
        streams: Vec::new(),
        opened: Vec::new(),
        closing: Vec::new(),
        watchers: Watchers::new(),
        lives: Vec::new(),
        crashes: None,
        hold: taaj::hold::Hold::find(),
        maps: Maps::new(),
        pagers: Pagers::new(),
        shared: fileserver::shared::Shared::new(taaj::page_size()),
        pinned: false,
        all_seen: 0,
        shared_touch: None,
        linger_tried: 0,
        // Watching starts once the port is there, below.
        keep: CacheKeep::none(),
        shm: (name == "fs").then(|| fileserver::shm::Shared::new(fileserver::shm::TOTAL_DEFAULT, taaj::page_size())),
        message: [0u8; MESSAGE_MAX],
        reply: [0u8; MESSAGE_MAX],
        scrub: None,
        trim: None,
        locks: Locks::new(),
        lock_waiters: Vec::new(),
        sessions: Vec::new(),
        next_session: 1,
        unheld: Vec::new(),
        ports: fileserver::sockets::Ports::new(),
        rings: Vec::new(),
        turns: fileserver::rings::Turns::new(),
        ring_answers: Vec::new(),
        owed: fileserver::held::Owed::new(),
        young: fileserver::held::Young::new(),
    };
    // With a hold, the nodes a rename or remove moves are noted, and only
    // those kept again (hold-rekeep-1).
    if service.hold.is_some() {
        service.nodes.track_moves();
    }
    // The record of requests that crashed this service (K148): whether
    // the last process died serving one.
    if let Some((crashes, died)) = taaj::crash_record() {
        if let Some((hash, deaths)) = died {
            let refused = if deaths >= servicefile::crashes::REFUSED_AFTER { ": refused from now on" } else { "" };
            let times = if deaths == 1 { alloc::string::String::from("once") } else { alloc::format!("{deaths} times") };
            println!("[{name}] the last one died serving a request ({hash:016x}): {times} now{refused}");
        }
        service.crashes = Some(crashes);
    }

    let Ok(port) = taaj::port_create() else {
        println!("[{name}] no port to wait on");
        return 2;
    };
    PORT.store(port, core::sync::atomic::Ordering::Relaxed);
    bind(requests, REQUESTS);
    service.keep = CacheKeep::new(&*service.store);
    if let Some(look) = look {
        bind(look, LOOK);
    }
    if let Some(extra) = service.extra.as_ref() {
        for (index, &channel) in extra.channels().iter().enumerate() {
            bind(channel, EXTRA | index as u64);
        }
    }
    // What the last process left in the hold (K146), once the port is
    // there to bind them to: its open nodes and watches, served again -
    // the clients never know it was started again. Each is kept anew
    // under its new key.
    if let Some(hold) = service.hold.as_ref() {
        let (mut nodes_back, mut watches_back, mut lost) = (0, 0, 0);
        let (nodes_held, watches_held, lives_held) = (hold.list("node."), hold.list("watch."), hold.list("live."));
        for held in [&nodes_held, &watches_held, &lives_held] {
            ids_past(held);
        }
        // The open nodes whose held changes the service before could not
        // commit (write-batch-1): each owed DiskError at its next fsync.
        // (Kept again, by this service's numbers, once the nodes are back:
        // `keep_lost` - so a stop or a crash before they are told leaves
        // them owed to the next one. LOST_HOLD and HELD_MARK are sent to
        // init directly, never queued with `owed`: no keep of theirs
        // can then be overtaken by an older forget.)
        // Init not answering (its queue full, no answer in time) is not
        // "nothing kept": asked again, and in the end taken as the worst -
        // every open file owed (`unknown`).
        let mut unknown = false;
        // A LOST_HOLD found at all, empty or not: the last one lost writes
        // (an empty one: only writes by path, no open file to tell -
        // swap-restart-2, for the epoch below).
        let mut lost_found = false;
        let lost_before = match taken_retrying(hold, fileserver::writeback::LOST_HOLD) {
            Ok(Some((bytes, handles))) => {
                close_all(&handles);
                lost_found = true;
                fileserver::writeback::lost_from_bytes(&bytes)
            }
            Ok(None) => alloc::collections::BTreeSet::new(),
            Err(_) => {
                unknown = true;
                alloc::collections::BTreeSet::new()
            }
        };
        // This start's own LOST_ALL (`epoch_at_start`), not the last
        // one's: nothing owed by it here.
        let early_lost_all = early.is_some_and(|(_, _, kept)| kept);
        let lost_before = if early_lost_all {
            lost_found = false;
            alloc::collections::BTreeSet::new()
        } else {
            lost_before
        };
        // The service before ended with writes answered and held, and no
        // commit since: any open file may have lost one
        // (`writeback::HELD_MARK`). Let go below, once what it owes is
        // kept as LOST_HOLD.
        let mark = taken_retrying(hold, fileserver::writeback::HELD_MARK);
        let had_mark = !matches!(mark, Ok(None));
        let not_told = unknown || mark.is_err();
        // (Against the commit before `Nodes::new`'s own.) A mark owes
        // nothing once the last one's intent log, clean, made again all
        // it changed (fs-meta-1); LOST_HOLD's, and a mark init did not
        // say, are owed still.
        let crashed_holding = unknown
            || match mark {
                Ok(Some((bytes, handles))) => {
                    close_all(&handles);
                    fileserver::writeback::mark_owes(&bytes, start_generation) && log_left != LogLeft::Clean
                }
                Ok(None) => false,
                Err(_) => true,
            };
        if not_told {
            println!("[{name}] init did not say what the last one left held: every open file is told an error at its next fsync");
        }
        // What is owed kept as "every open file" before the first node is
        // taken back under a new number (swap-restart-1, from the review
        // of its design): until `keep_lost` below keeps the exact list by
        // this service's numbers, a death here left LOST_HOLD naming the
        // old numbers, which the next one no longer finds, and a mark
        // that the commits made at this start (the intent log's, the
        // files removed while open) had made stale - the owed errors
        // lost. Too many owed after such a death, never too few.
        if crashed_holding || lost_found {
            let all = fileserver::writeback::LOST_ALL.to_le_bytes();
            if sent_retrying(|| hold.try_keep(fileserver::writeback::LOST_HOLD, &all, &[])) {
                LOST_ALL_OWED.store(false, core::sync::atomic::Ordering::Relaxed);
            } else {
                println!("[{name}] the files owed a lost write's error could not be kept before they were taken back");
            }
        }
        for name in nodes_held {
            let taken = hold.take(&name);
            forget_held(hold, &mut service.owed, &name);
            let Some((bytes, handles)) = taken else { continue };
            match (service.nodes.restore(service.store, &bytes), &handles[..]) {
                (Some(node), &[channel]) => {
                    let id = next_id();
                    if crashed_holding || fileserver::writeback::held_node_id(&name).is_some_and(|old| fileserver::writeback::owed(&lost_before, old)) {
                        service.lost.insert(id);
                    }
                    keep_node(hold, &mut service.owed, id, &bytes, channel);
                    service.opened.push((channel, node, id));
                    bind(channel, NODE | id);
                    nodes_back += 1;
                }
                (node, _) => {
                    if let Some(node) = node {
                        service.nodes.close(service.store, node);
                    }
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    lost += 1;
                }
            }
        }
        for name in watches_held {
            let taken = hold.take(&name);
            forget_held(hold, &mut service.owed, &name);
            let Some((bytes, handles)) = taken else { continue };
            let key = next_id();
            // A watch through a view (K108) comes back with it.
            match (handles.first().and_then(|&channel| Watcher::restore(service.store, &bytes, channel, key)), &handles[..]) {
                (Some(watcher), &[channel]) => {
                    hold.keep(&alloc::format!("watch.{key}"), &bytes, &[channel]);
                    service.watchers.add(watcher, &mut Channels { hold: service.hold.as_ref() });
                    watches_back += 1;
                }
                _ => {
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    lost += 1;
                }
            }
        }
        // Live queries (J113): asked again. What changed while the
        // service was not there is not told; what changes now is.
        let mut lives_back = 0;
        for name in lives_held {
            let taken = hold.take(&name);
            forget_held(hold, &mut service.owed, &name);
            let Some((bytes, handles)) = taken else { continue };
            let live = Live::restore(service.store, &bytes);
            // The disk cannot say what it finds now (disk-gone-1): left
            // in the hold for the service that can.
            if matches!(live, Some(Err(Status::DiskError))) && !handles.is_empty() {
                hold.keep(&alloc::format!("live.{}", next_id()), &bytes, &handles);
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                continue;
            }
            let live = live.and_then(Result::ok);
            match (live, &handles[..]) {
                (Some(live), &[channel]) => {
                    let key = next_id();
                    hold.keep(&alloc::format!("live.{key}"), &bytes, &[channel]);
                    service.lives.push(Liver { channel, live, key, overflowed: false });
                    lives_back += 1;
                }
                _ => {
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    lost += 1;
                }
            }
        }
        // The listeners' ports (unix-named-1): a socket node's port
        // comes back while the node it was bound for is still there - a
        // socket of the same identity (unix-named-2).
        let mut ports_back = 0;
        for held in hold.list("port.") {
            let taken = hold.take(&held);
            hold.forget(&held);
            let Some((bytes, handles)) = taken else { continue };
            let id = held.rsplit('.').next().and_then(|id| id.parse().ok()).unwrap_or(0);
            let port = match &handles[..] {
                &[channel] => fileserver::sockets::Port::from_bytes(id, &bytes, channel),
                _ => None,
            };
            // Still its client's: the nodes' numbers for the old ones
            // (`Nodes::restored_client`), so a restart gives no client
            // its share of the ports anew.
            let port = port.map(|port| fileserver::sockets::Port { client: service.nodes.restored_client(port.client), ..port });
            let back = port.filter(|port| service.store.socket_identity(&port.path) == Ok(port.node)).and_then(|port| service.ports.restore(port));
            if back.is_some() {
                ports_back += 1;
            } else {
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                lost += 1;
            }
        }
        hold_ports(&mut service.ports, service.hold.as_ref());
        if nodes_back + watches_back + lives_back + ports_back + lost > 0 {
            println!("[{name}] taken back from the last one: {nodes_back} open files and directories, {watches_back} watches, {lives_back} live queries, {ports_back} sockets' ports; {lost} gone");
        }
        // (And this start's own LOST_ALL narrowed - let go if nothing is
        // owed - once the take-back knows.)
        let kept = if lost_found || crashed_holding || early_lost_all {
            let kept = keep_lost(service.name, service.hold.as_ref(), &service.lost);
            if kept {
                LOST_ALL_OWED.store(false, core::sync::atomic::Ordering::Relaxed);
            }
            kept
        } else {
            true
        };
        // The owed kept by this service's numbers first, then the mark let
        // go - only then: a crash between leaves both, which owe the same
        // files; LOST not kept, the mark stays, and owes every open file.
        // Not while this start's epoch is not kept (the second review): the
        // mark may be all that tells the next start writes were lost.
        if had_mark && kept && !EPOCH_UNKEPT.load(core::sync::atomic::Ordering::Relaxed) {
            if let Some(hold) = service.hold.as_ref() {
                if !sent_retrying(|| hold.try_forget(fileserver::writeback::HELD_MARK)) {
                    println!("[{name}] the last one's mark of held writes could not be let go: a crash before this one's first commit would tell its files again");
                }
            }
        }
        if !service.lost.is_empty() && crashed_holding {
            println!("[{name}] the last one ended with writes answered and not committed: they are lost, and its {} open files are each told at their next fsync", service.lost.len());
        } else if !service.lost.is_empty() {
            println!("[{name}] {} open files lost writes the last one could not commit: each told at its next fsync", service.lost.len());
        }
        // Paged objects (k88-restart-1): their programs run on.
        let back = take_back_pagers(name, service.store, &mut service.pagers, hold);
        if back.attached + back.gone + back.ended > 0 {
            println!(
                "[{name}] paged objects taken back from the last one: {} given a new pager, {} whose file's version is gone (SIGBUS for a page not read yet), {} ended meanwhile",
                back.attached, back.gone, back.ended
            );
        }
    }
    // No hold: nothing lives through a restart, nor a record of the
    // epoch - each start is a new one, its own process number
    // (swap-restart-2).
    if service.hold.is_none() && service.store.defers_writes() {
        fileserver::writeback::SYNC_EPOCH.store(taaj::process_id(), core::sync::atomic::Ordering::Relaxed);
    }
    // The power watch (fs-suspend-1), kept in the hold as open files
    // are: a service started again takes back the one it held suspends
    // on - power, which has its HOLD already, sees one watcher, not one
    // more at every start.
    if find_power.is_some() {
        let kept = service.hold.as_ref().and_then(|hold| hold.take(POWER_HOLD)).and_then(|(_, handles)| match handles[..] {
            [watch] => Some(watch),
            _ => {
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                None
            }
        });
        if kept.is_some() {
            println!("[{name}] took back its power watch from the last one");
        }
        service.power = kept.or_else(|| find_power.and_then(|find| find()));
        if let Some(power) = service.power {
            if let Some(hold) = service.hold.as_ref() {
                hold.keep(POWER_HOLD, &[], &[power]);
            }
            bind(power, POWER);
        }
    }
    let mut answers: Vec<Answer> = Vec::new();
    let mut keys = [0u64; 1];
    // Files made by OPEN and not yet committed (smallfiles-3): by when
    // they are, if no request commits them first.
    let mut deferred: Option<u64> = None;
    // When the last request came (j115-commit-2: discards wait for
    // DISCARD_IDLE_TICKS after it).
    let mut quiet_since = taaj::ticks();
    // Power not found yet (fs-suspend-1): when to ask again, and how
    // many more times.
    let mut power_try = (service.power.is_none() && find_power.is_some()).then(|| (taaj::ticks() + POWER_TRY, POWER_TRIES));
    if service.power.is_some() {
        println!("[{name}] holds suspends: what it holds committed and the disk flushed before each");
    }
    loop {
        // Committed by the store itself, outside a group (a version
        // raised, a key slot changed: what is held committed first): the
        // disk's number moved past the mark's and nothing is held -
        // nothing is unsaved any more. (Something held again after such
        // a commit is marked anew: `held_marked`.)
        if service.marked.is_some_and(|kept| service.store.committed_generation() != Some(kept)) && !service.store.holds_changes() {
            held_committed(&mut service);
        }
        // Asked to stop (write-batch-1): SIGTERM - init stopping the
        // service at a switch-off or a reset, for `service stop` or
        // `restart`, or a hibernation's switch-off. Writes are answered
        // before their commit now, so they are committed here - the
        // output streams' bytes taken first - and the disk flushed,
        // before the service ends: a clean stop loses nothing answered.
        // (Only a program that catches SIGTERM - fs - ever gets here; the
        // wait below ends for it.)
        if taaj::stop::asked() {
            // Every open file kept for the next service (fs-pages-1) - and
            // what init's queue had no room for sent again, for up to half
            // a second: the young nodes go in one burst here, while init
            // is busy stopping services (the review).
            keep_all_young(&mut service);
            keeps_out_before_stop(&mut service);
            empty_outputs(service.name, service.store, &mut service.nodes, &mut service.shared, &mut service.streams, &mut service.message);
            // Nothing held: no disk request at all, as an uncaught SIGTERM
            // made none (the review: woken from a suspend to RAM, init asks
            // the file service to stop before the disk's driver is started
            // again, and a flush to a reset device could fail or hang).
            // Every change answered is on the disk already.
            if !service.store.holds_changes() {
                held_committed(&mut service);
                println!("[{name}] stopping: nothing held");
                return STOPPED;
            }
            let start = taaj::monotonic_ns();
            // Committed but not flushed: the commit flushed after its own
            // superblock already, so its writes are not lost - nothing
            // left owed for them (the review's round 3).
            let committed = service.store.commit_held();
            let committed_ok = committed.is_ok();
            if committed_ok {
                held_committed(&mut service);
            }
            match committed.and_then(|()| service.store.sync()) {
                Ok(()) => {
                    held_committed(&mut service);
                    let took = taaj::monotonic_ns() - start;
                    println!("[{name}] stopping: what was held committed and the disk flushed in {}.{:03} ms", took / 1_000_000, took / 1000 % 1000);
                    return STOPPED;
                }
                Err(status) => {
                    println!("[{name}] stopping: cannot write the disk: {}; ending", status.describe());
                    // Committed, the flush after failing: nothing it held
                    // is lost - only what was owed before stays owed.
                    if committed_ok {
                        keep_lost(service.name, service.hold.as_ref(), &service.lost);
                    } else {
                        leave_lost_writes(&mut service);
                    }
                    return STOP_FAILED;
                }
            }
        }
        if let (Some((when, left)), Some(find)) = (power_try, find_power) {
            if taaj::ticks() >= when {
                power_try = match find() {
                    Some(power) => {
                        service.power = Some(power);
                        if let Some(hold) = service.hold.as_ref() {
                            hold.keep(POWER_HOLD, &[], &[power]);
                        }
                        bind(power, POWER);
                        println!("[{name}] holds suspends: what it holds committed and the disk flushed before each");
                        None
                    }
                    None if left > 1 => Some((taaj::ticks() + POWER_TRY, left - 1)),
                    None => {
                        println!("[{name}] power.watch not found in {POWER_TRIES} tries: suspends are not held");
                        None
                    }
                };
            }
        }
        // A lost-writes epoch the start could not keep, tried again
        // (swap-restart-2): once kept, writes are held again and syncs
        // say it.
        if EPOCH_UNKEPT.load(core::sync::atomic::Ordering::Relaxed) {
            if let (Some(hold), Some((epoch, _, _))) = (service.hold.as_ref(), early) {
                // The take-back has run: what is owed is known, so the
                // record is its exact list (empty: writes were lost, no
                // file owed), not "every open file" (the third review).
                let owed_ids: Vec<u64> = service.lost.iter().copied().collect();
                let lost_kept = !LOST_ALL_OWED.load(core::sync::atomic::Ordering::Relaxed)
                    || hold.try_keep(fileserver::writeback::LOST_HOLD, &fileserver::writeback::lost_to_bytes(&owed_ids), &[]).is_ok();
                if lost_kept {
                    LOST_ALL_OWED.store(false, core::sync::atomic::Ordering::Relaxed);
                }
                if lost_kept && hold.try_keep(fileserver::writeback::EPOCH_HOLD, &epoch.to_le_bytes(), &[]).is_ok() {
                    EPOCH_UNKEPT.store(false, core::sync::atomic::Ordering::Relaxed);
                    service.defer = service.defer_wanted;
                    if service.store.defers_writes() {
                        fileserver::writeback::SYNC_EPOCH.store(epoch, core::sync::atomic::Ordering::Relaxed);
                    }
                    // The empty record kept meanwhile let go now that the
                    // epoch is kept (or the exact list kept).
                    keep_lost(service.name, service.hold.as_ref(), &service.lost);
                    println!("[{name}] the lost-writes epoch is kept now: writes held again");
                }
            }
        }
        // Keeps init's queue had no room for, sent again when their time
        // comes - here, whatever the port has (hold-rekeep-1).
        if service.owed.due(taaj::ticks()) {
            flush_keeps(&mut service);
        }
        // And the watches', live queries', ports', paged objects' and the
        // disk key's keeps and forgets it had no room for (keeper-leak-1:
        // `Hold::keep`, `Hold::forget`; one list for the process).
        if let Some(hold) = service.hold.as_ref().filter(|hold| hold.owed_deadline().is_some_and(|when| taaj::ticks() >= when)) {
            hold.flush_owed();
        }
        // Open nodes that have aged kept now (fs-pages-1).
        if service.young.due(taaj::ticks()) {
            let ids = service.young.aged(taaj::ticks());
            keep_young(service.hold.as_ref(), &mut service.owed, &service.nodes, &service.opened, ids);
        }
        if service.store.over() {
            println!("[{name}] the disk answers again: ending, for the next one to use it");
            return 4;
        }
        if let Some(extra) = service.extra.as_mut() {
            extra.between(service.store);
        }
        service.times.start();
        send_inputs(service.store, &mut service.streams, &mut service.message);
        // An input stream that found no room, or has more to send: told
        // when there is room (K64's WRITABLE, through the port).
        for open in service.streams.iter().filter(|open| open.full) {
            let _ = taaj::port_bind(port, open.channel, ROOM | open.id, abi::wait::WRITABLE);
        }
        // A scrub under way (J116) goes on while nothing else is asked:
        // the wait gives up at once, and a step is taken.
        let wait = (service.scrub.is_some() || service.trim.is_some() || service.store.owed_wipe() || service.store.reseal_owed()).then(taaj::ticks);
        // (The top of the loop is counted to the request before.)
        service.times.lap(TOP);
        if service.times.on && service.times.count + 1 >= TIMES_EVERY {
            let idle = |n: usize| IDLE_DISCARDS[n].load(core::sync::atomic::Ordering::Relaxed);
            println!(
                "[{name}] times: {} open files, {} streams, {} watches, {} copies kept; discards while idle: {} steps, {} blocks, {} requests, {} us",
                service.opened.len(),
                service.streams.len(),
                service.watchers.len(),
                service.maps.cache.len(),
                idle(0),
                idle(1),
                idle(2),
                idle(3) / 1000
            );
        }
        service.times.done(name, service.store.cache_counts());
        // The soonest of four: a scrub's or trim's next step (at once),
        // the commit of files made held back (smallfiles-3), a look for
        // power again (fs-suspend-1), and a look at memory for the block
        // cache (j115-9).
        service.keep.arm();
        // Blocks freed waiting to be told (j115-commit-2): once nothing
        // has been asked for DISCARD_IDLE_TICKS, and no file made waits
        // for its commit (that comes first; the step after it).
        let idle = (deferred.is_none() && service.store.discards_waiting()).then(|| quiet_since + DISCARD_IDLE_TICKS);
        // A shared file that lingers, tried again in time (the fifth review).
        // (Or a node of one removed, left to close: the seventh review.)
        let linger = (shared_lingers(&service.shared) || service.shared.closing_left()).then(|| service.linger_tried + LINGER_TICKS);
        // A ring with requests it may take: served next, after a look at
        // whatever else is ready (K251 step 3).
        let any_ready = service.rings.iter().any(|ring| ring.ready);
        // The timed duties due now - files made waiting for their commit,
        // the block cache's look - run here, whatever the port has (power
        // looked for again runs at the top, above). Before, they ran only
        // when the port's wait gave up empty, which a port kept busy never
        // does: the commit of files made waited for ever behind other
        // clients' reads, and with the review's first fix rings waited
        // behind it (the second review of k251-rings-1).
        let now = taaj::ticks();
        let duties_due = deferred.is_some_and(|when| now >= when) || service.keep.look_at.is_some_and(|when| now >= when);
        let before = service.turns.before(any_ready, duties_due);
        if before.duties && run_duties(&mut service, name, &mut deferred, false).is_err() {
            return CANNOT_WRITE;
        }
        let rings_ready = any_ready.then(taaj::ticks);
        let until = wait.into_iter().chain(deferred).chain(power_try.map(|(when, _)| when)).chain(service.keep.look_at).chain(linger).chain(idle).chain(rings_ready).chain(service.owed.deadline()).chain(service.hold.as_ref().and_then(|hold| hold.owed_deadline())).chain(service.young.deadline()).min();
        // A ready ring's turn, once the port has had EVENTS_PER_RING
        // while it waited (the review: served only when the port had
        // nothing, a ring starved while other clients kept it busy).
        let ring_turn = if before.ring { next_ring(&mut service) } else { None };
        // (A SIGTERM ends the wait as a deadline would: `stop::port_wait`.)
        let mut from = match ring_turn.map(|key| Ok(Some(key))).unwrap_or_else(|| taaj::stop::port_wait(port, &mut keys, until).map(|got| got.map(|_| keys[0]))) {
            Ok(Some(key)) => {
                // Asked something (a ring's request too): not idle
                // (j115-commit-2's discards wait for quiet).
                quiet_since = taaj::ticks();
                if any_ready && ring_turn.is_none() {
                    service.turns.event();
                }
                key
            }
            // Woken by SIGTERM: to the stop at the top of the loop, with
            // no step of the idle's before it - a scrub's, a trim's, a
            // deferred commit's are disk requests, and woken from a
            // suspend the disk's driver may not be back yet.
            Ok(None) if taaj::stop::asked() => continue,
            Ok(None) => {
                // No request in time to carry the files made: committed
                // now, on their own - when their time came, or when a
                // scrub's or trim's step ends the wait at once: the files
                // made are committed then too, so a step always runs on a
                // committed volume, as before smallfiles-3 (night-b5's
                // merge). (Or a wake to look for power again, at the top
                // of the loop: fs-suspend-1, night-b13's merge.)
                if run_duties(&mut service, name, &mut deferred, wait.is_some()).is_err() {
                    return CANNOT_WRITE;
                }
                // Its pages written while nothing else comes: committed
                // at once, as a group's.
                if linger.is_some_and(|when| taaj::ticks() >= when) {
                    service.store.hold();
                    shared_lingering(name, service.store, &mut service.nodes, &mut service.shared, &mut service.linger_tried);
                    keep_all_young(&mut service);
                    if let Err(status) = service.store.commit_held() {
                        println!("[{name}] cannot write the disk: {}; ending", status.describe());
                        leave_lost_writes(&mut service);
                        return CANNOT_WRITE;
                    }
                    held_committed(&mut service);
                }
                scrub_step(&mut service);
                trim_step(&mut service);
                reseal_step(&mut service);
                if idle.is_some_and(|when| taaj::ticks() >= when) {
                    idle_discards(&mut service);
                }
                // A ring ready, nothing else: its requests are the
                // group's first (the step above taken first: a ring
                // always ready no longer holds a scrub back).
                match any_ready.then(|| next_ring(&mut service)).flatten() {
                    Some(key) => {
                        quiet_since = taaj::ticks();
                        key
                    }
                    None => continue,
                }
            }
            Err(error) => {
                println!("[{name}] cannot wait: {error:?}");
                return 2;
            }
        };
        service.times.start();

        // The group: this request, and every one already waiting.
        service.store.hold();
        service.must_commit = false;
        service.made = false;
        service.wrote = false;
        let mut stall = None;
        let mut end = None;
        let mut served = 0;
        loop {
            match serve_one(&mut service, from) {
                Served::Answer(answer) => answers.push(answer),
                Served::Nothing => {}
                Served::Stall(answer, ticks) => {
                    answers.push(answer);
                    stall = Some(ticks);
                }
                Served::End => end = Some(0),
                Served::Fail(code) => end = Some(code),
            }
            served += 1;
            if stall.is_some() || end.is_some() || served >= GROUP_MAX {
                break;
            }
            // Requests waiting share this group's commit. With nothing
            // held there is no commit to share: answered now, without the
            // look - a system call, 17 us under KVM (smallfiles-2). The
            // next ones are the next group's, served as soon.
            // (Nor where this group has nothing of its own to commit:
            // only reads - whatever the store says it may hold, /dev and
            // memory saying yes - or only files made while they may wait
            // (the default; not with etc/fs-no-defer). A change, or a file made while they may
            // not, looks - smallfiles-3.)
            let commits = service.must_commit || (service.made && !service.defer);
            if !commits || !service.store.holds_changes() {
                break;
            }
            // The next in the group: a ready ring's turn, the port's next
            // event, or - the port having none - a ready ring (the review
            // of k251-rings-1: rings and port in turn here too).
            let any_ready = service.rings.iter().any(|ring| ring.ready);
            let turn = if service.turns.ring_first(any_ready) { next_ring(&mut service) } else { None };
            let next = match turn {
                Some(key) => Some(key),
                None => {
                    let more = taaj::port_wait(port, &mut keys, Some(taaj::ticks()));
                    service.times.lap(POLL);
                    match more {
                        Ok(Some(_)) => {
                            if any_ready {
                                service.turns.event();
                            }
                            Some(keys[0])
                        }
                        _ if any_ready => next_ring(&mut service),
                        _ => None,
                    }
                }
            };
            match next {
                Some(key) => from = key,
                None => break,
            }
        }
        // (A group of more than one: the steps after it are counted to
        // its last request.)

        // Only files made, empty, by OPEN (smallfiles-3), and plain writes
        // (write-batch-1): answered now, committed with the next change,
        // at the next fsync, or when DEFER_TICKS have passed since the
        // first of them - POSIX promises no more of a write until fsync,
        // and Linux keeps no more without one. A crash before loses what
        // was written since the last commit, whole requests from the end,
        // never part of one (copy-on-write: `fileserver::writeback`).
        // Not when what is held has grown past `writeback::HELD_MOST`, or
        // the space left: committed now, the writer waiting for it.
        // (Only where a change is held, now or before and still: a store
        // that holds nothing, or says it might - /dev, memory - answers
        // as before.)
        let may_wait = service.defer
            && taaj::ticks() >= service.write_through_until
            && !service.must_commit
            && (service.made || service.wrote || deferred.is_some())
            && service.store.holds_changes()
            && stall.is_none()
            && end.is_none()
            && !fileserver::writeback::must_commit_now(service.store.held_bytes(), service.store.free_for_writes())
            // The mark kept before any answer goes: else committed now.
            && held_marked(&mut service)
            // And what the answers say published in the intent log
            // (fs-meta-1). A window the log cannot hold (too big, or a
            // change it does not take) is answered early as before it -
            // a crash then owes every open file an error, HELD_MARK's -
            // but not one with a REMOVE in it: committed now.
            && (service.store.intents().map_or(true, |log| log.publish()) || !service.removed_held);
        if may_wait {
            service.times.answered_early = true;
            service.times.lap(COMMIT);
            for answer in answers.drain(..) {
                answer.send();
            }
            send_ring_answers(&mut service, None);
            close_after_answers(&mut service.closing);
            service.times.lap(SEND);
            // The watches are told once it is on the disk; the MAP cache
            // forgets what changed now.
            service.maps.forget_changed(&service.nodes);
            deferred.get_or_insert(taaj::ticks() + DEFER_TICKS);
            service.times.lap(UPKEEP);
            continue;
        }
        // Every young open node kept first (fs-pages-1): its program may
        // count on what it asked surviving a restart from here on. Only
        // where there is a commit to make (fs-meta-1): a group of reads,
        // opens and closes alone commits nothing, and keeping its nodes
        // there sent init a keep for every OPEN and a forget for every
        // close - what Young is for not sending.
        // (Or the service ending: kept before it stops.)
        let commits = service.must_commit || service.made || service.wrote || deferred.is_some() || service.store.held_bytes() > 0 || end.is_some();
        deferred = None;
        if commits {
            keep_all_young(&mut service);
        }
        // On the disk, then answered.
        let committed = service.store.commit_held();
        service.times.lap(COMMIT);
        if let Err(status) = committed {
            // Every answer said what its request did, and none of it is
            // on the disk: each is told so instead. What this service
            // keeps in memory - the open files' paths, renamed with the
            // tree - is no longer what the disk holds, so it ends, and
            // init starts it again from what the disk does hold.
            println!("[{name}] cannot write the disk: {}; {} requests answered with that, and ending", status.describe(), answers.len());
            for answer in answers.drain(..) {
                answer.refuse(status);
            }
            send_ring_answers(&mut service, Some(status));
            close_after_answers(&mut service.closing);
            leave_lost_writes(&mut service);
            return CANNOT_WRITE;
        }
        held_committed(&mut service);
        for answer in answers.drain(..) {
            answer.send();
        }
        send_ring_answers(&mut service, None);
        close_after_answers(&mut service.closing);
        service.times.lap(SEND);
        // And the watches told what changed: on the disk, and answered.
        // The MAP cache told first: what it keeps of them goes; and all
        // of it, if memory runs low.
        service.maps.forget_changed(&service.nodes);
        service.maps.give_back_if_short();
        // Parked objects let go too, if memory runs low (fs-bulk-2): their
        // pages are clean, and go back as their objects do.
        if service.shared.parked_count() > 0 && !service.maps.may_keep() {
            while shared_unpark_oldest(&mut service.shared) {}
        }
        if service.keep.limited {
            service.keep.batches += 1;
            if service.keep.batches >= CACHE_LOOK_BATCHES {
                service.keep.look(name, service.store);
            }
        }
        let changes = service.nodes.take_changes();
        service.maps.seen = 0;
        service.watchers.tell(&changes, &mut Channels { hold: service.hold.as_ref() });
        tell_lives(&mut service.lives, service.store, &changes, service.hold.as_ref());
        service.times.lap(UPKEEP);
        if let Some(code) = end {
            if code == EXTRA_END {
                // Served on by the caller, on a port of the next loop's:
                // this one's goes, with every binding on it.
                let _ = taaj::close(port);
            }
            return code;
        }
        // A scrub goes on between groups too: a service kept busy still
        // finishes it. So does a trim.
        scrub_step(&mut service);
        trim_step(&mut service);
        reseal_step(&mut service);
        // The test of a service that stops answering: answered - so
        // the one who asked is not the one kept waiting - then silence.
        if let Some(ticks) = stall {
            println!("[{name}] asked to stall: answering nothing for {ticks} ticks");
            taaj::sleep(ticks);
            println!("[{name}] answering again");
        }
    }
}

/// A ring for open node `node`'s requests, its doorbell `doorbell`
/// (K251 step 3): the memory made, mapped and given - the object to send
/// with the answer - or why not. The doorbell is the ring's from here on.
fn make_ring(rings: &mut Vec<Ringed>, node: u64, doorbell: Handle) -> Result<Handle, Status> {
    use fileserver::rings::{admit, Served as RingServed, MEMORY};
    // One a node, RINGS_MAX in all (the review: one client took them all).
    admit(rings.iter().map(|ring| ring.node), node)?;
    let memory = taaj::memory_create(MEMORY as u64).map_err(|_| Status::Full)?;
    let Ok(base) = taaj::memory_map(memory, true) else {
        let _ = taaj::close(memory);
        return Err(Status::Full);
    };
    // SAFETY: the mapping is MEMORY bytes, page-aligned, zeroed as made,
    // and kept until the `Ringed` drops; the client's `Client` is the one
    // other user - the object goes to it alone, on its own channel.
    let Some(served) = (unsafe { RingServed::new(base) }) else {
        let _ = taaj::memory_unmap(base);
        let _ = taaj::close(memory);
        return Err(Status::Full);
    };
    let id = next_id() & 0xFFFF_FFFF;
    // A doorbell that is not a channel's receiving end cannot be bound:
    // refused, holding no ring's place (the review of k251-rings-1).
    if taaj::port_bind(port(), doorbell, RING | id, abi::wait::READY).is_err() {
        let _ = taaj::memory_unmap(base);
        let _ = taaj::close(memory);
        return Err(Status::BadRequest);
    }
    rings.push(Ringed { id, node, doorbell, base, served, ready: false });
    Ok(memory)
}

/// The timed duties, each if due: the files made held back committed
/// (smallfiles-3) - when their time came, or at once with `force` (a
/// scrub's or trim's step to come) - and the block cache's look
/// (j115-9). Err once the disk cannot be written: said, and the service
/// ends (CANNOT_WRITE).
fn run_duties<S: Store>(service: &mut Service<'_, S>, name: &str, deferred: &mut Option<u64>, force: bool) -> Result<(), ()> {
    if deferred.is_some_and(|when| force || taaj::ticks() >= when) {
        *deferred = None;
        // Young open nodes kept first, as before any commit (fs-pages-1).
        keep_all_young(service);
        if let Err(status) = service.store.commit_held() {
            println!("[{name}] cannot write the disk: {}; files made and writes answered are lost, and ending", status.describe());
            leave_lost_writes(service);
            return Err(());
        }
        held_committed(service);
        let changes = service.nodes.take_changes();
        service.maps.seen = 0;
        service.watchers.tell(&changes, &mut Channels { hold: service.hold.as_ref() });
        // The live queries too, as after a group's commit (J113;
        // smallfiles-3's commit on its own predates them).
        tell_lives(&mut service.lives, service.store, &changes, service.hold.as_ref());
    }
    if service.keep.look_at.is_some_and(|when| taaj::ticks() >= when) {
        service.keep.look(name, service.store);
    }
    Ok(())
}

/// The next ready ring's key, round from the last served
/// (`fileserver::rings::Turns`); None if none is ready.
fn next_ring<S: Store>(service: &mut Service<'_, S>) -> Option<u64> {
    let ready: Vec<bool> = service.rings.iter().map(|ring| ring.ready).collect();
    let index = service.turns.pick(&ready)?;
    Some(RING | service.rings[index].id)
}

/// One ring's turn (K251 step 3): its doorbells taken, the answers that
/// waited for room written, and up to TAKE_MAX of its requests served -
/// their answers kept with the group's (`ring_answers`). A doorbell
/// closed, the node gone or the ring broken: the ring goes.
fn serve_ring<S: Store>(service: &mut Service<S>, id: u64) -> Served {
    use fileserver::rings::{Taken, REFUSED, TAKE_MAX};
    let Some(index) = service.rings.iter().position(|ring| ring.id == id) else {
        return Served::Nothing;
    };
    let doorbell = service.rings[index].doorbell;
    // Its bytes taken, at most DRAIN_MAX (the review: a client ringing
    // without end kept the service here) - what is left posts again at
    // the bind below. Anything else - its client closed it, or sent what
    // a doorbell is not - and the ring goes.
    let gone = fileserver::rings::drain(|| match taaj::poll(&[doorbell]) {
        Ok(Some(_)) => {
            let mut bytes = [0u8; 8];
            match taaj::receive(doorbell, &mut bytes, &mut []) {
                Ok(_) => fileserver::rings::Rang::Byte,
                Err(_) => fileserver::rings::Rang::Gone,
            }
        }
        _ => fileserver::rings::Rang::Empty,
    })
    .is_err();
    let node = service.opened.iter().find(|&&(_, _, opened)| opened == service.rings[index].node).map(|&(_, node, _)| node);
    let Some(node) = node.filter(|_| !gone) else {
        service.rings.swap_remove(index);
        return Served::Nothing;
    };
    let open_id = service.rings[index].node;
    match service.rings[index].served.flush() {
        Ok(true) => {
            taaj::futex_wake_shared(service.rings[index].served.wake_word(), 1);
        }
        Ok(false) => {}
        Err(_) => {
            service.rings.swap_remove(index);
            return Served::Nothing;
        }
    }
    // Output streams emptied into their files first, as before any
    // request (`serve_request`).
    empty_outputs(service.name, service.store, &mut service.nodes, &mut service.shared, &mut service.streams, &mut service.message);
    let mut took = 0;
    while took < TAKE_MAX {
        match service.rings[index].served.take(&mut service.message) {
            Ok(Some(Taken::Serve { tag, length })) => {
                let answer = serve_ring_request(service, node, open_id, length);
                service.ring_answers.push((id, tag, answer));
            }
            Ok(Some(Taken::Refused { tag })) => service.ring_answers.push((id, tag, REFUSED.to_vec())),
            Ok(None) => break,
            Err(_) => {
                service.rings.swap_remove(index);
                service.ring_answers.retain(|&(ring, _, _)| ring != id);
                return Served::Nothing;
            }
        }
        took += 1;
    }
    let ring = &mut service.rings[index];
    // More than a turn's: served again at the next turn. Else asleep -
    // its client rings for the next - unless one came meanwhile.
    ring.ready = ring.served.after_turn();
    bind(doorbell, RING | id);
    Served::Nothing
}

/// One request from a ring, its `length` bytes in `service.message`,
/// served on open node `node` as the same request in place on its
/// channel is (`serve_request`'s last steps): its answer.
fn serve_ring_request<S: Store>(service: &mut Service<S>, node: NodeId, open_id: u64, length: usize) -> Vec<u8> {
    // Judged as the same request on the node's channel (write-batch-1).
    let logged = removes_held(&mut *service.store, service.removes_floor);
    let judged = fileserver::rings::judge_logged(&service.message[..length], logged);
    if judged != fileserver::rings::judge(&service.message[..length]) {
        service.removed_held = true;
    }
    match judged {
        Commit::Now => service.must_commit = true,
        Commit::Defer if service.defer && service.store.defers_writes() => {
            service.wrote = true;
            let path = Request::decode(&service.message[..length]).and_then(|request| service.nodes.resolve(node, request.name).ok()).map(|(path, _)| path);
            service.unsaved.wrote_node(open_id, path.as_deref());
        }
        Commit::Defer => service.must_commit = true,
        Commit::No => {}
    }
    service.times.op = service.message[0];
    // A request this service died serving twice is refused (K148).
    if let Some(crashes) = service.crashes.as_mut() {
        if crashes.begin(&service.message[..length]).is_err() {
            return alloc::vec![Status::Poisoned as u8];
        }
    }
    // As on a channel (`serve_request`, stack-night-2: k251-rings-1's
    // rings beside j79-shared-1 and unix-named-1, which neither knew of):
    // a file mapped shared has what its mappings wrote put in first, and
    // an fsync's write-back error told once, unserved; what the request
    // changed goes into the mappings after it. Its key is the open
    // node's the ring is on (`open_id`), as `serve_request`'s `key`.
    let name = service.name;
    let (touch, sync_refused) = shared_before(name, &mut *service.store, &service.nodes, &mut service.shared, node, Some(open_id), &service.message[..length]);
    // A write the service before could not commit, told at this fsync
    // (write-batch-1), as a ring's own channel tells it.
    let told = if sync_refused.is_none() { lost_write_told(&mut service.lost, open_id, &service.message[..length]) } else { None };
    if told.is_some() {
        keep_lost(service.name, service.hold.as_ref(), &service.lost);
    }
    let sync_refused = sync_refused.or(told);
    if let Some(status) = sync_refused {
        if let Some(crashes) = service.crashes.as_mut() {
            crashes.end();
        }
        return alloc::vec![status as u8];
    }
    // A socket node's port goes with a remove, and follows a rename
    // (unix-named-1), as on a channel.
    let moving = match Request::decode(&service.message[..length]) {
        Some(request) if !service.ports.is_empty() && matches!(request.op, protocol::REMOVE | protocol::RENAME) => {
            let to = (request.op == protocol::RENAME).then(|| core::str::from_utf8(request.data).ok().and_then(|to| service.nodes.resolve(node, to).ok())).flatten();
            service.nodes.resolve(node, request.name).ok().map(|(from, _)| (from, to.map(|(to, _)| to)))
        }
        _ => None,
    };
    // DROP_CACHE as on a channel (followups-1): the copies kept for MAP
    // go with the block cache. (A ring refuses it today, `rings::takes`;
    // this keeps the two paths one should it ever take it.)
    let dropping = drop_cache_begin(&service.message[..length]);
    let answered = service.nodes.serve(&mut *service.store, node, &service.message[..length], &mut service.reply);
    let answered = drop_cache_finish(dropping, &mut service.maps, &mut service.reply, answered);
    if let (Some((from, to)), true) = (moving, service.reply[0] == Status::Ok as u8) {
        let closing = match to {
            Some(to) => service.ports.renamed(&from, &to),
            None => service.ports.removed(&from),
        };
        if let Some(port) = closing {
            let _ = taaj::close(port);
        }
        hold_ports(&mut service.ports, service.hold.as_ref());
    }
    if let Some(touch) = touch {
        shared_after(name, &mut *service.store, &service.nodes, &mut service.shared, touch);
    } else if !service.shared.is_empty() {
        shared_follow(&service.nodes, &mut service.shared);
    }
    if !service.shared.is_empty() {
        shared_retry(name, &mut *service.store, &service.nodes, &mut service.shared);
        shared_lingering(name, &mut *service.store, &mut service.nodes, &mut service.shared, &mut service.linger_tried);
    }
    // A rename or a remove may have moved open nodes (K146): those it
    // moved are kept again (hold-rekeep-1).
    rekeep_moved(service.hold.as_ref(), &mut service.owed, &mut service.nodes, &service.opened, &service.young);
    if let Some(crashes) = service.crashes.as_mut() {
        crashes.end();
    }
    service.reply[..answered].to_vec()
}

/// Before writes are answered and left held: `writeback::HELD_MARK`
/// kept, once a held window, with the disk's last commit - for a service
/// after this one, if this one ends before their commit. False if it
/// could not be kept (init's queue full): the writes are then committed
/// before their answers, as a mark nobody has must never stand for them.
/// True with no hold (a service with no init: nothing comes after it).
///
/// A mark kept before stands only while the disk is still at its commit:
/// once the store committed by itself (a version raised by a write, a
/// key slot changed), what is held now came after that commit, and a
/// new mark is kept for it.
fn held_marked<S: Store>(service: &mut Service<'_, S>) -> bool {
    if service.unsaved.is_empty() && !service.store.holds_changes() {
        return true;
    }
    let Some(hold) = service.hold.as_ref() else { return true };
    // A store with no commit number holds no answered write that needs a
    // mark - only one that defers writes does (TaajFS): files made by
    // OPEN wait on the others as before.
    let Some(generation) = service.store.committed_generation() else { return !service.store.defers_writes() };
    if service.marked == Some(generation) {
        return true;
    }
    if hold.try_keep(fileserver::writeback::HELD_MARK, &fileserver::writeback::mark_bytes(generation), &[]).is_err() {
        return false;
    }
    service.marked = Some(generation);
    true
}

/// What was held is committed: nothing is unsaved, and the mark is stale
/// by itself (its commit number is behind the disk's) - no message.
fn held_committed<S: Store>(service: &mut Service<'_, S>) {
    service.unsaved.committed();
    service.marked = None;
    service.removed_held = false;
    // On the disk: the intent log empty again (fs-meta-1).
    if let Some(generation) = service.store.committed_generation() {
        if let Some(log) = service.store.intents() {
            log.begin(generation);
        }
    }
}

/// An intent log's memory object (fs-meta-1, `fileserver::intent`), read
/// and written with MEMORY_READ and MEMORY_WRITE - never mapped.
struct LogMemory {
    memory: Handle,
    size: u64,
}

impl fileserver::intent::Memory for LogMemory {
    fn write(&mut self, offset: u64, bytes: &[u8]) -> bool {
        let mut done = 0;
        while done < bytes.len() {
            let piece = (bytes.len() - done).min(abi::MEMORY_COPY_MAX as usize);
            if taaj::memory_write(self.memory, offset + done as u64, &bytes[done..done + piece]).is_err() {
                return false;
            }
            done += piece;
        }
        true
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> bool {
        let mut done = 0;
        while done < out.len() {
            let piece = (out.len() - done).min(abi::MEMORY_COPY_MAX as usize);
            if taaj::memory_read(self.memory, offset + done as u64, &mut out[done..done + piece]).is_err() {
                return false;
            }
            done += piece;
        }
        true
    }
    fn size(&self) -> u64 {
        self.size
    }
}

impl Drop for LogMemory {
    fn drop(&mut self) {
        let _ = taaj::close(self.memory);
    }
}

/// Whether a REMOVE may be held (fs-meta-1): with an intent log to make
/// it again, and room to spare - a removed file's blocks are free only
/// once committed, so a write after it on a nearly full disk could be
/// refused for room the commit would give back.
fn removes_held<S: Store>(store: &mut S, floor: u64) -> bool {
    store.free_for_writes() >= floor && store.intents().is_some()
}

/// The room a held REMOVE leaves free at least (`removes_held`).
const REMOVE_HELD_FREE: u64 = 4 * fileserver::writeback::HELD_MOST;

/// What the last service's intent log made again (`intents_taken_back`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LogLeft {
    /// Everything it changed since its last commit, made again.
    Clean,
    /// What it published, made again; a change after it not.
    Dirty,
    /// Not known: no log, or one that could not be read or made again.
    Unknown,
}

/// The intent log (fs-meta-1): the last service's taken back from the
/// hold - what it published for the disk's commit made again on the
/// store and committed - and a new one, empty, kept in the hold in its
/// place and given to the store. A log init did not say it holds is not
/// made again, but replaced all the same: never one this service did not
/// write read by the next. With no log (a store with no commit numbers,
/// or that does not hold writes; init not keeping it), removes are
/// committed at once, as before.
fn intents_taken_back<S: Store>(store: &mut S, name: &str, hold: &taaj::hold::Hold) -> LogLeft {
    let Some(generation) = store.committed_generation().filter(|_| store.defers_writes()) else {
        return LogLeft::Unknown;
    };
    let mut found = LogLeft::Unknown;
    match taken_retrying(hold, fileserver::intent::HOLD) {
        Ok(Some((_, handles))) => {
            let mut handles = handles.into_iter();
            let memory = handles.next();
            close_all(&handles.collect::<Vec<_>>());
            // (Dropped at the end: closed.)
            let memory = memory.map(|memory| LogMemory { memory, size: taaj::memory_size(memory).unwrap_or(0) });
            if let Some(left) = memory.as_ref().and_then(|memory| fileserver::intent::left(memory, generation)) {
                let count = left.records.len();
                let removals = left.records.iter().filter(|record| record.op == fileserver::intent::Op::Remove).count();
                store.hold();
                let made = fileserver::intent::replay(store, &left.records);
                // What was made again, all or the first part, committed
                // now: a prefix of what was answered, as a power cut
                // leaves; a part not made is owed as lost.
                match made.and_then(|()| store.commit_held()) {
                    Ok(()) => {
                        if count > 0 {
                            println!("[{name}] made again from the last one's intent log: {count} changes it answered, {removals} of them removals");
                        }
                        found = if left.dirty { LogLeft::Dirty } else { LogLeft::Clean };
                    }
                    Err(status) => {
                        let _ = store.commit_held();
                        println!("[{name}] the last one's intent log could not be made again: {}", status.describe());
                    }
                }
            }
        }
        Ok(None) => {}
        Err(_) => println!("[{name}] init did not say whether it keeps an intent log: a new one in its place"),
    }
    let generation = store.committed_generation().unwrap_or(generation);
    let Ok(memory) = taaj::memory_create(fileserver::intent::BYTES) else {
        let _ = sent_retrying(|| hold.try_keep(fileserver::intent::HOLD, &[], &[]));
        return found;
    };
    let memory = LogMemory { memory, size: fileserver::intent::BYTES };
    // The new log in the hold - whatever was kept under its name let go -
    // before any change is logged in it.
    // (try_keep sends copies of its own.)
    let kept = sent_retrying(|| hold.try_keep(fileserver::intent::HOLD, &[], &[memory.memory]));
    let log = fileserver::intent::Log::new(alloc::boxed::Box::new(memory), generation);
    if kept {
        store.set_intents(Some(log));
    } else {
        // Not to be read by the next one: the old one let go if init
        // takes this, and no log used.
        let _ = sent_retrying(|| hold.try_keep(fileserver::intent::HOLD, &[], &[]));
        println!("[{name}] the intent log could not be kept: removes are committed at once, as before");
    }
    found
}

/// `Hold::take_answered`, asked again as `sent_retrying` sends while
/// the failure is a quick one - the request not sent (init's queue
/// full), or init could not ask (FAILED) - but not after no answer in
/// time (10 s each: the watchdog would not wait). Err only if init never
/// said whether anything is kept under `name`.
fn taken_retrying(hold: &taaj::hold::Hold, name: &str) -> Result<Option<(Vec<u8>, Vec<Handle>)>, Error> {
    let mut last = Error::QueueFull;
    for _ in 0..50 {
        match hold.take_answered(name) {
            Ok(taken) => return Ok(taken),
            Err(error) if fileserver::held::for_room(error) || error == Error::InvalidArgument => last = error,
            Err(error) => return Err(error),
        }
        taaj::sleep(1);
    }
    Err(last)
}

/// A message to init that may find its queue full (`held::for_room`),
/// sent again, a tick apart, for up to half a second: the records of
/// lost writes must not be left behind or out of date.
fn sent_retrying(send: impl Fn() -> Result<(), Error>) -> bool {
    for _ in 0..50 {
        match send() {
            Ok(()) => return true,
            Err(error) if fileserver::held::for_room(error) => taaj::sleep(1),
            Err(_) => return false,
        }
    }
    false
}

/// The open nodes still owed a lost write's error (`service.lost`) kept
/// in the hold under `writeback::LOST_HOLD` by their numbers here, or
/// let go once none is: a service after this one - stopped, crashed -
/// still owes them (write-batch-1).
fn keep_lost(name: &str, hold: Option<&taaj::hold::Hold>, lost: &alloc::collections::BTreeSet<u64>) -> bool {
    let Some(hold) = hold else { return true };
    let ids: Vec<u64> = lost.iter().copied().collect();
    let sent = sent_retrying(|| {
        // While this start's epoch is not kept (swap-restart-2), a record
        // stays, empty, never forgotten: the next start must find that
        // writes were lost, and make a new epoch.
        if ids.is_empty() && !EPOCH_UNKEPT.load(core::sync::atomic::Ordering::Relaxed) {
            hold.try_forget(fileserver::writeback::LOST_HOLD)
        } else {
            hold.try_keep(fileserver::writeback::LOST_HOLD, &fileserver::writeback::lost_to_bytes(&ids), &[])
        }
    });
    if !sent {
        println!("[{name}] the files owed a lost write's error could not be kept for a next service");
    }
    sent
}

/// Whether this start's lost-writes epoch could not be kept yet
/// (swap-restart-2, `epoch_at_start`): until it is, writes are answered
/// after their commit, syncs say no epoch, and LOST_HOLD is never let go.
static EPOCH_UNKEPT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// LOST_HOLD's "every open file" that `epoch_at_start` could not keep,
/// owed with the epoch.
static LOST_ALL_OWED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// This start's lost-writes epoch (swap-restart-2): a new one - this
/// process's number - if the last one ended with writes answered and
/// lost (HELD_MARK owing by the disk's number before anything here
/// commits, or LOST_HOLD there, or init not saying), else the one kept;
/// kept in the hold for the next start, and set to be said in syncs'
/// answers (a store that defers writes only). A HELD_MARK that owes with
/// no LOST_HOLD is made LOST_HOLD's "every open file" too, before the
/// commits of this start make the mark stale. Returns the epoch, and
/// whether it and that record were kept (if not - init's queue full -
/// `EPOCH_UNKEPT` is set and the request loop tries again), and whether
/// this start kept that LOST_ALL itself: the take-back must not read it
/// as the last one's, which would owe every open file an error where the
/// intent log made everything again (the second review).
fn epoch_at_start<S: Store>(store: &S, name: &str, hold: &taaj::hold::Hold, start_generation: Option<u64>) -> (u64, bool, bool) {
    let taken = |what: &str| match taken_retrying(hold, what) {
        Ok(Some((bytes, handles))) => {
            close_all(&handles);
            Ok(Some(bytes))
        }
        Ok(None) => Ok(None),
        Err(error) => Err(error),
    };
    let mark = taken(fileserver::writeback::HELD_MARK);
    let lost = taken(fileserver::writeback::LOST_HOLD);
    let kept = taken(fileserver::writeback::EPOCH_HOLD);
    let owes = fileserver::writeback::start_owes(mark.as_ref().map(Option::as_deref), lost.as_ref().map(Option::is_some), start_generation);
    let mut done = true;
    let mut kept_lost_all = false;
    if owes && matches!(lost, Ok(None)) {
        if sent_retrying(|| hold.try_keep(fileserver::writeback::LOST_HOLD, &fileserver::writeback::LOST_ALL.to_le_bytes(), &[])) {
            kept_lost_all = true;
        } else {
            LOST_ALL_OWED.store(true, core::sync::atomic::Ordering::Relaxed);
            done = false;
        }
    }
    let kept = kept.ok().flatten();
    let epoch = fileserver::writeback::epoch_from(owes || kept.is_none(), kept.as_deref(), taaj::process_id());
    if kept.as_deref() != Some(&epoch.to_le_bytes()[..]) {
        done &= sent_retrying(|| hold.try_keep(fileserver::writeback::EPOCH_HOLD, &epoch.to_le_bytes(), &[]));
    }
    if done {
        if store.defers_writes() {
            fileserver::writeback::SYNC_EPOCH.store(epoch, core::sync::atomic::Ordering::Relaxed);
        }
    } else {
        EPOCH_UNKEPT.store(true, core::sync::atomic::Ordering::Relaxed);
        println!("[{name}] the lost-writes epoch could not be kept yet: writes answered after their commit, and syncs say no epoch, until it is");
    }
    (epoch, done, kept_lost_all)
}

/// DiskError if `message` is an fsync (STAT with STAT_SYNC) on open node
/// `id`, and `id` is owed one: a write the service before held for it
/// could not be committed (write-batch-1, `writeback::LOST_HOLD`). Told
/// once: the next fsync is answered as any.
fn lost_write_told(lost: &mut alloc::collections::BTreeSet<u64>, id: u64, message: &[u8]) -> Option<Status> {
    (fileserver::writeback::is_sync(message) && lost.remove(&id)).then_some(Status::DiskError)
}

/// The open nodes whose held changes are lost with a commit that failed
/// (write-batch-1, `writeback::Unsaved`), left in the hold for the next
/// service to tell each at its next fsync - and said, loudly: these were
/// answered as done. A file mapped shared may have had its pages written
/// back into what was lost, whatever path: every open node is told then.
fn leave_lost_writes<S: Store>(service: &mut Service<'_, S>) {
    // What the intent log holds is lost with the commit: none of it made
    // again by the next service, which tells each file instead.
    if let Some(log) = service.store.intents() {
        log.discard();
    }
    // Young open nodes kept first (fs-pages-1's review): a failed commit
    // that answered nothing (a deferred one, a lingering file's) would
    // otherwise leave one out of the hold, and its client would see its
    // file gone rather than the error owed at its next fsync.
    keep_all_young(service);
    if !service.shared.is_empty() {
        service.unsaved.wrote_somewhere();
    }
    if service.unsaved.is_empty() && service.lost.is_empty() {
        return;
    }
    let open = service.opened.iter().map(|&(_, node, id)| (id, service.nodes.resolve(node, "").ok().map(|(path, _)| path)));
    let mut lost = if service.unsaved.is_empty() { Vec::new() } else { service.unsaved.lost(open) };
    // Owed by the service before and not told yet: still owed.
    lost.extend(service.lost.iter().copied().filter(|id| service.opened.iter().any(|&(_, _, open)| open == *id)));
    lost.sort_unstable();
    lost.dedup();
    println!("[{}] writes answered and held are lost with the commit: {} open files will be told at their next fsync", service.name, lost.len());
    if let Some(hold) = service.hold.as_ref() {
        // Kept even with no open file to tell (swap-restart-2): the next
        // service then knows writes were lost, and moves its epoch for
        // the clients that wrote by path.
        if !sent_retrying(|| hold.try_keep(fileserver::writeback::LOST_HOLD, &fileserver::writeback::lost_to_bytes(&lost), &[])) {
            println!("[{}] the lost writes could not be left for the next service: their files will not be told", service.name);
        } else if service.marked.is_some() && sent_retrying(|| hold.try_forget(fileserver::writeback::HELD_MARK)) {
            // Which ones is known now: not every open file.
            service.marked = None;
        }
    }
}

/// Open node `id`'s record (`Nodes::describe`'s `bytes`) and `channel`
/// kept in the hold as `node.ID` (K146) - or, init's queue having no
/// room, owed and sent again later (`flush_keeps`); while keeps are owed,
/// owed at once. Nothing printed here (hold-rekeep-1: a burst of these
/// printed a line each).
fn keep_node(hold: &taaj::hold::Hold, owed: &mut fileserver::held::Owed, id: u64, bytes: &[u8], channel: Handle) {
    if !owed.is_empty() {
        owed.owe(id, taaj::ticks());
        return;
    }
    match hold.try_keep(&fileserver::held::node_name(id), bytes, &[channel]) {
        Ok(()) => {}
        Err(error) if fileserver::held::for_room(error) => owed.owe(id, taaj::ticks()),
        Err(_) => owed.refused(taaj::ticks()),
    }
}

/// What is kept under `name` let go - or, init's queue having no room,
/// owed and sent later (`flush_keeps`), in place of any keep owed under
/// it: a FORGET dropped left the record in init, and the next restart
/// took it back (a node whose file was gone: cfile's 300 opens and
/// closes in boot64, hold-rekeep-1).
fn forget_held(hold: &taaj::hold::Hold, owed: &mut fileserver::held::Owed, name: &str) {
    if !owed.is_empty() {
        owed.owe_forget(String::from(name), taaj::ticks());
        return;
    }
    match hold.try_forget(name) {
        Ok(()) => {}
        Err(error) if fileserver::held::for_room(error) => owed.owe_forget(String::from(name), taaj::ticks()),
        Err(_) => owed.refused(taaj::ticks()),
    }
}

/// The open nodes the last request moved (`Nodes::take_moved`) kept
/// again in the hold - only those (hold-rekeep-1: a rename or remove
/// kept every open node again, and a burst of removes filled init's
/// queue). Nothing moved, nothing done; else one pass over `opened` in
/// memory, and a keep for each moved.
fn rekeep_moved(hold: Option<&taaj::hold::Hold>, owed: &mut fileserver::held::Owed, nodes: &mut Nodes, opened: &[(Handle, NodeId, u64)], young: &fileserver::held::Young) {
    let moved = nodes.take_moved();
    let Some(hold) = hold.filter(|_| !moved.is_empty()) else { return };
    for &(channel, node, id) in opened {
        // A young node is not kept yet: it is kept as it is then
        // (fs-pages-1).
        if moved.binary_search(&node).is_ok() && !young.contains(id) {
            if let Some(bytes) = nodes.describe(node) {
                keep_node(hold, owed, id, &bytes, channel);
            }
        }
    }
}

/// The young open nodes `ids` (fs-pages-1, `fileserver::held::Young`,
/// taken out of it by the caller) kept in the hold now, each as it is
/// now; one closed meanwhile is not among `opened`. One pass over
/// `opened` for them all.
fn keep_young(hold: Option<&taaj::hold::Hold>, owed: &mut fileserver::held::Owed, nodes: &Nodes, opened: &[(Handle, NodeId, u64)], ids: Vec<u64>) {
    let Some(hold) = hold.filter(|_| !ids.is_empty()) else { return };
    let wanted: alloc::collections::BTreeSet<u64> = ids.into_iter().collect();
    for &(channel, node, id) in opened {
        if wanted.contains(&id) {
            if let Some(bytes) = nodes.describe(node) {
                keep_node(hold, owed, id, &bytes, channel);
            }
        }
    }
}

/// Every young open node kept now (fs-pages-1): before a commit is
/// answered - an fsync's among them - and before the service stops, so
/// a program that synced, and every open file at a clean stop, is taken
/// back by the next service.
fn keep_all_young<S: Store>(service: &mut Service<S>) {
    if !service.young.is_empty() {
        let ids = service.young.all();
        keep_young(service.hold.as_ref(), &mut service.owed, &service.nodes, &service.opened, ids);
    }
}

/// Before a clean stop (fs-pages-1's review): the keeps and forgets
/// still owed sent again a tick apart, until none is owed or half a
/// second has gone - the stop does not wait longer for init than that.
fn keeps_out_before_stop<S: Store>(service: &mut Service<S>) {
    let until = taaj::ticks() + abi::TICKS_PER_SECOND / 2;
    while !service.owed.is_empty() && service.hold.is_some() {
        flush_keeps(service);
        if service.owed.is_empty() || taaj::ticks() >= until {
            break;
        }
        taaj::sleep(1);
    }
}

/// The owed keeps (`keep_node`, each as its node is now) and forgets
/// (`forget_held`) sent, until init's queue has no room again; one line
/// when the last is sent.
fn flush_keeps<S: Store>(service: &mut Service<S>) {
    let Some(hold) = service.hold.as_ref() else { return };
    let now = taaj::ticks();
    // The open nodes by number, made at the first keep tried - only the
    // keeps tried are looked up, never every one owed (fs-pages-1: a
    // map of all the owed keeps, up to OWED_MAX, made at every flush -
    // every tick while init lagged - was the file service's busiest code
    // in a loop of opens).
    let opened = &service.opened;
    let mut open_by_id: Option<alloc::collections::BTreeMap<u64, (Handle, NodeId)>> = None;
    let nodes = &service.nodes;
    let burst = service.owed.flush(now, |name, owe| {
        use fileserver::held::{Attempt, Owe};
        let sent = match owe {
            Owe::Forget => hold.try_forget(name),
            Owe::Keep(id) => {
                let by_id = open_by_id.get_or_insert_with(|| opened.iter().map(|&(channel, node, id)| (id, (channel, node))).collect());
                let Some(&(channel, node)) = by_id.get(&id) else { return Attempt::Gone };
                let Some(bytes) = nodes.describe(node) else { return Attempt::Gone };
                hold.try_keep(name, &bytes, &[channel])
            }
        };
        match sent {
            Ok(()) => Attempt::Kept,
            Err(error) if fileserver::held::for_room(error) => Attempt::NoRoom,
            Err(_) => Attempt::Refused,
        }
    });
    // One line for the whole burst (never one a keep).
    if let Some(burst) = burst {
        let name = service.name;
        let ms = burst.ticks * 1000 / abi::TICKS_PER_SECOND;
        let waited = if burst.waited > 0 { alloc::format!("{} keeps and forgets waited for room in init's queue, up to {ms} ms, and are sent now", burst.waited) } else { String::new() };
        let lost = if burst.lost > 0 { alloc::format!("{}{} open files and directories could not be kept: a restart of {name} loses them", if waited.is_empty() { "" } else { "; " }, burst.lost) } else { String::new() };
        println!("[{name}] hold: {waited}{lost}");
    }
}

/// The ring answers kept for the group, written to their rings - or, the
/// commit having failed, `refused` in their place - and each client that
/// sleeps woken, once (FUTEX_WAKE_SHARED on its answer ring's word: no
/// message). A ring found broken goes.
fn send_ring_answers<S: Store>(service: &mut Service<S>, refused: Option<Status>) {
    if service.ring_answers.is_empty() {
        return;
    }
    for (id, tag, bytes) in core::mem::take(&mut service.ring_answers) {
        let Some(index) = service.rings.iter().position(|ring| ring.id == id) else {
            continue;
        };
        let bytes = match refused {
            Some(status) => alloc::vec![status as u8],
            None => bytes,
        };
        match service.rings[index].served.answer(tag, &bytes) {
            Ok(true) => {
                taaj::futex_wake_shared(service.rings[index].served.wake_word(), 1);
            }
            Ok(false) => {}
            Err(_) => {
                service.rings.swap_remove(index);
            }
        }
    }
    // Answers written may let a ring take what waited - or, with nothing
    // waiting, leave it asleep for its client's next request.
    for ring in &mut service.rings {
        if !ring.ready {
            ring.ready = ring.served.after_turn();
        }
    }
}

/// Serves what the channel under port key `key` has: a stream's
/// messages, or one request. A request's answer is returned, not sent: it
/// goes once its group is on the disk. The channel is bound again if it
/// stays.
fn serve_one<S: Store>(service: &mut Service<S>, key: u64) -> Served {
    // (A stream's bytes, or a wake for nothing: OTHER in the times.)
    service.times.op = 0;
    // Changes are noted only while someone watches (J69), or copies are
    // kept that they could make stale (J79).
    service.nodes.watching = !service.watchers.is_empty() || !service.lives.is_empty() || !service.maps.cache.is_empty();
    // Clients' kept answers of a file held off while it is mapped shared -
    // its mappings write it unseen - at the path it has now, and taken up
    // again once it is not (objects taken back from a service before
    // too: j115-rest-1).
    if !service.shared.is_empty() || service.pinned {
        shared_follow(&service.nodes, &mut service.shared);
        shared_pins(service.store, &service.shared);
        service.pinned = !service.shared.is_empty();
    }
    // Anything may have changed since the last request (`all` marked: a
    // failed commit that lost held writes, a roll back): what read-only
    // shared objects hold is dropped before this one is served, and
    // read from the store again (fs-pages-2). A reader holding a tag from
    // before sees the mark and asks.
    let all = service.store.all_changed_at();
    if all != service.all_seen {
        service.all_seen = all;
        service.shared.drop_read_only_pages(&mut KernelCalls);
    }
    match key & KIND {
        // A waiting lock's answer channel: closed by its client (EINTR,
        // or it ended) - the wait is dropped, never granted.
        WAITER => {
            let token = key & !KIND;
            if let Some(&(_, channel)) = service.lock_waiters.iter().find(|(waiting, _)| *waiting == token) {
                if closed(channel) {
                    if let Some(channel) = take_waiter(&mut service.lock_waiters, token) {
                        let _ = taaj::close(channel);
                    }
                    let woken = service.locks.cancel(&service.nodes, service.store, token);
                    answer_waiters(&mut service.locks, &service.nodes, service.store, &mut service.lock_waiters, woken, &[]);
                } else {
                    bind(channel, key);
                }
            }
            return Served::Nothing;
        }
        STREAM => {
            // Its bytes are a plain write (write-batch-1): held, where the
            // store may hold them.
            if service.defer && service.store.defers_writes() {
                service.wrote = true;
                match service.streams.iter().find(|open| open.id == key & !KIND).map(|open| &open.stream) {
                    Some(Stream::Out { path }) => service.unsaved.wrote_path(path),
                    _ => service.unsaved.wrote_somewhere(),
                }
            } else {
                service.must_commit = true;
            }
            if let Some(index) = service.streams.iter().position(|open| open.id == key & !KIND) {
                if take_from(service.name, service.store, &mut service.nodes, &mut service.shared, &mut service.streams, index, &mut service.message) {
                    bind(service.streams[index].channel, key);
                }
            }
            return Served::Nothing;
        }
        // Room on an input stream: the loop's send_inputs sends.
        ROOM => return Served::Nothing,
        // Power: a suspend coming, or the wake after one (fs-suspend-1).
        POWER => return power_events(service),
        PRESSURE => return pressure_heard(service),
        PAGER => {
            pager_message(service.name, service.store, &mut service.pagers, service.hold.as_ref(), key & !KIND);
            return Served::Nothing;
        }
        SHARED => {
            shared_message(service.name, service.store, &service.nodes, &mut service.shared, key & !KIND);
            shared_lingering(service.name, service.store, &mut service.nodes, &mut service.shared, &mut service.linger_tried);
            return Served::Nothing;
        }
        EXTRA => return extra_message(service, (key & !KIND) as usize),
        RING => return serve_ring(service, key & !KIND),
        // A session's hold (k184-rest-1): its log-in closed it without a
        // REMOVE, or ended - the shell killed. The session counted out
        // now, not when the file service next restarts (891's limit).
        SESSION => {
            let id = (key & !KIND) as u32;
            if let Some(index) = service.sessions.iter().position(|session| session.id == id) {
                if closed(service.sessions[index].channel) {
                    let session = service.sessions.swap_remove(index);
                    let _ = taaj::close(session.channel);
                    let user = session.user;
                    match service.store.user_key_remove(user) {
                        Ok(last) => {
                            let_go(service.maps.cache.clear());
                            println!("[{}] user {user}'s session {id} ended without its log-out: counted out", service.name);
                            if last {
                                println!("[{}] user {user}'s key let go: their files are locked until they log in again", service.name);
                            }
                        }
                        Err(status) => println!("[{}] user {user}'s session {id} ended without its log-out: not counted out: {status:?}", service.name),
                    }
                } else {
                    bind(service.sessions[index].channel, key);
                }
            }
            return Served::Nothing;
        }
        // A watch's channel: its client gone, the watch goes now - not
        // at the next change it would hear of (watch-sweep-1).
        WATCH => {
            service.watchers.woken(key & !KIND, &mut Channels { hold: service.hold.as_ref() });
            return Served::Nothing;
        }
        _ => {}
    }
    let (channel, from) = match key {
        REQUESTS => (service.requests, 0),
        LOOK => match service.look {
            Some(look) => (look, 1),
            None => return Served::Nothing,
        },
        _ => match service.opened.iter().position(|&(_, _, id)| NODE | id == key) {
            Some(index) => (service.opened[index].0, 2 + index),
            None => return Served::Nothing,
        },
    };
    let served = serve_request(service, channel, from);
    // A request about a file mapped shared: what it changed put into the
    // mappings, before its answer goes (j79-shared-1).
    if let Some(touch) = service.shared_touch.take() {
        shared_after(service.name, service.store, &service.nodes, &mut service.shared, touch);
    } else if !service.shared.is_empty() {
        // Any other request may have moved a mapped file all the same - a
        // rename onto it, a rename of a directory above it, a removal of
        // a name - whatever it named (the second review): the objects'
        // paths followed now, before a FILL or STORE comes.
        shared_follow(&service.nodes, &mut service.shared);
    }
    if !service.shared.is_empty() {
        shared_retry(service.name, service.store, &service.nodes, &mut service.shared);
        // After the retry: a lingering file it found gone has its node
        // closed in this pass (the sixth review).
        shared_lingering(service.name, service.store, &mut service.nodes, &mut service.shared, &mut service.linger_tried);
    }
    service.times.lap(SERVE);
    // Served, and the service lived: no request in the record (K148).
    if let Some(crashes) = service.crashes.as_mut() {
        crashes.end();
    }
    // Still there: bound again, for its next request.
    let stays = match from {
        0 => !matches!(served, Served::End | Served::Fail(_)),
        1 => service.look.is_some(),
        _ => service.opened.iter().any(|&(c, _, _)| c == channel),
    };
    if stays {
        bind(channel, key);
    }
    service.times.lap(AFTER);
    served
}

/// One request on `channel`: the root's (`from` 0), the read-only
/// root's (1), or open node `from - 2`'s.
fn serve_request<S: Store>(service: &mut Service<S>, channel: Handle, from: usize) -> Served {
    // Before any request is served, every output stream is emptied into
    // its file: a program that waited for another to end, and then reads
    // what it wrote, finds all of it there.
    empty_outputs(service.name, service.store, &mut service.nodes, &mut service.shared, &mut service.streams, &mut service.message);
    service.times.lap(OUTPUTS);
    let node = match from {
        0 => ROOT,
        1 => ROOT_READ_ONLY,
        _ => service.opened[from - 2].1,
    };
    let name = service.name;
    let (store, nodes, message, reply, times) = (&mut *service.store, &mut service.nodes, &mut service.message, &mut service.reply, &mut service.times);
    // Room for the largest message and the most handles one can carry:
    // a message that did not fit would stay at the head of the queue,
    // and be refused again, forever. Received from the second place on:
    // the first is where the answer goes - the answer channel the
    // request brought, moved there below, or this channel itself for a
    // request answered in place (j115-13).
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize + 1];
    let received = taaj::receive(channel, message, &mut handles[1..]);
    // Marked to be answered in place (protocol::HERE): the mark taken
    // off at once, so that everything below - the times, the commit's
    // judgement, the crash record - sees the request itself.
    let here = matches!(received, Ok((n, _)) if n > 0) && protocol::take_here(&mut message[..1]);
    // REMOVE_KIND (fs-small-1): served as the REMOVE it asks, so that
    // everything below - each check of a change, the intent log, the
    // changes table - sees a REMOVE.
    if let Ok((n, _)) = received {
        protocol::take_kind(&mut message[..n]);
    }
    times.op = match received {
        Ok((n, _)) if n > 0 => message[0],
        Ok(_) => 0,
        Err(_) => CLOSED,
    };
    times.lap(RECEIVE);
    // A young open node (fs-pages-1) asked more than plain reads, writes
    // and its status - a mapping, a lock, a ring, an fsync, anything that
    // ties more to it - is kept first.
    if let (Ok((n, _)), true) = (received, from >= 2) {
        let id = service.opened[from - 2].2;
        if n > 0 && service.young.contains(id) {
            let number = Request::decode(&message[..n]).map_or(u64::MAX, |request| request.number);
            if !fileserver::held::plain(message[0], number) && service.young.take(id) {
                keep_young(service.hold.as_ref(), &mut service.owed, nodes, &service.opened, alloc::vec![id]);
            }
        }
    }
    // What the request asks of what is held (write-batch-1,
    // `fileserver::writeback::judge`), the same on every channel: a read -
    // a STAT, a READ, an open file's or a root's - asks nothing; a plain
    // write is answered at once and held, where the store may hold it;
    // fsync's STAT (STAT_SYNC) and every other change have everything held
    // committed before their answer. An OPEN is judged by what it did
    // (below). A close (the channel's last handle gone) asks nothing:
    // POSIX's close promises nothing of the disk, and the deadline bounds
    // the wait.
    if let Ok((n, _)) = received {
        if n > 0 && message[0] == protocol::DROP_CACHE {
            service.write_through_until = taaj::ticks() + WRITE_THROUGH_AFTER_DROP;
        }
        let logged = removes_held(&mut *store, service.removes_floor);
        let judged = fileserver::writeback::judge_logged(&message[..n], logged);
        if judged != fileserver::writeback::judge(&message[..n]) {
            service.removed_held = true;
        }
        match judged {
            Commit::Now => service.must_commit = true,
            Commit::Defer if service.defer && store.defers_writes() => {
                service.wrote = true;
                // Noted, to tell if its commit fails (errseq): the open
                // node it came on, and the path it wrote.
                let path = Request::decode(&message[..n]).and_then(|request| nodes.resolve(node, request.name).ok()).map(|(path, _)| path);
                match (from >= 2).then(|| service.opened[from - 2].2) {
                    Some(id) => service.unsaved.wrote_node(id, path.as_deref()),
                    None => match path {
                        Some(path) => service.unsaved.wrote_path(&path),
                        None => service.unsaved.wrote_somewhere(),
                    },
                }
            }
            Commit::Defer => service.must_commit = true,
            Commit::No => {}
        }
    }
    let (n, count) = match received {
        Ok(received) => received,
        // The service lives as long as its first channel has a sender;
        // the second going only means fewer to watch.
        Err(Error::PeerClosed) if from == 0 => return Served::End,
        Err(Error::PeerClosed) if from == 1 => {
            let _ = taaj::port_unbind(port(), LOOK);
            service.look = None;
            return Served::Nothing;
        }
        // Every handle to an open file closed: the client is done with it.
        Err(Error::PeerClosed) => {
            let (channel, node, id) = service.opened.remove(from - 2);
            // The files it held mapped shared (j79-shared-1): written back,
            // and let go if nobody else holds them.
            let lingers = !service.shared.is_empty() && shared_released(name, store, nodes, &mut service.shared, id, node, service.maps.may_keep());
            // Never kept (fs-pages-1): nothing to forget.
            let was_young = service.young.closed(id);
            if let Some(hold) = service.hold.as_ref().filter(|_| !was_young) {
                forget_held(hold, &mut service.owed, &fileserver::held::node_name(id));
            }
            // A ring asked on it goes with it (K251 step 3).
            service.rings.retain(|ring| ring.node != id);
            let _ = taaj::port_unbind(port(), NODE | id);
            // Closed once this group's answers are sent: one may be on
            // its way here, in place (j115-13).
            service.closing.push(channel);
            // Its locks let go (and its waits ended) while the node is
            // still in the table: the others' are found by its path.
            let (woken, ended) = service.locks.release(nodes, store, node);
            answer_waiters(&mut service.locks, nodes, store, &mut service.lock_waiters, woken, &ended);
            // A shared file lingers through it (the fifth review): closed
            // once its pages are written (`shared_lingering`).
            if !lingers {
                nodes.close(store, node);
            }
            return Served::Nothing;
        }
        Err(error) => {
            println!("[{name}] cannot receive: {error:?}");
            return Served::Fail(2);
        }
    };
    // About a file mapped shared (j79-shared-1): what the mappings wrote
    // goes to the file first, so the request sees it.
    // The open file's number in the port's keys (none on a root): each
    // open file is told of a write-back error once (the fifth review).
    let key = (from >= 2).then(|| service.opened[from - 2].2);
    let (touch, sync_refused) = shared_before(name, store, nodes, &mut service.shared, node, key, &message[..n]);
    // A write of this open file the service before could not commit
    // (write-batch-1): told at its next fsync, once - after a shared
    // mapping's error, which is told first.
    let told = if sync_refused.is_none() { key.and_then(|key| lost_write_told(&mut service.lost, key, &message[..n])) } else { None };
    if told.is_some() {
        keep_lost(service.name, service.hold.as_ref(), &service.lost);
    }
    let sync_refused = sync_refused.or(told);
    service.shared_touch = touch;
    // Where the answer goes. In place only on an open file's or
    // directory's channel (`from` 2 on): one client's, made by it for its
    // OPEN. The root's channels are shared - by every program the
    // registry gave them to - and an answer sent on one would be taken
    // by whichever of them receives next: a request marked so there is
    // not a request, and is let go unanswered, its handles closed (as a
    // service from before does with a request that brings no answer
    // channel). A client only marks a request on a channel it opened
    // with open::HERE.
    let count = if here {
        if from < 2 {
            close_all(&handles[1..=count]);
            return Served::Nothing;
        }
        handles[0] = channel;
        count + 1
    } else {
        handles.copy_within(1..=count, 0);
        count
    };
    let answer = |to: Handle, reply: &[u8]| Answer { to, bytes: reply.to_vec(), handle: None, here };
    // A ring (K251 step 3): only in place, on an open node's channel -
    // one client's - with the doorbell, its one handle.
    if n > 0 && message[0] == protocol::RING {
        if !(here && from >= 2 && count == 2) {
            if count > 1 {
                close_all(&handles[1..count]);
            }
            return match handles[..count].first() {
                Some(&to) => Served::Answer(answer(to, &[Status::BadRequest as u8])),
                None => Served::Nothing,
            };
        }
        let node = service.opened[from - 2].2;
        return match make_ring(&mut service.rings, node, handles[1]) {
            Ok(memory) => Served::Answer(Answer { to: handles[0], bytes: alloc::vec![Status::Ok as u8], handle: Some(memory), here }),
            Err(status) => {
                let _ = taaj::close(handles[1]);
                Served::Answer(answer(handles[0], &[status as u8]))
            }
        };
    }
    // The table of changes (j115-rest-1, `fileserver::changes`): only in
    // place, on an open directory's channel - a client's own, its private
    // root - with no handle but this channel. Handed out read-only. Not
    // through a user's view: the table tells of changes anywhere on the
    // volume, and a view may not even know a name exists. (TRANSFER it
    // must have: the kernel checks it as the answer moves it. A client
    // with the whole root could pass it on - or what it says, which it
    // could learn by asking: that a path it can name has changed.) Only
    // on a twin of the root itself: the table is by paths from the root,
    // which is what such a client sends.
    if n > 0 && message[0] == protocol::CHANGES {
        if count > 1 {
            close_all(&handles[1..count]);
        }
        let Some(&to) = handles[..count].first() else { return Served::Nothing };
        if !(here && from >= 2 && count == 1) {
            return Served::Answer(answer(to, &[Status::BadRequest as u8]));
        }
        let node = service.opened[from - 2].1;
        let table = if nodes.hands_changes(node) { store.changes() } else { None };
        return match table.and_then(|table| taaj::duplicate(table, taaj::rights::READ | taaj::rights::TRANSFER).ok()) {
            Some(memory) => Served::Answer(Answer { to, bytes: alloc::vec![Status::Ok as u8], handle: Some(memory), here }),
            None => Served::Answer(answer(to, &[Status::NotSupported as u8])),
        };
    }
    // A request this service died serving twice is refused, unserved
    // (K148): it would only take the service down again, for everyone.
    // Otherwise it is in the record until it has been served.
    if let Some(crashes) = service.crashes.as_mut() {
        if let Err(deaths) = crashes.begin(&message[..n]) {
            println!("[{name}] a request it died serving {deaths} times: refused");
            for &extra in handles.iter().take(count).skip(1) {
                let _ = taaj::close(extra);
            }
            return match handles[..count].first() {
                Some(&to) => Served::Answer(answer(to, &[Status::Poisoned as u8])),
                None => Served::Nothing,
            };
        }
    }
    // An fsync of a file mapped shared whose pages could not all be
    // written to it (j79-shared-1): told, unserved, once.
    if let Some(status) = sync_refused {
        service.shared_touch = None;
        for &extra in handles.iter().take(count).skip(1) {
            let _ = taaj::close(extra);
        }
        return match handles[..count].first() {
            Some(&to) => Served::Answer(answer(to, &[status as u8])),
            None => Served::Nothing,
        };
    }
    // Two handles: a file to open, with its channel; a stream to open,
    // with its channel; or a READ_INTO or WRITE_FROM, with its memory
    // object. The object is let go before the answer goes: a client that
    // starts a program from it at once must find it its own alone, or
    // the kernel copies it first (ipc::spawn).
    // A watch: its channel kept, events sent on it after each commit.
    if count == 2 && message[0] == protocol::WATCH {
        // (A watch closed goes when its close wakes the service; a
        // sweep, should one be missed, before refusing for want of room.)
        if service.watchers.len() >= protocol::WATCHES_MAX {
            service.watchers.sweep(&mut Channels { hold: service.hold.as_ref() });
        }
        let (length, watching) = if service.watchers.len() >= protocol::WATCHES_MAX {
            reply[0] = Status::Busy as u8;
            (1, None)
        } else {
            nodes.watch(store, node, &message[..n], reply)
        };
        match watching {
            Some((path, directory)) => {
                let key = next_id();
                let watcher = Watcher { channel: handles[1], path, directory, key, overflowed: false, told_overflowed: false, full: false, view: nodes.view(node) };
                if let Some(hold) = service.hold.as_ref() {
                    hold.keep(&alloc::format!("watch.{key}"), &watcher.to_bytes(), &[handles[1]]);
                }
                service.watchers.add(watcher, &mut Channels { hold: service.hold.as_ref() })
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    // A live query (J113): its channel kept, what it finds sent at once,
    // and what changes after each commit.
    if count == 2 && message[0] == protocol::LIVE {
        if service.lives.len() >= protocol::WATCHES_MAX {
            service.lives.retain(|liver| {
                let gone = closed(liver.channel);
                if gone {
                    if let Some(hold) = service.hold.as_ref() {
                        hold.forget(&alloc::format!("live.{}", liver.key));
                    }
                    let _ = taaj::close(liver.channel);
                }
                !gone
            });
        }
        let (length, live) = if service.lives.len() >= protocol::WATCHES_MAX {
            reply[0] = Status::Busy as u8;
            (1, None)
        } else {
            nodes.live(store, node, &message[..n], reply)
        };
        match live {
            Some(live) => {
                let key = next_id();
                if let Some(hold) = service.hold.as_ref() {
                    hold.keep(&alloc::format!("live.{key}"), &live.to_bytes(), &[handles[1]]);
                }
                let mut liver = Liver { channel: handles[1], live, key, overflowed: false };
                let mut open = true;
                for event in liver.live.first() {
                    open &= send_on(liver.channel, &mut liver.overflowed, &event);
                }
                if open {
                    service.lives.push(liver);
                } else {
                    if let Some(hold) = service.hold.as_ref() {
                        hold.forget(&alloc::format!("live.{key}"));
                    }
                    let _ = taaj::close(liver.channel);
                }
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    // Named AF_UNIX sockets (unix-named-1): a bind keeps the port it
    // brings, a connect sends the end it brings into one.
    if count == 2 && matches!(message[0], protocol::SOCK_BIND | protocol::SOCK_CONNECT) {
        let length = socket_request(service.store, nodes, &mut service.ports, node, &message[..n], handles[1], reply);
        hold_ports(&mut service.ports, service.hold.as_ref());
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    if count == 2 && message[0] == protocol::OPEN {
        // open::HERE (j115-13): its client will ask some requests on the
        // new channel in place - which this loop answers on every open
        // file's channel, so there is nothing to keep of it. Taken off,
        // so the file table sees only what is opened; taking it at all
        // is what tells the client it may.
        protocol::take_open_here(&mut message[..n]);
        // open::TWIN (j115-13): a second channel to this same directory,
        // for the client's path requests in place. Only here, where
        // requests are answered in place; the file table's OPEN refuses
        // the flag.
        let twin = Request::decode(&message[..n]).is_some_and(|request| request.number & protocol::open::TWIN != 0);
        // An OPEN that may make or empty its file (j115-rest-1): the
        // change marked once, now, and the open's own changes of that path
        // not again - so its client, seeing exactly one change since it
        // asked, knows the answer is of the file as this open left it.
        let ahead = Request::decode(&message[..n])
            .filter(|request| !twin && request.number & (protocol::open::CREATE | protocol::open::TRUNCATE) != 0)
            .and_then(|request| nodes.resolve(node, request.name).ok())
            .map(|(path, _)| path);
        if let Some(path) = ahead.as_deref() {
            store.mark_ahead(Some(path));
        }
        let (length, opened) = if twin { nodes.twin(store, node, &message[..n], reply) } else { nodes.open(store, node, &message[..n], reply) };
        if ahead.is_some() {
            store.mark_ahead(None);
        }
        // A file emptied (O_TRUNC) is held with the writes that follow it,
        // as a plain write is (write-batch-1): a crash before their commit
        // finds the old bytes, never the file empty. Where writes are not
        // held, committed first.
        let held_open = match nodes.last_opened {
            Opened::Emptied if service.defer && store.defers_writes() => {
                service.wrote = true;
                true
            }
            Opened::Emptied => {
                service.must_commit = true;
                false
            }
            Opened::Made => {
                service.made = true;
                service.defer && store.defers_writes()
            }
            Opened::Unchanged => false,
        };
        match opened {
            Some(opened) => {
                let id = next_id();
                if held_open {
                    let path = nodes.resolve(opened, "").ok().map(|(path, _)| path);
                    service.unsaved.wrote_node(id, path.as_deref());
                }
                // Kept once it has aged (fs-pages-1): opened and closed
                // within YOUNG_TICKS, it costs init no message.
                if service.hold.is_some() {
                    service.young.opened(id, taaj::ticks());
                }
                service.opened.push((handles[1], opened, id));
                bind(handles[1], NODE | id);
                // A file mapped shared: its errors counted for this open
                // from now (the fifth review, as errseq).
                if !service.shared.is_empty() {
                    if let Ok((path, _)) = nodes.resolve(opened, "") {
                        service.shared.opened(store, &path, id);
                    }
                }
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    if count == 2 && Stream::is_opened_by(&message[..n]) {
        let (length, stream) = if service.streams.len() >= protocol::STREAMS_MAX {
            reply[0] = Status::Busy as u8;
            (1, None)
        } else {
            nodes.open_stream(store, node, &message[..n], reply)
        };
        match stream {
            Some(stream) => {
                let id = next_id();
                service.streams.push(Open { channel: handles[1], id, stream, full: false });
                bind(handles[1], STREAM | id);
            }
            None => {
                let _ = taaj::close(handles[1]);
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    // A USER_KEY_ADD on the root may bring a second handle, the session's
    // hold (k184-rest-1) - told apart here, before the two-handle
    // requests below would take it for a memory object.
    let hold = (count == 2
        && n > 0
        && message[0] == protocol::USER_KEY
        && node == ROOT
        && Request::decode(&message[..n]).is_some_and(|request| request.number == protocol::USER_KEY_ADD))
    .then(|| handles[1]);
    if count == 2 && hold.is_none() {
        let length = if message[0] == protocol::WRITE_FROM {
            write_from(store, nodes, node, &message[..n], handles[1], reply)
        } else {
            read_into(store, nodes, node, &message[..n], handles[1], reply)
        };
        let _ = taaj::close(handles[1]);
        return match length {
            Some(length) => Served::Answer(answer(handles[0], &reply[..length])),
            // In place there is no channel to close, and an answer must
            // come: BadRequest - which a client reading through a window
            // takes, as a closed answer channel, for a service that does
            // not know the request (files.rs `not_known`).
            None if here => Served::Answer(answer(handles[0], &[Status::BadRequest as u8])),
            // No answer worth sending: the client sees its reply
            // channel closed.
            None => {
                let _ = taaj::close(handles[0]);
                Served::Nothing
            }
        };
    }
    // One handle, the reply channel. Anything else: not a request. In
    // place the first is this channel, kept - and answered, BadRequest:
    // its client waits on it.
    if count != 1 && hold.is_none() {
        if here {
            close_all(&handles[1..count]);
            return Served::Answer(answer(handles[0], &[Status::BadRequest as u8]));
        }
        close_all(&handles[..count]);
        return Served::Nothing;
    }
    // Requests whose answer is sent after the group, when a scrub or a
    // trim ends or a lock can be had, are never answered in place: a
    // lock's wait is watched on its answer channel, for the client
    // giving up (locks-2), and an answer that late could find the open
    // file closed and its channel's number someone else's
    // (`close_after_answers` covers only the group). A client never
    // asks them so: refused.
    if here && (Locks::asks(&message[..n]) || matches!(message[0], protocol::SCRUB | protocol::TRIM)) {
        return Served::Answer(answer(handles[0], &[Status::BadRequest as u8]));
    }
    // A scrub (J116): answered when it is done, its steps taken between
    // requests (`scrub_step`). It writes the volume, so only on the
    // channel that may change files.
    if message[0] == protocol::SCRUB {
        let status = if node != ROOT {
            Status::ReadOnly
        } else if service.scrub.is_some() {
            Status::Busy
        } else {
            // (How long the start takes is a pause like a step's: said.)
            let began = taaj::monotonic_ns();
            let started = store.scrub_start();
            let took = taaj::monotonic_ns().saturating_sub(began) / 1000;
            match started {
                Ok(()) => {
                    println!("[{name}] scrubbing: each metadata block read with its copy (the start took {took} us)");
                    service.scrub = Some(Scrubbing { answer: answer(handles[0], &[]), steps: 0, longest: 0, began: taaj::monotonic_ns() });
                    return Served::Nothing;
                }
                Err(status) => status,
            }
        };
        return Served::Answer(answer(handles[0], &[status as u8]));
    }
    // QUOTA_GET, QUOTA_SET and RESIZE (fstools-1): only on the root
    // channel that may change files (`fileserver::serve_admin` says why
    // not to any other).
    let root = node == ROOT || node == ROOT_READ_ONLY;
    let access = if node == ROOT { Access::ReadWrite } else { Access::ReadOnly };
    // USER_KEY's user, and a REMOVE's session if it names one (k184-rest-1).
    let (key_user, removing) = match Request::decode(&message[..n]) {
        Some(request) if message[0] == protocol::USER_KEY => (
            request.data.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]])),
            (request.number == protocol::USER_KEY_REMOVE).then(|| request.data.get(2..6).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
        ),
        _ => (None, None),
    };
    match (key_user, removing) {
        // A REMOVE naming its session: that one counted out, its hold
        // closed - and never counted out again when the hold's other end
        // closes after.
        (Some(user), Some(Some(id))) => {
            let status = match fileserver::admin_allowed(access, root) {
                Err(status) => status,
                Ok(()) => match service.sessions.iter().position(|session| session.id == id && session.user == user) {
                    None => Status::NotFound,
                    Some(index) => {
                        let session = service.sessions.swap_remove(index);
                        let _ = taaj::port_unbind(port(), SESSION | u64::from(id));
                        let _ = taaj::close(session.channel);
                        match store.user_key_remove(user) {
                            Ok(last) => {
                                let_go(service.maps.cache.clear());
                                println!("[{name}] user {user}'s session {id} logged out: counted out");
                                if last {
                                    println!("[{name}] user {user}'s key let go: their files are locked until they log in again");
                                }
                                Status::Ok
                            }
                            Err(status) => status,
                        }
                    }
                },
            };
            return Served::Answer(answer(handles[0], &[status as u8]));
        }
        // A REMOVE naming none: only a session counted in without a hold.
        // (Who may not ask at all is told so first, not whether there is
        // such a session.)
        (Some(user), Some(None)) if !service.unheld.iter().any(|&(of, count)| of == user && count > 0) => {
            let status = fileserver::admin_allowed(access, root).err().unwrap_or(Status::NotFound);
            return Served::Answer(answer(handles[0], &[status as u8]));
        }
        _ => {}
    }
    // A roll back, or a clone made or deleted (j114-rest-1), changes files
    // behind the requests: what every watch can see is looked at first,
    // to be told after what changed (`Watchers::replaced`) - only for a
    // channel the request is allowed on: one that will be refused makes
    // the service look at nothing.
    let behind = fileserver::replaced_tree(access, root, &message[..n]);
    let look = (behind.is_some() && !service.watchers.is_empty()).then(|| service.watchers.look(store));
    if let Some(mut length) = fileserver::serve_admin(store, access, root, &message[..n], reply) {
        if let Some(tree) = behind.filter(|_| reply[0] == Status::Ok as u8) {
            // Every copy the MAP cache keeps forgotten: every file may
            // have changed at once (a clone's, at its paths).
            let_go(service.maps.cache.clear());
            // The watches' changes noted as a request's are, and told
            // with the group's once on the disk; a live query runs again
            // whatever it finds (Replaced concerns every one).
            if let Some(look) = look {
                for change in service.watchers.replaced(store, look) {
                    nodes.note(change);
                }
            }
            nodes.note(Change::new(What::Replaced, ""));
            // The files removed while open that waited in the tree went
            // with it; a clone deleted takes its open nodes.
            nodes.tree_replaced(store, &tree);
        }
        // The sessions' count (k184-rest-1): an ADD with a hold is
        // answered its session's number, the hold watched; one without is
        // counted as unheld, and a REMOVE naming none counts one of those
        // out.
        if message[0] == protocol::USER_KEY {
            let ok = reply[0] == Status::Ok as u8;
            let adding = Request::decode(&message[..n]).is_some_and(|request| request.number == protocol::USER_KEY_ADD);
            match (key_user, hold) {
                (Some(user), Some(hold)) if ok && adding => {
                    if service.sessions.len() >= SESSIONS_MAX {
                        // No room to watch it: not counted in after all.
                        let _ = store.user_key_remove(user);
                        let _ = taaj::close(hold);
                        reply[0] = Status::Busy as u8;
                        length = 1;
                    } else {
                        let id = service.next_session;
                        service.next_session = service.next_session.checked_add(1).unwrap_or(1);
                        bind(hold, SESSION | u64::from(id));
                        service.sessions.push(KeySession { channel: hold, user, id });
                        reply[length..length + 4].copy_from_slice(&id.to_le_bytes());
                        length += 4;
                    }
                }
                (_, Some(hold)) => {
                    let _ = taaj::close(hold);
                }
                (Some(user), None) if ok && adding => match service.unheld.iter_mut().find(|(of, _)| *of == user) {
                    Some((_, count)) => *count = count.saturating_add(1),
                    None => service.unheld.push((user, 1)),
                },
                (Some(user), None) if ok && removing == Some(None) => {
                    if let Some((_, count)) = service.unheld.iter_mut().find(|(of, _)| *of == user) {
                        *count = count.saturating_sub(1);
                    }
                    service.unheld.retain(|&(_, count)| count > 0);
                }
                _ => {}
            }
        }
        if message[0] == protocol::RESIZE && reply[0] == Status::Ok as u8 {
            let (old, new) = (protocol::number(&reply[1..]).unwrap_or(0), protocol::number(&reply[9..]).unwrap_or(0));
            let how = if new < old { "shrunk" } else { "grown" };
            println!("[{name}] the volume {how}: {old} -> {new} blocks");
        }
        // A user's key let go (K184): the MAP cache's copies of their files
        // must not outlive it - every copy forgotten, as after a roll back.
        if message[0] == protocol::USER_KEY && reply[0] == Status::Ok as u8 {
            let request = Request::decode(&message[..n]);
            let user = request.as_ref().and_then(|r| r.data.get(..2)).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            match request.map(|r| r.number) {
                Some(protocol::USER_KEY_REMOVE) => {
                    let_go(service.maps.cache.clear());
                    println!("[{name}] user {user}'s key let go: their files are locked until they log in again");
                }
                Some(protocol::USER_KEY_ADD) => println!("[{name}] user {user}'s key loaded: their files open"),
                Some(protocol::USER_KEY_SET) => println!("[{name}] a directory given user {user}'s key"),
                _ => {}
            }
        }
        // A roll back (snap-3): said.
        if message[0] == protocol::ROLLBACK && reply[0] == Status::Ok as u8 {
            let to = Request::decode(&message[..n]).and_then(|request| protocol::text8_list(request.data)).and_then(|names| names.first().map(|n| String::from(*n))).unwrap_or_default();
            match core::str::from_utf8(&reply[1..length]) {
                Ok(kept) if !kept.is_empty() => println!("[{name}] rolled back to the snapshot {to}; the tree before kept as {kept}"),
                _ => println!("[{name}] rolled back to the snapshot {to}"),
            }
        }
        return Served::Answer(answer(handles[0], &reply[..length]));
    }
    // A whole-volume trim (fstools-1): answered when it is done, its
    // steps taken between requests (`trim_step`), as a scrub's.
    if message[0] == protocol::TRIM {
        // TRIM_ZEROES (k184-rest-1): the free space wiped instead.
        let wipe = Request::decode(&message[..n]).is_some_and(|request| request.number == protocol::TRIM_ZEROES);
        let status = match fileserver::admin_allowed(access, root) {
            Err(status) => status,
            Ok(()) if service.trim.is_some() => Status::Busy,
            Ok(()) => match if wipe { store.wipe_start() } else { store.trim_start() } {
                Ok(()) => {
                    if wipe {
                        println!("[{name}] wiping: every free block written with zeroes");
                    } else {
                        println!("[{name}] trimming: every free block told to the disk");
                    }
                    service.trim = Some(Trimming { answer: answer(handles[0], &[]), steps: 0, longest: 0, began: taaj::monotonic_ns(), wipe });
                    return Served::Nothing;
                }
                Err(status) => status,
            },
        };
        return Served::Answer(answer(handles[0], &[status as u8]));
    }
    // A lock (FLOCK, LOCK): nothing changes on the disk. Answered now,
    // or kept waiting - its answer goes when the lock can be had; and
    // any it let go of, others waiting have now.
    if Locks::asks(&message[..n]) {
        let (outcome, woken) = service.locks.serve(nodes, store, node, &message[..n], reply);
        answer_waiters(&mut service.locks, nodes, store, &mut service.lock_waiters, woken, &[]);
        return match outcome {
            Outcome::Answer(length) => Served::Answer(answer(handles[0], &reply[..length])),
            Outcome::Wait(token) => {
                // Watched: if its client closes it - gives up - the wait ends.
                service.lock_waiters.push((token, handles[0]));
                bind(handles[0], WAITER | token);
                Served::Nothing
            }
        };
    }
    if message[0] == protocol::MAP {
        let holder = (from >= 2).then(|| (service.opened[from - 2].2, service.opened[from - 2].1));
        let (length, handle) = map(store, nodes, &mut service.maps, &mut service.pagers, &mut service.shared, holder, service.hold.as_ref(), node, &message[..n], reply);
        return Served::Answer(Answer { to: handles[0], bytes: reply[..length].to_vec(), handle, here });
    }
    if matches!(message[0], protocol::SHM_OPEN | protocol::SHM_SIZE | protocol::SHM_UNLINK) {
        let (length, handle) = shm(service.shm.as_mut(), access, root, &message[..n], reply);
        return Served::Answer(Answer { to: handles[0], bytes: reply[..length].to_vec(), handle, here });
    }
    // A socket node's port goes with a remove, and follows a rename
    // (unix-named-1): where, worked out before the paths change.
    let moving = match Request::decode(&message[..n]) {
        Some(request) if !service.ports.is_empty() && matches!(request.op, protocol::REMOVE | protocol::RENAME) => {
            let to = (request.op == protocol::RENAME).then(|| core::str::from_utf8(request.data).ok().and_then(|to| nodes.resolve(node, to).ok())).flatten();
            nodes.resolve(node, request.name).ok().map(|(from, _)| (from, to.map(|(to, _)| to)))
        }
        _ => None,
    };
    // DROP_CACHE (fs-cache-2): `serve` lets the block cache go, and the
    // copies kept for MAP go after (`drop_cache_finish`).
    let dropping = drop_cache_begin(&message[..n]);
    let mut length = nodes.serve(store, node, &message[..n], reply);
    if let (Some((from, to)), true) = (moving, reply[0] == Status::Ok as u8) {
        let closing = match to {
            Some(to) => service.ports.renamed(&from, &to),
            None => service.ports.removed(&from),
        };
        if let Some(port) = closing {
            let _ = taaj::close(port);
        }
        hold_ports(&mut service.ports, service.hold.as_ref());
    }
    length = drop_cache_finish(dropping, &mut service.maps, reply, length);
    // A rename or a remove may have moved open nodes (K146): what the hold
    // says of each it moved is said again (hold-rekeep-1) - not of every
    // open node.
    rekeep_moved(service.hold.as_ref(), &mut service.owed, nodes, &service.opened, &service.young);
    // K148's test: a request that kills the service, unanswered - only
    // on a channel that may change files (`serve` checked it).
    if reply[0] == Status::Ok as u8 && matches!(Request::decode(&message[..n]), Some(Request { op: protocol::CRASH, .. })) {
        panic!("[{name}] asked to crash (fileserver::protocol::CRASH)");
    }
    let kept = answer(handles[0], &reply[..length]);
    if reply[0] == Status::Ok as u8 {
        if let Some(Request { op: protocol::STALL, number, .. }) = Request::decode(&message[..n]) {
            return Served::Stall(kept, number);
        }
    }
    Served::Answer(kept)
}

/// One step of the scrub under way, if there is one; its answer sent when
/// it is done - or fails, with why.
fn scrub_step<S: Store>(service: &mut Service<S>) {
    let Some(scrub) = service.scrub.as_mut() else {
        return;
    };
    let began = taaj::monotonic_ns();
    let result = service.store.scrub_step(SCRUB_BUDGET);
    let took = taaj::monotonic_ns().saturating_sub(began);
    scrub.steps += 1;
    scrub.longest = scrub.longest.max(took);
    let finished = match result {
        Ok(None) => return,
        Ok(Some(counts)) => Ok(counts),
        Err(status) => Err(status),
    };
    let Some(Scrubbing { answer, steps, longest, began }) = service.scrub.take() else {
        return;
    };
    let name = service.name;
    let ms = taaj::monotonic_ns().saturating_sub(began) / 1_000_000;
    match finished {
        Ok([pairs, mended, lost, unknown]) => {
            println!(
                "[{name}] scrubbed: {pairs} pairs, {mended} mended, {lost} lost, {unknown} unknown; {steps} steps in {ms} ms, the longest {} us; {} mended as read since mounted",
                longest / 1000,
                service.store.mended_on_reads()
            );
            let mut bytes = alloc::vec![Status::Ok as u8];
            bytes.extend_from_slice(&protocol::scrub_payload([pairs, mended, lost, unknown]));
            Answer { bytes, ..answer }.send();
        }
        Err(status) => {
            println!("[{name}] the scrub stopped: {}", status.describe());
            answer.refuse(status);
        }
    }
}

/// One step of a wipe owed since a crash (k184-rest-4), or by a wiped
/// removal just now (REMOVE_WIPED, k184-wipe-1), if one is under way:
/// begun at the mount or the removal, from where its record says, and
/// stepped as a wipe asked for is, so requests are answered meanwhile.
fn owed_wipe_step<S: Store>(service: &mut Service<S>) {
    match service.store.owed_wipe_step(WIPE_BUDGET) {
        None => {}
        Some(Ok(blocks)) => println!("[{}] the wipe a key file's removal owed is done: {blocks} blocks written with zeroes", service.name),
        Some(Err(status)) => println!("[{}] the wipe a key file's removal owed stopped: {}; again at the next mount", service.name, status.describe()),
    }
}

/// One file of a home being sealed with its user's key (k184-wipe-1,
/// begun by the log-in's USER_KEY_SET on a home made before per-user
/// keys), if one is: requests are answered between its steps.
fn reseal_step<S: Store>(service: &mut Service<S>) {
    match service.store.reseal_step() {
        None => {}
        Some(fileserver::ResealStep::Done { user, files, others }) => {
            let left = if others > 0 { alloc::format!("; {others} left with another user's key") } else { alloc::string::String::new() };
            println!("[{}] user {user}'s home sealed with their own key: {files} files written again{left}", service.name);
        }
        Some(fileserver::ResealStep::Stopped { user, status }) => {
            println!("[{}] user {user}'s home: sealing it with their key stopped: {}; again at their next log-in", service.name, status.describe())
        }
    }
}

/// One step of the discards that wait (j115-commit-2): up to
/// DISCARD_STEP_RUNS requests. The loop's wait comes back at once while
/// more wait (the time to wait for is past), so a request that comes
/// meanwhile is served between two steps.
fn idle_discards<S: Store>(service: &mut Service<S>) {
    use core::sync::atomic::Ordering::Relaxed;
    let before = taaj::disk::waits()[taaj::disk::Wait::DISCARD];
    let told = service.store.discard_step(DISCARD_STEP_RUNS);
    let after = taaj::disk::waits()[taaj::disk::Wait::DISCARD];
    IDLE_DISCARDS[0].fetch_add(1, Relaxed);
    IDLE_DISCARDS[1].fetch_add(u64::from(told), Relaxed);
    IDLE_DISCARDS[2].fetch_add(after.1 - before.1, Relaxed);
    IDLE_DISCARDS[3].fetch_add(after.0 - before.0, Relaxed);
    // Not the next request's waits (`Times::done` counts from here).
    service.times.waited = without_idle(service.times.waited, before, after);
}

/// `waited` (the times' last snapshot of the disk's waits) with the
/// discards' wait of an idle step taken out: from `before` to `after`.
fn without_idle(mut waited: [(u64, u64); taaj::disk::WAIT_KINDS], before: (u64, u64), after: (u64, u64)) -> [(u64, u64); taaj::disk::WAIT_KINDS] {
    let kind = taaj::disk::Wait::DISCARD;
    waited[kind].0 += after.0 - before.0;
    waited[kind].1 += after.1 - before.1;
    waited
}

/// One step of the trim under way, if there is one; its answer sent when
/// it is done - or fails, with why.
fn trim_step<S: Store>(service: &mut Service<S>) {
    let Some(trim) = service.trim.as_mut() else {
        owed_wipe_step(service);
        return;
    };
    let began = taaj::monotonic_ns();
    let result = service.store.trim_step(if trim.wipe { WIPE_BUDGET } else { TRIM_BUDGET });
    let took = taaj::monotonic_ns().saturating_sub(began);
    trim.steps += 1;
    trim.longest = trim.longest.max(took);
    let finished = match result {
        Ok(None) => return,
        Ok(Some(told)) => Ok(told),
        Err(status) => Err(status),
    };
    let Some(Trimming { answer, steps, longest, began, wipe }) = service.trim.take() else {
        return;
    };
    let name = service.name;
    let ms = taaj::monotonic_ns().saturating_sub(began) / 1_000_000;
    let (done, stopped) = if wipe { ("wiped", "the wipe") } else { ("trimmed", "the trim") };
    match finished {
        Ok(told) => {
            let what = if wipe { "written with zeroes" } else { "told to the disk" };
            println!("[{name}] {done}: {told} blocks {what}; {steps} steps in {ms} ms, the longest {} us", longest / 1000);
            let mut bytes = alloc::vec![Status::Ok as u8];
            bytes.extend_from_slice(&told.to_le_bytes());
            // A wipe's answer says it is one (TRIM_ZEROES).
            if wipe {
                bytes.extend_from_slice(&protocol::WIPED.to_le_bytes());
            }
            Answer { bytes, ..answer }.send();
        }
        Err(status) => {
            println!("[{name}] {stopped} stopped: {}", status.describe());
            answer.refuse(status);
        }
    }
}

/// The lock waiters `woken` have their locks: each is answered Ok - and
/// one whose answer cannot be sent (its client gave up just then) has
/// its lock let go again (`Locks::settle`), which may wake others. Those
/// `ended` - their node closed - are let go unanswered.
fn answer_waiters<S: Store>(locks: &mut Locks, nodes: &Nodes, store: &mut S, waiters: &mut Vec<(u64, Handle)>, woken: Vec<u64>, ended: &[u64]) {
    for token in ended {
        if let Some(channel) = take_waiter(waiters, *token) {
            let _ = taaj::close(channel);
        }
    }
    let mut queue = woken;
    while let Some(token) = queue.pop() {
        let delivered = match take_waiter(waiters, token) {
            Some(channel) => {
                let sent = taaj::send(channel, &[Status::Ok as u8], &[]).is_ok();
                let _ = taaj::close(channel);
                sent
            }
            None => false,
        };
        queue.extend(locks.settle(nodes, store, token, delivered));
    }
}

/// The waiter `token`'s answer channel, taken from the list and no longer
/// watched.
/// A message on one of the `Extra` channels (K109): given to it, and the
/// channel bound again - unless its last sender is gone. Ended by it:
/// the group's answers go, and `serve_extra` returns EXTRA_END.
fn extra_message<S: Store>(service: &mut Service<S>, index: usize) -> Served {
    let Some(extra) = service.extra.as_mut() else { return Served::Nothing };
    let Some(&channel) = extra.channels().get(index) else { return Served::Nothing };
    let mut handles = [0; 4];
    match taaj::receive(channel, &mut service.message, &mut handles) {
        Ok((n, count)) => {
            let ends = extra.served(service.store, index, &service.message[..n], &handles[..count]);
            service.message[..n].fill(0);
            bind(channel, EXTRA | index as u64);
            if ends { Served::Fail(EXTRA_END) } else { Served::Nothing }
        }
        // Its last sender gone: never woken for it again.
        Err(taaj::Error::PeerClosed) => {
            let _ = taaj::port_unbind(port(), EXTRA | index as u64);
            Served::Nothing
        }
        // Too long, or too many handles: the kernel keeps nothing of it
        // (as for a request, above). Bound again for the next.
        Err(_) => {
            bind(channel, EXTRA | index as u64);
            Served::Nothing
        }
    }
}

fn take_waiter(waiters: &mut Vec<(u64, Handle)>, token: u64) -> Option<Handle> {
    let at = waiters.iter().position(|(waiting, _)| *waiting == token)?;
    let (_, channel) = waiters.remove(at);
    let _ = taaj::port_unbind(port(), WAITER | token);
    Some(channel)
}

/// The next number `next_id` gives.
static NEXT_ID: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// A number for a new stream's or open node's keys.
fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, core::sync::atomic::Ordering::Relaxed) & 0xFFFF_FFFF
}

/// `next_id` made to give only numbers past every key in `names` (the
/// hold's "node.N", "watch.N", "live.N"): what a service started again
/// takes back it keeps anew under a key of its own numbers, while the
/// last one's are still being taken - and a keep under a name the hold
/// has lets the one kept there go. From 0 again, the new numbers met
/// the old: node.5, taken first (the hold lists in no order), was kept
/// again as node.2 before node.2 was taken; node.2's channel was let
/// go - a client's open file or private root ended, unseen - and
/// node.5's was taken back again in its place, and again: 3 of 6 lost
/// on one fs restart (boot64-test on m5-all-1, the review of its
/// channels left behind).
fn ids_past(names: &[String]) {
    let highest = names.iter().filter_map(|name| name.rsplit('.').next()?.parse::<u64>().ok()).max();
    if let Some(highest) = highest {
        NEXT_ID.fetch_max(highest + 1, core::sync::atomic::Ordering::Relaxed);
    }
}

/// SOCK_BIND or SOCK_CONNECT (unix-named-1, `fileserver::sockets`)
/// answered: the reply's length. `brought` is the request's second
/// handle - a bind's port, kept here if the bind is made; a connect's
/// end, sent into the listener's port if it may be - and is closed
/// here if it is not given on. The service holds nothing of a
/// connection after this.
fn socket_request<S: Store>(store: &mut S, nodes: &mut Nodes, ports: &mut fileserver::sockets::Ports, node: NodeId, message: &[u8], brought: Handle, reply: &mut [u8; MESSAGE_MAX]) -> usize {
    use fileserver::sockets::{bind_node, bound_note, connect_node, forget_stale, sent, Bound, SendError};
    // Still this service's to close: until the ports keep it (a bind)
    // or the kernel moves it into a port (a connect).
    let mut ours = Some(brought);
    // A listener that closed its end of its port is gone: its port may
    // be let go to make room.
    let gone = |port: Handle| matches!(taaj::object_wait_for(&[[port, abi::wait::READY]], Some(0)), Ok(Some(_)));
    let answered = match Request::decode(message) {
        None => Err(Status::BadRequest),
        Some(request) if request.op == protocol::SOCK_BIND => {
            // The client the bind is counted against (unix-named-2).
            let client = nodes.client(node).unwrap_or(node as u64);
            let made = port_end(brought).and_then(|()| {
                bind_node(nodes, store, node, &request, |path| {
                    let (closing, room) = ports.make_room(client, path, gone);
                    close_all(&closing);
                    room
                })
            });
            made.and_then(|Bound { path, kind, pid, node: identity }| {
                let (closing, kept) = ports.bind(&path, kind, pid, client, identity, brought, gone);
                close_all(&closing);
                match kept {
                    Ok(()) => {
                        ours = None;
                        bound_note(nodes, &path);
                        Ok(0)
                    }
                    Err(status) => {
                        // No room after all (make_room said there was):
                        // the node made goes again.
                        let _ = store.remove(&path);
                        Err(status)
                    }
                }
            })
        }
        Some(request) => {
            let found = connection_end(brought).and_then(|()| connect_node(nodes, store, node, &request));
            // Refused before a port: one kept at that path for a node no
            // longer there is let go now (the second review).
            if found.is_err() {
                if let Some(channel) = forget_stale(nodes, store, ports, node, request.name) {
                    close_all(&[channel]);
                }
            }
            found.and_then(|Bound { path, kind, pid, node: identity }| {
                let mut connection = [0u8; protocol::SOCK_CONNECTION_BYTES];
                connection[0] = protocol::SOCK_CONNECTION;
                connection[1..].copy_from_slice(&pid.to_le_bytes());
                // A refused send moves nothing: the end stays ours. Only an
                // end gone says the listener is (unix-named-2): no room in
                // the kernel is a refusal for now, and what the kernel
                // refused to move is the connector's doing, never the
                // listener's - neither costs the listener its port. Any
                // other refusal is the port's own only if it is no usable
                // channel any more (`sent`, the second review).
                let send = |port: Handle| {
                    let outcome = taaj::send(port, &connection, &[brought]).map_err(|error| match error {
                        Error::QueueFull => SendError::QueueFull,
                        Error::OutOfMemory => SendError::OutOfMemory,
                        Error::PeerClosed => SendError::PeerClosed,
                        _ => SendError::Other,
                    });
                    sent(outcome, || port_end(port).is_ok())
                };
                match ports.connect(&path, kind, identity, send) {
                    Ok(listener) => {
                        ours = None;
                        reply[1..5].copy_from_slice(&listener.to_le_bytes());
                        Ok(4)
                    }
                    Err((status, closing)) => {
                        close_all(closing.as_slice());
                        Err(status)
                    }
                }
            })
        }
    };
    if let Some(handle) = ours {
        let _ = taaj::close(handle);
    }
    match answered {
        Ok(length) => {
            reply[0] = Status::Ok as u8;
            1 + length
        }
        // Through a symbolic link: where it leads, for the client to go
        // on from with a new handle.
        Err(status) => nodes.link_answer(store, node, status, message, reply).unwrap_or_else(|| {
            reply[0] = status as u8;
            1
        }),
    }
}

/// Whether `handle`, brought as a bind's port, is one (unix-named-2): a
/// channel's end this service may send connections into (SEND) and
/// look at for its listener having gone (RECEIVE) - asked of the kernel
/// without waiting. BadRequest for anything else: an object that is no
/// channel would make every connect fail, and a port that cannot be
/// looked at would never be let go.
fn port_end(handle: Handle) -> Result<(), Status> {
    let writable = taaj::object_wait_for(&[[handle, abi::wait::WRITABLE]], Some(0));
    let readable = taaj::object_wait_for(&[[handle, abi::wait::READY]], Some(0));
    match (writable, readable) {
        (Ok(_), Ok(_)) => Ok(()),
        _ => Err(Status::BadRequest),
    }
}

/// Whether `handle`, brought as a connect's end, is a channel's end the
/// listener can use (SEND; the kernel checks TRANSFER as it moves it):
/// BadRequest if not (unix-named-2).
fn connection_end(handle: Handle) -> Result<(), Status> {
    match taaj::object_wait_for(&[[handle, abi::wait::WRITABLE]], Some(0)) {
        Ok(_) => Ok(()),
        Err(_) => Err(Status::BadRequest),
    }
}

/// What the hold must be told of the ports (unix-named-1), told: each
/// new or moved port kept again under "port.ID" with its channel, each
/// gone one forgotten. A path too long for the hold is not kept (that
/// port is lost if the service is started again).
fn hold_ports(ports: &mut fileserver::sockets::Ports, hold: Option<&taaj::hold::Hold>) {
    use fileserver::sockets::Held;
    let changes = ports.take_held();
    let Some(hold) = hold else { return };
    for change in changes {
        match change {
            Held::Keep(id) => {
                if let Some(port) = ports.get(id) {
                    let bytes = port.to_bytes();
                    if bytes.len() <= abi::keeper::DATA_MAX {
                        hold.keep(&alloc::format!("port.{id}"), &bytes, &[port.channel]);
                    }
                }
            }
            Held::Forget(id) => hold.forget(&alloc::format!("port.{id}")),
        }
    }
}

/// Lets stream `index` go: its channel closed, and no longer watched.
/// For an output stream the program writing finds nobody reading; for
/// an input stream the program reading finds the end.
fn close_stream(streams: &mut Vec<Open>, index: usize) {
    let open = streams.remove(index);
    let _ = taaj::port_unbind(port(), STREAM | open.id);
    let _ = taaj::port_unbind(port(), ROOM | open.id);
    let _ = taaj::close(open.channel);
}

/// Stream `index`'s channel is ready: messages for an output stream,
/// or the reader of an input stream gone. Every message already waiting
/// (up to STREAM_TURN) is taken, and their bytes added to the file
/// together: one commit. Returns whether the stream is still open.
fn take_from(name: &str, store: &mut impl Store, nodes: &mut Nodes, shared: &mut fileserver::shared::Shared, streams: &mut Vec<Open>, index: usize, message: &mut [u8; MESSAGE_MAX]) -> bool {
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut gathered: Vec<u8> = Vec::new();
    let mut open = true;
    for taken in 0..STREAM_TURN {
        // The first was said to be there; the rest only if they are.
        if taken > 0 && !matches!(taaj::poll(&[streams[index].channel]), Ok(Some(_))) {
            break;
        }
        match taaj::receive(streams[index].channel, message, &mut handles) {
            Ok((n, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle); // not part of a stream
                }
                if let Some(bytes) = fileserver::stream_data(&message[..n]) {
                    gathered.extend_from_slice(bytes);
                }
            }
            Err(_) => {
                // The writer is gone: what it sent first still counts.
                open = false;
                break;
            }
        }
    }
    // Into a file mapped shared (j79-shared-1): its dirty pages written
    // first, the stream's bytes put into its pages after.
    let path = match &streams[index].stream {
        Stream::Out { path } if !gathered.is_empty() => Some(path.clone()),
        _ => None,
    };
    let mapped = path.as_deref().and_then(|path| shared_stream_before(name, store, nodes, shared, path));
    // A file that cannot take more: the writer is told the only way a
    // stream can tell it, by nobody being there.
    let added = streams[index].stream.add(store, &gathered).is_ok();
    if let (Some(path), Some(mapped)) = (path.as_deref(), mapped) {
        shared_stream_after(name, store, nodes, shared, path, mapped);
    }
    // Bytes added to a file: a change, for the watches.
    if added && !gathered.is_empty() {
        if let Stream::Out { path } = &streams[index].stream {
            nodes.note(Change::new(What::Changed, path));
        }
    }
    if !added || !open {
        close_stream(streams, index);
        return false;
    }
    true
}

/// Everything already sent on the output streams, into their files.
fn empty_outputs(name: &str, store: &mut impl Store, nodes: &mut Nodes, shared: &mut fileserver::shared::Shared, streams: &mut Vec<Open>, message: &mut [u8; MESSAGE_MAX]) {
    let mut index = 0;
    while index < streams.len() {
        if !matches!(streams[index].stream, Stream::Out { .. }) {
            index += 1;
            continue;
        }
        let mut open = true;
        let mut turns = 0;
        // A turn takes up to STREAM_TURN messages; a few turns, so that
        // a writer that keeps the channel full cannot hold the requests
        // back for ever.
        while open && turns < 4 && matches!(taaj::poll(&[streams[index].channel]), Ok(Some(_))) {
            open = take_from(name, store, nodes, shared, streams, index, message);
            turns += 1;
        }
        // A stream closed is out of the list: the next is at `index`.
        if open {
            index += 1;
        }
    }
}

/// The input streams, sent on as far as their channels have room; one
/// at its end is closed.
fn send_inputs(store: &mut impl Store, streams: &mut Vec<Open>, message: &mut [u8; MESSAGE_MAX]) {
    let mut index = 0;
    while index < streams.len() {
        let mut open = true;
        streams[index].full = false;
        for _ in 0..STREAM_TURN {
            let Open { channel, stream, full, .. } = &mut streams[index];
            if !matches!(stream, Stream::In { .. }) {
                break;
            }
            let length = match stream.next(store, message) {
                Ok(0) | Err(_) => 0,
                Ok(length) => length,
            };
            if length == 0 {
                open = false;
                break;
            }
            match taaj::send(*channel, &message[..length], &[]) {
                Ok(()) => stream.sent(length),
                Err(Error::QueueFull) => {
                    *full = true;
                    break;
                }
                Err(_) => {
                    open = false;
                    break;
                }
            }
        }
        // Sent its turn and more to come: tried again soon.
        if open && matches!(streams[index].stream, Stream::In { .. }) && !streams[index].full {
            streams[index].full = true;
        }
        if open {
            index += 1;
        } else {
            close_stream(streams, index);
        }
    }
}

/// Whether the client's end of `channel` is closed: the channel says it
/// is ready, and has nothing but that to give. Anything a client sends
/// on a watch's channel is not for the service: dropped.
fn closed(channel: Handle) -> bool {
    let mut message = [0u8; MESSAGE_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
        match taaj::receive(channel, &mut message, &mut handles) {
            Ok((_, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            Err(_) => return true,
        }
    }
    false
}

/// Power's side of `fileserver::power`: Ready, on the watch channel.
struct PowerReady(Handle);

impl fileserver::power::PowerChannel for PowerReady {
    fn ready(&mut self) {
        let _ = taaj::power_ready(self.0);
    }
}

/// Every event waiting on the power.watch channel (fs-suspend-1). A
/// suspend coming: what is held committed, the device flushed, Ready -
/// and how long it took, in the log. The wake: nothing to redo, since
/// every change answered was on the disk. Power gone: nothing more to
/// hold for.
fn power_events<S: Store>(service: &mut Service<S>) -> Served {
    let Some(channel) = service.power else { return Served::Nothing };
    let name = service.name;
    let mut message = [0u8; 256];
    while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
        let n = match taaj::receive(channel, &mut message, &mut []) {
            Ok((n, _)) => n,
            Err(_) => {
                println!("[{name}] power is gone: suspends are no longer held");
                if let Some(hold) = service.hold.as_ref() {
                    hold.forget(POWER_HOLD);
                }
                let _ = taaj::port_unbind(port(), POWER);
                let _ = taaj::close(channel);
                service.power = None;
                return Served::Nothing;
            }
        };
        let Some(event) = protocols::power::Event::decode(&message[..n]) else { continue };
        let start = taaj::monotonic_ns();
        match fileserver::power::on_event(event.kind, service.store, &mut PowerReady(channel)) {
            Some(Ok(())) => {
                held_committed(service);
                let took = taaj::monotonic_ns() - start;
                println!("[{name}] suspend coming: what was held committed and the disk flushed in {}.{:03} ms; ready", took / 1_000_000, took / 1000 % 1000);
            }
            Some(Err(status)) => {
                println!("[{name}] suspend coming: the disk failed ({}); ready, and ending", status.describe());
                leave_lost_writes(service);
                return Served::Fail(3);
            }
            None if event.kind == abi::power::EVENT_WOKE => {
                println!("[{name}] woke: nothing to redo - every change answered was on the disk");
            }
            None => {}
        }
    }
    bind(channel, POWER);
    Served::Nothing
}

/// The watches' channels, as `fileserver::watch::Watchers` needs them:
/// this service's port (each watch's channel wakes it, under WATCH and
/// the watch's key), the hold (K146), and the system calls.
struct Channels<'a> {
    hold: Option<&'a taaj::hold::Hold>,
}

impl WatchChannels for Channels<'_> {
    fn closed(&mut self, channel: u64) -> bool {
        closed(channel)
    }

    fn send(&mut self, channel: u64, event: &[u8]) -> Sent {
        match taaj::send(channel, event, &[]) {
            Ok(()) => Sent::Done,
            Err(Error::QueueFull) => Sent::Full,
            Err(_) => Sent::Gone,
        }
    }

    fn bind(&mut self, channel: u64, key: u64) {
        bind(channel, WATCH | key);
    }

    fn let_go(&mut self, channel: u64, key: u64) {
        let _ = taaj::port_unbind(port(), WATCH | key);
        if let Some(hold) = self.hold {
            hold.forget(&alloc::format!("watch.{key}"));
        }
        let _ = taaj::close(channel);
    }
}

/// Sends one event on `channel`, OVERFLOWED first if one was lost
/// (`overflowed`); false if its client has gone.
fn send_on(channel: Handle, overflowed: &mut bool, event: &[u8]) -> bool {
    if *overflowed {
        match taaj::send(channel, &[protocol::event::OVERFLOWED], &[]) {
            Ok(()) => *overflowed = false,
            Err(Error::QueueFull) => return true,
            Err(_) => return false,
        }
    }
    match taaj::send(channel, event, &[]) {
        Ok(()) => true,
        Err(Error::QueueFull) => {
            *overflowed = true;
            true
        }
        Err(_) => false,
    }
}

/// Every live query told what `changes` changed in what it finds
/// (J113). One that cannot be answered any more hears ENDED and ends;
/// one whose client has gone ends.
fn tell_lives<S: Store>(lives: &mut Vec<Liver>, store: &mut S, changes: &[Change], hold: Option<&taaj::hold::Hold>) {
    if changes.is_empty() || lives.is_empty() {
        return;
    }
    // A file changed through a name outside a query's directory, told
    // through its names inside (live-links-1): asked once for all.
    let changes = fileserver::live::with_other_names(store, changes, lives.iter().map(|liver| &liver.live));
    lives.retain_mut(|liver| {
        let keep = match liver.live.update(store, &changes) {
            Ok(events) => events.iter().all(|event| send_on(liver.channel, &mut liver.overflowed, event)),
            Err(_) => {
                let _ = send_on(liver.channel, &mut liver.overflowed, &[protocol::event::ENDED]);
                false
            }
        };
        if !keep {
            if let Some(hold) = hold {
                hold.forget(&alloc::format!("live.{}", liver.key));
            }
            let _ = taaj::close(liver.channel);
        }
        keep
    });
}
