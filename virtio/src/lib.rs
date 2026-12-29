//! virtio: the standard interface of virtual devices - disks, network
//! cards, consoles - that QEMU, KVM, cloud hypervisors and others offer.
//!
//! A virtio device and its driver share memory. The driver puts buffers
//! in a ring the device reads, the *available* ring: descriptors, each
//! naming a piece of physical memory. The device does the work, reading
//! and writing that memory itself (DMA), and puts the buffers back in a
//! second ring, the *used* ring. Together they are a virtqueue. The
//! registers are only for setting up and for saying "there is something
//! new" (a notify); the data never goes through them.
//!
//! This is the "legacy" interface (virtio 0.9.5) over PCI I/O ports:
//! fixed register offsets in BAR 0, one physically contiguous block of
//! memory per queue. QEMU's virtio devices offer it alongside the modern
//! one ("transitional" devices). The modern interface - registers in
//! memory BARs found through PCI capabilities - can come later; the
//! virtqueue itself is the same.
//!
//! Pure logic over a pointer to the queue's memory, so it is tested on
//! the host, against a simulated device.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

pub mod modern;
/// virtio over s390x's channel subsystem (k172-3).
pub mod ccw;
/// Buffers as runs of slots in one area (K228 step 2).
pub mod slots;
/// Frames received in merged buffers (K228 step 3).
pub mod merge;
/// A network card's several queue pairs (K228 step 4).
pub mod multiqueue;
/// The GPU's 2D commands (K123).
pub mod gpu;
// virtio-gpu's 3D (K229, k229-virgl-1): contexts, 3D resources, and the
// check of a program's virgl command stream.
pub mod virgl;
// The screen composed on the host's GPU (K229, k229-compose-1): a program's
// shared resource drawn into the screen's in the driver's own context.
pub mod compose;
// What is drawn over a window composed on the GPU, on the GPU: shadows
// and the grip as blended rectangles (K229, k229-blend-1).
pub mod blend;
// A program's shared-memory window kept as the compositor's texture on
// the host (K229 part 4, k229-blend-2).
pub mod texture;

/// Vendor id of every virtio PCI device; and the transitional device
/// ids, 0x1000 + the device type.
pub const PCI_VENDOR: u16 = 0x1AF4;
pub const PCI_DEVICE_BLOCK: u16 = 0x1001;
/// And a network card that speaks the legacy interface.
pub const PCI_DEVICE_NETWORK: u16 = 0x1000;
/// A console (K280), transitional: QEMU's `virtio-serial-pci`.
pub const PCI_DEVICE_CONSOLE: u16 = 0x1003;

/// The legacy registers, as offsets into the I/O BAR.
pub mod legacy {
    pub const HOST_FEATURES: u16 = 0x00; // u32: what the device offers
    pub const GUEST_FEATURES: u16 = 0x04; // u32: what the driver accepts
    pub const QUEUE_PFN: u16 = 0x08; // u32: queue memory, physical / 4096
    pub const QUEUE_SIZE: u16 = 0x0C; // u16: entries, fixed by the device
    pub const QUEUE_SELECT: u16 = 0x0E; // u16: which queue the above mean
    pub const QUEUE_NOTIFY: u16 = 0x10; // u16: "queue n has new buffers"
    pub const STATUS: u16 = 0x12; // u8: the steps of setting up
    pub const ISR: u16 = 0x13; // u8: why it interrupted (pin interrupts)
    /// With MSI-X on, two more registers: which MSI-X entry each kind
    /// of interrupt uses - and the device's own configuration moves
    /// down to make room.
    pub const MSIX_CONFIG_VECTOR: u16 = 0x14; // u16
    pub const MSIX_QUEUE_VECTOR: u16 = 0x16; // u16, for QUEUE_SELECT's queue
    pub const NO_VECTOR: u16 = 0xFFFF;

    pub const fn device_config(msix: bool) -> u16 {
        if msix {
            0x18
        } else {
            0x14
        }
    }

    /// Status bits, set one after another as setting up progresses.
    pub const ACKNOWLEDGE: u8 = 1; // a driver noticed the device
    pub const DRIVER: u8 = 2; // and knows how to drive it
    pub const DRIVER_OK: u8 = 4; // and is ready
    pub const FAILED: u8 = 128; // and gave up
}

/// virtio over memory-mapped registers ("virtio-mmio"): what machines
/// without a PCI bus have - QEMU's `virt` board among them. A device is
/// 512 bytes of registers at an address the machine's description
/// gives (the device tree), and one interrupt.
///
/// PCI says what a device is before any driver looks at it (vendor and
/// device ids in its configuration space). Here there is no such thing:
/// the description names only *places*, most of them empty, and what is
/// in a place is read from the place itself - the first four registers.
pub mod mmio {
    pub const MAGIC: u32 = 0x000; // "virt", so that nothing else is mistaken for one
    pub const VERSION: u32 = 0x004; // 1: the legacy interface; 2: the modern one
    pub const DEVICE_ID: u32 = 0x008; // what it is; 0 means the place is empty
    pub const VENDOR_ID: u32 = 0x00C;
    pub const HOST_FEATURES: u32 = 0x010; // what the device offers...
    pub const HOST_FEATURES_SELECT: u32 = 0x014; // ...32 bits at a time: which 32
    pub const GUEST_FEATURES: u32 = 0x020; // what the driver accepts
    pub const GUEST_FEATURES_SELECT: u32 = 0x024;
    pub const GUEST_PAGE_SIZE: u32 = 0x028; // legacy: the unit QUEUE_PFN counts in
    pub const QUEUE_SELECT: u32 = 0x030; // which queue the next five mean
    pub const QUEUE_SIZE_MAX: u32 = 0x034; // the most entries the device takes
    pub const QUEUE_SIZE: u32 = 0x038; // how many the driver uses
    pub const QUEUE_ALIGN: u32 = 0x03C; // legacy: alignment of the used ring
    pub const QUEUE_PFN: u32 = 0x040; // legacy: queue memory, physical / page size
    pub const QUEUE_NOTIFY: u32 = 0x050; // "queue n has new buffers"
    pub const INTERRUPT_STATUS: u32 = 0x060; // why it interrupted
    pub const INTERRUPT_ACK: u32 = 0x064; // "seen": the device lets go of the line
    pub const STATUS: u32 = 0x070; // the steps of setting up (as `legacy`)
    pub const CONFIG: u32 = 0x100; // the device's own configuration

    /// What MAGIC reads on a virtio device: the letters "virt".
    pub const MAGIC_VALUE: u32 = 0x7472_6976;

    /// Device kinds (DEVICE_ID).
    pub const DEVICE_NETWORK: u32 = 1;
    pub const DEVICE_BLOCK: u32 = 2;
    pub const DEVICE_CONSOLE: u32 = 3;
    pub const DEVICE_ENTROPY: u32 = 4;
    pub const DEVICE_GPU: u32 = 16;
    pub const DEVICE_INPUT: u32 = 18;
    /// virtio-snd (virtio 1.2, 5.14): K127, vsound.
    pub const DEVICE_SOUND: u32 = 25;

    /// INTERRUPT_STATUS: the device used a buffer.
    pub const INTERRUPT_USED: u32 = 1;
    /// INTERRUPT_STATUS: its configuration changed.
    pub const INTERRUPT_CONFIG: u32 = 2;

    /// How many entries to give a legacy queue: the most the device
    /// takes (`max`, what QUEUE_SIZE_MAX reads) that is a power of two
    /// and whose rings fit in `room` bytes. None if the queue does not
    /// exist (`max` 0) or not even two entries fit.
    ///
    /// On a PCI bus a legacy device fixes the size and the driver must
    /// find the memory. Here the driver chooses, so it can start from
    /// the memory it has.
    pub fn queue_size(max: u32, room: usize) -> Option<u16> {
        // 32768 is the largest size virtio allows.
        let mut size = max.min(32768).checked_ilog2().map(|log| 1u32 << log)?;
        while size >= 2 {
            if super::Layout::legacy(size as u16).total <= room {
                return Some(size as u16);
            }
            size /= 2;
        }
        None
    }

    /// What is in one place.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Identity {
        /// 1 (legacy) or 2 (modern).
        pub version: u32,
        /// The kind of device.
        pub device: u32,
        pub vendor: u32,
    }

    /// Why a place holds no device a driver could be given.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Nothing {
        /// A virtio place with nothing plugged into it: the usual case.
        Empty,
        /// The magic number is not there: these are not virtio
        /// registers at all, whatever the description said.
        NotVirtio { magic: u32 },
        /// A version of the interface this code has not heard of.
        UnknownVersion { version: u32 },
    }

    /// Reads what is at one place, through `read` (a register offset in,
    /// its value out). The order matters: nothing but the magic number
    /// may be believed until the magic number is right.
    pub fn identify(read: impl Fn(u32) -> u32) -> Result<Identity, Nothing> {
        let magic = read(MAGIC);
        if magic != MAGIC_VALUE {
            return Err(Nothing::NotVirtio { magic });
        }
        let version = read(VERSION);
        if version != 1 && version != 2 {
            return Err(Nothing::UnknownVersion { version });
        }
        let device = read(DEVICE_ID);
        if device == 0 {
            return Err(Nothing::Empty);
        }
        Ok(Identity { version, device, vendor: read(VENDOR_ID) })
    }

    impl Identity {
        /// The kind of device, in words.
        pub const fn kind(&self) -> &'static str {
            match self.device {
                DEVICE_NETWORK => "network card",
                DEVICE_BLOCK => "block device",
                DEVICE_CONSOLE => "console",
                DEVICE_ENTROPY => "source of random numbers",
                DEVICE_GPU => "display",
                DEVICE_INPUT => "input device",
                _ => "device of a kind not known here",
            }
        }

        /// Which of the two interfaces it speaks, in words.
        pub const fn interface(&self) -> &'static str {
            if self.version == 1 {
                "legacy"
            } else {
                "modern"
            }
        }
    }
}

/// The block device: requests, and its configuration.
/// The console (K280, `vconsole`): what TheTaaJ's log is written to
/// under a hypervisor, a whole batch of lines per notify, where COM1
/// costs a VM exit a byte. Without VIRTIO_CONSOLE_F_MULTIPORT, which is
/// not offered to the device: one port, queue 0 the device's input,
/// queue 1 its output. Only the output is used.
pub mod console {
    /// The device's input (keys), unused.
    pub const QUEUE_RECEIVE: u16 = 0;
    /// The device's output: what the guest writes.
    pub const QUEUE_TRANSMIT: u16 = 1;
    /// How many buffers can be in the transmit queue at once.
    pub const SLOTS: usize = 8;
    /// Each buffer's size: one message, whole (abi::MESSAGE_MAX).
    pub const SLOT_SIZE: usize = 16 << 10;
    /// What `vconsole` sends the log service once its device works: the
    /// log service takes the console from the kernel only then.
    pub const READY: &[u8] = b"ready";
    /// What the log service sends to ask whether vconsole is ready - a
    /// log service started again finds the first READY taken by the
    /// one before. vconsole answers READY instead of writing it. A NUL
    /// first: the log's text is never exactly this.
    pub const ASK: &[u8] = b"\0vconsole: ready?";

    /// Which transmit buffers the device holds: a slot is free until it
    /// is put in the queue, and free again when the device gives back
    /// the chain that `submit` named by its head descriptor.
    #[derive(Debug, Default)]
    pub struct Slots {
        heads: [Option<u16>; SLOTS],
    }

