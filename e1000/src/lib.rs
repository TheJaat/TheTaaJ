//! Intel's gigabit Ethernet cards, the e1000 family: how one sends and
//! receives frames.
//!
//! The 82540EM (2002) is the card QEMU and VirtualBox give a guest by
//! default (`-device e1000`). Most drivers' first network card is this
//! one, and later Intel cards - the 82574L (`-device e1000e`), and many
//! a PC's onboard Ethernet - keep its registers and its descriptors as
//! their "legacy" mode. One driver for all of them is this crate.
//!
//! How it works:
//!
//!   - Registers in memory (BAR 0, 128 KiB): control and status, the
//!     interrupt cause and mask, and two descriptor rings' places.
//!   - A **descriptor ring** in memory for each direction: an array of
//!     16-byte descriptors, each naming one buffer, and two indices in
//!     registers - the card's *head* and the driver's *tail*.
//!       - Receive: the descriptors from head up to (not including)
//!         tail are the card's, empty buffers it may fill. It fills the
//!         one at head, writes the frame's length and "done" (DD) into
//!         the descriptor, and moves head on. The driver takes done
//!         descriptors in order and gives each back by moving tail.
//!       - Transmit: the driver writes a descriptor for each frame at
//!         tail and moves tail on; the card sends from head to tail,
//!         marks each done, moves head on.
//!
//!     Both are rings: after the last descriptor comes the first. One
//!     descriptor is always left empty - head == tail must mean "none
//!     are the card's", never "all are".
//!   - The card checks every frame's destination against its own
//!     address (RAL/RAH, loaded from its EEPROM at reset), so it does not
//!     hand over frames for others - unlike a virtio card, which hands
//!     over everything on the wire.
//!   - The interrupt cause register (ICR) says why the card interrupted,
//!     and reading it clears it. The mask (IMS to set bits, IMC to clear
//!     them) says which causes interrupt at all.
//!
//! This crate is everything that is not a system call: the registers,
//! the descriptors, and `Card` - resetting a card, setting it up,
//! sending and receiving - written against `Bus`, so all of it is tested
//! on the host against a simulated card (`tests.rs`). The program that
//! drives a real one is `user/src/bin/e1000.rs`.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

#[cfg(test)]
mod tests;

/// The I219's start (K5): the PCH families' semaphore and NVM.
pub mod pch;

/// Intel's PCI vendor number.
pub const VENDOR: u16 = 0x8086;

/// The cards driven here: (PCI device number, model). These are the
/// ones QEMU has, so the ones tested; other 8254x cards are the same
/// to their legacy registers, and can be added once one has been seen.
pub const MODELS: [(u16, &str); 4] = [(0x100E, "82540EM"), (0x100F, "82545EM"), (0x1004, "82543GC"), (0x10D3, "82574L")];

/// The model of a card with these PCI numbers, if it is one of `MODELS`.
pub fn model(vendor: u16, device: u16) -> Option<&'static str> {
    MODELS.iter().find(|&&(id, _)| vendor == VENDOR && id == device).map(|&(_, name)| name)
}

/// The registers: offsets into BAR 0.
pub mod reg {
    /// Device control: reset, link.
    pub const CTRL: usize = 0x0000;
    /// Device status: link up, speed.
    pub const STATUS: usize = 0x0008;
    /// Interrupt cause (read clears it), mask set, mask clear.
    pub const ICR: usize = 0x00C0;
    pub const IMS: usize = 0x00D0;
    pub const IMC: usize = 0x00D8;
    /// Interrupt throttling (K246): the shortest time between two
    /// interrupts, in 256 ns units; 0 for none.
    pub const ITR: usize = 0x00C4;
    /// Receive control.
    pub const RCTL: usize = 0x0100;
    /// Transmit control, and the gaps between frames.
    pub const TCTL: usize = 0x0400;
    pub const TIPG: usize = 0x0410;
    /// The receive ring: its address (low, high), length in bytes, head,
    /// tail.
    pub const RDBAL: usize = 0x2800;
    pub const RDBAH: usize = 0x2804;
    pub const RDLEN: usize = 0x2808;
    pub const RDH: usize = 0x2810;
    pub const RDT: usize = 0x2818;
    /// The transmit ring, the same way.
    pub const TDBAL: usize = 0x3800;
    pub const TDBAH: usize = 0x3804;
    pub const TDLEN: usize = 0x3808;
    pub const TDH: usize = 0x3810;
    pub const TDT: usize = 0x3818;
    /// The multicast table: 128 words, a bit per hash of an address.
    pub const MTA: usize = 0x5200;
    pub const MTA_WORDS: usize = 128;
    /// The card's own address: the low four bytes, then the high two
    /// and "address valid" (bit 31).
    /// Receive checksums (K58): the card checks IP and TCP/UDP sums.
    pub const RXCSUM: usize = 0x5000;
    pub const RXCSUM_IPOFLD: u32 = 1 << 8;
    pub const RXCSUM_TUOFLD: u32 = 1 << 9;
    pub const RAL0: usize = 0x5400;
    pub const RAH0: usize = 0x5404;
    pub const RAH_VALID: u32 = 1 << 31;

