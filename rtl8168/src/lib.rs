//! Realtek's RTL8111/8168 gigabit Ethernet cards (K6): how one sends and
//! receives frames.
//!
//! After Intel's, the most common onboard Ethernet of PCs. QEMU has no
//! model of it (only the older RTL8139), so everything here is tested on
//! the host against a simulated card (`tests.rs`), and nothing has run
//! on hardware yet.
//!
//! How it works:
//!
//!   - Registers in memory (BAR 2; BAR 0 is the same registers in I/O
//!     space), 8, 16 and 32 bits wide.
//!   - A **descriptor ring** in memory for each direction: 16-byte
//!     descriptors, each naming one buffer. Unlike Intel's there are no
//!     head and tail registers: each descriptor's OWN bit says whose it
//!     is. The driver gives a descriptor to the card by setting OWN; the
//!     card clears it when it has filled (receive) or sent (transmit) its
//!     buffer. The last descriptor has END set: after it comes the first.
//!   - Sending is asked for by writing TX_POLL's NPQ bit after giving
//!     the card descriptors.
//!   - The interrupt status register (16 bits) says why the card
//!     interrupted; writing its bits back clears them.
//!
//! **Revisions.** The chip's revision is the XID, in TX_CONFIG's top bits.
//! Linux's r8169 knows some fifty, and for many it loads a firmware patch
//! (`rtl_nic/*.fw`) into the PHY, and writes long revision-specific
//! register sequences. This crate guesses none of that: it drives only
//! the 8168B and 8168C/CP, which Linux runs without firmware, with the
//! common start-up (r8169's `rtl_hw_start` core) - not their per-revision
//! PHY and PCIe PHY settings. It refuses the others, naming the XID: the
//! ones Linux loads firmware for (the file named), the ones that run
//! without but need a start-up of their own, and unknown ones.
//!
//! **A card that lies.** Every length and status the card writes back is
//! checked before use: a receive length past the buffer, a frame split
//! over descriptors, an error bit - the frame is dropped and the
//! descriptor given back. The address in a descriptor is never read
//! back: the driver knows where each buffer is.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

#[cfg(test)]
mod tests;

/// Realtek's PCI vendor number.
pub const VENDOR: u16 = 0x10EC;

/// The PCI device numbers of the RTL8111/8168 family (Linux's r8169 lists
/// these for it); which revision a card is, is read from the card.
pub const DEVICES: [u16; 2] = [0x8168, 0x8161];

/// Whether these PCI numbers are an RTL8111/8168.
pub fn is_rtl8168(vendor: u16, device: u16) -> bool {
    vendor == VENDOR && DEVICES.contains(&device)
}

