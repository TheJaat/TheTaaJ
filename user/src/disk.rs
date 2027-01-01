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
        let sent = send_room(self.requests, request, handles);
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

    /// Whether the disk takes DISCARD (J117): its granularity and the
    /// most sectors one names, or None - also for a driver from before
    /// the protocol's version 3, which does not say.
    pub fn discard_info(&self) -> Result<Option<(u32, u32)>, DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&[block::INFO], &mut reply)?;
        if n < block::INFO_SIZE_V3 || reply[11] == 0 {
            return Ok(None);
        }
        let word = |at: usize| u32::from_le_bytes(reply[at..at + 4].try_into().unwrap_or([0; 4]));
        Ok(Some((word(12).max(1), word(16))))
    }

    /// Whether the disk takes WRITE_MANY_FUA (j115-commit-2): false also
    /// for a driver from before the protocol's version 4, which does not
    /// say.
    pub fn fua_info(&self) -> Result<bool, DiskError> {
        let mut reply = [0u8; REPLY_MAX];
        let n = self.call(&[block::INFO], &mut reply)?;
        Ok(n >= block::INFO_SIZE && reply[20] != 0)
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

    /// WRITE_MANY_FUA, sent and not waited for (j115-commit-2): as
    /// `send_write_many`, answered only once the sectors are on the
    /// medium. Only to a disk whose INFO says it takes it (`fua_info`).
    pub fn send_write_many_fua(&self, window: &Window, sector: u64, count: u32) -> Result<Pending, DiskError> {
        self.send_many(block::WRITE_MANY_FUA, window, sector, count)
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
        if let Err(error) = send_room(self.requests, &request, &[theirs, lent]) {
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
    /// (A caller that sends to it itself - the installer, mnt - does so
    /// with no write sent early in flight: only the file service's cache
    /// writes early, through `write_early`, and every request of the
    /// region's own waits for those first.)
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
    /// Whether the disk takes WRITE_MANY_FUA (j115-commit-2): asked once,
    /// the first time a durable write is asked for; false from the first
    /// time it says UNSUPPORTED on.
    fua: Option<bool>,
    /// Whether this region has sent a write since its last FLUSH was
    /// answered (j115-commit-2): a durable write by FUA alone is durable
    /// for itself only, so any write before it still needs the FLUSH.
    unflushed: bool,
    /// Write-behind (speed-write-1, `write_early`): the requests sent
    /// early and not yet answered, oldest first - each its window (which
    /// no other request uses until it is answered), its sectors and its
    /// answer to come. Every other request waits for all of them first
    /// (`settle_early`).
    early: alloc::collections::VecDeque<Early>,
    /// Whether one of them failed - refused, or the driver not answering -
    /// since `early_written` last said: then it says so, and the volume
    /// writes those blocks again.
    early_failed: bool,
}

/// A write sent early (`Region::write_early`): its window, its sectors
/// `first..end`, and its answer to come.
struct Early {
    window: usize,
    first: u64,
    end: u64,
    pending: Pending,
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

/// The most requests a Region keeps in flight at once, a window of
/// abi::block::SECTORS_MAX each: the drivers' own most (their DEPTH_MAX,
/// 8). fs-bulk-2: 4 until then; 8 took a big write's commit from 37.8 to
/// 29.7 us a 64 KiB write, its fsync from 3.6 to 2.7 ms - 1 MiB of
/// windows, made only as the driver's depth allows and memory gives.
/// The driver's channel is every Region's of the disk (CHANNEL_QUEUE_MAX
/// messages): a send that finds it full is sent again when room comes
/// (`send_room`, woken by the channel); still full at ANSWER_WAIT, this
/// Region's oldest request is waited for and it is sent again
/// (`queue_full`) - never a failed write.
const IN_FLIGHT: usize = 8;

/// A request sent to the driver's channel, again while that channel is
/// full of requests (other Regions' and Disks' too), until ANSWER_WAIT
/// has passed: a FLUSH, a block written, any request, refused only by
/// the driver or a queue full that long (`fileserver::resend`, the
/// coordinator's review of fs-bulk-2: a refused FLUSH was a failed
/// commit). Between tries it waits for the channel to have room (K64's
/// WRITABLE: woken the moment the driver takes a request, the review:
/// not a tick's sleep), the processor yielded if that wait fails. The
/// handles stay the caller's while the send is refused, as they are on
/// any refused send (all of them or none).
fn send_room(requests: Handle, request: &[u8], handles: &[Handle]) -> Result<(), Error> {
    let deadline = crate::ticks() + crate::ANSWER_WAIT;
    fileserver::resend::send_until(
        || crate::send(requests, request, handles),
        |error| *error == Error::QueueFull,
        |_| {
            if crate::wait_writable(requests, Some(deadline)).is_err() {
                crate::yield_now();
            }
        },
        crate::ticks,
        deadline,
    )
}

/// Whether a send to the driver failed only for its channel being full
/// of requests (other Regions' too), with one of ours still to answer:
/// waited for, the send is tried again.
fn queue_full(error: &DiskError, pending: usize) -> bool {
    pending > 0 && *error == DiskError::Unreachable(Error::QueueFull)
}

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
        // (`unflushed` from the start: what was written before this
        // region was made is not known to be flushed.)
        Region { disk, window, start, sectors, spare: alloc::vec::Vec::new(), depth: None, discard: None, fua: None, unflushed: true, early: alloc::collections::VecDeque::new(), early_failed: false }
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

    fn first_sector(&self, number: u64) -> Result<u64, taajfs::DeviceError> {
        let first = number.checked_mul(BLOCK_SECTORS).ok_or(taajfs::DeviceError::new("block past the end of the disk"))?;
        if first + BLOCK_SECTORS > self.sectors {
            return Err(taajfs::DeviceError::new("block past the end of the disk"));
        }
        Ok(self.start + first)
    }

    /// `write_runs`' work (J78), each piece a WRITE_MANY - or with `fua`
    /// a WRITE_MANY_FUA (j115-commit-2, `write_runs_durable`).
    fn send_runs(&mut self, runs: &[(u64, &[u8])], fua: bool) -> Result<(), taajfs::DeviceError> {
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
                let start = self.piece_start(first + (n * per / BLOCK) as u64, part.len() / BLOCK)?;
                pieces.push((start, Piece::Bytes(part)));
            }
        }
        self.send_pieces(pieces, fua)
    }

    /// `send_runs` for runs given as the blocks themselves
    /// (`write_block_runs`, fs-bulk-1): each block copied straight into
    /// the window its piece goes in - the one copy of its bytes here.
    fn send_block_runs(&mut self, runs: &[(u64, &[&taajfs::format::Block])], fua: bool) -> Result<(), taajfs::DeviceError> {
        let per = self.window.sectors() as usize / BLOCK_SECTORS as usize;
        if per == 0 {
            return Err(taajfs::DeviceError::new("a window smaller than a block"));
        }
        let mut pieces = alloc::vec::Vec::new();
        for &(first, blocks) in runs {
            for (n, part) in blocks.chunks(per).enumerate() {
                let start = self.piece_start(first + (n * per) as u64, part.len())?;
                pieces.push((start, Piece::Blocks(part)));
            }
        }
        self.send_pieces(pieces, fua)
    }

    /// The first sector of `blocks` blocks from block `first`, if they
    /// are all on the region.
    fn piece_start(&self, first: u64, blocks: usize) -> Result<u64, taajfs::DeviceError> {
        let start = self.first_sector(first)?;
        if start + blocks as u64 * BLOCK_SECTORS > self.start + self.sectors {
            return Err(taajfs::DeviceError::new("block past the end of the disk"));
        }
        Ok(start)
    }

    /// Every write sent early answered (speed-write-1): waited for, oldest
    /// first, a failure noted for `early_written`. Called before any other
    /// request, so that nothing is read, written again, discarded or
    /// flushed while an early write of it may still land, and no window
    /// is used while the driver may still read it.
    fn settle_early(&mut self) {
        while let Some(early) = self.early.pop_front() {
            self.answered_early(early);
        }
    }

    /// One write sent early waited for; a failure noted. One not answered
    /// at all (the driver slow past ANSWER_WAIT, or gone) may still be
    /// read out of its window later: that window is never filled again -
    /// a new one takes its place (second review of speed-write-1), so what
    /// the driver may still write is only the bytes it was sent. (The
    /// commit that follows fails all the same: `early_written`.)
    fn answered_early(&mut self, early: Early) {
        let _wait = Wait::start(Wait::WRITE);
        match early.pending.wait() {
            Ok(()) => {}
            Err(error) => {
                self.early_failed = true;
                if matches!(error, DiskError::Unreachable(_)) {
                    if let Ok(fresh) = Window::new(self.window.sectors()) {
                        *self.window_mut(early.window) = fresh;
                    }
                }
            }
        }
    }

    /// The pieces - each no longer than a window, checked - written with
    /// several in flight at once, as `write_runs` says.
    fn send_pieces(&mut self, pieces: alloc::vec::Vec<(u64, Piece<'_>)>, fua: bool) -> Result<(), taajfs::DeviceError> {
        self.settle_early();
        let _wait = Wait::start(Wait::WRITE);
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
            let target = self.window_mut(window).bytes();
            let length = part.fill(target);
            let sectors = (length / block::SECTOR) as u32;
            loop {
                let sent = if fua {
                    self.disk.send_write_many_fua(self.window_ref(window), start, sectors)
                } else {
                    self.disk.send_write_many(self.window_ref(window), start, sectors)
                };
                match sent {
                    Ok(pending) => {
                        out.push_back((window, pending));
                        break;
                    }
                    // The driver's queue full: our oldest answered, then
                    // this one sent again (the review: a refused write).
                    Err(error) if queue_full(&error, out.len()) => {
                        let (_, oldest) = out.pop_front().expect("one pending");
                        if let Err(error) = oldest.wait() {
                            failed = Some(error);
                            break;
                        }
                    }
                    Err(error) => {
                        failed = Some(error);
                        break;
                    }
                }
            }
            if failed.is_some() {
                break;
            }
        }
        for (_, pending) in out {
            if let Err(error) = pending.wait() {
                failed.get_or_insert(error);
            }
        }
        match failed {
            Some(error) => Err(device_error("disk write")(error)),
            None => Ok(()),
        }
    }

    /// Whether the disk takes WRITE_MANY_FUA, asked once (`Disk::fua_info`).
    fn takes_fua(&mut self) -> bool {
        *self.fua.get_or_insert_with(|| self.disk.fua_info().unwrap_or(false))
    }

    /// Sectors `first...` of the region, to or from `buffer` (a whole
    /// number of sectors), as many requests as the window needs.
    fn sectors_io(&mut self, write: bool, first: u64, buffer: &mut [u8]) -> Result<(), DiskError> {
        self.settle_early();
        let count = (buffer.len() / block::SECTOR) as u64;
        if buffer.len() % block::SECTOR != 0 || first.checked_add(count).is_none_or(|end| end > self.sectors) {
            return Err(DiskError::Refused(block::BAD_REQUEST));
        }
        let per = self.window.sectors() as usize * block::SECTOR;
        for (n, part) in buffer.chunks_mut(per).enumerate() {
            let at = self.start + first + (n * per / block::SECTOR) as u64;
            let sectors = (part.len() / block::SECTOR) as u32;
            if write {
                self.unflushed = true;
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

/// A piece of a write, as it is given: bytes side by side, or blocks
/// wherever each lies (`send_pieces`).
enum Piece<'a> {
    Bytes(&'a [u8]),
    Blocks(&'a [&'a taajfs::format::Block]),
}

impl Piece<'_> {
    /// Copied to the start of `window`: how many bytes.
    fn fill(&self, window: &mut [u8]) -> usize {
        match self {
            Piece::Bytes(bytes) => {
                window[..bytes.len()].copy_from_slice(bytes);
                bytes.len()
            }
            Piece::Blocks(blocks) => {
                const BLOCK: usize = taajfs::format::BLOCK_SIZE;
                for (n, block) in blocks.iter().enumerate() {
                    window[n * BLOCK..(n + 1) * BLOCK].copy_from_slice(&block[..]);
                }
                blocks.len() * BLOCK
            }
        }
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
    fn blocks(&mut self) -> Option<u64> {
        // (At most u32::MAX: the format's limit, as before.)
        Some((self.sectors / BLOCK_SECTORS).min(u64::from(u32::MAX)))
    }

    fn discard(&mut self, first: u64, count: u64) -> Result<(), taajfs::DeviceError> {
        self.settle_early();
        let Some((granularity, max)) = self.discard_info() else { return Ok(()) };
        let end = first.checked_add(count).and_then(|end| end.checked_mul(BLOCK_SECTORS));
        if end.is_none_or(|end| end > self.sectors) {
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

    fn read_block(&mut self, number: u64, buffer: &mut taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        self.settle_early();
        let _wait = Wait::start(Wait::READ);
        let first = self.first_sector(number)?;
        self.disk.read_many(&mut self.window, first, BLOCK_SECTORS as u32).map_err(device_error("disk read"))?;
        buffer.copy_from_slice(&self.window.bytes()[..taajfs::format::BLOCK_SIZE]);
        Ok(())
    }

    /// A run longer than a window: its pieces read with several in
    /// flight at once (J78), as `write_runs` writes them; each copied out
    /// in order as its answer comes. Every request sent is waited for.
    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), taajfs::DeviceError> {
        self.settle_early();
        let _wait = Wait::start(Wait::READ);
        const BLOCK: usize = taajfs::format::BLOCK_SIZE;
        let per_request = (self.window.sectors() as usize * block::SECTOR / BLOCK).max(1);
        let mut pieces = alloc::vec::Vec::new();
        for (n, part) in buffer.chunks_mut(per_request * BLOCK).enumerate() {
            let blocks = (part.len() / BLOCK) as u32;
            let start = self.first_sector(first + (n * per_request) as u64)?;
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
            let mut sent = self.disk.send_read_many(self.window_ref(window), start, sectors);
            // The driver's queue full: our oldest answered, then this one
            // sent again.
            while let Err(error) = &sent {
                if !queue_full(error, out.len()) {
                    break;
                }
                let oldest = out.pop_front().expect("one pending");
                take(self, oldest, &mut failed);
                if failed.is_some() {
                    break;
                }
                sent = self.disk.send_read_many(self.window_ref(window), start, sectors);
            }
            if failed.is_some() {
                break;
            }
            match sent {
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

    fn write_block(&mut self, number: u64, buffer: &taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        self.settle_early();
        let _wait = Wait::start(Wait::WRITE);
        let first = self.first_sector(number)?;
        self.unflushed = true;
        self.window.bytes()[..taajfs::format::BLOCK_SIZE].copy_from_slice(buffer);
        self.disk.write_many(&mut self.window, first, BLOCK_SECTORS as u32).map_err(device_error("disk write"))
    }

    fn write_blocks(&mut self, first: u64, buffer: &[u8]) -> Result<(), taajfs::DeviceError> {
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
    fn write_runs(&mut self, runs: &[(u64, &[u8])]) -> Result<(), taajfs::DeviceError> {
        self.unflushed = true;
        self.send_runs(runs, false)
    }

    /// The runs written, and they and every write before them on the
    /// medium (j115-commit-2): on a disk with Force Unit Access, with
    /// nothing written since the last FLUSH, each piece as
    /// WRITE_MANY_FUA and no FLUSH - one wait for the disk where there
    /// were two (a commit: its blocks and superblock, then the FLUSH).
    /// Else `write_runs`, then `flush`, as before.
    ///
    /// Why that is as safe: each FUA write is answered only once it is
    /// on the medium, and this returns only when every one is answered;
    /// every other write this region sent was flushed before (`unflushed`
    /// is false only after a FLUSH answered, with no write since). Until
    /// it returns, any of the pieces may have landed and any not - as
    /// with writes in flight together before a FLUSH, which is all a
    /// commit's order ever relied on (its record names every block, and
    /// a mount takes the slot before if one is missing; or the tree was
    /// made durable before its superblock was sent).
    fn write_runs_durable(&mut self, runs: &[(u64, &[u8])]) -> Result<(), taajfs::DeviceError> {
        if self.unflushed || !self.takes_fua() {
            self.write_runs(runs)?;
            return self.flush();
        }
        match self.send_runs(runs, true) {
            Ok(()) => Ok(()),
            // A driver that said it takes FUA and then does not: asked no
            // more, and these written again the old way.
            Err(error) if error.code == Some(i64::from(block::UNSUPPORTED)) => {
                self.fua = Some(false);
                self.write_runs(runs)?;
                self.flush()
            }
            Err(error) => {
                // Some may have landed and some not: a FLUSH before the
                // next durable write, whatever it is.
                self.unflushed = true;
                Err(error)
            }
        }
    }

    /// Write-behind (speed-write-1): each run cut into pieces as long as
    /// a window and sent as WRITE_MANY, each in a window of its own, the
    /// oldest early write waited for when every window is out - and this
    /// returns with the last ones still in flight. A piece whose sectors
    /// meet one still in flight waits for it first: two writes of a
    /// sector in flight together may land in either order. `unflushed`
    /// is set, so the next durable write flushes them with it; every
    /// other request waits for them (`settle_early`); a failure is kept
    /// for `early_written`. Never as FUA: they are made durable by the
    /// commit's FLUSH, as every other write before its superblock.
    fn write_early(&mut self, runs: &[(u64, &[&taajfs::format::Block])]) -> Result<bool, taajfs::DeviceError> {
        let per = self.window.sectors() as usize / BLOCK_SECTORS as usize;
        if per == 0 {
            return Err(taajfs::DeviceError::new("a window smaller than a block"));
        }
        // Every piece checked before anything is sent.
        let mut pieces = alloc::vec::Vec::new();
        for &(first, blocks) in runs {
            for (n, part) in blocks.chunks(per).enumerate() {
                let start = self.piece_start(first + (n * per) as u64, part.len())?;
                pieces.push((start, start + part.len() as u64 * BLOCK_SECTORS, Piece::Blocks(part)));
            }
        }
        let windows = self.windows_at_once();
        self.unflushed = true;
        for (start, end, part) in pieces {
            while self.early.iter().any(|early| early.first < end && start < early.end) {
                let oldest = self.early.pop_front().expect("one in flight");
                self.answered_early(oldest);
            }
            let free = (0..windows).find(|w| !self.early.iter().any(|early| early.window == *w));
            let window = match free {
                Some(window) => window,
                None => {
                    let oldest = self.early.pop_front().expect("every window out");
                    let window = oldest.window;
                    self.answered_early(oldest);
                    window
                }
            };
            let length = part.fill(self.window_mut(window).bytes());
            let sectors = (length / block::SECTOR) as u32;
            let pending = loop {
                match self.disk.send_write_many(self.window_ref(window), start, sectors) {
                    Ok(pending) => break pending,
                    // The driver's queue full: our oldest answered, then
                    // this one sent again (as `send_pieces`).
                    Err(error) if queue_full(&error, self.early.len()) => {
                        let oldest = self.early.pop_front().expect("one pending");
                        self.answered_early(oldest);
                    }
                    Err(error) => {
                        // What was sent stays in flight, settled by the
                        // next request; none of it counts as written.
                        self.early_failed = true;
                        return Err(device_error("disk write")(error));
                    }
                }
            };
            self.early.push_back(Early { window, first: start, end, pending });
        }
        Ok(true)
    }

    /// Every early write answered: Ok if each since the last time was done.
    fn early_written(&mut self) -> Result<(), taajfs::DeviceError> {
        self.settle_early();
        if core::mem::replace(&mut self.early_failed, false) {
            return Err(taajfs::DeviceError::new("a write sent early failed"));
        }
        Ok(())
    }

    /// `write_runs` or `write_runs_durable`, the blocks copied from where
    /// they lie straight into the windows (fs-bulk-1): the same requests,
    /// the same order and the same FUA rule, with no buffer of the run's
    /// size made first.
    fn write_block_runs(&mut self, runs: &[(u64, &[&taajfs::format::Block])], durable: bool) -> Result<(), taajfs::DeviceError> {
        if !durable || self.unflushed || !self.takes_fua() {
            self.unflushed = true;
            self.send_block_runs(runs, false)?;
            return if durable { self.flush() } else { Ok(()) };
        }
        match self.send_block_runs(runs, true) {
            Ok(()) => Ok(()),
            Err(error) if error.code == Some(i64::from(block::UNSUPPORTED)) => {
                self.fua = Some(false);
                self.unflushed = true;
                self.send_block_runs(runs, false)?;
                self.flush()
            }
            Err(error) => {
                self.unflushed = true;
                Err(error)
            }
        }
    }
    fn flush(&mut self) -> Result<(), taajfs::DeviceError> {
        // What was sent early answered first: a FLUSH covers only writes
        // the disk has done.
        self.settle_early();
        let _wait = Wait::start(Wait::FLUSH);
        // Cleared only once the FLUSH is answered: a write sent before it
        // is then on the medium (`write_runs_durable`).
        self.disk.flush().map_err(device_error("disk flush"))?;
        self.unflushed = false;
        Ok(())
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
        self.settle_early();
        self.disk.flush().map_err(|_| fat::device::DeviceError::new("disk flush"))?;
        self.unflushed = false;
        Ok(())
    }
}