    impl Slots {
        pub const fn new() -> Slots {
            Slots { heads: [None; SLOTS] }
        }

        /// A free slot, if there is one (the lowest).
        pub fn free(&self) -> Option<usize> {
            self.heads.iter().position(Option::is_none)
        }

        /// `slot` is in the queue, as the chain with head `head`.
        pub fn given(&mut self, slot: usize, head: u16) {
            debug_assert!(self.heads[slot].is_none(), "slot {slot} given twice");
            self.heads[slot] = Some(head);
        }

        /// The device gave back the chain with head `head`: its slot is
        /// free again. False if no slot was given as that head - the
        /// device named a chain this driver never gave it.
        pub fn returned(&mut self, head: u16) -> bool {
            match self.heads.iter_mut().find(|h| **h == Some(head)) {
                Some(slot) => {
                    *slot = None;
                    true
                }
                None => false,
            }
        }

        /// How many the device holds.
        pub fn held(&self) -> usize {
            self.heads.iter().filter(|h| h.is_some()).count()
        }
    }

    /// What one look at the log service's channel found (`drain`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Taken {
        /// A message of this many bytes, in the buffer.
        Message(usize),
        /// Nothing waiting.
        Empty,
        /// Nothing waiting, and its writer gone.
        Closed,
    }

    /// What `drain` did.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Drained {
        /// Messages written (`put`).
        pub written: usize,
        /// The time ran out with messages still to look at.
        pub cut: bool,
    }

    /// vconsole told to stop (SIGTERM), or its writer gone: every message
    /// already waiting written before the driver ends (usb-hotplug-fix-1).
    /// logd says a batch carried once its send is taken, so the kernel
    /// never writes it on COM1 again: one left in the channel at the end
    /// was lost. Each look is `take`, which receives into `buffer`; an
    /// ASK is answered (`answer`), not written; `expired` says the stop's
    /// time is over. A `put` that fails ends it with that error.
    pub fn drain<E>(
        buffer: &mut [u8],
        mut take: impl FnMut(&mut [u8]) -> Taken,
        mut put: impl FnMut(&[u8]) -> Result<(), E>,
        mut answer: impl FnMut(),
        mut expired: impl FnMut() -> bool,
    ) -> Result<Drained, E> {
        let mut written = 0;
        loop {
            if expired() {
                return Ok(Drained { written, cut: true });
            }
            match take(buffer) {
                Taken::Message(n) if &buffer[..n] == ASK => answer(),
                Taken::Message(n) => {
                    put(&buffer[..n])?;
                    written += 1;
                }
                Taken::Empty | Taken::Closed => return Ok(Drained { written, cut: false }),
            }
        }
    }
}

pub mod block {
    pub const SECTOR: usize = 512;
    /// Feature bit: the disk is read-only.
    pub const FEATURE_READ_ONLY: u32 = 1 << 5;
    /// Feature bit: the disk may keep written sectors in a cache, and
    /// takes FLUSH requests to put them on the medium. A driver that
    /// does not accept it gets a disk that writes through - each write
    /// on the medium before it is answered - which is safe and slow:
    /// QEMU then has its host write every request out at once.
    pub const FEATURE_FLUSH: u32 = 1 << 9;
    /// Feature bit: the disk takes DISCARD requests (J117), its limits
    /// in the configuration at DISCARD_CONFIG.
    pub const FEATURE_DISCARD: u32 = 1 << 13;
    /// Where in the configuration: the most sectors one discard names,
    /// the most segments one request has, the alignment (sectors) -
    /// three u32s (virtio 1.1's `max_discard_sectors`,
    /// `max_discard_seg`, `discard_sector_alignment`).
    pub const DISCARD_CONFIG: u32 = 36;

    /// Request types.
    pub const READ: u32 = 0;
    pub const WRITE: u32 = 1;
    /// Everything written so far onto the medium. No data buffer: the
    /// header and the status byte only.
    pub const FLUSH: u32 = 4;
    /// Sectors no longer needed (J117): the data buffer is one segment,
    /// `discard_segment`'s 16 bytes, which the device reads.
    pub const DISCARD: u32 = 11;
    pub const DISCARD_SEGMENT_SIZE: usize = 16;
    /// Status the device writes in the request's last byte.
    pub const OK: u8 = 0;
    pub const IO_ERROR: u8 = 1;
    pub const UNSUPPORTED: u8 = 2;

    /// A request is three buffers: this header (device reads), the data
    /// (device reads for a write, writes for a read), and one status
    /// byte (device writes).
    pub const HEADER_SIZE: usize = 16;

    /// The header, in the device's byte order: little-endian for one
    /// that speaks the modern interface, the CPU's own for a legacy one
    /// (K163) - the same on a little-endian CPU.
    pub fn header(kind: u32, sector: u64, little_endian: bool) -> [u8; HEADER_SIZE] {
        let mut header = [0u8; HEADER_SIZE];
        let (kind, sector) = if little_endian { (kind.to_le_bytes(), sector.to_le_bytes()) } else { (kind.to_ne_bytes(), sector.to_ne_bytes()) };
        header[0..4].copy_from_slice(&kind);
        // 4..8 reserved
        header[8..16].copy_from_slice(&sector);
        header
    }

    /// One discard segment: the first sector (u64), how many (u32), and
    /// flags (u32, 0: no "unmap" or zeroing promised) - in the device's
    /// byte order, as `header`.
    pub fn discard_segment(sector: u64, count: u32, little_endian: bool) -> [u8; DISCARD_SEGMENT_SIZE] {
        let mut segment = [0u8; DISCARD_SEGMENT_SIZE];
        if little_endian {
            segment[0..8].copy_from_slice(&sector.to_le_bytes());
            segment[8..12].copy_from_slice(&count.to_le_bytes());
        } else {
            segment[0..8].copy_from_slice(&sector.to_ne_bytes());
            segment[8..12].copy_from_slice(&count.to_ne_bytes());
        }
        segment
    }

    /// The disk's discard limits from the three configuration words at
    /// DISCARD_CONFIG (most sectors, most segments, alignment), where
    /// the feature was accepted: (granularity, most) for the block
    /// protocol - None for a device that offers it with no room (a most
    /// of 0, or no segment).
    pub fn discard_limits(most_sectors: u32, most_segments: u32, alignment: u32) -> Option<(u32, u32)> {
        (most_sectors > 0 && most_segments > 0).then_some((alignment.max(1), most_sectors))
    }
}

/// The network card: its queues, what goes before each frame, and its
/// configuration.
pub mod net {
    /// Frames the card received come back through queue 0; frames to
    /// send go into queue 1.
    pub const QUEUE_RECEIVE: u16 = 0;
    pub const QUEUE_TRANSMIT: u16 = 1;

    /// Feature bit: the card finishes a frame's checksum, as the
    /// header's NEEDS_CSUM says (K58).
    pub const FEATURE_CSUM: u32 = 1 << 0;
    /// Feature bit: the card checks what it receives, and says so in
    /// the header's DATA_VALID (K58).
    pub const FEATURE_GUEST_CSUM: u32 = 1 << 1;
    /// Feature bit: the card has an address of its own, in its
    /// configuration.
    pub const FEATURE_MAC: u32 = 1 << 5;
    /// Feature bit: the card may hand over TCP segments over IPv4 longer
    /// than a frame - joined by the host from many, as GRO does (K228
    /// step 3). Needs FEATURE_GUEST_CSUM.
    pub const FEATURE_GUEST_TSO4: u32 = 1 << 7;
    /// Feature bit: the card cuts TCP segments over IPv4 into frames
    /// (TSO, K58). Needs FEATURE_CSUM.
    pub const FEATURE_HOST_TSO4: u32 = 1 << 11;
    /// Feature bit: a frame received may take several receive buffers,
    /// as the header's `num_buffers` says (`merge`, K228 step 3) - and
    /// the header is then twelve bytes on the legacy interface too.
    pub const FEATURE_MRG_RXBUF: u32 = 1 << 15;
    /// Feature bit: the configuration says whether the link is up.
    pub const FEATURE_STATUS: u32 = 1 << 16;
    /// What this driver asks for, of what a card offers: its address,
    /// its link, checksums both ways and TSO (K58) - and joined segments
    /// coming in (K228 step 3), which take merged receive buffers: both,
    /// with the checked sums, or neither. Without them every receive
    /// buffer is one whole frame, as before. And the event index
    /// (net-fast-1, VIRTIO_F_EVENT_IDX as `blk` takes it since
    /// doorbell-1): the card asks for a doorbell only when it has
    /// stopped looking at a queue, and is asked for an interrupt only
    /// when the driver has stopped looking at one - one exit to the
    /// hypervisor a batch of frames, not one a frame.
    pub const fn accepted(offered: u32) -> u32 {
        let mut wanted = offered & (FEATURE_MAC | FEATURE_STATUS | FEATURE_CSUM | FEATURE_GUEST_CSUM | FEATURE_HOST_TSO4 | crate::ring::FEATURE_EVENT_IDX);
        // TSO without the checksum is not allowed.
        if wanted & FEATURE_CSUM == 0 {
            wanted &= !FEATURE_HOST_TSO4;
        }
        let joined = FEATURE_GUEST_TSO4 | FEATURE_MRG_RXBUF;
        if wanted & FEATURE_GUEST_CSUM != 0 && offered & joined == joined {
            wanted |= joined;
        }
        wanted
    }

    /// The header's fields (K58): flags, then what kind of segment it
    /// is, the headers' length, the segment's data in each frame, where
    /// the checksum starts and where it goes from there - each little-
    /// endian, from the header's start.
    pub const HEADER_FLAGS: usize = 0;
    pub const HEADER_GSO_TYPE: usize = 1;
    pub const HEADER_HDR_LEN: usize = 2;
    pub const HEADER_GSO_SIZE: usize = 4;
    pub const HEADER_CSUM_START: usize = 6;
    pub const HEADER_CSUM_OFFSET: usize = 8;
    /// Flags: the checksum is the card's to finish (going out), or still
    /// to be finished (coming in, from another guest of the same host).
    pub const FLAG_NEEDS_CSUM: u8 = 1;
    /// Flags, coming in: the card checked the checksums.
    pub const FLAG_DATA_VALID: u8 = 2;
    /// The segment kinds: none, and TCP over IPv4.
    pub const GSO_NONE: u8 = 0;
    pub const GSO_TCPV4: u8 = 1;

    /// In the configuration: the address, six bytes from here...
    pub const CONFIG_MAC: u32 = 0;
    /// ...and the status, 16 bits, whose lowest bit is "the link is up".
    pub const CONFIG_STATUS: u32 = 6;
    pub const STATUS_LINK_UP: u16 = 1;

    /// Every frame, in both directions, has this many bytes in front
    /// of it that are not on the wire: a note between driver and card
    /// about checksums and oversized frames. With none of those
    /// features accepted it is all zeroes going out, and ignored
    /// coming in.
    pub const HEADER_SIZE: usize = 10;
    /// The same header on a modern card (VERSION_1 accepted, K81): two
    /// bytes more, `num_buffers`, which the legacy interface has only
    /// with merged receive buffers - the modern one always.
    pub const HEADER_SIZE_MODERN: usize = 12;

