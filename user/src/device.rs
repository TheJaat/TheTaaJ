//! A device handle, from a driver's side (call::DEVICE, abi::device;
//! K75, TheTaaJ entry 171).
//!
//! The kernel hands every device it finds to init the same way - a
//! description and a device handle - and knows no kind of device. So
//! what the kernel used to decide for each kind is the driver's now:
//! which BAR its registers are in, and which kind of interrupt suits it
//! (an Intel e1000 wants MSI, an xHCI controller MSI before MSI-X).
//! `claim_pci` and `claim_mmio` ask for those and fill in the parts of
//! the description the kernel used to (`registers`, `io_base`, `msix`,
//! `msi`; init fills `dma_physical` and `dma_size`), so that a driver's
//! start goes on as before, with the handles it used to be given. And
//! `claim_pci` asks for the device's DMA, which lasts until the driver
//! ends (K77).

use core::sync::atomic::{AtomicU64, Ordering};

use abi::device::{self as op, Bar};
use abi::{call, Error, MmioDeviceInfo, PciDeviceInfo};

use crate::{println, syscall5, Handle};

fn device(handle: Handle, which: u64, argument: u64, out: u64) -> Result<u64, Error> {
    abi::decode(syscall5(call::DEVICE, handle, which, argument, out, 0))
}

/// `width` bytes (1, 2 or 4) of the device's configuration space at
/// `offset` (PCI).
pub fn config_read(handle: Handle, offset: u64, width: u64) -> Result<u64, Error> {
    device(handle, op::CONFIG_READ, op::config(offset, width), 0)
}

/// A window on the function's configuration space (K14, prt-2's
/// device::CONFIG_WINDOW): a new handle that reads the whole space, as
/// this one does, and writes `length` bytes from `first` alone - no BAR,
/// no interrupt, no DMA. init makes them from its device handles for
/// the services whose files ask (`config-window`, device-config-1).
/// AccessDenied for a range over the standard header or a capability;
/// InvalidArgument for an empty range, one past 256 bytes, or a device
/// not on PCI.
pub fn config_window(handle: Handle, first: u16, length: u16) -> Result<Handle, Error> {
    device(handle, op::CONFIG_WINDOW, op::window(first, length), 0)
}

/// Writes `value`, `width` bytes (1, 2 or 4, `offset` aligned to it),
/// through a configuration window (`config_window`): an access of that
/// width alone. AccessDenied outside the window, or on a device handle.
pub fn config_write(window: Handle, offset: u16, width: u8, value: u32) -> Result<(), Error> {
    device(window, op::CONFIG_WRITE, op::config_write(offset, width, value), 0).map(|_| ())
}

/// BAR `n`: a handle to it (I/O ports, or memory to map), and what it is.
pub fn bar(handle: Handle, n: u64) -> Result<(Handle, Bar), Error> {
    let mut out = [0u8; Bar::SIZE];
    let bar = device(handle, op::BAR, n, out.as_mut_ptr() as u64)?;
    Ok((bar, Bar::from_bytes(&out).unwrap_or_default()))
}

/// A device-tree node's platform device (abi::device::PLATFORM,
/// platform-dev-1), asked of the platform handle `platform` by the
/// node's number from its "dtnode" message: a device handle, BAR 0 its
/// registers, WIRED its line. Only init holds a platform handle for this.
pub fn platform_node(platform: Handle, node: u32) -> Result<Handle, Error> {
    device(platform, op::PLATFORM, u64::from(node), 0)
}

/// Seals the platform handles (abi::device::PLATFORM_SEAL): no new
/// platform device from now on, for any holder; one asked again exactly
/// as granted is still given. Once the boot's asks are made.
pub fn platform_seal(platform: Handle) -> Result<(), Error> {
    device(platform, op::PLATFORM, op::PLATFORM_SEAL, 0).map(|_| ())
}

/// A platform device the AML describes (PC only; power's): `start` and
/// `size` whole pages, `route` its line (`op::route(...)` or
/// `op::NO_ROUTE`). The kernel refuses memory, the kernel's pages, other
/// devices' registers and the lines others hold (abi::device::PLATFORM).
pub fn platform_acpi(platform: Handle, start: u64, size: u64, route: u64) -> Result<Handle, Error> {
    let ask = op::PlatformAsk { start, size, route }.to_bytes();
    device(platform, op::PLATFORM, op::PLATFORM_ACPI, ask.as_ptr() as u64)
}

