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
//! A card with several queue pairs (VIRTIO_NET_F_MQ, K228 step 4) gets up
//! to PAIRS_MOST of them: pair 0 in the DMA memory init gives, each
//! further pair - the same layout - in DMA memory of its own, asked of
//! the device here, and the control queue in a little more. Each queue
//! interrupts on an MSI-X entry of its own where there are entries
//! enough (`virtio::multiqueue::vector`); the control queue's
//! VQ_PAIRS_SET turns the pairs on. A frame goes out on its connection's
//! pair (`virtio::multiqueue::pair_for_frame`), and the card steers that
//! connection's frames back to the same pair; frames are taken from
//! every pair. One thread serves them all for now: it is K203's threads,
//! one per pair, that will put a CPU on each. Without MQ, without MSI-X,
//! on a card that does not see the caches (K164: one DMA memory is
//! synced), when memory or the command is refused: one pair, as before.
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
use virtio::multiqueue;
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
/// The most queue pairs taken (K228 step 4): each further one is
/// DMA_NEEDED more DMA memory of the device's budget
/// (abi::device::op::DMA_DEVICE_PAGES_MAX, which a restarted driver asks
/// of again), and two more MSI-X entries.
const PAIRS_MOST: u16 = 4;
/// The queues whose notify registers are kept (a modern card): every
/// pair's, then the control queue's.
const NOTIFIED: usize = 2 * PAIRS_MOST as usize + 1;
/// The control queue's memory: its queue, then the command (4 bytes for
/// VQ_PAIRS_SET, 309 for RSS_CONFIG - K228, k228-rest-1) and the card's
/// answer (1).
const CONTROL_COMMAND: usize = QUEUE_AREA;
const CONTROL_COMMAND_MAX: usize = 1024;
const CONTROL_ANSWER: usize = QUEUE_AREA + CONTROL_COMMAND_MAX;
const CONTROL_NEEDED: usize = QUEUE_AREA + 4096;
const _: () = assert!(CONTROL_ANSWER < CONTROL_NEEDED);
/// How long the card has to answer the control command: ticks.
const CONTROL_WAIT: u32 = 100;
/// Frames put in a transmit queue before the card is told of them
/// (net-fast-1): told once a batch - when the service has sent what it
/// had (`Card::kick`) - or every this many on the way, so that the card
/// starts on a long batch while the rest is copied. Each doorbell is an
/// exit to the hypervisor: one a frame was 45% of the CPUs' time in TCP
/// out (net-fast-1's profile). Linux's virtio-net does the same
/// (`xmit_more`: the doorbell after the last packet of a batch).
const KICK_AFTER: u16 = 32;

// A frame and its note fit a buffer.
// Each transmit buffer is a slot of `transmit_free` (at most SLOTS_MAX).
const _: () = assert!(TRANSMIT_BUFFERS <= slots::SLOTS_MAX && TRANSMIT_BUFFERS >= BUFFERS_PER_FRAME);
// The longest segment, its note and its buffers as one descriptor: a
// descriptor's length is a u32.
const _: () = assert!(BUFFERS_PER_FRAME * BUFFER <= u32::MAX as usize);
// A line for every queue of every pair fits the service's wait.
const _: () = assert!(2 * PAIRS_MOST as usize <= nic_service::LINES_MOST && NOTIFIED == 2 * PAIRS_MOST as usize + 1);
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
    /// `notify`: each pair's queues', then the control queue's (K228
    /// step 4; null for a queue not set up).
    Modern { notify: [*mut u16; NOTIFIED], config: *mut u8, isr: Option<*mut u8>, status: *mut u8 },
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
            // A queue past the pairs' is the control queue.
            Registers::Modern { notify, .. } => {
                let register = notify[usize::from(queue).min(NOTIFIED - 1)];
                if !register.is_null() {
                    // SAFETY: the queue's own notify register, inside the
                    // notify area (checked in `start_modern`); told which
                    // queue by the value.
                    unsafe { register.write_volatile(queue.to_le()) }
                }
            }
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

/// DMA memory: where it is mapped here, and where it is for the card.
#[derive(Clone, Copy)]
struct Area {
    memory: *mut u8,
    physical: u64,
}

impl Area {
    /// `bytes` more DMA memory for the device (K228 step 4: a further
    /// pair's, or the control queue's), mapped: None if refused - the
    /// device's budget spent, or no contiguous memory left.
    fn ask(handle: Handle, bytes: usize) -> Option<Area> {
        let pages = (bytes as u64).div_ceil(taaj::page_size());
        let (memory, physical) = taaj::device::dma(handle, pages).ok()?;
        match taaj::memory_map(memory, true) {
            Ok(mapped) => Some(Area { memory: mapped, physical }),
            Err(_) => {
                let _ = taaj::close(memory);
                None
            }
        }
    }
}

/// One receive queue and one transmit queue (K228 step 4: a card has up
/// to PAIRS_MOST), in their own DMA memory laid out as the file's
/// header says, and what is kept about their buffers.
struct Pair {
    /// Its number: its queues are 2 x number and 2 x number + 1.
    number: u16,
    receive: Queue,
    transmit: Queue,
    received_in: Carried,
    sent_in: Sent,
    /// Transmit buffers not in the card's hands (K228 step 2: taken in
    /// runs, side by side where they can be).
    transmit_free: Slots,
    area: Area,
    /// A frame received in several buffers (K228 step 3), as they come
    /// back, and the room it is joined in (JOINED_MAX bytes, on the heap:
    /// not on a stack, nor moved with the card).
    joiner: Joiner,
    joined: alloc::boxed::Box<[u8]>,
    /// Frames put in the transmit queue that the card has not been told
    /// of yet (net-fast-1: `kick`).
    unkicked: u16,
}

impl Pair {
    fn new(number: u16, receive: Queue, transmit: Queue, area: Area, header: usize, merged: bool) -> Pair {
        Pair {
            number,
            receive,
            transmit,
            received_in: Carried([0; DESCRIPTORS_MAX]),
            sent_in: Sent([Mask::EMPTY; DESCRIPTORS_MAX]),
            transmit_free: Slots::new(TRANSMIT_BUFFERS),
            area,
            joiner: Joiner::new(header, merged, RECEIVE_BUFFERS as u16),
            joined: alloc::vec![0u8; nic::JOINED_MAX].into_boxed_slice(),
            unkicked: 0,
        }
    }

    fn receive_queue(&self) -> u16 {
        multiqueue::receive_queue(self.number)
    }

    fn transmit_queue(&self) -> u16 {
        multiqueue::transmit_queue(self.number)
    }

    /// Offers the card receive buffer `buffer`, empty. (Not notified
    /// here: several are offered at a time.)
    fn offer(&mut self, buffer: usize) {
        let offered = Buffer { physical: self.area.physical + (RECEIVE_AREA + buffer * BUFFER) as u64, length: BUFFER as u32, device_writes: true };
        if let Some(descriptor) = self.receive.submit(&[offered]) {
            self.received_in.set(descriptor, buffer);
        }
    }

