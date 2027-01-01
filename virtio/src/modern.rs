//! The modern interface (virtio 1.x, K81), beside the legacy one.
//!
//! What is new to a driver, against the legacy interface:
//!
//!   - **Where the registers are.** On a PCI bus, no fixed I/O ports:
//!     the device lists *structures* among its PCI capabilities (vendor
//!     capability 0x09) - the common configuration, the notify area, the
//!     interrupt status byte, the device's own configuration - each a
//!     BAR, an offset and a length (`structures`). On a memory-mapped
//!     place (version 2), the same registers as version 1 for the most
//!     part, and new ones for the queue's addresses.
//!   - **Features are 64 bits**, and the driver must accept VERSION_1
//!     (bit 32); then it says FEATURES_OK and reads the status back: a
//!     device that does not take the features clears it.
//!   - **A queue is given three addresses** - descriptors, available
//!     ring, used ring - not one page number; and its size is the
//!     driver's to choose, up to the device's most.
//!   - **Notifying** queue n is a write to the notify area at n's own
//!     offset (`queue_notify_off` times the area's multiplier).
//!
//! The setting-up sequence is the same on both transports, so it is
//! written once (`start`), over a `Transport` that says how each step is
//! done - `Pci` over the common configuration's registers, `Mmio` over a
//! version 2 place's - each over raw register access (`Registers`), so
//! that all of it is tested on the host against a simulated device.
//! The queues themselves are as before (`Queue`), laid out as a legacy
//! queue is: the device is told where each part is, and legacy's layout
//! is one it accepts.

use crate::{legacy, Layout};

/// PCI device ids of modern-only devices: 0x1040 + the device type.
/// (Transitional devices keep the legacy ids, 0x1000 + ..., and speak
/// both interfaces.)
pub const PCI_DEVICE_NETWORK: u16 = 0x1041;
pub const PCI_DEVICE_BLOCK: u16 = 0x1042;
pub const PCI_DEVICE_GPU: u16 = 0x1050;
pub const PCI_DEVICE_INPUT: u16 = 0x1052;
/// A console (K280): modern only, 0x1040 + its type (3).
pub const PCI_DEVICE_CONSOLE: u16 = 0x1043;

/// The feature every modern driver must accept, and only a modern one.
pub const FEATURE_VERSION_1: u64 = 1 << 32;
/// ACCESS_PLATFORM: the device's DMA goes through the platform's IOMMU
/// like any other device's (K221). Without it a virtio device may use
/// physical addresses whatever the IOMMU - QEMU's does - so a driver
/// must not give it addresses of an IOMMU mapping (DMA_MAP).
pub const FEATURE_ACCESS_PLATFORM: u64 = 1 << 33;

/// The status bit a modern driver sets once it has chosen features; the
/// device clears it if it does not take them.
pub const FEATURES_OK: u8 = 8;

/// The status bit a modern device sets when it has found an error in
/// what the driver gave it and will serve nothing more until it is reset
/// (DEVICE_NEEDS_RESET, virtio 1.x 2.1.1). QEMU sets it on any such
/// error - a zero-sized buffer, a descriptor out of the ring - and stops
/// the queue: what was in flight never comes back (virtio-zero-1).
/// A legacy device has no such bit: a driver of one can only time out.
pub const NEEDS_RESET: u8 = 64;

/// Whether a modern device's status byte says it needs a reset: its
/// NEEDS_RESET bit, in a status that is a device's - all ones is what a
/// read of a device no longer there gives, not a status.
pub fn needs_reset(status: u8) -> bool {
    status != 0xFF && status & NEEDS_RESET != 0
}

/// The PCI capability that names a virtio structure, and the kinds.
pub const CAPABILITY_VENDOR: u8 = 0x09;
pub const COMMON: u8 = 1;
pub const NOTIFY: u8 = 2;
pub const ISR: u8 = 3;
pub const DEVICE: u8 = 4;

/// One structure: in BAR `bar`, from `offset`, `length` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Region {
    pub bar: u8,
    pub offset: u32,
    pub length: u32,
}

/// Where a modern PCI device's structures are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Structures {
    pub common: Region,
    pub notify: Region,
    /// Queue n's notify register is at notify.offset + its
    /// `queue_notify_off` x this.
    pub notify_multiplier: u32,
    pub isr: Region,
    /// Not every device has a configuration of its own.
    pub device: Option<Region>,
}

impl Structures {
    /// The one BAR every structure is in, if they share one - as QEMU's
    /// do (BAR 4). A driver here maps one BAR.
    pub fn one_bar(&self) -> Option<u8> {
        let bar = self.common.bar;
        let all = [Some(self.notify), Some(self.isr), self.device];
        all.iter().flatten().all(|region| region.bar == bar).then_some(bar)
    }

    /// The BAR the common configuration, the notify area and the
    /// device's configuration share, if they do - the ISR left out: a
    /// driver on MSI-X never reads it, and one that would (a pin, K14)
    /// asks `isr_at` whether it can.
    pub fn main_bar(&self) -> Option<u8> {
        let bar = self.common.bar;
        let all = [Some(self.notify), self.device];
        all.iter().flatten().all(|region| region.bar == bar).then_some(bar)
    }

    /// Where the interrupt status byte (ISR) is in BAR `bar`, mapped
    /// `bar_size` bytes long - as the device's own capability says, its
    /// BAR and offset - or why it cannot be read there: in another BAR,
    /// an empty structure, or past the BAR's end. A device on its pin
    /// (no MSI-X) must have its ISR read to let the pin down.
    pub fn isr_at(&self, bar: u8, bar_size: u64) -> Result<u32, &'static str> {
        if self.isr.bar != bar {
            return Err("its ISR is in another BAR than the one mapped");
        }
        if self.isr.length == 0 {
            return Err("its ISR structure is empty");
        }
        if u64::from(self.isr.offset) + 1 > bar_size {
            return Err("its ISR is past the end of its BAR");
        }
        Ok(self.isr.offset)
    }
}