/// The device's interrupt, of `kind` (op::MSIX, op::MSI, op::WIRED).
pub fn interrupt(handle: Handle, kind: u64) -> Result<Handle, Error> {
    device(handle, op::INTERRUPT, kind, 0)
}

/// Its MSI-X entry `index` (K79): a line of its own, raised on a CPU
/// of its own - for a device with a queue per CPU. NotFound past its
/// table.
pub fn interrupt_entry(handle: Handle, index: u16) -> Result<Handle, Error> {
    device(handle, op::INTERRUPT, op::interrupt(op::MSIX, u64::from(index)), 0)
}

/// Memory object `memory` of this program's (held with WRITE) mapped for
/// the device (K80), below 2^`bits` in the device's addresses (0: 64
/// bits): the mapping's handle - closing it takes the memory back - and
/// the address the device knows it by. NotFound without an IOMMU, or
/// for a device that does not see the caches (k206-1). A
/// handle without WRITE (but READ) is mapped for the device to read
/// only: see `dma_map_for`.
pub fn dma_map(handle: Handle, memory: Handle, bits: u64) -> Result<(Handle, u64), Error> {
    dma_map_for(handle, memory, bits).map(|(mapping, at, _)| (mapping, at))
}

/// As `dma_map`, and whether the device may write the memory (K221):
/// false if the handle held only READ.
pub fn dma_map_for(handle: Handle, memory: Handle, bits: u64) -> Result<(Handle, u64, bool), Error> {
    let mut inout = bits;
    let mapping = device(handle, op::DMA_MAP, memory, &raw mut inout as u64)?;
    Ok((mapping, inout & !1, inout & 1 == 0))
}

/// A display controller's screens (K232): `pages` pages in one memory
/// object - one buffer to the CPU - made of runs of contiguous memory,
/// each written to `runs` as (physical address, bytes); how many. Only a
/// GPU may (NotFound for others), at most
/// `abi::device::SCREENS_PAGES_MAX`.
pub fn dma_pieces(handle: Handle, pages: u64, runs: &mut [(u64, u64); op::PIECES_MAX]) -> Result<(Handle, usize), Error> {
    let mut words = [0u64; 1 + 2 * op::PIECES_MAX];
    let memory = device(handle, op::DMA_PIECES, pages, words.as_mut_ptr() as u64)?;
    let count = (words[0] as usize).min(op::PIECES_MAX);
    for (n, run) in runs.iter_mut().enumerate().take(count) {
        *run = (words[1 + 2 * n], words[2 + 2 * n] * crate::page_size());
    }
    Ok((memory, count))
}

/// Intel's built-in graphics' IGD OpRegion (k217-kms-1,
/// abi::device::OPREGION): the firmware's memory holding the VBT, as a
/// memory object of the whole pages around it - where in the first page
/// it starts is ASLS's low 12 bits (`config_read(handle, 0xFC, 4)`).
/// NotFound for another device or none; AccessDenied if the firmware's
/// map does not keep it.
pub fn opregion(handle: Handle) -> Result<Handle, Error> {
    device(handle, op::OPREGION, 0, 0)
}

/// `pages` pages of contiguous memory for the device to DMA to, and
/// their physical address.
pub fn dma(handle: Handle, pages: u64) -> Result<(Handle, u64), Error> {
    let mut physical = 0u64;
    let memory = device(handle, op::DMA, pages, &raw mut physical as u64)?;
    Ok((memory, physical))
}

/// The device to D-state `state` (abi::device::D0 or D3HOT; K83): its
/// state before. Returns once it may be used; back in D0 it was reset
/// unless it says otherwise, so its driver sets it up again.
pub fn power(handle: Handle, state: u64) -> Result<u64, Error> {
    device(handle, op::POWER, state, 0)
}

/// Tells the kernel where the device's pin arrives (K14): `route` as
/// abi::device::route made it, from the power service's answer. Once,
/// before anyone asks for its interrupt; again: AccessDenied.
pub fn route(handle: Handle, route: u64) -> Result<(), Error> {
    device(handle, op::ROUTE, route, 0).map(|_| ())
}

