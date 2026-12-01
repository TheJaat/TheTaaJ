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
//! where sector-sized messages would take 256 of each. The device
//! cannot use the client's memory directly: it needs physical
//! addresses, and only DMA memory comes with those.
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

/// READ_MANY or WRITE_MANY: `count` sectors between the disk and the
/// client's memory object `lent`. Returns a block status.
fn transfer_many(device: &mut impl Device, write: bool, sector: u64, count: u32, lent: Handle) -> u8 {
    if count == 0 || count > block::SECTORS_MAX {
        return block::BAD_REQUEST;
    }
    let length = count as usize * block::SECTOR;
    // Is it a memory object, and big enough? Asked before mapping:
    // copying past the end of a smaller one would be a fault - in this
    // process, the driver.
    if !crate::memory_size(lent).is_ok_and(|size| size >= length as u64) {
        return block::BAD_REQUEST;
    }
    // Writable only to fill it; refused if the handle lacks the right.
    let Ok(theirs) = crate::memory_map(lent, !write) else {
        return block::BAD_REQUEST;
    };
    // SAFETY (both copies): `theirs` is a mapping of at least `length`
    // bytes, checked above, and stays mapped until the unmap below. The
    // client may change the bytes meanwhile; then it reads or writes
    // its own garbage, and nothing else.
    let status = if write {
        // SAFETY: as above; the device's buffer is ours and holds `length`.
        unsafe { theirs.copy_to_nonoverlapping(device.data(length).as_mut_ptr(), length) };
        transfer(device, true, sector, count)
    } else {
        let status = transfer(device, false, sector, count);
        if status == block::OK {
            // SAFETY: as above, the other way.
            unsafe { theirs.copy_from_nonoverlapping(device.data(length).as_ptr(), length) };
        }
        status
    };
    let _ = crate::memory_unmap(theirs);
    status
}