    /// CTRL: auto speed detection, set link up, reset (clears itself),
    /// and three the driver must leave clear: link reset, "invert loss
    /// of signal", VLAN mode, PHY reset.
    pub const CTRL_ASDE: u32 = 1 << 5;
    pub const CTRL_SLU: u32 = 1 << 6;
    pub const CTRL_RST: u32 = 1 << 26;
    pub const CTRL_LRST: u32 = 1 << 3;
    pub const CTRL_ILOS: u32 = 1 << 7;
    pub const CTRL_VME: u32 = 1 << 30;
    pub const CTRL_PHY_RST: u32 = 1 << 31;
    /// STATUS: link up.
    pub const STATUS_LU: u32 = 1 << 1;

    /// RCTL: receiver on, take broadcasts, strip the CRC. The buffer
    /// size bits (17:16) are left 0: 2048 bytes. Promiscuous modes off -
    /// only frames for this card's address, and broadcasts.
    pub const RCTL_EN: u32 = 1 << 1;
    pub const RCTL_BAM: u32 = 1 << 15;
    pub const RCTL_SECRC: u32 = 1 << 26;

    /// TCTL: transmitter on, pad short frames; the collision threshold
    /// (bits 11:4) and distance (21:12) the manual gives for full duplex.
    pub const TCTL_EN: u32 = 1 << 1;
    pub const TCTL_PSP: u32 = 1 << 3;
    pub const TCTL_CT: u32 = 0x0F << 4;
    pub const TCTL_COLD: u32 = 0x40 << 12;
    /// TIPG: the manual's gaps for copper (IPGT 10, IPGR1 8, IPGR2 6).
    pub const TIPG_COPPER: u32 = 10 | 8 << 10 | 6 << 20;

    /// Interrupt causes: a frame sent (descriptor written back), the
    /// link changed, receive descriptors running low, receive overrun
    /// (a frame lost: no descriptor), a frame received.
    pub const INT_TXDW: u32 = 1 << 0;
    pub const INT_LSC: u32 = 1 << 2;
    pub const INT_RXDMT0: u32 = 1 << 4;
    pub const INT_RXO: u32 = 1 << 6;
    pub const INT_RXT0: u32 = 1 << 7;
    /// The ones the driver wants to hear about.
    pub const INTERRUPTS: u32 = INT_TXDW | INT_LSC | INT_RXDMT0 | INT_RXO | INT_RXT0;

    /// The 82574L's MSI-X (K79), as Linux v6.12's e1000e sets it up
    /// (netdev.c, `e1000_configure_msix`, `e1000_irq_enable`,
    /// `e1000_msix_other`; 82571.h, regs.h, defines.h).
    pub mod msix {
        /// Extended control: clear the pending-bit array on its own
        /// (PBA_CLR), mask the causes a message auto-clears (EIAME); and
        /// not IAME, the older auto-mask on an ICR read.
        pub const CTRL_EXT: usize = 0x0018;
        pub const CTRL_EXT_PBA_CLR: u32 = 0x8000_0000;
        pub const CTRL_EXT_EIAME: u32 = 0x0100_0000;
        pub const CTRL_EXT_IAME: u32 = 0x0800_0000;
        /// Which causes are cleared by their own message.
        pub const EIAC: usize = 0x00DC;
        pub const EIAC_MASK: u32 = 0x01F0_0000;
        /// Which vector each cause sends: receive queue 0 (bits 0-3),
        /// transmit queue 0 (8-11), other causes (16-19) - each a vector
        /// and a valid bit; bit 31, a transmit interrupt on every
        /// write-back.
        pub const IVAR: usize = 0x00E4;
        pub const IVAR_VALID: u32 = 0x8;
        pub const IVAR_TX_EVERY_WRITEBACK: u32 = 1 << 31;
        /// Receive filter control: ACK_DIS, Linux's workaround for the
        /// 82574's spurious interrupts in MSI-X mode.
        pub const RFCTL: usize = 0x5008;
        pub const RFCTL_ACK_DIS: u32 = 0x0000_1000;
        /// The causes, in ICR and IMS.
        pub const RXQ0: u32 = 0x0010_0000;
        pub const TXQ0: u32 = 0x0040_0000;
        pub const OTHER: u32 = 0x0100_0000;
        /// Linux's IMS_OTHER_MASK: link change, receiver overrun, MDIO
        /// done, small packet, ACK frame, manageability.
        pub const OTHER_CAUSES: u32 = 0x0000_0004 | 0x0000_0040 | 0x0000_0200 | 0x0001_0000 | 0x0002_0000 | 0x0004_0000;
        /// The 82574L has five MSI-X entries.
        pub const ENTRIES: u8 = 5;
        /// Each MSI-X vector's own throttling (K246), as ITR: the
        /// 82574's EITR registers, one per entry.
        pub const fn eitr(entry: u8) -> usize {
            0x00E8 + 4 * entry as usize
        }

        /// IVAR for receive, transmit and other causes on these vectors
        /// (each below ENTRIES).
        pub const fn ivar(receive: u8, transmit: u8, other: u8) -> u32 {
            (IVAR_VALID | receive as u32) | (IVAR_VALID | transmit as u32) << 8 | (IVAR_VALID | other as u32) << 16 | IVAR_TX_EVERY_WRITEBACK
        }
    }
}

/// A descriptor's fields: offsets inside its 16 bytes, and bits.
pub mod desc {
    pub const SIZE: usize = 16;
    /// Both kinds: the buffer's physical address (8 bytes), its length
    /// (2: the frame's, written by the card on receive, by the driver
    /// on transmit).
    pub const ADDRESS: usize = 0;
    pub const LENGTH: usize = 8;
    /// Receive: status, errors.
    pub const RX_STATUS: usize = 12;
    pub const RX_ERRORS: usize = 13;
    /// Transmit: the command, and the status the card writes back.
    pub const TX_COMMAND: usize = 11;
    pub const TX_STATUS: usize = 12;

