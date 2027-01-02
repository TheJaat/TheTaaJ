//! The block service: the disk protocol (`abi::block`), served.
//!
//! Every disk driver answers the same requests on the same two
//! channels - one that may write, one that may only read - so that fs,
//! and anyone else, cannot tell which driver is behind them: `blk` for
//! a virtio disk, `ahci` for a SATA one. What differs is only how the
//! sectors get between the disk and memory; that is a driver's
//! `Device`. Checking requests, the clients' memory, the channels and
//! the watchdog's test all live here, once.
//!
//! A request for one sector carries its data in the messages. A request
//! for many (READ_MANY, WRITE_MANY) comes with a memory object: the
//! driver maps it, copies between it and its DMA buffer, and unmaps it
//! again before replying. One device request and one copy for 128 KiB,
//! where sector-sized messages would take 256 of each. Without an IOMMU
//! the device cannot use the client's memory directly: it needs
//! physical addresses, and only DMA memory comes with those. With one,
//! a queued driver gives the device the client's memory itself (K80,
//! `serve_queued`).
//!
//! A client's memory object is the client's: it may be smaller than the
//! request claims, or not a memory object at all. Its size is asked of
//! the kernel before anything is mapped or touched, so a wrong one
//! costs the client its request and the driver nothing.

use core::sync::atomic::{AtomicU64, Ordering};

use abi::block;

use crate::{println, Error, Handle};

/// A disk, as a driver drives it.
pub trait Device {
    /// How many sectors it has, and whether it refuses writes.
    fn sectors(&self) -> u64;
    fn read_only(&self) -> bool;
    /// `count` sectors (1 to block::SECTORS_MAX, inside the disk -
    /// checked before this is called) from `sector` on, between the disk
    /// and the data buffer. Returns a block status.
    fn transfer(&mut self, write: bool, sector: u64, count: u32) -> u8;
    /// The first `length` bytes of the data buffer, which holds at
    /// least block::SECTORS_MAX sectors.
    fn data(&mut self, length: usize) -> &mut [u8];
    /// Everything written so far, out of the disk's cache and onto the
    /// medium (block::FLUSH). Returns a block status. No default: each
    /// driver must say how its disk does it - or why it need not.
    fn flush(&mut self) -> u8;
    /// block::SHUT_DOWN: the power is about to go (K8). A flush, unless
    /// the disk has more to be told. Returns a block status.
    fn shut_down(&mut self) -> u8 {
        self.flush()
    }
    /// Whether there is a disk at all: a driver for removable ones may
    /// have none. Every request is then answered NO_MEDIUM.
    fn present(&self) -> bool {
        true
    }
    /// How many requests it takes at once (K10), said in INFO's answer:
    /// one, for a driver served by `serve`.
    fn depth(&self) -> usize {
        1
    }
    /// Whether it takes DISCARD (J117, TRIM): its granularity in
    /// sectors and the most one request names. None: it takes none, and
    /// every DISCARD is answered UNSUPPORTED.
    fn discard_limits(&self) -> Option<(u32, u32)> {
        None
    }
    /// `count` sectors from `first` (checked: inside the disk, within the
    /// limits) no longer needed: told to the disk. Returns a block
    /// status. Called only with nothing else in flight.
    fn discard(&mut self, _first: u64, _count: u32) -> u8 {
        block::UNSUPPORTED
    }
    /// Whether it takes WRITE_MANY_FUA (j115-commit-2), said in INFO's
    /// answer. Only a queued driver can (`Queued::fua`); `serve` answers
    /// it UNSUPPORTED.
    fn fua(&self) -> bool {
        false
    }
    /// K80, as `Queued::direct`: the device's handle, for a client's
    /// memory to be mapped for it instead of copied through the data
    /// buffer. None (the default): always copied.
    fn direct(&self) -> Option<Handle> {
        None
    }
    /// As `transfer`, but the data at `at` in the device's addresses - a
    /// client's memory mapped for it, one unbroken run, page-aligned,
    /// below 4 GiB - instead of the data buffer; checked against the
    /// disk already. None if this transfer cannot be done so (nothing
    /// done): it is then copied through the data buffer.
    fn transfer_at(&mut self, _write: bool, _sector: u64, _count: u32, _at: u64) -> Option<u8> {
        None
    }
    /// K80 for a driver whose controller is another program's
    /// (usbstorage: usb has it): the transfer straight on the client's
    /// memory object, which the driver lends on to that program for it
    /// (usb-dma-1). Checked against the disk already, and `lent` holds
    /// the transfer. The driver may send `lent` away; it leaves in it
    /// the handle it holds afterwards - the same object, perhaps under
    /// another number - or 0 if it is gone, and then answers Some: no
    /// copy can be made of memory not held. None (the default; nothing
    /// done, `lent` unchanged): copied through the data buffer.
    fn transfer_lent(&mut self, _write: bool, _sector: u64, _count: u32, _lent: &mut Handle) -> Option<u8> {
        None
    }
    /// block::IDENTITY (the protocol's version 5, installer-gui-1): the
    /// disk's model and serial number as it says them, and its own
    /// logical block size. None (the default): UNSUPPORTED - a driver
    /// that knows nothing of its disk.
    fn identity(&self) -> Option<(&[u8], &[u8], u32)> {
        None
    }
}

/// Checks a DISCARD against the disk and its limits, then does it.
/// Not aligned to the granularity is not refused: the disk throws away
/// what it can (a client is best aligned, and the driver need not be).
fn discard(device: &mut impl Device, request: &[u8]) -> u8 {
    let Some((first, count)) = block::discard_range(request) else { return block::BAD_REQUEST };
    let Some((_, most)) = device.discard_limits() else { return block::UNSUPPORTED };
    if count == 0 || count > most {
        return block::BAD_REQUEST;
    }
    if !first.checked_add(u64::from(count)).is_some_and(|end| end <= device.sectors()) {
        return block::OUT_OF_RANGE;
    }
    if device.read_only() {
        return block::READ_ONLY;
    }
    device.discard(first, count)
}

/// Checks a transfer against the disk, then does it.
fn transfer(device: &mut impl Device, write: bool, sector: u64, count: u32) -> u8 {
    if count == 0 || count > block::SECTORS_MAX {
        return block::BAD_REQUEST;
    }
    if !sector.checked_add(u64::from(count)).is_some_and(|end| end <= device.sectors()) {
        return block::OUT_OF_RANGE;
    }
    if write && device.read_only() {
        return block::READ_ONLY;
    }
    device.transfer(write, sector, count)
}

