//! nic - the virtio network card's driver: Ethernet frames, from a
//! program.
//!
//! As `blk` is for the disk: one driver for a card on a PCI bus,
//! reached through I/O ports (the PC), and for one at a fixed place in
//! memory (virtio-mmio: the AArch64 `virt` machine). Which it has been
//! given, it learns from the description that arrives first.
//!
//! Startup handles, from init:
//!   1  the card's registers: I/O ports, or the memory they are in
//!   2  its DMA memory: physically contiguous, its address known
//!   3  the device channel: the PciDeviceInfo or MmioDeviceInfo
//!      comes first
//!   4  the request channel (abi::nic)
//!   5  the card's interrupt, if it has one - else polled
//!
//! A network card differs from a disk in the one way that shapes this
//! file: a disk only answers, a card also *speaks first*. A frame
//! arrives when somebody out there sends one, asked for or not. So the
//! card must always have somewhere to put it:
//!
//!   - the receive queue is kept full of empty buffers, offered ahead
//!     of time; the card fills one per frame and hands it back, and
//!     the driver passes the frame on and offers the buffer again;
//!   - the transmit queue holds frames on their way out; the card
//!     hands each buffer back when the frame is on the wire.
//!
//! The DMA memory holds both queues and all the buffers:
//!
//!   0x00000  the receive queue: descriptors and rings
//!   0x08000  the transmit queue
//!   0x10000  256 receive buffers of 2048 bytes
//!   0x90000  256 transmit buffers of 2048 bytes, side by side
//!
//! Each receive buffer is one frame, with virtio's ten-byte note in
//! front of it (`virtio::net::HEADER_SIZE`) - or, with merged buffers
//! (MRG_RXBUF, K228 step 3), part of one: a TCP segment the host joined
//! from many (GUEST_TSO4) takes up to 33, and is joined here into one
//! frame of up to JOINED_MAX bytes (`virtio::merge`). A frame to send, with its
//! note, takes as many transmit buffers as it needs - up to 33 for a
//! 64 KiB segment the card cuts up (K228 step 2) - and goes to the card
//! as one descriptor when they are side by side (`virtio::slots`).
//!
//! What happens to a frame once it is in memory - who listens for it,
//! the clients' requests, waiting - is the network card service's
//! (`taaj::nic_service`), shared with `e1000`. This file is the virtio
//! card: its queues, and getting frames between them and the service.
//!
//! On a restart init gives the new driver the same memory and
//! registers; it resets the card, which forgets the old queues, and
//! starts over. Whoever listened must ask again.

#![no_std]
#![no_main]

extern crate alloc;

use abi::nic;
use abi::{MmioDeviceInfo, PciDeviceInfo};
#[cfg(target_arch = "x86_64")]
use taaj::port::{in16, in32, in8, out16, out32, out8};
use taaj::nic_service::{self, Address};
use taaj::{println, Handle};
use virtio::modern::{self, Given, Mapped, Registers as _, Structures, Wanted, Wiring};
use virtio::net::{self, HEADER_SIZE, HEADER_SIZE_MODERN, QUEUE_RECEIVE, QUEUE_TRANSMIT};
use virtio::merge::{Joiner, Step};
use virtio::slots::{self, Mask, Run, Slots};
use virtio::{legacy, mmio, Buffer, Layout, Queue};

taaj::program!(main);

/// Room for one queue: enough for 1024 entries, the most a card asks.
const QUEUE_AREA: usize = 0x8000;
const RECEIVE_QUEUE: usize = 0;
const TRANSMIT_QUEUE: usize = QUEUE_AREA;
const BUFFER: usize = 2048;
/// 256 (K228 step 3; 32 before): with merged buffers a joined segment
/// takes up to 33, and the card waits for buffers enough before it hands
/// one over - so several, and the small frames between them, fit. The
/// card's queue holds 256 (QEMU's least); a smaller one is offered what
/// it holds.
const RECEIVE_BUFFERS: usize = 256;
/// 256 (K228 step 2; 64 in step 1, 16 since K58): a segment the card
/// cuts up (TSO) of up to SEGMENTED_LARGE bytes takes 33 of them, so
/// seven such are in the card at once - as step 1's 64 held seven of
/// 16 KiB. (With 16 only one 16 KiB segment was ever in the card - TCP
/// out 333-374 MB/s, against 461-522 with 27: k228-1's experiment.)
/// 160 pages of DMA memory hold the queues, the receive buffers and
/// these (devices' table).
const TRANSMIT_BUFFERS: usize = 256;
/// The most buffers one frame to send takes: a HINT's segment of up
/// to SEGMENTED_LARGE bytes, with the header in front.
const BUFFERS_PER_FRAME: usize = (HEADER_SIZE_MODERN + nic::SEGMENTED_LARGE).div_ceil(BUFFER);
const RECEIVE_AREA: usize = 2 * QUEUE_AREA;
const TRANSMIT_AREA: usize = RECEIVE_AREA + RECEIVE_BUFFERS * BUFFER;
const DMA_NEEDED: u64 = (TRANSMIT_AREA + TRANSMIT_BUFFERS * BUFFER) as u64;
/// A queue has at most this many descriptors; each is one buffer here.
const DESCRIPTORS_MAX: usize = 1024;

// A frame and its note fit a buffer.
// Each transmit buffer is a slot of `transmit_free` (at most SLOTS_MAX).
const _: () = assert!(TRANSMIT_BUFFERS <= slots::SLOTS_MAX && TRANSMIT_BUFFERS >= BUFFERS_PER_FRAME);
// The longest segment, its note and its buffers as one descriptor: a
// descriptor's length is a u32.
const _: () = assert!(BUFFERS_PER_FRAME * BUFFER <= u32::MAX as usize);
const _: () = assert!(HEADER_SIZE + nic::FRAME_MAX <= BUFFER && HEADER_SIZE_MODERN + nic::FRAME_MAX <= BUFFER);

/// How the card's registers are reached.
#[derive(Clone, Copy)]
enum Registers {
    /// I/O ports, from this one on: a legacy virtio device on a PCI
    /// bus. `config` is where the card's own configuration begins.
    #[cfg(target_arch = "x86_64")]
    Ports { base: u16, config: u16 },
    /// Memory: where the registers are mapped here (`virtio::mmio`) -
    /// a legacy place's or a modern one's: they notify, take interrupts
    /// and hold the configuration the same way.
    Memory(*mut u32),
    /// A modern card on a PCI bus (K81): each queue's notify register,
    /// and the card's configuration, in the mapped BAR. Its interrupts
    /// are MSI-X messages, its pin (K14, nic-pin-1) - then `isr` is its
    /// interrupt status byte, where its capability says, read to let
    /// the pin down - or none.
    /// `status`: its device status byte, in the common structure
    /// (virtio-reset-1).
    Modern { notify: [*mut u16; 2], config: *mut u8, isr: Option<*mut u8>, status: *mut u8 },
    /// A card on s390x's channel subsystem (virtio-ccw, k172-4): told of
    /// new buffers through its device handle (`channel_notify`), its
    /// interruptions said by `indicators` (a doubleword in the DMA
    /// memory, a bit per queue), and its configuration read once, as it
    /// started (READ_CONF: there is no register to read a byte of).
    Channel { device: Handle, indicators: *mut u64, config: [u8; CHANNEL_CONFIG] },
}

