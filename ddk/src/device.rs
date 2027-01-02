//! The driver's side of the DDK, on TheTaaJ's runtime (the crate's
//! comment says what each part is).

use abi::ddk;
use abi::Error;
use crate::lies;
use abi::PciDeviceInfo;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use taaj::Handle;

/// TheTaaJ's runtime, the `taaj` crate: `rt::program!(main)`,
/// `rt::println!`, the system calls.
pub use taaj as rt;

/// This DDK's version (0.y: unstable - a driver builds only against the
/// 0.y it was written for).
pub const VERSION: (u8, u8) = (ddk::VERSION_MAJOR, ddk::VERSION_MINOR);

/// The exit code that says "the device is broken, start me again now"
/// (the manager restarts at once, not after its backoff).
pub const EXIT_DEVICE_BROKEN: i64 = taaj::device::DEVICE_BROKEN;

/// How a device's interrupt is wanted, in order of preference
/// ([`Device::claim`]).
pub mod kinds {
    pub const MSIX: u64 = abi::device::MSIX;
    pub const MSI: u64 = abi::device::MSI;
}


/// The lie the harness asked for (abi::ddk::LIES_*), for this process.
static LIES: AtomicU8 = AtomicU8::new(ddk::LIES_NONE);

/// The manager's channel (START's fourth handle), for the pings answered while
/// the driver waits for its device too (`Interrupt::wait`).
static CONTROL: AtomicU64 = AtomicU64::new(0);

/// Held around each look at the manager's channel and the receive after
/// it (the third code review): a driver waiting for its interrupt on one
/// thread and for requests on another would otherwise both see one ping,
/// and the one that lost would wait in `receive` for the next.
static PINGS: taaj::sync::Mutex<()> = taaj::sync::Mutex::new(());

/// Answers every ping waiting on `control`, without waiting; exits the
/// driver if the manager's end closed (it is gone, or stopping it). False
/// if the channel cannot be read (then not to be waited on: it would be
/// ready for ever).
fn answer_pings(control: Handle) -> bool {
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let _held = PINGS.lock();
    loop {
        // `receive` waits: asked only of what has a message, or whose
        // manager is gone (the first boot: a driver waited here for a
        // ping, and served nothing).
        if control == 0 || !matches!(taaj::poll(&[control]), Ok(Some(_))) {
            return true;
        }
        // Any message whole, its handles closed: one left in the channel
        // would make it ready for ever.
        match taaj::receive(control, &mut message, &mut handles) {
            Ok((n, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                if n == 1 && message[0] == ddk::PING {
                    let _ = taaj::send(control, &[ddk::PONG], &[]);
                }
            }
            Err(Error::PeerClosed) => taaj::exit(0),
            Err(_) => return false,
        }
    }
}

/// Set at the driver's first wait for requests: it has set its device
/// up by then.
static SERVING: AtomicBool = AtomicBool::new(false);

/// The lie told now. "Gone" only once the driver serves (the code review
/// of ddk-1): a device taken out of a running machine, not one that was
/// never there - told from the start, the driver could not set it up,
/// ended, and was given up before a request came.
pub(crate) fn lying() -> u8 {
    match LIES.load(Ordering::Relaxed) {
        ddk::LIES_GONE if !SERVING.load(Ordering::Relaxed) => ddk::LIES_NONE,
        lie => lie,
    }
}

/// The device, as the manager gave it.
pub struct Device {
    handle: Handle,
    info: PciDeviceInfo,
    name: String,
    timeout: u8,
    dma: Dma,
    requests: Option<Requests>,
}

impl Device {
    /// The START message, read from standard input (within 5 s of the
    /// start). Err says why not - the driver should say it and exit 1.
    pub fn take() -> Result<Device, &'static str> {
        let input = taaj::stdin().ok_or("no standard input: not started by drivers")?;
        let mut message = [0u8; ddk::Start::SIZE + 1];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let deadline = taaj::ticks() + 5 * abi::TICKS_PER_SECOND;
        let (n, count) = taaj::receive_until(input, &mut message, &mut handles, deadline).map_err(|_| "no START message")?;
        // Standard input is done with: it came with RECEIVE only, so the
        // pings go on a channel of their own, START's fourth handle.
        let _ = taaj::close(input);
        let start = ddk::Start::from_bytes(&message[..n]);
        let (Some(start), 4) = (start, count) else {
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            return Err("not a START message");
        };
        if (start.major, start.minor) != VERSION {
            return Err("a START of another DDK version");
        }
        LIES.store(start.lies, Ordering::Relaxed);
        let (device, memory, requests, control) = (handles[0], handles[1], handles[2], handles[3]);
        CONTROL.store(control, Ordering::Relaxed);
        let size = taaj::memory_size(memory).map_err(|_| "its DMA memory is not memory")?.min(start.info.dma_size);
        let base = taaj::memory_map(memory, true).map_err(|_| "its DMA memory cannot be mapped")?;
        Ok(Device {
            handle: device,
            info: start.info,
            name: String::from(start.name()),
            timeout: start.timeout.max(1),
            dma: Dma { base, physical: start.info.dma_physical, size: size as usize },
            requests: Some(Requests { receive: requests, control }),
        })
    }

    /// Its description: ids, class, address, DMA.
    pub fn info(&self) -> &PciDeviceInfo {
        &self.info
    }

    /// The driver's name, as its declaration says it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How long one request may take the device (the declaration's
    /// `timeout`), in ticks.
    pub fn timeout(&self) -> u64 {
        u64::from(self.timeout) * abi::TICKS_PER_SECOND
    }

    /// `width` bytes (1, 2, 4) of its configuration space at `offset`;
    /// all ones if it cannot be read (as an absent device reads).
    pub fn config_read(&self, offset: u16, width: u8) -> u32 {
        if lying() == ddk::LIES_GONE {
            return u32::MAX;
        }
        taaj::device::config_read(self.handle, u64::from(offset), u64::from(width)).map_or(u32::MAX, |value| value as u32)
    }

    /// BAR `bar`'s registers, and the first of `kinds` of interrupt the
    /// device has (none: the driver must poll). Switches its DMA on
    /// (bus mastering) for as long as the driver runs. Once per start.
    pub fn claim(&mut self, bar: u8, kinds: &[u64]) -> Result<(Registers, Option<Interrupt>), Error> {
        let (registers, interrupt) = taaj::device::claim_pci(self.handle, &mut self.info, u64::from(bar), kinds, &self.name)?;
        if !self.info.registers_in_memory() {
            return Err(Error::InvalidArgument);
        }
        let page = taaj::page_size();
        let offset = self.info.registers % page;
        let mapped = taaj::memory_size(registers)?;
        let length = self.info.registers_size.min(mapped.saturating_sub(offset));
        let base = taaj::memory_map(registers, true)?;
        // SAFETY: the mapping holds the BAR from `offset`, `length` bytes.
        let base = unsafe { base.add(offset as usize) };
        let interrupt = interrupt.map(|handle| Interrupt { handle, msix: self.info.msix });
        Ok((Registers { base, length: length as usize }, interrupt))
    }

    /// The DMA memory.
    pub fn dma(&self) -> &Dma {
        &self.dma
    }

    /// The clients' requests: taken once.
    pub fn requests(&mut self) -> Option<Requests> {
        self.requests.take()
    }
}

