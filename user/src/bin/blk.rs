//! blk - the virtio block driver: a disk, from ring 3.
//!
//! The same driver for a disk on a PCI bus, reached through I/O ports
//! (the PC), and for one at a fixed place in memory (virtio-mmio: the
//! AArch64 `virt` machine). Which it has been given, it learns from the
//! description that arrives first: the two are of different lengths.
//! Only setting the device up, telling it of a new request and
//! answering its interrupt differ - `Transport` below; the queue, the
//! requests and the service are the same code. On s390x (k172-3) the
//! disk is on a channel (virtio-ccw): set up with channel commands
//! through its device handle, notified through it, its interruptions
//! said by indicators in the DMA memory - `start_on_channel`.
//!
//! Startup handles, from whoever starts it (init; on AArch64, so far,
//! the kernel's self-test):
//!   1  the device's registers: I/O ports (its BAR 0), or the memory
//!      they are in
//!   2  its DMA memory: physically contiguous, its address known
//!   3  the device channel: the PciDeviceInfo or MmioDeviceInfo
//!      comes first
//!   4  the request channel (abi::block): reads and writes - for the
//!      file service, which owns what is on the disk
//!   5  a second request channel: reads only - for anyone who may look
//!      at the disk but not change it (the shell)
//!   6  the device's interrupt, if it has one - else polled
//!
//! Two channels, two levels of authority: which one a client was given
//! decides what it may do. The kernel knows nothing of it - handle
//! rights say who may send on a channel, and this service decides what
//! a message on each one is allowed to mean.
//!
//! The DMA memory holds everything the device reads or writes:
//!
//!   0x0000  the virtqueue: descriptors, available ring, used ring
//!   0x8000  a slot's request header (16 bytes), then its status byte:
//!           32 bytes a slot
//!   0x9000  the slots' data: up to SECTORS_MAX sectors (128 KiB) each
//!
//! Several requests in flight at once (K10): each in a slot of its own -
//! three buffers, header, data, status, chained in the queue - and the
//! device finishes them in whatever order it likes; the interrupt says
//! some have, the used ring says which. As many slots as the DMA memory
//! holds data for, at most `block_service::DEPTH_MAX`: 8, with the 265
//! pages the device table gives (`devices`). A FLUSH waits until none is
//! in flight (`block_service::serve_queued`).
//!
//! The requests themselves - checking them, the clients' memory, the
//! two channels - are `taaj::block_service`'s, shared with the AHCI
//! driver: this program is only the virtio half.
//!
//! On a restart init gives the new driver the same memory and ports; it
//! resets the device, which forgets the old queue, and starts over.

#![no_std]
#![no_main]

use abi::{block, MmioDeviceInfo, PciDeviceInfo};
use taaj::block_service::{self, Queued, DEPTH_MAX};
use taaj::port::{in16, in32, out16, out32, out8};
use taaj::{println, Handle};
use virtio::modern::{self, Given, Mapped, Registers, Structures, Wanted};
use virtio::{legacy, mmio, Buffer, Layout, Queue};

taaj::program!(main);

const QUEUE_AREA: usize = 0x8000;
const HEADER: usize = 0x8000;
const STATUS: usize = 0x8000 + virtio::block::HEADER_SIZE;
/// A slot's header and status, from HEADER on.
const SLOT_HEADER: usize = 32;
const DATA: usize = 0x9000;
const DATA_MAX: usize = block::SECTORS_MAX as usize * block::SECTOR;
/// The least DMA memory: one slot.
const DMA_NEEDED: u64 = (DATA + DATA_MAX) as u64;
/// Descriptors one request takes: header, data, status.
const PER_REQUEST: u16 = 3;

/// How the device's registers are reached.
#[derive(Clone, Copy)]
enum Transport {
    /// I/O ports, from this one on: a legacy virtio device on a PCI bus.
    /// (On AArch64 ports are memory, mapped by `ioports_enable`, K207.)
    Ports(u16),
    /// Memory: where the registers are mapped here. Each is 32 bits, at
    /// a multiple of four (`virtio::mmio`) - a legacy place's or a
    /// modern one's: they notify and take interrupts the same way.
    Memory(*mut u32),
    /// A modern device on a PCI bus (K81): its queue's notify register,
    /// in the mapped BAR. Its interrupts are MSI-X messages, its pin
    /// (K14, blk-pin-1) - then `isr` is its interrupt status byte, where
    /// its capability says, read to let the pin down - or none. `status`:
    /// its device status byte, in the common structure (virtio-zero-1).
    Notify { notify: *mut u16, isr: Option<*mut u8>, status: *mut u8 },
    /// A virtio-ccw device (s390x, k172-3): no registers. Notified
    /// through its handle (CHANNEL_NOTIFY); its interruptions come with
    /// queue 0's bit set in `indicators`, a doubleword in the DMA memory.
    Channel { device: Handle, indicators: *mut u64 },
}

impl Transport {
    /// A memory-mapped register, read.
    ///
    /// # Safety
    /// `registers` must be a mapping of a virtio-mmio device's
    /// registers and `offset` one of them.
    unsafe fn read(registers: *mut u32, offset: u32) -> u32 {
        // SAFETY: the caller's promise. Volatile: a read is a question
        // put to the device, never to be skipped or repeated. Little-
        // endian, as every virtio-mmio register is (K163).
        u32::from_le(unsafe { registers.byte_add(offset as usize).read_volatile() })
    }

    /// # Safety
    /// As for `read`.
    unsafe fn write(registers: *mut u32, offset: u32, value: u32) {
        // SAFETY: as for `read`.
        unsafe { registers.byte_add(offset as usize).write_volatile(value.to_le()) }
    }

    /// "Queue 0 has a new request."
    fn notify(self) {
        match self {
            // SAFETY: the device's notify register.
            Transport::Ports(ports) => unsafe { out16(ports + legacy::QUEUE_NOTIFY, 0) },
            // SAFETY: the same register, in memory.
            Transport::Memory(registers) => unsafe { Transport::write(registers, mmio::QUEUE_NOTIFY, 0) },
            // SAFETY: the queue's notify register, inside the notify
            // area (checked in `start_modern`). A modern device is told
            // which queue by the value: 0.
            Transport::Notify { notify, .. } => unsafe { notify.write_volatile(0u16.to_le()) },
            Transport::Channel { device, .. } => {
                let _ = taaj::device::channel_notify(device, 0);
            }
        }
    }

