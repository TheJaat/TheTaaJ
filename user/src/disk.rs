//! A disk: the client side of the block service's protocol.
//!
//! The same shape as `files`: each request goes out with the end of a
//! fresh channel, and the reply comes back on it - or PeerClosed, if
//! the driver died first (or there is no disk at all).
//!
//! One sector fits in a message. More than one goes through a `Window`:
//! memory this process and the driver both see for the length of one
//! request. The request then says only "sectors 800 to 807"; the bytes
//! are already where both can reach them, and are copied once - between
//! the window and the device's own buffer - instead of being cut into
//! messages.

use abi::block;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::{Error, Handle};

/// Why a disk operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskError {
    /// The driver answered with this status.
    Refused(u8),
    Unreachable(Error),
}

impl DiskError {
    pub fn describe(self) -> &'static str {
        match self {
            DiskError::Refused(status) => block::describe(status),
            DiskError::Unreachable(Error::PeerClosed) => "no disk (or its driver stopped)",
            DiskError::Unreachable(Error::TimedOut) => "the disk driver is not answering",
            DiskError::Unreachable(_) => "the disk service cannot be reached",
        }
    }
}

pub struct Disk {
    requests: Handle,
}

/// Memory for moving many sectors at once: a memory object, mapped
/// here. Each request lends the driver a handle to it.
pub struct Window {
    memory: Handle,
    base: *mut u8,
    sectors: u32,
}

// SAFETY: a window's memory is mapped for it alone and unmapped when it
// is dropped; `base` is copied nowhere, so whichever thread has the
// window is the only one using that memory. Moving it to another thread
// of the same process (one address space) changes nothing: fs's unlock
// (K109) runs on a thread of its own, with the disk's region.
unsafe impl Send for Window {}

impl Window {
    /// A window big enough for `sectors` sectors (up to SECTORS_MAX).
    pub fn new(sectors: u32) -> Result<Window, Error> {
        let sectors = sectors.clamp(1, block::SECTORS_MAX);
        let memory = crate::memory_create(u64::from(sectors) * block::SECTOR as u64)?;
        match crate::memory_map(memory, true) {
            Ok(base) => Ok(Window { memory, base, sectors }),
            Err(error) => {
                let _ = crate::close(memory);
                Err(error)
            }
        }
    }

    pub fn sectors(&self) -> u32 {
        self.sectors
    }

    /// The window's bytes: what a read left there, or what a write is
    /// to send.
    pub fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the mapping, `sectors` sectors long, alive as long as
        // the window; the driver touches it only during a request, and
        // a request borrows the window for its whole length.
        unsafe { core::slice::from_raw_parts_mut(self.base, self.sectors as usize * block::SECTOR) }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = crate::memory_unmap(self.base);
        let _ = crate::close(self.memory);
    }
}

const REPLY_MAX: usize = 1 + block::SECTOR;

impl Disk {
    pub fn new(requests: Handle) -> Disk {
        Disk { requests }
    }

    /// One exchange; returns the payload length (after the status byte).
    fn call(&self, request: &[u8], reply: &mut [u8; REPLY_MAX]) -> Result<usize, DiskError> {
        self.call_with(request, None, reply)
    }

    /// One exchange, lending the driver `lent` - a handle that goes
    /// with the request, and is closed here if the request never left.
    fn call_with(&self, request: &[u8], lent: Option<Handle>, reply: &mut [u8; REPLY_MAX]) -> Result<usize, DiskError> {
        let (answer, theirs) = match crate::channel_create() {
            Ok(ends) => ends,
            Err(error) => {
                if let Some(lent) = lent {
                    let _ = crate::close(lent);
                }
                return Err(DiskError::Unreachable(error));
            }
        };
        let handles = [theirs, lent.unwrap_or(0)];
        let handles = &handles[..1 + usize::from(lent.is_some())];
        let sent = crate::send(self.requests, request, handles);
        if sent.is_err() {
            for &handle in handles {
                let _ = crate::close(handle);
            }
        }
        let deadline = crate::ticks() + crate::ANSWER_WAIT;
        let received = sent.and_then(|()| crate::receive_until(answer, reply, &mut [], deadline));
        let _ = crate::close(answer);
        match received.map_err(DiskError::Unreachable)? {
            (0, _) => Err(DiskError::Refused(block::BAD_REQUEST)),
            (n, _) if reply[0] == block::OK => Ok(n - 1),
            _ => Err(DiskError::Refused(reply[0])),
        }
    }

