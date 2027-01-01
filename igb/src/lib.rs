//! Intel's igb family of gigabit Ethernet cards: the 82576 (QEMU's
//! `-device igb`), 82580, I350, I210 and I211 - how one is started and
//! how it sends and receives frames (igb-1, K308; docs/design/igb.md).
//!
//! igb is e1000's descendant: the registers both have keep e1000's
//! offsets, and what is really the same is taken from the `e1000` crate
//! (the Bus trait, the MDIC transaction, the multicast table's hash).
//! What is new is the queue: each ring has its own control registers
//! (SRRCTL, RXDCTL, TXDCTL), its descriptors are the *advanced* ones,
//! and MSI-X causes are routed by IVAR and masked through EIMS.
//!
//! Every field the card writes - a descriptor's write-back, a register,
//! an NVM word - is a number to check, never a pointer or an index to
//! follow: a card that lies, or breaks, cannot make the driver read or
//! write outside its own buffers, loop for ever, or allocate (the
//! design's hostile-device rules; `desc::RxWriteBack`, and the tests).
//!
//! Everything that is not a system call is here, written against `Bus`
//! and tested on the host against a simulated 82576 (`tests.rs`); the
//! program that drives a real card is `user/src/bin/igb.rs`.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

pub use e1000::Bus;

pub mod desc;
pub mod nvm;
pub mod phy;
pub mod reg;

#[cfg(test)]
mod tests;

/// Intel's PCI vendor number.
pub const VENDOR: u16 = 0x8086;

/// The MAC's generation: what differs between them at the start (the
/// NVM's sections, the iNVM).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mac {
    I82576,
    I82580,
    I350,
    I210,
    I211,
}

/// A card of the family, by its PCI device number.
#[derive(Clone, Copy, Debug)]
pub struct Model {
    pub device: u16,
    pub name: &'static str,
    pub mac: Mac,
    /// Seen working: only these are driven (`DRIVEN`, drivers.table).
    pub tested: bool,
}

/// The copper cards with the internal PHY (fiber, SerDes and SGMII ones
/// are not listed: the PHY code is copper's). Only QEMU's 82576 has been
/// seen working; the others are here so that driving one, after a test
/// on the real card, is its `tested` and drivers.table's row - and their
/// start's differences (the NVM's sections, the iNVM) are written and
/// host-tested already. Why not all at once: docs/design/igb.md, "Ids".
pub const MODELS: [Model; 10] = [
    Model { device: 0x10C9, name: "82576", mac: Mac::I82576, tested: true },
    Model { device: 0x10E8, name: "82576 (quad port)", mac: Mac::I82576, tested: false },
    Model { device: 0x150A, name: "82576NS", mac: Mac::I82576, tested: false },
    Model { device: 0x1526, name: "82576 (quad port, ET2)", mac: Mac::I82576, tested: false },
    Model { device: 0x150E, name: "82580", mac: Mac::I82580, tested: false },
    Model { device: 0x1516, name: "82580 (dual port)", mac: Mac::I82580, tested: false },
    Model { device: 0x1521, name: "I350", mac: Mac::I350, tested: false },
    Model { device: 0x1533, name: "I210", mac: Mac::I210, tested: false },
    Model { device: 0x157B, name: "I210 (flashless)", mac: Mac::I210, tested: false },
    Model { device: 0x1539, name: "I211", mac: Mac::I211, tested: false },
];

/// The device numbers driven: MODELS' tested ones (a test holds the two
/// together; devices::table::check holds drivers.table's row to this).
pub const DRIVEN: [u16; 1] = [0x10C9];

/// The model of a card with these PCI numbers, if it is listed.
pub fn model(vendor: u16, device: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| vendor == VENDOR && m.device == device)
}

/// The model, if it is one that is driven.
pub fn driven(vendor: u16, device: u16) -> Option<&'static Model> {
    model(vendor, device).filter(|m| m.tested)
}

/// The rings: 256 descriptors each, one page each (e1000's sizes,
/// net-fast-1's reasons).
pub const RX_DESCRIPTORS: usize = 256;
pub const TX_DESCRIPTORS: usize = 256;
/// A buffer per descriptor, 2 KiB (SRRCTL's 2): a whole frame fits.
pub const BUFFER: usize = 2048;
/// The shortest frame on the wire, without the CRC: shorter ones are
/// filled with zeroes (the 82576 needs 17 bytes at least; every frame
/// here has 60).
pub const WIRE_MIN: usize = 60;
/// The card is told of new frames at least every this many (e1000's).
pub const TELL_AFTER: usize = 32;
/// ... and of receive buffers given back once this many are (e1000's).
pub const RX_TELL_AFTER: usize = 16;
/// The most descriptors one frame takes: a context and its data.
pub const MOST_PER_FRAME: usize = 2;

/// Where everything is in the driver's DMA memory - e1000's layout.
pub mod layout {
    use super::{BUFFER, RX_DESCRIPTORS, TX_DESCRIPTORS};
    pub const PAGE: usize = 4096;
    pub const RX_RING: usize = 0x0000;
    pub const TX_RING: usize = 0x1000;
    pub const RX_BUFFERS: usize = 0x2000;
    pub const TX_BUFFERS: usize = RX_BUFFERS + RX_DESCRIPTORS * BUFFER;
    pub const NEEDED: usize = TX_BUFFERS + TX_DESCRIPTORS * BUFFER;
}