    /// The device's status byte (virtio-zero-1): read only when a
    /// request is late, to see whether the device has given up on it
    /// (`Disk::give_up_if_dead`).
    fn status(self) -> u8 {
        match self {
            // SAFETY: the device's status port, inside the ports given.
            Transport::Ports(ports) => unsafe { taaj::port::in8(ports + legacy::STATUS) },
            // SAFETY: the status register, in the mapped registers.
            Transport::Memory(registers) => unsafe { Transport::read(registers, mmio::STATUS) as u8 },
            // SAFETY: the status byte inside the common structure,
            // inside the BAR (checked in `start_modern`). Volatile: a
            // question put to the device.
            Transport::Notify { status, .. } => unsafe { status.read_volatile() },
            // No status to read before virtio-ccw's revision 2: a device
            // that gives up is seen by its requests not coming back.
            Transport::Channel { .. } => legacy::ACKNOWLEDGE | legacy::DRIVER | modern::FEATURES_OK | legacy::DRIVER_OK,
        }
    }

    /// Resets the device: it forgets its queue, and reads and writes
    /// memory no more (virtio-zero-1: before a driver that gives up on it
    /// ends - the next one resets it again, and starts over).
    fn reset(self) {
        match self {
            // SAFETY: as for `status`.
            Transport::Ports(ports) => unsafe { out8(ports + legacy::STATUS, 0) },
            // SAFETY: as for `status`.
            Transport::Memory(registers) => unsafe { Transport::write(registers, mmio::STATUS, 0) },
            // SAFETY: as for `status`.
            Transport::Notify { status, .. } => unsafe { status.write_volatile(0) },
            // The kernel resets it (VDEV_RESET) when this driver's
            // bus-master handle closes, at its end (k172-3).
            Transport::Channel { .. } => {}
        }
    }

    /// After an interrupt: tells the device it was seen.
    ///
    /// With MSI-X (the PC) an interrupt is a message, sent once, and
    /// there is nothing to answer. A memory-mapped device raises a line
    /// and holds it up until told which of its reasons were seen. The
    /// order matters to the caller: this first, and only then a look
    /// at the queue - a request that finishes after the look raises
    /// the line again, one that finished before is found by the look.
    /// The other way round, one could finish between the two and never
    /// be noticed.
    fn interrupt_seen(self) {
        match self {
            // A legacy device's pin (K14: WIRED, when it has no MSI-X)
            // stays up until ISR is read; reading it lets the pin down.
            // With MSI-X it reads 0 and changes nothing.
            Transport::Ports(ports) => {
                // SAFETY: the device's ISR port, inside the ports given.
                let _ = unsafe { taaj::port::in8(ports + legacy::ISR) };
            }
            // A modern one's pin the same way, through its ISR structure
            // (mapped only when on its pin); on MSI-X, nothing.
            Transport::Notify { isr, .. } => {
                if let Some(isr) = isr {
                    // SAFETY: the ISR byte inside the BAR (`start_modern`
                    // checked it with `isr_at`). Volatile: the read is
                    // what clears it and lets the pin down.
                    let _ = unsafe { isr.read_volatile() };
                }
            }
            // SAFETY: the two interrupt registers.
            Transport::Memory(registers) => unsafe {
                let why = Transport::read(registers, mmio::INTERRUPT_STATUS);
                Transport::write(registers, mmio::INTERRUPT_ACK, why);
            },
            // The indicators cleared: the device sets queue 0's bit again
            // before its next interruption.
            // SAFETY: an aligned doubleword in the DMA memory, which the
            // device sets atomically (compare and swap, virtio-ccw.c).
            Transport::Channel { indicators, .. } => unsafe {
                (*indicators.cast::<core::sync::atomic::AtomicU64>()).swap(0, core::sync::atomic::Ordering::AcqRel);
            },
        }
    }
}

struct Disk {
    transport: Transport,
    queue: Queue,
    /// Where the DMA memory is mapped here, and where it is for the device.
    memory: *mut u8,
    physical: u64,
    interrupt: Option<Handle>,
    sectors: u64,
    read_only: bool,
    /// Whether the disk has a write cache (FEATURE_FLUSH, accepted):
    /// writes are answered before they are on the medium, and `flush`
    /// puts them there. Without it, every write is.
    cache: bool,
    /// Whether it takes DISCARD (J117, FEATURE_DISCARD accepted): its
    /// granularity and most sectors a request.
    discard: Option<(u32, u32)>,
    /// Whether it speaks the modern interface (K81): said on the log.
    modern: bool,
    /// Whether its DMA goes through the IOMMU (ACCESS_PLATFORM accepted,
    /// K221): only then may it be given a client's memory mapped for it.
    translated: bool,
    /// Slots (K10): how many, and the queue id each one's request has
    /// while it is in flight.
    depth: usize,
    heads: [Option<u16>; DEPTH_MAX],
    /// When each slot's request was given to the device, in ticks
    /// (virtio-zero-1: how late it is, `give_up_if_dead`).
    started: [u64; DEPTH_MAX],
    /// The device's handle, for clients' memory to be mapped for it
    /// (K80); None if its DMA does not see the caches - its transfers
    /// are then copied through the slots, which are synced.
    direct: Option<Handle>,
}