/// The first `into.len()` bytes of the client's memory object `lent`,
/// copied into `into` (a write's data). By MEMORY_READ (memrw-1): no
/// mapping of the client's whole window made and taken away again - a
/// 4 KiB write lent a 128 KiB window, and its unmap flushed 32 pages,
/// 9.6 µs of a request (journal memrw-1). An object the call does not
/// take (a paged one, WrongType): mapped, copied and unmapped, as
/// before. BAD_REQUEST if neither works (the handle lacks READ, say).
fn copy_from_lent(lent: Handle, into: &mut [u8]) -> Result<(), u8> {
    crate::memory_read_or_map(lent, 0, into).map_err(|_| block::BAD_REQUEST)
}

/// `from` copied into the start of the client's memory object `lent` (a
/// read's data): by MEMORY_WRITE, else mapped writable, as
/// `copy_from_lent`. BAD_REQUEST if the handle lacks WRITE.
fn copy_to_lent(lent: Handle, from: &[u8]) -> Result<(), u8> {
    crate::memory_write_or_map(lent, 0, from).map_err(|_| block::BAD_REQUEST)
}

/// READ_MANY or WRITE_MANY: `count` sectors between the disk and the
/// client's memory object `lent`. Returns a block status. `lent` may be
/// renumbered, or 0 if it is gone (`Device::transfer_lent`).
fn transfer_many(device: &mut impl Device, write: bool, sector: u64, count: u32, lent: &mut Handle) -> u8 {
    if count == 0 || count > block::SECTORS_MAX {
        return block::BAD_REQUEST;
    }
    let length = count as usize * block::SECTOR;
    // Is it a memory object, and big enough? Asked before mapping:
    // copying past the end of a smaller one would be a fault - in this
    // process, the driver.
    if !crate::memory_size(*lent).is_ok_and(|size| size >= length as u64) {
        return block::BAD_REQUEST;
    }
    // Checked against the disk first, as `transfer` does before the copy:
    // the direct ways below are told only of requests it would take.
    if let Some(status) = refused(device.sectors(), device.read_only(), write, sector, count) {
        return status;
    }
    // Straight on the client's memory (K80), if the device can.
    if device.direct().is_some() {
        match map_direct(device.direct(), write, *lent) {
            Some(Ok((mapping, at))) => {
                let status = device.transfer_at(write, sector, count, at);
                // Done: the device reaches the client's pages no more
                // once the close returns (the kernel flushes the IOMMU),
                // and only then the answer.
                let _ = crate::close(mapping);
                if let Some(status) = status {
                    if status == block::OK {
                        direct_works();
                    }
                    return status;
                }
            }
            Some(Err(status)) => return status,
            None => {}
        }
    }
    // Or lent on to the program with the controller (usb-dma-1).
    if let Some(status) = device.transfer_lent(write, sector, count, lent) {
        if status == block::OK {
            direct_works();
        }
        return status;
    }
    // Copied through the device's buffer (memrw-1: no mapping).
    let lent = *lent;
    if write {
        if let Err(status) = copy_from_lent(lent, device.data(length)) {
            return status;
        }
        transfer(device, true, sector, count)
    } else {
        let status = transfer(device, false, sector, count);
        if status != block::OK {
            return status;
        }
        // Refused only now if the handle lacks WRITE: a read changes
        // nothing on the disk, so the answer is the same, if later.
        match copy_to_lent(lent, device.data(length)) {
            Ok(()) => block::OK,
            Err(status) => status,
        }
    }
}

/// Answers one request; returns the reply's length in `reply`. `lent`
/// is the memory object that came with it, if one did.
fn answer(device: &mut impl Device, request: &[u8], reply: &mut [u8], may_write: bool, lent: Option<&mut Handle>) -> usize {
    if !device.present() {
        reply[0] = block::NO_MEDIUM;
        return 1;
    }
    let op = request.first().copied();
    if matches!(op, Some(block::WRITE | block::WRITE_MANY | block::WRITE_MANY_FUA | block::FLUSH | block::SHUT_DOWN | block::DISCARD)) && !may_write {
        reply[0] = block::READ_ONLY;
        return 1;
    }
    // j115-commit-2: a driver served one request at a time (`serve`) has
    // no FUA (INFO says so); a queued one takes it in `serve_queued`.
    if op == Some(block::WRITE_MANY_FUA) {
        reply[0] = block::UNSUPPORTED;
        return 1;
    }
    if let (Some(op @ (block::READ_MANY | block::WRITE_MANY)), Some(lent)) = (op, lent) {
        let count = request.get(9..13).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
        let sector = request.get(1..9).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
        reply[0] = match (sector, count) {
            (Some(sector), Some(count)) if request.len() == block::MANY_REQUEST_SIZE => {
                transfer_many(device, op == block::WRITE_MANY, sector, count, lent)
            }
            _ => block::BAD_REQUEST,
        };
        return 1;
    }
    let sector = request.get(1..9).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
    let (status, length) = match (op, sector) {
        (Some(block::FLUSH), _) if request.len() == 1 => (device.flush(), 0),
        (Some(block::DISCARD), _) => (discard(device, request), 0),
        (Some(block::SHUT_DOWN), _) if request.len() == 1 => (device.shut_down(), 0),
        (Some(block::INFO), _) => {
            reply[1..9].copy_from_slice(&device.sectors().to_le_bytes());
            reply[9] = u8::from(device.read_only());
            // K10: how many requests it takes at once.
            reply[10] = device.depth().clamp(1, usize::from(u8::MAX)) as u8;
            // J117: whether it takes DISCARD, and its limits.
            // (A granularity of at least 1, as the protocol says, even
            // for a disk that takes none.)
            let limits = device.discard_limits();
            let (granularity, most) = limits.unwrap_or((1, 0));
            reply[11] = u8::from(limits.is_some());
            reply[12..16].copy_from_slice(&granularity.max(1).to_le_bytes());
            reply[16..20].copy_from_slice(&most.to_le_bytes());
            // j115-commit-2: whether it takes WRITE_MANY_FUA.
            reply[20] = u8::from(device.fua());
            (block::OK, block::INFO_SIZE)
        }
        (Some(block::IDENTITY), _) if request.len() == 1 => match device.identity() {
            Some((model, serial, logical)) if reply.len() >= block::IDENTITY_SIZE_MAX => {
                let n = block::identity_answer(reply, model, serial, logical);
                (block::OK, n - 1)
            }
            _ => (block::UNSUPPORTED, 0),
        },
        (Some(block::READ), Some(sector)) if request.len() == block::REQUEST_SIZE => {
            match transfer(device, false, sector, 1) {
                block::OK => {
                    reply[1..=block::SECTOR].copy_from_slice(device.data(block::SECTOR));
                    (block::OK, block::SECTOR)
                }
                status => (status, 0),
            }
        }
        (Some(block::WRITE), Some(sector)) if request.len() == block::REQUEST_SIZE + block::SECTOR => {
            device.data(block::SECTOR).copy_from_slice(&request[block::REQUEST_SIZE..]);
            (transfer(device, true, sector, 1), 0)
        }
        _ => (block::BAD_REQUEST, 0),
    };
    reply[0] = status;
    1 + length
}