/// Where the device's pin `pin` (1-4) arrives on a root bus (K14),
/// followed by the kernel up through the PCI-to-PCI bridges above it:
/// (the root bus, the slot there, the pin there, the bridges crossed).
/// Power's `Route` is asked about this; `pci_path` and `RoutePath` when
/// a bridge on the way may have a `_PRT` of its own. None if the kernel
/// cannot say.
pub fn pin_at_root(handle: Handle, pin: u8) -> Option<(u8, u8, u8, u8)> {
    device(handle, op::PIN_AT_ROOT, u64::from(pin), 0).ok().and_then(abi::device::at_root_of)
}

/// The PCI-to-PCI bridges above the device, from the root bus down (K14's
/// bridges): the root bus, and each bridge's `device << 3 | function`
/// (the first `count` bytes), as power's `RoutePath` takes them. None
/// if the kernel cannot say - more than abi::device::PATH_BRIDGES_MAX
/// bridges, or a kernel without PCI_PATH: then `pin_at_root` and
/// `Route`, the swizzle all the way up.
pub fn pci_path(handle: Handle) -> Option<(u8, [u8; abi::device::PATH_BRIDGES_MAX], usize)> {
    device(handle, op::PCI_PATH, 0, 0).ok().and_then(abi::device::path_of)
}

/// The pin (1-4: INTA#-INTD#) of a PCI function that has neither MSI-X
/// nor MSI (K14) - its only interrupt then - or None: it has one of
/// them, or no pin. Read from its configuration space: the status
/// register's capabilities bit, then the list from offset 0x34.
pub fn wired_only_pin(handle: Handle) -> Option<u8> {
    const STATUS: u64 = 0x06;
    const STATUS_CAPABILITIES: u64 = 1 << 4;
    const CAPABILITIES: u64 = 0x34;
    const MSI: u64 = 0x05;
    const MSIX: u64 = 0x11;
    const INTERRUPT_PIN: u64 = 0x3D;
    if config_read(handle, STATUS, 2).ok()? & STATUS_CAPABILITIES != 0 {
        let mut at = config_read(handle, CAPABILITIES, 1).ok()? & !3;
        // A list that loops (broken hardware) ends after as many
        // entries as the 192 bytes past the header can hold.
        for _ in 0..48 {
            if at < 0x40 {
                break;
            }
            if matches!(config_read(handle, at, 1).ok()?, MSI | MSIX) {
                return None;
            }
            at = config_read(handle, at + 1, 1).ok()? & !3;
        }
    }
    let pin = config_read(handle, INTERRUPT_PIN, 1).ok()? as u8;
    (1..=4).contains(&pin).then_some(pin)
}

/// What an IOMMU confines of the device now (ddk-1, abi::device::
/// CONFINED): `CONFINED_DMA` and `CONFINED_INTERRUPTS` bits; 0 if the
/// kernel cannot say, or is a kernel before ddk-1 (an unknown op).
pub fn confined(handle: Handle) -> u64 {
    device(handle, op::CONFINED, 0, 0).unwrap_or(0)
}

/// Lowers the device's DMA budget to `pages`, for every holder, for good
/// (ddk-1, abi::device::DMA_LIMIT): never raises it.
pub fn dma_limit(handle: Handle, pages: u64) -> Result<(), Error> {
    device(handle, op::DMA_LIMIT, pages, 0).map(|_| ())
}

/// Whether the device's DMA sees the CPUs' caches (K164). If not, its
/// driver makes its DMA memory agree with them around each transfer
/// (`dma_sync`, or `sync_through` and `sync_physical`). A kernel that
/// does not know the question answers for a device that does.
pub fn coherent(handle: Handle) -> bool {
    device(handle, op::COHERENT, 0, 0) != Ok(0)
}

/// `length` bytes at `offset` of DMA memory made to agree between the
/// caches and memory (K164): before the device reads them (`to_device`)
/// or around its writing them.
pub fn dma_sync(memory: Handle, offset: u64, length: u64, to_device: bool) -> Result<(), Error> {
    let direction = if to_device { abi::dma::TO_DEVICE } else { abi::dma::FROM_DEVICE };
    abi::decode(syscall5(call::DMA_SYNC, memory, offset, length, direction, 0)).map(|_| ())
}