/// Answers one request; returns the reply's length in `reply`. `lent`
/// is the memory object that came with it, if one did.
fn answer(device: &mut impl Device, request: &[u8], reply: &mut [u8], may_write: bool, lent: Option<Handle>) -> usize {
    if !device.present() {
        reply[0] = block::NO_MEDIUM;
        return 1;
    }
    let op = request.first().copied();
    if matches!(op, Some(block::WRITE | block::WRITE_MANY | block::FLUSH | block::SHUT_DOWN)) && !may_write {
        reply[0] = block::READ_ONLY;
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
        (Some(block::SHUT_DOWN), _) if request.len() == 1 => (device.shut_down(), 0),
        (Some(block::INFO), _) => {
            reply[1..9].copy_from_slice(&device.sectors().to_le_bytes());
            reply[9] = u8::from(device.read_only());
            (block::OK, 9)
        }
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

/// Before a request is answered: if it is the write the driver is to
/// die in, the first half of a WRITE_MANY's sectors written (none of a
/// one-sector WRITE), then the driver faults - no answer, the request
/// half done, as when a driver is killed mid-I/O. init restarts it; the
/// client is told the driver stopped (its reply channel closes).
fn crash_if_due(device: &mut impl Device, name: &str, request: &[u8], lent: Option<Handle>) {
    let op = request.first().copied();
    if !matches!(op, Some(block::WRITE | block::WRITE_MANY)) || request.len() < 9 {
        return;
    }
    // Where it writes: a WRITE one sector, a WRITE_MANY its count.
    let first = u64::from_le_bytes(request[1..9].try_into().unwrap_or([0; 8]));
    let sectors = match (op, request.get(9..13)) {
        (Some(block::WRITE_MANY), Some(count)) => u64::from(u32::from_le_bytes(count.try_into().unwrap_or([0; 4]))),
        _ => 1,
    };
    let at = CRASH_AT.load(Ordering::Relaxed);
    let at_place = at != 0 && (first..first + sectors).contains(&(at - 1));
    let counted = CRASH_IN.load(Ordering::Relaxed) != 0 && CRASH_IN.fetch_sub(1, Ordering::Relaxed) == 1;
    if !(at_place || counted) {
        return;
    }
    if let (Some(block::WRITE_MANY), Some(lent), true) = (op, lent, request.len() == block::MANY_REQUEST_SIZE) {
        let sector = u64::from_le_bytes(request[1..9].try_into().unwrap_or([0; 8]));
        let count = u32::from_le_bytes(request[9..13].try_into().unwrap_or([0; 4]));
        let written = count / 2;
        if written > 0 {
            let _ = transfer_many(device, true, sector, written, lent);
        }
        println!("[{name}] dying mid-write, as asked: {written} of {count} sectors from sector {sector} written");
    } else {
        println!("[{name}] dying mid-write, as asked: a one-sector write, not written");
    }
    // SAFETY: none - this is the test: a driver that faults with a
    // request half done. Address 0 is never mapped.
    unsafe { core::ptr::read_volatile(core::ptr::null::<u8>()) };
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
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    // As in fs: room for any message, so none can get stuck.
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = match crate::receive(requests, &mut message, &mut handles) {
        Ok(received) => received,
        Err(Error::PeerClosed) => return Served::Closed,
        Err(error) => {
            println!("[{name}] cannot receive: {error:?}");
            return Served::Failed;
        }
    };
    // The reply channel, and for the "many" requests the client's
    // memory. Anything else: not a request.
    if !(1..=2).contains(&count) {
        for &handle in &handles[..count] {
            let _ = crate::close(handle);
        }
        return Served::Answered;
    }
    let lent = (count == 2).then_some(handles[1]);
    // The test of a driver that has stopped: answered first.
    let mut stall = 0;
    if n == block::REQUEST_SIZE && message[0] == block::STALL {
        let mut ticks = [0u8; 8];
        ticks.copy_from_slice(&message[1..9]);
        stall = u64::from_le_bytes(ticks);
    }
    // On either channel, as STALL: the shell, which only reads the disk,
    // asks; the writes counted are fs's (K82).
    let crash = block::crash_count(&message[..n]);
    let crash_at = block::crash_at_sector(&message[..n]);
    let length = if (1..=abi::STALL_MAX).contains(&stall) {
        reply[0] = block::OK;
        1
    } else if let Some(sector) = crash_at.filter(|&sector| sector < u64::MAX) {
        CRASH_AT.store(sector + 1, Ordering::Relaxed);
        println!("[{name}] asked to die in the middle of the next write to sector {sector}");
        reply[0] = block::OK;
        1
    } else if let Some(writes) = crash {
        CRASH_IN.store(writes, Ordering::Relaxed);
        println!("[{name}] asked to die in the middle of write {writes} from now");
        reply[0] = block::OK;
        1
    } else {
        crash_if_due(device, name, &message[..n], lent);
        stall = 0;
        answer(device, &message[..n], &mut reply, may_write, lent)
    };
    let _ = crate::send(handles[0], &reply[..length], &[]);
    for &handle in &handles[..count] {
        let _ = crate::close(handle);
    }
    if stall > 0 {
        println!("[{name}] asked to stall: answering nothing for {stall} ticks");
        crate::sleep(stall);
        println!("[{name}] answering again");
    }
    Served::Answered
}

/// Serves `device` until both channels have no clients left (0), or a
/// channel fails (6). `name` is the driver's, for its log lines.
pub fn serve(device: &mut impl Device, name: &str, writers: Handle, readers: Handle) -> i64 {
    let channels = [writers, readers];
    let mut open = [true, true];
    loop {
        // Whichever channel has a request - both, in turn, if both do.
        let live: [Handle; 2] = match open {
            [true, true] => channels,
            [true, false] => [writers; 2],
            [false, true] => [readers; 2],
            [false, false] => return 0,
        };
        let which = match crate::object_wait(&live) {
            Ok(n) => n,
            Err(_) => return 6,
        };
        let requests = live[which];
        let may_write = requests == writers;
        match serve_one(device, name, requests, may_write) {
            Served::Answered => {}
            Served::Closed => open[usize::from(!may_write)] = false, // no clients left on it
            Served::Failed => return 6,
        }
    }
}