/// The test of a driver killed in the middle of its I/O (K82): how many
/// writes until it dies in one, 0 for never. Set by a CRASH request;
/// one driver per process, so one count.
static CRASH_IN: AtomicU64 = AtomicU64::new(0);
/// The same test at a place (K?-kill-points): the sector whose next
/// write the driver is to die in, plus one; 0 for none. Set by CRASH_AT.
static CRASH_AT: AtomicU64 = AtomicU64::new(0);

/// The test of a disk that fails for a while (FAIL, disk-gone-1): until
/// which tick, 0 for not at all; and whether only its writes do.
static FAILS_UNTIL: AtomicU64 = AtomicU64::new(0);
static FAILS_WRITES: AtomicU64 = AtomicU64::new(0);
/// A FAIL that starts at a write: how many writes until it does (0 for
/// none waiting), and its ticks then.
static FAIL_IN: AtomicU64 = AtomicU64::new(0);
static FAIL_TICKS: AtomicU64 = AtomicU64::new(0);

/// Whether this request is to fail now, as the FAIL test asked.
fn failing(op: Option<u8>) -> bool {
    if matches!(op, Some(block::WRITE | block::WRITE_MANY | block::WRITE_MANY_FUA)) && FAIL_IN.load(Ordering::Relaxed) != 0 && FAIL_IN.fetch_sub(1, Ordering::Relaxed) == 1 {
        FAILS_UNTIL.store(crate::ticks() + FAIL_TICKS.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    let until = FAILS_UNTIL.load(Ordering::Relaxed);
    until != 0 && block::fails(op, FAILS_WRITES.load(Ordering::Relaxed) != 0) && crate::ticks() < until
}

/// Whether this request is the write the driver is to die in (CRASH,
/// CRASH_AT). Counts it: to be asked of every request, once.
fn crash_due(request: &[u8]) -> bool {
    let op = request.first().copied();
    if !matches!(op, Some(block::WRITE | block::WRITE_MANY | block::WRITE_MANY_FUA)) || request.len() < 9 {
        return false;
    }
    // Where it writes: a WRITE one sector, a WRITE_MANY its count.
    let first = u64::from_le_bytes(request[1..9].try_into().unwrap_or([0; 8]));
    let sectors = match (op, request.get(9..13)) {
        (Some(block::WRITE_MANY | block::WRITE_MANY_FUA), Some(count)) => u64::from(u32::from_le_bytes(count.try_into().unwrap_or([0; 4]))),
        _ => 1,
    };
    let at = CRASH_AT.load(Ordering::Relaxed);
    let at_place = at != 0 && (first..first + sectors).contains(&(at - 1));
    let counted = CRASH_IN.load(Ordering::Relaxed) != 0 && CRASH_IN.fetch_sub(1, Ordering::Relaxed) == 1;
    at_place || counted
}

/// The write the driver dies in: the first half of a WRITE_MANY's
/// sectors written (none of a one-sector WRITE), then the driver faults
/// - no answer, the request half done, as when a driver is killed
/// mid-I/O. init restarts it; the client is told the driver stopped
/// (its reply channel closes).
fn die_mid_write(device: &mut impl Device, name: &str, request: &[u8], lent: Option<Handle>) -> ! {
    let op = request.first().copied();
    if let (Some(block::WRITE_MANY | block::WRITE_MANY_FUA), Some(lent), true) = (op, lent, request.len() == block::MANY_REQUEST_SIZE) {
        let sector = u64::from_le_bytes(request[1..9].try_into().unwrap_or([0; 8]));
        let count = u32::from_le_bytes(request[9..13].try_into().unwrap_or([0; 4]));
        let written = count / 2;
        if written > 0 {
            let _ = transfer_many(device, true, sector, written, &mut { lent });
        }
        println!("[{name}] dying mid-write, as asked: {written} of {count} sectors from sector {sector} written");
    } else {
        println!("[{name}] dying mid-write, as asked: a one-sector write, not written");
    }
    // SAFETY: none - this is the test: a driver that faults with a
    // request half done. Address 0 is never mapped.
    unsafe { core::ptr::read_volatile(core::ptr::null::<u8>()) };
    loop {
        crate::yield_now();
    }
}

/// Answers one request, start to finish - everything but the queued
/// transfers of `serve_queued`. Returns the answer's length in `reply`,
/// and how many ticks to stall for after sending it (STALL).
fn answer_other(device: &mut impl Device, name: &str, request: &[u8], reply: &mut [u8], may_write: bool, lent: Option<&mut Handle>) -> (usize, u64) {
    let n = request.len();
    // The test of a driver that has stopped: answered first.
    let mut stall = 0;
    if n == block::REQUEST_SIZE && request[0] == block::STALL {
        let mut ticks = [0u8; 8];
        ticks.copy_from_slice(&request[1..9]);
        stall = u64::from_le_bytes(ticks);
    }
    // On either channel, as STALL: the shell, which only reads the disk,
    // asks; the writes counted are fs's (K82).
    let crash = block::crash_count(request);
    let crash_at = block::crash_at_sector(request);
    if (1..=abi::STALL_MAX).contains(&stall) {
        reply[0] = block::OK;
        (1, stall)
    } else if let Some(sector) = crash_at.filter(|&sector| sector < u64::MAX) {
        CRASH_AT.store(sector + 1, Ordering::Relaxed);
        println!("[{name}] asked to die in the middle of the next write to sector {sector}");
        reply[0] = block::OK;
        (1, 0)
    } else if let Some(writes) = crash {
        CRASH_IN.store(writes, Ordering::Relaxed);
        println!("[{name}] asked to die in the middle of write {writes} from now");
        reply[0] = block::OK;
        (1, 0)
    } else if let Some((ticks, from, only_writes)) = block::fail_ticks(request) {
        FAILS_WRITES.store(u64::from(only_writes), Ordering::Relaxed);
        let what = if only_writes { "write" } else { "read and write" };
        if from == 0 {
            FAILS_UNTIL.store(crate::ticks() + ticks, Ordering::Relaxed);
            println!("[{name}] asked to fail: every {what} an error for {ticks} ticks");
        } else {
            FAIL_TICKS.store(ticks, Ordering::Relaxed);
            FAIL_IN.store(u64::from(from), Ordering::Relaxed);
            println!("[{name}] asked to fail: every {what} an error for {ticks} ticks, from write {from} from now");
        }
        reply[0] = block::OK;
        (1, 0)
    } else if failing(request.first().copied()) {
        reply[0] = block::IO_ERROR;
        (1, 0)
    } else {
        if crash_due(request) {
            die_mid_write(device, name, request, lent.as_deref().copied());
        }
        (answer(device, request, reply, may_write, lent), 0)
    }
}

/// What `serve_one` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Served {
    /// A request answered (or something that was not one, dropped).
    Answered,
    /// The channel has no clients left.
    Closed,
    /// The channel failed.
    Failed,
}

/// Receives one request from `requests` and answers it. For a driver
/// with more to do than serve the disk (usb, which also has keyboards):
/// it waits on the channel with everything else, and calls this when
/// the channel has something.
pub fn serve_one(device: &mut impl Device, name: &str, requests: Handle, may_write: bool) -> Served {
    serve_request(device, name, requests, may_write).0
}

/// `serve_one`, and what it was: the request's op (None for none) and
/// the answer's status byte - for `Shut`.
fn serve_request(device: &mut impl Device, name: &str, requests: Handle, may_write: bool) -> (Served, Option<u8>, u8) {
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    // As in fs: room for any message, so none can get stuck.
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = match crate::receive(requests, &mut message, &mut handles) {
        Ok(received) => received,
        Err(Error::PeerClosed) => return (Served::Closed, None, 0),
        Err(error) => {
            println!("[{name}] cannot receive: {error:?}");
            return (Served::Failed, None, 0);
        }
    };
    // The reply channel, and for the "many" requests the client's
    // memory. Anything else: not a request.
    if !(1..=2).contains(&count) {
        for &handle in &handles[..count] {
            let _ = crate::close(handle);
        }
        return (Served::Answered, None, 0);
    }
    // The client's memory, as the driver holds it after the request:
    // perhaps under another number (`Device::transfer_lent`), 0 if gone.
    let mut lent = (count == 2).then_some(handles[1]);
    let (length, stall) = answer_other(device, name, &message[..n], &mut reply, may_write, lent.as_mut());
    let _ = crate::send(handles[0], &reply[..length], &[]);
    let _ = crate::close(handles[0]);
    if let Some(lent) = lent.filter(|&lent| lent != 0) {
        let _ = crate::close(lent);
    }
    if stall > 0 {
        println!("[{name}] asked to stall: answering nothing for {stall} ticks");
        crate::sleep(stall);
        println!("[{name}] answering again");
    }
    (Served::Answered, message[..n].first().copied(), reply[0])
}

/// Whether the disk is as SHUT_DOWN left it (k16-1): told to shut down,
/// it said yes, and nothing has reached it since. Then SIGTERM's end
/// does not shut it down again - which would wake it first: NVMe's
/// controller reset and AHCI's disk spun up, only to be stopped again.
/// Every op that reaches the disk wakes it: reads too (NVMe's `awake`).
#[derive(Default)]
struct Shut(bool);

impl Shut {
    fn note(&mut self, op: Option<u8>, status: u8) {
        match op {
            Some(block::SHUT_DOWN) => self.0 = status == block::OK,
            Some(block::READ | block::WRITE | block::READ_MANY | block::WRITE_MANY | block::WRITE_MANY_FUA | block::FLUSH | block::DISCARD) => self.0 = false,
            _ => {}
        }
    }
}

/// SIGTERM's end (k16-1, `crate::stop`), with nothing in flight: the
/// disk shut down - its cache onto the medium, the device told - unless
/// it already is (`Shut`). 0, or 6 if the disk said it could not.
fn stopped(name: &str, shut: &Shut, shut_down: impl FnOnce() -> u8) -> i64 {
    if shut.0 {
        println!("[{name}] stopping (SIGTERM): the disk was shut down already, nothing since");
        return 0;
    }
    let status = shut_down();
    if status == block::OK {
        println!("[{name}] stopping (SIGTERM): the disk is shut down");
        0
    } else {
        println!("[{name}] stopping (SIGTERM): shutting the disk down failed (status {status})");
        6
    }
}

/// Serves `device` until both channels have no clients left (0), or a
/// channel fails (6). `name` is the driver's, for its log lines.
pub fn serve(device: &mut impl Device, name: &str, writers: Handle, readers: Handle) -> i64 {
    let channels = [writers, readers];
    let mut open = [true, true];
    // SIGTERM finishes and ends (k16-1): between requests here, so with
    // nothing in flight.
    crate::stop::catch();
    crate::stop::serve_here();
    let mut shut = Shut::default();
    loop {
        if crate::stop::asked() {
            return stopped(name, &shut, || device.shut_down());
        }
        // Whichever channel has a request - both, in turn, if both do.
        let live: [Handle; 2] = match open {
            [true, true] => channels,
            [true, false] => [writers; 2],
            [false, true] => [readers; 2],
            [false, false] => return 0,
        };
        let which = match crate::stop::wait(&live) {
            Ok(crate::stop::Waited::Ready(n)) => n,
            Ok(_) => continue, // SIGTERM: seen at the top
            Err(_) => return 6,
        };
        let requests = live[which];
        let may_write = requests == writers;
        let (served, op, status) = serve_request(device, name, requests, may_write);
        shut.note(op, status);
        match served {
            Served::Answered => {}
            Served::Closed => open[usize::from(!may_write)] = false, // no clients left on it
            Served::Failed => return 6,
        }
    }
}

// ---- several requests at once (K10) ---------------------------------------
//
// `serve` answers one request before it looks at the next: the disk does
// one thing at a time, and a real disk is much faster when it is given
// several (NVMe queues, SATA's NCQ, a virtio queue: the device chooses
// the order, and works on many at once). `serve_queued` is the same
// protocol for a driver that can have several in flight - `blk`, `nvme`:
// a request is checked and started, and answered when its disk command
// finishes, whichever finishes first. Each request in flight has its own
// slot: a data buffer in the DMA memory.
//
// With an IOMMU (K80, K221), a READ_MANY's or WRITE_MANY's memory object
// is not copied through the slot at all: it is mapped for the device
// (DMA_MAP), which reads or writes the client's pages itself, and the
// mapping is closed - the device reaching them no more - before the
// answer is sent. Read-only for a write's data, if the client lent it so.
// Without an IOMMU DMA_MAP says NotFound once, and every request is
// copied as before; a driver that cannot (a device that does not see
// the CPUs' caches, a transfer it splits) says so and is copied for.
//
// What it changes for clients is in `abi::block::INFO`: answers come in
// any order, overlapping requests in flight together are not ordered,
// and FLUSH and SHUT_DOWN wait for every write before them.

/// The most requests one driver has in flight: 8 (the user's choice,
/// journal entry on K10) - 1 MiB of data buffers, enough to keep an
/// NVMe disk busy. More gains little until fs sends more (J78).
pub const DEPTH_MAX: usize = 8;

/// A disk that can have several transfers in flight.
pub trait Queued {
    fn sectors(&self) -> u64;
    fn read_only(&self) -> bool;
    /// How many transfers it can have in flight: slots 0 to depth - 1.
    /// At least 1, at most DEPTH_MAX.
    fn depth(&self) -> usize;
    /// The first `length` bytes of `slot`'s data buffer, which holds at
    /// least block::SECTORS_MAX sectors. Not while the slot's transfer
    /// is in flight: the device owns it then.
    fn slot_data(&mut self, slot: usize, length: usize) -> &mut [u8];
    /// Starts moving `count` sectors from `sector` on (checked) between
    /// the disk and `slot`'s buffer. block::OK if it started - it then
    /// finishes later, through `finished` - else the status to answer.
    fn start(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> u8;
    /// A transfer that has finished: its slot, and its block status.
    fn finished(&mut self) -> Option<(usize, u8)>;
    /// K80: the device's handle, for a client's memory to be mapped for
    /// it (DMA_MAP) instead of copied through a slot. None (the
    /// default): always copied.
    fn direct(&self) -> Option<Handle> {
        None
    }
    /// As `start`, but the data at `at` in the device's addresses - a
    /// client's memory mapped for it, one unbroken run, page-aligned,
    /// below 4 GiB - instead of `slot`'s buffer. None if this transfer
    /// cannot be done so: it is then copied through the slot.
    fn start_at(&mut self, _slot: usize, _write: bool, _sector: u64, _count: u32, _at: u64) -> Option<u8> {
        None
    }
    /// Whether it takes WRITE_MANY_FUA (j115-commit-2): a write the disk
    /// answers only once it is on the medium (NVMe's FUA bit). False
    /// (the default): every WRITE_MANY_FUA is answered UNSUPPORTED.
    fn fua(&self) -> bool {
        false
    }
    /// As `start` for a write, with Force Unit Access: `finished` says
    /// OK only once the sectors are on the medium. Asked only if `fua`.
    fn start_fua(&mut self, _slot: usize, _sector: u64, _count: u32) -> u8 {
        block::UNSUPPORTED
    }
    /// As `start_at` for a write, with Force Unit Access.
    fn start_fua_at(&mut self, _slot: usize, _sector: u64, _count: u32, _at: u64) -> Option<u8> {
        None
    }
    /// What to wait on for `finished` to have news: its interrupt. None:
    /// the driver is polled.
    fn interrupt(&self) -> Option<Handle>;
    /// Its other interrupts, if it has several (K79: a queue each, on
    /// CPUs of their own): any of them is news too.
    fn more_interrupts(&self) -> &[Handle] {
        &[]
    }
    /// After its interrupt came, before `finished` is asked.
    fn interrupt_seen(&mut self) {}
    /// device-idle-2: the channel init sent the driver's description on,
    /// if run-time messages may come on it (an `options` message: a power
    /// profile's disk choices). None (the default): not listened to.
    /// Waited on only with nothing in flight - what it asks is done
    /// with commands of the driver's own (NVMe's SET FEATURES, SATA's
    /// DIPM), which `start` must not overlap.
    fn control(&self) -> Option<Handle> {
        None
    }
    /// A message that came on `control`, with nothing in flight.
    fn control_message(&mut self, _message: &[u8]) {}
    /// With nothing in flight, before the wait: for a change another
    /// thread took in (ahci's other disks, device-idle-2).
    fn idle(&mut self) {}
    /// As `Device::flush` and `shut_down`. Called only with nothing in
    /// flight.
    fn flush(&mut self) -> u8;
    fn shut_down(&mut self) -> u8 {
        self.flush()
    }
    /// Whether it takes DISCARD (J117, TRIM): its granularity in
    /// sectors and the most one request names. None: it takes none, and
    /// every DISCARD is answered UNSUPPORTED.
    fn discard_limits(&self) -> Option<(u32, u32)> {
        None
    }
    /// block::IDENTITY, as `Device::identity`. None (the default):
    /// UNSUPPORTED.
    fn identity(&self) -> Option<(&[u8], &[u8], u32)> {
        None
    }
    /// `count` sectors from `first` (checked: inside the disk, within the
    /// limits) no longer needed: told to the disk. Returns a block
    /// status. Called only with nothing else in flight.
    fn discard(&mut self, _first: u64, _count: u32) -> u8 {
        block::UNSUPPORTED
    }
}

/// A queued disk used one transfer at a time, in slot 0: as a `Device`,
/// for what has to be done start to finish - INFO, the crash test's
/// half-write. Only with nothing else in flight.
struct OneAtATime<'a, Q: Queued>(&'a mut Q);

impl<Q: Queued> OneAtATime<'_, Q> {
    /// Until slot 0's transfer has finished.
    fn wait(&mut self) -> u8 {
        loop {
            if let Some((slot, status)) = self.0.finished() {
                if slot == 0 {
                    return status;
                }
                continue; // cannot be: nothing else is in flight
            }
            if !wait_for_news(self.0) {
                return block::IO_ERROR;
            }
        }
    }
}