const _: () = assert!(RX_DESCRIPTORS * desc::SIZE <= layout::TX_RING && TX_DESCRIPTORS * desc::SIZE <= layout::PAGE);
const _: () = assert!((RX_DESCRIPTORS * desc::SIZE).is_multiple_of(128) && (TX_DESCRIPTORS * desc::SIZE).is_multiple_of(128));
const _: () = assert!(TX_DESCRIPTORS <= u16::MAX as usize && BUFFER == reg::SRRCTL_BSIZEPKT_KIB as usize * 1024);

/// How long things may take, in ticks (100 a second).
pub const MASTER_WAIT: u64 = 80;
pub const RESET_WAIT: u64 = 100;
pub const AUTO_READ_WAIT: u64 = 1;
pub const QUEUE_WAIT: u64 = 1;
/// A link waited for after the start (a real PHY negotiates in 2-3 s,
/// QEMU's 500 ms after the restart).
pub const LINK_WAIT: u64 = 500;

/// Memory both the driver and the card use: where it is mapped here, and
/// where it is for the card. igb's own (not e1000's, whose accessors'
/// safety belongs to e1000's Card): every access checked against the
/// size, volatile - the card reads and writes it behind our back.
pub struct Dma {
    base: *mut u8,
    physical: u64,
    size: usize,
}

impl Dma {
    /// # Safety
    /// `base` must be a mapping of `size` bytes, writable, that nothing
    /// else uses for as long as the `Dma` lives; `physical` is where
    /// those bytes are for the card (one unbroken range).
    pub unsafe fn new(base: *mut u8, physical: u64, size: usize) -> Dma {
        Dma { base, physical, size }
    }

    fn physical(&self, offset: usize) -> u64 {
        self.physical + offset as u64
    }

    fn write8(&mut self, offset: usize, value: u8) {
        assert!(offset < self.size);
        // SAFETY: inside the mapping (checked above), which is ours.
        unsafe { self.base.add(offset).write_volatile(value) }
    }

    fn read8(&self, offset: usize) -> u8 {
        assert!(offset < self.size);
        // SAFETY: as in `write8`.
        unsafe { self.base.add(offset).read_volatile() }
    }

    fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        for (n, &byte) in bytes.iter().enumerate() {
            self.write8(offset + n, byte);
        }
    }

    /// A descriptor's 16 bytes, copied out: parsed from the copy, so a
    /// card writing meanwhile cannot change a field between its check
    /// and its use.
    fn descriptor(&self, offset: usize) -> [u8; desc::SIZE] {
        core::array::from_fn(|n| self.read8(offset + n))
    }

    /// A buffer the card has handed back: plain memory until it is
    /// given back, so read as a slice.
    fn slice(&self, offset: usize, length: usize) -> &[u8] {
        assert!(offset + length <= self.size);
        // SAFETY: inside the mapping (checked above); the card may write
        // it only once it is given back, which needs `&mut self` - not
        // while the slice lives. (A card that writes a buffer it does
        // not own changes bytes, never where they are.)
        unsafe { core::slice::from_raw_parts(self.base.add(offset), length) }
    }
}

/// Why a card was not taken. Each says which rule refused; none is
/// worked around by force.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Dma,
    /// CTRL.RST did not clear in RESET_WAIT.
    Reset,
    /// Not the internal copper PHY: CTRL_EXT's link mode (SerDes, SGMII,
    /// 1000BASE-KX) as read.
    NotCopper(u32),
    /// The firmware would not give up the NVM.
    NvmBusy(phy::Busy),
    /// An NVM word could not be read.
    Nvm(nvm::Error),
    /// The NVM's checksum is wrong: the sum, and the section's start.
    Checksum(u16, u16),
    /// Neither RAR 0 nor the NVM gives a usable address.
    NoAddress,
    /// The PHY: the firmware holds it, or it does not answer.
    Phy(phy::PhyError),
    /// A queue's enable bit did not stick.
    Queue(&'static str),
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Refusal::Dma => write!(f, "too little DMA memory, or not page-aligned"),
            Refusal::Reset => write!(f, "the card did not come out of its reset"),
            Refusal::NotCopper(mode) => write!(f, "its link is not the internal copper PHY (CTRL_EXT link mode {mode}): SerDes and SGMII are not driven"),
            Refusal::NvmBusy(busy) => write!(f, "the NVM's semaphore: {busy} - not forced, not driven"),
            Refusal::Nvm(error) => write!(f, "its NVM could not be read ({error:?})"),
            Refusal::Checksum(sum, at) => write!(f, "its NVM's checksum is wrong (words {at:#x}-{:#x} sum to {sum:#06x}, not 0xbaba) - not driven, as Linux's igb", at + nvm::CHECKSUM_WORDS - 1),
            Refusal::NoAddress => write!(f, "it has no usable Ethernet address (neither RAR 0 nor its NVM gives one)"),
            Refusal::Phy(phy::PhyError::Busy(busy)) => write!(f, "the PHY's semaphore: {busy} - not forced, not driven"),
            Refusal::Phy(phy::PhyError::Mdi) => write!(f, "its PHY does not answer on MDIO, or cannot autonegotiate"),
            Refusal::Queue(which) => write!(f, "its {which} queue would not switch on"),
        }
    }
}