/// The card's configuration read on a channel: the address (6 bytes) and
/// the status (2) are all `finish` asks of it.
const CHANNEL_CONFIG: usize = 16;

impl Registers {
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

    /// "Queue `queue` has new buffers."
    fn notify(self, queue: u16) {
        match self {
            // SAFETY: the device's notify register.
            #[cfg(target_arch = "x86_64")]
            Registers::Ports { base, .. } => unsafe { out16(base + legacy::QUEUE_NOTIFY, queue) },
            // SAFETY: the same register, in memory.
            Registers::Memory(registers) => unsafe { Registers::write(registers, mmio::QUEUE_NOTIFY, u32::from(queue)) },
            // SAFETY: the queue's own notify register, inside the notify
            // area (checked in `start_modern`); told which queue by the
            // value.
            Registers::Modern { notify, .. } => unsafe { notify[usize::from(queue) & 1].write_volatile(queue.to_le()) },
            Registers::Channel { device, .. } => {
                let _ = taaj::device::channel_notify(device, queue);
            }
        }
    }

    /// The device's status byte (virtio-reset-1): read only while the
    /// card has kept every transmit buffer for a second
    /// (`nic_service::Card::gone_wrong`).
    fn status(self) -> u8 {
        match self {
            // SAFETY: the status port, inside the ports given.
            #[cfg(target_arch = "x86_64")]
            Registers::Ports { base, .. } => unsafe { in8(base + legacy::STATUS) },
            // SAFETY: the status register, in the mapped registers.
            Registers::Memory(registers) => unsafe { Registers::read(registers, mmio::STATUS) as u8 },
            // SAFETY: the status byte inside the common structure, inside
            // the BAR (`start_modern` checked it). Volatile: a question
            // put to the device.
            Registers::Modern { status, .. } => unsafe { status.read_volatile() },
            // No status to read before virtio-ccw's revision 2 (blk's
            // `status` says the same): one that gives up is seen by its
            // buffers not coming back.
            Registers::Channel { .. } => legacy::ACKNOWLEDGE | legacy::DRIVER | modern::FEATURES_OK | legacy::DRIVER_OK,
        }
    }

    /// Resets the card (virtio-reset-1): it forgets its queues and reads
    /// and writes memory no more - as this driver ends, so that no queue
    /// of a driver that is gone stays running. The next driver resets it
    /// again and starts over.
    fn reset(self) {
        match self {
            // SAFETY: as for `status`.
            #[cfg(target_arch = "x86_64")]
            Registers::Ports { base, .. } => unsafe { out8(base + legacy::STATUS, 0) },
            // SAFETY: as for `status`.
            Registers::Memory(registers) => unsafe { Registers::write(registers, mmio::STATUS, 0) },
            // SAFETY: as for `status`.
            Registers::Modern { status, .. } => unsafe { status.write_volatile(0) },
            // The kernel resets it (VDEV_RESET) when this driver's
            // bus-master handle closes, at its end (k172-3).
            Registers::Channel { .. } => {}
        }
    }

    /// After an interrupt: tells the device it was seen - before the
    /// queues are looked at, for the reason `blk` gives.
    fn interrupt_seen(self) {
        match self {
            #[cfg(target_arch = "x86_64")]
            Registers::Ports { .. } => {}
            // On its pin (nic-pin-1): the ISR read, which clears it and
            // lets the pin down - here, before the rings are looked at
            // (nic_service looks after every wake), so a frame arriving
            // after the look raises the pin again. On MSI-X, nothing.
            Registers::Modern { isr: Some(isr), .. } => {
                // SAFETY: the ISR byte inside the BAR (`start_modern`
                // checked it with `isr_at`). Volatile: the read is what
                // clears it. Its cause (`modern::isr_cause`) is not
                // needed: not ours (0) - a shared pin raised by another
                // device - is nothing to do, and the look at the rings
                // that follows finds nothing; a queue's is found by
                // that look; a configuration change (bit 1) is the
                // link's status, which `link` reads when asked.
                let _ = unsafe { isr.read_volatile() };
            }
            Registers::Modern { isr: None, .. } => {}
            // SAFETY: the two interrupt registers.
            Registers::Memory(registers) => unsafe {
                let why = Registers::read(registers, mmio::INTERRUPT_STATUS);
                Registers::write(registers, mmio::INTERRUPT_ACK, why);
            },
            // The indicators cleared, as blk's: the card sets a queue's
            // bit again before its next interruption.
            // SAFETY: an aligned doubleword in the DMA memory, which the
            // card sets atomically (compare and swap, virtio-ccw.c).
            Registers::Channel { indicators, .. } => unsafe {
                (*indicators.cast::<core::sync::atomic::AtomicU64>()).swap(0, core::sync::atomic::Ordering::AcqRel);
            },
        }
    }

    /// One byte of the card's own configuration.
    fn config(self, offset: u32) -> u8 {
        match self {
            // SAFETY: the configuration follows the common registers.
            #[cfg(target_arch = "x86_64")]
            Registers::Ports { config, .. } => unsafe { in8(config + offset as u16) },
            // SAFETY: a byte of the configuration, in memory. It is
            // read a byte at a time, as the specification asks of a
            // field that is not a register's width.
            Registers::Memory(registers) => unsafe {
                registers.cast::<u8>().add((mmio::CONFIG + offset) as usize).read_volatile()
            },
            // SAFETY: a byte of the device structure, which is at least
            // as long as the fields read (checked in `start_modern`).
            Registers::Modern { config, .. } => unsafe { config.add(offset as usize).read_volatile() },
            Registers::Channel { config, .. } => config.get(offset as usize).copied().unwrap_or(0),
        }
    }
}

/// Which descriptor carries which buffer: descriptors are given out by
/// the queue as it pleases, and the card names a finished buffer by its
/// descriptor.
struct Carried([u16; DESCRIPTORS_MAX]);

impl Carried {
    fn set(&mut self, descriptor: u16, buffer: usize) {
        if let Some(slot) = self.0.get_mut(descriptor as usize) {
            *slot = buffer as u16;
        }
    }

    fn get(&self, descriptor: u16) -> usize {
        self.0.get(descriptor as usize).map_or(0, |&buffer| buffer as usize)
    }
}

/// Which transmit buffers each chain sent holds, by its first
/// descriptor: a bit each (K58: a frame may take several).
struct Sent([Mask; DESCRIPTORS_MAX]);