    /// (sectors, read-only)
    pub fn info(&self) -> Result<(u64, bool), DiskError> {
        self.info_depth().map(|(sectors, read_only, _)| (sectors, read_only))
    }

    /// (sectors, read-only, how many requests the driver takes at once -
    /// K10). A driver from before K10 said only the first two: 1.
    pub fn info_depth(&self) -> Result<(u64, bool, usize), DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&[block::INFO], &mut reply)?;
        if n < 9 {
            return Err(DiskError::Refused(block::BAD_REQUEST));
        }
        let depth = if n >= block::INFO_SIZE_V2 { usize::from(reply[10]).max(1) } else { 1 };
        Ok((u64::from_le_bytes(reply[1..9].try_into().unwrap_or([0; 8])), reply[9] != 0, depth))
    }

    pub fn read(&self, sector: u64, out: &mut [u8; block::SECTOR]) -> Result<(), DiskError> {
        let mut request = [0u8; block::REQUEST_SIZE];
        request[0] = block::READ;
        request[1..].copy_from_slice(&sector.to_le_bytes());
        let mut reply = [0u8; REPLY_MAX];
        match self.call(&request, &mut reply)? {
            block::SECTOR => {
                out.copy_from_slice(&reply[1..]);
                Ok(())
            }
            _ => Err(DiskError::Refused(block::BAD_REQUEST)),
        }
    }

    /// Everything written so far onto the medium (block::FLUSH): when this
    /// returns Ok, a power cut no longer loses it.
    pub fn flush(&self) -> Result<(), DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&[block::FLUSH], &mut reply).map(|_| ())
    }

    /// FLUSH, sent and not waited for (j115-14): answered, through the
    /// `Pending`, once every write the driver received before it is on
    /// the medium (`abi::block::INFO`) - so it may follow writes still in
    /// flight on the same channel.
    pub fn send_flush(&self) -> Result<Pending, DiskError> {
        let (answer, theirs) = crate::channel_create().map_err(DiskError::Unreachable)?;
        if let Err(error) = crate::send(self.requests, &[block::FLUSH], &[theirs]) {
            let _ = crate::close(theirs);
            let _ = crate::close(answer);
            return Err(DiskError::Unreachable(error));
        }
        Ok(Pending { answer, deadline: crate::ticks() + crate::ANSWER_WAIT })
    }

    /// DISCARD, sent and not waited for (j115-14): several may follow
    /// one another; the driver takes each in turn (`serve_queued` with
    /// nothing else in flight), so a client waits for the disk once for
    /// them all. Writes to those sectors still wait for every answer.
    pub fn send_discard(&self, first: u64, count: u32) -> Result<Pending, DiskError> {
        let (answer, theirs) = crate::channel_create().map_err(DiskError::Unreachable)?;
        if let Err(error) = crate::send(self.requests, &block::discard_request(first, count), &[theirs]) {
            let _ = crate::close(theirs);
            let _ = crate::close(answer);
            return Err(DiskError::Unreachable(error));
        }
        Ok(Pending { answer, deadline: crate::ticks() + crate::ANSWER_WAIT })
    }

    /// Whether the disk takes DISCARD (J117): its granularity and the
    /// most sectors one names, or None - also for a driver from before
    /// the protocol's version 3, which does not say.
    pub fn discard_info(&self) -> Result<Option<(u32, u32)>, DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&[block::INFO], &mut reply)?;
        if n < block::INFO_SIZE || reply[11] == 0 {
            return Ok(None);
        }
        let word = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap_or([0; 4]));
        Ok(Some((word(12).max(1), word(16))))
    }

    /// `count` sectors from `first` no longer needed (block::DISCARD).
    /// Refused(UNSUPPORTED) by a disk that takes none.
    pub fn discard(&self, first: u64, count: u32) -> Result<(), DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call(&block::discard_request(first, count), &mut reply).map(|_| ())
    }

    /// A request as raw bytes, with whatever handle the caller chooses
    /// to lend - for checking that the driver refuses wrong ones.
    pub fn raw(&self, request: &[u8], lent: Option<Handle>) -> Result<(), DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        self.call_with(request, lent, &mut reply).map(|_| ())
    }

    /// `count` sectors from `sector` on, into the start of `window`.
    pub fn read_many(&self, window: &mut Window, sector: u64, count: u32) -> Result<(), DiskError> {
        self.many(block::READ_MANY, window, sector, count)
    }

    /// The first `count` sectors' worth of `window`, to `sector` on.
    pub fn write_many(&self, window: &mut Window, sector: u64, count: u32) -> Result<(), DiskError> {
        self.many(block::WRITE_MANY, window, sector, count)
    }

    /// READ_MANY, sent and not waited for (K10): answered later, through
    /// the `Pending` - several can be out at once, up to the driver's
    /// depth (`info_depth`), each with a window of its own. `window`
    /// must not be read until the answer came.
    pub fn send_read_many(&self, window: &Window, sector: u64, count: u32) -> Result<Pending, DiskError> {
        self.send_many(block::READ_MANY, window, sector, count)
    }

    /// WRITE_MANY, sent and not waited for (K10). Two writes in flight
    /// together, or a write and a read, must not overlap: the disk may do
    /// them in either order (`abi::block::INFO`).
    pub fn send_write_many(&self, window: &Window, sector: u64, count: u32) -> Result<Pending, DiskError> {
        self.send_many(block::WRITE_MANY, window, sector, count)
    }

    fn send_many(&self, op: u8, window: &Window, sector: u64, count: u32) -> Result<Pending, DiskError> {
        if count == 0 || count > window.sectors {
            return Err(DiskError::Refused(block::BAD_REQUEST));
        }
        let mut request = [0u8; block::MANY_REQUEST_SIZE];
        request[0] = op;
        request[1..9].copy_from_slice(&sector.to_le_bytes());
        request[9..].copy_from_slice(&count.to_le_bytes());
        let rights = match op {
            block::READ_MANY => crate::rights::READ | crate::rights::WRITE,
            _ => crate::rights::READ,
        };
        let lent = crate::duplicate(window.memory, rights | crate::rights::TRANSFER).map_err(DiskError::Unreachable)?;
        let (answer, theirs) = match crate::channel_create() {
            Ok(ends) => ends,
            Err(error) => {
                let _ = crate::close(lent);
                return Err(DiskError::Unreachable(error));
            }
        };
        if let Err(error) = crate::send(self.requests, &request, &[theirs, lent]) {
            let _ = crate::close(theirs);
            let _ = crate::close(lent);
            let _ = crate::close(answer);
            return Err(DiskError::Unreachable(error));
        }
        Ok(Pending { answer, deadline: crate::ticks() + crate::ANSWER_WAIT })
    }

    fn many(&self, op: u8, window: &mut Window, sector: u64, count: u32) -> Result<(), DiskError> {
        if count == 0 || count > window.sectors {
            return Err(DiskError::Refused(block::BAD_REQUEST));
        }
        let mut request = [0u8; block::MANY_REQUEST_SIZE];
        request[0] = op;
        request[1..9].copy_from_slice(&sector.to_le_bytes());
        request[9..].copy_from_slice(&count.to_le_bytes());
        // The driver's own handle to the window, for this request: to
        // read what is to be written, or also to write what was read.
        let rights = match op {
            block::READ_MANY => crate::rights::READ | crate::rights::WRITE,
            _ => crate::rights::READ,
        };
        let lent = crate::duplicate(window.memory, rights | crate::rights::TRANSFER).map_err(DiskError::Unreachable)?;
        let mut reply = [0u8; REPLY_MAX];
        self.call_with(&request, Some(lent), &mut reply).map(|_| ())
    }

    pub fn write(&self, sector: u64, data: &[u8; block::SECTOR]) -> Result<(), DiskError> {
        let mut request = [0u8; block::REQUEST_SIZE + block::SECTOR];
        request[0] = block::WRITE;
        request[1..9].copy_from_slice(&sector.to_le_bytes());
        request[9..].copy_from_slice(data);
        let mut reply = [0u8; REPLY_MAX];
        self.call(&request, &mut reply).map(|_| ())
    }
}