/// Where the address came from, and whether the NVM agrees (said in the
/// start line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressFrom {
    /// The NVM was the iNVM (a flashless I210, an I211).
    pub invm: bool,
    /// What the NVM's words 0-2 gave, if it had them.
    pub nvm: Option<[u8; 6]>,
    /// RAR 0 was unusable, and the NVM's address was written there.
    pub written: bool,
    /// The 82576's alternate address (NVM word 0x37's), used and
    /// written to RAR 0.
    pub alternate: bool,
}

/// How the card interrupts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupts {
    /// Not at all: looked at every tick.
    Polled,
    /// MSI, or a pin: one line, every cause.
    Single,
    /// MSI-X, its vectors for receive, transmit and the rest (each below
    /// reg::VECTORS_USED_MAX; shared when fewer were given).
    Msix { receive: u8, transmit: u8, other: u8 },
}

/// Linux igb's 20K setting: at most 20000 interrupts a second.
pub const THROTTLE_DEFAULT: u32 = 20_000;

/// EITR's value for at most `per_second` interrupts a second: the
/// interval in quarter microseconds, in bits 14:2; 0 for no limit.
pub fn throttle_interval(per_second: u32) -> u32 {
    if per_second == 0 {
        return 0;
    }
    // Microseconds between interrupts, at most what the field holds
    // (0x7FFC >> 2): a rate under ~123 a second is that, not a wrap.
    ((1_000_000 / per_second.min(1_000_000)).min(reg::EITR_INTERVAL_MASK >> 2) << 2) & reg::EITR_INTERVAL_MASK
}

/// The link as the MAC has it (STATUS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub up: bool,
    /// 10, 100 or 1000 Mb/s.
    pub speed: u16,
    pub full: bool,
}

impl Link {
    pub fn from_status(status: u32) -> Link {
        let speed = match (status & reg::STATUS_SPEED_MASK) >> reg::STATUS_SPEED_SHIFT {
            0 => 10,
            1 => 100,
            _ => 1000,
        };
        Link { up: status & reg::STATUS_LU != 0, speed, full: status & reg::STATUS_FD != 0 }
    }
}

/// A card of the igb family, set up and running.
pub struct Card<B: Bus> {
    bus: B,
    dma: Dma,
    pub mac: Mac,
    /// Which port of the chip (STATUS.FUNC_ID).
    pub function: u8,
    phy: phy::Phy,
    rx_next: usize,
    rx_discarding: bool,
    rx_untold: usize,
    tx_tail: usize,
    tx_clean: usize,
    /// For the frame whose first descriptor is at n: its last one, where
    /// DD is looked for. The driver's own memory, never the card's.
    frame_end: [u16; TX_DESCRIPTORS],
    untold: usize,
    interrupts: Interrupts,
    /// The vectors enabled in MSI-X mode (EIMS), given again after each.
    msix_mask: u32,
    /// The link the driver last saw.
    link: Option<Link>,
    /// Descriptors given back as sent, ever (wrapping): tx_clean comes
    /// round to the same index, a count does not (`stalled`).
    cleaned: u64,
    /// `cleaned` when the ring was last found full (`stalled`).
    stuck_clean: Option<u64>,
    pub address: [u8; 6],
    pub address_from: AddressFrom,
    /// Whether the PHY was reset (false: the firmware blocks resets).
    pub phy_reset: bool,
    /// Receive write-backs no frame can have (a length past the buffer
    /// or under a header): a card that lies, or is broken.
    pub lies: u64,
}

impl<B: Bus> Card<B> {
    /// Takes the card over, in Linux igb's order (docs/design/igb.md,
    /// "Start"): quiet, reset, the NVM and the address, the tables
    /// cleared, the PHY reset and autonegotiation started (not waited
    /// for: `wait_for_link`), the rings on. Interrupts stay masked until
    /// `enable_interrupts`.
    pub fn start(bus: B, dma: Dma, mac: Mac) -> Result<Card<B>, Refusal> {
        if dma.size < layout::NEEDED || !dma.physical.is_multiple_of(layout::PAGE as u64) {
            return Err(Refusal::Dma);
        }
        let mut card = Card {
            bus,
            dma,
            mac,
            function: 0,
            phy: phy::Phy::new(0),
            rx_next: 0,
            rx_discarding: false,
            rx_untold: 0,
            tx_tail: 0,
            tx_clean: 0,
            frame_end: [0; TX_DESCRIPTORS],
            untold: 0,
            interrupts: Interrupts::Polled,
            msix_mask: 0,
            link: None,
            cleaned: 0,
            stuck_clean: None,
            address: [0; 6],
            address_from: AddressFrom { invm: false, nvm: None, written: false, alternate: false },
            phy_reset: false,
            lies: 0,
        };
        card.reset()?;
        card.take_address()?;
        card.clear_tables();
        card.start_link()?;
        if let Err(why) = card.start_rings() {
            // The receive ring may be live already: quiet before the
            // refusal (the kernel also stops its bus mastering, K77).
            card.quiesce();
            return Err(why);
        }
        let extended = card.bus.read(reg::CTRL_EXT);
        // The firmware told a driver has the card (Linux's
        // igb_get_hw_control); `quiesce` gives it back.
        card.bus.write(reg::CTRL_EXT, extended | reg::CTRL_EXT_DRV_LOAD);
        Ok(card)
    }