/// A device's registers: a mapped BAR, or a window of one. Every access
/// is volatile, little-endian (the PCI rule), and inside the window: one
/// outside, or not aligned, reads all ones and writes nothing - as a
/// device that is not there.
pub struct Registers {
    base: *mut u8,
    length: usize,
}

// SAFETY: device registers, reachable from any thread of the driver.
unsafe impl Send for Registers {}

impl Registers {
    /// How many bytes.
    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// `length` bytes from `offset`, if inside.
    pub fn window(&self, offset: usize, length: usize) -> Option<Registers> {
        (offset.checked_add(length)? <= self.length).then(|| Registers {
            // SAFETY: inside the mapping (checked).
            base: unsafe { self.base.add(offset) },
            length,
        })
    }

    fn at(&self, offset: usize, width: usize) -> Option<*mut u8> {
        if lying() == ddk::LIES_GONE {
            return None;
        }
        (offset.checked_add(width)? <= self.length && offset % width == 0).then(|| {
            // SAFETY: inside the mapping, aligned (checked).
            unsafe { self.base.add(offset) }
        })
    }

    pub fn read8(&self, offset: usize) -> u8 {
        // SAFETY: `at` checked it.
        self.at(offset, 1).map_or(u8::MAX, |p| unsafe { p.read_volatile() })
    }
    pub fn read16(&self, offset: usize) -> u16 {
        // SAFETY: `at` checked it.
        self.at(offset, 2).map_or(u16::MAX, |p| u16::from_le(unsafe { p.cast::<u16>().read_volatile() }))
    }
    pub fn read32(&self, offset: usize) -> u32 {
        // SAFETY: `at` checked it.
        self.at(offset, 4).map_or(u32::MAX, |p| u32::from_le(unsafe { p.cast::<u32>().read_volatile() }))
    }
    pub fn write8(&self, offset: usize, value: u8) {
        if let Some(p) = self.at(offset, 1) {
            // SAFETY: `at` checked it.
            unsafe { p.write_volatile(value) }
        }
    }
    pub fn write16(&self, offset: usize, value: u16) {
        if let Some(p) = self.at(offset, 2) {
            // SAFETY: `at` checked it.
            unsafe { p.cast::<u16>().write_volatile(value.to_le()) }
        }
    }
    pub fn write32(&self, offset: usize, value: u32) {
        if let Some(p) = self.at(offset, 4) {
            // SAFETY: `at` checked it.
            unsafe { p.cast::<u32>().write_volatile(value.to_le()) }
        }
    }
}