/// The DMA memory `sync_physical` works on: its handle, physical
/// address and size. A driver has one such memory.
static SYNC_MEMORY: AtomicU64 = AtomicU64::new(0);
static SYNC_PHYSICAL: AtomicU64 = AtomicU64::new(0);
static SYNC_SIZE: AtomicU64 = AtomicU64::new(0);
/// The syncs made, for the driver to say.
pub static SYNCS: AtomicU64 = AtomicU64::new(0);

/// Names the DMA memory - `size` bytes at `physical` - that a device
/// which does not see the caches uses (K164): `sync_physical` then
/// works on it.
pub fn sync_through(memory: Handle, physical: u64, size: u64) {
    SYNC_PHYSICAL.store(physical, Ordering::Relaxed);
    SYNC_SIZE.store(size, Ordering::Relaxed);
    SYNC_MEMORY.store(memory, Ordering::Release);
}

/// The exit code of a driver whose device broke a virtio queue.
pub const QUEUE_BROKEN: i64 = 9;
/// The exit code of a driver whose device will finish nothing more: it
/// says it needs a reset (virtio's NEEDS_RESET), or a request it was
/// given has not come back within the driver's limit (virtio-zero-1).
pub const DEVICE_BROKEN: i64 = 10;

/// Whether this driver has said that its device lied (once a driver).
static LIES_SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// After a driver takes from a virtio queue: what `Queue` found wrong
/// in what the device gave back (virtio-used-1). The first lie is said,
/// once a driver - the queue already skipped or cut it. A broken queue
/// (its used index run more than a ring ahead) will never give anything
/// back again: rather than wait on it for ever, the driver says so and
/// ends, and init starts it afresh, which resets the device.
pub fn check_queue(program: &str, queue_name: &str, queue: &virtio::Queue) {
    if queue.lies() > 0 && !LIES_SAID.swap(true, Ordering::Relaxed) {
        crate::println!("[{program}] the device gave back on its {queue_name} queue what it was not given, or said it wrote more than it could: passed over (said once)");
    }
    if queue.broken() {
        crate::println!("[{program}] the device broke its {queue_name} queue (its used index ran more than a ring ahead): ending, to be started afresh");
        crate::exit(QUEUE_BROKEN);
    }
}

/// For a driver whose device does not see the caches (K164): names its
/// DMA memory - mapped at `mapped`, `physical` for the device - and
/// forgets whatever the CPU holds of all of it, written back first, so
/// that what was set up before this (buffers already offered) agrees
/// too. Then each of `queues` syncs around every request. True if the
/// device does not see the caches and this was done.
pub fn sync_queues(handle: Handle, memory: Handle, mapped: *mut u8, physical: u64, queues: &mut [&mut virtio::Queue]) -> bool {
    if coherent(handle) {
        return false;
    }
    let size = crate::memory_size(memory).unwrap_or(0);
    sync_through(memory, physical, size);
    let _ = dma_sync(memory, 0, size, false);
    for queue in queues {
        let at = physical + (queue.base() as u64 - mapped as u64);
        queue.sync_with(at, sync_physical);
    }
    true
}

/// `dma_sync` by physical address, inside the memory `sync_through`
/// named: what a virtio queue calls (`Queue::sync_with`). Outside it,
/// nothing.
pub fn sync_physical(physical: u64, length: u32, to_device: bool) {
    let memory = SYNC_MEMORY.load(Ordering::Acquire);
    let start = SYNC_PHYSICAL.load(Ordering::Relaxed);
    let Some(offset) = physical.checked_sub(start) else { return };
    if memory == 0 || offset + u64::from(length) > SYNC_SIZE.load(Ordering::Relaxed) {
        return;
    }
    if dma_sync(memory, offset, u64::from(length), to_device).is_ok() {
        SYNCS.fetch_add(1, Ordering::Relaxed);
    }
}

/// The device's permission to do DMA (K77): bus mastering is on while
/// this handle, or a copy, is open - closing the last, as a driver's
/// end does, switches it off.
pub fn bus_master(handle: Handle) -> Result<Handle, Error> {
    device(handle, op::BUS_MASTER, 0, 0)
}