    /// Every frame the card has handed over on this pair, to `pass` - a
    /// frame in merged buffers (K228 step 3) joined first; each buffer
    /// offered again once its bytes are passed on or kept.
    /// True if the card handed any buffer back.
    fn take_received(&mut self, registers: Registers, accepted: u32, header: usize, pass: &mut dyn FnMut(Option<&[u8]>, bool)) -> bool {
        let mut offered = false;
        while let Some((descriptor, length)) = self.receive.take_used() {
            let buffer = self.received_in.get(descriptor);
            let length = (length as usize).min(BUFFER);
            // SAFETY: a receive buffer, inside the pair's DMA memory; the
            // card handed it back and does not touch it until it is
            // offered again, below.
            let filled = unsafe { core::slice::from_raw_parts_mut(self.area.memory.add(RECEIVE_AREA + buffer * BUFFER), length) };
            match self.joiner.feed(filled, &mut self.joined) {
                // One buffer, one frame: as it is, after virtio's note
                // (`feed` saw that it is at least that long).
                Step::Single => {
                    let (note, frame) = filled.split_at_mut(header);
                    let checked = checked(accepted, note, frame);
                    pass(Some(frame), checked);
                }
                // Joined: its first buffer's note says what it is.
                Step::Joined(length) => {
                    let mut note = [0u8; HEADER_SIZE_MODERN];
                    note[..self.joiner.note().len()].copy_from_slice(self.joiner.note());
                    let frame = &mut self.joined[..length];
                    let checked = checked(accepted, &note[..header], frame);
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
        // With the event index (net-fast-1), only if the card asked: it
        // ran short of buffers and is waiting for more. Without, always.
        if offered && self.receive.should_notify() {
            registers.notify(self.receive_queue());
        }
        offered
    }

    /// Tells the card of the frames put in the transmit queue since the
    /// last time (net-fast-1) - with the event index, only if it asked:
    /// a card still sending looks at the queue again by itself.
    fn kick(&mut self, registers: Registers) {
        if self.unkicked == 0 {
            return;
        }
        self.unkicked = 0;
        if self.transmit.should_notify() {
            registers.notify(self.transmit_queue());
        }
    }

    /// Whether the next frame, whatever it is, has the buffers it needs:
    /// one, or with TSO (K58) as many as the longest segment takes.
    fn room(&self, accepted: u32) -> bool {
        let needed = if accepted & net::FEATURE_HOST_TSO4 != 0 { BUFFERS_PER_FRAME } else { 1 };
        self.transmit_free.free() >= needed
    }

    /// Takes back the transmit buffers the card has finished with.
    fn take_sent(&mut self, accepted: u32) {
        let was_full = !self.room(accepted);
        while let Some((descriptor, _)) = self.transmit.take_used() {
            if let Some(held) = self.sent_in.0.get_mut(descriptor as usize) {
                self.transmit_free.give(core::mem::take(held));
            }
        }
        taaj::device::check_queue("nic", "transmit", &self.transmit);
        if was_full && self.room(accepted) {
            self.transmit.quiet(true);
        }
    }

    /// True if this pair has no room for the next frame - and then the
    /// card has been asked to say when a buffer comes back. (Asked first
    /// and looked at after: a buffer handed back between the two would
    /// otherwise be one nobody is told about.)
    fn transmit_full(&mut self, registers: Registers, accepted: u32) -> bool {
        if self.room(accepted) {
            return false;
        }
        // Full: the card told of every frame in the queue, so that it
        // sends them while the driver waits for room (with TSO a few
        // long frames fill the queue before KICK_AFTER is reached).
        self.kick(registers);
        self.transmit.quiet(false);
        self.take_sent(accepted);
        if self.room(accepted) {
            self.transmit.quiet(true);
            return false;
        }
        true
    }

    /// Puts `frame` on the wire through this pair, with a HINT for the
    /// card (K58) if there is one. False if the pair has no room.
    fn send(&mut self, registers: Registers, accepted: u32, header: usize, frame: Source<'_>, hint: Option<nic::Hint>) -> bool {
        self.take_sent(accepted);
        // On the wire a frame is at least WIRE_MIN bytes: a shorter one
        // is filled up with zeroes.
        let length = frame.len().max(nic::WIRE_MIN);
        let total = header + length;
        let needed = total.div_ceil(BUFFER);
        if needed > BUFFERS_PER_FRAME {
            return false;
        }
        // The note in front (K58): the checksum the card is to finish,
        // and the segment it is to cut up - TCP over IPv4, its headers
        // ending where its data begins (`checksum_start` and the TCP
        // header's length).
        // The note and the frame, across as many buffers as it takes:
        // one run of them side by side - one descriptor - when there is
        // one, else the free runs chained (K228 step 2).
        let mut runs = [Run::default(); BUFFERS_PER_FRAME];
        let Some((found, held)) = self.transmit_free.take(needed, &mut runs) else {
            return false;
        };
        // The note in front (K58), written into the first buffer after
        // the frame is copied (below): what it says of the frame's TCP
        // header is read from that copy - the frame may be the client's
        // ring, which it could change between a look and the copy (K228
        // step 2: frames come straight from the ring now).
        let mut note = [0u8; HEADER_SIZE_MODERN];
        let segment_at = match hint {
            Some(hint) => {
                note[net::HEADER_FLAGS] = net::FLAG_NEEDS_CSUM;
                note[net::HEADER_CSUM_START..][..2].copy_from_slice(&hint.checksum_start.to_le_bytes());
                note[net::HEADER_CSUM_OFFSET..][..2].copy_from_slice(&hint.checksum_offset.to_le_bytes());
                if hint.segment != 0 {
                    note[net::HEADER_GSO_TYPE] = net::GSO_TCPV4;
                    note[net::HEADER_GSO_SIZE..][..2].copy_from_slice(&hint.segment.to_le_bytes());
                }
                (hint.segment != 0).then_some(usize::from(hint.checksum_start))
            }
            None => None,
        };
        let mut buffers = [Buffer { physical: 0, length: 0, device_writes: false }; BUFFERS_PER_FRAME];
        let mut from = 0;
        for (run, chunk) in runs[..found].iter().zip(buffers.iter_mut()) {
            let size = (run.count * BUFFER).min(total - from);
            let offset = TRANSMIT_AREA + run.first * BUFFER;
            // SAFETY: transmit buffers side by side, inside the pair's DMA
            // memory (`run.first + run.count <= TRANSMIT_BUFFERS`), not in
            // the card's hands (`take` gave them only if free). Volatile
            // is not needed: the card reads them only after the notify
            // below.
            unsafe {
                let at = self.area.memory.add(offset);
                let end = from + size;
                // The frame's part of this run (the note's is written
                // after, below).
                let (first, last) = (from.max(header) - header, end.saturating_sub(header).min(frame.len()));
                if last > first {
                    frame.copy_to_raw(first, at.add(header + first - from), last - first);
                }
                // What is past the frame is padding: zeroes - only that
                // part zeroed (net-fast-1: every byte was, before the
                // copy wrote over it, a second pass over every frame).
                let padding = (header + frame.len()).max(from);
                if end > padding {
                    at.add(padding - from).write_bytes(0, end - padding);
                }
            }
            *chunk = Buffer { physical: self.area.physical + offset as u64, length: size as u32, device_writes: false };
            from += size;
        }
        // The segment's headers end where its TCP header says, in the copy
        // (the first run: the TCP header's length byte is within the
        // first buffer, `checksum_start` being an IP header's end).
        if let Some(start) = segment_at {
            let first = TRANSMIT_AREA + runs[0].first * BUFFER;
            let at = header + start + 12;
            // SAFETY: inside the first run (at < BUFFER, checked), written
            // above, not the card's until the notify below.
            let byte = if at < (runs[0].count * BUFFER).min(total) && start + 12 < frame.len() { unsafe { self.area.memory.add(first + at).read() } } else { 0 };
            let tcp_header = usize::from(byte >> 4) * 4;
            note[net::HEADER_HDR_LEN..][..2].copy_from_slice(&((start + tcp_header) as u16).to_le_bytes());
        }
        // SAFETY: the note's bytes at the start of the first run, inside
        // the pair's DMA memory, not the card's until the notify below.
        unsafe { self.area.memory.add(TRANSMIT_AREA + runs[0].first * BUFFER).copy_from_nonoverlapping(note.as_ptr(), header.min(runs[0].count * BUFFER)) };
        let Some(descriptor) = self.transmit.submit(&buffers[..found]) else {
            // No descriptors for it: the buffers are not the card's.
            self.transmit_free.give(held);
            return false;
        };
        if let Some(slot) = self.sent_in.0.get_mut(descriptor as usize) {
            *slot = held;
        }
        // The card is told at the batch's end (`Card::kick`), or now if
        // the batch is long (net-fast-1).
        self.unkicked += 1;
        if self.unkicked >= KICK_AFTER {
            self.kick(registers);
        }
        true
    }
}

/// A frame to send (K228 step 2): this driver's own bytes, or still in a
/// client's ring - bytes the client may change meanwhile, so only ever
/// copied (into the DMA buffers), and what is acted on read from the copy.
#[derive(Clone, Copy)]
enum Source<'a> {
    Bytes(&'a [u8]),
    Ring(ring::Record<'a>),
}

impl Source<'_> {
    fn len(&self) -> usize {
        match self {
            Source::Bytes(bytes) => bytes.len(),
            Source::Ring(record) => record.len(),
        }
    }

    /// Its first bytes, as many as `into` holds: how many.
    fn head(&self, into: &mut [u8]) -> usize {
        let count = into.len().min(self.len());
        // SAFETY: `into`, this driver's own, holds `count` bytes.
        unsafe { self.copy_to_raw(0, into.as_mut_ptr(), count) };
        count
    }

    /// Its bytes from `from`, `count` at most (cut at its end), to `to`.
    ///
    /// # Safety
    /// `to` is valid for `count` bytes of writes, and is not the source.
    unsafe fn copy_to_raw(&self, from: usize, to: *mut u8, count: usize) {
        match self {
            Source::Bytes(bytes) => {
                let count = count.min(bytes.len().saturating_sub(from));
                if count > 0 {
                    // SAFETY: inside `bytes` (cut above); `to` the caller's.
                    unsafe { to.copy_from_nonoverlapping(bytes[from..].as_ptr(), count) };
                }
            }
            // SAFETY: as this function's contract.
            Source::Ring(record) => unsafe { record.copy_to_raw(from, to, count) },
        }
    }
}

/// The control queue (VIRTIO_NET_F_CTRL_VQ, K228 step 4): its number,
/// after every pair the card offers, its queue and its memory.
struct Control {
    number: u16,
    queue: Queue,
    area: Area,
}

impl Control {
    /// VQ_PAIRS_SET: `pairs` pairs turned on. True once the card said
    /// done; false if it refused, or said nothing in CONTROL_WAIT ticks
    /// (QEMU answers at once, inside the notify).
    fn pairs_set(&mut self, registers: Registers, pairs: u16) -> bool {
        self.command(registers, &multiqueue::pairs_set_command(pairs))
    }

    /// One command (`command`, CONTROL_COMMAND_MAX bytes at most) to the
    /// card, waited for as `pairs_set` says.
    fn command(&mut self, registers: Registers, command: &[u8]) -> bool {
        if command.len() > CONTROL_COMMAND_MAX {
            return false;
        }
        // SAFETY: the command's and the answer's bytes, inside the control
        // memory (CONTROL_NEEDED), not the card's until submitted below.
        unsafe {
            self.area.memory.add(CONTROL_COMMAND).copy_from_nonoverlapping(command.as_ptr(), command.len());
            self.area.memory.add(CONTROL_ANSWER).write_volatile(multiqueue::ACK_ERR);
        }
        let parts = [
            Buffer { physical: self.area.physical + CONTROL_COMMAND as u64, length: command.len() as u32, device_writes: false },
            Buffer { physical: self.area.physical + CONTROL_ANSWER as u64, length: 1, device_writes: true },
        ];
        if self.queue.submit(&parts).is_none() {
            return false;
        }
        registers.notify(self.number);
        for _ in 0..CONTROL_WAIT {
            if self.queue.take_used().is_some() {
                // SAFETY: the answer's byte, handed back by the card.
                // Volatile: the card wrote it.
                return multiqueue::acked(unsafe { self.area.memory.add(CONTROL_ANSWER).read_volatile() });
            }
            taaj::sleep(1);
        }
        false
    }
}

/// What a card's queues are to be, decided before it is started (K228
/// step 4): how many pairs - each with its DMA memory - and the control
/// queue's, and the MSI-X entries had.
struct Plan {
    /// Pair 0's memory (init's), then each further pair's (asked here).
    areas: alloc::vec::Vec<Area>,
    /// The control queue's memory, with several pairs.
    control: Option<Area>,
    /// The card's max_virtqueue_pairs: its control queue is after them.
    max_pairs: u16,
    /// Bytes of pair 0's receive area its queue may take: QUEUE_AREA,
    /// less on a channel (k172-4: the command scratch and the indicators
    /// are at its end).
    receive_room: usize,
}

impl Plan {
    /// One pair, in `first`: no multi-queue.
    fn one(first: Area) -> Plan {
        Plan { areas: alloc::vec![first], control: None, max_pairs: 1, receive_room: QUEUE_AREA }
    }

    /// As many pairs as the card offers (`offered`, `max_pairs`), up to
    /// PAIRS_MOST: only with MSI-X (`msix` - a line per queue) and with
    /// a card that sees the caches (`sync_queues` syncs one DMA memory).
    /// Each further pair's memory and the control queue's asked of the
    /// device; fewer pairs if it gives less, one if none. `allowed`: as
    /// many as the options let it (`multiqueue::queues_option`: 1 unless
    /// `nic.queues=N` asks).
    fn make(handle: Handle, first: Area, offered: u32, max_pairs: u16, msix: bool, allowed: u16) -> Plan {
        let mut plan = Plan::one(first);
        let wanted = multiqueue::wanted_pairs(offered, max_pairs, msix, taaj::device::coherent(handle), allowed.min(PAIRS_MOST));
        if wanted <= 1 {
            return plan;
        }
        let Some(control) = Area::ask(handle, CONTROL_NEEDED) else {
            return plan;
        };
        while plan.areas.len() < usize::from(wanted) {
            match Area::ask(handle, DMA_NEEDED as usize) {
                Some(area) => plan.areas.push(area),
                None => break,
            }
        }
        if plan.areas.len() > 1 {
            plan.control = Some(control);
            plan.max_pairs = max_pairs;
        }
        plan
    }

    fn pairs(&self) -> u16 {
        self.areas.len() as u16
    }

    /// The features to accept for it: MQ and CTRL_VQ with several pairs.
    fn features(&self, offered: u32) -> u32 {
        if self.pairs() > 1 {
            multiqueue::accepted(offered)
        } else {
            0
        }
    }

    /// The control queue's number.
    fn control_queue(&self, accepted: u32) -> u16 {
        multiqueue::control_queue(accepted, self.max_pairs)
    }
}

/// The MSI-X entries for a card's queues (K228 step 4): `lines`, which
/// holds entry 0's line, gets entry 1 and on - two a pair - while the
/// kernel has them. How many entries there are.
fn more_entries(handle: Handle, lines: &mut alloc::vec::Vec<Handle>, pairs: u16) -> u16 {
    while lines.len() < 2 * usize::from(pairs) {
        match taaj::device::interrupt_entry(handle, lines.len() as u16) {
            Ok(line) => lines.push(line),
            Err(_) => break,
        }
    }
    lines.len() as u16
}

/// The card's max_virtqueue_pairs, from its configuration (read by
/// `config`): only with MQ offered - else there is no such field.
fn max_pairs(offered: u32, config: impl Fn(u32) -> u8) -> u16 {
    if offered & multiqueue::FEATURE_MQ == 0 {
        return 1;
    }
    u16::from(config(multiqueue::CONFIG_MAX_PAIRS)) | u16::from(config(multiqueue::CONFIG_MAX_PAIRS + 1)) << 8
}

/// Every pair's queues: receive, transmit.
type Queues = alloc::vec::Vec<(Queue, Queue)>;

struct Card {
    registers: Registers,
    /// Every pair set up; the first `active` the card uses (K228 step 4).
    pairs: alloc::vec::Vec<Pair>,
    active: u16,
    /// The features the card and this driver agreed on (K58: which
    /// offloads).
    accepted: u32,
    address: [u8; nic::ADDRESS],
    link_up: bool,
    /// The bytes before each frame: HEADER_SIZE on a legacy card,
    /// HEADER_SIZE_MODERN on a modern one - or with merged buffers.
    header: usize,
    /// The MSI-X entries the queues are on (K79, K228 step 4): 0 if the
    /// card is polled or on its pin.
    entries: u16,
    /// The pairs that have had frames in, and those frames went out on,
    /// a bit each (for a log line each).
    seen: u32,
    used: u32,
    /// The control queue, with several pairs (kept for RSS_CONFIG).
    control: Option<Control>,
    /// What the card says of its RSS, if it was agreed (K228,
    /// k228-rest-1: VIRTIO_NET_F_RSS, the modern interface only), and
    /// over how many pairs it steers now.
    rss: Option<multiqueue::Rss>,
    steering: usize,
}

impl Card {
    /// What every kind of card needs once its queues exist: the address
    /// read, every receive buffer offered, and with several pairs the
    /// control queue's command that turns them on - refused, or not
    /// answered, the card uses pair 0 alone, as before.
    fn finish(
        registers: Registers,
        queues: alloc::vec::Vec<(Queue, Queue)>,
        areas: &[Area],
        control: Option<Control>,
        accepted: u64,
        header: usize,
        entries: u16,
    ) -> Card {
        let accepted = accepted as u32;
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
        let mut pairs = alloc::vec::Vec::with_capacity(queues.len());
        for (number, ((receive, transmit), &area)) in queues.into_iter().zip(areas).enumerate() {
            pairs.push(Pair::new(number as u16, receive, transmit, area, header, merged));
        }
        let mut card =
            Card { registers, active: 1, pairs, accepted, address, link_up: net::link_up(accepted, status), header, entries, seen: 0, used: 0, control: None, rss: None, steering: 0 };
        // The event index (net-fast-1), agreed for every queue at once:
        // each told before its first request.
        let event_idx = accepted & virtio::ring::FEATURE_EVENT_IDX != 0;
        if event_idx {
            println!("[nic] event index: a doorbell only when the card asks for one, an interrupt only when the driver does (EVENT_IDX)");
        }
        for pair in card.pairs.iter_mut() {
            if event_idx {
                pair.receive.use_event_idx();
                pair.transmit.use_event_idx();
            }
            // Sent frames are looked for when a buffer is wanted, not
            // when the card says so: no interrupt needed for them.
            pair.transmit.quiet(true);
            for buffer in 0..RECEIVE_BUFFERS {
                pair.offer(buffer);
            }
            // Told always (the card has not looked at the queue yet);
            // asked first, so that the next question starts from here.
            let _ = pair.receive.should_notify();
            card.registers.notify(pair.receive_queue());
        }
        let wanted = card.pairs.len() as u16;
        if let Some(mut control) = control.filter(|_| wanted > 1) {
            if event_idx {
                control.queue.use_event_idx();
            }
            control.queue.quiet(true);
            if control.pairs_set(card.registers, wanted) {
                card.active = wanted;
            } else {
                println!("[nic] the card refused {wanted} queue pairs: one");
            }
            card.control = Some(control);
        }
        card
    }

    /// The pairs the card uses.
    fn active(&mut self) -> &mut [Pair] {
        let active = usize::from(self.active).min(self.pairs.len());
        &mut self.pairs[..active]
    }

    /// Sets the card up, following the legacy sequence: reset, say
    /// hello, agree on features, give it the queues, say ready. `lines`
    /// holds MSI-X entry 0's line, if it interrupts; entries for every
    /// queue are added (K79, K228 step 4).
    #[cfg(target_arch = "x86_64")]
    fn start(info: &PciDeviceInfo, handle: Handle, first: Area, lines: &mut alloc::vec::Vec<Handle>, allowed: u16) -> Result<Card, &'static str> {
        let ports = info.io_base;
        let register = |offset: u16| ports + offset;
        let config = register(legacy::device_config(info.msix));
        // SAFETY: (each port access below) the device's own registers,
        // enabled for this process, used as the virtio spec says.
        unsafe {
            out8(register(legacy::STATUS), 0); // reset: forget any old queues
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE);
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE | legacy::DRIVER);

            let offered = in32(register(legacy::HOST_FEATURES));
            let plan = Plan::make(handle, first, offered, max_pairs(offered, |at| in8(config + at as u16)), info.msix && !lines.is_empty(), allowed);
            let accepted = net::accepted(offered) | plan.features(offered);
            out32(register(legacy::GUEST_FEATURES), accepted);
            let pairs = plan.pairs();
            let mut entries = if info.msix && !lines.is_empty() { more_entries(handle, lines, pairs) } else { 0 };

            if info.msix {
                out16(register(legacy::MSIX_CONFIG_VECTOR), legacy::NO_VECTOR);
            }
            // A queue: its size is the card's to say; its memory ours.
            // On MSI-X its entry (none: NO_VECTOR) - and if the device
            // refuses it, every queue on entry 0 from then on.
            let queue = |index: u16, area: Area, at: usize, vector: Option<u16>, entries: &mut u16| -> Result<Queue, &'static str> {
                out16(register(legacy::QUEUE_SELECT), index);
                if info.msix {
                    let mut vector = vector.unwrap_or(legacy::NO_VECTOR);
                    out16(register(legacy::MSIX_QUEUE_VECTOR), vector);
                    if vector != 0 && vector != legacy::NO_VECTOR && in16(register(legacy::MSIX_QUEUE_VECTOR)) != vector {
                        *entries = 1;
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
                let queue = Queue::new(area.memory.add(at), layout);
                out32(register(legacy::QUEUE_PFN), ((area.physical + at as u64) / 4096) as u32);
                Ok(queue)
            };
            let mut set_up = || -> Result<(Queues, Option<Control>), &'static str> {
                let mut queues = alloc::vec::Vec::with_capacity(plan.areas.len());
                for (number, &area) in plan.areas.iter().enumerate() {
                    let number = number as u16;
                    let vector = |transmit, entries: u16| info.msix.then(|| multiqueue::vector(number, transmit, pairs, entries));
                    let receive = queue(multiqueue::receive_queue(number), area, RECEIVE_QUEUE, vector(false, entries), &mut entries)?;
                    let transmit = queue(multiqueue::transmit_queue(number), area, TRANSMIT_QUEUE, vector(true, entries), &mut entries)?;
                    queues.push((receive, transmit));
                }
                let control = match plan.control {
                    Some(area) => {
                        let number = plan.control_queue(accepted);
                        Some(Control { number, queue: queue(number, area, 0, None, &mut entries)?, area })
                    }
                    None => None,
                };
                Ok((queues, control))
            };
            let (queues, control) = match set_up() {
                Ok(set) => set,
                Err(why) => {
                    out8(register(legacy::STATUS), legacy::FAILED);
                    return Err(why);
                }
            };
            out8(register(legacy::STATUS), legacy::ACKNOWLEDGE | legacy::DRIVER | legacy::DRIVER_OK);

            let registers = Registers::Ports { base: ports, config };
            Ok(Card::finish(registers, queues, &plan.areas, control, u64::from(accepted), HEADER_SIZE, entries))
        }
    }