/// The registers: offsets into the memory BAR.
pub mod reg {
    /// The card's address, six bytes (loaded from its EEPROM).
    pub const MAC0: usize = 0x00;
    /// The multicast filter: 64 bits, a bit per hash.
    pub const MAR0: usize = 0x08;
    pub const MAR4: usize = 0x0C;
    /// The transmit ring's address (normal priority), low and high.
    pub const TX_DESC_LOW: usize = 0x20;
    pub const TX_DESC_HIGH: usize = 0x24;
    /// Command (8 bits): reset, receiver and transmitter on.
    pub const CHIP_CMD: usize = 0x37;
    pub const CMD_RESET: u8 = 1 << 4;
    pub const CMD_RX_ENABLE: u8 = 1 << 3;
    pub const CMD_TX_ENABLE: u8 = 1 << 2;
    /// Transmit poll (8 bits): NPQ, "look at the normal ring".
    pub const TX_POLL: usize = 0x38;
    pub const TX_POLL_NPQ: u8 = 1 << 6;
    /// Interrupt mask and status, 16 bits each; status bits written 1
    /// are cleared.
    pub const INTR_MASK: usize = 0x3C;
    pub const INTR_STATUS: usize = 0x3E;
    pub const INT_RX_OK: u16 = 1 << 0;
    pub const INT_RX_ERR: u16 = 1 << 1;
    pub const INT_TX_OK: u16 = 1 << 2;
    pub const INT_TX_ERR: u16 = 1 << 3;
    pub const INT_RX_OVERFLOW: u16 = 1 << 4;
    pub const INT_LINK_CHANGE: u16 = 1 << 5;
    pub const INT_RX_FIFO_OVER: u16 = 1 << 6;
    pub const INT_SYSTEM_ERROR: u16 = 1 << 15;
    /// The ones the driver wants to hear about.
    pub const INTERRUPTS: u16 = INT_RX_OK | INT_RX_ERR | INT_TX_OK | INT_TX_ERR | INT_RX_OVERFLOW | INT_LINK_CHANGE | INT_RX_FIFO_OVER | INT_SYSTEM_ERROR;
    /// Transmit and receive configuration, 32 bits.
    pub const TX_CONFIG: usize = 0x40;
    pub const RX_CONFIG: usize = 0x44;
    /// TX_CONFIG: the standard inter-frame gap, unlimited DMA bursts.
    pub const TX_IFG_NORMAL: u32 = 3 << 24;
    pub const TX_DMA_UNLIMITED: u32 = 7 << 8;
    /// RX_CONFIG: no FIFO threshold, unlimited DMA bursts; accept
    /// frames to this card's address, broadcasts, and multicasts passing
    /// the filter. Not "all addresses" (promiscuous).
    pub const RX_FIFO_NONE: u32 = 7 << 13;
    pub const RX_DMA_UNLIMITED: u32 = 7 << 8;
    pub const RX_ACCEPT_BROADCAST: u32 = 1 << 3;
    pub const RX_ACCEPT_MULTICAST: u32 = 1 << 2;
    pub const RX_ACCEPT_MINE: u32 = 1 << 1;
    /// The 8168C/CP's own receive settings (r8169's `rtl_init_rxcfg`,
    /// VER_18 to VER_24): RX128_INT_EN and RX_MULTI_EN, no FIFO threshold.
    pub const RX_128_INT: u32 = 1 << 15;
    pub const RX_MULTI: u32 = 1 << 14;
    /// Interrupt mitigation (16 bits): 0, none (r8169's start-up).
    pub const INTR_MITIGATE: usize = 0xE2;
    /// The configuration registers' lock (8 bits): unlocked to write
    /// them, locked again after.
    pub const CFG9346: usize = 0x50;
    pub const CFG9346_UNLOCK: u8 = 0xC0;
    pub const CFG9346_LOCK: u8 = 0x00;
    /// PHY status (8 bits): bit 1, the link is up.
    pub const PHY_STATUS: usize = 0x6C;
    pub const PHY_LINK: u8 = 1 << 1;
    /// The longest frame taken (16 bits, bytes): more is dropped by the
    /// card, never written past a buffer.
    pub const RX_MAX_SIZE: usize = 0xDA;
    /// C+ command (16 bits): kept as the card has it.
    pub const CPLUS_CMD: usize = 0xE0;
    /// The receive ring's address, low and high.
    pub const RX_DESC_LOW: usize = 0xE4;
    pub const RX_DESC_HIGH: usize = 0xE8;
    /// The longest frame sent, in 128-byte units (r8169's TxPacketMax).
    pub const MAX_TX_PACKET: usize = 0xEC;
    pub const MAX_TX_PACKET_VALUE: u8 = (8064 >> 7) as u8;
    /// The last register used: the registers given must reach past it.
    pub const LAST: usize = MAX_TX_PACKET;
}

/// A descriptor: opts1 (ownership, flags, length), opts2, the buffer's
/// address - 16 bytes, little-endian.
pub mod desc {
    pub const SIZE: usize = 16;
    pub const OWN: u32 = 1 << 31;
    pub const END: u32 = 1 << 30;
    pub const FIRST: u32 = 1 << 29;
    pub const LAST: u32 = 1 << 28;
    /// Receive: an error in the frame (its summary bit).
    pub const RX_ERROR: u32 = 1 << 21;
    /// The length: the buffer's size given to the card (receive), the
    /// frame's (transmit, and written back on receive: with its CRC).
    pub const LENGTH: u32 = 0x3FFF;
    /// The four bytes of the CRC the card leaves at a frame's end.
    pub const CRC: usize = 4;
}