    fn wait(&mut self, ticks: u64, mut done: impl FnMut(&mut B) -> bool) -> bool {
        let deadline = self.bus.ticks() + ticks;
        loop {
            if done(&mut self.bus) {
                return true;
            }
            if self.bus.ticks() >= deadline {
                return false;
            }
            self.bus.pause();
        }
    }

    /// Steps 2-6: master off, quiet, reset, the NVM's auto-read, copper.
    fn reset(&mut self) -> Result<(), Refusal> {
        let bus = &mut self.bus;
        bus.write(reg::IMC, u32::MAX);
        let control = bus.read(reg::CTRL);
        bus.write(reg::CTRL, control | reg::CTRL_GIO_MASTER_DISABLE);
        // Not cleared in time: on, as Linux (its reset stops the DMA).
        self.wait(MASTER_WAIT, |bus| bus.read(reg::STATUS) & reg::STATUS_GIO_MASTER_ENABLE == 0);
        let bus = &mut self.bus;
        // The 82576's PCIe completions, after the master is off - as
        // Linux's `igb_reset_hw_82575`, which alone does it (not the
        // 82580's, I350's or I210's resets): requests that time out not
        // asked for again, and a version 1 capability's timeout set to
        // 10 ms here (a version 2's is in configuration space, DEVCTL2 -
        // not set: see the design note).
        if self.mac == Mac::I82576 {
            let gcr = bus.read(reg::GCR);
            let mut new = gcr & !reg::GCR_CMPL_TMOUT_RESEND;
            if gcr & reg::GCR_CAP_VER2 == 0 && gcr & reg::GCR_CMPL_TMOUT_MASK == 0 {
                new |= reg::GCR_CMPL_TMOUT_10MS;
            }
            if new != gcr {
                bus.write(reg::GCR, new);
            }
        }
        bus.write(reg::IMC, u32::MAX);
        bus.write(reg::RCTL, 0);
        // EN off, its other bits kept (reserved ones set by default;
        // Linux changes only its own fields).
        let send = bus.read(reg::TCTL) & !reg::TCTL_EN;
        bus.write(reg::TCTL, send | reg::TCTL_PSP);
        let _ = bus.read(reg::STATUS);
        bus.pause();
        let control = bus.read(reg::CTRL);
        bus.write(reg::CTRL, control | reg::CTRL_RST);
        // The datasheet: no access for a while after the reset begins.
        bus.pause();
        if !self.wait(RESET_WAIT, |bus| bus.read(reg::CTRL) & reg::CTRL_RST == 0) {
            return Err(Refusal::Reset);
        }
        // QEMU's igb never sets AUTO_RD; Linux goes on without it.
        self.wait(AUTO_READ_WAIT, |bus| bus.read(reg::EECD) & reg::EECD_AUTO_RD != 0);
        let bus = &mut self.bus;
        bus.write(reg::IMC, u32::MAX);
        let _ = bus.read(reg::ICR);
        let mode = bus.read(reg::CTRL_EXT) & reg::CTRL_EXT_LINK_MODE_MASK;
        if mode != 0 {
            return Err(Refusal::NotCopper(mode >> 22));
        }
        self.function = ((bus.read(reg::STATUS) & reg::STATUS_FUNC_MASK) >> reg::STATUS_FUNC_SHIFT) as u8;
        self.phy = phy::Phy::new(self.function);
        Ok(())
    }