    /// Status: done (the card has finished with it), end of packet (the
    /// last buffer of a frame).
    pub const DD: u8 = 1 << 0;
    pub const EOP: u8 = 1 << 1;
    /// Transmit command: end of packet, insert the CRC, report status
    /// (write DD back when sent).
    pub const CMD_EOP: u8 = 1 << 0;
    pub const CMD_IFCS: u8 = 1 << 1;
    pub const CMD_RS: u8 = 1 << 3;

    /// Receive status (K58): the card did not check (ignore what
    /// follows), checked the TCP or UDP sum, checked the IP sum...
    pub const RX_IXSM: u8 = 1 << 2;
    pub const RX_TCPCS: u8 = 1 << 5;
    pub const RX_IPCS: u8 = 1 << 6;
    /// ...and the errors it found: a wrong TCP or UDP sum, a wrong IP sum.
    pub const RX_TCPE: u8 = 1 << 5;
    pub const RX_IPE: u8 = 1 << 6;

    /// Transmit, the extended kinds (K58): a context descriptor says
    /// what the card is to do with the frames after it; a data
    /// descriptor carries a frame's bytes, and says to do it.
    /// Command bits both kinds share: extended, and (data) segment.
    pub const CMD_DEXT: u8 = 1 << 5;
    pub const CMD_TSE: u8 = 1 << 2;
    /// The kind, in byte 10's upper half: 0 context, 1 data.
    pub const DTYP_DATA: u8 = 1 << 4;
    /// A data descriptor's options (byte 13): insert the IP sum, insert
    /// the TCP or UDP sum.
    pub const POPTS_IXSM: u8 = 1 << 0;
    pub const POPTS_TXSM: u8 = 1 << 1;
    /// A context's command (byte 11): TCP (else UDP), IPv4.
    pub const TUCMD_TCP: u8 = 1 << 0;
    pub const TUCMD_IP: u8 = 1 << 1;
}

/// The rings' sizes. A ring's length in bytes must be a multiple of 128:
/// eight descriptors. 256 each, as Linux's e1000 and e1000e (net-fast-1):
/// a window of TCP in (64 KiB, 45 frames) fits the receive ring, and
/// the transmit ring holds 25 segments to cut up (MOST_PER_FRAME). With
/// 32 and 16 a window overran the receive ring, and the transmit ring
/// held one segment to cut up. Each ring is then one page.
pub const RX_DESCRIPTORS: usize = 256;
pub const TX_DESCRIPTORS: usize = 256;
/// With `batch_sends`, the card is told of new frames at least every
/// this many (net-fast-1, as virtio's KICK_AFTER).
pub const TELL_AFTER: usize = 32;
/// With `give_back_in_batches`, the card is told of receive buffers
/// given back once this many are (net-fast-1): Linux's e1000 and e1000e
/// write RDT every 16 (E1000_RX_BUFFER_WRITE). The card is never short
/// of more than this many of its RX_DESCRIPTORS.
pub const RX_TELL_AFTER: usize = 16;

/// What the card is to do with a frame besides send it (K58): finish
/// its TCP or UDP checksum - `checksum_start` bytes into the frame, the
/// sum `checksum_offset` from there, its pseudo-header's sum already in
/// place - and, if `segment` is not 0, cut the TCP segment into frames
/// of that much data each (TSO).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offload {
    pub checksum_start: usize,
    pub checksum_offset: usize,
    pub segment: usize,
}

/// The longest frame the card is given to cut up: 16 KiB of TCP data
/// and the headers before it (abi::nic::SEGMENTED_MAX).
pub const SEGMENTED_MAX: usize = 16 * 1024 + 1514 - 1460;
/// The most descriptors one frame takes: a context, and its bytes in
/// buffers of BUFFER.
pub const MOST_PER_FRAME: usize = 1 + SEGMENTED_MAX.div_ceil(BUFFER);
/// One buffer per descriptor, of 2048 bytes: a whole frame (1518 at
/// most, without the CRC the card strips) fits one.
pub const BUFFER: usize = 2048;
/// The shortest frame on the wire, without its CRC; a shorter one is
/// filled up with zeroes.
pub const WIRE_MIN: usize = 60;

/// Where everything lives in the driver's DMA memory.
pub mod layout {
    use super::{BUFFER, RX_DESCRIPTORS, TX_DESCRIPTORS};
    pub const PAGE: usize = 4096;
    pub const RX_RING: usize = 0x0000;
    pub const TX_RING: usize = 0x1000;
    pub const RX_BUFFERS: usize = 0x2000;
    pub const TX_BUFFERS: usize = RX_BUFFERS + RX_DESCRIPTORS * BUFFER;
    /// How much DMA memory the driver needs.
    pub const NEEDED: usize = TX_BUFFERS + TX_DESCRIPTORS * BUFFER;
}

const _: () = assert!(RX_DESCRIPTORS * desc::SIZE <= layout::TX_RING && TX_DESCRIPTORS * desc::SIZE <= layout::PAGE);
const _: () = assert!((RX_DESCRIPTORS * desc::SIZE).is_multiple_of(128) && (TX_DESCRIPTORS * desc::SIZE).is_multiple_of(128));