impl<Q: Queued> Device for OneAtATime<'_, Q> {
    fn sectors(&self) -> u64 {
        self.0.sectors()
    }
    fn read_only(&self) -> bool {
        self.0.read_only()
    }
    fn transfer(&mut self, write: bool, sector: u64, count: u32) -> u8 {
        match self.0.start(0, write, sector, count) {
            block::OK => self.wait(),
            status => status,
        }
    }
    fn data(&mut self, length: usize) -> &mut [u8] {
        self.0.slot_data(0, length)
    }
    fn flush(&mut self) -> u8 {
        self.0.flush()
    }
    fn shut_down(&mut self) -> u8 {
        self.0.shut_down()
    }
    fn depth(&self) -> usize {
        self.0.depth()
    }
    fn discard_limits(&self) -> Option<(u32, u32)> {
        self.0.discard_limits()
    }
    fn identity(&self) -> Option<(&[u8], &[u8], u32)> {
        self.0.identity()
    }
    fn discard(&mut self, first: u64, count: u32) -> u8 {
        self.0.discard(first, count)
    }
    fn fua(&self) -> bool {
        self.0.fua()
    }
}

/// What a request in flight answers when its transfer finishes.
enum Answer {
    /// READ: the sector, in the answer.
    Sector,
    /// READ_MANY: this many bytes copied into the client's memory (its
    /// lent object, `InFlight::lent`) when the transfer finishes.
    Into(usize),
    /// READ_MANY or WRITE_MANY straight from or into the client's memory
    /// (K80): the device's mapping of it, closed before the answer.
    Mapped(Handle),
    /// A write: only the status.
    Status,
}