pub const RX_DESCRIPTORS: usize = 32;
pub const TX_DESCRIPTORS: usize = 16;
/// Every buffer: a frame of up to 1514 bytes and its CRC fit.
pub const BUFFER: usize = 2048;
/// The shortest frame on the wire (without its CRC): shorter ones are
/// filled up with zeros.
pub const WIRE_MIN: usize = 60;
/// The longest frame sent or taken (without its CRC).
pub const FRAME_MAX: usize = 1514;
/// The shortest frame passed on: an Ethernet header.
pub const FRAME_MIN: usize = 14;

/// Where things are in the DMA memory. The rings must be 256-byte
/// aligned; each is given a page.
pub mod layout {
    use super::*;
    pub const PAGE: usize = 4096;
    pub const RX_RING: usize = 0x0000;
    pub const TX_RING: usize = 0x1000;
    pub const RX_BUFFERS: usize = 0x2000;
    pub const TX_BUFFERS: usize = RX_BUFFERS + RX_DESCRIPTORS * BUFFER;
    /// All of it.
    pub const NEEDED: usize = TX_BUFFERS + TX_DESCRIPTORS * BUFFER;
}

/// What a revision is: driven, or refused and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    /// Driven: the chip's name.
    Driven(&'static str, Family),
    /// Linux loads this firmware into its PHY (`rtl_nic/<name>.fw`): not
    /// driven here.
    NeedsFirmware(&'static str),
    /// Linux runs it without firmware, but with a start-up of its own
    /// (its `rtl_hw_start_*`, and management firmware on the DP/EP/FP)
    /// not done here: not driven yet.
    NotYet(&'static str),
    /// Not one this crate knows: not driven.
    Unknown,
}

/// The families driven, for their receive settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    B,
    C,
}

impl Family {
    /// RX_CONFIG before the accept bits (r8169's `rtl_init_rxcfg`).
    pub fn rx_config(self) -> u32 {
        match self {
            Family::B => reg::RX_FIFO_NONE | reg::RX_DMA_UNLIMITED,
            Family::C => reg::RX_128_INT | reg::RX_MULTI | reg::RX_DMA_UNLIMITED,
        }
    }
}

/// The XID: TX_CONFIG's bits that name the revision (r8169: `>> 20 &
/// 0xfcf`).
pub fn xid(tx_config: u32) -> u16 {
    (tx_config >> 20) as u16 & 0xFCF
}

/// (mask, value, what): an XID is a row's when `xid & mask == value`;
/// the first row that matches counts. Linux's rows for the RTL8111/8168
/// family (the PCI numbers of `DEVICES`), in Linux's order, checked
/// against torvalds/linux tag v6.12, drivers/net/ethernet/realtek/
/// r8169_main.c: `rtl8169_get_mac_version`'s `mac_info` (masks, values)
/// and `rtl_chip_infos` (names, firmware). Rows Linux has commented out
/// (XIDs 0x540, 0x4c1, 0x500, 0x501, 0x288, 0x300) are left out here
/// too: such a card is `Unknown`.
const REVISIONS: [(u16, u16, Revision); 26] = [
    // RTL8117 (VER_53, VER_52).
    (0x7CF, 0x54B, Revision::NotYet("RTL8168fp/RTL8117")),
    (0x7CF, 0x54A, Revision::NeedsFirmware("rtl8168fp-3")),
    // 8168EP (VER_51).
    (0x7CF, 0x502, Revision::NotYet("RTL8168ep/8111ep")),
    // 8168H (VER_46), and the RTL8168M handled as it.
    (0x7CF, 0x541, Revision::NeedsFirmware("rtl8168h-2")),
    (0x7CF, 0x6C0, Revision::NeedsFirmware("rtl8168h-2")),
    // 8168G (VER_44, VER_42, VER_40).
    (0x7CF, 0x5C8, Revision::NeedsFirmware("rtl8411-2")),
    (0x7CF, 0x509, Revision::NeedsFirmware("rtl8168g-3")),
    (0x7CF, 0x4C0, Revision::NeedsFirmware("rtl8168g-2")),
    // 8168F (VER_38, VER_36, VER_35).
    (0x7C8, 0x488, Revision::NeedsFirmware("rtl8411-1")),
    (0x7CF, 0x481, Revision::NeedsFirmware("rtl8168f-2")),
    (0x7CF, 0x480, Revision::NeedsFirmware("rtl8168f-1")),
    // 8168E (VER_34, VER_32, VER_33).
    (0x7C8, 0x2C8, Revision::NeedsFirmware("rtl8168e-3")),
    (0x7CF, 0x2C1, Revision::NeedsFirmware("rtl8168e-1")),
    (0x7C8, 0x2C0, Revision::NeedsFirmware("rtl8168e-2")),
    // 8168D (VER_25, VER_26).
    (0x7CF, 0x281, Revision::NeedsFirmware("rtl8168d-1")),
    (0x7C8, 0x280, Revision::NeedsFirmware("rtl8168d-2")),
    // 8168DP (VER_28, VER_31).
    (0x7CF, 0x28A, Revision::NotYet("RTL8168dp/8111dp")),
    (0x7CF, 0x28B, Revision::NotYet("RTL8168dp/8111dp")),
    // 8168C and 8168CP (VER_23, 18, 24, 19, 20, 21, 22): driven.
    (0x7CF, 0x3C9, Revision::Driven("RTL8168cp/8111cp", Family::C)),
    (0x7CF, 0x3C8, Revision::Driven("RTL8168cp/8111cp", Family::C)),
    (0x7C8, 0x3C8, Revision::Driven("RTL8168cp/8111cp", Family::C)),
    (0x7CF, 0x3C0, Revision::Driven("RTL8168c/8111c", Family::C)),
    (0x7CF, 0x3C2, Revision::Driven("RTL8168c/8111c", Family::C)),
    (0x7CF, 0x3C3, Revision::Driven("RTL8168c/8111c", Family::C)),
    (0x7C8, 0x3C0, Revision::Driven("RTL8168c/8111c", Family::C)),
    // 8168B (VER_17): driven.
    (0x7C8, 0x380, Revision::Driven("RTL8168b/8111b", Family::B)),
];

/// What the revision with this XID is.
pub fn revision(xid: u16) -> Revision {
    REVISIONS.iter().find(|&&(mask, value, _)| xid & mask == value).map_or(Revision::Unknown, |&(_, _, what)| what)
}

/// The card as the driver reaches it: its registers, and a way to wait.
pub trait Bus {
    fn read8(&mut self, register: usize) -> u8;
    fn read16(&mut self, register: usize) -> u16;
    fn read32(&mut self, register: usize) -> u32;
    fn write8(&mut self, register: usize, value: u8);
    fn write16(&mut self, register: usize, value: u16);
    fn write32(&mut self, register: usize, value: u32);
    /// Waits a little (a tick, or less).
    fn pause(&mut self);
    /// The time, in ticks (100 a second).
    fn ticks(&mut self) -> u64;
}

/// How long a reset may take: 1 s (r8169 waits up to 100 ms).
pub const RESET_WAIT: u64 = 100;

/// Memory both the driver and the card use: where it is mapped here, and
/// where it is for the card (through the IOMMU, or physical).
pub struct Dma {
    base: *mut u8,
    device: u64,
    size: usize,
}

impl Dma {
    /// # Safety
    /// `base` must be a mapping of `size` bytes, writable, that nothing
    /// else uses for as long as the `Dma` lives; `device` is where those
    /// bytes are for the card (one unbroken range).
    pub unsafe fn new(base: *mut u8, device: u64, size: usize) -> Dma {
        Dma { base, device, size }
    }

    fn device(&self, offset: usize) -> u64 {
        self.device + offset as u64
    }

    fn write32(&mut self, offset: usize, value: u32) {
        assert!(offset + 4 <= self.size);
        // SAFETY: inside the mapping (checked above), which is ours;
        // aligned (descriptors are 16-byte aligned). Volatile: the card
        // reads it behind the compiler's back.
        unsafe { self.base.add(offset).cast::<u32>().write_volatile(value.to_le()) }
    }

    fn read32(&self, offset: usize) -> u32 {
        assert!(offset + 4 <= self.size);
        // SAFETY: as in `write32`.
        u32::from_le(unsafe { self.base.add(offset).cast::<u32>().read_volatile() })
    }

    fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= self.size);
        // SAFETY: inside the mapping (checked above); the buffer is the
        // driver's until its descriptor is given to the card.
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.base.add(offset), bytes.len()) }
    }

    fn zero(&mut self, offset: usize, length: usize) {
        assert!(offset + length <= self.size);
        // SAFETY: as in `write_bytes`.
        unsafe { core::ptr::write_bytes(self.base.add(offset), 0, length) }
    }

    /// A buffer the card has handed back: plain memory again until it is
    /// given back, so read as a slice.
    fn slice(&self, offset: usize, length: usize) -> &[u8] {
        assert!(offset + length <= self.size);
        // SAFETY: inside the mapping (checked above); the card does not
        // write this buffer until the driver gives it back, which needs
        // `&mut self` - so not while the slice lives.
        unsafe { core::slice::from_raw_parts(self.base.add(offset), length) }
    }
}