struct Card {
    registers: Registers,
    receive: Queue,
    transmit: Queue,
    received_in: Carried,
    sent_in: Sent,
    /// The features the card and this driver agreed on (K58: which
    /// offloads).
    accepted: u32,
    /// Transmit buffers not in the card's hands (K228 step 2: taken in
    /// runs, side by side where they can be).
    transmit_free: Slots,
    /// Where the DMA memory is mapped here, and where it is for the card.
    memory: *mut u8,
    physical: u64,
    address: [u8; nic::ADDRESS],
    link_up: bool,
    /// The bytes before each frame: HEADER_SIZE on a legacy card,
    /// HEADER_SIZE_MODERN on a modern one - or with merged buffers.
    header: usize,
    /// A frame received in several buffers (K228 step 3), as they come
    /// back, and the room it is joined in (JOINED_MAX bytes, on the heap:
    /// not on a stack, nor moved with the card).
    joiner: Joiner,
    joined: alloc::boxed::Box<[u8]>,
}

impl Card {
    /// What both kinds of card need once their queues exist: the
    /// address read, every receive buffer offered.
    fn finish(
        registers: Registers,
        receive: Queue,
        transmit: Queue,
        memory: *mut u8,
        physical: u64,
        accepted: u32,
        header: usize,
    ) -> Card {
        let mut address = [0u8; nic::ADDRESS];
        if accepted & net::FEATURE_MAC != 0 {
            for (n, byte) in address.iter_mut().enumerate() {
                *byte = registers.config(net::CONFIG_MAC + n as u32);
            }
        }
        let status = u16::from(registers.config(net::CONFIG_STATUS)) | u16::from(registers.config(net::CONFIG_STATUS + 1)) << 8;
        // Merged buffers (K228 step 3) put `num_buffers` in the header on
        // the legacy interface too.
        let merged = accepted & net::FEATURE_MRG_RXBUF != 0;
        let header = if merged { HEADER_SIZE_MODERN } else { header };
        let mut card = Card {
            registers,
            receive,
            transmit,
            received_in: Carried([0; DESCRIPTORS_MAX]),
            sent_in: Sent([Mask::EMPTY; DESCRIPTORS_MAX]),
            accepted,
            transmit_free: Slots::new(TRANSMIT_BUFFERS),
            memory,
            physical,
            address,
            link_up: net::link_up(accepted, status),
            header,
            joiner: Joiner::new(header, merged, RECEIVE_BUFFERS as u16),
            joined: alloc::vec![0u8; nic::JOINED_MAX].into_boxed_slice(),
        };
        // Sent frames are looked for when a buffer is wanted, not when
        // the card says so: no interrupt needed for them.
        card.transmit.quiet(true);
        for buffer in 0..RECEIVE_BUFFERS {
            card.offer(buffer);
        }
        card.registers.notify(QUEUE_RECEIVE);
        card
    }