/// A request in flight: its slot's.
struct InFlight {
    reply: Handle,
    lent: Option<Handle>,
    answer: Answer,
}

/// Whether a transfer may go ahead: None if so, else its status.
fn refused(sectors: u64, read_only: bool, write: bool, sector: u64, count: u32) -> Option<u8> {
    if count == 0 || count > block::SECTORS_MAX {
        return Some(block::BAD_REQUEST);
    }
    if !sector.checked_add(u64::from(count)).is_some_and(|end| end <= sectors) {
        return Some(block::OUT_OF_RANGE);
    }
    (write && read_only).then_some(block::READ_ONLY)
}

/// Sends `bytes` as the answer on `reply`, then closes what came with
/// the request.
fn send_answer(reply: Handle, lent: Option<Handle>, bytes: &[u8]) {
    let _ = crate::send(reply, bytes, &[]);
    let _ = crate::close(reply);
    if let Some(lent) = lent {
        let _ = crate::close(lent);
    }
}

/// A finished transfer, answered.
fn finish(device: &mut impl Queued, slot: usize, flight: InFlight, status: u8) {
    let mut bytes = [0u8; 1 + block::SECTOR];
    bytes[0] = status;
    let mut length = 1;
    match flight.answer {
        Answer::Sector if status == block::OK => {
            bytes[1..].copy_from_slice(device.slot_data(slot, block::SECTOR));
            length += block::SECTOR;
        }
        Answer::Into(size) if status == block::OK => {
            // The object's size was checked when the request came.
            if let Some(Err(refused)) = flight.lent.map(|lent| copy_to_lent(lent, device.slot_data(slot, size))) {
                bytes[0] = refused;
            }
        }
        // The device reaches the client's pages no more once this
        // returns (the kernel flushes the IOMMU): only then the answer.
        Answer::Mapped(mapping) => {
            let _ = crate::close(mapping);
        }
        _ => {}
    }
    send_answer(flight.reply, flight.lent, &bytes[..length]);
}