/// An RTL8111/8168, set up and running.
pub struct Card<B: Bus> {
    bus: B,
    dma: Dma,
    /// The next receive descriptor the card will fill.
    rx_next: usize,
    /// The next transmit descriptor to fill, and the oldest the card
    /// has not finished with.
    tx_tail: usize,
    tx_clean: usize,
    pub address: [u8; 6],
    pub xid: u16,
    pub name: &'static str,
    /// Frames dropped as the card handed them back: errors, or a length
    /// or flags that cannot be (K6: a card that lies).
    pub dropped: u64,
}

impl<B: Bus> Card<B> {
    /// Takes the card over: its revision checked (refused if not one
    /// `revision` drives), reset, the rings and buffers set up, its
    /// receiver and transmitter on. Interrupts stay masked until
    /// `enable_interrupts`.
    pub fn start(mut bus: B, mut dma: Dma) -> Result<Card<B>, Refusal> {
        if dma.size < layout::NEEDED {
            return Err(Refusal::Memory);
        }
        let xid = xid(bus.read32(reg::TX_CONFIG));
        let (name, family) = match revision(xid) {
            Revision::Driven(name, family) => (name, family),
            Revision::NeedsFirmware(firmware) => return Err(Refusal::NeedsFirmware(xid, firmware)),
            Revision::NotYet(name) => return Err(Refusal::NotYet(xid, name)),
            Revision::Unknown => return Err(Refusal::Unknown(xid)),
        };
        bus.write16(reg::INTR_MASK, 0);
        bus.write8(reg::CHIP_CMD, reg::CMD_RESET);
        let deadline = bus.ticks() + RESET_WAIT;
        while bus.read8(reg::CHIP_CMD) & reg::CMD_RESET != 0 {
            if bus.ticks() >= deadline {
                return Err(Refusal::Reset);
            }
            bus.pause();
        }
        bus.write16(reg::INTR_STATUS, 0xFFFF);
        let mut address = [0u8; 6];
        for (i, byte) in address.iter_mut().enumerate() {
            *byte = bus.read8(reg::MAC0 + i);
        }

        // The rings: every receive descriptor the card's, with its
        // buffer; every transmit descriptor the driver's.
        dma.zero(layout::RX_RING, layout::PAGE);
        dma.zero(layout::TX_RING, layout::PAGE);
        let mut card = Card { bus, dma, rx_next: 0, tx_tail: 0, tx_clean: 0, address, xid, name, dropped: 0 };
        for n in 0..RX_DESCRIPTORS {
            card.give_rx(n);
        }
        for n in 0..TX_DESCRIPTORS {
            let at = layout::TX_RING + n * desc::SIZE;
            card.dma.write32(at, if n == TX_DESCRIPTORS - 1 { desc::END } else { 0 });
        }
        fence(Ordering::SeqCst);

        // r8169's `rtl_hw_start` for an 8168B/C, in its order, without
        // the per-revision PHY, PCIe PHY and ASPM settings. The longest
        // frame taken is a buffer's (Linux takes 16 KiB buffers and
        // opens it whole): a longer one is dropped by the card.
        let bus = &mut card.bus;
        bus.write8(reg::CFG9346, reg::CFG9346_UNLOCK);
        let cplus = bus.read16(reg::CPLUS_CMD);
        bus.write16(reg::CPLUS_CMD, cplus);
        bus.write8(reg::MAX_TX_PACKET, reg::MAX_TX_PACKET_VALUE);
        bus.write16(reg::INTR_MITIGATE, 0);
        bus.write16(reg::RX_MAX_SIZE, BUFFER as u16);
        // The high halves first (r8169: some boards need it).
        let (rx, tx) = (card.dma.device(layout::RX_RING), card.dma.device(layout::TX_RING));
        bus.write32(reg::TX_DESC_HIGH, (tx >> 32) as u32);
        bus.write32(reg::TX_DESC_LOW, tx as u32);
        bus.write32(reg::RX_DESC_HIGH, (rx >> 32) as u32);
        bus.write32(reg::RX_DESC_LOW, rx as u32);
        bus.write8(reg::CFG9346, reg::CFG9346_LOCK);
        bus.write8(reg::CHIP_CMD, reg::CMD_TX_ENABLE | reg::CMD_RX_ENABLE);
        bus.write32(reg::RX_CONFIG, family.rx_config());
        bus.write32(reg::TX_CONFIG, reg::TX_IFG_NORMAL | reg::TX_DMA_UNLIMITED);
        bus.write32(reg::MAR0, 0);
        bus.write32(reg::MAR4, 0);
        let config = bus.read32(reg::RX_CONFIG);
        bus.write32(reg::RX_CONFIG, config | reg::RX_ACCEPT_BROADCAST | reg::RX_ACCEPT_MINE);
        Ok(card)
    }