    /// Steps 7-8: the NVM read (and its checksum checked, where it has
    /// one), RAR 0 taken - or the NVM's address written there.
    fn take_address(&mut self) -> Result<(), Refusal> {
        let (mac, function) = (self.mac, self.function);
        let invm = matches!(mac, Mac::I210 | Mac::I211) && self.bus.read(reg::EECD) & reg::EECD_FLASH_DETECTED_I210 == 0;
        type Words = (Option<[u16; 3]>, Option<[u16; 3]>);
        let words = phy::with_sync(&mut self.bus, reg::SWFW_EEP, |bus| -> Result<Words, Refusal> {
            if invm {
                // No checksum in an iNVM; a word not written is simply
                // not there.
                let records = nvm::read_invm(bus);
                let word = |n| nvm::invm_word(&records, n).ok();
                return Ok((
                    match (word(0), word(1), word(2)) {
                        (Some(a), Some(b), Some(c)) => Some([a, b, c]),
                        _ => None,
                    },
                    None,
                ));
            }
            // 82580: each port's section checked only when the NVM says
            // so (compatibility word 3, bit 15); I350: always; the
            // others have one section.
            let mut at = nvm::section(mac, function);
            if mac == Mac::I82580 && nvm::read_eerd(bus, 3).map_err(Refusal::Nvm)? & 0x8000 == 0 {
                at = 0;
            }
            let mut words = [0u16; nvm::CHECKSUM_WORDS as usize];
            for (n, word) in words.iter_mut().enumerate() {
                *word = nvm::read_eerd(bus, at + n as u16).map_err(Refusal::Nvm)?;
            }
            let sum = nvm::checksum(&words);
            if sum != nvm::SUM {
                return Err(Refusal::Checksum(sum, at));
            }
            // The address is in this function's section even where the
            // checksum was section 0's.
            let base = nvm::section(mac, function);
            let mut address = [0u16; 3];
            for (n, word) in address.iter_mut().enumerate() {
                *word = nvm::read_eerd(bus, base + n as u16).map_err(Refusal::Nvm)?;
            }
            // The 82576's alternate address (Linux's
            // `igb_check_alt_mac_addr`, for parts before the 82580).
            let mut alternate = None;
            if mac == Mac::I82576 {
                if let Some(at) = nvm::alternate_at(nvm::read_eerd(bus, nvm::ALT_POINTER).map_err(Refusal::Nvm)?, function) {
                    let mut words = [0u16; 3];
                    for (n, word) in words.iter_mut().enumerate() {
                        *word = nvm::read_eerd(bus, at + n as u16).map_err(Refusal::Nvm)?;
                    }
                    alternate = Some(words);
                }
            }
            Ok((Some(address), alternate))
        })
        .map_err(Refusal::NvmBusy)??;
        let (words, alternate) = words;
        let from_nvm = words.map(|w| nvm::address(w, mac, function)).filter(|&a| nvm::usable(a));
        // Used as is - no bit flipped for the function - and, as Linux,
        // only if it is a card's address (a group's is ignored).
        let alternate = alternate.map(nvm::bytes).filter(|&a| nvm::usable(a));
        let (low, high) = (self.bus.read(reg::ral(0)), self.bus.read(reg::rah(0)));
        let (l, h) = (low.to_le_bytes(), high.to_le_bytes());
        let rar = [l[0], l[1], l[2], l[3], h[0], h[1]];
        let mut written = false;
        self.address = if let Some(address) = alternate {
            // Linux writes it to RAR 0 at each reset; so here.
            self.bus.write(reg::ral(0), u32::from_le_bytes([address[0], address[1], address[2], address[3]]));
            self.bus.write(reg::rah(0), u32::from(address[4]) | u32::from(address[5]) << 8 | reg::RAH_AV);
            address
        } else if high & reg::RAH_AV != 0 && nvm::usable(rar) {
            rar
        } else if let Some(address) = from_nvm {
            self.bus.write(reg::ral(0), u32::from_le_bytes([address[0], address[1], address[2], address[3]]));
            self.bus.write(reg::rah(0), u32::from(address[4]) | u32::from(address[5]) << 8 | reg::RAH_AV);
            written = true;
            address
        } else {
            return Err(Refusal::NoAddress);
        };
        self.address_from = AddressFrom { invm, nvm: from_nvm, written, alternate: alternate.is_some() };
        Ok(())
    }

    /// Step 9: no multicast, no other addresses, no VLAN filter.
    fn clear_tables(&mut self) {
        let bus = &mut self.bus;
        for word in 0..reg::MTA_WORDS {
            bus.write(reg::MTA + 4 * word, 0);
        }
        for n in 1..reg::rar_entries(self.mac) {
            bus.write(reg::ral(n), 0);
            bus.write(reg::rah(n), 0);
        }
        for word in 0..reg::VFTA_WORDS {
            bus.write(reg::VFTA + 4 * word, 0);
        }
    }

    /// Step 10: the MAC's link set (its speed from the PHY), the PHY
    /// reset unless the firmware blocks it, autonegotiation started.
    fn start_link(&mut self) -> Result<(), Refusal> {
        let control = self.bus.read(reg::CTRL);
        let clear = reg::CTRL_LRST | reg::CTRL_FRCSPD | reg::CTRL_FRCDPX | reg::CTRL_PHY_RST | reg::CTRL_VME | reg::CTRL_GIO_MASTER_DISABLE | reg::CTRL_RFCE | reg::CTRL_TFCE;
        self.bus.write(reg::CTRL, (control & !clear) | reg::CTRL_SLU);
        let phy = self.phy;
        let cfg_done = if matches!(self.mac, Mac::I210 | Mac::I211) { reg::EEMNGCTL_I210 } else { reg::EEMNGCTL };
        self.phy_reset = phy.reset(&mut self.bus, self.function, cfg_done).map_err(Refusal::Phy)?;
        phy.start_autoneg(&mut self.bus).map_err(Refusal::Phy)?;
        Ok(())
    }