    /// Sets the card up, following the legacy sequence: reset, say
    /// hello, agree on features, give it the queues, say ready.
    #[cfg(target_arch = "x86_64")]
    /// `transmit_vector`: the MSI-X entry for the transmit queue (K79:
    /// 1, a line of its own; 0, shared with receive), set to 0 if the
    /// device refuses 1.
    fn start(info: &PciDeviceInfo, memory: *mut u8, transmit_vector: &mut u16) -> Result<Card, &'static str> {
        let ports = info.io_base;
        let register = |offset: u16| ports + offset;
        // SAFETY: (each port access below) the device's own registers,
        // enabled for this process, used as the virtio spec says.
        unsafe {
            out8(register(legacy::STATUS), 0); // reset: forget any old queues
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE);
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE | legacy::DRIVER);

            let accepted = net::accepted(in32(register(legacy::HOST_FEATURES)));
            out32(register(legacy::GUEST_FEATURES), accepted);

            if info.msix {
                out16(register(legacy::MSIX_CONFIG_VECTOR), legacy::NO_VECTOR);
            }
            // A queue: its size is the card's to say; its memory ours.
            let mut queue = |index: u16, at: usize| -> Result<Queue, &'static str> {
                out16(register(legacy::QUEUE_SELECT), index);
                if info.msix {
                    // Receive on MSI-X entry 0; transmit on entry 1 when
                    // there is a line for it (K79), else 0 - and 0 again
                    // if the device refuses 1.
                    let mut vector = if index == QUEUE_TRANSMIT { *transmit_vector } else { 0 };
                    out16(register(legacy::MSIX_QUEUE_VECTOR), vector);
                    if vector != 0 && in16(register(legacy::MSIX_QUEUE_VECTOR)) != vector {
                        *transmit_vector = 0;
                        vector = 0;
                        out16(register(legacy::MSIX_QUEUE_VECTOR), 0);
                    }
                    if in16(register(legacy::MSIX_QUEUE_VECTOR)) != vector {
                        return Err("the device refused the MSI-X vector");
                    }
                }
                let size = in16(register(legacy::QUEUE_SIZE));
                let layout = Layout::legacy(size);
                if size == 0 || size as usize > DESCRIPTORS_MAX || layout.total > QUEUE_AREA {
                    return Err("no queue, or one too big for the DMA memory");
                }
                // SAFETY: QUEUE_AREA bytes of the DMA memory, page-
                // aligned, used for nothing else.
                let queue = Queue::new(memory.add(at), layout);
                out32(register(legacy::QUEUE_PFN), ((info.dma_physical + at as u64) / 4096) as u32);
                Ok(queue)
            };
            let queues = queue(QUEUE_RECEIVE, RECEIVE_QUEUE).and_then(|receive| Ok((receive, queue(QUEUE_TRANSMIT, TRANSMIT_QUEUE)?)));
            let (receive, transmit) = match queues {
                Ok(queues) => queues,
                Err(why) => {
                    out8(register(legacy::STATUS), legacy::FAILED);
                    return Err(why);
                }
            };
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE | legacy::DRIVER | legacy::DRIVER_OK);

            let registers = Registers::Ports { base: ports, config: register(legacy::device_config(info.msix)) };
            Ok(Card::finish(registers, receive, transmit, memory, info.dma_physical, accepted, HEADER_SIZE))
        }
    }

    /// The same sequence for a card whose registers are in memory.
    ///
    /// # Safety
    /// `registers` must be a mapping of the device's registers, and
    /// `memory` one of the DMA memory `info` describes.
    unsafe fn start_mapped(
        info: &MmioDeviceInfo,
        registers: *mut u32,
        memory: *mut u8,
    ) -> Result<Card, &'static str> {
        // SAFETY: (each register access below) the caller's promise.
        unsafe {
            let read = |offset| Registers::read(registers, offset);
            let write = |offset, value| Registers::write(registers, offset, value);
            let status = |bits: u8| write(mmio::STATUS, u32::from(bits));

            // The kernel looked already, but this process trusts what
            // it reads, not what it was told.
            if read(mmio::MAGIC) != mmio::MAGIC_VALUE || read(mmio::DEVICE_ID) != mmio::DEVICE_NETWORK {
                return Err("these are not a virtio network card's registers");
            }
            match read(mmio::VERSION) {
                1 => {}
                // The modern interface (K81): the same registers for the
                // most part, the queues given their parts' addresses.
                2 => {
                    // SAFETY: as in `start_modern`: not yet the card's.
                    memory.write_bytes(0, 2 * QUEUE_AREA);
                    let place = Mapped::new(registers.cast(), info.registers_size);
                    let (receive, transmit, accepted) = Card::modern_queues(&mut modern::Mmio(place), memory, info.dma_physical, None)?;
                    return Ok(Card::finish(Registers::Memory(registers), receive, transmit, memory, info.dma_physical, accepted, HEADER_SIZE_MODERN));
                }
                _ => return Err("a version of the register interface not known here"),
            }
            status(0); // reset: forget any old queues, let go of the interrupt
            status(legacy::ACKNOWLEDGE);
            status(legacy::ACKNOWLEDGE | legacy::DRIVER);

            write(mmio::HOST_FEATURES_SELECT, 0);
            let accepted = net::accepted(read(mmio::HOST_FEATURES));
            write(mmio::GUEST_FEATURES_SELECT, 0);
            write(mmio::GUEST_FEATURES, accepted);

            write(mmio::GUEST_PAGE_SIZE, 4096);
            // A queue: its size is ours to choose, up to the card's
            // limit - the largest its share of the memory holds.
            let queue = |index: u16, at: usize| -> Result<Queue, &'static str> {
                write(mmio::QUEUE_SELECT, u32::from(index));
                let size = mmio::queue_size(read(mmio::QUEUE_SIZE_MAX), QUEUE_AREA)
                    .filter(|&size| size as usize <= DESCRIPTORS_MAX)
                    .ok_or("no queue, or none that fits the DMA memory")?;
                // SAFETY: as in `start`.
                let queue = Queue::new(memory.add(at), Layout::legacy(size));
                write(mmio::QUEUE_SIZE, u32::from(size));
                write(mmio::QUEUE_ALIGN, 4096);
                write(mmio::QUEUE_PFN, ((info.dma_physical + at as u64) / 4096) as u32);
                Ok(queue)
            };
            let queues = queue(QUEUE_RECEIVE, RECEIVE_QUEUE).and_then(|receive| Ok((receive, queue(QUEUE_TRANSMIT, TRANSMIT_QUEUE)?)));
            let (receive, transmit) = match queues {
                Ok(queues) => queues,
                Err(why) => {
                    status(legacy::FAILED);
                    return Err(why);
                }
            };
            status(legacy::ACKNOWLEDGE | legacy::DRIVER | legacy::DRIVER_OK);

            Ok(Card::finish(Registers::Memory(registers), receive, transmit, memory, info.dma_physical, accepted, HEADER_SIZE))
        }
    }

    /// The modern sequence (K81, `virtio::modern::start`), on either
    /// transport: the features this driver takes, both queues, each in
    /// its QUEUE_AREA of the DMA memory; each interrupts with its MSI-X
    /// message in `vectors` (receive, transmit), if there are any (K79:
    /// two entries, or both on 0). The queues, and the features
    /// accepted.
    ///
    /// # Safety
    /// `memory` must be the DMA memory, mapped, at `physical` for the card.
    unsafe fn modern_queues(
        transport: &mut impl modern::Transport,
        memory: *mut u8,
        physical: u64,
        vectors: Option<(u16, u16)>,
    ) -> Result<(Queue, Queue, u32), &'static str> {
        // SAFETY: the caller's promise.
        unsafe { Card::modern_queues_with(transport, memory, physical, vectors, QUEUE_AREA) }
    }

    /// `modern_queues` with no interrupt vectors, the receive queue in
    /// `room` bytes of its area (a channel's card: the rest holds the
    /// command scratch and the indicators, k172-4).
    ///
    /// # Safety
    /// As for `modern_queues`.
    unsafe fn modern_queues_in(transport: &mut impl modern::Transport, memory: *mut u8, physical: u64, room: usize) -> Result<(Queue, Queue, u32), &'static str> {
        // SAFETY: the caller's promise.
        unsafe { Card::modern_queues_with(transport, memory, physical, None, room) }
    }

    /// # Safety
    /// As for `modern_queues`; `receive_room` at most QUEUE_AREA.
    unsafe fn modern_queues_with(
        transport: &mut impl modern::Transport,
        memory: *mut u8,
        physical: u64,
        vectors: Option<(u16, u16)>,
        receive_room: usize,
    ) -> Result<(Queue, Queue, u32), &'static str> {
        // Every feature `accepted` would take (K58: checksums and TSO).
        let wanted = u64::from(net::accepted(u32::MAX));
        let queues = [
            Wanted { index: QUEUE_RECEIVE, physical: physical + RECEIVE_QUEUE as u64, room: receive_room, vector: vectors.map(|v| v.0) },
            Wanted { index: QUEUE_TRANSMIT, physical: physical + TRANSMIT_QUEUE as u64, room: QUEUE_AREA, vector: vectors.map(|v| v.1) },
        ];
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }; 2];
        let accepted = modern::start(transport, wanted, &queues, &mut given)?;
        if given.iter().any(|given| usize::from(given.layout.size) > DESCRIPTORS_MAX) {
            return Err("a queue bigger than this driver keeps track of");
        }
        // SAFETY: each in its own QUEUE_AREA of the DMA memory, zeroed
        // before the card was given it.
        let (receive, transmit) = unsafe { (Queue::modern(memory.add(RECEIVE_QUEUE), given[0].layout), Queue::modern(memory.add(TRANSMIT_QUEUE), given[1].layout)) };
        Ok((receive, transmit, accepted as u32))
    }

    /// A modern card on a PCI bus (K81): its structures all in one BAR,
    /// mapped at `bar` (`bar_size` bytes).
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
        wiring: Wiring,
        transmit_vector: &mut u16,
    ) -> Result<Card, &'static str> {
        // MSI-X: the queues told their vectors. On its pin (K14,
        // nic-pin-1), none: the pin, and the ISR read (`Registers`).
        let interrupt = wiring == Wiring::Msix;
        let inside = |r: modern::Region, needed: u64| u64::from(r.offset) + u64::from(r.length) <= bar_size && u64::from(r.length) >= needed && r.offset.is_multiple_of(8);
        // The configuration's fields read: the address and the status.
        let device = structures.device.filter(|&r| inside(r, u64::from(net::CONFIG_STATUS) + 2));
        let (true, Some(device)) = (inside(structures.common, 0x38), device) else {
            return Err("its structures are not inside its BAR");
        };
        // SAFETY: inside the mapping (just checked), aligned.
        let common = unsafe { Mapped::new(bar.add(structures.common.offset as usize), structures.common.length) };
        // SAFETY: the DMA memory, both queues' areas: not yet the card's.
        unsafe { memory.write_bytes(0, 2 * QUEUE_AREA) };
        let mut pci = modern::Pci(common);
        // SAFETY: the caller's promise, passed on.
        let mut queues = |transmit: u16| unsafe { Card::modern_queues(&mut pci, memory, info.dma_physical, interrupt.then_some((0, transmit))) };
        // Transmit on an MSI-X entry of its own (K79); refused, both on
        // entry 0 (the start resets the device first).
        let started = match queues(*transmit_vector) {
            Err(_) if interrupt && *transmit_vector != 0 => {
                *transmit_vector = 0;
                // SAFETY: the DMA memory's queue areas again, the device reset.
                unsafe { memory.write_bytes(0, 2 * QUEUE_AREA) };
                queues(0)
            }
            started => started,
        };
        let (receive, transmit, accepted) = started?;
        // Each queue's notify register: inside the notify area, or not at all.
        let mut notify = [core::ptr::null_mut(); 2];
        for (queue, slot) in [QUEUE_RECEIVE, QUEUE_TRANSMIT].into_iter().zip(notify.iter_mut()) {
            pci.0.write16(modern::common::QUEUE_SELECT, queue);
            let at = u64::from(pci.0.read16(modern::common::QUEUE_NOTIFY_OFF)) * u64::from(structures.notify_multiplier);
            if at + 2 > u64::from(structures.notify.length) || u64::from(structures.notify.offset) + at + 2 > bar_size {
                return Err("a queue's notify register is outside the notify area");
            }
            // SAFETY: inside the BAR (just checked); 2-aligned, as the
            // spec's offsets and multipliers are even.
            *slot = unsafe { bar.add((u64::from(structures.notify.offset) + at) as usize).cast::<u16>() };
        }
        // SAFETY: inside the BAR (checked above).
        let config = unsafe { bar.add(device.offset as usize) };
        let isr = match wiring {
            // SAFETY: inside the BAR (`wiring`, from `isr_at`, checked it).
            Wiring::Pin(at) => Some(unsafe { bar.add(at as usize) }),
            _ => None,
        };
        // Its status byte (virtio-reset-1): in the common structure,
        // whose 0x38 bytes are inside the BAR (checked above).
        // SAFETY: inside the common structure, inside the BAR.
        let status = unsafe { bar.add((u64::from(structures.common.offset) + u64::from(modern::common::DEVICE_STATUS)) as usize) };
        let registers = Registers::Modern { notify, config, isr, status };
        Ok(Card::finish(registers, receive, transmit, memory, info.dma_physical, accepted, HEADER_SIZE_MODERN))
    }

    /// Offers the card receive buffer `buffer`, empty. (Not notified
    /// here: several are offered at a time.)
    fn offer(&mut self, buffer: usize) {
        let offered = Buffer { physical: self.physical + (RECEIVE_AREA + buffer * BUFFER) as u64, length: BUFFER as u32, device_writes: true };
        if let Some(descriptor) = self.receive.submit(&[offered]) {
            self.received_in.set(descriptor, buffer);
        }
    }

    /// Every frame the card has handed over, to `pass` - a frame in
    /// merged buffers (K228 step 3) joined first; each buffer offered
    /// again once its bytes are passed on or kept.
    fn take_received(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        let mut offered = false;
        while let Some((descriptor, length)) = self.receive.take_used() {
            let buffer = self.received_in.get(descriptor);
            let length = (length as usize).min(BUFFER);
            // SAFETY: a receive buffer, inside the DMA memory; the card
            // handed it back and does not touch it until it is offered
            // again, below.
            let filled = unsafe { core::slice::from_raw_parts_mut(self.memory.add(RECEIVE_AREA + buffer * BUFFER), length) };
            match self.joiner.feed(filled, &mut self.joined) {
                // One buffer, one frame: as it is, after virtio's note
                // (`feed` saw that it is at least that long).
                Step::Single => {
                    let (note, frame) = filled.split_at_mut(self.header);
                    let checked = checked(self.accepted, note, frame);
                    pass(Some(frame), checked);
                }
                // Joined: its first buffer's note says what it is.
                Step::Joined(length) => {
                    let mut note = [0u8; HEADER_SIZE_MODERN];
                    note[..self.joiner.note().len()].copy_from_slice(self.joiner.note());
                    let frame = &mut self.joined[..length];
                    let checked = checked(self.accepted, &note[..self.header], frame);
                    pass(Some(frame), checked);
                }
                Step::More => {}
                // Shorter than the note, too long, or more buffers than
                // there are: no frame.
                Step::Dropped => pass(None, false),
            }
            self.offer(buffer);
            offered = true;
        }
        taaj::device::check_queue("nic", "receive", &self.receive);
        if offered {
            self.registers.notify(QUEUE_RECEIVE);
        }
    }

    /// True if every transmit buffer is still in the card's hands -
    /// and then the card has been asked to say when one comes back.
    /// (Asked first and looked at after: a buffer handed back between
    /// the two would otherwise be one nobody is told about.)
    fn transmit_full(&mut self) -> bool {
        if self.room() {
            return false;
        }
        self.transmit.quiet(false);
        self.take_sent();
        if self.room() {
            self.transmit.quiet(true);
            return false;
        }
        true
    }

    /// Whether the next frame, whatever it is, has the buffers it needs:
    /// one, or with TSO (K58) as many as the longest segment takes.
    fn room(&self) -> bool {
        let needed = if self.accepted & net::FEATURE_HOST_TSO4 != 0 { BUFFERS_PER_FRAME } else { 1 };
        self.transmit_free.free() >= needed
    }

    /// Takes back the transmit buffers the card has finished with.
    fn take_sent(&mut self) {
        let was_full = !self.room();
        while let Some((descriptor, _)) = self.transmit.take_used() {
            if let Some(held) = self.sent_in.0.get_mut(descriptor as usize) {
                self.transmit_free.give(core::mem::take(held));
            }
        }
        taaj::device::check_queue("nic", "transmit", &self.transmit);
        if was_full && self.room() {
            self.transmit.quiet(true);
        }
    }

    /// Puts `frame` on the wire, with a HINT for the card (K58) if
    /// there is one. False if the card has no room.
    fn send(&mut self, frame: &[u8], hint: Option<nic::Hint>) -> bool {
        self.take_sent();
        // On the wire a frame is at least WIRE_MIN bytes: a shorter one
        // is filled up with zeroes.
        let length = frame.len().max(nic::WIRE_MIN);
        let header = self.header;
        let total = header + length;
        let needed = total.div_ceil(BUFFER);
        if needed > BUFFERS_PER_FRAME {
            return false;
        }
        // The note in front (K58): the checksum the card is to finish,
        // and the segment it is to cut up - TCP over IPv4, its headers
        // ending where its data begins (`checksum_start` and the TCP
        // header's length).
        let mut note = [0u8; HEADER_SIZE_MODERN];
        if let Some(hint) = hint {
            note[net::HEADER_FLAGS] = net::FLAG_NEEDS_CSUM;
            note[net::HEADER_CSUM_START..][..2].copy_from_slice(&hint.checksum_start.to_le_bytes());
            note[net::HEADER_CSUM_OFFSET..][..2].copy_from_slice(&hint.checksum_offset.to_le_bytes());
            if hint.segment != 0 {
                let start = usize::from(hint.checksum_start);
                let tcp_header = frame.get(start + 12).map_or(0, |&byte| usize::from(byte >> 4) * 4);
                note[net::HEADER_GSO_TYPE] = net::GSO_TCPV4;
                note[net::HEADER_HDR_LEN..][..2].copy_from_slice(&((start + tcp_header) as u16).to_le_bytes());
                note[net::HEADER_GSO_SIZE..][..2].copy_from_slice(&hint.segment.to_le_bytes());
            }
        }
        // The note and the frame, across as many buffers as it takes:
        // one run of them side by side - one descriptor - when there is
        // one, else the free runs chained (K228 step 2).
        let mut runs = [Run::default(); BUFFERS_PER_FRAME];
        let Some((found, held)) = self.transmit_free.take(needed, &mut runs) else {
            return false;
        };
        let mut buffers = [Buffer { physical: 0, length: 0, device_writes: false }; BUFFERS_PER_FRAME];
        let mut from = 0;
        for (run, chunk) in runs[..found].iter().zip(buffers.iter_mut()) {
            let size = (run.count * BUFFER).min(total - from);
            let offset = TRANSMIT_AREA + run.first * BUFFER;
            // SAFETY: transmit buffers side by side, inside the DMA memory
            // (`run.first + run.count <= TRANSMIT_BUFFERS`), not in the
            // card's hands (`take` gave them only if free). Volatile is
            // not needed: the card reads them only after the notify below.
            unsafe {
                let at = self.memory.add(offset);
                at.write_bytes(0, size);
                let end = from + size;
                // The note's part of this run...
                if from < header {
                    let count = header.min(end) - from;
                    at.copy_from_nonoverlapping(note[from..].as_ptr(), count);
                }
                // ...and the frame's (what is past it is padding: zeroes).
                let (first, last) = (from.max(header) - header, end.saturating_sub(header).min(frame.len()));
                if last > first {
                    at.add(header + first - from).copy_from_nonoverlapping(frame[first..].as_ptr(), last - first);
                }
            }
            *chunk = Buffer { physical: self.physical + offset as u64, length: size as u32, device_writes: false };
            from += size;
        }
        let Some(descriptor) = self.transmit.submit(&buffers[..found]) else {
            // No descriptors for it: the buffers are not the card's.
            self.transmit_free.give(held);
            return false;
        };
        if let Some(slot) = self.sent_in.0.get_mut(descriptor as usize) {
            *slot = held;
        }
        self.registers.notify(QUEUE_TRANSMIT);
        true
    }
}