    /// Receive descriptor `n` given (back) to the card: its buffer's
    /// address written again (never trusted from the ring), its size,
    /// END on the last, then OWN - last, after the rest is in memory.
    fn give_rx(&mut self, n: usize) {
        let at = layout::RX_RING + n * desc::SIZE;
        let buffer = self.dma.device(layout::RX_BUFFERS + n * BUFFER);
        self.dma.write32(at + 4, 0);
        self.dma.write32(at + 8, buffer as u32);
        self.dma.write32(at + 12, (buffer >> 32) as u32);
        let end = if n == RX_DESCRIPTORS - 1 { desc::END } else { 0 };
        fence(Ordering::SeqCst);
        self.dma.write32(at, desc::OWN | end | BUFFER as u32);
    }

    pub fn enable_interrupts(&mut self) {
        self.bus.write16(reg::INTR_MASK, reg::INTERRUPTS);
    }

    /// After an interrupt: what caused it, cleared.
    pub fn interrupt_seen(&mut self) -> u16 {
        let status = self.bus.read16(reg::INTR_STATUS);
        if status != 0 {
            self.bus.write16(reg::INTR_STATUS, status);
        }
        status
    }

    pub fn link_up(&mut self) -> bool {
        self.bus.read8(reg::PHY_STATUS) & reg::PHY_LINK != 0
    }