/// Whether clients' memory is mapped for the device (K80): not tried
/// yet, mapped, or not possible here (no IOMMU).
static DIRECT: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(DIRECT_UNTRIED);
const DIRECT_UNTRIED: u8 = 0;
const DIRECT_WORKS: u8 = 1;
const DIRECT_NONE: u8 = 2;

/// The client's memory object `lent` mapped for the device `handle`
/// (K80): the mapping and its address, Err(status) to refuse the
/// request, or None to copy instead - no device handle, no IOMMU, or a
/// handle the kernel will not map. Shared by `serve` (`transfer_many`)
/// and `serve_queued` (`begin_direct`).
fn map_direct(handle: Option<Handle>, write: bool, lent: Handle) -> Option<Result<(Handle, u64), u8>> {
    let handle = handle?;
    if DIRECT.load(Ordering::Relaxed) == DIRECT_NONE {
        return None;
    }
    // Below 4 GiB: every device's window is (the kernel's iommu.rs).
    match crate::device::dma_map_for(handle, lent, 32) {
        // A read into memory lent read-only: refused, as the copy's
        // writable mapping would be.
        Ok((mapping, _, false)) if !write => {
            let _ = crate::close(mapping);
            Some(Err(block::BAD_REQUEST))
        }
        Ok((mapping, at, _)) => Some(Ok((mapping, at))),
        Err(Error::NotFound) => {
            DIRECT.store(DIRECT_NONE, Ordering::Relaxed);
            None
        }
        Err(_) => None,
    }
}

/// Says once that clients' memory goes to the device without copies.
fn direct_works() {
    if DIRECT.swap(DIRECT_WORKS, Ordering::Relaxed) == DIRECT_UNTRIED {
        println!("[block] clients' memory mapped for the device through the IOMMU (K80): no copies");
    }
}

/// A READ_MANY or WRITE_MANY started straight on the client's memory
/// object `lent` (K80): its answer, or None to copy it through the slot
/// instead - no IOMMU, a handle the kernel will not map, or a transfer
/// the driver cannot do so. `lent` was checked to hold the transfer.
fn begin_direct(device: &mut impl Queued, slot: usize, write: bool, fua: bool, sector: u64, count: u32, lent: Handle) -> Option<Result<Answer, u8>> {
    let (mapping, at) = match map_direct(device.direct(), write, lent)? {
        Ok(mapped) => mapped,
        Err(status) => return Some(Err(status)),
    };
    let started = if fua { device.start_fua_at(slot, sector, count, at) } else { device.start_at(slot, write, sector, count, at) };
    match started {
        None => {
            let _ = crate::close(mapping);
            None
        }
        Some(block::OK) => {
            direct_works();
            Some(Ok(Answer::Mapped(mapping)))
        }
        Some(status) => {
            let _ = crate::close(mapping);
            Some(Err(status))
        }
    }
}

/// Starts a READ, WRITE, READ_MANY or WRITE_MANY in `slot`: what to
/// answer when it finishes, or Err(status) to answer at once - refused,
/// or it could not start.
fn begin(
    device: &mut impl Queued,
    slot: usize,
    request: &[u8],
    lent: Option<Handle>,
) -> Result<Answer, u8> {
    let op = request[0];
    let sector = request.get(1..9).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
    let (write, count, many) = match (op, request.len(), lent) {
        (block::READ, block::REQUEST_SIZE, _) => (false, 1, false),
        (block::WRITE, n, _) if n == block::REQUEST_SIZE + block::SECTOR => (true, 1, false),
        (block::READ_MANY | block::WRITE_MANY | block::WRITE_MANY_FUA, block::MANY_REQUEST_SIZE, Some(_)) => {
            let count = request.get(9..13).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
            (op != block::READ_MANY, count.unwrap_or(0), true)
        }
        _ => return Err(block::BAD_REQUEST),
    };
    // j115-commit-2: Force Unit Access, where the driver takes it.
    let fua = op == block::WRITE_MANY_FUA;
    if fua && !device.fua() {
        return Err(block::UNSUPPORTED);
    }
    let sector = sector.ok_or(block::BAD_REQUEST)?;
    if let Some(status) = refused(device.sectors(), device.read_only(), write, sector, count) {
        return Err(status);
    }
    let length = count as usize * block::SECTOR;
    let answer = if many {
        // As `transfer_many`: the client's memory object, its size asked
        // of the kernel before it is mapped or touched.
        let lent = lent.ok_or(block::BAD_REQUEST)?;
        if !crate::memory_size(lent).is_ok_and(|size| size >= length as u64) {
            return Err(block::BAD_REQUEST);
        }
        if let Some(started) = begin_direct(device, slot, write, fua, sector, count, lent) {
            return started;
        }
        if write {
            // The slot's buffer holds SECTORS_MAX sectors and is not the
            // device's while no transfer is in flight in it.
            copy_from_lent(lent, device.slot_data(slot, length))?;
            Answer::Status
        } else {
            Answer::Into(length)
        }
    } else if write {
        device.slot_data(slot, block::SECTOR).copy_from_slice(&request[block::REQUEST_SIZE..]);
        Answer::Status
    } else {
        Answer::Sector
    };
    let started = if fua { device.start_fua(slot, sector, count) } else { device.start(slot, write, sector, count) };
    match started {
        block::OK => Ok(answer),
        status => Err(status),
    }
}