// The virtio crate's register access, through these: so a virtio
// device set up by `ddk::virtio` is reached only here, where `gone` lies.
impl ::virtio::modern::Registers for Registers {
    fn read8(&mut self, offset: u32) -> u8 {
        Registers::read8(self, offset as usize)
    }
    fn read16(&mut self, offset: u32) -> u16 {
        Registers::read16(self, offset as usize)
    }
    fn read32(&mut self, offset: u32) -> u32 {
        Registers::read32(self, offset as usize)
    }
    fn write8(&mut self, offset: u32, value: u8) {
        Registers::write8(self, offset as usize, value)
    }
    fn write16(&mut self, offset: u32, value: u16) {
        Registers::write16(self, offset as usize, value)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        Registers::write32(self, offset as usize, value)
    }
}

/// What a wait for the interrupt came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// It fired (or may have: look at the device - an interrupt says
    /// nothing a driver may trust).
    Fired,
    /// The deadline came first.
    TimedOut,
}

/// The device's interrupt (MSI or MSI-X: a packaged driver never has a
/// wired line).
pub struct Interrupt {
    handle: Handle,
    msix: bool,
}

/// How many storm wakes before a tick's sleep: about a thousand a second.
const STORM_BURST: u32 = 10;
static STORM_COUNT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

impl Interrupt {
    /// Whether it is MSI-X (its queue's vector is then entry 0).
    pub fn msix(&self) -> bool {
        self.msix
    }

    /// Waits for it until the tick count reaches `deadline`. After each
    /// wake, the harness's ring lies (if asked) are written into every
    /// queue's used ring, where the device writes, before the driver
    /// looks (`lies`).
    pub fn wait(&self, deadline: u64) -> Waited {
        match lying() {
            ddk::LIES_STORM => {
                let _ = answer_pings(CONTROL.load(Ordering::Relaxed));
                if let Ok(Some(_)) = taaj::poll(&[self.handle]) {
                    let _ = taaj::interrupt_wait(self.handle);
                }
                if STORM_COUNT.fetch_add(1, Ordering::Relaxed) % STORM_BURST == STORM_BURST - 1 {
                    taaj::sleep(1);
                }
                // Its deadline still kept (the code review of ddk-1): a
                // driver waiting out a silent device must see it pass.
                if taaj::ticks() >= deadline {
                    return Waited::TimedOut;
                }
                return Waited::Fired;
            }
            ddk::LIES_GONE => {
                // A device taken out raises nothing.
                // Pings still answered meanwhile.
                let mut control = CONTROL.load(Ordering::Relaxed);
                loop {
                    if !answer_pings(control) {
                        control = 0;
                    }
                    let now = taaj::ticks();
                    if now >= deadline {
                        return Waited::TimedOut;
                    }
                    if control == 0 {
                        taaj::sleep(deadline - now);
                        return Waited::TimedOut;
                    }
                    if !matches!(taaj::object_wait_until(&[control], deadline), Ok(Some(_))) {
                        return Waited::TimedOut;
                    }
                }
            }
            _ => {}
        }
        // The manager's pings answered while the device is waited for
        // (ddk-1's first full harness run: a driver waiting out a hung
        // device, request after request, answered none for 3 s and was
        // stopped as hung).
        let mut control = CONTROL.load(Ordering::Relaxed);
        loop {
            if !answer_pings(control) {
                control = 0;
            }
            let waited: &[Handle] = if control == 0 { &[self.handle] } else { &[self.handle, control] };
            match taaj::object_wait_until(waited, deadline) {
                Ok(Some(0)) => {
                    let _ = taaj::interrupt_wait(self.handle);
                    lies::tell(lying());
                    return Waited::Fired;
                }
                Ok(Some(_)) => continue,
                _ => return Waited::TimedOut,
            }
        }
    }
}

/// The DMA memory the manager asked for the device: mapped here, and at
/// `physical` for the device (through the IOMMU).
pub struct Dma {
    base: *mut u8,
    physical: u64,
    size: usize,
}

// SAFETY: memory of this process's, shared only with its device.
unsafe impl Send for Dma {}

impl Dma {
    pub fn size(&self) -> usize {
        self.size
    }