    /// Every frame the card has received since the last call, in order,
    /// to `pass` (None for one dropped). Each descriptor goes back to
    /// the card after. How many were looked at.
    pub fn receive(&mut self, mut pass: impl FnMut(Option<&[u8]>)) -> usize {
        let mut seen = 0;
        while seen < RX_DESCRIPTORS {
            let n = self.rx_next;
            let at = layout::RX_RING + n * desc::SIZE;
            let opts1 = self.dma.read32(at);
            if opts1 & desc::OWN != 0 {
                break;
            }
            fence(Ordering::SeqCst); // the buffer is read after OWN, not before
            match frame_length(opts1) {
                Some(length) => pass(Some(self.dma.slice(layout::RX_BUFFERS + n * BUFFER, length))),
                None => {
                    self.dropped += 1;
                    pass(None);
                }
            }
            self.give_rx(n);
            self.rx_next = (n + 1) % RX_DESCRIPTORS;
            seen += 1;
        }
        seen
    }

    /// Takes back the transmit descriptors the card has finished with.
    pub fn take_sent(&mut self) {
        while self.tx_clean != self.tx_tail {
            let at = layout::TX_RING + self.tx_clean * desc::SIZE;
            if self.dma.read32(at) & desc::OWN != 0 {
                break;
            }
            self.tx_clean = (self.tx_clean + 1) % TX_DESCRIPTORS;
        }
    }