impl Disk {
    /// Sets the device up, following the legacy sequence: reset, say
    /// hello, agree on features, give it the queue, say ready.
    fn start(info: &PciDeviceInfo, memory: *mut u8, interrupt: Option<Handle>) -> Result<Disk, &'static str> {
        let ports = info.io_base;
        let register = |offset: u16| ports + offset;
        // SAFETY: (each port access below) the device's own registers,
        // enabled for this process, used as the virtio spec says.
        unsafe {
            out8(register(legacy::STATUS), 0); // reset: forget any old queue
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE);
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE | legacy::DRIVER);

            // Features: read-only must be noticed; a write cache is
            // taken if offered (see `flush`).
            // EVENT_IDX (doorbell-1, K281): a doorbell only when the
            // device asks for one - each saved is an exit saved.
            let offered = in32(register(legacy::HOST_FEATURES));
            out32(register(legacy::GUEST_FEATURES), offered & (virtio::block::FEATURE_FLUSH | virtio::block::FEATURE_DISCARD | virtio::ring::FEATURE_EVENT_IDX));

            out16(register(legacy::QUEUE_SELECT), 0);
            if info.msix {
                // Queue interrupts on MSI-X message 0; none for config
                // changes. The device answers NO_VECTOR if it cannot.
                out16(register(legacy::MSIX_CONFIG_VECTOR), legacy::NO_VECTOR);
                out16(register(legacy::MSIX_QUEUE_VECTOR), 0);
                if in16(register(legacy::MSIX_QUEUE_VECTOR)) != 0 {
                    out8(register(legacy::STATUS), legacy::FAILED);
                    return Err("the device refused the MSI-X vector");
                }
            }
            let size = in16(register(legacy::QUEUE_SIZE));
            let layout = Layout::legacy(size);
            if size == 0 || layout.total > QUEUE_AREA {
                out8(register(legacy::STATUS), legacy::FAILED);
                return Err("no queue, or one too big for the DMA memory");
            }
            // SAFETY: the start of the DMA memory, page-aligned, used for
            // nothing else; QUEUE_AREA bytes, more than layout.total.
            let mut queue = Queue::new(memory, layout);
            if offered & virtio::ring::FEATURE_EVENT_IDX != 0 {
                queue.use_event_idx();
            }
            out32(register(legacy::QUEUE_PFN), (info.dma_physical / 4096) as u32); // legacy PCI: always 4 KiB units
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE | legacy::DRIVER | legacy::DRIVER_OK);

            // The device's configuration: first, its size in sectors.
            let config = register(legacy::device_config(info.msix));
            let sectors = u64::from(in32(config)) | u64::from(in32(config + 4)) << 32;
            let word = |n: u16| in32(config + virtio::block::DISCARD_CONFIG as u16 + 4 * n);
            let discard = (offered & virtio::block::FEATURE_DISCARD != 0).then(|| virtio::block::discard_limits(word(0), word(1), word(2))).flatten();
            Ok(Disk {
                transport: Transport::Ports(ports),
                queue,
                memory,
                physical: info.dma_physical,
                interrupt,
                sectors,
                read_only: offered & virtio::block::FEATURE_READ_ONLY != 0,
                cache: offered & virtio::block::FEATURE_FLUSH != 0,
                translated: false,
                discard,
                modern: false,
                depth: 1,
                heads: [None; DEPTH_MAX],
                started: [0; DEPTH_MAX],
                direct: None,
            })
        }
    }

    /// The same sequence for a device whose registers are in memory, at
    /// `registers`. Three things differ from the PCI one:
    ///
    ///   - the driver says how big a page is (the queue's address is
    ///     given in pages) and how the used ring is aligned;
    ///   - the driver chooses the queue's size, up to the device's
    ///     limit - so it takes the largest its memory holds;
    ///   - there is no choosing of interrupts: the device has one line.
    ///
    /// # Safety
    /// `registers` must be a mapping of the device's registers, and
    /// `memory` one of the DMA memory `info` describes.
    unsafe fn start_mapped(
        info: &MmioDeviceInfo,
        registers: *mut u32,
        memory: *mut u8,
        interrupt: Option<Handle>,
    ) -> Result<Disk, &'static str> {
        // SAFETY: (each register access below) the caller's promise.
        unsafe {
            let read = |offset| Transport::read(registers, offset);
            let write = |offset, value| Transport::write(registers, offset, value);
            let status = |bits: u8| write(mmio::STATUS, u32::from(bits));

            // The kernel looked already, but this process trusts what
            // it reads, not what it was told.
            if read(mmio::MAGIC) != mmio::MAGIC_VALUE || read(mmio::DEVICE_ID) != mmio::DEVICE_BLOCK {
                return Err("these are not a virtio block device's registers");
            }
            match read(mmio::VERSION) {
                1 => {}
                // The modern interface (K81): the same registers for the
                // most part, the queue given its parts' addresses.
                2 => {
                    // SAFETY: as in `start_modern`: not yet the device's.
                    memory.write_bytes(0, QUEUE_AREA);
                    let wanted = u64::from(virtio::block::FEATURE_FLUSH | virtio::block::FEATURE_READ_ONLY | virtio::block::FEATURE_DISCARD | virtio::ring::FEATURE_EVENT_IDX) | virtio::modern::FEATURE_ACCESS_PLATFORM;
                    let queue = Wanted { index: 0, physical: info.dma_physical, room: QUEUE_AREA, vector: None };
                    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
                    let place = Mapped::new(registers.cast(), info.registers_size);
                    let accepted = modern::start(&mut modern::Mmio(place), wanted, &[queue], &mut given)?;
                    let sectors = u64::from(read(mmio::CONFIG)) | u64::from(read(mmio::CONFIG + 4)) << 32;
                    let word = |n: u32| read(mmio::CONFIG + virtio::block::DISCARD_CONFIG + 4 * n);
                    let discard = (accepted & u64::from(virtio::block::FEATURE_DISCARD) != 0).then(|| virtio::block::discard_limits(word(0), word(1), word(2))).flatten();
                    let mut queue = Queue::modern(memory, given[0].layout);
                    if accepted & u64::from(virtio::ring::FEATURE_EVENT_IDX) != 0 {
                        queue.use_event_idx();
                    }
                    return Ok(Disk {
                        transport: Transport::Memory(registers),
                        queue,
                        memory,
                        physical: info.dma_physical,
                        interrupt,
                        sectors,
                        read_only: accepted & u64::from(virtio::block::FEATURE_READ_ONLY) != 0,
                        cache: accepted & u64::from(virtio::block::FEATURE_FLUSH) != 0,
                        translated: accepted & virtio::modern::FEATURE_ACCESS_PLATFORM != 0,
                        discard,
                        modern: true,
                        depth: 1,
                        heads: [None; DEPTH_MAX],
                        started: [0; DEPTH_MAX],
                        direct: None,
                    });
                }
                _ => return Err("a version of the register interface not known here"),
            }
            status(0); // reset: forget any old queue, let go of the interrupt
            status(legacy::ACKNOWLEDGE);
            status(legacy::ACKNOWLEDGE | legacy::DRIVER);

            write(mmio::HOST_FEATURES_SELECT, 0);
            let offered = read(mmio::HOST_FEATURES);
            write(mmio::GUEST_FEATURES_SELECT, 0);
            write(mmio::GUEST_FEATURES, offered & (virtio::block::FEATURE_FLUSH | virtio::block::FEATURE_DISCARD | virtio::ring::FEATURE_EVENT_IDX));

            write(mmio::GUEST_PAGE_SIZE, taaj::page_size() as u32);
            write(mmio::QUEUE_SELECT, 0);
            let Some(size) = mmio::queue_size(read(mmio::QUEUE_SIZE_MAX), QUEUE_AREA) else {
                status(legacy::FAILED);
                return Err("no queue, or none that fits the DMA memory");
            };
            let layout = Layout::legacy(size);
            // SAFETY: as in `start` - the start of the DMA memory.
            let mut queue = Queue::new(memory, layout);
            if offered & virtio::ring::FEATURE_EVENT_IDX != 0 {
                queue.use_event_idx();
            }
            write(mmio::QUEUE_SIZE, u32::from(size));
            write(mmio::QUEUE_ALIGN, 4096);
            write(mmio::QUEUE_PFN, (info.dma_physical / taaj::page_size()) as u32);
            status(legacy::ACKNOWLEDGE | legacy::DRIVER | legacy::DRIVER_OK);

            let sectors = u64::from(read(mmio::CONFIG)) | u64::from(read(mmio::CONFIG + 4)) << 32;
            let word = |n: u32| read(mmio::CONFIG + virtio::block::DISCARD_CONFIG + 4 * n);
            let discard = (offered & virtio::block::FEATURE_DISCARD != 0).then(|| virtio::block::discard_limits(word(0), word(1), word(2))).flatten();
            Ok(Disk {
                transport: Transport::Memory(registers),
                queue,
                memory,
                physical: info.dma_physical,
                interrupt,
                sectors,
                read_only: offered & virtio::block::FEATURE_READ_ONLY != 0,
                cache: offered & virtio::block::FEATURE_FLUSH != 0,
                translated: false,
                discard,
                modern: false,
                depth: 1,
                heads: [None; DEPTH_MAX],
                started: [0; DEPTH_MAX],
                direct: None,
            })
        }
    }


    /// A modern device on a PCI bus (K81): its structures (found in its
    /// capability list) all in one BAR, mapped at `bar` (`bar_size`
    /// bytes). The sequence is virtio 1.x's (`virtio::modern::start`);
    /// the queue is told its three parts' addresses, and is notified at
    /// its own offset in the notify area.
    ///
    /// # Safety
    /// `bar` must be a mapping of the BAR, `bar_size` bytes, and `memory`
    /// one of the DMA memory `info` describes.
    unsafe fn start_modern(
        info: &PciDeviceInfo,
        structures: &Structures,
        bar: *mut u8,
        bar_size: u64,
        memory: *mut u8,
        mut interrupt: Option<Handle>,
    ) -> Result<Disk, &'static str> {
        // On its pin (no MSI-X), the ISR must be read to let it down: as
        // its own capability says (`isr_at`: the BAR mapped, the offset
        // inside it) - never a layout assumed. If it cannot be read the
        // pin would stay up: let it go, and poll.
        let mut isr = None;
        if interrupt.is_some() && !info.msix {
            match structures.isr_at(structures.common.bar, bar_size) {
                // SAFETY: inside the mapping (`isr_at` checked).
                Ok(offset) => isr = Some(unsafe { bar.add(offset as usize) }),
                Err(why) => {
                    println!("[blk] not on its pin: {why} - polled");
                    if let Some(line) = interrupt.take() {
                        let _ = taaj::close(line);
                    }
                }
            }
        }
        // Each structure, if it is inside the BAR.
        let region = |r: modern::Region| {
            (u64::from(r.offset) + u64::from(r.length) <= bar_size && r.offset.is_multiple_of(8)).then(|| {
                // SAFETY: inside the mapping (just checked), aligned.
                unsafe { Mapped::new(bar.add(r.offset as usize), r.length) }
            })
        };
        let (Some(common), Some(mut config)) = (region(structures.common), structures.device.and_then(region)) else {
            return Err("its structures are not inside its BAR");
        };
        // The device has not been given the queue yet, but may have had
        // one from a driver before this one (the DMA memory is kept):
        // zeroed, so that it never sees an old ring.
        // SAFETY: the DMA memory, mapped here, QUEUE_AREA bytes and more.
        unsafe { memory.write_bytes(0, QUEUE_AREA) };
        let wanted = u64::from(virtio::block::FEATURE_FLUSH | virtio::block::FEATURE_READ_ONLY | virtio::block::FEATURE_DISCARD | virtio::ring::FEATURE_EVENT_IDX) | virtio::modern::FEATURE_ACCESS_PLATFORM;
        let queue = Wanted { index: 0, physical: info.dma_physical, room: QUEUE_AREA, vector: interrupt.filter(|_| info.msix).map(|_| 0) };
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
        let accepted = modern::start(&mut modern::Pci(common), wanted, &[queue], &mut given)?;
        // Where queue 0 is notified: inside the notify area, or not at all.
        let notify = u64::from(given[0].notify_off) * u64::from(structures.notify_multiplier);
        if notify + 2 > u64::from(structures.notify.length) || u64::from(structures.notify.offset) + notify + 2 > bar_size {
            return Err("its queue's notify register is outside the notify area");
        }
        // SAFETY: inside the BAR (just checked), and 2-aligned: the
        // multiplier and offsets the spec allows are even.
        let notify = unsafe { bar.add((u64::from(structures.notify.offset) + notify) as usize).cast::<u16>() };
        // Its status byte, for `give_up_if_dead`: in the common
        // structure (its length checked here), which `region` found
        // inside the BAR.
        if structures.common.length <= modern::common::DEVICE_STATUS {
            return Err("its common structure has no status byte");
        }
        // SAFETY: inside the common structure, inside the BAR (checked).
        let status = unsafe { bar.add((structures.common.offset + modern::common::DEVICE_STATUS) as usize) };
        // SAFETY: as in `start` - the start of the DMA memory; the device
        // sees the same rings, zeroed, at the addresses it was given.
        let mut queue = unsafe { Queue::modern(memory, given[0].layout) };
        if accepted & u64::from(virtio::ring::FEATURE_EVENT_IDX) != 0 {
            queue.use_event_idx();
        }
        let sectors = u64::from(config.read32(0)) | u64::from(config.read32(4)) << 32;
        let base = virtio::block::DISCARD_CONFIG;
        let discard = (accepted & u64::from(virtio::block::FEATURE_DISCARD) != 0)
            .then(|| virtio::block::discard_limits(config.read32(base), config.read32(base + 4), config.read32(base + 8)))
            .flatten();
        Ok(Disk {
            transport: Transport::Notify { notify, isr, status },
            queue,
            memory,
            physical: info.dma_physical,
            interrupt,
            sectors,
            read_only: accepted & u64::from(virtio::block::FEATURE_READ_ONLY) != 0,
            cache: accepted & u64::from(virtio::block::FEATURE_FLUSH) != 0,
            translated: accepted & virtio::modern::FEATURE_ACCESS_PLATFORM != 0,
            discard,
            modern: true,
            depth: 1,
            heads: [None; DEPTH_MAX],
            started: [0; DEPTH_MAX],
            direct: None,
        })
    }
}