    /// Whether the link is up, from what was accepted and the status
    /// in the configuration. A card that does not say is taken to be
    /// connected.
    pub const fn link_up(accepted: u32, status: u16) -> bool {
        accepted & FEATURE_STATUS == 0 || status & STATUS_LINK_UP != 0
    }
}

/// The input device (virtio-input): keyboards, mice and tablets. One
/// queue of events from the device - eight bytes each, Linux's input
/// events - and a configuration that answers questions: write what is
/// asked into `select` and `subsel`, then read `size` and that many
/// bytes of the answer.
pub mod input {
    /// Events come back through queue 0. (Queue 1 is for the driver to
    /// send to the device - a keyboard's lights - and is not used.)
    pub const QUEUE_EVENTS: u16 = 0;
    /// One event: type (u16), code (u16), value (u32), little-endian.
    pub const EVENT_SIZE: usize = 8;

    /// The configuration's fields, from its start.
    pub const CONFIG_SELECT: u32 = 0;
    pub const CONFIG_SUBSEL: u32 = 1;
    pub const CONFIG_SIZE: u32 = 2;
    /// Where the answer starts; at most 128 bytes of it.
    pub const CONFIG_ANSWER: u32 = 8;
    pub const ANSWER_MAX: usize = 128;

    /// Questions (`select`): the device's name, as text...
    pub const SELECT_NAME: u8 = 0x01;
    /// ...which codes of event type `subsel` it sends, a bit each...
    pub const SELECT_EVENT_BITS: u8 = 0x11;
    /// ...and the range of absolute axis `subsel`.
    pub const SELECT_ABS_INFO: u8 = 0x12;

    /// Event types, as the bits question names them.
    pub const EV_KEY: u8 = 0x01;
    pub const EV_REL: u8 = 0x02;
    pub const EV_ABS: u8 = 0x03;
    /// A key every keyboard has: 'A' (Linux's KEY_A).
    pub const KEY_A: u16 = 30;
    pub const BTN_LEFT: u16 = 0x110;

    /// One event, from its eight bytes.
    pub fn event(bytes: &[u8; EVENT_SIZE]) -> (u16, u16, u32) {
        (
            u16::from_le_bytes([bytes[0], bytes[1]]),
            u16::from_le_bytes([bytes[2], bytes[3]]),
            u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        )
    }

    /// Whether bit `n` is set in a bits answer (bit 0 is the low bit of
    /// the first byte).
    pub fn has_bit(bits: &[u8], n: u16) -> bool {
        bits.get(usize::from(n / 8)).is_some_and(|byte| byte & (1 << (n % 8)) != 0)
    }

    /// An absolute axis's range, from the first eight bytes of its
    /// answer: (min, max), each a u32 that holds an i32.
    pub fn abs_range(answer: &[u8]) -> Option<(i32, i32)> {
        let min = answer.get(0..4)?;
        let max = answer.get(4..8)?;
        Some((i32::from_le_bytes(min.try_into().ok()?), i32::from_le_bytes(max.try_into().ok()?)))
    }

    /// What a device is, from what it says it sends.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Kind {
        Keyboard,
        /// Says how far it moved.
        Mouse,
        /// Says where it is.
        Tablet,
        /// Says where each finger is (multitouch, Linux's protocol B:
        /// ABS_MT_SLOT, ABS_MT_POSITION_X and _Y) - QEMU's
        /// virtio-multitouch.
        Touchscreen,
        /// Nothing this system uses.
        Other,
    }

    /// A touchscreen's axes (Linux's numbers): the slot a finger's
    /// events are about, and where it is.
    pub const ABS_MT_SLOT: u16 = 0x2F;
    pub const ABS_MT_POSITION_X: u16 = 0x35;
    pub const ABS_MT_POSITION_Y: u16 = 0x36;

    /// The kind, from the answers to "which keys?", "which relative
    /// axes?" and "which absolute axes?". A keyboard has an 'A'; a
    /// pointer has a left button and axes.
    pub fn kind(keys: &[u8], relative: &[u8], absolute: &[u8]) -> Kind {
        if has_bit(keys, KEY_A) {
            Kind::Keyboard
        } else if [ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_POSITION_Y].iter().all(|&axis| has_bit(absolute, axis)) {
            // Before the tablet: a touchscreen may say ABS_X and ABS_Y
            // too (the first finger, for old readers); its fingers are
            // what counts. Only with slots (protocol B), which is what
            // `input::touch::Slots` reads: a protocol-A device - every
            // finger's position with no slot - would be one finger
            // jumping between them, so it stays a tablet (its ABS_X and
            // ABS_Y), or is nothing this system uses.
            Kind::Touchscreen
        } else if has_bit(absolute, 0) && has_bit(absolute, 1) {
            Kind::Tablet
        } else if has_bit(relative, 0) && has_bit(relative, 1) {
            Kind::Mouse
        } else {
            Kind::Other
        }
    }
}

/// Descriptor flags.
/// What both sides of a ring may agree on, whatever the device
/// (virtio 1.x, 2.7.10; the same bit for legacy devices).
pub mod ring {
    /// VIRTIO_F_EVENT_IDX (bit 29, doorbell-1, K281): each side says
    /// up to which entry it wants to hear - the driver in the available
    /// ring's last word (`used_event`: interrupt me when the used index
    /// passes it), the device in the used ring's last word
    /// (`avail_event`: notify me when the available index passes it).
    /// A device busy with a queue then asks for no doorbell while it
    /// still has requests to take, and each doorbell saved is an exit
    /// to the hypervisor saved (memrw-1 measured ~10 µs of a write's
    /// ~130 there).
    pub const FEATURE_EVENT_IDX: u32 = 1 << 29;

    /// Whether moving an index from `old` to `new` passed `event`: the
    /// other side asked to hear once the index went beyond `event`
    /// (vring_need_event, the spec's own formula). All three are u16
    /// counters that wrap, so the test is on differences: `event` lies
    /// in [old, new) exactly when new - event - 1 < new - old.
    pub fn need_event(event: u16, new: u16, old: u16) -> bool {
        new.wrapping_sub(event).wrapping_sub(1) < new.wrapping_sub(old)
    }
}

pub const DESC_NEXT: u16 = 1;
pub const DESC_WRITE: u16 = 2; // the device writes this buffer

const DESC_SIZE: usize = 16;
const PAGE: usize = 4096;

/// Where each part of a legacy queue of `size` entries lies, from the
/// start of its memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub size: u16,
    pub available: usize,
    pub used: usize,
    pub total: usize,
}

impl Layout {
    /// Descriptors, then the available ring, then - on the next page -
    /// the used ring. Legacy devices compute the same from the size, so
    /// only the start is ever told to them.
    pub const fn legacy(size: u16) -> Layout {
        let n = size as usize;
        let available = DESC_SIZE * n;
        let available_end = available + 2 + 2 + 2 * n + 2; // flags, idx, ring, used_event
        let used = available_end.next_multiple_of(PAGE);
        let used_end = used + 2 + 2 + 8 * n + 2; // flags, idx, ring of (id, len), avail_event
        Layout { size, available, used, total: used_end.next_multiple_of(PAGE) }
    }
}

/// One buffer of a request: physical address, length, and whether the
/// device writes it (else reads it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Buffer {
    pub physical: u64,
    pub length: u32,
    pub device_writes: bool,
}

/// The largest queue this driver keeps: every driver's queue area is
/// at most 32 KiB (`Layout::legacy(1024).total`), so none is bigger.
pub const QUEUE_MAX: usize = 1024;

/// What the driver knows of its descriptors, in its own memory: the
/// device cannot write it (virtio-used-1). Linux keeps the same
/// (`desc_state`, `desc_extra`). The descriptor table in the queue's
/// memory is written for the device and never read back: the device
/// may have changed it.
struct Shadow {
    /// The free list's and each chain's links.
    next: [u16; QUEUE_MAX],
    /// Each descriptor's buffer: physical address and length; and
    /// whether the device writes it (a bit each).
    physical: [u64; QUEUE_MAX],
    length: [u32; QUEUE_MAX],
    writes: [u64; QUEUE_MAX / 64],
    /// Per chain, by its head: how many descriptors; and whether it is
    /// with the device (a bit each).
    count: [u16; QUEUE_MAX],
    in_flight: [u64; QUEUE_MAX / 64],
}

fn bit(bits: &[u64], n: u16) -> bool {
    bits[usize::from(n) / 64] & 1 << (n % 64) != 0
}

fn set_bit(bits: &mut [u64], n: u16, on: bool) {
    let word = &mut bits[usize::from(n) / 64];
    if on {
        *word |= 1 << (n % 64);
    } else {
        *word &= !(1 << (n % 64));
    }
}

/// The driver's side of one virtqueue.
///
/// Free descriptors form a list in the driver's own `Shadow` (since
/// virtio-used-1: they were threaded through the descriptors' `next`
/// fields, which the device can write).
///
/// What the device gives back is untrusted: a used entry's id must be
/// the head of a chain that is with the device, or it is skipped; its
/// length is at most what the chain lets the device write, or it is cut
/// to that; a used index more than the ring's size ahead breaks the
/// queue (nothing more is taken from it). Each is counted (`lies`).
pub struct Queue {
    base: *mut u8,
    layout: Layout,
    free_head: u16,
    free_count: u16,
    /// The next entry of the available ring to fill.
    next_available: u16,
    /// The used-ring index already looked at.
    last_used: u16,
    /// The rings are little-endian: the modern interface's (virtio 1.0,
    /// `Queue::modern`). A legacy device reads them in the CPU's own
    /// order (`Queue::new`). The same on a little-endian CPU; on a big-
    /// endian one, a byte swap for every field (K163).
    little_endian: bool,
    /// For a device that does not see the CPUs' caches (K164): the
    /// physical address of `base`, and what makes a stretch of memory
    /// agree with them - (physical, length, before the device reads).
    sync: Option<(u64, fn(u64, u32, bool))>,
    shadow: Shadow,
    /// What the device gave back that was not so (see above).
    lies: u32,
    /// The used index ran more than a ring ahead: nothing is taken.
    broken: bool,
    /// VIRTIO_F_EVENT_IDX accepted (`event_idx`, doorbell-1): the
    /// device's `avail_event` says when to notify, and this queue's
    /// `used_event` when to be interrupted. Off: notify after every
    /// request, and the flags word for interrupts, as before.
    event_idx: bool,
    /// The available index the last `should_notify` looked from: the
    /// requests since then are the ones a doorbell would tell of.
    kicked_at: u16,
    /// `quiet(true)` asked: with event_idx, `used_event` is not moved
    /// on (the flags word is a hint the device ignores then).
    quiet: bool,
}

// SAFETY: the pointer is to memory the queue owns; it can move between
// threads with it.
unsafe impl Send for Queue {}

/// When to ask a device that has stopped giving anything back whether it
/// will ever again (virtio-reset-1): a driver reads its status - an exit
/// to the hypervisor on a VM - only once it has been stuck `after` ticks,
/// and then at most once each `after`, never while work comes back.
/// What "stuck" means is the driver's: no room to send, a request with
/// the device.
pub struct Stuck {
    after: u64,
    since: Option<u64>,
    asked: Option<u64>,
}

impl Stuck {
    pub const fn new(after: u64) -> Stuck {
        Stuck { after, since: None, asked: None }
    }