/// A request sent and not answered yet (K10): the end of its reply
/// channel. Dropped unanswered, the answer is thrown away when it comes.
pub struct Pending {
    answer: Handle,
    /// As `call_with`'s: past it, the driver is taken as not answering.
    deadline: u64,
}

impl Pending {
    /// The channel the answer comes on: to wait for several at once with
    /// `object_wait` (whichever is answered first).
    pub fn handle(&self) -> Handle {
        self.answer
    }

    /// Until it is answered: Ok if the disk did it.
    pub fn wait(self) -> Result<(), DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        let received = crate::receive_until(self.answer, &mut reply, &mut [], self.deadline);
        match received.map_err(DiskError::Unreachable)? {
            (0, _) => Err(DiskError::Refused(block::BAD_REQUEST)),
            _ if reply[0] == block::OK => Ok(()),
            _ => Err(DiskError::Refused(reply[0])),
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = crate::close(self.answer);
    }
}

/// A stretch of a disk - the whole of it, or a partition - as the file
/// systems' code sees a device: TaajFS's 4 KiB blocks (`fs`), and FAT's
/// sectors (K12's installer, writing an EFI system partition). Each
/// request goes through `window`: one request to the driver for a
/// block, or for a run of them as long as the window.
pub struct Region {
    pub disk: Disk,
    window: Window,
    /// Where it is: from sector `start`, `sectors` long.
    pub start: u64,
    pub sectors: u64,
    /// More windows, for reads and writes in flight together (J78):
    /// made the first time a long run is read or runs are written, as
    /// many as the driver takes at once (its depth, asked then) and
    /// IN_FLIGHT at most.
    spare: alloc::vec::Vec<Window>,
    depth: Option<usize>,
    /// Whether the disk takes DISCARD (J117): its granularity and the
    /// most sectors a request names, asked once (`discards`); None
    /// within, from the first time it says UNSUPPORTED on.
    discard: Option<Option<(u32, u32)>>,
}