impl Disk {
    /// `count` sectors (1 to SECTORS_MAX, checked by the service), in or
    /// out of `data` (the device's address: the slot's buffer, or a
    /// client's memory mapped for it - K80), as one request to the
    /// device: started, and finished later (`finished`).
    fn start_on(&mut self, slot: usize, write: bool, sector: u64, count: u32, data: u64) -> u8 {
        if slot >= self.depth || self.heads[slot].is_some() {
            return block::IO_ERROR; // cannot be: the service keeps the slots
        }
        let kind = if write { virtio::block::WRITE } else { virtio::block::READ };
        let header = virtio::block::header(kind, sector, self.modern);
        let place = HEADER + slot * SLOT_HEADER;
        let status = place + virtio::block::HEADER_SIZE;
        // SAFETY: inside the DMA memory, the slot's own header and status,
        // not the device's while the slot is free. Volatile: the device
        // reads them behind the compiler's back.
        unsafe {
            for (n, &byte) in header.iter().enumerate() {
                self.memory.add(place + n).write_volatile(byte);
            }
            self.memory.add(status).write_volatile(0xFF);
        }
        let at = |offset: usize| self.physical + offset as u64;
        let buffers = [
            Buffer { physical: at(place), length: virtio::block::HEADER_SIZE as u32, device_writes: false },
            Buffer { physical: data, length: count * block::SECTOR as u32, device_writes: !write },
            Buffer { physical: at(status), length: 1, device_writes: true },
        ];
        let Some(head) = self.queue.submit(&buffers) else {
            return block::IO_ERROR; // cannot be: `depth_for` left room
        };
        self.heads[slot] = Some(head);
        self.started[slot] = taaj::ticks();
        // With EVENT_IDX, only if the device asked (doorbell-1).
        if self.queue.should_notify() {
            self.transport.notify();
        }
        block::OK
    }
}