/// Whether a frame received was checked (K58), from its note's flags:
/// by the card, or - from another guest of the same host, or a segment
/// the host joined - its checksum still to be finished, here, which
/// makes it checked too.
fn checked(accepted: u32, note: &[u8], frame: &mut [u8]) -> bool {
    if accepted & net::FEATURE_GUEST_CSUM == 0 {
        return false;
    }
    let flags = note.first().copied().unwrap_or(0);
    match note.get(net::HEADER_CSUM_START..net::HEADER_CSUM_OFFSET + 2) {
        Some(&[a, b, c, d]) if flags & net::FLAG_NEEDS_CSUM != 0 => {
            let hint = nic::Hint { checksum_start: u16::from_le_bytes([a, b]), checksum_offset: u16::from_le_bytes([c, d]), segment: 0 };
            hint.finish(frame)
        }
        _ => flags & net::FLAG_DATA_VALID != 0,
    }
}

impl nic_service::Card for Card {
    fn address(&self) -> [u8; nic::ADDRESS] {
        self.address
    }

    /// Read once, at start: the card's status is not watched.
    /// Read from the card each time (K32): a cable pulled out shows at
    /// once, where the card says (STATUS accepted).
    fn link_up(&mut self) -> bool {
        let status = u16::from(self.registers.config(net::CONFIG_STATUS)) | u16::from(self.registers.config(net::CONFIG_STATUS + 1)) << 8;
        self.link_up = net::link_up(self.accepted, status);
        self.link_up
    }

