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
        let depth = if n >= block::INFO_SIZE { usize::from(reply[10]).max(1) } else { 1 };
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
}

const BLOCK_SECTORS: u64 = (taajfs::format::BLOCK_SIZE / block::SECTOR) as u64;

fn device_error(what: &'static str) -> impl Fn(DiskError) -> taajfs::DeviceError {
    move |error| taajfs::DeviceError {
        what,
        code: match error {
            DiskError::Refused(status) => Some(i64::from(status)),
            DiskError::Unreachable(_) => None,
        },
    }
}

impl Region {
    pub fn new(disk: Disk, window: Window, start: u64, sectors: u64) -> Region {
        Region { disk, window, start, sectors }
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
    fn read_block(&mut self, number: u32, buffer: &mut taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        let first = self.first_sector(number)?;
        self.disk.read_many(&mut self.window, first, BLOCK_SECTORS as u32).map_err(device_error("disk read"))?;
        buffer.copy_from_slice(&self.window.bytes()[..taajfs::format::BLOCK_SIZE]);
        Ok(())
    }

    fn read_blocks(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), taajfs::DeviceError> {
        const BLOCK: usize = taajfs::format::BLOCK_SIZE;
        let per_request = (self.window.sectors() as usize * block::SECTOR / BLOCK).max(1);
        for (n, part) in buffer.chunks_mut(per_request * BLOCK).enumerate() {
            let blocks = (part.len() / BLOCK) as u32;
            let start = self.first_sector(first + (n * per_request) as u32)?;
            if start + u64::from(blocks) * BLOCK_SECTORS > self.start + self.sectors {
                return Err(taajfs::DeviceError::new("block past the end of the disk"));
            }
            let sectors = blocks * BLOCK_SECTORS as u32;
            self.disk.read_many(&mut self.window, start, sectors).map_err(device_error("disk read"))?;
            part.copy_from_slice(&self.window.bytes()[..part.len()]);
        }
        Ok(())
    }

    fn write_block(&mut self, number: u32, buffer: &taajfs::format::Block) -> Result<(), taajfs::DeviceError> {
        let first = self.first_sector(number)?;
        self.window.bytes()[..taajfs::format::BLOCK_SIZE].copy_from_slice(buffer);
        self.disk.write_many(&mut self.window, first, BLOCK_SECTORS as u32).map_err(device_error("disk write"))
    }

    fn flush(&mut self) -> Result<(), taajfs::DeviceError> {
        self.disk.flush().map_err(device_error("disk flush"))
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