/// How a modern device on a PCI bus interrupts, from what the kernel
/// gave its driver (K14, nic-pin-1): `line`, whether it gave one, and
/// `msix`, whether that line is an MSI-X message (else its pin). The
/// choice blk-pin-1 and gpu-pin-1 make in place, put in one tested
/// function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wiring {
    /// MSI-X: each queue told its vector; the ISR never read.
    Msix,
    /// Its pin: no vectors; the ISR, at this offset in the mapped BAR,
    /// read after each interrupt to let the pin down.
    Pin(u32),
    /// A pin given, but its ISR cannot be read where it is mapped: the
    /// line must be let go (it would stay up) and the device polled.
    Unreadable(&'static str),
    /// No interrupt: polled.
    Polled,
}

impl Structures {
    /// `Wiring`, for this device's structures mapped as BAR `bar`,
    /// `bar_size` bytes long.
    pub fn wiring(&self, line: bool, msix: bool, bar: u8, bar_size: u64) -> Wiring {
        match (line, msix) {
            (false, _) => Wiring::Polled,
            (true, true) => Wiring::Msix,
            (true, false) => match self.isr_at(bar, bar_size) {
                Ok(offset) => Wiring::Pin(offset),
                Err(why) => Wiring::Unreadable(why),
            },
        }
    }
}

/// What a read of the interrupt status byte (ISR) said, for a device
/// on its pin. Reading it clears it and lets the pin down. On a pin
/// shared with other devices (K14: level-triggered, as a PCI pin is),
/// a 0 means the line was raised by another device, "not ours".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsrCause {
    /// Bit 0: a queue has used buffers.
    pub queue: bool,
    /// Bit 1: the device's configuration changed.
    pub config: bool,
}

impl IsrCause {
    /// Whether this device raised the line at all.
    pub fn ours(self) -> bool {
        self.queue || self.config
    }
}

/// The ISR byte, read: its two defined bits (the rest are reserved).
pub fn isr_cause(byte: u8) -> IsrCause {
    IsrCause { queue: byte & 1 != 0, config: byte & 2 != 0 }
}

/// Why a device's structures could not be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// The device has no capability list at all.
    NoCapabilities,
    /// No common configuration, notify area or interrupt status byte
    /// among them: not a modern device (or a broken one).
    Structure(&'static str),
}

/// Finds the structures in a PCI device's capability list, through
/// `read` (an offset in its configuration space in, the byte there
/// out). The first of each kind counts, as the spec says; a list that
/// runs on too long, or in a circle, ends after 48 entries.
pub fn structures(read: impl Fn(u8) -> u8) -> Result<Structures, Missing> {
    // The status register's "capabilities list" bit, then the pointer
    // at 0x34 (its low two bits are reserved).
    if read(0x06) & 0x10 == 0 {
        return Err(Missing::NoCapabilities);
    }
    let word = |at: u8| u32::from_le_bytes([read(at), read(at.wrapping_add(1)), read(at.wrapping_add(2)), read(at.wrapping_add(3))]);
    let (mut common, mut notify, mut isr, mut device) = (None, None, None, None);
    let mut multiplier = 0;
    let mut at = read(0x34) & !3;
    for _ in 0..48 {
        if at < 0x40 {
            break;
        }
        if read(at) == CAPABILITY_VENDOR && read(at.wrapping_add(2)) >= 16 {
            let region = Region { bar: read(at.wrapping_add(4)), offset: word(at.wrapping_add(8)), length: word(at.wrapping_add(12)) };
            // BARs 0 to 5 only: the others are reserved (and one kind,
            // PCI_CFG, names none).
            if region.bar <= 5 {
                match read(at.wrapping_add(3)) {
                    COMMON if common.is_none() => common = Some(region),
                    NOTIFY if notify.is_none() && read(at.wrapping_add(2)) >= 20 => {
                        notify = Some(region);
                        multiplier = word(at.wrapping_add(16));
                    }
                    ISR if isr.is_none() => isr = Some(region),
                    DEVICE if device.is_none() => device = Some(region),
                    _ => {}
                }
            }
        }
        at = read(at.wrapping_add(1)) & !3;
    }
    Ok(Structures {
        common: common.ok_or(Missing::Structure("no common configuration"))?,
        notify: notify.ok_or(Missing::Structure("no notify area"))?,
        notify_multiplier: multiplier,
        isr: isr.ok_or(Missing::Structure("no interrupt status"))?,
        device,
    })
}

/// Raw access to one block of registers: an offset into it, and a width.
pub trait Registers {
    fn read8(&mut self, offset: u32) -> u8;
    fn read16(&mut self, offset: u32) -> u16;
    fn read32(&mut self, offset: u32) -> u32;
    fn write8(&mut self, offset: u32, value: u8);
    fn write16(&mut self, offset: u32, value: u16);
    fn write32(&mut self, offset: u32, value: u32);
}

/// Registers in memory: a structure in a mapped BAR, or a place's
/// registers. Every access is volatile - a read is a question put to the
/// device - and inside the length it was made with: one outside reads 0
/// and writes nothing, rather than touch what is not the device's.
pub struct Mapped {
    base: *mut u8,
    length: u32,
}

impl Mapped {
    /// # Safety
    /// `base` must be a mapping of `length` bytes of a device's
    /// registers, kept as long as this is used, and aligned for the
    /// widest access the structure has (8 bytes will do).
    pub unsafe fn new(base: *mut u8, length: u32) -> Mapped {
        Mapped { base, length }
    }

    /// The structure's address of `offset`, if `width` bytes from it
    /// are inside it and aligned.
    fn at(&self, offset: u32, width: u32) -> Option<*mut u8> {
        (offset.checked_add(width)? <= self.length && offset.is_multiple_of(width)).then(|| {
            // SAFETY: inside the mapping (`new`'s promise, and the
            // check above).
            unsafe { self.base.add(offset as usize) }
        })
    }
}