/// Serves `device` with up to its depth of requests in flight, until both
/// channels have no clients left and nothing is in flight (0), or a
/// channel fails (6). The protocol is `serve`'s; see above for what
/// differs.
pub fn serve_queued(device: &mut impl Queued, name: &str, writers: Handle, readers: Handle) -> i64 {
    let depth = device.depth().clamp(1, DEPTH_MAX);
    let mut slots: [Option<InFlight>; DEPTH_MAX] = Default::default();
    let mut open = [true, true];
    // A FLUSH or SHUT_DOWN that came while writes were in flight: its op
    // and reply channel. Nothing more is taken until it is answered.
    let mut barrier: Option<(u8, Handle)> = None;
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    // SIGTERM (k16-1, `crate::stop`): no request taken after it; what is
    // in flight finished and answered (a command the disk never finishes
    // is failed after the driver's limit, as always); a FLUSH or
    // SHUT_DOWN waiting for them answered; then the disk shut down, and
    // the driver ends. A request still in the channel was never answered,
    // so no write a client was told is done is lost. init's grace, then
    // SIGKILL, bounds it all.
    crate::stop::catch();
    crate::stop::serve_here();
    let mut shut = Shut::default();
    let mut stopping = false;
    // device-idle-2: init's channel, until it closes or fails.
    let mut control = device.control();
    loop {
        while let Some((slot, status)) = device.finished() {
            if let Some(flight) = slots.get_mut(slot).and_then(Option::take) {
                finish(device, slot, flight, status);
            }
        }
        stopping |= crate::stop::asked();
        let busy = slots.iter().filter(|s| s.is_some()).count();
        if busy == 0 {
            if let Some((op, reply)) = barrier.take() {
                let status = if op == block::FLUSH { device.flush() } else { device.shut_down() };
                shut.note(Some(op), status);
                send_answer(reply, None, &[status]);
            }
            if stopping {
                return stopped(name, &shut, || device.shut_down());
            }
            if open == [false, false] {
                return 0;
            }
        }

        // What to wait for: a request, if one can be taken; the disk, if
        // something is in flight.
        let mut waiting = [0u64; 3 + MORE_INTERRUPTS_MAX];
        let mut count = 0;
        if barrier.is_none() && busy < depth && !stopping {
            for (n, &channel) in [writers, readers].iter().enumerate() {
                if open[n] {
                    waiting[count] = channel;
                    count += 1;
                }
            }
        }
        // device-idle-2: init's run-time messages, with nothing in
        // flight only (`Queued::control`) - a disk kept busy hears them
        // at its next pause. `idle` for every disk, listening or not:
        // ahci's other disks have no channel and take a change there.
        if busy == 0 && barrier.is_none() {
            device.idle();
        }
        let control_at = match control {
            Some(channel) if busy == 0 && barrier.is_none() => {
                waiting[count] = channel;
                count += 1;
                Some(count - 1)
            }
            _ => None,
        };
        let interrupt = if busy > 0 { device.interrupt() } else { None };
        let lines_from = count;
        if let Some(line) = interrupt {
            waiting[count] = line;
            count += 1;
            for &more in device.more_interrupts().iter().take(MORE_INTERRUPTS_MAX) {
                waiting[count] = more;
                count += 1;
            }
        }
        // Polled: look again at the next tick. With an interrupt: when it
        // comes - but with something in flight, at least once a second
        // all the same, so that a command the disk never finishes is
        // found (`finished` fails it after the driver's limit) rather
        // than waited for for ever.
        let deadline = match (busy > 0, interrupt.is_some()) {
            (false, _) => None,
            (true, false) => Some(crate::ticks() + 1),
            (true, true) => Some(crate::ticks() + abi::TICKS_PER_SECOND),
        };
        let which = match (count, deadline) {
            // Polled, with nothing to take: look again soon.
            (0, _) => {
                crate::yield_now();
                continue;
            }
            // Stopping, with commands in flight (a deadline is then set):
            // only the disk's lines and the deadline are waited for, by a
            // wait that restarts if interrupted. `stop::wait_until` would
            // answer Stop at once every time round - the loop then spun
            // at full speed until the last command ended, and never took
            // its interrupt lines (the review of k16-1). The restarting
            // wait also takes up the THREAD_INTERRUPT the TERM may have
            // left latched.
            (_, Some(deadline)) if stopping => match crate::object_wait_until(&waiting[..count], deadline) {
                Ok(Some(n)) => n,
                Ok(None) => continue,
                Err(_) => return 6,
            },
            // SIGTERM ends the wait (`crate::stop`): seen at the top.
            (_, Some(deadline)) => match crate::stop::wait_until(&waiting[..count], deadline) {
                Ok(crate::stop::Waited::Ready(n)) => n,
                Ok(_) => continue,
                Err(_) => return 6,
            },
            (_, None) => match crate::stop::wait(&waiting[..count]) {
                Ok(crate::stop::Waited::Ready(n)) => n,
                Ok(_) => continue,
                Err(_) => return 6,
            },
        };
        if interrupt.is_some() && which >= lines_from {
            let _ = crate::interrupt_wait(waiting[which]); // pending: returns at once
            device.interrupt_seen();
            continue;
        }
        if Some(which) == control_at {
            let channel = waiting[which];
            match crate::receive(channel, &mut message, &mut handles) {
                Ok((n, received)) => {
                    // None are expected: any that come are not kept.
                    for &handle in &handles[..received] {
                        let _ = crate::close(handle);
                    }
                    device.control_message(&message[..n]);
                }
                // Init gone, or the channel unusable: the disk is served
                // all the same, with what it has.
                Err(Error::PeerClosed) => control = None,
                Err(error) => {
                    println!("[{name}] init's channel: {error:?} - no more run-time options");
                    control = None;
                }
            }
            continue;
        }

        let requests = waiting[which];
        let may_write = requests == writers;
        let (n, received) = match crate::receive(requests, &mut message, &mut handles) {
            Ok(got) => got,
            Err(Error::PeerClosed) => {
                open[usize::from(!may_write)] = false;
                continue;
            }
            Err(error) => {
                println!("[{name}] cannot receive: {error:?}");
                return 6;
            }
        };
        if !(1..=2).contains(&received) {
            for &handle in &handles[..received] {
                let _ = crate::close(handle);
            }
            continue;
        }
        let reply = handles[0];
        let lent = (received == 2).then_some(handles[1]);
        let request = &message[..n];
        let op = request.first().copied();
        let writes = matches!(op, Some(block::WRITE | block::WRITE_MANY | block::WRITE_MANY_FUA | block::FLUSH | block::SHUT_DOWN | block::DISCARD));
        if writes && !may_write {
            send_answer(reply, lent, &[block::READ_ONLY]);
            continue;
        }
        if failing(op) {
            send_answer(reply, lent, &[block::IO_ERROR]);
            continue;
        }
        // Anything but SHUT_DOWN that reaches the disk wakes it (`Shut`).
        if op != Some(block::SHUT_DOWN) {
            shut.note(op, 0);
        }
        match op {
            Some(block::READ | block::WRITE | block::READ_MANY | block::WRITE_MANY | block::WRITE_MANY_FUA) => {
                // The crash tests die in the middle of a write: with
                // nothing else in flight, as `serve` does them.
                if crash_due(request) {
                    drain(device, &mut slots);
                    die_mid_write(&mut OneAtATime(device), name, request, lent);
                }
                let Some(slot) = slots.iter().position(Option::is_none) else { continue };
                match begin(device, slot, request, lent) {
                    Ok(answer) => slots[slot] = Some(InFlight { reply, lent, answer }),
                    Err(status) => send_answer(reply, lent, &[status]),
                }
            }
            // J117: with nothing in flight - a discard is ordered like a
            // write, and the drivers send it as a command of its own.
            // The client waits for answers before discarding what it
            // wrote, so draining here costs only this request's wait.
            Some(block::DISCARD) => {
                drain(device, &mut slots);
                let status = discard(&mut OneAtATime(device), request);
                send_answer(reply, lent, &[status]);
            }
            Some(block::FLUSH | block::SHUT_DOWN) if n == 1 => {
                if busy == 0 {
                    let status = if op == Some(block::FLUSH) { device.flush() } else { device.shut_down() };
                    shut.note(op, status);
                    send_answer(reply, lent, &[status]);
                } else {
                    if let Some(lent) = lent {
                        let _ = crate::close(lent);
                    }
                    barrier = op.map(|op| (op, reply));
                }
            }
            // INFO, STALL, CRASH, CRASH_AT and what is no request: as
            // `serve` answers them. None of them touches the disk, so the
            // transfers in flight go on (init's watchdog asks INFO every
            // second, and is answered at once).
            _ => {
                let mut answer_bytes = [0u8; abi::MESSAGE_MAX as usize];
                // OneAtATime lends nothing on (`transfer_lent`'s default):
                // `lent` stays as it came.
                let mut lent = lent;
                let (length, stall) = answer_other(&mut OneAtATime(device), name, request, &mut answer_bytes, may_write, lent.as_mut());
                send_answer(reply, lent, &answer_bytes[..length]);
                if stall > 0 {
                    println!("[{name}] asked to stall: answering nothing for {stall} ticks");
                    crate::sleep(stall);
                    println!("[{name}] answering again");
                }
            }
        }
    }
}