    /// At tick `now`, the device is `stuck` or not: whether to read its
    /// status now. Not stuck forgets when it began.
    pub fn ask(&mut self, now: u64, stuck: bool) -> bool {
        if !stuck {
            self.since = None;
            self.asked = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let due = now.saturating_sub(since) >= self.after && self.asked.is_none_or(|at| now.saturating_sub(at) >= self.after);
        if due {
            self.asked = Some(now);
        }
        due
    }
}

impl Queue {
    /// Sets up a queue in the `layout.total` bytes at `base`, zeroing
    /// them.
    ///
    /// # Safety
    /// `base` must be valid for `layout.total` bytes, 4096-aligned, and
    /// used for nothing else while the queue (or the device) uses it.
    pub unsafe fn new(base: *mut u8, layout: Layout) -> Queue {
        // SAFETY: the caller's promise.
        unsafe { Queue::in_order(base, layout, false) }
    }

    /// The same, for a device that speaks the modern interface (virtio
    /// 1.0, VERSION_1 accepted): its rings are little-endian, whatever
    /// the CPU's order. A legacy device's are the CPU's: `new`.
    ///
    /// # Safety
    /// As for `new`.
    pub unsafe fn modern(base: *mut u8, layout: Layout) -> Queue {
        // SAFETY: the caller's promise.
        unsafe { Queue::in_order(base, layout, true) }
    }

    /// # Safety
    /// As for `new`.
    unsafe fn in_order(base: *mut u8, layout: Layout, little_endian: bool) -> Queue {
        assert!(usize::from(layout.size) <= QUEUE_MAX && layout.size > 0, "a queue of {} descriptors: at most QUEUE_MAX", layout.size);
        base.write_bytes(0, layout.total);
        let shadow = Shadow {
            next: core::array::from_fn(|n| (n as u16).wrapping_add(1)), // the free list: each the one after
            physical: [0; QUEUE_MAX],
            length: [0; QUEUE_MAX],
            writes: [0; QUEUE_MAX / 64],
            count: [0; QUEUE_MAX],
            in_flight: [0; QUEUE_MAX / 64],
        };
        Queue {
            base,
            layout,
            free_head: 0,
            free_count: layout.size,
            next_available: 0,
            last_used: 0,
            little_endian,
            sync: None,
            shadow,
            lies: 0,
            broken: false,
            event_idx: false,
            kicked_at: 0,
            quiet: false,
        }
    }

    /// How many times the device gave back what it was not given, or
    /// said it wrote more than it could (`Queue`'s comment).
    pub fn lies(&self) -> u32 {
        self.lies
    }

    /// Whether the device moved its used index more than a ring ahead:
    /// the queue is not used again.
    pub fn broken(&self) -> bool {
        self.broken
    }

    pub fn size(&self) -> u16 {
        self.layout.size
    }

    /// Where the queue's memory starts (`new`'s `base`).
    pub fn base(&self) -> *mut u8 {
        self.base
    }

    /// For a device that does not see the CPUs' caches (K164): `sync`
    /// is called on the rings and on each request's buffers - before the
    /// device reads what the driver wrote (true), and around its writing
    /// (false). `physical` is the queue memory's physical address.
    pub fn sync_with(&mut self, physical: u64, sync: fn(u64, u32, bool)) {
        self.sync = Some((physical, sync));
        // The rings as `new` left them.
        sync(physical, self.layout.total as u32, true);
    }

    /// Calls the sync on `length` bytes at `offset` of the queue memory.
    fn sync_rings(&self, offset: usize, length: usize, to_device: bool) {
        if let Some((physical, sync)) = self.sync {
            sync(physical + offset as u64, length as u32, to_device);
        }
    }

    /// Asks the device not to interrupt when it has finished with a
    /// buffer of this queue (or, with false, to do so again). A hint,
    /// which a device may ignore: for a queue the driver looks at when
    /// it wants to anyway. (The first 16 bits of the available ring;
    /// bit 0 is "no interrupt, please".)
    pub fn quiet(&mut self, quiet: bool) {
        self.write16(self.layout.available, u16::from(quiet));
        self.quiet = quiet;
        if self.event_idx {
            // With EVENT_IDX the device reads `used_event`, not the
            // flags. Quiet: an event it has passed already (one behind
            // what was taken), so no interrupt until the index wraps
            // round to it - one stray interrupt in 65536, harmless.
            // Not quiet: the next entry it gives back.
            let event = if quiet { self.last_used.wrapping_sub(1) } else { self.last_used };
            self.write16(self.used_event_at(), event);
            fence(Ordering::SeqCst);
            self.sync_rings(self.used_event_at(), 2, true);
        }
    }

    /// Uses VIRTIO_F_EVENT_IDX (doorbell-1): only once the device has
    /// accepted it - before any request, as negotiation comes first.
    /// Both event words are zero (`new` zeroed the rings), which asks
    /// for the first doorbell and the first interrupt: nothing is
    /// missed at the start.
    pub fn use_event_idx(&mut self) {
        self.event_idx = true;
    }

    /// Whether EVENT_IDX is in use.
    pub fn event_idx(&self) -> bool {
        self.event_idx
    }

    /// Where the available ring's `used_event` is: after its ring.
    fn used_event_at(&self) -> usize {
        self.layout.available + 4 + 2 * self.layout.size as usize
    }

    /// Where the used ring's `avail_event` is: after its ring.
    fn avail_event_at(&self) -> usize {
        self.layout.used + 4 + 8 * self.layout.size as usize
    }

    /// After `submit`s: whether the device must be notified of them.
    /// Without EVENT_IDX, always (as before doorbell-1). With it, only
    /// if the available index passed the device's `avail_event` since
    /// the last call - the device, still taking requests, said it will
    /// look again by itself (it reads the available index after it
    /// writes `avail_event`, and `submit` moved the index with a full
    /// fence before this reads the word: one of the two sees the
    /// other).
    pub fn should_notify(&mut self) -> bool {
        let (old, new) = (self.kicked_at, self.next_available);
        self.kicked_at = new;
        if !self.event_idx {
            return true;
        }
        if old == new {
            return false; // nothing new to tell
        }
        fence(Ordering::SeqCst);
        self.sync_rings(self.avail_event_at(), 2, false);
        let event = self.read16(self.avail_event_at());
        ring::need_event(event, new, old)
    }

    pub fn free(&self) -> u16 {
        self.free_count
    }

    // Volatile: the device reads and writes this memory behind the
    // compiler's back.
    // In the device's byte order (`little_endian`), every field.
    fn write16(&mut self, offset: usize, value: u16) {
        let value = if self.little_endian { value.to_le() } else { value };
        // SAFETY: `new`'s contract; every offset is inside the layout.
        unsafe { (self.base.add(offset) as *mut u16).write_volatile(value) }
    }

    fn read16(&self, offset: usize) -> u16 {
        // SAFETY: as for write16.
        let value = unsafe { (self.base.add(offset) as *const u16).read_volatile() };
        if self.little_endian { u16::from_le(value) } else { value }
    }

    fn read32(&self, offset: usize) -> u32 {
        // SAFETY: as for write16.
        let value = unsafe { (self.base.add(offset) as *const u32).read_volatile() };
        if self.little_endian { u32::from_le(value) } else { value }
    }

    fn write_descriptor(&mut self, index: u16, buffer: &Buffer, next: Option<u16>) {
        let at = index as usize * DESC_SIZE;
        let (physical, length) = if self.little_endian {
            (buffer.physical.to_le(), buffer.length.to_le())
        } else {
            (buffer.physical, buffer.length)
        };
        // SAFETY: as for write16.
        unsafe {
            (self.base.add(at) as *mut u64).write_volatile(physical);
            (self.base.add(at + 8) as *mut u32).write_volatile(length);
        }
        let flags = if buffer.device_writes { DESC_WRITE } else { 0 } | if next.is_some() { DESC_NEXT } else { 0 };
        self.write16(at + 12, flags);
        self.write16(at + 14, next.unwrap_or(0));
    }

    /// Offers the device one request made of `buffers`, chained in that
    /// order. Returns the chain's first descriptor - its id when it
    /// comes back - or None if the queue has too few free descriptors.
    /// The device has to be notified afterwards.
    pub fn submit(&mut self, buffers: &[Buffer]) -> Option<u16> {
        if buffers.is_empty() || buffers.len() > self.free_count as usize {
            return None;
        }
        // A buffer of length 0 breaks the device for good: QEMU stops
        // the queue ("zero sized buffers are not allowed") until a reset
        // (virtio-zero-1). Refused here, whatever the driver.
        if buffers.iter().any(|buffer| buffer.length == 0) {
            return None;
        }
        // Take descriptors off the free list, and fill them.
        let head = self.free_head;
        let mut index = head;
        for (n, buffer) in buffers.iter().enumerate() {
            let next_free = self.shadow.next[usize::from(index)];
            let last = n + 1 == buffers.len();
            self.write_descriptor(index, buffer, (!last).then_some(next_free));
            let i = usize::from(index);
            self.shadow.physical[i] = buffer.physical;
            self.shadow.length[i] = buffer.length;
            set_bit(&mut self.shadow.writes, index, buffer.device_writes);
            if last {
                self.free_head = next_free;
            }
            index = next_free;
        }
        self.free_count -= buffers.len() as u16;
        self.shadow.count[usize::from(head)] = buffers.len() as u16;
        set_bit(&mut self.shadow.in_flight, head, true);

        // Into the available ring - and only then make it visible by
        // moving the index: the device may look the moment it moves.
        let slot = self.layout.available + 4 + 2 * (self.next_available % self.layout.size) as usize;
        self.write16(slot, head);
        self.next_available = self.next_available.wrapping_add(1);
        fence(Ordering::SeqCst);
        // A device that does not see the caches (K164): what it will read
        // written back - the buffers, the descriptors and the ring entry -
        // before the index tells it to; and the buffers it will write
        // forgotten, so that no line the CPU held lands on them later.
        if let Some((_, sync)) = self.sync {
            for buffer in buffers {
                sync(buffer.physical, buffer.length, !buffer.device_writes);
            }
            self.sync_rings(0, self.layout.available + 4 + 2 * self.layout.size as usize, true);
        }
        self.write16(self.layout.available + 2, self.next_available);
        fence(Ordering::SeqCst);
        self.sync_rings(self.layout.available + 2, 2, true);
        Some(head)
    }