    fn receive(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool)) {
        self.take_received(pass);
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        Card::send(self, frame, None)
    }

    fn offloads(&self) -> u8 {
        let mut offloads = 0;
        if self.accepted & net::FEATURE_CSUM != 0 {
            offloads |= nic::OFFLOAD_CHECKSUM;
        }
        if self.accepted & net::FEATURE_GUEST_CSUM != 0 {
            offloads |= nic::OFFLOAD_CHECKED;
        }
        if self.accepted & net::FEATURE_HOST_TSO4 != 0 {
            // Segments of up to SEGMENTED_LARGE through the rings (K228
            // step 2): BUFFERS_PER_FRAME holds one.
            offloads |= nic::OFFLOAD_SEGMENT | nic::OFFLOAD_SEGMENT_LARGE;
        }
        // Segments the host joined, up to JOINED_MAX (K228 step 3).
        if self.accepted & net::FEATURE_GUEST_TSO4 != 0 {
            offloads |= nic::OFFLOAD_JOINED;
        }
        offloads
    }

    /// The card does it (K58) - as far as it was agreed to.
    fn send_hinted(&mut self, frame: &[u8], hint: nic::Hint) -> bool {
        let segmenting = hint.segment != 0;
        if self.accepted & net::FEATURE_CSUM == 0 || (segmenting && self.accepted & net::FEATURE_HOST_TSO4 == 0) {
            return false;
        }
        if !segmenting && frame.len() > nic::FRAME_MAX {
            return false;
        }
        Card::send(self, frame, Some(hint))
    }

    fn take_sent(&mut self) {
        Card::take_sent(self);
    }

    fn transmit_full(&mut self) -> bool {
        Card::transmit_full(self)
    }

    fn interrupt_seen(&mut self) {
        self.registers.interrupt_seen();
    }

    /// NEEDS_RESET (virtio-reset-1): the card found an error in what it
    /// was given and stopped its queues; nothing it holds will come back.
    /// A legacy card has no such bit and never sets it: it is only busy.
    fn gone_wrong(&mut self) -> Option<&'static str> {
        virtio::modern::needs_reset(self.registers.status()).then_some("it says it needs a reset (it found an error in what it was given, and stopped)")
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[nic] cannot map {what}: {error:?}");
        4
    })
}

/// How a PCI card interrupts, for its line in the log (K79).
fn interrupts(interrupt: Option<Handle>, transmit_vector: u16) -> &'static str {
    match (interrupt, transmit_vector) {
        (None, _) => "polled",
        (Some(_), 0) => "MSI-X interrupts, one entry for both queues",
        (Some(_), _) => "MSI-X interrupts, receive on entry 0 and transmit on entry 1 (each entry's line on CPU (entry, round the CPUs))",
    }
}