impl Queued for Disk {
    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    fn depth(&self) -> usize {
        self.depth
    }

    /// The first `length` bytes of `slot`'s data.
    fn slot_data(&mut self, slot: usize, length: usize) -> &mut [u8] {
        let slot = slot.min(self.depth - 1);
        // SAFETY: inside the DMA memory - `depth` slots of DATA_MAX were
        // checked to fit (`depth_for`), and length is at most DATA_MAX -
        // and not in the device's hands: the service asks only for a
        // slot with nothing in flight.
        unsafe { core::slice::from_raw_parts_mut(self.memory.add(DATA + slot * DATA_MAX), length.min(DATA_MAX)) }
    }

    /// `slot`'s data in or out: `start_on` its buffer.
    fn start(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> u8 {
        let data = self.physical + (DATA + slot * DATA_MAX) as u64;
        self.start_on(slot, write, sector, count, data)
    }

    fn direct(&self) -> Option<Handle> {
        self.direct
    }

    /// K80: the request's data descriptor at the client's memory.
    fn start_at(&mut self, slot: usize, write: bool, sector: u64, count: u32, at: u64) -> Option<u8> {
        Some(self.start_on(slot, write, sector, count, at))
    }

    /// A request the device has given back: its slot, and how it went.
    fn finished(&mut self) -> Option<(usize, u8)> {
        let Some((head, _)) = self.queue.take_used() else {
            taaj::device::check_queue("blk", "request", &self.queue);
            // Nothing back: is the oldest request in flight merely slow,
            // or will it never come (virtio-zero-1)? The service looks
            // here at least once a second while any is in flight.
            let oldest = self.heads.iter().zip(&self.started).filter(|(head, _)| head.is_some()).map(|(_, &at)| at).min();
            self.give_up_if_dead(oldest);
            return None;
        };
        let Some(slot) = self.heads.iter().position(|&h| h == Some(head)) else {
            // Not one of the slots': the device gave back what it was
            // never given. Said, and passed over.
            println!("[blk] the device returned a request it was not given ({head})");
            return self.finished();
        };
        self.heads[slot] = None;
        // SAFETY: the slot's status byte, written by the device, which is
        // done with it.
        let status = unsafe { self.memory.add(HEADER + slot * SLOT_HEADER + virtio::block::HEADER_SIZE).read_volatile() };
        Some((slot, if status == virtio::block::OK { block::OK } else { block::IO_ERROR }))
    }

    fn interrupt(&self) -> Option<Handle> {
        self.interrupt
    }

    fn interrupt_seen(&mut self) {
        self.transport.interrupt_seen();
    }

    /// Everything written onto the medium: a FLUSH request, if the disk
    /// has a cache to empty; if not, there is nothing to do. Nothing else
    /// is in flight (the service's promise).
    fn flush(&mut self) -> u8 {
        if !self.cache {
            return block::OK;
        }
        self.request(virtio::block::FLUSH, 0, None)
    }

    fn discard_limits(&self) -> Option<(u32, u32)> {
        self.discard
    }

    /// A DISCARD request of one segment, in slot 0's data (nothing is in
    /// flight: the service's promise).
    fn discard(&mut self, first: u64, count: u32) -> u8 {
        let segment = virtio::block::discard_segment(first, count, self.modern);
        // SAFETY: slot 0's data, in the DMA memory, not the device's
        // while nothing is in flight. Volatile: the device reads it.
        unsafe {
            for (n, &byte) in segment.iter().enumerate() {
                self.memory.add(DATA + n).write_volatile(byte);
            }
        }
        let data = Buffer { physical: self.physical + DATA as u64, length: segment.len() as u32, device_writes: false };
        self.request(virtio::block::DISCARD, 0, Some(data))
    }
}

/// How many slots: as many as the DMA memory has data for, and the queue
/// descriptors, at most DEPTH_MAX - at least one (`DMA_NEEDED` is
/// checked before a device is started).
/// Whether EVENT_IDX was agreed (doorbell-1, K281), on a line of its
/// own (the start line above is matched whole by the tests): with it, a
/// doorbell only when the device asks for one.
fn say_doorbells(disk: &Disk) {
    if disk.queue.event_idx() {
        println!("[blk] event index: a doorbell only when the disk asks for one (EVENT_IDX)");
    } else {
        println!("[blk] no event index offered: a doorbell after every request");
    }
}

fn depth_for(dma_size: u64, queue_size: u16) -> usize {
    let data = (dma_size.saturating_sub(DATA as u64) / DATA_MAX as u64) as usize;
    data.min(usize::from(queue_size / PER_REQUEST)).clamp(1, DEPTH_MAX)
}

/// How long a request may be with the device before it is taken to be
/// lost (virtio-zero-1): 30 s, as Linux's block layer waits by default.
/// A disk on a busy host can take seconds over a FLUSH (journal entry
/// 117: over 2 s); none takes this long and still answers.
const REQUEST_LIMIT: u64 = 30 * abi::TICKS_PER_SECOND;
/// How late a request must be before the device's status is read: a
/// read of its registers is an exit to the hypervisor, not made while
/// requests come back in time.
const LATE: u64 = abi::TICKS_PER_SECOND;

impl Disk {
    /// The device will finish nothing more if it says it needs a reset
    /// (NEEDS_RESET: it found an error in what it was given - QEMU's
    /// "zero sized buffers are not allowed" is one - and stopped its
    /// queue), or if a request has been with it for REQUEST_LIMIT.
    /// Until virtio-zero-1 this driver then waited for ever: a FLUSH
    /// hung, and with it every client of the disk (tfscrypt's mkvol
    /// boot). Now it says why, resets the device and ends: what was in
    /// flight is failed - each client's answer channel closes, "the
    /// driver stopped" - and init starts the system disk's driver
    /// afresh, which starts the device over. `oldest`: when the oldest
    /// request in flight was given to the device, if one is.
    fn give_up_if_dead(&self, oldest: Option<u64>) {
        let Some(since) = oldest else { return };
        let waited = taaj::ticks().saturating_sub(since);
        if waited < LATE {
            return;
        }
        let status = self.transport.status();
        let why = if self.modern && virtio::modern::needs_reset(status) {
            "it says it needs a reset (it found an error in what it was given, and stopped)"
        } else if waited >= REQUEST_LIMIT {
            "a request has not come back in 30 s"
        } else {
            return;
        };
        println!("[blk] the disk will finish nothing more: {why} - status {status:#04x}; the device reset, ending, to be started afresh");
        self.transport.reset();
        taaj::exit(taaj::device::DEVICE_BROKEN);
    }