/// The most interrupts a queued driver waits on besides its first.
pub const MORE_INTERRUPTS_MAX: usize = 7;

/// Until any of the driver's interrupts comes (it is then taken, and
/// `interrupt_seen` told); polled, a turn given away. False if the wait
/// itself failed.
///
/// A line that is a doorbell channel (ahci-ports-2: with more than one
/// disk on a controller, one thread waits on the controller's line and
/// rings each disk's bell) is waited on by `object_wait` alone - a real
/// wait, for a ring - and `interrupt_wait` on it fails at once
/// (WrongType). That failure is not the wait's: as `serve_queued`'s own
/// loop, it is ignored, and `interrupt_seen` takes the bell's rings, so
/// the next `object_wait` waits again rather than returning at once.
/// (It returned false: `drain` then gave up with transfers in flight,
/// and ahci's DISCARD after it hit its assert - "a discard with others
/// in flight", stack-night-2 and -3's satainstall64.) On a real line a
/// failed `interrupt_wait` would leave it pending and the next wait
/// returning at once: the turn is given away then, so that cannot spin
/// at full speed either.
fn wait_for_news(device: &mut impl Queued) -> bool {
    let Some(first) = device.interrupt() else {
        crate::yield_now();
        return true;
    };
    let mut lines = [first; 1 + MORE_INTERRUPTS_MAX];
    let mut count = 1;
    for &more in device.more_interrupts().iter().take(MORE_INTERRUPTS_MAX) {
        lines[count] = more;
        count += 1;
    }
    let line = match crate::object_wait(&lines[..count]) {
        Ok(n) => lines[n],
        Err(_) => return false,
    };
    match crate::interrupt_wait(line) {
        Ok(_) | Err(abi::Error::WrongType) => {}
        Err(_) => crate::yield_now(),
    }
    device.interrupt_seen();
    true
}

/// Until nothing is in flight: each finished transfer answered.
fn drain(device: &mut impl Queued, slots: &mut [Option<InFlight>; DEPTH_MAX]) {
    while slots.iter().any(Option::is_some) {
        while let Some((slot, status)) = device.finished() {
            if let Some(flight) = slots.get_mut(slot).and_then(Option::take) {
                finish(device, slot, flight, status);
            }
        }
        if !slots.iter().any(Option::is_some) {
            break;
        }
        // Never back with a transfer in flight: the caller's next
        // command (a DISCARD, a crash test's write) wants the disk idle,
        // and ahci asserts it. A wait that fails is polled instead -
        // `finished` says when each ends, and the driver's own deadline
        // fails one that never does.
        if !wait_for_news(device) {
            crate::yield_now();
        }
    }
}