/// The time `fs` waits for the disk, by kind of request (J115): a read,
/// a write (a run of blocks in flight together, or one), a flush. Kept
/// only while `time_waits(true)` - the file service's timings (`etc/
/// fs-times`) - since a clock read costs about 0.4 us; read with
/// `waits()`. One file service per process, so one set for the process.
pub struct Wait;

static TIMING: AtomicBool = AtomicBool::new(false);
/// Per kind: nanoseconds waited, and how many requests.
static WAITED: [(AtomicU64, AtomicU64); WAIT_KINDS] = [
    (AtomicU64::new(0), AtomicU64::new(0)),
    (AtomicU64::new(0), AtomicU64::new(0)),
    (AtomicU64::new(0), AtomicU64::new(0)),
    (AtomicU64::new(0), AtomicU64::new(0)),
];

/// How many kinds of wait are kept: read, write, flush, discard.
pub const WAIT_KINDS: usize = 4;

impl Wait {
    pub const READ: usize = 0;
    pub const WRITE: usize = 1;
    pub const FLUSH: usize = 2;
    /// A DISCARD (J117), one per request: a commit's, for the blocks
    /// the commit before it freed.
    pub const DISCARD: usize = 3;

    /// Times what follows until it is dropped, if timing is on.
    fn start(kind: usize) -> Option<WaitTimer> {
        TIMING.load(Ordering::Relaxed).then(|| WaitTimer { kind, since: crate::monotonic_ns() })
    }