    /// No room for another frame: one descriptor is kept empty, so a
    /// full ring is never mistaken for an empty one.
    pub fn transmit_full(&mut self) -> bool {
        self.take_sent();
        (self.tx_tail + 1) % TX_DESCRIPTORS == self.tx_clean
    }

    /// Puts `frame` (FRAME_MIN to FRAME_MAX bytes) on the wire, filled up
    /// to WIRE_MIN with zeros. False if there is no room, or it is not
    /// a frame.
    pub fn send(&mut self, frame: &[u8]) -> bool {
        if !(FRAME_MIN..=FRAME_MAX).contains(&frame.len()) || self.transmit_full() {
            return false;
        }
        let n = self.tx_tail;
        let buffer = layout::TX_BUFFERS + n * BUFFER;
        self.dma.write_bytes(buffer, frame);
        let length = frame.len().max(WIRE_MIN);
        if frame.len() < WIRE_MIN {
            self.dma.zero(buffer + frame.len(), WIRE_MIN - frame.len());
        }
        let at = layout::TX_RING + n * desc::SIZE;
        let address = self.dma.device(buffer);
        self.dma.write32(at + 4, 0);
        self.dma.write32(at + 8, address as u32);
        self.dma.write32(at + 12, (address >> 32) as u32);
        let end = if n == TX_DESCRIPTORS - 1 { desc::END } else { 0 };
        fence(Ordering::SeqCst);
        self.dma.write32(at, desc::OWN | end | desc::FIRST | desc::LAST | length as u32);
        fence(Ordering::SeqCst);
        self.tx_tail = (n + 1) % TX_DESCRIPTORS;
        self.bus.write8(reg::TX_POLL, reg::TX_POLL_NPQ);
        true
    }

    /// The groups whose frames the card is to take (K36): any at all,
    /// and the multicast filter is opened whole - Linux's r8169 does the
    /// same past its hash's limits, and the network service keeps back
    /// frames of groups it did not join. None: multicasts refused.
    pub fn set_groups(&mut self, groups: &[[u8; 6]]) {
        let all = if groups.is_empty() { 0 } else { u32::MAX };
        let mut config = self.bus.read32(reg::RX_CONFIG) & !reg::RX_ACCEPT_MULTICAST;
        if !groups.is_empty() {
            config |= reg::RX_ACCEPT_MULTICAST;
        }
        self.bus.write32(reg::MAR0, all);
        self.bus.write32(reg::MAR4, all);
        self.bus.write32(reg::RX_CONFIG, config);
    }
}

/// A received descriptor's frame length, without the CRC - if the card's
/// word can be trusted: no error, the whole frame in this one buffer
/// (FIRST and LAST), and a length that fits the buffer and is a frame.
/// None: dropped.
pub fn frame_length(opts1: u32) -> Option<usize> {
    if opts1 & desc::RX_ERROR != 0 || opts1 & (desc::FIRST | desc::LAST) != desc::FIRST | desc::LAST {
        return None;
    }
    let length = (opts1 & desc::LENGTH) as usize;
    if length > BUFFER || length < desc::CRC {
        return None;
    }
    let frame = length - desc::CRC;
    (FRAME_MIN..=FRAME_MAX).contains(&frame).then_some(frame)
}

/// Why a card is not driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Its revision needs a PHY firmware patch (Linux's file named).
    NeedsFirmware(u16, &'static str),
    /// A revision with a start-up of its own, not done here.
    NotYet(u16, &'static str),
    /// A revision this driver does not know.
    Unknown(u16),
    /// Too little DMA memory.
    Memory,
    /// The reset never finished.
    Reset,
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match *self {
            Refusal::NeedsFirmware(xid, file) => write!(f, "revision XID {xid:#05x} needs Realtek's PHY firmware (Linux: rtl_nic/{file}.fw), which this driver does not load - not driven"),
            Refusal::NotYet(xid, name) => write!(f, "revision XID {xid:#05x} ({name}) needs a start-up of its own that this driver does not do yet - not driven"),
            Refusal::Unknown(xid) => write!(f, "revision XID {xid:#05x} is not one this driver knows - not driven"),
            Refusal::Memory => write!(f, "too little DMA memory"),
            Refusal::Reset => write!(f, "the card did not finish its reset"),
        }
    }
}