// Every register of a virtio device in memory - the modern interface's,
// and virtio-mmio's of either version - is little-endian (the virtio
// specification, 4.1.3 and 4.2.2): read and written through to_le and
// from_le, which are nothing on a little-endian CPU, and a byte swap on
// a big-endian one (K163).
impl Registers for Mapped {
    fn read8(&mut self, offset: u32) -> u8 {
        // SAFETY: inside the mapping and aligned (`at` checked both).
        self.at(offset, 1).map_or(0, |p| unsafe { p.read_volatile() })
    }
    fn read16(&mut self, offset: u32) -> u16 {
        // SAFETY: inside the mapping and aligned (`at` checked both).
        self.at(offset, 2).map_or(0, |p| u16::from_le(unsafe { p.cast::<u16>().read_volatile() }))
    }
    fn read32(&mut self, offset: u32) -> u32 {
        // SAFETY: inside the mapping and aligned (`at` checked both).
        self.at(offset, 4).map_or(0, |p| u32::from_le(unsafe { p.cast::<u32>().read_volatile() }))
    }
    fn write8(&mut self, offset: u32, value: u8) {
        if let Some(p) = self.at(offset, 1) {
            // SAFETY: inside the mapping and aligned (`at` checked both).
            unsafe { p.write_volatile(value) }
        }
    }
    fn write16(&mut self, offset: u32, value: u16) {
        if let Some(p) = self.at(offset, 2) {
            // SAFETY: inside the mapping and aligned (`at` checked both).
            unsafe { p.cast::<u16>().write_volatile(value.to_le()) }
        }
    }
    fn write32(&mut self, offset: u32, value: u32) {
        if let Some(p) = self.at(offset, 4) {
            // SAFETY: inside the mapping and aligned (`at` checked both).
            unsafe { p.cast::<u32>().write_volatile(value.to_le()) }
        }
    }
}

/// The common configuration structure's registers (virtio 1.x, 4.1.4.3).
pub mod common {
    pub const DEVICE_FEATURE_SELECT: u32 = 0x00; // u32: which 32 bits...
    pub const DEVICE_FEATURE: u32 = 0x04; // u32: ...of what the device offers
    pub const DRIVER_FEATURE_SELECT: u32 = 0x08; // u32
    pub const DRIVER_FEATURE: u32 = 0x0C; // u32: what the driver accepts
    pub const MSIX_CONFIG: u32 = 0x10; // u16: the vector for configuration changes
    pub const NUM_QUEUES: u32 = 0x12; // u16
    pub const DEVICE_STATUS: u32 = 0x14; // u8: as legacy's, and FEATURES_OK
    pub const CONFIG_GENERATION: u32 = 0x15; // u8
    pub const QUEUE_SELECT: u32 = 0x16; // u16: which queue the rest mean
    pub const QUEUE_SIZE: u32 = 0x18; // u16: the device's most; the driver may write less
    pub const QUEUE_MSIX_VECTOR: u32 = 0x1A; // u16
    pub const QUEUE_ENABLE: u32 = 0x1C; // u16
    pub const QUEUE_NOTIFY_OFF: u32 = 0x1E; // u16
    pub const QUEUE_DESC: u32 = 0x20; // u64, as two u32s, low first
    pub const QUEUE_DRIVER: u32 = 0x28; // u64: the available ring
    pub const QUEUE_DEVICE: u32 = 0x30; // u64: the used ring
}

/// A version 2 place's registers that version 1 did not have (virtio
/// 1.x, 4.2.2); the rest are `crate::mmio`'s.
pub mod mmio {
    pub const QUEUE_READY: u32 = 0x044;
    pub const QUEUE_DESC_LOW: u32 = 0x080;
    pub const QUEUE_DESC_HIGH: u32 = 0x084;
    pub const QUEUE_DRIVER_LOW: u32 = 0x090;
    pub const QUEUE_DRIVER_HIGH: u32 = 0x094;
    pub const QUEUE_DEVICE_LOW: u32 = 0x0A0;
    pub const QUEUE_DEVICE_HIGH: u32 = 0x0A4;
    pub const CONFIG_GENERATION: u32 = 0x0FC;
}

/// How each step of the setting up is done, on one transport.
pub trait Transport {
    fn status(&mut self) -> u8;
    fn set_status(&mut self, status: u8);
    /// 32 bits of what the device offers: `select` 0 the low, 1 the high.
    fn offered(&mut self, select: u32) -> u32;
    fn accept(&mut self, select: u32, features: u32);
    /// Queue `index` chosen for the next calls; the most entries it
    /// takes (0: no such queue).
    fn select(&mut self, index: u16) -> u16;
    fn set_size(&mut self, size: u16);
    fn set_addresses(&mut self, descriptors: u64, available: u64, used: u64);
    /// The MSI-X vector for the selected queue's interrupts (PCI only):
    /// what the device answers - NO_VECTOR if it refused.
    fn set_vector(&mut self, vector: u16) -> u16;
    /// The selected queue's notify offset (PCI; 0 on MMIO).
    fn notify_off(&mut self) -> u16;
    fn enable(&mut self);
}

/// The common configuration, through raw registers.
pub struct Pci<R: Registers>(pub R);

impl<R: Registers> Transport for Pci<R> {
    fn status(&mut self) -> u8 {
        self.0.read8(common::DEVICE_STATUS)
    }
    fn set_status(&mut self, status: u8) {
        self.0.write8(common::DEVICE_STATUS, status);
    }
    fn offered(&mut self, select: u32) -> u32 {
        self.0.write32(common::DEVICE_FEATURE_SELECT, select);
        self.0.read32(common::DEVICE_FEATURE)
    }
    fn accept(&mut self, select: u32, features: u32) {
        self.0.write32(common::DRIVER_FEATURE_SELECT, select);
        self.0.write32(common::DRIVER_FEATURE, features);
    }
    fn select(&mut self, index: u16) -> u16 {
        self.0.write16(common::QUEUE_SELECT, index);
        self.0.read16(common::QUEUE_SIZE)
    }
    fn set_size(&mut self, size: u16) {
        self.0.write16(common::QUEUE_SIZE, size);
    }
    fn set_addresses(&mut self, descriptors: u64, available: u64, used: u64) {
        for (at, address) in [(common::QUEUE_DESC, descriptors), (common::QUEUE_DRIVER, available), (common::QUEUE_DEVICE, used)] {
            self.0.write32(at, address as u32);
            self.0.write32(at + 4, (address >> 32) as u32);
        }
    }
    fn set_vector(&mut self, vector: u16) -> u16 {
        self.0.write16(common::QUEUE_MSIX_VECTOR, vector);
        self.0.read16(common::QUEUE_MSIX_VECTOR)
    }
    fn notify_off(&mut self) -> u16 {
        self.0.read16(common::QUEUE_NOTIFY_OFF)
    }
    fn enable(&mut self) {
        self.0.write16(common::QUEUE_ENABLE, 1);
    }
}