/// A PCI driver's start: the first of `kinds` of interrupt the device
/// has (none, if it has none of them: the driver polls), then BAR `n` -
/// in that order, since a device whose interrupt is MSI gets its whole
/// BAR, MSI-X table and all (abi::device::BAR). Fills `info` as the
/// kernel used to, and says on the log what the driver was given, under
/// its `name`. The registers' handle, and the interrupt's.
pub fn claim_pci(handle: Handle, info: &mut PciDeviceInfo, n: u64, kinds: &[u64], name: &str) -> Result<(Handle, Option<Handle>), Error> {
    let mut interrupt = None;
    for &kind in kinds {
        match self::interrupt(handle, kind) {
            Ok(line) => {
                info.msix = kind == op::MSIX;
                info.msi = kind == op::MSI;
                interrupt = Some(line);
                break;
            }
            Err(Error::NotFound) => continue,
            Err(error) => return Err(error),
        }
    }
    let (registers, bar) = self::bar(handle, n)?;
    // DMA, for as long as this driver runs: the handle is never closed,
    // so it closes when the driver ends, and the kernel switches its
    // device's bus mastering off then (K77).
    self::bus_master(handle)?;
    if bar.io {
        info.io_base = bar.base as u16;
        info.io_size = bar.size as u16;
    } else {
        info.registers = bar.base;
        info.registers_size = bar.size;
    }
    let what = if bar.io { "ports" } else { "registers" };
    println!(
        "[{name}] {:02x}:{:02x}.{} {:04x}:{:04x}: {what} {:#x}+{:#x} (BAR {n}), {} KiB DMA at {:#x}, {}",
        info.bus,
        info.device,
        info.function,
        info.vendor_id,
        info.device_id,
        bar.base,
        bar.size,
        info.dma_size / 1024,
        info.dma_physical,
        match (info.msix, info.msi, interrupt.is_some()) {
            (true, ..) => "MSI-X",
            (_, true, _) => "MSI",
            // WIRED (K14): its pin, where init told the kernel it arrives.
            (.., true) => "its pin, wired",
            _ => "no interrupt (polled)",
        }
    );
    Ok((registers, interrupt))
}

/// The same for a place in memory: its registers, and the interrupt
/// the device tree names, if it names one.
pub fn claim_mmio(handle: Handle, info: &MmioDeviceInfo, name: &str) -> Result<(Handle, Option<Handle>), Error> {
    let interrupt = match info.interrupt {
        true => match self::interrupt(handle, op::WIRED) {
            Ok(line) => Some(line),
            Err(Error::NotFound) => None,
            Err(error) => return Err(error),
        },
        false => None,
    };
    let (registers, _) = self::bar(handle, 0)?;
    // Held for as long as this driver runs, as `claim_pci`'s is: when it
    // ends, whatever the way - a crash, a kill, init's watchdog - its
    // last handle closes and the kernel resets the device
    // (virtio-reset-1), so that no queue of a driver that is gone stays
    // running in memory. Before the device is touched: a new driver's
    // claim waits for an old driver's reset, never the other way round.
    // A kernel older than that gives one too, and does nothing with it.
    self::bus_master(handle)?;
    println!(
        "[{name}] {:#x} virtio kind {}: registers in the page at {:#x}, {} KiB DMA at {:#x}, {}",
        info.registers,
        info.device,
        info.registers & !(crate::page_size() - 1),
        info.dma_size / 1024,
        info.dma_physical,
        if interrupt.is_some() { "an interrupt" } else { "no interrupt (polled)" }
    );
    Ok((registers, interrupt))
}

/// abi::device::CHANNEL_START (s390x, k172-3): one channel command on a
/// subchannel's handle, its data `count` bytes at `offset` in `memory`
/// (with SLI if `sli`).
pub fn channel_start(handle: Handle, memory: Handle, command: u8, sli: bool, count: u16, offset: u32) -> Result<(), Error> {
    let flags = if sli { op::CHANNEL_SLI } else { 0 };
    device(handle, op::CHANNEL_START, memory, op::channel_start(command, flags, count, offset)).map(|_| ())
}

/// abi::device::CHANNEL_STATUS: the last command's end, once it has
/// ended (NotFound before).
pub fn channel_status(handle: Handle) -> Result<u64, Error> {
    device(handle, op::CHANNEL_STATUS, 0, 0)
}