    /// One request of `kind` counted, its time inside another's (a FLUSH
    /// sent behind writes, j115-14), if timing is on.
    fn count(kind: usize) {
        if TIMING.load(Ordering::Relaxed) {
            WAITED[kind].1.fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct WaitTimer {
    kind: usize,
    since: u64,
}

impl Drop for WaitTimer {
    fn drop(&mut self) {
        let (waited, count) = &WAITED[self.kind];
        waited.fetch_add(crate::monotonic_ns().saturating_sub(self.since), Ordering::Relaxed);
        count.fetch_add(1, Ordering::Relaxed);
    }
}

/// Starts or stops keeping the disk's waits.
pub fn time_waits(on: bool) {
    TIMING.store(on, Ordering::Relaxed);
}

/// The disk's waits so far, per kind (`Wait::READ`, `WRITE`, `FLUSH`,
/// `DISCARD`): (nanoseconds, requests).
pub fn waits() -> [(u64, u64); WAIT_KINDS] {
    core::array::from_fn(|kind| (WAITED[kind].0.load(Ordering::Relaxed), WAITED[kind].1.load(Ordering::Relaxed)))
}

/// The most requests a Region keeps in flight at once.
const IN_FLIGHT: usize = 4;

const BLOCK_SECTORS: u64 = (taajfs::format::BLOCK_SIZE / block::SECTOR) as u64;

/// Whether a request of this process found the driver gone (its channel
/// closed): the driver died, and init starts another. fs reads it when a
/// write failed (`driver_stopped`): a driver that stopped is not a disk
/// that refuses writes, and is no reason to leave the disk alone (K215's
/// rest after a refused write, disk-gone-1; found by kill64-test).
static DRIVER_STOPPED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Whether a request of this process found the disk's driver gone.
pub fn driver_stopped() -> bool {
    DRIVER_STOPPED.load(core::sync::atomic::Ordering::Relaxed)
}

fn device_error(what: &'static str) -> impl Fn(DiskError) -> taajfs::DeviceError {
    move |error| taajfs::DeviceError {
        what: {
            if error == DiskError::Unreachable(Error::PeerClosed) {
                DRIVER_STOPPED.store(true, core::sync::atomic::Ordering::Relaxed);
            }
            what
        },
        code: match error {
            DiskError::Refused(status) => Some(i64::from(status)),
            DiskError::Unreachable(_) => None,
        },
    }
}

impl Region {
    pub fn new(disk: Disk, window: Window, start: u64, sectors: u64) -> Region {
        Region { disk, window, start, sectors, spare: alloc::vec::Vec::new(), depth: None, discard: None }
    }

    /// Whether the disk takes discards: its granularity and the most
    /// sectors one request names, asked of the driver the first time
    /// only. A disk that cannot be asked takes none.
    pub fn discard_info(&mut self) -> Option<(u32, u32)> {
        *self.discard.get_or_insert_with(|| self.disk.discard_info().ok().flatten())
    }

    /// The window numbered `n`: 0 the first, then the spares.
    fn window_mut(&mut self, n: usize) -> &mut Window {
        if n == 0 { &mut self.window } else { &mut self.spare[n - 1] }
    }

    /// The window numbered `n`, to lend.
    fn window_ref(&self, n: usize) -> &Window {
        if n == 0 { &self.window } else { &self.spare[n - 1] }
    }

    /// How many windows reads and writes may use at once: the driver's depth, and
    /// IN_FLIGHT, at most - as many as could be made.
    fn windows_at_once(&mut self) -> usize {
        let depth = *self.depth.get_or_insert_with(|| self.disk.info_depth().map_or(1, |(_, _, depth)| depth.max(1)));
        let wanted = depth.min(IN_FLIGHT);
        while 1 + self.spare.len() < wanted {
            match Window::new(self.window.sectors()) {
                Ok(window) => self.spare.push(window),
                // No memory for another: fewer at once.
                Err(_) => break,
            }
        }
        (1 + self.spare.len()).min(wanted)
    }

    fn first_sector(&self, number: u32) -> Result<u64, taajfs::DeviceError> {
        let first = u64::from(number) * BLOCK_SECTORS;
        if first + BLOCK_SECTORS > self.sectors {
            return Err(taajfs::DeviceError::new("block past the end of the disk"));
        }
        Ok(self.start + first)
    }

    /// Sectors `first...` of the region, to or from `buffer` (a whole
    /// number of sectors), as many requests as the window needs.
    fn sectors_io(&mut self, write: bool, first: u64, buffer: &mut [u8]) -> Result<(), DiskError> {
        let count = (buffer.len() / block::SECTOR) as u64;
        if buffer.len() % block::SECTOR != 0 || first.checked_add(count).is_none_or(|end| end > self.sectors) {
            return Err(DiskError::Refused(block::BAD_REQUEST));
        }
        let per = self.window.sectors() as usize * block::SECTOR;
        for (n, part) in buffer.chunks_mut(per).enumerate() {
            let at = self.start + first + (n * per / block::SECTOR) as u64;
            let sectors = (part.len() / block::SECTOR) as u32;
            if write {
                self.window.bytes()[..part.len()].copy_from_slice(part);
                self.disk.write_many(&mut self.window, at, sectors)?;
            } else {
                self.disk.read_many(&mut self.window, at, sectors)?;
                part.copy_from_slice(&self.window.bytes()[..part.len()]);
            }
        }
        Ok(())
    }
}

impl taajfs::BlockDevice for Region {
    /// Blocks no tree of the volume needs (J117), told to the disk:
    /// rounded inward to its granularity and split at its most, sectors
    /// of the disk's own (`taajfs::discard_pieces`). Nothing, for a disk
    /// that takes no discards; a disk that answers UNSUPPORTED is asked
    /// for none again, and the volume is not told - discarding is a
    /// saving, never something a change needs.
    ///
    /// Each request is answered before the next is sent, and before this
    /// returns: so no write to those sectors - the volume's, later - is
    /// sent before the discard's answer, as the protocol asks.
    /// (fstools-1: TRIM is refused, not counted, on a disk that takes
    /// none.)
    fn discards(&mut self) -> bool {
        self.discard_info().is_some()
    }

    /// The disk's, or the partition's, size as found when the volume was
    /// mounted (fstools-1: what `growfs` grows to). A disk grown while
    /// the system runs is seen at the next mount.
    fn blocks(&mut self) -> Option<u32> {
        Some(u32::try_from(self.sectors / BLOCK_SECTORS).unwrap_or(u32::MAX))
    }

    fn discard(&mut self, first: u32, count: u32) -> Result<(), taajfs::DeviceError> {
        let Some((granularity, max)) = self.discard_info() else { return Ok(()) };
        let end = u64::from(first) + u64::from(count);
        if end * BLOCK_SECTORS > self.sectors {
            return Err(taajfs::DeviceError::new("discard past the end of the disk"));
        }
        for (at, sectors) in taajfs::discard_pieces(self.start, BLOCK_SECTORS, first, count, granularity, max) {
            let _wait = Wait::start(Wait::DISCARD);
            match self.disk.discard(at, sectors) {
                Ok(()) => {}
                Err(DiskError::Refused(block::UNSUPPORTED)) => {
                    self.discard = Some(None);
                    return Ok(());
                }
                Err(error) => return Err(device_error("disk discard")(error)),
            }
        }
        Ok(())
    }

    /// Every run's pieces sent before the first answer is waited for
    /// (j115-14), up to IN_FLIGHT at once: a batch of small files' freed
    /// blocks is many short runs, and each was a round trip of its own.
    /// Every request sent is answered before this returns, so no write
    /// to those sectors - the volume's, later - goes before its answer,
    /// as the protocol asks. A run is counted told if all its pieces
    /// were; a disk that answers UNSUPPORTED is asked for none again.
    fn discard_runs(&mut self, runs: &[(u32, u32)]) -> u32 {
        let Some((granularity, max)) = self.discard_info() else {
            // As `discard`: nothing to tell, and nothing failed.
            return runs.iter().map(|&(_, count)| count).sum();
        };
        let _wait = Wait::start(Wait::DISCARD);
        // (run index, its answer)
        let mut out: alloc::collections::VecDeque<(usize, Pending)> = alloc::collections::VecDeque::new();
        let mut failed = alloc::vec![false; runs.len()];
        let mut unsupported = false;
        // The timer counts one request; the others counted as sent.
        let mut sent = 0usize;
        let take = |pending: Pending, run: usize, failed: &mut [bool], unsupported: &mut bool| match pending.wait() {
            Ok(()) => {}
            Err(DiskError::Refused(block::UNSUPPORTED)) => {
                *unsupported = true;
                failed[run] = true;
            }
            Err(_) => failed[run] = true,
        };
        'runs: for (index, &(first, count)) in runs.iter().enumerate() {
            if u64::from(first).saturating_add(u64::from(count)) * BLOCK_SECTORS > self.sectors {
                failed[index] = true;
                continue;
            }
            for (at, sectors) in taajfs::discard_pieces(self.start, BLOCK_SECTORS, first, count, granularity, max) {
                if out.len() >= IN_FLIGHT {
                    let (run, pending) = out.pop_front().expect("in flight");
                    take(pending, run, &mut failed, &mut unsupported);
                }
                if unsupported {
                    break 'runs;
                }
                if sent > 0 {
                    Wait::count(Wait::DISCARD);
                }
                sent += 1;
                match self.disk.send_discard(at, sectors) {
                    Ok(pending) => out.push_back((index, pending)),
                    Err(_) => {
                        failed[index] = true;
                        break 'runs;
                    }
                }
            }
        }
        for (run, pending) in out {
            take(pending, run, &mut failed, &mut unsupported);
        }
        if unsupported {
            self.discard = Some(None);
            // The volume is not told: discarding is a saving, never
            // something a change needs (`discard`).
            return runs.iter().map(|&(_, count)| count).sum();
        }
        runs.iter().zip(&failed).filter(|(_, &failed)| !failed).map(|(&(_, count), _)| count).sum()
    }

    fn read_block(&mut self, number: u32, buffer: &mut taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        let _wait = Wait::start(Wait::READ);
        let first = self.first_sector(number)?;
        self.disk.read_many(&mut self.window, first, BLOCK_SECTORS as u32).map_err(device_error("disk read"))?;
        buffer.copy_from_slice(&self.window.bytes()[..taajfs::format::BLOCK_SIZE]);
        Ok(())
    }

    /// A run longer than a window: its pieces read with several in
    /// flight at once (J78), as `write_runs` writes them; each copied out
    /// in order as its answer comes. Every request sent is waited for.
    fn read_blocks(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), taajfs::DeviceError> {
        let _wait = Wait::start(Wait::READ);
        const BLOCK: usize = taajfs::format::BLOCK_SIZE;
        let per_request = (self.window.sectors() as usize * block::SECTOR / BLOCK).max(1);
        let mut pieces = alloc::vec::Vec::new();
        for (n, part) in buffer.chunks_mut(per_request * BLOCK).enumerate() {
            let blocks = (part.len() / BLOCK) as u32;
            let start = self.first_sector(first + (n * per_request) as u32)?;
            if start + u64::from(blocks) * BLOCK_SECTORS > self.start + self.sectors {
                return Err(taajfs::DeviceError::new("block past the end of the disk"));
            }
            pieces.push((start, blocks * BLOCK_SECTORS as u32, part));
        }
        if pieces.len() == 1 {
            let (start, sectors, part) = pieces.pop().expect("one");
            self.disk.read_many(&mut self.window, start, sectors).map_err(device_error("disk read"))?;
            part.copy_from_slice(&self.window.bytes()[..part.len()]);
            return Ok(());
        }
        let windows = self.windows_at_once();
        // (window, pending, the piece it fills)
        let mut out: alloc::collections::VecDeque<(usize, Pending, &mut [u8])> = alloc::collections::VecDeque::new();
        let mut failed = None;
        let take = |region: &mut Region, (window, pending, part): (usize, Pending, &mut [u8]), failed: &mut Option<DiskError>| match pending.wait() {
            Ok(()) => part.copy_from_slice(&region.window_mut(window).bytes()[..part.len()]),
            Err(error) => {
                failed.get_or_insert(error);
            }
        };
        for (start, sectors, part) in pieces {
            let free = (0..windows).find(|w| !out.iter().any(|(busy, _, _)| busy == w));
            let window = match free {
                Some(window) => window,
                None => {
                    let Some(oldest) = out.pop_front() else { break };
                    let window = oldest.0;
                    take(self, oldest, &mut failed);
                    if failed.is_some() {
                        break;
                    }
                    window
                }
            };
            match self.disk.send_read_many(self.window_ref(window), start, sectors) {
                Ok(pending) => out.push_back((window, pending, part)),
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        for piece in out {
            take(self, piece, &mut failed);
        }
        match failed {
            Some(error) => Err(device_error("disk read")(error)),
            None => Ok(()),
        }
    }

    fn write_block(&mut self, number: u32, buffer: &taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        let _wait = Wait::start(Wait::WRITE);
        let first = self.first_sector(number)?;
        self.window.bytes()[..taajfs::format::BLOCK_SIZE].copy_from_slice(buffer);
        self.disk.write_many(&mut self.window, first, BLOCK_SECTORS as u32).map_err(device_error("disk write"))
    }

    fn write_blocks(&mut self, first: u32, buffer: &[u8]) -> Result<(), taajfs::DeviceError> {
        self.write_runs(&[(first, buffer)])
    }

    /// Each run cut into pieces as long as a window, and the pieces
    /// written with several in flight at once (J78) - each in a window
    /// of its own, sent without waiting, the oldest waited for when every
    /// window is out. Runs never overlap (the cache's are of distinct
    /// blocks), which is what writes in flight together must not do.
    /// Every request sent is waited for before this returns, an error or
    /// not: a window is not reused, nor this returned from, while the
    /// driver may still read it.
    fn write_runs(&mut self, runs: &[(u32, &[u8])]) -> Result<(), taajfs::DeviceError> {
        self.write_pieces(runs, false)
    }

    /// The runs, and a FLUSH sent behind them as soon as the last piece
    /// is sent, not when its answer comes (j115-14): the driver answers
    /// a FLUSH only once every write it received before it is on the
    /// medium (`abi::block::INFO`; `serve` takes requests in order,
    /// `serve_queued` holds a FLUSH back until nothing is in flight), and
    /// a channel keeps its messages in order. So it covers every piece,
    /// as the flush after `write_runs` did, with one wait for the disk
    /// instead of two in a row: a commit's last two round trips to the
    /// driver were the writes' answers and then the flush.
    fn write_runs_flushed(&mut self, runs: &[(u32, &[u8])]) -> Result<(), taajfs::DeviceError> {
        self.write_pieces(runs, true)
    }

    fn flush(&mut self) -> Result<(), taajfs::DeviceError> {
        let _wait = Wait::start(Wait::FLUSH);
        self.disk.flush().map_err(device_error("disk flush"))
    }
}

impl Region {
    /// `write_runs`, and with `flush` the FLUSH behind them
    /// (`write_runs_flushed`). The writes' time is a write's wait, the
    /// FLUSH counted as a flush (its time inside the write's).
    fn write_pieces(&mut self, runs: &[(u32, &[u8])], flush: bool) -> Result<(), taajfs::DeviceError> {
        let _wait = Wait::start(Wait::WRITE);
        const BLOCK: usize = taajfs::format::BLOCK_SIZE;
        let per = self.window.sectors() as usize / BLOCK_SECTORS as usize * BLOCK;
        if per == 0 {
            return Err(taajfs::DeviceError::new("a window smaller than a block"));
        }
        // Every piece checked before anything is sent.
        let mut pieces = alloc::vec::Vec::new();
        for &(first, buffer) in runs {
            if buffer.len() % BLOCK != 0 {
                return Err(taajfs::DeviceError::new("a run that is not whole blocks"));
            }
            for (n, part) in buffer.chunks(per).enumerate() {
                let start = self.first_sector(first + (n * per / BLOCK) as u32)?;
                let sectors = (part.len() / block::SECTOR) as u64;
                if start + sectors > self.start + self.sectors {
                    return Err(taajfs::DeviceError::new("block past the end of the disk"));
                }
                pieces.push((start, part));
            }
        }
        let windows = self.windows_at_once();
        let mut out: alloc::collections::VecDeque<(usize, Pending)> = alloc::collections::VecDeque::new();
        let mut failed = None;
        for (start, part) in pieces {
            let free = (0..windows).find(|w| !out.iter().any(|(busy, _)| busy == w));
            let window = match free {
                Some(window) => window,
                None => {
                    let Some((window, pending)) = out.pop_front() else { break };
                    if let Err(error) = pending.wait() {
                        failed = Some(error);
                        break;
                    }
                    window
                }
            };
            let target = self.window_mut(window);
            target.bytes()[..part.len()].copy_from_slice(part);
            let sectors = (part.len() / block::SECTOR) as u32;
            match self.disk.send_write_many(self.window_ref(window), start, sectors) {
                Ok(pending) => out.push_back((window, pending)),
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        // The FLUSH behind every piece sent - only if all were: one that
        // could not be sent is an error anyway, and the flush then says
        // nothing the caller relies on.
        let flushed = match (flush, &failed) {
            (true, None) => {
                Wait::count(Wait::FLUSH);
                Some(self.disk.send_flush())
            }
            _ => None,
        };
        for (_, pending) in out {
            if let Err(error) = pending.wait() {
                failed.get_or_insert(error);
            }
        }
        // Its answer waited for whatever the writes said: nothing of this
        // request is left in flight when this returns.
        let flushed = flushed.map(|sent| sent.and_then(Pending::wait));
        match (failed, flushed) {
            (Some(error), _) => Err(device_error("disk write")(error)),
            (None, Some(Err(error))) => Err(device_error("disk flush")(error)),
            (None, _) => Ok(()),
        }
    }
}

impl fat::device::Sectors for Region {
    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), fat::device::DeviceError> {
        self.sectors_io(false, first, buffer).map_err(|_| fat::device::DeviceError::new("disk read"))
    }

    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), fat::device::DeviceError> {
        // `sectors_io` takes the buffer mutably (it reads into it too):
        // a write goes through a copy, a window's length at a time.
        let per = self.window.sectors() as usize * block::SECTOR;
        let mut copy = alloc::vec![0u8; per.min(buffer.len())];
        for (n, part) in buffer.chunks(per).enumerate() {
            copy[..part.len()].copy_from_slice(part);
            let at = first + (n * per / block::SECTOR) as u64;
            self.sectors_io(true, at, &mut copy[..part.len()]).map_err(|_| fat::device::DeviceError::new("disk write"))?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), fat::device::DeviceError> {
        self.disk.flush().map_err(|_| fat::device::DeviceError::new("disk flush"))
    }
}