    /// The same sequence for a card whose registers are in memory: one
    /// pair (no MSI-X: one line).
    ///
    /// # Safety
    /// `registers` must be a mapping of the device's registers, and
    /// `first` one of the DMA memory `info` describes.
    unsafe fn start_mapped(info: &MmioDeviceInfo, registers: *mut u32, first: Area) -> Result<Card, &'static str> {
        let memory = first.memory;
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
                    let place = Mapped::new(registers.cast(), info.registers_size);
                    let plan = Plan::one(first);
                    let (queues, _, accepted) = Card::modern_queues(&mut modern::Mmio(place), &plan, 0, |_, _| None, 0)?;
                    return Ok(Card::finish(Registers::Memory(registers), queues, &plan.areas, None, accepted, HEADER_SIZE_MODERN, 0));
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

            Ok(Card::finish(Registers::Memory(registers), alloc::vec![(receive, transmit)], &[first], None, u64::from(accepted), HEADER_SIZE, 0))
        }
    }

    /// The modern sequence (K81, `virtio::modern::start`), on either
    /// transport: the features this driver takes (with `more`: MQ and
    /// CTRL_VQ, K228 step 4), every pair's queues in its DMA memory, and
    /// the plan's control queue; each pair's queues interrupt with the
    /// MSI-X entry `vector` gives (pair, transmit), if any (K79). The
    /// queues, the control queue, and the features accepted. Every queue
    /// area zeroed before the card is given it.
    ///
    /// # Safety
    /// Each of the plan's areas must be DMA memory, mapped, at its
    /// physical address for the card.
    unsafe fn modern_queues(
        transport: &mut impl modern::Transport,
        plan: &Plan,
        more: u64,
        vector: impl Fn(u16, bool) -> Option<u16>,
        control_queue: u16,
    ) -> Result<(Queues, Option<Control>, u64), &'static str> {
        // Every feature `accepted` would take (K58: checksums and TSO),
        // and `more` (multi-queue, K228's RSS).
        let wanted = u64::from(net::accepted(u32::MAX)) | more;
        let mut queues = alloc::vec::Vec::with_capacity(NOTIFIED);
        for (number, area) in plan.areas.iter().enumerate() {
            let number = number as u16;
            // SAFETY: both queues' areas of the pair's DMA memory: not
            // yet the card's (it is reset by the start, before it is
            // given them).
            unsafe { area.memory.write_bytes(0, 2 * QUEUE_AREA) };
            // Pair 0's receive queue in the plan's room (a channel's card
            // keeps its command scratch and indicators past it, k172-4).
            let room = if number == 0 { plan.receive_room } else { QUEUE_AREA };
            queues.push(Wanted { index: multiqueue::receive_queue(number), physical: area.physical + RECEIVE_QUEUE as u64, room, vector: vector(number, false) });
            queues.push(Wanted { index: multiqueue::transmit_queue(number), physical: area.physical + TRANSMIT_QUEUE as u64, room: QUEUE_AREA, vector: vector(number, true) });
        }
        if let Some(area) = plan.control {
            // SAFETY: as above, the control queue's area.
            unsafe { area.memory.write_bytes(0, QUEUE_AREA) };
            queues.push(Wanted { index: control_queue, physical: area.physical, room: QUEUE_AREA, vector: None });
        }
        let mut given = alloc::vec![Given { layout: Layout::legacy(2), notify_off: 0 }; queues.len()];
        let accepted = modern::start(transport, wanted, &queues, &mut given)?;
        if given.iter().any(|given| usize::from(given.layout.size) > DESCRIPTORS_MAX) {
            return Err("a queue bigger than this driver keeps track of");
        }
        let mut pairs = alloc::vec::Vec::with_capacity(plan.areas.len());
        for (area, given) in plan.areas.iter().zip(given.as_chunks::<2>().0) {
            // SAFETY: each in its own QUEUE_AREA of the pair's DMA memory,
            // zeroed before the card was given it.
            pairs.push(unsafe { (Queue::modern(area.memory.add(RECEIVE_QUEUE), given[0].layout), Queue::modern(area.memory.add(TRANSMIT_QUEUE), given[1].layout)) });
        }
        let control = match (plan.control, given.get(2 * plan.areas.len())) {
            // SAFETY: as above, the control queue's area.
            (Some(area), Some(given)) => Some(Control { number: control_queue, queue: unsafe { Queue::modern(area.memory, given.layout) }, area }),
            _ => None,
        };
        Ok((pairs, control, accepted))
    }

    /// A modern card on a PCI bus (K81): its structures all in one BAR,
    /// mapped at `bar` (`bar_size` bytes). `lines`: as for `start`.
    ///
    /// # Safety
    /// `bar` must be a mapping of the BAR, `bar_size` bytes, and `first`
    /// one of the DMA memory `info` describes.
    #[allow(clippy::too_many_arguments)]
    unsafe fn start_modern(
        handle: Handle,
        structures: &Structures,
        bar: *mut u8,
        bar_size: u64,
        first: Area,
        wiring: Wiring,
        lines: &mut alloc::vec::Vec<Handle>,
        allowed: u16,
    ) -> Result<Card, &'static str> {
        // MSI-X: the queues told their vectors. On its pin (K14,
        // nic-pin-1), none: the pin, and the ISR read (`Registers`).
        let interrupt = wiring == Wiring::Msix && !lines.is_empty();
        let inside = |r: modern::Region, needed: u64| u64::from(r.offset) + u64::from(r.length) <= bar_size && u64::from(r.length) >= needed && r.offset.is_multiple_of(8);
        // The configuration's fields read: the address and the status.
        let device = structures.device.filter(|&r| inside(r, u64::from(net::CONFIG_STATUS) + 2));
        let (true, Some(device)) = (inside(structures.common, 0x38), device) else {
            return Err("its structures are not inside its BAR");
        };
        // SAFETY: inside the mapping (just checked), aligned.
        let common = unsafe { Mapped::new(bar.add(structures.common.offset as usize), structures.common.length) };
        // SAFETY: inside the BAR (checked above).
        let config = unsafe { bar.add(device.offset as usize) };
        let mut pci = modern::Pci(common);
        // Several pairs (K228 step 4): what the card offers, and its
        // max_virtqueue_pairs if its configuration is long enough to say.
        let offered = modern::Transport::offered(&mut pci, 0);
        let has_pairs = u64::from(device.length) >= u64::from(multiqueue::CONFIG_MAX_PAIRS) + 2;
        // SAFETY: a byte of the device structure, inside it (`has_pairs`).
        let read = |at: u32| unsafe { config.add(at as usize).read_volatile() };
        let plan = Plan::make(handle, first, offered, if has_pairs { max_pairs(offered, read) } else { 1 }, interrupt, allowed);
        // Steering (K228, k228-rest-1: RSS) with several pairs, if the
        // configuration is long enough to say the card's limits.
        let rss_readable = plan.pairs() > 1 && u64::from(device.length) >= u64::from(multiqueue::RSS_CONFIG_END);
        let more = u64::from(plan.features(offered)) | if rss_readable { multiqueue::FEATURE_RSS } else { 0 };
        let pairs = plan.pairs();
        let control_queue = plan.control_queue(more as u32);
        let mut entries = if interrupt { more_entries(handle, lines, pairs) } else { 0 };
        // SAFETY: the caller's promise, passed on.
        let mut queues = |entries: u16| unsafe {
            Card::modern_queues(&mut pci, &plan, more, |number, transmit| interrupt.then(|| multiqueue::vector(number, transmit, pairs, entries)), control_queue)
        };
        // Each queue on an MSI-X entry of its own (K79); refused, every
        // queue on entry 0 (the start resets the device first).
        let started = match queues(entries) {
            Err(_) if interrupt && entries > 1 => {
                entries = 1;
                queues(1)
            }
            started => started,
        };
        let (queues, control, accepted) = started?;
        // Each queue's notify register: inside the notify area, or not at all.
        let mut notify = [core::ptr::null_mut(); NOTIFIED];
        let mut numbers: alloc::vec::Vec<u16> = (0..2 * pairs).collect();
        if control.is_some() {
            numbers.push(control_queue);
        }
        // The control queue's after the pairs': its number is past every
        // pair's, and `notify` takes any queue past them to the last.
        for queue in numbers {
            pci.0.write16(modern::common::QUEUE_SELECT, queue);
            let at = u64::from(pci.0.read16(modern::common::QUEUE_NOTIFY_OFF)) * u64::from(structures.notify_multiplier);
            if at + 2 > u64::from(structures.notify.length) || u64::from(structures.notify.offset) + at + 2 > bar_size {
                return Err("a queue's notify register is outside the notify area");
            }
            // SAFETY: inside the BAR (just checked); 2-aligned, as the
            // spec's offsets and multipliers are even.
            notify[usize::from(queue).min(NOTIFIED - 1)] = unsafe { bar.add((u64::from(structures.notify.offset) + at) as usize).cast::<u16>() };
        }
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
        let mut card = Card::finish(registers, queues, &plan.areas, control, accepted, HEADER_SIZE_MODERN, entries);
        if accepted & multiqueue::FEATURE_RSS != 0 && card.control.is_some() {
            // Each field read whole, as wide as it is (virtio 1.2's 4.1.3.1:
            // a device may not take a 16- or 32-bit field a byte at a time).
            // SAFETY: inside the device's configuration structure, which is
            // at least RSS_CONFIG_END bytes (`rss_readable`); both offsets
            // aligned to their width (18 and 20).
            let (max_table, types) = unsafe {
                (u16::from_le(config.add(multiqueue::CONFIG_RSS_MAX_TABLE as usize).cast::<u16>().read_volatile()), u32::from_le(config.add(multiqueue::CONFIG_RSS_HASH_TYPES as usize).cast::<u32>().read_volatile()))
            };
            card.rss = Some(multiqueue::Rss { max_key: read(multiqueue::CONFIG_RSS_MAX_KEY), max_table, types });
        }
        Ok(card)
    }

    /// Every frame the card has handed over, from every pair it uses.
    /// Said once, when every one of several pairs has had frames: the
    /// card steered connections to them (it answers a connection on the
    /// pair its frames went out on, so the pairs chosen in `send` work).
    /// Each frame with the pair it came in on (K228: for a listener's
    /// further receive rings).
    fn take_received(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool, usize)) {
        let (registers, accepted, header) = (self.registers, self.accepted, self.header);
        let mut seen = self.seen;
        for pair in self.active() {
            let number = usize::from(pair.number);
            if pair.take_received(registers, accepted, header, &mut |frame, checked| pass(frame, checked, number)) {
                seen |= 1 << pair.number;
            }
        }
        let every = (1u32 << self.active) - 1;
        if self.active > 1 && seen == every && self.seen != every {
            println!("[nic] frames in on every queue pair ({})", self.active);
        }
        self.seen = seen;
    }

    /// True if a pair the card uses has no room for the next frame -
    /// which may be that pair's - and then the card has been asked to
    /// say when one comes back on it.
    fn transmit_full(&mut self) -> bool {
        let (accepted, registers) = (self.accepted, self.registers);
        let mut full = false;
        for pair in self.active() {
            full |= pair.transmit_full(registers, accepted);
        }
        full
    }

    /// Takes back the transmit buffers the card has finished with.
    fn take_sent(&mut self) {
        let accepted = self.accepted;
        for pair in self.active() {
            pair.take_sent(accepted);
        }
    }

    /// Tells the card of every frame put in a transmit queue and not yet
    /// told of (net-fast-1): every pair's, used or not.
    fn kick(&mut self) {
        let registers = self.registers;
        for pair in &mut self.pairs {
            pair.kick(registers);
        }
    }

    /// Puts `frame` on the wire on its connection's pair (K228 step 4),
    /// with a HINT for the card (K58) if there is one. False if the card
    /// has no room. Said once, when frames have gone out on every one of
    /// several pairs: connections are spread over them.
    /// On pair `on` (modulo the pairs used) if one is named: a frame
    /// from a further ring of frames to send, one a thread of net's
    /// (K203 step 5).
    fn send(&mut self, on: Option<usize>, frame: Source<'_>, hint: Option<nic::Hint>) -> bool {
        let (registers, accepted, header, active) = (self.registers, self.accepted, self.header, self.active);
        let pairs = self.active();
        let pair = match on {
            Some(on) => on % pairs.len().max(1),
            // The pair from the headers' copy (Ethernet, IP up to 60
            // bytes, the ports: 78 bytes at most).
            None => {
                let mut head = [0u8; 128];
                let length = frame.head(&mut head);
                usize::from(multiqueue::pair_for_frame(&head[..length], pairs.len() as u16))
            }
        };
        let sent = match pairs.get_mut(pair) {
            Some(pair) => pair.send(registers, accepted, header, frame, hint),
            None => false,
        };
        let every = (1u32 << active) - 1;
        if sent && active > 1 && self.used != every {
            self.used |= 1 << pair;
            if self.used == every {
                println!("[nic] frames out on every queue pair ({active})");
            }
        }
        sent
    }

    /// Whether the card was agreed to do what `hint` asks (K58): finish
    /// the checksum, and cut up a segment only with HOST_TSO4.
    fn hint_agreed(&self, length: usize, hint: nic::Hint) -> bool {
        let segmenting = hint.segment != 0;
        if self.accepted & net::FEATURE_CSUM == 0 || (segmenting && self.accepted & net::FEATURE_HOST_TSO4 == 0) {
            return false;
        }
        segmenting || length <= nic::FRAME_MAX
    }
}