/// The description is a PCI device's: its registers are I/O ports.
#[cfg(target_arch = "x86_64")]
fn start_on_pci(info: &PciDeviceInfo, ports: Handle, dma: Handle, interrupt: Option<Handle>, transmit_vector: &mut u16) -> Result<Card, i64> {
    if info.dma_size < DMA_NEEDED {
        println!("[nic] no usable device description");
        return Err(2);
    }
    if taaj::ioports_enable(ports).is_err() {
        return Err(3);
    }
    let memory = map(dma, "the DMA memory")?;
    let card = Card::start(info, memory, transmit_vector).map_err(|why| {
        println!("[nic] the card would not start: {why}");
        5
    })?;
    println!(
        "[nic] virtio network card at {:02x}:{:02x}.{}: address {}, link {}, queues of {} and {}, {}",
        info.bus,
        info.device,
        info.function,
        Address(card.address),
        if card.link_up { "up" } else { "down" },
        card.receive.size(),
        card.transmit.size(),
        interrupts(interrupt, *transmit_vector)
    );
    Ok(card)
}

/// No PCI bus on this CPU's machines so far.
#[cfg(not(target_arch = "x86_64"))]
fn start_on_pci(_: &PciDeviceInfo, _: Handle, _: Handle, _: Option<Handle>, _: &mut u16) -> Result<Card, i64> {
    println!("[nic] a PCI device, which this build cannot drive");
    Err(2)
}