/// abi::device::CHANNEL_NOTIFY: virtio-ccw's "queue `queue` has new
/// buffers".
pub fn channel_notify(handle: Handle, queue: u16) -> Result<u64, Error> {
    device(handle, op::CHANNEL_NOTIFY, u64::from(queue), 0)
}

/// A subchannel's device, as a driver runs commands on it (s390x,
/// k172-3): its handle, its interrupt (else polled), and the DMA memory
/// the commands' data goes through - `scratch`, `virtio::ccw::DATA_MAX`
/// bytes at that offset, mapped here at `mapped`.
pub struct Subchannel {
    pub handle: Handle,
    pub interrupt: Option<Handle>,
    pub memory: Handle,
    pub mapped: *mut u8,
    pub scratch: u32,
}

/// How long a command may take, in ticks: QEMU answers at once.
const CHANNEL_LATE: u64 = 3 * abi::TICKS_PER_SECOND;

impl Subchannel {
    /// Runs `command` with `data` (at most `virtio::ccw::DATA_MAX`
    /// bytes): copied to the scratch area, started, waited for, copied
    /// back.
    pub fn run(&mut self, command: u8, data: &mut [u8]) -> Result<(), &'static str> {
        if data.len() > virtio::ccw::DATA_MAX {
            return Err("a command's data larger than the scratch area");
        }
        // SAFETY: the scratch area is DATA_MAX bytes inside the mapped
        // DMA memory (the driver's layout), not the device's until the
        // command starts.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), self.mapped.add(self.scratch as usize), data.len()) };
        let deadline = crate::ticks() + CHANNEL_LATE;
        loop {
            match channel_start(self.handle, self.memory, command, true, data.len() as u16, self.scratch) {
                Ok(()) => break,
                // The kernel's reset of the device, or a status not yet
                // taken: a moment.
                Err(Error::QueueFull) if crate::ticks() < deadline => crate::yield_now(),
                Err(_) => return Err("the kernel refused the channel command"),
            }
        }
        let status = loop {
            match channel_status(self.handle) {
                Ok(status) => break status,
                Err(Error::NotFound) if crate::ticks() < deadline => match self.interrupt {
                    Some(line) => {
                        if let Ok(Some(_)) = crate::object_wait_until(&[line], deadline) {
                            let _ = crate::interrupt_wait(line);
                        }
                    }
                    None => crate::yield_now(),
                },
                Err(_) => return Err("the channel command never ended"),
            }
        };
        if !op::channel_ok(status) {
            return Err("the device refused the channel command");
        }
        // SAFETY: as above; the device is done with it.
        unsafe { core::ptr::copy_nonoverlapping(self.mapped.add(self.scratch as usize), data.as_mut_ptr(), data.len()) };
        Ok(())
    }
}

impl virtio::ccw::Channel for &mut Subchannel {
    fn run(&mut self, command: u8, data: &mut [u8]) -> Result<(), &'static str> {
        Subchannel::run(self, command, data)
    }
}

/// The same as `claim_mmio` for a subchannel (an MmioDeviceInfo of
/// version VERSION_CHANNEL): its line, and the bus-master hold - so that
/// the kernel resets the device when this driver ends. No registers.
pub fn claim_channel(handle: Handle, info: &MmioDeviceInfo, name: &str) -> Result<Option<Handle>, Error> {
    let interrupt = match self::interrupt(handle, op::WIRED) {
        Ok(line) => Some(line),
        Err(Error::NotFound) => None,
        Err(error) => return Err(error),
    };
    self::bus_master(handle)?;
    println!(
        "[{name}] subchannel {:#x} (device 0.0.{:04x}) virtio kind {}: {} KiB DMA at {:#x}, {}",
        info.registers,
        info.registers_size,
        info.device,
        info.dma_size / 1024,
        info.dma_physical,
        if interrupt.is_some() { "its I/O interruptions" } else { "polled" }
    );
    Ok(interrupt)
}

/// abi::device::CONSOLE_READ (s390x, k172-3): bytes typed at the SCLP's
/// console, as many as `out` holds (at most 256) and have come. How many.
pub fn console_read(handle: Handle, out: &mut [u8]) -> Result<usize, Error> {
    let room = out.len().min(256);
    device(handle, op::CONSOLE_READ, room as u64, out.as_mut_ptr() as u64).map(|n| n as usize)
}