/// Whether a frame received was checked (K58), from its note's flags:
/// by the card, or - from this host or another guest of it, or a
/// segment the host joined - its checksum left unfinished (NEEDS_CSUM):
/// such bytes never crossed a wire, and the host vouches for them, so
/// they count as checked without being summed, as Linux takes them
/// (CHECKSUM_PARTIAL, net-fast-2: summing every byte of 64 KiB joined
/// segments was the card service's busiest work on a tap). The sum's
/// place is left as it came (the pseudo-header's part): nothing here
/// reads it, nor sends the frame on. Only if the note's place for it
/// fits the frame.
fn checked(accepted: u32, note: &[u8], frame: &[u8]) -> bool {
    if accepted & net::FEATURE_GUEST_CSUM == 0 {
        return false;
    }
    let flags = note.first().copied().unwrap_or(0);
    match note.get(net::HEADER_CSUM_START..net::HEADER_CSUM_OFFSET + 2) {
        Some(&[a, b, c, d]) if flags & net::FLAG_NEEDS_CSUM != 0 => {
            let (start, offset) = (usize::from(u16::from_le_bytes([a, b])), usize::from(u16::from_le_bytes([c, d])));
            start + offset + 2 <= frame.len()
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
        self.take_received(&mut |frame, checked, _| pass(frame, checked));
    }

    fn receive_pairs(&mut self, pass: &mut dyn FnMut(Option<&[u8]>, bool, usize)) {
        self.take_received(pass);
    }

    /// RSS (K228, k228-rest-1): the card told to hash each TCP and IP
    /// frame under `key` and put it on the pair the table says - entry i
    /// to `toeplitz::entry(i, queues)`, as net chooses its shards - with
    /// every pair in use still sending. Only on a card that agreed to RSS,
    /// can hash TCP over IPv4, takes the key and the table, and uses
    /// `queues` pairs or more.
    fn queue_pairs(&self) -> usize {
        usize::from(self.active).min(self.pairs.len())
    }

    fn steer(&mut self, key: &[u8; nic::RSS_KEY], queues: usize) -> bool {
        let Some(types) = self.rss.and_then(|rss| rss.types_for(nic::RSS_KEY, nic::RSS_TABLE)) else {
            return false;
        };
        let active = self.active;
        if !(2..=usize::from(active)).contains(&queues) {
            return false;
        }
        let table: [u16; nic::RSS_TABLE] = core::array::from_fn(|i| ::net::toeplitz::entry(i, queues) as u16);
        let mut command = [0u8; CONTROL_COMMAND_MAX];
        let Some(length) = multiqueue::rss_config_command(types, &table, 0, active, key, &mut command) else {
            return false;
        };
        let registers = self.registers;
        let Some(control) = self.control.as_mut() else { return false };
        let done = control.command(registers, &command[..length]);
        if done && self.steering != queues {
            println!("[nic] the card steers each connection to one of {queues} queue pairs (RSS, hashes {types:#x})");
        } else if !done {
            println!("[nic] the card refused to steer connections (RSS)");
        }
        self.steering = if done { queues } else { 0 };
        done
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        Card::send(self, None, Source::Bytes(frame), None)
    }

    /// On queue pair `pair` (K203 step 5), as far as the card was agreed
    /// to do what the hint asks - `send_hinted`'s checks.
    fn send_on_pair(&mut self, pair: usize, frame: &[u8], hint: Option<nic::Hint>) -> bool {
        if let Some(hint) = hint {
            if !self.hint_agreed(frame.len(), hint) {
                return false;
            }
        }
        Card::send(self, Some(pair), Source::Bytes(frame), hint)
    }

    /// Straight from the client's ring into the DMA buffers (K228 step
    /// 2): `send_on_pair`'s and `send_hinted`'s checks, on the record's
    /// length - the only thing of it read before the copy.
    fn send_record(&mut self, pair: Option<usize>, frame: ring::Record<'_>, hint: Option<nic::Hint>) -> Option<bool> {
        if let Some(hint) = hint {
            if !self.hint_agreed(frame.len(), hint) {
                return Some(false);
            }
        }
        Some(Card::send(self, pair, Source::Ring(frame), hint))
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
        self.hint_agreed(frame.len(), hint) && Card::send(self, None, Source::Bytes(frame), Some(hint))
    }

    fn take_sent(&mut self) {
        Card::take_sent(self);
    }

    fn transmit_full(&mut self) -> bool {
        Card::transmit_full(self)
    }

    fn kick(&mut self) {
        Card::kick(self);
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

/// How a card's queues interrupt, for its line in the log (K79, K228
/// step 4): with one pair as before multi-queue; with several, the
/// pairs, and their entries.
fn interrupts(card: &Card) -> alloc::string::String {
    // The pairs set up: their entries are given whether the card turned
    // them on or not (it refused: said above).
    let pairs = card.pairs.len() as u16;
    match (card.entries, pairs) {
        (0, _) => "polled".into(),
        (1, 1) => "MSI-X interrupts, one entry for both queues".into(),
        (_, 1) => "MSI-X interrupts, receive on entry 0 and transmit on entry 1 (each entry's line on CPU (entry, round the CPUs))".into(),
        (1, _) => alloc::format!("{pairs} queue pairs, MSI-X interrupts, one entry for every queue"),
        (entries, _) if u32::from(entries) >= 2 * u32::from(pairs) => {
            alloc::format!("{pairs} queue pairs, MSI-X interrupts, receive on entries 0-{} and transmit on {}-{} (each entry's line on CPU (entry, round the CPUs))", pairs - 1, pairs, 2 * pairs - 1)
        }
        (_, _) => alloc::format!("{pairs} queue pairs, MSI-X interrupts, each pair's queues on entry (pair)"),
    }
}

/// The description is a PCI device's: its registers are I/O ports.
#[cfg(target_arch = "x86_64")]
fn start_on_pci(info: &PciDeviceInfo, handle: Handle, ports: Handle, dma: Handle, lines: &mut alloc::vec::Vec<Handle>, allowed: u16) -> Result<Card, i64> {
    if info.dma_size < DMA_NEEDED {
        println!("[nic] no usable device description");
        return Err(2);
    }
    if taaj::ioports_enable(ports).is_err() {
        return Err(3);
    }
    let memory = map(dma, "the DMA memory")?;
    let card = Card::start(info, handle, Area { memory, physical: info.dma_physical }, lines, allowed).map_err(|why| {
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
        card.pairs[0].receive.size(),
        card.pairs[0].transmit.size(),
        interrupts(&card)
    );
    Ok(card)
}

/// No PCI bus on this CPU's machines so far.
#[cfg(not(target_arch = "x86_64"))]
fn start_on_pci(_: &PciDeviceInfo, _: Handle, _: Handle, _: Handle, _: &mut alloc::vec::Vec<Handle>, _: u16) -> Result<Card, i64> {
    println!("[nic] a PCI device, which this build cannot drive");
    Err(2)
}

/// A modern virtio card on a PCI bus (K81): its structures in the BAR
/// `registers` maps (`structures` says where). `lines`: its interrupt's
/// line, if any; emptied if it cannot be used.
#[allow(clippy::too_many_arguments)]
fn start_modern_on_pci(info: &PciDeviceInfo, handle: Handle, structures: &Structures, bar: u8, registers: Handle, dma: Handle, lines: &mut alloc::vec::Vec<Handle>, allowed: u16) -> Result<Card, i64> {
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
    let wiring = structures.wiring(!lines.is_empty(), info.msix, bar, size);
    if let Wiring::Unreadable(why) = wiring {
        println!("[nic] not on its pin: {why} - polled");
        for line in lines.drain(..) {
            let _ = taaj::close(line);
        }
    }
    // SAFETY: the BAR, `size` bytes from `offset` in the mapping; the
    // DMA memory `info` describes.
    let card = unsafe { Card::start_modern(handle, structures, page.add(offset), size, Area { memory, physical: info.dma_physical }, wiring, lines, allowed) }.map_err(|why| {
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
        card.pairs[0].receive.size(),
        card.pairs[0].transmit.size(),
        if wiring == Wiring::Msix { interrupts(&card) } else { interrupts_without_msix(!lines.is_empty()).into() }
    );
    Ok(card)
}

/// How a modern PCI card without MSI-X interrupts, for its line in the
/// log (nic-pin-1).
fn interrupts_without_msix(interrupt: bool) -> &'static str {
    if interrupt { "its pin's interrupts (wired)" } else { "polled" }
}

/// The description is of a device in memory.
fn start_in_memory(info: &MmioDeviceInfo, registers: Handle, dma: Handle, interrupt: bool) -> Result<Card, i64> {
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
        Card::start_mapped(info, registers, Area { memory, physical: info.dma_physical })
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
        card.pairs[0].receive.size(),
        card.pairs[0].transmit.size(),
        if interrupt { "interrupts" } else { "polled" }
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
    // One pair, no control queue (K228's multi-queue is for MSI-X), its
    // receive queue short of the scratch and the indicators.
    let mut plan = Plan::one(Area { memory, physical: info.dma_physical });
    plan.receive_room = CHANNEL_SCRATCH - RECEIVE_QUEUE;
    // SAFETY: the DMA memory, mapped, at dma_physical for the card.
    let queues = unsafe { Card::modern_queues(&mut ccw, &plan, 0, |_, _| None, 0) };
    // A command refused is the better reason: start's own follows from it.
    let queues = match ccw.failed() {
        Some(why) => Err(why),
        None => queues,
    };
    let (queues, _, accepted) = queues.map_err(|why| {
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
    let card = Card::finish(registers, queues, &plan.areas, None, accepted, HEADER_SIZE_MODERN, 0);
    println!(
        "[nic] virtio network card on subchannel {:#x} (device 0.0.{:04x}), revision 1: address {}, link {}, queues of {} and {}, {}",
        info.registers,
        info.registers_size,
        Address(card.address),
        if card.link_up { "up" } else { "down" },
        card.pairs[0].receive.size(),
        card.pairs[0].transmit.size(),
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

    // Its options from the kernel's command line, if init sends any
    // (K228 step 4: `nic.queues=N`, how many queue pairs it may take - 1
    // if not said), come first; then the description.
    // The default is `queues_option`'s for no words at all: one pair.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut options = alloc::string::String::new();
    let described = loop {
        match taaj::receive(device, &mut message, &mut []) {
            Ok((n, _)) if devices::options_words(&message[..n]).is_some() => {
                options = devices::options_words(&message[..n]).unwrap_or("").into();
            }
            Ok((n, _)) => break &message[..n],
            Err(_) => break &[][..],
        }
    };
    let allowed = multiqueue::queues_option(&options);
    // Which kind of device: the two descriptions differ in length. A
    // legacy virtio card: its ports in BAR 0, MSI-X or no interrupt.
    // The lines the card raises: its first interrupt's, then - on MSI-X
    // - an entry's for each further queue the kernel gives (K79, K228
    // step 4: receive and transmit of every pair, `multiqueue::vector`).
    // Without an interrupt the card is polled, as before.
    let mut lines = alloc::vec::Vec::new();
    let started = if let Some(mut info) = PciDeviceInfo::from_bytes(described).filter(|info| info.device_id == modern::PCI_DEVICE_NETWORK || (NO_PORTS && info.device_id == virtio::PCI_DEVICE_NETWORK)) {
        // A modern one (K81): its structures, from its capability list,
        // in one BAR - its interrupt MSI-X, else its pin (K14, nic-pin-1:
        // only if its ISR structure is in that BAR too - `wiring`), else
        // none.
        let read = |at: u8| taaj::device::config_read(handle, u64::from(at), 1).map_or(0, |byte| byte as u8);
        match modern::structures(read).map(|found| (found, found.main_bar())) {
            Ok((structures, Some(bar))) => match taaj::device::claim_pci(handle, &mut info, u64::from(bar), &[abi::device::MSIX, abi::device::WIRED], "nic") {
                Ok((registers, line)) => {
                    lines.extend(line);
                    start_modern_on_pci(&info, handle, &structures, bar, registers, dma, &mut lines, allowed)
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
                lines.extend(line);
                start_on_pci(&info, handle, ports, dma, &mut lines, allowed)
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
                lines.extend(line);
                start_on_channel(&info, handle, dma, line)
            }
            Err(error) => {
                println!("[nic] the card's interrupt: {error:?}");
                Err(2)
            }
        }
    } else if let Some(info) = MmioDeviceInfo::from_bytes(described) {
        match taaj::device::claim_mmio(handle, &info, "nic") {
            Ok((registers, line)) => {
                lines.extend(line);
                start_in_memory(&info, registers, dma, line.is_some())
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
    // and every frame's buffer synced around each use. (Such a card has
    // one pair: `Plan::make`.)
    let first = &mut card.pairs[0];
    if taaj::device::sync_queues(handle, dma, first.area.memory, first.area.physical, &mut [&mut first.receive, &mut first.transmit]) {
        println!("[nic] its DMA does not see the caches: memory synced around every frame (K164)");
    }
    // The lines the queues are on: an entry the card refused (every
    // queue then on entry 0) is closed - never raised.
    if card.entries == 1 && lines.len() > 1 {
        println!("[nic] the card refused its further MSI-X entries: every queue on one");
        for line in lines.drain(1..) {
            let _ = taaj::close(line);
        }
    }
    let code = nic_service::serve_lines(&mut card, "nic", requests, &lines);
    // Reset before ending (virtio-reset-1, as blk's virtio-zero-1): a
    // card left running keeps its queues in memory and looks at them
    // when QEMU starts another device. (A driver that ends any other way
    // is reset by the kernel on a virtio place in memory, and loses its
    // bus mastering on PCI - K77.)
    card.registers.reset();
    code
}