    /// Steps 11-12: the rings, each queue switched on before its tail
    /// moves (the 82576's rule), then the receiver and transmitter.
    fn start_rings(&mut self) -> Result<(), Refusal> {
        for n in 0..RX_DESCRIPTORS {
            let buffer = self.dma.physical(layout::RX_BUFFERS + n * BUFFER);
            self.dma.write_bytes(layout::RX_RING + n * desc::SIZE, &desc::rx_give(buffer));
        }
        for n in 0..TX_DESCRIPTORS {
            self.dma.write_bytes(layout::TX_RING + n * desc::SIZE, &[0; desc::SIZE]);
        }
        fence(Ordering::SeqCst);
        let rx = self.dma.physical(layout::RX_RING);
        let tx = self.dma.physical(layout::TX_RING);
        let bus = &mut self.bus;
        bus.write(reg::RXDCTL, 0);
        bus.write(reg::RDBAL, rx as u32);
        bus.write(reg::RDBAH, (rx >> 32) as u32);
        bus.write(reg::RDLEN, (RX_DESCRIPTORS * desc::SIZE) as u32);
        bus.write(reg::SRRCTL, reg::SRRCTL_BSIZEPKT_KIB | reg::SRRCTL_DESCTYPE_ADV_ONEBUF);
        bus.write(reg::RDH, 0);
        bus.write(reg::RDT, 0);
        bus.write(reg::RXDCTL, reg::xdctl(8, 8, 1) | reg::XDCTL_ENABLE);
        if !self.wait(QUEUE_WAIT, |bus| bus.read(reg::RXDCTL) & reg::XDCTL_ENABLE != 0) {
            return Err(Refusal::Queue("receive"));
        }
        let bus = &mut self.bus;
        bus.write(reg::RXCSUM, reg::RXCSUM_IPOFLD | reg::RXCSUM_TUOFLD);
        // Promiscuous off (UPE, MPE clear), no long frames, no VLAN
        // filter; broadcasts; the CRC stripped; MO 0 (e1000's hash).
        bus.write(reg::RCTL, reg::RCTL_EN | reg::RCTL_BAM | reg::RCTL_SECRC);
        // All but one: the one before head stays the driver's.
        bus.write(reg::RDT, (RX_DESCRIPTORS - 1) as u32);

        bus.write(reg::TXDCTL, 0);
        bus.write(reg::TDBAL, tx as u32);
        bus.write(reg::TDBAH, (tx >> 32) as u32);
        bus.write(reg::TDLEN, (TX_DESCRIPTORS * desc::SIZE) as u32);
        bus.write(reg::TDH, 0);
        bus.write(reg::TDT, 0);
        bus.write(reg::TXDCTL, reg::xdctl(8, 1, 1) | reg::XDCTL_ENABLE);
        if !self.wait(QUEUE_WAIT, |bus| bus.read(reg::TXDCTL) & reg::XDCTL_ENABLE != 0) {
            return Err(Refusal::Queue("transmit"));
        }
        // Read, its own fields changed, as Linux's `igb_configure_tx`:
        // the reserved bits the card sets at reset are kept.
        let send = self.bus.read(reg::TCTL) & !(reg::TCTL_CT_MASK | reg::TCTL_COLD_MASK);
        self.bus.write(reg::TCTL, send | reg::TCTL_EN | reg::TCTL_PSP | reg::TCTL_CT | reg::TCTL_COLD | reg::TCTL_RTLC);
        Ok(())
    }

    /// Waits at most `ticks` for the link; whether it came.
    pub fn wait_for_link(&mut self, ticks: u64) -> bool {
        self.wait(ticks, |bus| bus.read(reg::STATUS) & reg::STATUS_LU != 0)
    }

    /// Lets the card interrupt, `how`, at most `per_second` times a
    /// second on each vector (0: no limit).
    pub fn enable_interrupts(&mut self, how: Interrupts, per_second: u32) {
        self.interrupts = how;
        let interval = throttle_interval(per_second) | reg::EITR_CNT_IGNR;
        let bus = &mut self.bus;
        match how {
            Interrupts::Polled => {}
            Interrupts::Single => {
                // Queue 0's causes on vector 0, as Linux in this mode.
                bus.write(reg::IVAR0, reg::IVAR_VALID | reg::IVAR_VALID << 8);
                bus.write(reg::eitr(0), interval);
                bus.write(reg::IMS, reg::INTERRUPTS_SINGLE);
            }
            Interrupts::Msix { receive, transmit, other } => {
                assert!(receive.max(transmit).max(other) < reg::VECTORS_USED_MAX, "an MSI-X vector past the ones used");
                bus.write(reg::GPIE, reg::GPIE_NSICR | reg::GPIE_MSIX_MODE | reg::GPIE_EIAME | reg::GPIE_PBA);
                bus.write(reg::IVAR0, (reg::IVAR_VALID | u32::from(receive)) | (reg::IVAR_VALID | u32::from(transmit)) << 8);
                bus.write(reg::IVAR_MISC, (reg::IVAR_VALID | u32::from(other)) << 8);
                let mask = 1 << receive | 1 << transmit | 1 << other;
                bus.write(reg::EIAC, mask);
                bus.write(reg::EIAM, mask);
                for vector in 0..reg::VECTORS_USED_MAX {
                    if mask & 1 << vector != 0 {
                        bus.write(reg::eitr(vector), interval);
                    }
                }
                self.msix_mask = mask;
                bus.write(reg::EIMS, mask);
                bus.write(reg::IMS, reg::INTERRUPTS_OTHER);
            }
        }
    }