/// A modern virtio card on a PCI bus (K81): its structures in the BAR
/// `registers` maps (`structures` says where).
fn start_modern_on_pci(info: &PciDeviceInfo, structures: &Structures, bar: u8, registers: Handle, dma: Handle, interrupt: &mut Option<Handle>, transmit_vector: &mut u16) -> Result<Card, i64> {
    // Where the BAR begins in the mapping, and how much of it there is:
    // asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize; // the mapping starts on a page of the kernel's size (K205)
    let mapped = taaj::memory_size(registers).unwrap_or(0);
    let size = info.registers_size.min(mapped.saturating_sub(offset as u64));
    if info.dma_size < DMA_NEEDED || !info.registers_in_memory() || size == 0 {
        println!("[nic] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the card's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // MSI-X, its pin, or polled (K14, nic-pin-1). On its pin the ISR
    // must be read to let it down, where its own capability says -
    // never a layout assumed. If it cannot be, the pin would stay up:
    // let it go, and poll.
    let wiring = structures.wiring(interrupt.is_some(), info.msix, bar, size);
    if let Wiring::Unreadable(why) = wiring {
        println!("[nic] not on its pin: {why} - polled");
        if let Some(line) = interrupt.take() {
            let _ = taaj::close(line);
        }
    }
    // SAFETY: the BAR, `size` bytes from `offset` in the mapping; the
    // DMA memory `info` describes.
    let card = unsafe { Card::start_modern(info, structures, page.add(offset), size, memory, wiring, transmit_vector) }.map_err(|why| {
        println!("[nic] the card would not start: {why}");
        5
    })?;
    println!(
        "[nic] virtio network card at {:02x}:{:02x}.{}, the modern interface: address {}, link {}, queues of {} and {}, {}",
        info.bus,
        info.device,
        info.function,
        Address(card.address),
        if card.link_up { "up" } else { "down" },
        card.receive.size(),
        card.transmit.size(),
        if wiring == Wiring::Msix { interrupts(*interrupt, *transmit_vector) } else { interrupts_without_msix(*interrupt) }
    );
    Ok(card)
}

/// How a modern PCI card without MSI-X interrupts, for its line in the
/// log (nic-pin-1).
fn interrupts_without_msix(interrupt: Option<Handle>) -> &'static str {
    if interrupt.is_some() { "its pin's interrupts (wired)" } else { "polled" }
}

/// The description is of a device in memory.
fn start_in_memory(info: &MmioDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Card, i64> {
    // What must hold for the register accesses to be inside what gets
    // mapped: asked of the kernel, not taken from the description.
    let end = info.offset_in_page(taaj::page_size()) as u64 + u64::from(info.registers_size);
    let fits = taaj::memory_size(registers).is_ok_and(|size| end <= size);
    if info.dma_size < DMA_NEEDED || u64::from(info.registers_size) < u64::from(mmio::CONFIG) + 8 || !fits {
        println!("[nic] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the card's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above); the registers begin
    // on a multiple of four, as the cast needs, or the device is not
    // one - which `start_mapped` finds out from the magic number.
    let card = unsafe {
        let registers = page.add(info.offset_in_page(taaj::page_size())).cast::<u32>();
        if !registers.is_aligned() {
            println!("[nic] no usable device description");
            return Err(2);
        }
        Card::start_mapped(info, registers, memory)
    }
    .map_err(|why| {
        println!("[nic] the card would not start: {why}");
        5
    })?;
    println!(
        "[nic] virtio network card at {:#x}{}: address {}, link {}, queues of {} and {}, {}",
        info.registers,
        // The header's size says which interface it speaks (K81).
        if card.header == HEADER_SIZE_MODERN { ", the modern interface" } else { "" },
        Address(card.address),
        if card.link_up { "up" } else { "down" },
        card.receive.size(),
        card.transmit.size(),
        if interrupt.is_some() { "interrupts" } else { "polled" }
    );
    Ok(card)
}

/// On a channel (k172-4): the command scratch area and the indicators,
/// at the end of the receive queue's area - which the queue does not
/// reach: its room is given as CHANNEL_SCRATCH (1024 entries, the most
/// a card asks, take 28 KiB with the legacy alignment).
const CHANNEL_SCRATCH: usize = RECEIVE_QUEUE + QUEUE_AREA - 0x200;
const CHANNEL_INDICATORS: usize = RECEIVE_QUEUE + QUEUE_AREA - 8;
const _: () = assert!(CHANNEL_SCRATCH + virtio::ccw::DATA_MAX <= CHANNEL_INDICATORS);

/// The description is of a virtio-ccw card (s390x, k172-4), as blk's
/// `start_on_channel`: set up with channel commands (`virtio::ccw`) at
/// revision 1 - the modern interface's queues and header.
fn start_on_channel(info: &MmioDeviceInfo, handle: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Card, i64> {
    if info.dma_size < DMA_NEEDED {
        println!("[nic] no usable device description");
        return Err(2);
    }
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: the DMA memory's queue areas, not yet the card's.
    unsafe {
        memory.write_bytes(0, RECEIVE_AREA);
    }
    let mut channel = taaj::device::Subchannel { handle, interrupt, memory: dma, mapped: memory, scratch: CHANNEL_SCRATCH as u32 };
    let indicators = interrupt.map(|_| info.dma_physical + CHANNEL_INDICATORS as u64);
    let mut ccw = virtio::ccw::Ccw::new(&mut channel, indicators);
    // SAFETY: the DMA memory, mapped, at dma_physical for the card.
    let queues = unsafe { Card::modern_queues_in(&mut ccw, memory, info.dma_physical, CHANNEL_SCRATCH - RECEIVE_QUEUE) };
    // A command refused is the better reason: start's own follows from it.
    let queues = match ccw.failed() {
        Some(why) => Err(why),
        None => queues,
    };
    let (receive, transmit, accepted) = queues.map_err(|why| {
        println!("[nic] the card would not start: {why}");
        5
    })?;
    let mut config = [0u8; CHANNEL_CONFIG];
    ccw.read_config(&mut config).map_err(|why| {
        println!("[nic] the card's configuration: {why}");
        5
    })?;
    // SAFETY: inside the DMA memory, 8-aligned.
    let indicators = unsafe { memory.add(CHANNEL_INDICATORS).cast() };
    let registers = Registers::Channel { device: handle, indicators, config };
    let card = Card::finish(registers, receive, transmit, memory, info.dma_physical, accepted, HEADER_SIZE_MODERN);
    println!(
        "[nic] virtio network card on subchannel {:#x} (device 0.0.{:04x}), revision 1: address {}, link {}, queues of {} and {}, {}",
        info.registers,
        info.registers_size,
        Address(card.address),
        if card.link_up { "up" } else { "down" },
        card.receive.size(),
        card.transmit.size(),
        if interrupt.is_some() { "interrupts" } else { "polled" }
    );
    Ok(card)
}

/// Whether this CPU has no instructions for I/O ports (K167: PCI on
/// AArch64): a transitional virtio card - legacy ports and the modern
/// structures both - is then driven the modern way, through memory.
const NO_PORTS: bool = cfg!(not(target_arch = "x86_64"));

fn main() -> i64 {
    // The device's handle (K75: its registers and interrupt are asked
    // of it), its DMA memory (init's), its description, and requests.
    let (Some(handle), Some(dma), Some(device), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[nic] started without its device");
        return 1;
    };

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let described = match taaj::receive(device, &mut message, &mut []) {
        Ok((n, _)) => &message[..n],
        Err(_) => &[],
    };
    // Which kind of device: the two descriptions differ in length. A
    // legacy virtio card: its ports in BAR 0, MSI-X or no interrupt.
    let mut interrupt = None;
    // The transmit queue's MSI-X entry (K79): 1, a line of its own on
    // the next CPU, when the kernel gives one; else 0, shared with
    // receive. Without MSI-X the card is polled, as before.
    let mut transmit_line = None;
    let mut transmit_vector = 0u16;
    let mut second = |line: Option<Handle>, msix: bool| {
        // Only an MSI-X card has a second entry (K79): a pin is one line.
        if line.is_some() && msix {
            if let Ok(more) = taaj::device::interrupt_entry(handle, 1) {
                transmit_line = Some(more);
                transmit_vector = 1;
            }
        }
    };
    let started = if let Some(mut info) = PciDeviceInfo::from_bytes(described).filter(|info| info.device_id == modern::PCI_DEVICE_NETWORK || (NO_PORTS && info.device_id == virtio::PCI_DEVICE_NETWORK)) {
        // A modern one (K81): its structures, from its capability list,
        // in one BAR - its interrupt MSI-X, else its pin (K14, nic-pin-1:
        // only if its ISR structure is in that BAR too - `wiring`), else
        // none.
        let read = |at: u8| taaj::device::config_read(handle, u64::from(at), 1).map_or(0, |byte| byte as u8);
        match modern::structures(read).map(|found| (found, found.main_bar())) {
            Ok((structures, Some(bar))) => match taaj::device::claim_pci(handle, &mut info, u64::from(bar), &[abi::device::MSIX, abi::device::WIRED], "nic") {
                Ok((registers, line)) => {
                    interrupt = line;
                    second(line, info.msix);
                    start_modern_on_pci(&info, &structures, bar, registers, dma, &mut interrupt, &mut transmit_vector)
                }
                Err(error) => {
                    println!("[nic] the card's registers or interrupt: {error:?}");
                    Err(2)
                }
            },
            Ok((_, None)) => {
                println!("[nic] the card's structures are in more than one BAR: not driven yet");
                Err(2)
            }
            Err(missing) => {
                println!("[nic] not a modern virtio card: {missing:?}");
                Err(2)
            }
        }
    } else if let Some(mut info) = PciDeviceInfo::from_bytes(described) {
        match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSIX], "nic") {
            Ok((ports, line)) => {
                interrupt = line;
                second(line, info.msix);
                start_on_pci(&info, ports, dma, interrupt, &mut transmit_vector)
            }
            Err(error) => {
                println!("[nic] the card's ports or interrupt: {error:?}");
                Err(2)
            }
        }
    } else if let Some(info) = MmioDeviceInfo::from_bytes(described).filter(|info| info.version == MmioDeviceInfo::VERSION_CHANNEL) {
        // On a channel (s390x): commands, not registers (k172-4).
        match taaj::device::claim_channel(handle, &info, "nic") {
            Ok(line) => {
                interrupt = line;
                start_on_channel(&info, handle, dma, interrupt)
            }
            Err(error) => {
                println!("[nic] the card's interrupt: {error:?}");
                Err(2)
            }
        }
    } else if let Some(info) = MmioDeviceInfo::from_bytes(described) {
        match taaj::device::claim_mmio(handle, &info, "nic") {
            Ok((registers, line)) => {
                interrupt = line;
                start_in_memory(&info, registers, dma, interrupt)
            }
            Err(error) => {
                println!("[nic] the card's registers or interrupt: {error:?}");
                Err(2)
            }
        }
    } else {
        println!("[nic] no usable device description");
        Err(2)
    };
    let mut card = match started {
        Ok(card) => card,
        Err(code) => return code,
    };
    // A card whose DMA does not see the CPUs' caches (K164): both queues
    // and every frame's buffer synced around each use.
    if taaj::device::sync_queues(handle, dma, card.memory, card.physical, &mut [&mut card.receive, &mut card.transmit]) {
        println!("[nic] its DMA does not see the caches: memory synced around every frame (K164)");
    }
    // The lines the card raises: the transmit entry's only if the card
    // took it (a refused one is closed - never raised).
    let mut lines = [0 as Handle; 2];
    let mut count = 0;
    if let Some(line) = interrupt {
        lines[0] = line;
        count = 1;
    }
    match transmit_line {
        Some(line) if transmit_vector == 1 => {
            lines[count] = line;
            count += 1;
        }
        Some(line) => {
            println!("[nic] the card refused a second MSI-X entry: both queues on one");
            let _ = taaj::close(line);
        }
        None => {}
    }
    let code = nic_service::serve_lines(&mut card, "nic", requests, &lines[..count]);
    // Reset before ending (virtio-reset-1, as blk's virtio-zero-1): a
    // card left running keeps its queues in memory and looks at them
    // when QEMU starts another device. (A driver that ends any other way
    // is reset by the kernel on a virtio place in memory, and loses its
    // bus mastering on PCI - K77.)
    card.registers.reset();
    code
}