/// The card as the driver reaches it: its registers, and a way to wait.
pub trait Bus {
    fn read(&mut self, register: usize) -> u32;
    fn write(&mut self, register: usize, value: u32);
    /// Waits a little (a tick, or less).
    fn pause(&mut self);
    /// The time, in ticks (100 a second).
    fn ticks(&mut self) -> u64;
}

/// How long a reset may take: 1 s (the manual says microseconds).
pub const RESET_WAIT: u64 = 100;

/// Memory both the driver and the card use: where it is mapped here, and
/// where it is for the card.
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

    /// Volatile, every access: the card reads and writes this memory
    /// behind the compiler's back.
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

    fn read16(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.read8(offset), self.read8(offset + 1)])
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

/// ITR's value for at most `per_second` interrupts a second: the
/// interval in 256 ns units (Linux's `1000000000 / (itr * 256)`), from 1
/// to the register's 16 bits; 0 for no limit.
pub fn throttle_interval(per_second: u32) -> u32 {
    if per_second == 0 {
        return 0;
    }
    (1_000_000_000 / (u64::from(per_second) * 256)).clamp(1, 0xFFFF) as u32
}

/// Linux's e1000e starting rate (InterruptThrottleRate's dynamic modes
/// begin at it): 20000 interrupts a second at most.
pub const THROTTLE_DEFAULT: u32 = 20_000;

/// `e1000.itr=` from an `options` message's words (K246): interrupts a
/// second at most, `off` or 0 for no limit; None when not said, the last
/// word counting; Err with a word not understood. More than 1/256 ns
/// allows is the same as no limit, and taken as 0.
pub fn throttle_option(words: &str) -> Result<Option<u32>, &str> {
    let mut chosen = Ok(None);
    for value in words.split(' ').filter_map(|word| word.strip_prefix("e1000.itr=")) {
        chosen = match value {
            "off" => Ok(Some(0)),
            _ => match value.parse::<u32>() {
                Ok(rate) if u64::from(rate) * 256 > 1_000_000_000 => Ok(Some(0)),
                Ok(rate) => Ok(Some(rate)),
                Err(_) => Err(value),
            },
        };
    }
    chosen
}

/// The multicast table (MTA) that takes `groups` (K36): a bit each, at
/// the place 12 bits of the address name - bits 36 to 47, the table's
/// usual offset (RCTL.MO 0). Two groups may share a bit, and so others'
/// frames may come too: the driver keeps those back. igb's cards (igb-1)
/// keep this table, its offset and its hash: they use it too.
pub fn multicast_table(groups: &[[u8; 6]]) -> [u32; reg::MTA_WORDS] {
    let mut table = [0u32; reg::MTA_WORDS];
    for group in groups {
        let hash = (usize::from(group[5]) << 4 | usize::from(group[4]) >> 4) & 0xFFF;
        table[hash >> 5] |= 1 << (hash & 31);
    }
    table
}

/// An Ethernet card of the e1000 family, set up and running.
pub struct Card<B: Bus> {
    bus: B,
    dma: Dma,
    /// The next receive descriptor the card will fill.
    rx_next: usize,
    /// Throwing away the rest of a frame that did not fit one buffer.
    rx_discarding: bool,
    /// The next transmit descriptor to fill, and the oldest the card
    /// has not finished with.
    tx_tail: usize,
    tx_clean: usize,
    /// Frames may be given to cut up (K58): room for the longest is
    /// kept before the ring is called full.
    segmenting: bool,
    /// Frames put in the transmit ring and not yet told to the card
    /// (TDT not written), with `batch_sends`; and whether it was asked.
    untold: usize,
    batching: bool,
    /// Receive buffers given back that the card has not been told of
    /// (net-fast-1), and whether it is told only every RX_TELL_AFTER.
    rx_untold: usize,
    rx_batching: bool,
    /// MSI-X mode (K79): the mask enabled, given again after each
    /// interrupt (`interrupt_seen`); 0 otherwise.
    msix_mask: u32,
    pub address: [u8; 6],
}