/// A version 2 memory-mapped place, through raw registers.
pub struct Mmio<R: Registers>(pub R);

impl<R: Registers> Transport for Mmio<R> {
    fn status(&mut self) -> u8 {
        self.0.read32(crate::mmio::STATUS) as u8
    }
    fn set_status(&mut self, status: u8) {
        self.0.write32(crate::mmio::STATUS, u32::from(status));
    }
    fn offered(&mut self, select: u32) -> u32 {
        self.0.write32(crate::mmio::HOST_FEATURES_SELECT, select);
        self.0.read32(crate::mmio::HOST_FEATURES)
    }
    fn accept(&mut self, select: u32, features: u32) {
        self.0.write32(crate::mmio::GUEST_FEATURES_SELECT, select);
        self.0.write32(crate::mmio::GUEST_FEATURES, features);
    }
    fn select(&mut self, index: u16) -> u16 {
        self.0.write32(crate::mmio::QUEUE_SELECT, u32::from(index));
        // A queue already in use reads as ready: not one to set up.
        if self.0.read32(mmio::QUEUE_READY) != 0 {
            return 0;
        }
        self.0.read32(crate::mmio::QUEUE_SIZE_MAX).min(32768) as u16
    }
    fn set_size(&mut self, size: u16) {
        self.0.write32(crate::mmio::QUEUE_SIZE, u32::from(size));
    }
    fn set_addresses(&mut self, descriptors: u64, available: u64, used: u64) {
        for (low, address) in [(mmio::QUEUE_DESC_LOW, descriptors), (mmio::QUEUE_DRIVER_LOW, available), (mmio::QUEUE_DEVICE_LOW, used)] {
            self.0.write32(low, address as u32);
            self.0.write32(low + 4, (address >> 32) as u32);
        }
    }
    fn set_vector(&mut self, _: u16) -> u16 {
        // One interrupt line, no vectors: nothing to refuse.
        0
    }
    fn notify_off(&mut self) -> u16 {
        0
    }
    fn enable(&mut self) {
        self.0.write32(mmio::QUEUE_READY, 1);
    }
}

/// A queue to set up: which, where its memory is for the device, how
/// much there is, and its MSI-X vector (PCI with MSI-X only).
#[derive(Debug, Clone, Copy)]
pub struct Wanted {
    pub index: u16,
    pub physical: u64,
    pub room: usize,
    pub vector: Option<u16>,
}

/// A queue set up: where its parts are, and its notify offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Given {
    pub layout: Layout,
    pub notify_off: u16,
}

/// The features a driver accepts of those `offered`: what it `wanted`,
/// VERSION_1, and ACCESS_PLATFORM whenever it is offered (k221-rest-1).
///
/// Why ACCESS_PLATFORM for every driver, asked for or not: a device that
/// offers it may refuse every set of features without it (virtio 1.x,
/// 6.1; QEMU's `iommu_platform=on` clears FEATURES_OK), so a driver that
/// passed it over could not drive the device at all - only blk asked for
/// it before this. Accepting it means the device's DMA goes through the
/// platform's IOMMU like any other device's: confined to its domain,
/// instead of reaching all of memory by physical address. Every address
/// a virtio driver here gives its device is in memory the kernel mapped
/// for that device one to one (init's DMA memory, `abi::device::DMA`;
/// a GPU's screens, DMA_PIECES) or through DMA_MAP (blk's lent
/// requests), so the same addresses work translated; anything else is
/// refused by the IOMMU and said on the log, never written. Without an
/// IOMMU the platform's addresses are the physical ones: nothing changes.
pub const fn accepted_features(offered: u64, wanted: u64) -> u64 {
    offered & (wanted | FEATURE_VERSION_1 | FEATURE_ACCESS_PLATFORM)
}