    /// One request to the device, start to finish: the header, the data
    /// buffer if there is one, the status byte - in slot 0's header and
    /// status. Returns a block status. Only with nothing in flight (a
    /// FLUSH: `serve_queued` waits for that).
    fn request(&mut self, kind: u32, sector: u64, data: Option<Buffer>) -> u8 {
        let header = virtio::block::header(kind, sector, self.modern);
        // SAFETY: inside the DMA memory, which this process mapped; the
        // device is not using these bytes between requests. Volatile:
        // the device reads them behind the compiler's back.
        unsafe {
            for (n, &byte) in header.iter().enumerate() {
                self.memory.add(HEADER + n).write_volatile(byte);
            }
            self.memory.add(STATUS).write_volatile(0xFF);
        }
        let at = |offset: usize| self.physical + offset as u64;
        let header = Buffer { physical: at(HEADER), length: virtio::block::HEADER_SIZE as u32, device_writes: false };
        let status = Buffer { physical: at(STATUS), length: 1, device_writes: true };
        let submitted = match data {
            Some(data) => self.queue.submit(&[header, data, status]),
            None => self.queue.submit(&[header, status]),
        };
        if submitted.is_none() {
            return block::IO_ERROR; // cannot happen: one request at a time
        }
        if self.queue.should_notify() {
            self.transport.notify();
        }

        // Wait for it to come back. The interrupt count is what makes
        // this safe: one that fires before the wait begins is not lost.
        // Never for ever (virtio-zero-1): woken at least once a second
        // to see whether the device has given up (`give_up_if_dead`).
        let since = taaj::ticks();
        while self.queue.take_used().is_none() {
            taaj::device::check_queue("blk", "request", &self.queue);
            self.give_up_if_dead(Some(since));
            match self.interrupt {
                Some(line) => {
                    match taaj::object_wait_until(&[line], taaj::ticks() + LATE) {
                        // Pending: taken at once.
                        Ok(Some(_)) => {
                            if taaj::interrupt_wait(line).is_err() {
                                return block::IO_ERROR;
                            }
                            // Before the loop looks at the queue again.
                            self.transport.interrupt_seen();
                        }
                        Ok(None) => {}
                        Err(_) => return block::IO_ERROR,
                    }
                }
                None => taaj::yield_now(),
            }
        }
        // SAFETY: the status byte, written by the device.
        match unsafe { self.memory.add(STATUS).read_volatile() } {
            virtio::block::OK => block::OK,
            _ => block::IO_ERROR,
        }
    }
}

/// The description is a PCI device's: its registers are I/O ports.
fn start_on_pci(info: &PciDeviceInfo, ports: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Disk, i64> {
    // A PCI disk whose registers are in memory is some other kind (an
    // AHCI controller's): not this driver's.
    if info.dma_size < DMA_NEEDED || info.registers_in_memory() {
        println!("[blk] no usable device description");
        return Err(2);
    }
    if taaj::ioports_enable(ports).is_err() {
        return Err(3);
    }
    let memory = map(dma, "the DMA memory")?;
    let mut disk = Disk::start(info, memory, interrupt).map_err(|why| {
        println!("[blk] the device would not start: {why}");
        5
    })?;
    disk.depth = depth_for(info.dma_size, disk.queue.size());
    println!(
        "[blk] virtio disk at {:02x}:{:02x}.{}: {} sectors ({} KiB){}{}, queue of {}, {} at once, {}",
        info.bus,
        info.device,
        info.function,
        disk.sectors,
        disk.sectors / 2,
        if disk.read_only { ", read-only" } else { "" },
        if disk.cache { ", a write cache (flushed on commit)" } else { "" },
        disk.queue.size(),
        disk.depth,
        match (info.msix, interrupt.is_some()) { (true, _) => "MSI-X interrupts", (_, true) => "its pin's interrupts (wired)", _ => "polled" }
    );
    say_doorbells(&disk);
    Ok(disk)
}

/// A modern virtio disk on a PCI bus (K81): its structures in the BAR
/// `registers` maps (`structures` says where).
fn start_modern_on_pci(info: &PciDeviceInfo, structures: &Structures, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Disk, i64> {
    // Where the BAR begins in the mapping, and how much of it there is:
    // asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let mapped = taaj::memory_size(registers).unwrap_or(0);
    let size = info.registers_size.min(mapped.saturating_sub(offset as u64));
    if info.dma_size < DMA_NEEDED || !info.registers_in_memory() || size == 0 {
        println!("[blk] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the device's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: the BAR, `size` bytes from `offset` in the mapping; the
    // DMA memory `info` describes.
    let mut disk = unsafe { Disk::start_modern(info, structures, page.add(offset), size, memory, interrupt) }.map_err(|why| {
        println!("[blk] the device would not start: {why}");
        5
    })?;
    disk.depth = depth_for(info.dma_size, disk.queue.size());
    println!(
        "[blk] virtio disk at {:02x}:{:02x}.{}, the modern interface: {} sectors ({} KiB){}{}, queue of {}, {} at once, {}",
        info.bus,
        info.device,
        info.function,
        disk.sectors,
        disk.sectors / 2,
        if disk.read_only { ", read-only" } else { "" },
        if disk.cache { ", a write cache (flushed on commit)" } else { "" },
        disk.queue.size(),
        disk.depth,
        match (info.msix, disk.interrupt.is_some()) { (true, _) => "MSI-X interrupts", (_, true) => "its pin's interrupts (wired)", _ => "polled" }
    );
    say_doorbells(&disk);
    Ok(disk)
}

/// Where a virtio-ccw device's commands' data goes, in the DMA memory
/// (k172-3): past the slots' headers (`DEPTH_MAX` of 32 bytes), before
/// the data. And the indicators' doubleword after it.
const CHANNEL_SCRATCH: usize = 0x8C00;
const CHANNEL_INDICATORS: usize = 0x8F00;
const _: () = assert!(HEADER + DEPTH_MAX * SLOT_HEADER <= CHANNEL_SCRATCH);
const _: () = assert!(CHANNEL_SCRATCH + virtio::ccw::DATA_MAX <= CHANNEL_INDICATORS && CHANNEL_INDICATORS + 8 <= DATA);

/// The description is of a virtio-ccw device (s390x, k172-3): set up
/// with channel commands (`virtio::ccw`), at revision 1 - the modern
/// interface's queue.
fn start_on_channel(info: &MmioDeviceInfo, handle: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Disk, i64> {
    if info.dma_size < DMA_NEEDED {
        println!("[blk] no usable device description");
        return Err(2);
    }
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: the DMA memory's first pages, not yet the device's.
    unsafe {
        memory.write_bytes(0, QUEUE_AREA);
        memory.add(CHANNEL_INDICATORS).cast::<u64>().write_volatile(0);
    }
    let mut channel = taaj::device::Subchannel { handle, interrupt, memory: dma, mapped: memory, scratch: CHANNEL_SCRATCH as u32 };
    let indicators = interrupt.map(|_| info.dma_physical + CHANNEL_INDICATORS as u64);
    let mut ccw = virtio::ccw::Ccw::new(&mut channel, indicators);
    let wanted = u64::from(virtio::block::FEATURE_FLUSH | virtio::block::FEATURE_READ_ONLY | virtio::block::FEATURE_DISCARD | virtio::ring::FEATURE_EVENT_IDX);
    let queue = Wanted { index: 0, physical: info.dma_physical, room: QUEUE_AREA, vector: None };
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    // A command refused is the better reason: start's own follows from it.
    let started = modern::start(&mut ccw, wanted, &[queue], &mut given);
    let started = match ccw.failed() {
        Some(why) => Err(why),
        None => started,
    };
    let accepted = started.map_err(|why| {
        println!("[blk] the device would not start: {why}");
        5
    })?;
    // The configuration, little-endian from revision 1: the size, then
    // (at DISCARD_CONFIG) the discard limits.
    let mut config = [0u8; virtio::ccw::DATA_MAX];
    ccw.read_config(&mut config).map_err(|why| {
        println!("[blk] the device's configuration: {why}");
        5
    })?;
    let word = |at: usize| u32::from_le_bytes([config[at], config[at + 1], config[at + 2], config[at + 3]]);
    let sectors = u64::from(word(0)) | u64::from(word(4)) << 32;
    let at = virtio::block::DISCARD_CONFIG as usize;
    let discard = (accepted & u64::from(virtio::block::FEATURE_DISCARD) != 0).then(|| virtio::block::discard_limits(word(at), word(at + 4), word(at + 8))).flatten();
    // SAFETY: the start of the DMA memory, the queue's.
    let mut queue = unsafe { Queue::modern(memory, given[0].layout) };
    if accepted & u64::from(virtio::ring::FEATURE_EVENT_IDX) != 0 {
        queue.use_event_idx();
    }
    let mut disk = Disk {
        // SAFETY: inside the DMA memory, 8-aligned.
        transport: Transport::Channel { device: handle, indicators: unsafe { memory.add(CHANNEL_INDICATORS).cast() } },
        queue,
        memory,
        physical: info.dma_physical,
        interrupt,
        sectors,
        read_only: accepted & u64::from(virtio::block::FEATURE_READ_ONLY) != 0,
        cache: accepted & u64::from(virtio::block::FEATURE_FLUSH) != 0,
        translated: false,
        discard,
        modern: true,
        depth: 1,
        heads: [None; DEPTH_MAX],
        started: [0; DEPTH_MAX],
        direct: None,
    };
    disk.depth = depth_for(info.dma_size, disk.queue.size());
    println!(
        "[blk] virtio disk on subchannel {:#x} (device 0.0.{:04x}), revision 1: {} sectors ({} KiB){}{}, queue of {}, {} at once, {}",
        info.registers,
        info.registers_size,
        disk.sectors,
        disk.sectors / 2,
        if disk.read_only { ", read-only" } else { "" },
        if disk.cache { ", a write cache (flushed on commit)" } else { "" },
        disk.queue.size(),
        disk.depth,
        if interrupt.is_some() { "interrupts" } else { "polled" }
    );
    Ok(disk)
}

/// The description is of a device in memory.
fn start_in_memory(info: &MmioDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Disk, i64> {
    // What must hold for the register accesses to be inside what gets
    // mapped: asked of the kernel, not taken from the description.
    let end = info.offset_in_page(taaj::page_size()) as u64 + u64::from(info.registers_size);
    let fits = taaj::memory_size(registers).is_ok_and(|size| end <= size);
    if info.dma_size < DMA_NEEDED || u64::from(info.registers_size) < u64::from(mmio::CONFIG) + 8 || !fits {
        println!("[blk] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the device's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above); the registers begin
    // on a multiple of four, as the cast needs, or the device is not
    // one - which `start_mapped` finds out from the magic number.
    let mut disk = unsafe {
        let registers = page.add(info.offset_in_page(taaj::page_size())).cast::<u32>();
        if !registers.is_aligned() {
            println!("[blk] no usable device description");
            return Err(2);
        }
        Disk::start_mapped(info, registers, memory, interrupt)
    }
    .map_err(|why| {
        println!("[blk] the device would not start: {why}");
        5
    })?;
    disk.depth = depth_for(u64::from(info.dma_size), disk.queue.size());
    println!(
        "[blk] virtio disk at {:#x}{}: {} sectors ({} KiB){}{}, queue of {}, {} at once, {}",
        info.registers,
        if disk.modern { ", the modern interface" } else { "" },
        disk.sectors,
        disk.sectors / 2,
        if disk.read_only { ", read-only" } else { "" },
        if disk.cache { ", a write cache (flushed on commit)" } else { "" },
        disk.queue.size(),
        disk.depth,
        if interrupt.is_some() { "interrupts" } else { "polled" }
    );
    say_doorbells(&disk);
    Ok(disk)
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[blk] cannot map {what}: {error:?}");
        4
    })
}

/// Whether this CPU has no instructions for I/O ports (K167: PCI on
/// AArch64): a transitional virtio disk - legacy ports and the modern
/// structures both - is then driven the modern way, through memory.
/// Its ports are memory too (K207), mapped a page at a time; a legacy
/// disk, with no modern structures, is driven through them.
const NO_PORTS: bool = cfg!(not(target_arch = "x86_64"));

fn main() -> i64 {
    // The device's handle (K75: its registers and interrupt are asked
    // of it), its DMA memory (init's, kept across restarts), its
    // description, and the two request channels.
    let (Some(handle), Some(dma), Some(device), Some(writers), Some(readers)) = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
    ) else {
        println!("[blk] started without its device");
        return 1;
    };

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    // Which kind of device: the two descriptions differ in length. A
    // legacy virtio device: its ports in BAR 0, its interrupt MSI-X or
    // none (it has no MSI).
    let read = |at: u8| taaj::device::config_read(handle, u64::from(at), 1).map_or(0, |byte| byte as u8);
    let started = if let Some(mut info) = PciDeviceInfo::from_bytes(described).filter(|info| {
        info.device_id == modern::PCI_DEVICE_BLOCK || (NO_PORTS && info.device_id == virtio::PCI_DEVICE_BLOCK && modern::structures(read).is_ok())
    }) {
        // A modern one (K81): its structures, from its capability list,
        // in one BAR - its interrupt MSI-X, else its pin (K14, blk-pin-1:
        // only if its ISR structure is in that BAR too - `start_modern`),
        // else none.
        match modern::structures(read).map(|found| (found, found.main_bar())) {
            Ok((structures, Some(bar))) => match taaj::device::claim_pci(handle, &mut info, u64::from(bar), &[abi::device::MSIX, abi::device::WIRED], "blk") {
                Ok((registers, interrupt)) => start_modern_on_pci(&info, &structures, registers, dma, interrupt),
                Err(error) => {
                    println!("[blk] the device's registers or interrupt: {error:?}");
                    Err(2)
                }
            },
            Ok((_, None)) => {
                println!("[blk] the device's structures are in more than one BAR: not driven yet");
                Err(2)
            }
            Err(missing) => {
                println!("[blk] not a modern virtio device: {missing:?}");
                Err(2)
            }
        }
    } else if let Some(mut info) = PciDeviceInfo::from_bytes(described) {
        // MSI-X, else its pin (K14: a legacy device's INTx, let down by
        // reading ISR - `interrupt_seen`), else polled. (A modern one's
        // ISR is a structure of its own: the branch above.)
        match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSIX, abi::device::WIRED], "blk") {
            Ok((ports, interrupt)) => start_on_pci(&info, ports, dma, interrupt),
            Err(error) => {
                println!("[blk] the device's ports or interrupt: {error:?}");
                Err(2)
            }
        }
    } else if let Some(info) = MmioDeviceInfo::from_bytes(described).filter(|info| info.version == MmioDeviceInfo::VERSION_CHANNEL) {
        // On a channel (s390x): commands, not registers (k172-3).
        match taaj::device::claim_channel(handle, &info, "blk") {
            Ok(interrupt) => start_on_channel(&info, handle, dma, interrupt),
            Err(error) => {
                println!("[blk] the device's interrupt: {error:?}");
                Err(2)
            }
        }
    } else if let Some(info) = MmioDeviceInfo::from_bytes(described) {
        match taaj::device::claim_mmio(handle, &info, "blk") {
            Ok((registers, interrupt)) => start_in_memory(&info, registers, dma, interrupt),
            Err(error) => {
                println!("[blk] the device's registers or interrupt: {error:?}");
                Err(2)
            }
        }
    } else {
        println!("[blk] no usable device description");
        Err(2)
    };
    let mut disk = match started {
        Ok(disk) => disk,
        Err(code) => return code,
    };
    // A device whose DMA does not see the CPUs' caches (K164): the queue
    // and every request's buffers synced around each request.
    if taaj::device::sync_queues(handle, dma, disk.memory, disk.physical, &mut [&mut disk.queue]) {
        println!("[blk] its DMA does not see the caches: memory synced around every request (K164)");
    }
    // Only a disk whose DMA the IOMMU translates (ACCESS_PLATFORM): a
    // legacy virtio disk uses physical addresses whatever the IOMMU,
    // and would write a client's mapping's address as memory's.
    disk.direct = (disk.translated && taaj::device::coherent(handle)).then_some(handle);

    // J117: said once, for the discard test (and anyone's log).
    if let Some((granularity, most)) = disk.discard {
        println!("[blk] takes discards: up to {most} sectors each, aligned to {granularity}");
    }
    let code = block_service::serve_queued(&mut disk, "blk", writers, readers);
    // Reset before ending (virtio-zero-1): a device left running keeps
    // its queue in the DMA memory, which this driver's end can free (the
    // kernel's self-test drops it at once). QEMU looks at a running
    // device's queue when another device starts, not only when told to:
    // the system disk, left so by the self-test's blk, read a ring that
    // was no longer one - "zero sized buffers are not allowed" - in most
    // AArch64 boots, until init's blk reset it again.
    disk.transport.reset();
    code
}