    /// The device's address of byte `offset`, if inside.
    pub fn device_address(&self, offset: usize) -> Option<u64> {
        (offset < self.size).then(|| self.physical + offset as u64)
    }

    /// Zeroes it all: a driver started again does so before the device
    /// is given any of it (the last driver's rings are in it).
    pub fn zero(&self) {
        // SAFETY: the mapping is `size` bytes.
        unsafe { self.base.write_bytes(0, self.size) }
    }

    /// The pointer to byte `offset` of `length` bytes, if inside: for a
    /// queue's rings (`ddk::virtio`).
    pub fn pointer(&self, offset: usize, length: usize) -> Option<*mut u8> {
        // SAFETY: inside the mapping (checked).
        (offset.checked_add(length)? <= self.size).then(|| unsafe { self.base.add(offset) })
    }

    /// Copies `out.len()` bytes from `offset` (what the device wrote).
    /// False if not inside.
    pub fn read(&self, offset: usize, out: &mut [u8]) -> bool {
        let Some(from) = self.pointer(offset, out.len()) else { return false };
        for (n, byte) in out.iter_mut().enumerate() {
            // SAFETY: inside (checked); volatile: the device writes it.
            *byte = unsafe { from.add(n).read_volatile() };
        }
        true
    }

    /// Copies `bytes` to `offset` (for the device to read). False if not
    /// inside.
    pub fn write(&self, offset: usize, bytes: &[u8]) -> bool {
        let Some(to) = self.pointer(offset, bytes.len()) else { return false };
        for (n, &byte) in bytes.iter().enumerate() {
            // SAFETY: inside (checked).
            unsafe { to.add(n).write_volatile(byte) };
        }
        true
    }
}

/// The clients' requests, and the manager's pings.
pub struct Requests {
    receive: Handle,
    control: Handle,
}

/// One client's request: its op (the first byte) and the rest, and the
/// channel to answer on. Answered once ([`Request::reply`]); dropped
/// unanswered, its channel closes, and the client is told so.
pub struct Request {
    pub op: u8,
    pub payload: Vec<u8>,
    reply: Handle,
}

impl Request {
    /// Answers: `status` (abi::ddk::OK, BAD_REQUEST, DEVICE_HUNG, ...)
    /// and `payload` (at most a message, less the status byte).
    pub fn reply(self, status: u8, payload: &[u8]) {
        let mut message = Vec::with_capacity(1 + payload.len());
        message.push(status);
        message.extend_from_slice(&payload[..payload.len().min(abi::MESSAGE_MAX as usize - 1)]);
        let _ = taaj::send(self.reply, &message, &[]);
        // `drop` closes the channel.
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        let _ = taaj::close(self.reply);
    }
}

impl Requests {
    /// The next request, waiting until the tick count reaches
    /// `deadline` (None then). Meanwhile the manager's pings are answered
    /// and its INFO asked by clients; when the manager's channel closes
    /// (it is gone for good, or stopping this driver) the driver exits.
    pub fn next(&mut self, deadline: u64) -> Option<Request> {
        SERVING.store(true, Ordering::Relaxed);
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let mut control_readable = true;
        loop {
            // A manager's channel that cannot be read is not waited on:
            // it would be ready for ever (the third security review).
            control_readable &= answer_pings(self.control);
            let waited: &[Handle] = if control_readable { &[self.receive, self.control] } else { &[self.receive] };
            match taaj::object_wait_until(waited, deadline) {
                Ok(Some(0)) => {}
                Ok(Some(_)) => continue,
                _ => return None,
            }
            let (n, count) = match taaj::receive(self.receive, &mut message, &mut handles) {
                Ok(received) => received,
                // Its requests channel closed (the manager gave the
                // driver up, or let its device go): nothing more will
                // come - not a channel to spin on.
                Err(Error::PeerClosed) => taaj::exit(0),
                Err(_) => continue,
            };
            // One handle, the reply channel; any more closed; none: it
            // cannot be answered, dropped.
            for &extra in handles.iter().take(count).skip(1) {
                let _ = taaj::close(extra);
            }
            if count == 0 || n == 0 {
                if count > 0 {
                    let _ = taaj::close(handles[0]);
                }
                continue;
            }
            let request = Request { op: message[0], payload: message[1..n].to_vec(), reply: handles[0] };
            if request.op == ddk::INFO {
                request.reply(ddk::OK, &[ddk::VERSION_MAJOR, ddk::VERSION_MINOR]);
                continue;
            }
            return Some(request);
        }
    }

    /// Answers the manager's pings now, without waiting: for a driver
    /// busy with one request for long. Exits if its channel closed.
    pub fn pings(&mut self) {
        let _ = answer_pings(self.control);
    }
}