    /// After an interrupt on the one line, or on the vector that carries
    /// the "other" causes: ICR read - which clears it, and is the
    /// answer - and the vectors let again (EIAME masked the one that
    /// fired). The causes, for LSC.
    pub fn interrupt_seen(&mut self) -> u32 {
        let why = self.bus.read(reg::ICR);
        if self.msix_mask != 0 {
            self.bus.write(reg::EIMS, self.msix_mask);
        }
        why
    }

    /// After a message on a vector that carries only queue causes: they
    /// cleared themselves (EIAC); ICR is not read (e1000's net-fast-1
    /// rule), the vectors let again.
    pub fn queue_interrupt_seen(&mut self) {
        if self.msix_mask == 0 {
            let _ = self.interrupt_seen();
            return;
        }
        self.bus.write(reg::EIMS, self.msix_mask);
    }

    /// Whether `vector` carries only queue causes (not the others').
    pub fn queue_only(&self, vector: usize) -> bool {
        match self.interrupts {
            Interrupts::Msix { receive, transmit, other } => (vector == usize::from(receive) || vector == usize::from(transmit)) && vector != usize::from(other),
            _ => false,
        }
    }

    pub fn link(&mut self) -> Link {
        Link::from_status(self.bus.read(reg::STATUS))
    }

    /// The link now, and whether it changed since the driver last looked
    /// (Some: the change, to say; the first look is a change).
    pub fn link_changed(&mut self) -> Option<Link> {
        let now = self.link();
        let changed = self.link.is_none_or(|before| before.up != now.up || (now.up && before != now));
        self.link = Some(now);
        changed.then_some(now)
    }

    /// The PHY's view of autonegotiation (for the link line).
    pub fn negotiation(&mut self) -> Result<phy::Negotiation, phy::PhyError> {
        // One try for the semaphore each: asked while serving.
        let phy = self.phy.quick();
        phy.registers(&mut self.bus).map(phy::Negotiation::read)
    }

    /// Every frame received since the last look, in order, to `pass`:
    /// the frame, or None for one damaged, too big for a buffer, or
    /// whose write-back lied; and whether its sums were checked right.
    /// Each buffer goes back to the card after `pass` has seen it. At
    /// most a ring's worth a call. How many descriptors were taken.
    pub fn receive(&mut self, mut pass: impl FnMut(Option<&[u8]>, bool)) -> usize {
        let mut taken = 0;
        let mut given = None;
        while taken < RX_DESCRIPTORS {
            let at = layout::RX_RING + self.rx_next * desc::SIZE;
            // DD first; the rest only after it was seen (Acquire), from
            // one copy of the 16 bytes.
            if self.dma.read8(at + 8) & desc::RX_DD as u8 == 0 {
                break;
            }
            fence(Ordering::Acquire);
            let written = desc::RxWriteBack::parse(&self.dma.descriptor(at));
            let whole = written.end_of_packet();
            let buffer = layout::RX_BUFFERS + self.rx_next * BUFFER;
            match (whole, self.rx_discarding, written.verdict(BUFFER)) {
                (true, false, desc::Verdict::Frame { length, checked }) => pass(Some(self.dma.slice(buffer, length)), checked),
                (true, false, desc::Verdict::Lie) => {
                    self.lies += 1;
                    pass(None, false);
                }
                // A damaged frame, or the last piece of one too big for a
                // buffer: one frame lost.
                (true, _, _) => pass(None, false),
                // Not the end of a frame: its other pieces follow.
                (false, _, _) => {}
            }
            self.rx_discarding = !whole;
            // Given back: the whole descriptor written again - the
            // write-back overwrote the address, which is ours to say.
            let physical = self.dma.physical(buffer);
            self.dma.write_bytes(at, &desc::rx_give(physical));
            given = Some(self.rx_next);
            self.rx_next = (self.rx_next + 1) % RX_DESCRIPTORS;
            taken += 1;
        }
        self.rx_untold += taken;
        if let Some(last) = given {
            if self.rx_untold >= RX_TELL_AFTER {
                self.rx_untold = 0;
                fence(Ordering::Release);
                self.bus.write(reg::RDT, last as u32);
            }
        }
        taken
    }

    /// The groups whose frames the card takes (K36): e1000's table.
    pub fn set_groups(&mut self, groups: &[[u8; 6]]) {
        let table = e1000::multicast_table(groups);
        for (word, bits) in table.iter().enumerate() {
            self.bus.write(reg::MTA + 4 * word, *bits);
        }
    }

    /// Takes back the frames the card has sent: DD looked for on each
    /// frame's last descriptor only (the only one with RS), where the
    /// driver's own `frame_end` says it is.
    pub fn take_sent(&mut self) {
        // Each step moves tx_clean past a frame's last descriptor, which
        // lies in [tx_clean, tx_tail) - the driver's own bookkeeping, not
        // the card's; bounded all the same.
        for _ in 0..TX_DESCRIPTORS {
            if self.tx_clean == self.tx_tail {
                break;
            }
            let end = usize::from(self.frame_end[self.tx_clean]);
            if !desc::tx_done(&self.dma.descriptor(layout::TX_RING + end * desc::SIZE)) {
                break;
            }
            let next = (end + 1) % TX_DESCRIPTORS;
            self.cleaned = self.cleaned.wrapping_add(((next + TX_DESCRIPTORS - self.tx_clean) % TX_DESCRIPTORS) as u64);
            self.tx_clean = next;
        }
    }