    /// A request the device has finished: (its id, bytes it wrote). Its
    /// descriptors are free again.
    ///
    /// Only two things here come from the device, and both are checked
    /// (virtio-used-1): the id - the head of a chain that is with the
    /// device, or the entry is skipped - and the length - at most what
    /// the chain lets it write, or cut to that. Freeing walks the
    /// driver's own record of the chain, never the descriptor table. A
    /// used index more than a ring ahead of what was taken breaks the
    /// queue: None from then on.
    pub fn take_used(&mut self) -> Option<(u16, u32)> {
        loop {
            if self.broken {
                return None;
            }
            // What the device wrote, read from memory rather than from a
            // line the CPU still held (K164).
            self.sync_rings(self.layout.used, 4 + 8 * self.layout.size as usize, false);
            let index = self.read16(self.layout.used + 2);
            if index == self.last_used {
                if !self.event_idx || self.quiet {
                    return None;
                }
                // Interrupt me at the next entry (EVENT_IDX, doorbell-
                // 1) - then look once more: an entry the device wrote
                // before it could see this word was judged by the old
                // one, and may have raised no interrupt. Seen here, it
                // is taken now; otherwise the device sees the new word
                // before its next entry (the fence), and interrupts.
                let at = self.used_event_at();
                self.write16(at, self.last_used);
                fence(Ordering::SeqCst);
                self.sync_rings(at, 2, true);
                self.sync_rings(self.layout.used + 2, 2, false);
                if self.read16(self.layout.used + 2) == self.last_used {
                    return None;
                }
                continue;
            }
            if index.wrapping_sub(self.last_used) > self.layout.size {
                self.broken = true;
                self.lies = self.lies.saturating_add(1);
                return None;
            }
            fence(Ordering::SeqCst); // read the entry only after seeing the index
            let entry = self.layout.used + 4 + 8 * (self.last_used % self.layout.size) as usize;
            let (id, length) = (self.read32(entry), self.read32(entry + 4));
            self.last_used = self.last_used.wrapping_add(1);
            // An id outside the ring, or not a chain's head with the
            // device (never given, or given back already): skipped.
            let Ok(id) = u16::try_from(id) else {
                self.lies = self.lies.saturating_add(1);
                continue;
            };
            if id >= self.layout.size || !bit(&self.shadow.in_flight, id) {
                self.lies = self.lies.saturating_add(1);
                continue;
            }
            set_bit(&mut self.shadow.in_flight, id, false);
            // Back onto the free list, by the driver's own links - and,
            // for a device that does not see the caches (K164), what the
            // CPU held of each buffer it wrote forgotten. What the chain
            // lets the device write: the most it can have written.
            let count = self.shadow.count[usize::from(id)];
            let mut tail = id;
            let mut writable: u32 = 0;
            for n in 0..count {
                let i = usize::from(tail);
                if bit(&self.shadow.writes, tail) {
                    writable = writable.saturating_add(self.shadow.length[i]);
                    if let Some((_, sync)) = self.sync {
                        sync(self.shadow.physical[i], self.shadow.length[i], false);
                    }
                }
                if n + 1 < count {
                    tail = self.shadow.next[i];
                }
            }
            self.shadow.next[usize::from(tail)] = self.free_head;
            self.free_head = id;
            self.free_count += count;
            if length > writable {
                self.lies = self.lies.saturating_add(1);
            }
            return Some((id, length.min(writable)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_device_is_asked_after_a_while_then_once_each_while() {
        let mut stuck = Stuck::new(100);
        // Never while work comes back.
        assert!(!stuck.ask(0, false));
        assert!(!stuck.ask(1000, false));
        // Stuck from 1000: not at once, nor just before 100 ticks.
        assert!(!stuck.ask(1000, true));
        assert!(!stuck.ask(1099, true));
        assert!(stuck.ask(1100, true));
        // Asked: not again until 100 more.
        assert!(!stuck.ask(1101, true));
        assert!(!stuck.ask(1199, true));
        assert!(stuck.ask(1200, true));
        // Unstuck forgets: the next stretch waits its 100 again.
        assert!(!stuck.ask(1201, false));
        assert!(!stuck.ask(1250, true));
        assert!(!stuck.ask(1349, true));
        assert!(stuck.ask(1350, true));
        // A clock that goes back (saturating): not asked again early.
        assert!(!stuck.ask(1300, true));
    }

    #[test]
    fn a_buffer_of_length_0_is_never_offered() {
        let layout = Layout::legacy(8);
        let memory = Memory::new(layout.total);
        // SAFETY: the test's own memory, as big as the layout.
        let mut queue = unsafe { Queue::new(memory.0, layout) };
        let header = Buffer { physical: 0x1000, length: 16, device_writes: false };
        let empty = Buffer { physical: 0x2000, length: 0, device_writes: true };
        assert!(queue.submit(&[header, empty]).is_none());
        // Nothing taken, nothing offered: the ring as it was.
        assert_eq!(queue.free(), 8);
        assert_eq!(queue.read16(queue.layout.available + 2), 0);
        assert!(queue.submit(&[header, Buffer { length: 1, ..empty }]).is_some());
    }

    #[test]
    fn console_slots_are_free_until_the_device_gives_them_back() {
        use console::{Slots, SLOTS};
        let mut slots = Slots::new();
        assert_eq!((slots.free(), slots.held()), (Some(0), 0));
        for n in 0..SLOTS {
            let slot = slots.free().expect("a free slot");
            assert_eq!(slot, n, "the lowest free first");
            slots.given(slot, 100 + n as u16);
        }
        assert_eq!((slots.free(), slots.held()), (None, SLOTS), "all held: none free");
        // Given back out of order: each frees its own slot.
        assert!(slots.returned(103));
        assert!(slots.returned(100));
        assert_eq!((slots.free(), slots.held()), (Some(0), SLOTS - 2));
        // A head never given, or given back twice: refused, nothing freed.
        assert!(!slots.returned(999));
        assert!(!slots.returned(103));
        assert_eq!(slots.held(), SLOTS - 2);
        slots.given(0, 200);
        assert_eq!(slots.free(), Some(3));
    }

    /// usb-hotplug-fix-1: what logd sent before vconsole's stop is all
    /// written, in order; an ASK answered instead; the stop's time bounds
    /// it; a failed put ends it.
    #[test]
    fn a_console_told_to_stop_writes_what_is_waiting() {
        use console::{drain, Drained, Taken, ASK};
        use std::vec::Vec;
        let run = |waiting: &[&[u8]], closed: bool, looks: usize, fail_at: Option<usize>| {
            let mut queue: Vec<Vec<u8>> = waiting.iter().map(|m| m.to_vec()).collect();
            queue.reverse();
            let (mut written, mut answered, mut looked) = (Vec::new(), 0, 0);
            let mut buffer = [0u8; 64];
            let done = drain(
                &mut buffer,
                |into: &mut [u8]| match queue.pop() {
                    Some(m) => {
                        into[..m.len()].copy_from_slice(&m);
                        Taken::Message(m.len())
                    }
                    None if closed => Taken::Closed,
                    None => Taken::Empty,
                },
                |bytes: &[u8]| {
                    if fail_at == Some(written.len()) {
                        return Err("gone");
                    }
                    written.push(bytes.to_vec());
                    Ok(())
                },
                || answered += 1,
                || {
                    looked += 1;
                    looked > looks
                },
            );
            (done, written, answered, queue.len())
        };
        let (done, written, answered, left) = run(&[b"one", ASK, b"two", b"three"], false, 100, None);
        assert_eq!(done, Ok(Drained { written: 3, cut: false }));
        assert_eq!(written, [b"one".to_vec(), b"two".to_vec(), b"three".to_vec()], "every one, in order, the ASK not written");
        assert_eq!((answered, left), (1, 0));
        // Its writer gone: what was left is written all the same.
        let (done, written, _, _) = run(&[b"last"], true, 100, None);
        assert_eq!((done, written.len()), (Ok(Drained { written: 1, cut: false }), 1));
        // Nothing waiting: nothing written, at once.
        assert_eq!(run(&[], false, 100, None).0, Ok(Drained { written: 0, cut: false }));
        // The time over after two looks: two written, the rest left.
        let (done, written, _, left) = run(&[b"a", b"b", b"c", b"d"], false, 2, None);
        assert_eq!((done, written.len(), left), (Ok(Drained { written: 2, cut: true }), 2, 2));
        // The device gone at the second: its error, the first written.
        let (done, written, _, _) = run(&[b"a", b"b", b"c"], false, 100, Some(1));
        assert_eq!((done, written.len()), (Err("gone"), 1));
    }

    #[test]
    fn an_input_device_is_known_by_what_it_sends() {
        use input::*;
        assert_eq!(event(&[1, 0, 30, 0, 1, 0, 0, 0]), (1, 30, 1));
        assert_eq!(event(&[3, 0, 1, 0, 0xFF, 0x7F, 0, 0]), (3, 1, 0x7FFF));
        assert_eq!(event(&[2, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF]).2 as i32, -2);
        // Bits: KEY_A is bit 30 - byte 3, bit 6.
        let mut keys = [0u8; 16];
        keys[3] = 1 << 6;
        assert!(has_bit(&keys, KEY_A) && !has_bit(&keys, 29) && !has_bit(&keys, 500));
        let mut buttons = [0u8; 40];
        buttons[(BTN_LEFT / 8) as usize] = 1 << (BTN_LEFT % 8);
        assert_eq!(kind(&keys, &[], &[]), Kind::Keyboard);
        assert_eq!(kind(&buttons, &[0b11], &[]), Kind::Mouse);
        assert_eq!(kind(&buttons, &[], &[0b11]), Kind::Tablet);
        assert_eq!(kind(&buttons, &[0b01], &[0b10]), Kind::Other);
        assert_eq!(kind(&[], &[], &[]), Kind::Other);
        // A touchscreen (touch-2): slots and both MT axes - even with
        // ABS_X and ABS_Y, and before a tablet. Without slots (protocol
        // A) it is the tablet its ABS_X and ABS_Y make it, or nothing.
        let axes = |bits: &[u16]| {
            let mut a = [0u8; 8];
            for &bit in bits {
                a[usize::from(bit / 8)] |= 1 << (bit % 8);
            }
            a
        };
        assert_eq!(kind(&buttons, &[], &axes(&[ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_POSITION_Y])), Kind::Touchscreen);
        assert_eq!(kind(&buttons, &[], &axes(&[0, 1, ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_POSITION_Y])), Kind::Touchscreen);
        assert_eq!(kind(&buttons, &[], &axes(&[0, 1, ABS_MT_POSITION_X, ABS_MT_POSITION_Y])), Kind::Tablet);
        assert_eq!(kind(&buttons, &[], &axes(&[ABS_MT_POSITION_X, ABS_MT_POSITION_Y])), Kind::Other);
        assert_eq!(kind(&buttons, &[], &axes(&[ABS_MT_SLOT, ABS_MT_POSITION_X])), Kind::Other);
        assert_eq!(abs_range(&[0, 0, 0, 0, 0xFF, 0x7F, 0, 0, 9, 9]), Some((0, 32767)));
        assert_eq!(abs_range(&[0xFF, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0]), Some((-1, 1)));
        assert_eq!(abs_range(&[1, 2, 3]), None);
    }

    /// A fake set of registers: the first four, as given.
    fn registers(values: [u32; 4]) -> impl Fn(u32) -> u32 {
        move |offset| {
            assert!(offset % 4 == 0 && offset < 16, "read of register {offset:#x}");
            values[offset as usize / 4]
        }
    }

    #[test]
    fn a_queue_is_as_big_as_the_device_and_the_memory_allow() {
        use mmio::queue_size;
        // QEMU's answer (1024) and the block driver's 32 KiB: all of
        // it fits, exactly.
        assert_eq!(Layout::legacy(1024).total, 0x8000);
        assert_eq!(queue_size(1024, 0x8000), Some(1024));
        // One byte less room: the next size down.
        assert_eq!(queue_size(1024, 0x7FFF), Some(512));
        // The device's limit, when that is the smaller.
        assert_eq!(queue_size(8, 0x8000), Some(8));
        // Not a power of two: the one below.
        assert_eq!(queue_size(100, 0x8000), Some(64));
        // More than virtio allows is not believed.
        assert_eq!(queue_size(u32::MAX, usize::MAX), Some(32768));
        // No queue; no room for any.
        assert_eq!(queue_size(0, 0x8000), None);
        assert_eq!(queue_size(1024, 0x1000), None);
        assert_eq!(queue_size(1, 0x8000), None);
        // Whatever is chosen fits.
        for room in [0x2000, 0x3000, 0x5000, 0x10000] {
            let size = queue_size(4096, room).unwrap();
            assert!(Layout::legacy(size).total <= room);
            assert!(Layout::legacy(size * 2).total > room || size == 4096);
        }
    }

    #[test]
    fn a_place_says_what_is_in_it() {
        use mmio::{identify, Identity, Nothing};
        let disk = identify(registers([0x7472_6976, 1, 2, 0x554D_4551])).unwrap();
        assert_eq!(disk, Identity { version: 1, device: 2, vendor: 0x554D_4551 });
        assert_eq!((disk.kind(), disk.interface()), ("block device", "legacy"));
        let modern = identify(registers([0x7472_6976, 2, 4, 0])).unwrap();
        assert_eq!((modern.kind(), modern.interface()), ("source of random numbers", "modern"));
        assert_eq!(identify(registers([0x7472_6976, 2, 99, 0])).unwrap().kind(), "device of a kind not known here");
        // Empty: the usual case, and not an error to report.
        assert_eq!(identify(registers([0x7472_6976, 1, 0, 0x554D_4551])), Err(Nothing::Empty));
        assert_eq!(identify(registers([0x7472_6976, 3, 2, 0])), Err(Nothing::UnknownVersion { version: 3 }));
    }

    #[test]
    fn nothing_is_believed_before_the_magic_number() {
        use mmio::{identify, Nothing, MAGIC};
        // Not virtio registers: only the first one may be read.
        let read = |offset| {
            assert_eq!(offset, MAGIC, "read past a wrong magic number");
            0xFFFF_FFFF
        };
        assert_eq!(identify(read), Err(Nothing::NotVirtio { magic: 0xFFFF_FFFF }));
        assert_eq!(&mmio::MAGIC_VALUE.to_le_bytes(), b"virt");
    }

    /// Page-aligned memory, with "physical" addresses = host addresses.
    struct Memory(*mut u8, usize);

    impl Memory {
        fn new(bytes: usize) -> Memory {
            let layout = std::alloc::Layout::from_size_align(bytes, PAGE).unwrap();
            // SAFETY: non-zero size; freed in Drop.
            Memory(unsafe { std::alloc::alloc_zeroed(layout) }, bytes)
        }
    }

    impl Drop for Memory {
        fn drop(&mut self) {
            // SAFETY: allocated in new with this layout.
            unsafe { std::alloc::dealloc(self.0, std::alloc::Layout::from_size_align(self.1, PAGE).unwrap()) }
        }
    }

    /// A simulated block device: reads the available ring the way the
    /// hardware does, carries out each request on a disk held in a Vec,
    /// and returns it on the used ring.
    struct Disk {
        base: *mut u8,
        layout: Layout,
        seen: u16,
        sectors: Vec<[u8; 512]>,
    }

    unsafe fn rd<T: Copy>(address: u64) -> T {
        (address as *const T).read_volatile()
    }

    unsafe fn wr<T>(address: u64, value: T) {
        (address as *mut T).write_volatile(value)
    }

    impl Disk {
        /// Handles everything new; returns how many requests.
        fn run(&mut self) -> usize {
            let base = self.base as u64;
            let available = base + self.layout.available as u64;
            let used = base + self.layout.used as u64;
            let mut handled = 0;
            // SAFETY: the test's queue memory and buffers.
            unsafe {
                while self.seen != rd::<u16>(available + 2) {
                    let head: u16 = rd(available + 4 + 2 * (self.seen % self.layout.size) as u64);
                    // Collect the chain.
                    let mut chain = Vec::new();
                    let mut index = head;
                    loop {
                        let d = base + 16 * index as u64;
                        let (address, length, flags, next) = (rd::<u64>(d), rd::<u32>(d + 8), rd::<u16>(d + 12), rd::<u16>(d + 14));
                        chain.push((address, length, flags));
                        if flags & DESC_NEXT == 0 {
                            break;
                        }
                        index = next;
                    }
                    let (header, data, status) = (chain[0], chain[1], chain[2]);
                    assert_eq!(header.2 & DESC_WRITE, 0, "the header is the device's to read");
                    assert_ne!(status.2 & DESC_WRITE, 0, "the status is the device's to write");
                    let kind: u32 = rd(header.0);
                    let sector: u64 = rd(header.0 + 8);
                    let mut written = 1;
                    let result = match (kind, self.sectors.get_mut(sector as usize)) {
                        (block::READ, Some(contents)) => {
                            assert_ne!(data.2 & DESC_WRITE, 0);
                            std::ptr::copy_nonoverlapping(contents.as_ptr(), data.0 as *mut u8, 512);
                            written += 512;
                            block::OK
                        }
                        (block::WRITE, Some(contents)) => {
                            assert_eq!(data.2 & DESC_WRITE, 0);
                            std::ptr::copy_nonoverlapping(data.0 as *const u8, contents.as_mut_ptr(), 512);
                            block::OK
                        }
                        (block::READ | block::WRITE, None) => block::IO_ERROR,
                        _ => block::UNSUPPORTED,
                    };
                    wr(status.0, result);
                    let used_index: u16 = rd(used + 2);
                    let entry = used + 4 + 8 * (used_index % self.layout.size) as u64;
                    wr(entry, u32::from(head));
                    wr(entry + 4, written as u32);
                    wr(used + 2, used_index.wrapping_add(1));
                    self.seen = self.seen.wrapping_add(1);
                    handled += 1;
                }
            }
            handled
        }
    }

    /// Aligned as the driver's DMA memory is: the device reads the
    /// header's sector as a u64.
    #[repr(C, align(16))]
    struct Request {
        header: [u8; 16],
        data: [u8; 512],
        status: u8,
    }

    fn buffers(r: &mut Request, read: bool) -> [Buffer; 3] {
        [
            Buffer { physical: r.header.as_ptr() as u64, length: 16, device_writes: false },
            Buffer { physical: r.data.as_mut_ptr() as u64, length: 512, device_writes: read },
            Buffer { physical: &mut r.status as *mut u8 as u64, length: 1, device_writes: true },
        ]
    }

    fn setup(size: u16) -> (Memory, Queue, Disk) {
        let layout = Layout::legacy(size);
        let memory = Memory::new(layout.total);
        // SAFETY: fresh, aligned, big enough, used only by these two.
        let queue = unsafe { Queue::new(memory.0, layout) };
        let disk = Disk { base: memory.0, layout, seen: 0, sectors: vec![[0; 512]; 64] };
        (memory, queue, disk)
    }


    /// A device that lies: it writes the used ring as it pleases. A
    /// legacy ring, so in the CPU's own byte order (bigendian-virtio).
    fn give_back(memory: &Memory, layout: Layout, id: u32, length: u32) {
        let used = memory.0 as u64 + layout.used as u64;
        // SAFETY: the test's queue memory.
        unsafe {
            let index: u16 = rd(used + 2);
            let entry = used + 4 + 8 * (index % layout.size) as u64;
            wr(entry, id);
            wr(entry + 4, length);
            wr(used + 2, index.wrapping_add(1));
        }
    }

    /// Two chains with the device: a read (header, 512 written, status)
    /// and a write (header, 512 read, status).
    fn two_requests(queue: &mut Queue, read: &mut Request, write: &mut Request) -> (u16, u16) {
        (queue.submit(&buffers(read, true)).unwrap(), queue.submit(&buffers(write, false)).unwrap())
    }

    fn request() -> Request {
        Request { header: [0; 16], data: [0; 512], status: 0 }
    }

    /// Two reads (a zeroed header is a read of sector 0).
    fn reads(queue: &mut Queue, a: &mut Request, b: &mut Request) {
        queue.submit(&buffers(a, true)).unwrap();
        queue.submit(&buffers(b, true)).unwrap();
    }

    #[test]
    fn need_event_is_the_spec_s_formula_across_the_wrap() {
        use ring::need_event;
        // The event in [old, new): passed.
        assert!(need_event(4, 5, 4));
        assert!(need_event(4, 9, 4));
        assert!(need_event(8, 9, 4));
        // Not yet reached, or behind old: not passed.
        assert!(!need_event(5, 5, 4));
        assert!(!need_event(9, 9, 4));
        assert!(!need_event(3, 9, 4));
        // Nothing moved: never.
        assert!(!need_event(4, 4, 4));
        // Across 65535 -> 0.
        assert!(need_event(0xFFFF, 1, 0xFFFE));
        assert!(need_event(0, 1, 0xFFFE));
        assert!(!need_event(1, 1, 0xFFFE));
        assert!(!need_event(0xFFFD, 1, 0xFFFE));
        // The whole 16-bit space, against the plain definition.
        for old in [0u16, 1, 0x7FFF, 0xFFF0, 0xFFFF] {
            for step in [1u16, 2, 7, 300] {
                let new = old.wrapping_add(step);
                for back in 0..400u16 {
                    let event = new.wrapping_sub(back);
                    let passed = (0..step).any(|n| old.wrapping_add(n) == event);
                    assert_eq!(need_event(event, new, old), passed, "event {event} new {new} old {old}");
                }
            }
        }
    }

    /// The device's `avail_event`, as QEMU writes it: in the used ring's
    /// last word.
    fn ask_doorbell_at(memory: &Memory, layout: Layout, event: u16) {
        let at = memory.0 as u64 + (layout.used + 4 + 8 * layout.size as usize) as u64;
        // SAFETY: the test's queue memory.
        unsafe { wr(at, event) }
    }

    /// The driver's `used_event`: the available ring's last word.
    fn used_event(memory: &Memory, layout: Layout) -> u16 {
        let at = memory.0 as u64 + (layout.available + 4 + 2 * layout.size as usize) as u64;
        // SAFETY: the test's queue memory.
        unsafe { rd(at) }
    }

    #[test]
    fn without_event_idx_every_submit_is_notified_and_used_event_left_alone() {
        let (memory, mut queue, mut disk) = setup(8);
        let layout = Layout::legacy(8);
        ask_doorbell_at(&memory, layout, 100); // ignored: not accepted
        let (mut a, mut b) = (request(), request());
        reads(&mut queue, &mut a, &mut b);
        assert!(queue.should_notify());
        assert!(queue.should_notify(), "as before doorbell-1: always");
        disk.run();
        while queue.take_used().is_some() {}
        assert_eq!(used_event(&memory, layout), 0);
    }

    #[test]
    fn with_event_idx_the_doorbell_rings_only_when_the_device_asked() {
        let (memory, mut queue, mut disk) = setup(16);
        let layout = Layout::legacy(16);
        queue.use_event_idx();
        let (mut a, mut b, mut c) = (request(), request(), request());
        // Both words zero at the start: the first request rings.
        queue.submit(&buffers(&mut a, true)).unwrap();
        assert!(queue.should_notify());
        assert!(!queue.should_notify(), "nothing new since");
        // The device, still busy, asks to hear at entry 3: entry 1 (the
        // index moving 1 -> 2) needs no doorbell.
        ask_doorbell_at(&memory, layout, 3);
        queue.submit(&buffers(&mut b, true)).unwrap();
        assert!(!queue.should_notify());
        // Entry 2 (2 -> 3) not either; entry 3 (3 -> 4) passes it.
        queue.submit(&buffers(&mut c, true)).unwrap();
        assert!(!queue.should_notify());
        let mut d = request();
        queue.submit(&buffers(&mut d, true)).unwrap();
        assert!(queue.should_notify());
        // Two at once, the event inside the batch: rung.
        disk.run();
        while queue.take_used().is_some() {}
        ask_doorbell_at(&memory, layout, 5);
        let (mut e, mut f) = (request(), request());
        reads(&mut queue, &mut e, &mut f);
        assert!(queue.should_notify(), "the index moved 4 -> 6, past 5");
    }

    #[test]
    fn with_event_idx_taking_everything_asks_for_the_next_interrupt() {
        let (memory, mut queue, mut disk) = setup(8);
        let layout = Layout::legacy(8);
        queue.use_event_idx();
        let (mut a, mut b) = (request(), request());
        reads(&mut queue, &mut a, &mut b);
        disk.run();
        assert!(queue.take_used().is_some());
        assert!(queue.take_used().is_some());
        assert_eq!(queue.take_used(), None);
        assert_eq!(used_event(&memory, layout), 2, "interrupt me when entry 2 comes back");
        // Quiet: an event already passed - no interrupt; and not moved on.
        queue.quiet(true);
        assert_eq!(used_event(&memory, layout), 1);
        let (mut c, mut d) = (request(), request());
        reads(&mut queue, &mut c, &mut d);
        disk.run();
        while queue.take_used().is_some() {}
        assert_eq!(used_event(&memory, layout), 1, "quiet: left where it was");
        queue.quiet(false);
        assert_eq!(used_event(&memory, layout), 4);
    }

    #[test]
    fn with_event_idx_an_entry_given_back_meanwhile_is_still_taken() {
        // An entry given back after the driver found the ring empty and
        // armed `used_event` is taken at the next look, and the word
        // moves on past it. (The narrower window - the entry written
        // between the driver's first look and its arming - is covered
        // by the second look in `take_used`; one thread cannot place a
        // write inside that call, so it is argued there, not tested.)
        let (memory, mut queue, _) = setup(8);
        let layout = Layout::legacy(8);
        queue.use_event_idx();
        let mut a = request();
        let head = queue.submit(&buffers(&mut a, true)).unwrap();
        assert_eq!(queue.take_used(), None);
        give_back(&memory, layout, u32::from(head), 1);
        assert_eq!(queue.take_used(), Some((head, 1)));
        assert_eq!(queue.take_used(), None);
        assert_eq!(used_event(&memory, layout), 1);
    }

    #[test]
    fn an_id_outside_the_ring_or_not_with_the_device_is_skipped_and_counted() {
        let (memory, mut queue, _) = setup(8);
        let layout = Layout::legacy(8);
        let (mut r, mut w) = (request(), request());
        let (a, b) = two_requests(&mut queue, &mut r, &mut w);
        assert_eq!(queue.free(), 2);
        // Out of the ring: 8, 0xFFFF, and an id with high bits that a
        // cast to u16 would have made 'a'.
        for id in [8, 0xFFFF, 0x0001_0000 | u32::from(a)] {
            give_back(&memory, layout, id, 1);
        }
        // In the ring, but never a chain's head: a's second descriptor.
        give_back(&memory, layout, u32::from(a) + 1, 1);
        // Free and never given.
        give_back(&memory, layout, 7, 1);
        give_back(&memory, layout, u32::from(b), 1);
        assert_eq!(queue.take_used(), Some((b, 1)), "the lies skipped, the true one taken");
        assert_eq!(queue.lies(), 5);
        assert_eq!(queue.take_used(), None);
        assert_eq!(queue.free(), 5, "b's three back, nothing else");
        // The same id twice: the second skipped; the free count never
        // passes the size.
        give_back(&memory, layout, u32::from(a), 513);
        give_back(&memory, layout, u32::from(a), 513);
        assert_eq!(queue.take_used(), Some((a, 513)));
        assert_eq!(queue.take_used(), None);
        assert_eq!((queue.free(), queue.lies()), (8, 6));
    }

    #[test]
    fn a_length_over_what_the_chain_lets_the_device_write_is_cut_to_it() {
        let (memory, mut queue, _) = setup(8);
        let layout = Layout::legacy(8);
        let (mut r, mut w) = (request(), request());
        let (a, b) = two_requests(&mut queue, &mut r, &mut w);
        // The read lets it write 512 and 1; the write only the status.
        give_back(&memory, layout, u32::from(a), 1_000_000);
        give_back(&memory, layout, u32::from(b), 2);
        assert_eq!(queue.take_used(), Some((a, 513)));
        assert_eq!(queue.take_used(), Some((b, 1)));
        assert_eq!(queue.lies(), 2);
        // A chain the device may not write at all: 0, whatever it says.
        let mut header = [0u8; 16];
        let id = queue.submit(&[Buffer { physical: header.as_mut_ptr() as u64, length: 16, device_writes: false }]).unwrap();
        give_back(&memory, layout, u32::from(id), 16);
        assert_eq!(queue.take_used(), Some((id, 0)));
        assert_eq!(queue.lies(), 3);
    }

    #[test]
    fn a_device_that_rewrites_the_descriptor_table_cannot_change_what_is_freed() {
        let (memory, mut queue, mut disk) = setup(8);
        let layout = Layout::legacy(8);
        for round in 0..50u8 {
            let mut r = Request { header: block::header(block::READ, 1, false), data: [0; 512], status: 0xFF };
            let id = queue.submit(&buffers(&mut r, true)).unwrap();
            assert_eq!(disk.run(), 1);
            // Then the device scribbles over every descriptor: links to
            // itself, out of the ring, flags all set.
            for n in 0..8u64 {
                let d = memory.0 as u64 + 16 * n;
                // SAFETY: the test's queue memory, the descriptor table.
                unsafe {
                    wr(d, u64::MAX);
                    wr(d + 8, u32::MAX);
                    wr(d + 12, 0xFFFFu16);
                    wr(d + 14, (round as u16).wrapping_mul(977));
                }
            }
            assert_eq!(queue.take_used(), Some((id, 513)));
            assert_eq!(queue.free(), 8);
        }
        assert_eq!(queue.lies(), 0);
        let _ = layout;
    }

    #[test]
    fn a_used_index_more_than_a_ring_ahead_breaks_the_queue() {
        let (memory, mut queue, _) = setup(8);
        let layout = Layout::legacy(8);
        let mut r = request();
        let id = queue.submit(&buffers(&mut r, true)).unwrap();
        let used = memory.0 as u64 + layout.used as u64;
        // SAFETY: the test's queue memory: the used index.
        unsafe { wr(used + 2, 9u16) };
        assert_eq!(queue.take_used(), None);
        assert!(queue.broken());
        assert_eq!(queue.lies(), 1);
        // Even a true entry is not taken now.
        give_back(&memory, layout, u32::from(id), 1);
        assert_eq!(queue.take_used(), None);
    }

    /// The used ring written at random, with requests given between:
    /// whatever it says, every id taken was a chain with the device,
    /// taken once, its length at most what it could write; the free
    /// count never passes the size; nothing panics. A queue that breaks
    /// (its used index run a ring ahead) is set up afresh, and the run
    /// goes on.
    #[test]
    fn random_used_rings_never_free_what_is_not_with_the_device() {
        let mut x: u64 = 0xDEAD_BEEF_1234_5678;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for size in [2u16, 8, 64] {
            let layout = Layout::legacy(size);
            let mut requests: Vec<Request> = (0..size).map(|_| request()).collect();
            let (mut taken, mut lies, mut breaks) = (0, 0, 0);
            let mut steps = 0;
            while steps < 40_000 {
                let memory = Memory::new(layout.total);
                // SAFETY: fresh, aligned, big enough.
                let mut queue = unsafe { Queue::new(memory.0, layout) };
                // The chains with the device: head -> (the most it may
                // write, its descriptors).
                let mut with_device: std::collections::HashMap<u16, (u32, usize)> = std::collections::HashMap::new();
                while steps < 40_000 && !queue.broken() {
                    steps += 1;
                    match next() % 4 {
                        0 => {
                            let n = (next() % u64::from(size)) as usize;
                            let chain = buffers(&mut requests[n], next() % 2 == 0);
                            let count = (next() % 3 + 1) as usize;
                            if let Some(head) = queue.submit(&chain[..count]) {
                                let writable: u32 = chain[..count].iter().filter(|b| b.device_writes).map(|b| b.length).sum();
                                assert!(with_device.insert(head, (writable, count)).is_none(), "a head given twice");
                            }
                        }
                        1 => {
                            // An entry: often a true head, often not.
                            let id = if next() % 2 == 0 && !with_device.is_empty() {
                                let heads: Vec<u16> = with_device.keys().copied().collect();
                                u32::from(heads[(next() % heads.len() as u64) as usize])
                            } else {
                                next() as u32 % (u32::from(size) * 3)
                            };
                            give_back(&memory, layout, id, (next() % 2000) as u32);
                        }
                        2 if next() % 8 == 0 => {
                            // The used index moved by the device itself.
                            let used = memory.0 as u64 + layout.used as u64;
                            // SAFETY: the test's queue memory.
                            unsafe {
                                let index: u16 = rd(used + 2);
                                wr(used + 2, index.wrapping_add((next() % u64::from(size + 2)) as u16));
                            }
                        }
                        _ => {
                            while let Some((id, length)) = queue.take_used() {
                                let (writable, _) = with_device.remove(&id).expect("an id that was not with the device");
                                assert!(length <= writable);
                                taken += 1;
                            }
                        }
                    }
                    assert!(queue.free() <= size);
                    // Every descriptor not free is in a chain with the device.
                    assert_eq!(usize::from(size - queue.free()), with_device.values().map(|c| c.1).sum::<usize>());
                }
                lies += queue.lies();
                breaks += usize::from(queue.broken());
            }
            assert!(taken > 1000, "the fuzz must reach the true entries: {taken}");
            assert!(lies > 1000 && breaks > 0, "and the lies");
        }
    }

    #[test]
    fn layouts_match_the_specification() {
        // virtio 0.9.5, 2.3: for 256 entries, descriptors take 4096
        // bytes, the available ring 518, and the used ring starts on the
        // next page boundary.
        assert_eq!(Layout::legacy(256), Layout { size: 256, available: 4096, used: 8192, total: 12288 });
        assert_eq!(Layout::legacy(128), Layout { size: 128, available: 2048, used: 4096, total: 8192 });
        assert_eq!(Layout::legacy(1024), Layout { size: 1024, available: 16384, used: 20480, total: 32768 });
    }

    #[test]
    fn write_then_read_back() {
        let (_memory, mut queue, mut disk) = setup(8);
        let mut write = Request { header: block::header(block::WRITE, 5, false), data: [0xAB; 512], status: 0xFF };
        let id = queue.submit(&buffers(&mut write, false)).unwrap();
        assert_eq!(queue.free(), 5);
        assert_eq!(queue.take_used(), None, "not done before the device runs");
        assert_eq!(disk.run(), 1);
        assert_eq!(queue.take_used(), Some((id, 1)));
        assert_eq!((write.status, queue.free()), (block::OK, 8));
        assert_eq!(disk.sectors[5], [0xAB; 512]);

        let mut read = Request { header: block::header(block::READ, 5, false), data: [0; 512], status: 0xFF };
        queue.submit(&buffers(&mut read, true)).unwrap();
        disk.run();
        assert_eq!(queue.take_used().map(|(_, n)| n), Some(513));
        assert_eq!((read.status, read.data), (block::OK, [0xAB; 512]));
    }

    /// What the queue asked to be synced (K164): (physical, length, to the device).
    static SYNCED: std::sync::Mutex<Vec<(u64, u32, bool)>> = std::sync::Mutex::new(Vec::new());

    fn record(physical: u64, length: u32, to_device: bool) {
        SYNCED.lock().unwrap().push((physical, length, to_device));
    }

    #[test]
    fn a_device_that_does_not_see_the_caches_is_synced_around_each_request() {
        let (memory, mut queue, mut disk) = setup(8);
        let base = memory.0 as u64;
        queue.sync_with(base, record);
        let mut read = Request { header: block::header(block::READ, 5, false), data: [0; 512], status: 0xFF };
        let asked = buffers(&mut read, true);
        let rings = Layout::legacy(8);
        assert_eq!(SYNCED.lock().unwrap().drain(..).collect::<Vec<_>>(), [(base, rings.total as u32, true)], "the rings, as set up");
        queue.submit(&asked).unwrap();
        assert_eq!(
            SYNCED.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [
                (asked[0].physical, 16, true),   // the header: the device reads it
                (asked[1].physical, 512, false), // the data: the device writes it
                (asked[2].physical, 1, false),   // the status, the same
                (base, (rings.available + 4 + 2 * 8) as u32, true),
                (base + rings.available as u64 + 2, 2, true), // the index, last
            ]
        );
        disk.run();
        assert!(queue.take_used().is_some());
        assert_eq!(
            SYNCED.lock().unwrap().drain(..).collect::<Vec<_>>(),
            [(base + rings.used as u64, 4 + 8 * 8, false), (asked[1].physical, 512, false), (asked[2].physical, 1, false)],
            "the used ring, then the buffers the device wrote"
        );
    }

    #[test]
    fn errors_come_back_in_the_status() {
        let (_memory, mut queue, mut disk) = setup(8);
        let mut read = Request { header: block::header(block::READ, 1000, false), data: [0; 512], status: 0xFF };
        queue.submit(&buffers(&mut read, true)).unwrap();
        disk.run();
        assert!(queue.take_used().is_some());
        assert_eq!(read.status, block::IO_ERROR, "past the end of the disk");
    }

    #[test]
    fn a_full_queue_refuses_and_recovers() {
        let (_memory, mut queue, mut disk) = setup(8);
        let mut requests: Vec<Request> =
            (0..3).map(|n| Request { header: block::header(block::WRITE, n, false), data: [n as u8; 512], status: 0xFF }).collect();
        // 8 descriptors: two requests of three fit, a third does not.
        let ids: Vec<Option<u16>> = requests.iter_mut().map(|r| queue.submit(&buffers(r, false))).collect();
        assert!(ids[0].is_some() && ids[1].is_some() && ids[2].is_none());
        assert_eq!(queue.submit(&[]), None, "an empty request");
        assert_eq!(disk.run(), 2);
        let done: Vec<u16> = std::iter::from_fn(|| queue.take_used().map(|(id, _)| id)).collect();
        assert_eq!(done, vec![ids[0].unwrap(), ids[1].unwrap()]);
        assert_eq!(queue.free(), 8, "every descriptor back");
        assert!(queue.submit(&buffers(&mut requests[2], false)).is_some());
    }

    #[test]
    // 70,000 requests: minutes under Miri, and how indexes wrap does not
    // depend on the byte order, which is what `make bigendian-test` asks.
    #[cfg_attr(miri, ignore)]
    fn indexes_wrap_around() {
        // The ring indexes are 16-bit and run forever: past 65535 they
        // wrap, and slot = index % size must keep working.
        let (_memory, mut queue, mut disk) = setup(4);
        let mut r = Request { header: [0; 16], data: [0; 512], status: 0 };
        for n in 0..70_000u32 {
            r.header = block::header(block::WRITE, u64::from(n % 64), false);
            r.data[0] = n as u8;
            queue.submit(&buffers(&mut r, false)).unwrap();
            assert_eq!(disk.run(), 1);
            assert!(queue.take_used().is_some(), "request {n}");
            assert_eq!(disk.sectors[(n % 64) as usize][0], n as u8);
        }
        assert_eq!(queue.free(), 4);
    }
    /// A card that hands buffers back in an order of its own: what a
    /// receive queue sees, where every buffer is offered ahead of time
    /// and comes back when a frame happens to arrive.
    #[test]
    fn a_modern_queue_is_little_endian_whatever_the_cpu() {
        // Its rings in memory, byte by byte: the device's order (K163).
        // On a little-endian CPU the same as a legacy queue; run on a
        // big-endian one (`make bigendian-test`: s390x, under Miri) this
        // is what tells the two apart.
        let layout = Layout::legacy(8);
        let memory = Memory::new(layout.total);
        // SAFETY: `memory` is page-aligned, zeroed, and big enough.
        let mut queue = unsafe { Queue::modern(memory.0, layout) };
        let id = queue.submit(&[Buffer { physical: 0x0102_0304_0506_0708, length: 0x1122_3344, device_writes: true }]).unwrap();
        // SAFETY: the test's queue memory.
        let bytes = unsafe { core::slice::from_raw_parts(memory.0, layout.total) };
        let descriptor = &bytes[id as usize * DESC_SIZE..][..DESC_SIZE];
        assert_eq!(&descriptor[..8], &0x0102_0304_0506_0708u64.to_le_bytes());
        assert_eq!(&descriptor[8..12], &0x1122_3344u32.to_le_bytes());
        assert_eq!(&descriptor[12..14], &DESC_WRITE.to_le_bytes(), "flags");
        // The available ring: its index is now 1, and its first entry
        // the descriptor's.
        let available = &bytes[layout.available..];
        assert_eq!(&available[2..4], &1u16.to_le_bytes());
        assert_eq!(&available[4..6], &id.to_le_bytes());
        // The device returns it, writing little-endian: the queue reads
        // what it wrote.
        // SAFETY: the test's queue memory.
        unsafe {
            let used = memory.0.add(layout.used);
            used.add(4).cast::<[u8; 4]>().write(u32::from(id).to_le_bytes());
            used.add(8).cast::<[u8; 4]>().write(512u32.to_le_bytes());
            used.add(2).cast::<[u8; 2]>().write(1u16.to_le_bytes());
        }
        assert_eq!(queue.take_used(), Some((id, 512)));
    }

    #[test]
    fn single_buffers_come_back_in_any_order_and_are_reusable() {
        let layout = Layout::legacy(8);
        let memory = Memory::new(layout.total);
        // SAFETY: `memory` is page-aligned, zeroed, and big enough.
        let mut queue = unsafe { Queue::new(memory.0, layout) };
        let ids: Vec<u16> = (0..8u64)
            .map(|n| queue.submit(&[Buffer { physical: 0x1000 * (n + 1), length: 2048, device_writes: true }]).unwrap())
            .collect();
        assert_eq!(queue.free(), 0);
        assert!(queue.submit(&[Buffer { physical: 0x9000, length: 2048, device_writes: true }]).is_none());
        // Every buffer got a descriptor of its own.
        let mut seen = ids.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 8);

        // The device uses them last first, writing a different length
        // into each.
        // SAFETY: the test's queue memory.
        unsafe {
            for (n, &id) in ids.iter().rev().enumerate() {
                let entry = memory.0.add(layout.used + 4 + 8 * n);
                (entry as *mut u32).write(u32::from(id));
                (entry.add(4) as *mut u32).write(100 + n as u32);
            }
            (memory.0.add(layout.used + 2) as *mut u16).write(8);
        }
        for (n, &id) in ids.iter().rev().enumerate() {
            assert_eq!(queue.take_used(), Some((id, 100 + n as u32)));
        }
        assert_eq!(queue.take_used(), None);
        assert_eq!(queue.free(), 8);
        // And all eight can be offered again.
        for n in 0..8u64 {
            assert!(queue.submit(&[Buffer { physical: 0x1000 * (n + 1), length: 2048, device_writes: true }]).is_some());
        }
    }

    #[test]
    fn a_queue_can_ask_for_quiet() {
        let layout = Layout::legacy(8);
        let memory = Memory::new(layout.total);
        // SAFETY: as above.
        let mut queue = unsafe { Queue::new(memory.0, layout) };
        // SAFETY: the available ring's first 16 bits.
        let flags = || unsafe { (memory.0.add(layout.available) as *const u16).read() };
        assert_eq!(flags(), 0);
        queue.quiet(true);
        assert_eq!(flags(), 1);
        queue.quiet(false);
        assert_eq!(flags(), 0);
    }

    #[test]
    fn a_network_card_is_asked_for_its_address_and_its_link_and_nothing_more() {
        // QEMU offers a long list (checksums, merged buffers, a control
        // queue...): the address, the link and the offloads (K58) are
        // taken, nothing else.
        let offered = 0x79bf_ffe7;
        // (K228 step 3: joined segments coming in, with merged buffers.)
        let offloads = net::FEATURE_CSUM | net::FEATURE_GUEST_CSUM | net::FEATURE_HOST_TSO4 | net::FEATURE_GUEST_TSO4 | net::FEATURE_MRG_RXBUF;
        // (net-fast-1: and the event index, QEMU's bit 29.)
        assert_eq!(net::accepted(offered), net::FEATURE_MAC | net::FEATURE_STATUS | offloads | ring::FEATURE_EVENT_IDX);
        assert_eq!(net::accepted(ring::FEATURE_EVENT_IDX), ring::FEATURE_EVENT_IDX);
        assert_eq!(net::accepted(offered & !ring::FEATURE_EVENT_IDX) & ring::FEATURE_EVENT_IDX, 0, "not offered, not taken");
        // Cutting segments without finishing checksums is not allowed.
        assert_eq!(net::accepted(net::FEATURE_MAC | net::FEATURE_HOST_TSO4), net::FEATURE_MAC);
        // Joined segments only with checked sums and merged buffers, and
        // merged buffers only for them: QEMU offers MRG_RXBUF on its own
        // network too, where it would only change the header.
        let joined = net::FEATURE_GUEST_TSO4 | net::FEATURE_MRG_RXBUF;
        assert_eq!(net::accepted(joined), 0);
        assert_eq!(net::accepted(joined | net::FEATURE_GUEST_CSUM), joined | net::FEATURE_GUEST_CSUM);
        assert_eq!(net::accepted(net::FEATURE_GUEST_CSUM | net::FEATURE_GUEST_TSO4), net::FEATURE_GUEST_CSUM);
        assert_eq!(net::accepted(net::FEATURE_GUEST_CSUM | net::FEATURE_MRG_RXBUF), net::FEATURE_GUEST_CSUM);
        assert_eq!(net::accepted(net::FEATURE_MAC), net::FEATURE_MAC);
        assert_eq!(net::accepted(0), 0);
        // The link: what the status says, if the card says at all.
        assert!(net::link_up(net::FEATURE_STATUS, 1));
        assert!(!net::link_up(net::FEATURE_STATUS, 0));
        assert!(net::link_up(0, 0));
    }
}