/// Sets a modern device up (virtio 1.x, 3.1.1): reset, say hello, agree
/// on features - `wanted`, VERSION_1 and ACCESS_PLATFORM, of what is
/// offered (`accepted_features`) - give it the queues, say ready. Returns the
/// features accepted, and each queue's layout and notify offset in
/// `given` (as many as `queues`). On a failure the device is told
/// (FAILED) and why is returned.
pub fn start(transport: &mut impl Transport, wanted: u64, queues: &[Wanted], given: &mut [Given]) -> Result<u64, &'static str> {
    transport.set_status(0); // reset: forget any old queue
    // The device may take a moment: it says 0 when done.
    let mut tries = 0;
    while transport.status() != 0 {
        tries += 1;
        if tries == 1000 {
            return Err("the device does not reset");
        }
        core::hint::spin_loop();
    }
    transport.set_status(legacy::ACKNOWLEDGE);
    transport.set_status(legacy::ACKNOWLEDGE | legacy::DRIVER);
    let offered = u64::from(transport.offered(0)) | u64::from(transport.offered(1)) << 32;
    let fail = |transport: &mut dyn FnMut(u8), why| {
        transport(legacy::FAILED);
        Err(why)
    };
    if offered & FEATURE_VERSION_1 == 0 {
        return fail(&mut |s| transport.set_status(s), "the device does not offer the modern interface");
    }
    let accepted = accepted_features(offered, wanted);
    transport.accept(0, accepted as u32);
    transport.accept(1, (accepted >> 32) as u32);
    let hello = legacy::ACKNOWLEDGE | legacy::DRIVER;
    transport.set_status(hello | FEATURES_OK);
    if transport.status() & FEATURES_OK == 0 {
        return fail(&mut |s| transport.set_status(s), "the device did not take the features");
    }
    for (queue, out) in queues.iter().zip(given.iter_mut()) {
        let most = transport.select(queue.index);
        let Some(size) = crate::mmio::queue_size(u32::from(most), queue.room) else {
            return fail(&mut |s| transport.set_status(s), "a queue is missing, or does not fit its memory");
        };
        let layout = Layout::legacy(size);
        transport.set_size(size);
        let at = |offset: usize| queue.physical + offset as u64;
        transport.set_addresses(at(0), at(layout.available), at(layout.used));
        if let Some(vector) = queue.vector {
            if transport.set_vector(vector) != vector {
                return fail(&mut |s| transport.set_status(s), "the device refused the MSI-X vector");
            }
        }
        *out = Given { layout, notify_off: transport.notify_off() };
        transport.enable();
    }
    transport.set_status(hello | FEATURES_OK | legacy::DRIVER_OK);
    Ok(accepted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// A PCI configuration space with a capability list, built up.
    struct Space([u8; 256]);

    impl Space {
        fn new() -> Space {
            let mut space = Space([0; 256]);
            space.0[0x06] = 0x10; // a capability list
            space
        }
        /// A virtio capability at `at`, linked to `next`.
        fn virtio(&mut self, at: u8, next: u8, kind: u8, bar: u8, offset: u32, length: u32, multiplier: Option<u32>) {
            let a = usize::from(at);
            let length_field = if multiplier.is_some() { 20 } else { 16 };
            self.0[a..a + 4].copy_from_slice(&[CAPABILITY_VENDOR, next, length_field, kind]);
            self.0[a + 4] = bar;
            self.0[a + 8..a + 12].copy_from_slice(&offset.to_le_bytes());
            self.0[a + 12..a + 16].copy_from_slice(&length.to_le_bytes());
            if let Some(m) = multiplier {
                self.0[a + 16..a + 20].copy_from_slice(&m.to_le_bytes());
            }
        }
        fn read(&self, at: u8) -> u8 {
            self.0[usize::from(at)]
        }
    }

    /// QEMU's layout for a modern device: MSI-X first (not virtio's),
    /// then common, ISR, device, notify - all in BAR 4.
    fn qemu() -> Space {
        let mut space = Space::new();
        space.0[0x34] = 0x40;
        space.0[0x40..0x44].copy_from_slice(&[0x11, 0x50, 0x0C, 0x00]); // MSI-X
        space.virtio(0x50, 0x60, COMMON, 4, 0x0000, 0x1000, None);
        space.virtio(0x60, 0x70, ISR, 4, 0x1000, 0x1000, None);
        space.virtio(0x70, 0x80, DEVICE, 4, 0x2000, 0x1000, None);
        space.virtio(0x80, 0x98, NOTIFY, 4, 0x3000, 0x1000, Some(4)); // 20 bytes
        space.virtio(0x98, 0x00, 5, 0, 0, 0, None); // PCI_CFG: names no BAR region
        space
    }

    #[test]
    fn a_device_that_needs_a_reset_is_known_by_its_status() {
        use crate::legacy::{ACKNOWLEDGE, DRIVER, DRIVER_OK, FAILED};
        let running = ACKNOWLEDGE | DRIVER | FEATURES_OK | DRIVER_OK;
        assert!(!needs_reset(running));
        assert!(!needs_reset(0), "reset, or not yet set up");
        // QEMU's virtio_error: the bit added to what the driver set.
        assert!(needs_reset(running | NEEDS_RESET));
        assert!(needs_reset(NEEDS_RESET | FAILED));
        // A device that is gone reads all ones: not a status.
        assert!(!needs_reset(0xFF));
    }

    #[test]
    fn qemus_structures_are_found() {
        let space = qemu();
        let found = structures(|at| space.read(at)).unwrap();
        assert_eq!(found.common, Region { bar: 4, offset: 0, length: 0x1000 });
        assert_eq!(found.isr, Region { bar: 4, offset: 0x1000, length: 0x1000 });
        assert_eq!(found.device, Some(Region { bar: 4, offset: 0x2000, length: 0x1000 }));
        assert_eq!(found.notify, Region { bar: 4, offset: 0x3000, length: 0x1000 });
        assert_eq!(found.notify_multiplier, 4);
        assert_eq!(found.one_bar(), Some(4));
    }

    #[test]
    fn the_isr_says_queue_config_or_not_ours_on_a_shared_pin() {
        // Another device raised the shared pin: nothing of ours.
        let none = isr_cause(0);
        assert!(!none.ours() && !none.queue && !none.config);
        assert_eq!(isr_cause(1), IsrCause { queue: true, config: false });
        assert_eq!(isr_cause(2), IsrCause { queue: false, config: true });
        assert!(isr_cause(2).ours());
        assert_eq!(isr_cause(3), IsrCause { queue: true, config: true });
        // Reserved bits alone are not ours; with a defined bit, ignored.
        assert!(!isr_cause(0xFC).ours());
        assert_eq!(isr_cause(0xFD), IsrCause { queue: true, config: false });
    }

    #[test]
    fn a_line_is_msix_a_readable_pin_or_let_go_and_polled() {
        let found = structures(|at| qemu().read(at)).unwrap();
        assert_eq!(found.wiring(false, false, 4, 0x4000), Wiring::Polled);
        assert_eq!(found.wiring(false, true, 4, 0x4000), Wiring::Polled);
        assert_eq!(found.wiring(true, true, 4, 0x4000), Wiring::Msix);
        // On its pin, the ISR where QEMU puts it.
        assert_eq!(found.wiring(true, false, 4, 0x4000), Wiring::Pin(0x1000));
        // A BAR mapped too short for the ISR: let go, polled, with why.
        assert_eq!(found.wiring(true, false, 4, 0x1000), Wiring::Unreadable("its ISR is past the end of its BAR"));
        // MSI-X never needs the ISR, wherever it is.
        assert_eq!(found.wiring(true, true, 4, 0x1000), Wiring::Msix);
        // The ISR in another BAR than the one mapped.
        let mut space = qemu();
        space.virtio(0x60, 0x70, ISR, 2, 0x80, 0x4, None);
        let other = structures(|at| space.read(at)).unwrap();
        assert_eq!(other.wiring(true, false, 4, 0x4000), Wiring::Unreadable("its ISR is in another BAR than the one mapped"));
        assert_eq!(other.wiring(true, true, 4, 0x4000), Wiring::Msix);
    }

    #[test]
    fn the_isr_is_where_its_capability_says_or_it_is_not_read() {
        // QEMU's layout: everything in BAR 4, the ISR at 0x1000.
        let found = structures(|at| qemu().read(at)).unwrap();
        assert_eq!(found.main_bar(), Some(4));
        assert_eq!(found.isr_at(4, 0x4000), Ok(0x1000));
        // Not assumed: a BAR too short for it.
        assert_eq!(found.isr_at(4, 0x1000), Err("its ISR is past the end of its BAR"));
        assert_eq!(found.isr_at(4, 0x1001), Ok(0x1000));
        // Another device puts its ISR in BAR 2: the rest still share BAR
        // 4 (driven, on MSI-X or polled), but no pin - its ISR is not in
        // what is mapped. `one_bar`, which wants all, says none.
        let mut space = qemu();
        space.virtio(0x60, 0x70, ISR, 2, 0x80, 0x4, None);
        let other = structures(|at| space.read(at)).unwrap();
        assert_eq!(other.isr, Region { bar: 2, offset: 0x80, length: 4 });
        assert_eq!(other.main_bar(), Some(4));
        assert_eq!(other.one_bar(), None);
        assert_eq!(other.isr_at(4, 0x4000), Err("its ISR is in another BAR than the one mapped"));
        // An empty ISR structure.
        let mut space = qemu();
        space.virtio(0x60, 0x70, ISR, 4, 0x1000, 0, None);
        assert_eq!(structures(|at| space.read(at)).unwrap().isr_at(4, 0x4000), Err("its ISR structure is empty"));
    }

    #[test]
    fn a_device_with_no_capabilities_or_no_common_structure_is_not_modern() {
        let space = Space::new();
        let mut none = Space::new();
        none.0[0x06] = 0;
        assert_eq!(structures(|at| none.read(at)), Err(Missing::NoCapabilities));
        // A list, but empty.
        assert_eq!(structures(|at| space.read(at)), Err(Missing::Structure("no common configuration")));
    }

    #[test]
    fn the_first_of_each_kind_counts_and_a_circle_ends() {
        let mut space = qemu();
        // A second common structure after the first, and the last entry
        // pointing back to the first: still the first's, and an end.
        space.virtio(0x98, 0x50, COMMON, 2, 0x5000, 0x10, None);
        let found = structures(|at| space.read(at)).unwrap();
        assert_eq!(found.common.bar, 4);
    }

    #[test]
    fn structures_in_two_bars_are_said_to_be() {
        let mut space = qemu();
        space.virtio(0x80, 0x98, NOTIFY, 2, 0x3000, 0x1000, Some(4));
        assert_eq!(structures(|at| space.read(at)).unwrap().one_bar(), None);
    }

    /// A simulated modern device behind the common configuration: what
    /// the driver wrote, register by register, and a device's answers.
    #[derive(Default)]
    struct Device {
        offered: u64,
        accepts: bool,
        status: u8,
        feature_select: u32,
        driver_select: u32,
        accepted: u64,
        queue: u16,
        sizes: [u16; 2],
        most: [u16; 2],
        addresses: [[u64; 3]; 2],
        vector: [u16; 2],
        refuses_vector: bool,
        /// QEMU's `iommu_platform=on`: FEATURES_OK cleared unless
        /// ACCESS_PLATFORM was accepted (virtio_validate_features).
        needs_platform: bool,
        enabled: [bool; 2],
        writes: Vec<(u32, u64)>,
    }

    impl Registers for Device {
        fn read8(&mut self, offset: u32) -> u8 {
            assert_eq!(offset, common::DEVICE_STATUS);
            self.status
        }
        fn read16(&mut self, offset: u32) -> u16 {
            let q = usize::from(self.queue);
            match offset {
                common::QUEUE_SIZE => self.most[q],
                common::QUEUE_MSIX_VECTOR => self.vector[q],
                common::QUEUE_NOTIFY_OFF => self.queue * 3,
                _ => panic!("read16 of {offset:#x}"),
            }
        }
        fn read32(&mut self, offset: u32) -> u32 {
            assert_eq!(offset, common::DEVICE_FEATURE);
            (self.offered >> (32 * self.feature_select)) as u32
        }
        fn write8(&mut self, offset: u32, value: u8) {
            assert_eq!(offset, common::DEVICE_STATUS);
            self.writes.push((offset, u64::from(value)));
            // FEATURES_OK stays only if the device takes the features.
            let refused = !self.accepts || self.needs_platform && self.accepted & FEATURE_ACCESS_PLATFORM == 0;
            self.status = if value & FEATURES_OK != 0 && refused { value & !FEATURES_OK } else { value };
        }
        fn write16(&mut self, offset: u32, value: u16) {
            self.writes.push((offset, u64::from(value)));
            let q = usize::from(self.queue);
            match offset {
                common::QUEUE_SELECT => self.queue = value,
                common::QUEUE_SIZE => self.sizes[q] = value,
                common::QUEUE_MSIX_VECTOR => self.vector[q] = if self.refuses_vector { legacy::NO_VECTOR } else { value },
                common::QUEUE_ENABLE => self.enabled[q] = value == 1,
                _ => panic!("write16 of {offset:#x}"),
            }
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.writes.push((offset, u64::from(value)));
            let q = usize::from(self.queue);
            let half = |old: u64, high: bool| if high { old & 0xFFFF_FFFF | u64::from(value) << 32 } else { old & !0xFFFF_FFFF | u64::from(value) };
            match offset {
                common::DEVICE_FEATURE_SELECT => self.feature_select = value,
                common::DRIVER_FEATURE_SELECT => self.driver_select = value,
                common::DRIVER_FEATURE => self.accepted = half(self.accepted, self.driver_select == 1),
                common::QUEUE_DESC..=0x37 => {
                    let part = ((offset - common::QUEUE_DESC) / 8) as usize;
                    self.addresses[q][part] = half(self.addresses[q][part], offset % 8 == 4);
                }
                _ => panic!("write32 of {offset:#x}"),
            }
        }
    }

    fn device() -> Device {
        Device { offered: FEATURE_VERSION_1 | 1 << 9 | 1 << 5 | 1 << 40, accepts: true, most: [256, 64], ..Device::default() }
    }

    #[test]
    fn a_gpu_takes_the_edid_feature_only_when_offered() {
        // edid-2: the GPU's driver asks for `gpu::WANTED`. Offered
        // (QEMU's `edid=on`, its default, with VIRGL - wanted since
        // k229-virgl-1 - and others it does not want, 3: blobs):
        // VERSION_1, EDID and VIRGL accepted, nothing else.
        let queues = [Wanted { index: 0, physical: 0x20_0000, room: 0x2000, vector: None }];
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
        let mut pci = Pci(Device { offered: FEATURE_VERSION_1 | crate::gpu::FEATURE_EDID | 1 << 0 | 1 << 3, ..device() });
        let accepted = start(&mut pci, crate::gpu::WANTED, &queues, &mut given).unwrap();
        assert_eq!(accepted, FEATURE_VERSION_1 | crate::gpu::FEATURE_EDID | crate::virgl::FEATURE_VIRGL);
        assert_eq!(pci.0.accepted, accepted);
        // Not offered (`edid=off`, an older device): not accepted, and
        // the device set up as before. A 2D device (virtio-gpu-pci)
        // offers no VIRGL: neither is taken.
        let mut pci = Pci(Device { offered: FEATURE_VERSION_1 | 1 << 0, ..device() });
        let accepted = start(&mut pci, crate::gpu::WANTED, &queues, &mut given).unwrap();
        assert_eq!(accepted, FEATURE_VERSION_1 | crate::virgl::FEATURE_VIRGL);
        let mut pci = Pci(Device { offered: FEATURE_VERSION_1 | crate::gpu::FEATURE_EDID, ..device() });
        assert_eq!(start(&mut pci, crate::gpu::WANTED, &queues, &mut given).unwrap(), FEATURE_VERSION_1 | crate::gpu::FEATURE_EDID);
        let mut pci = Pci(Device { offered: FEATURE_VERSION_1 | 1 << 0, ..device() });
        let accepted = start(&mut pci, crate::gpu::FEATURE_EDID, &queues, &mut given).unwrap();
        assert_eq!(accepted, FEATURE_VERSION_1);
        assert_eq!(accepted & crate::gpu::FEATURE_EDID, 0);
        assert!(pci.0.enabled[0]);
    }

    #[test]
    fn access_platform_is_accepted_whenever_offered_and_never_otherwise() {
        // k221-rest-1: a device behind an IOMMU (QEMU's
        // iommu_platform=on) offers ACCESS_PLATFORM and takes no features
        // without it. A driver that does not ask for it (gpu, vconsole,
        // nic, wanting only their own features) still starts, and its
        // device's DMA goes through the IOMMU.
        let queues = [Wanted { index: 0, physical: 0x20_0000, room: 0x2000, vector: None }];
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
        let mut pci = Pci(Device { offered: FEATURE_VERSION_1 | FEATURE_ACCESS_PLATFORM | 1 << 9, needs_platform: true, ..device() });
        let accepted = start(&mut pci, 0, &queues, &mut given).unwrap();
        assert_eq!(accepted, FEATURE_VERSION_1 | FEATURE_ACCESS_PLATFORM, "only VERSION_1 and ACCESS_PLATFORM: FLUSH was not wanted");
        assert_eq!(pci.0.accepted, accepted);
        assert!(pci.0.enabled[0]);
        // Not offered (a device whose DMA uses physical addresses): not
        // accepted - a feature the device did not offer is never.
        let mut pci = Pci(Device { offered: FEATURE_VERSION_1 | 1 << 9, ..device() });
        assert_eq!(start(&mut pci, 1 << 9, &queues, &mut given).unwrap(), FEATURE_VERSION_1 | 1 << 9);
        // The rule alone: wanted bits only when offered, the two always
        // taken when offered, nothing else.
        assert_eq!(accepted_features(0, u64::MAX), 0);
        assert_eq!(accepted_features(FEATURE_ACCESS_PLATFORM, 0), FEATURE_ACCESS_PLATFORM);
        assert_eq!(accepted_features(u64::MAX, 0), FEATURE_VERSION_1 | FEATURE_ACCESS_PLATFORM);
        assert_eq!(accepted_features(FEATURE_VERSION_1 | 1 << 3 | 1 << 5, 1 << 5), FEATURE_VERSION_1 | 1 << 5);
    }

    #[test]
    fn a_modern_device_is_set_up_as_the_spec_says() {
        let mut pci = Pci(device());
        let queues = [
            Wanted { index: 0, physical: 0x1_0000_0000, room: 0x8000, vector: Some(0) },
            Wanted { index: 1, physical: 0x20_0000, room: 0x8000, vector: Some(1) },
        ];
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }; 2];
        // The driver wants FLUSH (9); it is offered, as are others.
        let accepted = start(&mut pci, 1 << 9, &queues, &mut given).unwrap();
        assert_eq!(accepted, FEATURE_VERSION_1 | 1 << 9);
        let device = pci.0;
        assert_eq!(device.accepted, accepted);
        assert_eq!(device.status, legacy::ACKNOWLEDGE | legacy::DRIVER | FEATURES_OK | legacy::DRIVER_OK);
        // The status in its order: reset, hello, features, ready.
        let statuses: Vec<u64> = device.writes.iter().filter(|(at, _)| *at == common::DEVICE_STATUS).map(|&(_, v)| v).collect();
        assert_eq!(statuses, [0, 1, 3, 11, 15]);
        // Queue 0: the most it takes fits the room; its three parts where
        // legacy's layout puts them, above 4 GiB as told.
        let layout = Layout::legacy(given[0].layout.size);
        assert_eq!(device.sizes[0], layout.size);
        assert_eq!(device.addresses[0], [0x1_0000_0000, 0x1_0000_0000 + layout.available as u64, 0x1_0000_0000 + layout.used as u64]);
        assert_eq!(device.vector, [0, 1]);
        assert_eq!(device.enabled, [true, true]);
        assert_eq!(given[1].notify_off, 3);
        assert!(Layout::legacy(given[0].layout.size).total <= 0x8000);
    }

    #[test]
    fn a_legacy_only_device_is_told_it_failed() {
        let mut pci = Pci(Device { offered: 1 << 9, ..device() });
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
        let why = start(&mut pci, 1 << 9, &[Wanted { index: 0, physical: 0, room: 0x8000, vector: None }], &mut given);
        assert_eq!(why, Err("the device does not offer the modern interface"));
        assert_eq!(pci.0.status, legacy::FAILED);
    }

    #[test]
    fn features_not_taken_and_vectors_refused_fail() {
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
        let queue = [Wanted { index: 0, physical: 0, room: 0x8000, vector: Some(0) }];
        let mut pci = Pci(Device { accepts: false, ..device() });
        assert_eq!(start(&mut pci, 0, &queue, &mut given), Err("the device did not take the features"));
        assert_eq!(pci.0.status, legacy::FAILED);
        let mut pci = Pci(Device { refuses_vector: true, ..device() });
        assert_eq!(start(&mut pci, 0, &queue, &mut given), Err("the device refused the MSI-X vector"));
        let mut pci = Pci(Device { most: [0, 0], ..device() });
        assert_eq!(start(&mut pci, 0, &queue, &mut given), Err("a queue is missing, or does not fit its memory"));
    }

    #[test]
    fn mapped_registers_stay_inside_their_structure() {
        let mut memory = [0u64; 8]; // 64 bytes, aligned
        // SAFETY: 64 bytes, kept for the test, aligned to 8.
        let mut mapped = unsafe { Mapped::new(memory.as_mut_ptr().cast(), 64) };
        mapped.write32(60, 0xAABB_CCDD);
        mapped.write16(0x16, 7);
        mapped.write8(0x14, 9);
        assert_eq!(mapped.read32(60), 0xAABB_CCDD);
        assert_eq!((mapped.read16(0x16), mapped.read8(0x14)), (7, 9));
        // Past the end, or across it, or unaligned: nothing.
        mapped.write32(62, 1);
        mapped.write32(64, 1);
        assert_eq!((mapped.read32(64), mapped.read16(63), mapped.read32(2)), (0, 0, 0));
        drop(mapped);
        // In memory, the device's order: little-endian (K163).
        let bytes: Vec<u8> = memory.iter().flat_map(|word| word.to_ne_bytes()).collect();
        assert_eq!(&bytes[60..64], &0xAABB_CCDDu32.to_le_bytes());
    }

    /// A version 2 memory-mapped place: its registers, as written.
    #[derive(Default)]
    struct Place {
        registers: std::collections::HashMap<u32, u32>,
    }

    impl Registers for Place {
        fn read8(&mut self, _: u32) -> u8 {
            unreachable!("a memory-mapped place's registers are 32 bits")
        }
        fn read16(&mut self, _: u32) -> u16 {
            unreachable!("a memory-mapped place's registers are 32 bits")
        }
        fn read32(&mut self, offset: u32) -> u32 {
            match offset {
                crate::mmio::HOST_FEATURES => [1 << 9, 1][self.registers.get(&crate::mmio::HOST_FEATURES_SELECT).copied().unwrap_or(0) as usize],
                crate::mmio::QUEUE_SIZE_MAX => 1024,
                _ => self.registers.get(&offset).copied().unwrap_or(0),
            }
        }
        fn write8(&mut self, _: u32, _: u8) {
            unreachable!()
        }
        fn write16(&mut self, _: u32, _: u16) {
            unreachable!()
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.registers.insert(offset, value);
        }
    }

    #[test]
    fn a_version_2_place_is_given_its_queue_in_its_own_registers() {
        let mut place = Mmio(Place::default());
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 9 }];
        let queue = [Wanted { index: 0, physical: 0x4000_0000, room: 0x8000, vector: None }];
        assert_eq!(start(&mut place, 1 << 9, &queue, &mut given), Ok(FEATURE_VERSION_1 | 1 << 9));
        let r = &place.0.registers;
        let layout = given[0].layout;
        assert_eq!(r[&crate::mmio::QUEUE_SIZE], u32::from(layout.size));
        assert_eq!(r[&mmio::QUEUE_DESC_LOW], 0x4000_0000);
        assert_eq!(r[&mmio::QUEUE_DRIVER_LOW], 0x4000_0000 + layout.available as u32);
        assert_eq!(r[&mmio::QUEUE_DEVICE_LOW], 0x4000_0000 + layout.used as u32);
        assert_eq!(r[&mmio::QUEUE_DESC_HIGH], 0);
        assert_eq!(r[&mmio::QUEUE_READY], 1);
        assert_eq!(given[0].notify_off, 0);
        assert_eq!(r[&crate::mmio::STATUS], u32::from(legacy::ACKNOWLEDGE | legacy::DRIVER | FEATURES_OK | legacy::DRIVER_OK));
        // Never the legacy page registers.
        assert!(!r.contains_key(&crate::mmio::QUEUE_PFN) && !r.contains_key(&crate::mmio::GUEST_PAGE_SIZE));
    }
}