    /// Descriptors the driver may fill (one always left empty).
    fn free(&mut self) -> usize {
        self.take_sent();
        (self.tx_clean + TX_DESCRIPTORS - self.tx_tail - 1) % TX_DESCRIPTORS
    }

    /// True if the card has no room for another frame (with its
    /// context); the frames waiting told to it then.
    pub fn transmit_full(&mut self) -> bool {
        let full = self.free() < MOST_PER_FRAME;
        if full {
            self.kick();
        }
        full
    }

    /// Tells the card of the frames put in the ring since it was last
    /// told (TDT), if any.
    pub fn kick(&mut self) {
        if self.untold > 0 {
            self.untold = 0;
            self.bus.write(reg::TDT, self.tx_tail as u32);
        }
    }

    fn sent(&mut self) {
        self.untold += 1;
        if self.untold >= TELL_AFTER {
            self.kick();
        }
    }

    /// The frame's bytes into slot `n`'s buffer, filled up to WIRE_MIN;
    /// its data descriptor after them. The length on the wire.
    fn put(&mut self, n: usize, frame: &[u8], checksum: bool) {
        let buffer = layout::TX_BUFFERS + n * BUFFER;
        let length = frame.len().max(WIRE_MIN);
        self.dma.write_bytes(buffer, frame);
        for at in frame.len()..length {
            self.dma.write8(buffer + at, 0);
        }
        let physical = self.dma.physical(buffer);
        self.dma.write_bytes(layout::TX_RING + n * desc::SIZE, &desc::tx_data(physical, length, checksum));
    }

    /// Puts `frame` (without its CRC) on the wire. False if it is too
    /// big, or the card has no room.
    pub fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > BUFFER || self.transmit_full() {
            return false;
        }
        let n = self.tx_tail;
        self.put(n, frame, false);
        self.frame_end[n] = n as u16;
        // The descriptor and the frame in memory before the card is told.
        fence(Ordering::SeqCst);
        self.tx_tail = (n + 1) % TX_DESCRIPTORS;
        self.sent();
        true
    }

    /// As `send`, the card finishing its TCP or UDP sum (K58: the header
    /// at `start`, the sum `offset` into it, the pseudo-header's sum in
    /// place): a context, then the data. None when the card cannot say
    /// it for this frame (`desc::tx_context`), or the frame is shorter
    /// than WIRE_MIN (its padding must not count: e1000's K58 rule) -
    /// the caller then finishes the sum and calls `send`.
    pub fn send_checksummed(&mut self, frame: &[u8], start: usize, offset: usize) -> Option<bool> {
        if frame.len() < WIRE_MIN || frame.len() > BUFFER {
            return None;
        }
        let context = desc::tx_context(frame, start, offset)?;
        if self.transmit_full() {
            return Some(false);
        }
        let first = self.tx_tail;
        let data = (first + 1) % TX_DESCRIPTORS;
        self.dma.write_bytes(layout::TX_RING + first * desc::SIZE, &context);
        self.put(data, frame, true);
        self.frame_end[first] = data as u16;
        fence(Ordering::SeqCst);
        self.tx_tail = (data + 1) % TX_DESCRIPTORS;
        self.sent();
        Some(true)
    }

    /// Whether the card has stopped sending (asked while the ring has
    /// been full a while - nic_service's GONE_WRONG_AFTER): full, the
    /// link up, and no frame given back as sent (DD) since it was last
    /// asked - counted, not the ring's index, which comes round to the
    /// same value on a card sending flat out. Not TDH: a card whose head moves while it never writes DD
    /// back has stopped sending all the same (the design review). A
    /// link that is down holds frames honestly: never called stopped.
    pub fn stalled(&mut self) -> bool {
        if self.free() >= MOST_PER_FRAME || !self.link().up {
            self.stuck_clean = None;
            return false;
        }
        let same = self.stuck_clean == Some(self.cleaned);
        self.stuck_clean = Some(self.cleaned);
        same
    }

    /// The card made quiet before it sleeps or its driver ends: no
    /// interrupt, receiving and sending off, its queues off, the firmware
    /// told no driver has it (DRV_LOAD clear). A new driver resets it.
    pub fn quiesce(&mut self) {
        let bus = &mut self.bus;
        bus.write(reg::IMC, u32::MAX);
        bus.write(reg::EIMC, u32::MAX);
        let receive = bus.read(reg::RCTL) & !reg::RCTL_EN;
        bus.write(reg::RCTL, receive);
        bus.write(reg::RXDCTL, 0);
        let send = bus.read(reg::TCTL) & !reg::TCTL_EN;
        bus.write(reg::TCTL, send);
        bus.write(reg::TXDCTL, 0);
        let extended = bus.read(reg::CTRL_EXT) & !reg::CTRL_EXT_DRV_LOAD;
        bus.write(reg::CTRL_EXT, extended);
        self.msix_mask = 0;
        // Read back: the writes reach the card before its state changes.
        let _ = bus.read(reg::STATUS);
    }
}