impl<B: Bus> Card<B> {
    /// Takes the card over:
    ///
    ///   1. reset it - whatever the firmware, or a driver before this
    ///      one, left in it (rings, interrupts) is forgotten - and mask
    ///      every interrupt;
    ///   2. read its address, which the reset loaded from the EEPROM;
    ///   3. link up; no multicast;
    ///   4. the receive ring, every descriptor with an empty buffer, all
    ///      but one of them the card's; then the receiver on;
    ///   5. the transmit ring, empty; then the transmitter on.
    pub fn start(bus: B, dma: Dma) -> Result<Card<B>, &'static str> {
        if dma.size < layout::NEEDED || !dma.physical.is_multiple_of(layout::PAGE as u64) {
            return Err("too little DMA memory, or not page-aligned");
        }
        let mut card = Card { bus, dma, rx_next: 0, rx_discarding: false, tx_tail: 0, tx_clean: 0, segmenting: false, untold: 0, batching: false, rx_untold: 0, rx_batching: false, msix_mask: 0, address: [0; 6] };
        card.address = card.set_up()?;
        Ok(card)
    }

    /// Sets the card up again after D3hot (K83, big-pm-1: runtime power
    /// management), with the same memory: out of D3hot it was reset, so
    /// everything `start` did is done again - its rings start empty, and
    /// what it held when it was quieted is gone (the driver lets it sleep
    /// only with nothing left to send: `idle`). Its interrupts stay off
    /// and its groups empty until the driver gives them again, as after
    /// `start`; frames may still be cut up if they could. An address that
    /// is not the one it had: refused (another card, or a broken one).
    pub fn wake(&mut self) -> Result<(), &'static str> {
        (self.rx_next, self.rx_discarding, self.tx_tail, self.tx_clean, self.untold, self.rx_untold, self.msix_mask) = (0, false, 0, 0, 0, 0, 0);
        match self.set_up()? {
            address if address == self.address => Ok(()),
            _ => Err("the card woke with another Ethernet address"),
        }
    }

    /// Whether the card holds nothing of the driver's to send: what it
    /// was given has all gone out. (It may then be quieted and put to
    /// sleep without losing a frame a client sent.)
    pub fn idle(&mut self) -> bool {
        self.take_sent();
        self.tx_clean == self.tx_tail
    }

    /// `start`'s and `wake`'s work: the reset, the address, the rings.
    fn set_up(&mut self) -> Result<[u8; 6], &'static str> {
        let card = self;
        let bus = &mut card.bus;

        let control = bus.read(reg::CTRL);
        bus.write(reg::CTRL, control | reg::CTRL_RST);
        let deadline = bus.ticks() + RESET_WAIT;
        while bus.read(reg::CTRL) & reg::CTRL_RST != 0 {
            if bus.ticks() >= deadline {
                return Err("the card did not come out of its reset");
            }
            bus.pause();
        }
        bus.write(reg::IMC, u32::MAX);
        let _ = bus.read(reg::ICR);

        let (low, high) = (bus.read(reg::RAL0), bus.read(reg::RAH0));
        if high & reg::RAH_VALID == 0 || (low == 0 && high & 0xFFFF == 0) {
            return Err("the card has no Ethernet address (its EEPROM gave none)");
        }
        let low = low.to_le_bytes();
        let high = high.to_le_bytes();
        let address = [low[0], low[1], low[2], low[3], high[0], high[1]];

        let control = bus.read(reg::CTRL);
        let clear = reg::CTRL_LRST | reg::CTRL_ILOS | reg::CTRL_VME | reg::CTRL_PHY_RST;
        bus.write(reg::CTRL, (control & !clear) | reg::CTRL_SLU | reg::CTRL_ASDE);
        for word in 0..reg::MTA_WORDS {
            bus.write(reg::MTA + 4 * word, 0);
        }

        // Receive: every descriptor names its buffer, status clear.
        for n in 0..RX_DESCRIPTORS {
            let at = layout::RX_RING + n * desc::SIZE;
            let buffer = card.dma.physical(layout::RX_BUFFERS + n * BUFFER);
            card.dma.write_bytes(at, &buffer.to_le_bytes());
            card.dma.write_bytes(at + 8, &[0; 8]);
        }
        // Transmit: empty, but "done" - free.
        for n in 0..TX_DESCRIPTORS {
            card.dma.write_bytes(layout::TX_RING + n * desc::SIZE, &[0; 16]);
        }
        fence(Ordering::SeqCst);
        let bus = &mut card.bus;
        let rx = card.dma.physical(layout::RX_RING);
        bus.write(reg::RDBAL, rx as u32);
        bus.write(reg::RDBAH, (rx >> 32) as u32);
        bus.write(reg::RDLEN, (RX_DESCRIPTORS * desc::SIZE) as u32);
        bus.write(reg::RDH, 0);
        // All but one: the one before head stays the driver's.
        bus.write(reg::RDT, (RX_DESCRIPTORS - 1) as u32);
        // The card checks the sums of what arrives (K58).
        bus.write(reg::RXCSUM, reg::RXCSUM_IPOFLD | reg::RXCSUM_TUOFLD);
        bus.write(reg::RCTL, reg::RCTL_EN | reg::RCTL_BAM | reg::RCTL_SECRC);

        let tx = card.dma.physical(layout::TX_RING);
        bus.write(reg::TDBAL, tx as u32);
        bus.write(reg::TDBAH, (tx >> 32) as u32);
        bus.write(reg::TDLEN, (TX_DESCRIPTORS * desc::SIZE) as u32);
        bus.write(reg::TDH, 0);
        bus.write(reg::TDT, 0);
        bus.write(reg::TIPG, reg::TIPG_COPPER);
        bus.write(reg::TCTL, reg::TCTL_EN | reg::TCTL_PSP | reg::TCTL_CT | reg::TCTL_COLD);
        Ok(address)
    }

    /// Lets the card interrupt, for the causes the driver handles.
    pub fn enable_interrupts(&mut self) {
        self.bus.write(reg::IMS, reg::INTERRUPTS);
    }

    /// The 82574L only (K79): its causes routed to MSI-X vectors -
    /// receive, transmit, and the rest (the link) - as Linux does it,
    /// then let interrupt. Vectors may be shared (one for all, when the
    /// kernel gave fewer lines); each must be below `msix::ENTRIES`.
    pub fn enable_msix(&mut self, receive: u8, transmit: u8, other: u8) {
        assert!(receive.max(transmit).max(other) < reg::msix::ENTRIES, "an MSI-X vector the 82574L does not have");
        let bus = &mut self.bus;
        let filter = bus.read(reg::msix::RFCTL);
        bus.write(reg::msix::RFCTL, filter | reg::msix::RFCTL_ACK_DIS);
        bus.write(reg::msix::IVAR, reg::msix::ivar(receive, transmit, other));
        let control = bus.read(reg::msix::CTRL_EXT) & !reg::msix::CTRL_EXT_IAME;
        bus.write(reg::msix::CTRL_EXT, control | reg::msix::CTRL_EXT_PBA_CLR | reg::msix::CTRL_EXT_EIAME);
        let queues = reg::msix::RXQ0 | reg::msix::TXQ0;
        bus.write(reg::msix::EIAC, queues & reg::msix::EIAC_MASK);
        self.msix_mask = queues | reg::msix::OTHER | reg::msix::OTHER_CAUSES;
        self.bus.write(reg::IMS, self.msix_mask);
    }

    /// After an interrupt: why it came - and reading it is what tells
    /// the card it was seen. In MSI-X mode a message masks its causes
    /// (EIAME), so they are let interrupt again, as Linux's handlers
    /// do: the driver looks at both rings after any of them.
    pub fn interrupt_seen(&mut self) -> u32 {
        let why = self.bus.read(reg::ICR);
        if self.msix_mask != 0 {
            self.bus.write(reg::IMS, self.msix_mask);
        }
        why
    }

    /// After an MSI-X message on a vector that carries only the queues'
    /// causes (RXQ0, TXQ0; not the shared or the "other" one): those
    /// causes cleared themselves as it was sent (EIAC), so ICR is not
    /// read - one exit to the hypervisor fewer per interrupt, as Linux's
    /// e1000e handlers for those vectors (net-fast-1) - and its causes,
    /// masked by the message (EIAME), are let again.
    pub fn queue_interrupt_seen(&mut self) {
        if self.msix_mask == 0 {
            let _ = self.interrupt_seen();
            return;
        }
        self.bus.write(reg::IMS, self.msix_mask);
    }

    /// Interrupt moderation (K246, big-pm-1): at most `per_second`
    /// interrupts a second (0: no limit), as Linux's
    /// InterruptThrottleRate - frames that arrive meanwhile wait for the
    /// next one, so a busy card wakes the CPUs fewer times. In MSI-X mode
    /// each vector's EITR as well. Given again after `wake` and after
    /// `enable_msix`, which a reset clears. The interval written.
    pub fn moderate(&mut self, per_second: u32) -> u32 {
        let interval = throttle_interval(per_second);
        self.bus.write(reg::ITR, interval);
        if self.msix_mask != 0 {
            for entry in 0..reg::msix::ENTRIES {
                self.bus.write(reg::msix::eitr(entry), interval);
            }
        }
        interval
    }

    pub fn link_up(&mut self) -> bool {
        self.bus.read(reg::STATUS) & reg::STATUS_LU != 0
    }

    /// The card made quiet before it is put in D3hot (K83, m7-power-1):
    /// no interrupt, receiving and sending off - as Linux's e1000_down
    /// does before a suspend - so that it does nothing between now and
    /// the state change, nor raises a line nobody takes. What it held in
    /// its rings is the old driver's; a new one resets the card first.
    pub fn quiesce(&mut self) {
        self.bus.write(reg::IMC, u32::MAX);
        let receive = self.bus.read(reg::RCTL) & !reg::RCTL_EN;
        self.bus.write(reg::RCTL, receive);
        let send = self.bus.read(reg::TCTL) & !reg::TCTL_EN;
        self.bus.write(reg::TCTL, send);
        self.msix_mask = 0;
        // Read back: the writes reach the card before its state changes.
        let _ = self.bus.read(reg::STATUS);
    }

    /// Every frame the card has received since the last look, in order,
    /// to `pass`: the frame, or None for one that arrived damaged (the
    /// card found an error in it, other than a wrong checksum) or did not
    /// fit a buffer; and whether the card checked its IP and TCP or UDP
    /// sums and found them right (K58). Each buffer
    /// is given back to the card after `pass` has seen it. Returns how
    /// many descriptors were taken: at most a ring's worth, so that a
    /// card that keeps filling them (or one that misbehaves) cannot keep
    /// the driver here for ever - the rest are taken on the next call.
    pub fn receive(&mut self, mut pass: impl FnMut(Option<&[u8]>, bool)) -> usize {
        let mut taken = 0;
        // The last descriptor given back: the card told once, at the end
        // (net-fast-1; a register write is an exit to the hypervisor, and
        // Linux's e1000 too writes RDT once for many) - with
        // `give_back_in_batches`, only once RX_TELL_AFTER are untold.
        let mut given = None;
        while taken < RX_DESCRIPTORS {
            let at = layout::RX_RING + self.rx_next * desc::SIZE;
            let status = self.dma.read8(at + desc::RX_STATUS);
            if status & desc::DD == 0 {
                break;
            }
            // The rest of the descriptor, and the buffer, are read only
            // after DD was seen.
            fence(Ordering::Acquire);
            let length = usize::from(self.dma.read16(at + desc::LENGTH)).min(BUFFER);
            let errors = self.dma.read8(at + desc::RX_ERRORS);
            let whole = status & desc::EOP != 0;
            // Checked: the card looked at both sums (it did not say to
            // ignore it), and found no error in either. A sum it found
            // wrong is not a reason to drop the frame: it goes on
            // unchecked, and is checked again in software - QEMU's
            // 82574L calls some right ones wrong (K58: losing them took
            // TCP in from 26 MB/s to 4).
            let sums_wrong = errors & (desc::RX_TCPE | desc::RX_IPE) != 0;
            let checked = !sums_wrong && status & desc::RX_IXSM == 0 && status & (desc::RX_TCPCS | desc::RX_IPCS) == desc::RX_TCPCS | desc::RX_IPCS;
            let errors = errors & !(desc::RX_TCPE | desc::RX_IPE);
            if whole && !self.rx_discarding && errors == 0 {
                pass(Some(self.dma.slice(layout::RX_BUFFERS + self.rx_next * BUFFER, length)), checked);
            } else if whole {
                // The last piece of a frame too big for a buffer, or a
                // damaged one: one frame lost.
                pass(None, false);
            }
            // Not the end of a frame: its other pieces follow.
            self.rx_discarding = !whole;

            // Given back: status cleared, then it is the card's again.
            self.dma.write8(at + desc::RX_STATUS, 0);
            given = Some(self.rx_next);
            self.rx_next = (self.rx_next + 1) % RX_DESCRIPTORS;
            taken += 1;
        }
        self.rx_untold += taken;
        if let Some(last) = given {
            if !self.rx_batching || self.rx_untold >= RX_TELL_AFTER {
                self.rx_untold = 0;
                // Every status cleared before the card may take them again.
                fence(Ordering::Release);
                self.bus.write(reg::RDT, last as u32);
            }
        }
        taken
    }

    /// From now on the card is told of receive buffers given back once
    /// RX_TELL_AFTER of them are, not after each look (net-fast-1, as
    /// Linux's e1000e): one register write fewer for most replies.
    pub fn give_back_in_batches(&mut self) {
        self.rx_batching = true;
    }

    /// The groups whose frames the card takes from now on (K36), as well
    /// as its own and everyone's: a bit each in its multicast table, at
    /// the place 12 bits of the address name (bits 36 to 47, the table's
    /// usual offset). Two groups may share a bit, and so others' frames
    /// may come too: the driver keeps those back.
    pub fn set_groups(&mut self, groups: &[[u8; 6]]) {
        let table = multicast_table(groups);
        for (word, bits) in table.iter().enumerate() {
            self.bus.write(reg::MTA + 4 * word, *bits);
        }
    }

    /// Takes back the transmit descriptors the card has finished with.
    pub fn take_sent(&mut self) {
        while self.tx_clean != self.tx_tail {
            let at = layout::TX_RING + self.tx_clean * desc::SIZE;
            if self.dma.read8(at + desc::TX_STATUS) & desc::DD == 0 {
                break;
            }
            self.tx_clean = (self.tx_clean + 1) % TX_DESCRIPTORS;
        }
    }

    /// True if the card has no room for another frame: every transmit
    /// descriptor is its own - or, with segments to cut up (K58), fewer
    /// are free than the longest frame takes.
    pub fn transmit_full(&mut self) -> bool {
        let full = self.free() < if self.segmenting { MOST_PER_FRAME } else { 1 };
        if full {
            // Everything in the ring told to the card, so that it sends
            // it while the driver waits for room.
            self.kick();
        }
        full
    }

    /// From now on the card is told of new frames once a batch - by
    /// `kick`, by `transmit_full`, or every TELL_AFTER frames - not
    /// after each (net-fast-1). A driver that asks must call `kick`
    /// after each batch.
    pub fn batch_sends(&mut self) {
        self.batching = true;
    }

    /// Tells the card of the frames put in the transmit ring since it was
    /// last told: TDT written, if there are any.
    pub fn kick(&mut self) {
        if self.untold > 0 {
            self.untold = 0;
            self.bus.write(reg::TDT, self.tx_tail as u32);
        }
    }

    /// A frame's descriptors are in the ring (and in memory, fenced):
    /// the card told now, or later if sends are batched.
    fn sent(&mut self) {
        self.untold += 1;
        if !self.batching || self.untold >= TELL_AFTER {
            self.kick();
        }
    }

    /// Transmit descriptors the driver may fill (one is always left
    /// empty: a full ring would look like an empty one).
    fn free(&mut self) -> usize {
        self.take_sent();
        (self.tx_clean + TX_DESCRIPTORS - self.tx_tail - 1) % TX_DESCRIPTORS
    }

    /// From now on, frames may be given to cut up (K58).
    pub fn allow_segments(&mut self) {
        self.segmenting = true;
    }

    /// Puts `frame` (without its CRC: the card adds it) on the wire.
    /// False if it is too big, or the card has no room.
    pub fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > BUFFER || self.transmit_full() {
            return false;
        }
        let n = self.tx_tail;
        let buffer = layout::TX_BUFFERS + n * BUFFER;
        let length = frame.len().max(WIRE_MIN);
        self.dma.write_bytes(buffer, frame);
        for at in frame.len()..length {
            self.dma.write8(buffer + at, 0);
        }
        let at = layout::TX_RING + n * desc::SIZE;
        let physical = self.dma.physical(buffer);
        self.dma.write_bytes(at, &physical.to_le_bytes());
        self.dma.write_bytes(at + desc::LENGTH, &(length as u16).to_le_bytes());
        // CSO (10), the command (11), status (12), CSS (13), special (14-15).
        self.dma.write_bytes(at + 10, &[0, desc::CMD_EOP | desc::CMD_IFCS | desc::CMD_RS, 0, 0, 0, 0]);
        // The descriptor and the frame are in memory before the card is
        // told.
        fence(Ordering::SeqCst);
        self.tx_tail = (n + 1) % TX_DESCRIPTORS;
        self.sent();
        true
    }

    /// As `send`, with the checksum the card is to finish and perhaps a
    /// segment to cut up (K58): a context descriptor saying so, then the
    /// frame's bytes in as many data descriptors as it takes (BUFFER
    /// each). A segment is IPv4 and TCP; the card writes each frame's
    /// IP sum then, and the stack leaves the TCP length out of the
    /// pseudo-header's sum. False if the frame is too big, or the card
    /// has no room.
    pub fn send_offloaded(&mut self, frame: &[u8], offload: Offload) -> bool {
        let segmenting = offload.segment != 0;
        // A frame shorter than the wire allows: its sum finished here,
        // and sent padded, as any other. Padded before the card's sum,
        // QEMU's 82574L takes the padding for TCP data (a SYN of 58
        // bytes came out 2 off); not padded, QEMU's 82540EM sends it
        // short - neither pads it for the driver (K58).
        if !segmenting && frame.len() < WIRE_MIN {
            let start = offload.checksum_start;
            let at = start + offload.checksum_offset;
            if at + 2 > frame.len() {
                return false;
            }
            let mut short = [0u8; WIRE_MIN];
            let short = &mut short[..frame.len()];
            short.copy_from_slice(frame);
            let mut sum = 0u32;
            for pair in short[start..].chunks(2) {
                sum += u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
            }
            while sum > 0xFFFF {
                sum = (sum & 0xFFFF) + (sum >> 16);
            }
            let sum = match !(sum as u16) {
                0 if offload.checksum_offset != 16 => 0xFFFF,
                sum => sum,
            };
            short[at..at + 2].copy_from_slice(&sum.to_be_bytes());
            return self.send(short);
        }
        let length = frame.len();
        let buffers = length.div_ceil(BUFFER);
        let start = offload.checksum_start;
        let tcp = offload.checksum_offset == 16;
        if frame.len() > if segmenting { SEGMENTED_MAX } else { BUFFER }
            || (segmenting && !self.segmenting)
            || start < 34
            || start + offload.checksum_offset + 2 > frame.len()
            // The context's offsets are bytes (TUCSS, TUCSO): past 255,
            // refused, not cut (k228-rest-1's review).
            || start + offload.checksum_offset > 255
            // A segment is TCP's (its sum at 16): its header's length byte
            // (start + 12) then inside the frame, checked above.
            || (segmenting && !tcp)
            || 1 + buffers > MOST_PER_FRAME
            || self.free() < 1 + buffers
        {
            return false;
        }
        // The context: IP's sum from 14 to its end (the frame's start is
        // the Ethernet header), TCP's or UDP's from `start` to the end.
        let headers = match frame.get(start + 12) {
            Some(&byte) if segmenting => start + usize::from(byte >> 4) * 4,
            _ => 0,
        };
        // A TCP header said longer than the frame, or headers past what
        // the context's byte holds (HDRLEN): refused - the frame may come
        // from a client's ring (k228-rest-1).
        let Some(payload) = (if segmenting { frame.len().checked_sub(headers) } else { Some(0) }) else {
            return false;
        };
        if headers > 255 {
            return false;
        }
        let mut context = [0u8; 16];
        context[0] = 14;
        context[1] = 14 + 10;
        context[2..4].copy_from_slice(&((start - 1) as u16).to_le_bytes());
        context[4] = start as u8;
        context[5] = (start + offload.checksum_offset) as u8;
        // TUCSE 0: to the end of the frame.
        context[8..10].copy_from_slice(&(payload as u16).to_le_bytes());
        context[10] = ((payload >> 16) & 0xF) as u8;
        context[11] = desc::CMD_DEXT | desc::CMD_RS | desc::TUCMD_IP | if tcp { desc::TUCMD_TCP } else { 0 } | if segmenting { desc::CMD_TSE } else { 0 };
        context[13] = headers as u8;
        context[14..16].copy_from_slice(&(offload.segment as u16).to_le_bytes());
        let mut n = self.tx_tail;
        self.dma.write_bytes(layout::TX_RING + n * desc::SIZE, &context);
        n = (n + 1) % TX_DESCRIPTORS;
        // The data, BUFFER at a time, each piece in its descriptor's own
        // buffer; the last says it is the end.
        for piece in 0..buffers {
            let buffer = layout::TX_BUFFERS + n * BUFFER;
            let from = piece * BUFFER;
            let size = BUFFER.min(length - from);
            let real = frame.len().saturating_sub(from).min(size);
            self.dma.write_bytes(buffer, &frame[from..from + real]);
            for at in real..size {
                self.dma.write8(buffer + at, 0);
            }
            // A segment's IP sum is the card's, for each frame, over the
            // header as it finds it: the field must be zero (as Linux
            // leaves it). The stack's sum for the whole segment, left
            // in, made every frame's wrong on QEMU's 82540EM.
            if segmenting && piece == 0 {
                self.dma.write8(buffer + 24, 0);
                self.dma.write8(buffer + 25, 0);
            }
            let at = layout::TX_RING + n * desc::SIZE;
            let physical = self.dma.physical(buffer);
            self.dma.write_bytes(at, &physical.to_le_bytes());
            self.dma.write_bytes(at + desc::LENGTH, &(size as u16).to_le_bytes());
            let last = piece + 1 == buffers;
            let command = desc::CMD_DEXT | desc::CMD_IFCS | desc::CMD_RS | if last { desc::CMD_EOP } else { 0 } | if segmenting { desc::CMD_TSE } else { 0 };
            let options = desc::POPTS_TXSM | if segmenting { desc::POPTS_IXSM } else { 0 };
            self.dma.write_bytes(at + 10, &[desc::DTYP_DATA, command, 0, options, 0, 0]);
            n = (n + 1) % TX_DESCRIPTORS;
        }
        fence(Ordering::SeqCst);
        self.tx_tail = n;
        self.sent();
        true
    }
}
