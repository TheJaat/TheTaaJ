//! The crate against a simulated RTL8168 (K6): registers of 8, 16 and 32
//! bits, the reset, the rings by their OWN bits, frames sent and
//! received - and a card that lies about what it wrote back (fuzzed).

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Where the DMA memory is for the card (as an IOMMU might put it).
const DEVICE_BASE: u64 = 0x1_2340_0000;

struct State {
    regs: [u8; 0x100],
    memory: Vec<u8>,
    time: u64,
    /// The next descriptor the card looks at, each way.
    rx_next: usize,
    tx_next: usize,
    sent: Vec<Vec<u8>>,
    link: bool,
    /// The reset takes this many ticks (None: never ends).
    reset_ticks: Option<u64>,
    reset_until: Option<u64>,
    /// A busy card (k225-rest-1): how many more frames it sends before
    /// it is given time again (None: every one, at once).
    tx_budget: Option<usize>,
}

#[derive(Clone)]
struct Sim(Rc<RefCell<State>>);

impl Sim {
    fn new(xid: u16) -> Sim {
        let mut regs = [0u8; 0x100];
        regs[..6].copy_from_slice(&[0x00, 0xE0, 0x4C, 0x68, 0x01, 0x02]);
        regs[reg::TX_CONFIG..reg::TX_CONFIG + 4].copy_from_slice(&(u32::from(xid) << 20).to_le_bytes());
        Sim(Rc::new(RefCell::new(State {
            regs,
            memory: vec![0; layout::NEEDED],
            time: 0,
            rx_next: 0,
            tx_next: 0,
            sent: Vec::new(),
            link: true,
            reset_ticks: Some(2),
            reset_until: None,
            tx_budget: None,
        })))
    }

    fn dma(&self) -> Dma {
        let mut s = self.0.borrow_mut();
        let (base, length) = (s.memory.as_mut_ptr(), s.memory.len());
        // SAFETY: the Vec lives as long as the Sim and is never resized.
        unsafe { Dma::new(base, DEVICE_BASE, length) }
    }

    fn reg32(&self, at: usize) -> u32 {
        let s = self.0.borrow();
        u32::from_le_bytes(s.regs[at..at + 4].try_into().unwrap())
    }

    /// A frame arrives: into the next receive descriptor, if the card
    /// owns it (else dropped, as a card with no room does). Whether it
    /// went in.
    fn arrive(&self, frame: &[u8]) -> bool {
        let mut s = self.0.borrow_mut();
        let at = layout::RX_RING + s.rx_next * desc::SIZE;
        let opts1 = s.word(at);
        if opts1 & desc::OWN == 0 {
            return false;
        }
        let size = (opts1 & desc::LENGTH) as usize;
        let address = u64::from(s.word(at + 8)) | u64::from(s.word(at + 12)) << 32;
        assert!(frame.len() + desc::CRC <= size, "the simulator's frame does not fit the buffer");
        let offset = s.offset(address, size);
        s.memory[offset..offset + frame.len()].copy_from_slice(frame);
        s.memory[offset + frame.len()..offset + frame.len() + 4].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        let end = opts1 & desc::END;
        s.set_word(at, end | desc::FIRST | desc::LAST | (frame.len() + desc::CRC) as u32);
        s.rx_next = if end != 0 { 0 } else { s.rx_next + 1 };
        s.regs[reg::INTR_STATUS] |= reg::INT_RX_OK as u8;
        true
    }
}

impl State {
    fn word(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.memory[at..at + 4].try_into().unwrap())
    }

    fn set_word(&mut self, at: usize, value: u32) {
        self.memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// A card address in the DMA memory: its offset, checked.
    fn offset(&self, address: u64, length: usize) -> usize {
        let offset = address.checked_sub(DEVICE_BASE).expect("an address below the DMA memory") as usize;
        assert!(offset + length <= self.memory.len(), "an address past the DMA memory");
        offset
    }

    fn ring(&self, register: usize) -> u64 {
        let low = u32::from_le_bytes(self.regs[register..register + 4].try_into().unwrap());
        let high = u32::from_le_bytes(self.regs[register + 4..register + 8].try_into().unwrap());
        u64::from(low) | u64::from(high) << 32
    }

    /// TX_POLL: the card sends every descriptor it owns, in order.
    fn transmit(&mut self) {
        assert!(self.regs[reg::CHIP_CMD] & reg::CMD_TX_ENABLE != 0, "a poll with the transmitter off");
        let ring = self.offset(self.ring(reg::TX_DESC_LOW), TX_DESCRIPTORS * desc::SIZE);
        assert_eq!(ring % 256, 0, "the transmit ring is 256-byte aligned");
        loop {
            let at = ring + self.tx_next * desc::SIZE;
            let opts1 = self.word(at);
            if opts1 & desc::OWN == 0 || self.tx_budget == Some(0) {
                break;
            }
            if let Some(budget) = self.tx_budget.as_mut() {
                *budget -= 1;
            }
            assert_eq!(opts1 & (desc::FIRST | desc::LAST), desc::FIRST | desc::LAST, "a frame in one descriptor");
            let length = (opts1 & desc::LENGTH) as usize;
            assert!((WIRE_MIN..=FRAME_MAX).contains(&length), "a frame of {length} bytes on the wire");
            let address = u64::from(self.word(at + 8)) | u64::from(self.word(at + 12)) << 32;
            let offset = self.offset(address, length);
            let frame = self.memory[offset..offset + length].to_vec();
            self.sent.push(frame);
            self.set_word(at, opts1 & !desc::OWN);
            self.tx_next = if opts1 & desc::END != 0 { 0 } else { self.tx_next + 1 };
            assert!(self.tx_next < TX_DESCRIPTORS, "no END on the last transmit descriptor");
        }
        self.regs[reg::INTR_STATUS] |= reg::INT_TX_OK as u8;
    }
}

impl Bus for Sim {
    fn read8(&mut self, register: usize) -> u8 {
        let mut s = self.0.borrow_mut();
        if register == reg::CHIP_CMD {
            if let Some(until) = s.reset_until {
                if s.time >= until {
                    s.reset_until = None;
                    s.regs[reg::CHIP_CMD] &= !reg::CMD_RESET;
                }
            }
        }
        if register == reg::PHY_STATUS {
            return if s.link { reg::PHY_LINK } else { 0 };
        }
        s.regs[register]
    }

    fn read16(&mut self, register: usize) -> u16 {
        let s = self.0.borrow();
        u16::from_le_bytes([s.regs[register], s.regs[register + 1]])
    }

    fn read32(&mut self, register: usize) -> u32 {
        self.reg32(register)
    }

    fn write8(&mut self, register: usize, value: u8) {
        let mut s = self.0.borrow_mut();
        match register {
            reg::CHIP_CMD if value & reg::CMD_RESET != 0 => {
                s.regs[register] = reg::CMD_RESET;
                s.rx_next = 0;
                s.tx_next = 0;
                s.reset_until = s.reset_ticks.map(|t| s.time + t);
            }
            reg::TX_POLL => {
                assert_eq!(value, reg::TX_POLL_NPQ);
                s.transmit();
            }
            _ => s.regs[register] = value,
        }
    }

    fn write16(&mut self, register: usize, value: u16) {
        let mut s = self.0.borrow_mut();
        if register == reg::INTR_STATUS {
            let status = u16::from_le_bytes([s.regs[register], s.regs[register + 1]]) & !value;
            s.regs[register..register + 2].copy_from_slice(&status.to_le_bytes());
            return;
        }
        if matches!(register, reg::RX_MAX_SIZE | reg::CPLUS_CMD) {
            assert_eq!(s.regs[reg::CFG9346], reg::CFG9346_UNLOCK, "a configuration register written while locked");
        }
        s.regs[register..register + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn write32(&mut self, register: usize, value: u32) {
        let mut s = self.0.borrow_mut();
        if matches!(register, reg::RX_DESC_LOW | reg::TX_DESC_LOW) {
            assert_eq!(s.regs[reg::CFG9346], reg::CFG9346_UNLOCK, "a ring's address written while locked");
        }
        s.regs[register..register + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn pause(&mut self) {
        self.0.borrow_mut().time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }
}

fn started(xid: u16) -> (Sim, Card<Sim>) {
    let sim = Sim::new(xid);
    let card = Card::start(sim.clone(), sim.dma()).expect("the card starts");
    (sim, card)
}

fn frame(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|i| (i as u8).wrapping_mul(7) ^ seed).collect()
}

#[test]
fn revisions_are_read_from_the_xid_as_linux_does() {
    // TX_CONFIG's bits 31:20, less 0x030 (r8169: `>> 20 & 0xfcf`).
    assert_eq!(xid(0x3C0 << 20 | 0x700), 0x3C0);
    assert_eq!(xid(0x7FF << 20), 0x7CF);
    assert_eq!(revision(0x380), Revision::Driven("RTL8168b/8111b", Family::B));
    assert_eq!(revision(0x384), Revision::Driven("RTL8168b/8111b", Family::B), "masked 0x7c8");
    assert_eq!(revision(0x3C0), Revision::Driven("RTL8168c/8111c", Family::C));
    assert_eq!(revision(0x3C9), Revision::Driven("RTL8168cp/8111cp", Family::C));
    assert_eq!(revision(0x3CC), Revision::Driven("RTL8168cp/8111cp", Family::C), "0x3c8 masked");
    assert_eq!(revision(0x281), Revision::NeedsFirmware("rtl8168d-1"));
    assert_eq!(revision(0x284), Revision::NeedsFirmware("rtl8168d-2"));
    assert_eq!(revision(0x541), Revision::NeedsFirmware("rtl8168h-2"));
    assert_eq!(revision(0x6C0), Revision::NeedsFirmware("rtl8168h-2"));
    assert_eq!(revision(0x502), Revision::NotYet("RTL8168ep/8111ep"));
    assert_eq!(revision(0x28A), Revision::NotYet("RTL8168dp/8111dp"));
    // Rows Linux has commented out, and others: unknown.
    for unknown in [0x300, 0x540, 0x4C1, 0x500, 0x288, 0x609, 0x000] {
        assert_eq!(revision(unknown), Revision::Unknown, "{unknown:#x}");
    }
    assert!(is_rtl8168(0x10EC, 0x8168) && is_rtl8168(0x10EC, 0x8161) && !is_rtl8168(0x10EC, 0x8139) && !is_rtl8168(0x8086, 0x8168));
}

#[test]
fn a_revision_that_is_not_driven_is_refused_by_its_xid() {
    for (xid, expected) in [
        (0x281, "revision XID 0x281 needs Realtek's PHY firmware (Linux: rtl_nic/rtl8168d-1.fw), which this driver does not load - not driven"),
        (0x502, "revision XID 0x502 (RTL8168ep/8111ep) needs a start-up of its own that this driver does not do yet - not driven"),
        (0x540, "revision XID 0x540 is not one this driver knows - not driven"),
    ] {
        let sim = Sim::new(xid);
        let refusal = Card::start(sim.clone(), sim.dma()).err().expect("refused");
        assert_eq!(refusal.to_string(), expected);
        assert_eq!(sim.0.borrow().regs[reg::CHIP_CMD], 0, "not even reset");
    }
    let sim = Sim::new(0x3C0);
    sim.0.borrow_mut().reset_ticks = None;
    assert_eq!(Card::start(sim.clone(), sim.dma()).err(), Some(Refusal::Reset));
}

#[test]
fn the_card_is_set_up_as_r8169_does() {
    for (xid, family) in [(0x380, Family::B), (0x3C2, Family::C)] {
        let (sim, card) = started(xid);
        assert_eq!(card.address, [0x00, 0xE0, 0x4C, 0x68, 0x01, 0x02]);
        let s = sim.0.borrow();
        assert_eq!(s.ring(reg::RX_DESC_LOW), DEVICE_BASE + layout::RX_RING as u64);
        assert_eq!(s.ring(reg::TX_DESC_LOW), DEVICE_BASE + layout::TX_RING as u64);
        assert_eq!(s.regs[reg::CFG9346], reg::CFG9346_LOCK, "locked again");
        assert_eq!(s.regs[reg::CHIP_CMD], reg::CMD_TX_ENABLE | reg::CMD_RX_ENABLE);
        drop(s);
        assert_eq!(sim.reg32(reg::RX_CONFIG), family.rx_config() | reg::RX_ACCEPT_BROADCAST | reg::RX_ACCEPT_MINE);
        assert_eq!(sim.reg32(reg::TX_CONFIG), reg::TX_IFG_NORMAL | reg::TX_DMA_UNLIMITED);
        // Every receive descriptor the card's, with its buffer; END on
        // the last.
        let s = sim.0.borrow();
        for n in 0..RX_DESCRIPTORS {
            let at = layout::RX_RING + n * desc::SIZE;
            let end = if n == RX_DESCRIPTORS - 1 { desc::END } else { 0 };
            assert_eq!(s.word(at), desc::OWN | end | BUFFER as u32);
            assert_eq!(u64::from(s.word(at + 8)) | u64::from(s.word(at + 12)) << 32, DEVICE_BASE + (layout::RX_BUFFERS + n * BUFFER) as u64);
        }
    }
}

#[test]
fn frames_go_out_and_come_in_round_the_rings() {
    let (sim, mut card) = started(0x3C0);
    assert!(card.link_up());
    // Short frames are filled up to 60 bytes; the ring wraps.
    for i in 0..3 * TX_DESCRIPTORS {
        let length = if i % 2 == 0 { 42 } else { FRAME_MAX };
        assert!(card.send(&frame(length, i as u8)), "frame {i}");
        card.take_sent();
    }
    let sent = sim.0.borrow().sent.clone();
    assert_eq!(sent.len(), 3 * TX_DESCRIPTORS);
    assert_eq!(&sent[0][..42], &frame(42, 0)[..]);
    assert!(sent[0][42..].iter().all(|&b| b == 0) && sent[0].len() == WIRE_MIN);
    assert_eq!(sent[1], frame(FRAME_MAX, 1));
    assert!(!card.send(&[0; 13]) && !card.send(&[0; FRAME_MAX + 1]), "not frames");
    // Received: the CRC left off; every descriptor given back; round
    // the ring twice.
    for round in 0..2 {
        for i in 0..RX_DESCRIPTORS {
            assert!(sim.arrive(&frame(60 + i, round)));
        }
        let mut got = Vec::new();
        assert_eq!(card.receive(|f| got.push(f.map(<[u8]>::to_vec))), RX_DESCRIPTORS);
        assert_eq!(got.len(), RX_DESCRIPTORS);
        for (i, f) in got.iter().enumerate() {
            assert_eq!(f.as_deref(), Some(&frame(60 + i, round)[..]));
        }
    }
    assert_eq!(card.receive(|_| panic!("nothing more")), 0);
}

#[test]
fn a_full_transmit_ring_is_said_until_the_card_has_sent() {
    let (sim, mut card) = started(0x380);
    // The card sends at once in the simulator; hold its descriptors as
    // a busy card does by giving them back OWN.
    for i in 0..TX_DESCRIPTORS - 1 {
        assert!(card.send(&frame(60, i as u8)));
        let at = layout::TX_RING + i * desc::SIZE;
        let mut s = sim.0.borrow_mut();
        let w = s.word(at);
        s.set_word(at, w | desc::OWN);
    }
    assert!(card.transmit_full(), "one descriptor is kept empty");
    assert!(!card.send(&frame(60, 99)));
    let at = layout::TX_RING;
    {
        let mut s = sim.0.borrow_mut();
        let w = s.word(at);
        s.set_word(at, w & !desc::OWN);
    }
    assert!(!card.transmit_full(), "one sent: room");
}

#[test]
fn groups_open_the_multicast_filter_and_none_close_it() {
    let (sim, mut card) = started(0x3C0);
    card.set_groups(&[[0x01, 0x00, 0x5E, 0, 0, 1]]);
    assert_eq!((sim.reg32(reg::MAR0), sim.reg32(reg::MAR4)), (u32::MAX, u32::MAX));
    assert!(sim.reg32(reg::RX_CONFIG) & reg::RX_ACCEPT_MULTICAST != 0);
    card.set_groups(&[]);
    assert_eq!((sim.reg32(reg::MAR0), sim.reg32(reg::MAR4)), (0, 0));
    assert_eq!(sim.reg32(reg::RX_CONFIG) & reg::RX_ACCEPT_MULTICAST, 0);
    assert!(sim.reg32(reg::RX_CONFIG) & reg::RX_ACCEPT_MINE != 0, "its own address still");
}

#[test]
fn interrupts_are_masked_until_asked_and_cleared_when_seen() {
    let (sim, mut card) = started(0x3C0);
    assert_eq!(sim.reg32(reg::INTR_MASK) & 0xFFFF, 0);
    card.enable_interrupts();
    assert_eq!(sim.reg32(reg::INTR_MASK) as u16, reg::INTERRUPTS);
    assert!(card.send(&frame(60, 1)));
    assert!(sim.arrive(&frame(60, 2)));
    assert_eq!(card.interrupt_seen(), reg::INT_RX_OK | reg::INT_TX_OK);
    assert_eq!(card.interrupt_seen(), 0, "cleared");
}

/// What a lying card can write back: every receive descriptor word,
/// and the buffers, made up.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[test]
fn a_card_that_lies_about_what_it_received_never_makes_the_driver_read_past_a_buffer() {
    // K6's condition: lengths past the buffer, a frame split over
    // descriptors, error bits, OWN cleared on descriptors out of order,
    // addresses overwritten - the driver passes on only lengths it can
    // trust, never more than a buffer, and gives each descriptor back
    // whole, its address its own again.
    let (sim, mut card) = started(0x3C0);
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut passed = 0;
    let mut dropped = 0;
    for round in 0..2000 {
        {
            let mut s = sim.0.borrow_mut();
            for _ in 0..(random.next() % 8) {
                let n = (random.next() % RX_DESCRIPTORS as u64) as usize;
                let at = layout::RX_RING + n * desc::SIZE;
                let mut opts1 = random.next() as u32;
                if round % 3 == 0 {
                    // Often a plausible one: one buffer, no error, a
                    // length of any size.
                    opts1 = desc::FIRST | desc::LAST | (random.next() as u32 & desc::LENGTH);
                }
                s.set_word(at, opts1 & !desc::OWN);
                s.set_word(at + 8, random.next() as u32);
                s.set_word(at + 12, random.next() as u32);
                let buffer = layout::RX_BUFFERS + n * BUFFER;
                let fill = random.next() as u8;
                s.memory[buffer..buffer + BUFFER].fill(fill);
            }
        }
        card.receive(|f| match f {
            Some(f) => {
                assert!((FRAME_MIN..=FRAME_MAX).contains(&f.len()), "a frame of {} bytes passed on", f.len());
                passed += 1;
            }
            None => dropped += 1,
        });
    }
    assert!(passed > 50 && dropped > 100, "both kinds seen: {passed} passed, {dropped} dropped");
    assert_eq!(card.dropped, dropped);
    // Whatever was given back is whole again: OWN, the size, its address.
    let s = sim.0.borrow();
    for n in 0..RX_DESCRIPTORS {
        let at = layout::RX_RING + n * desc::SIZE;
        let opts1 = s.word(at);
        if opts1 & desc::OWN != 0 {
            let end = if n == RX_DESCRIPTORS - 1 { desc::END } else { 0 };
            assert_eq!(opts1, desc::OWN | end | BUFFER as u32);
            assert_eq!(u64::from(s.word(at + 8)) | u64::from(s.word(at + 12)) << 32, DEVICE_BASE + (layout::RX_BUFFERS + n * BUFFER) as u64);
        }
    }
}

#[test]
fn a_received_length_is_trusted_only_inside_a_buffer() {
    let whole = desc::FIRST | desc::LAST;
    assert_eq!(frame_length(whole | 64), Some(60));
    assert_eq!(frame_length(whole | (FRAME_MAX + 4) as u32), Some(FRAME_MAX));
    assert_eq!(frame_length(whole | (FRAME_MAX + 5) as u32), None, "longer than a frame");
    assert_eq!(frame_length(whole | desc::LENGTH), None, "past the buffer");
    assert_eq!(frame_length(whole | 3), None, "shorter than the CRC");
    assert_eq!(frame_length(whole | 17), None, "shorter than a header");
    assert_eq!(frame_length(desc::FIRST | 64), None, "split over descriptors");
    assert_eq!(frame_length(desc::LAST | 64), None);
    assert_eq!(frame_length(whole | desc::RX_ERROR | 64), None, "an error");
}

#[test]
fn the_kernels_netdebug_drives_it_polled_through_bursts_longer_than_the_ring() {
    // k225-rest-1: the kernel keeps an RTL8168 for debugging over the
    // network. It never unmasks an interrupt, and the boot's first lines
    // go out at once, 50 datagrams and more - more than the ring holds -
    // each waiting for room as `netcons::give` does, while the card
    // (busy, here) gives descriptors back a few at a time. An ARP
    // question arrives in the middle and is answered.
    let (sim, mut card) = started(0x3C0);
    sim.0.borrow_mut().tx_budget = Some(0);
    // The card given time: `count` more frames sent.
    let release = |sim: &Sim, count: usize| {
        let mut s = sim.0.borrow_mut();
        s.tx_budget = Some(count);
        s.transmit();
        s.tx_budget = Some(0);
    };
    let mut given = 0;
    let mut waits = 0;
    let mut asked = false;
    let datagrams = 4 * TX_DESCRIPTORS + 3;
    while given < datagrams {
        if card.transmit_full() {
            waits += 1;
            release(&sim, 3);
            if !asked && given >= 2 * TX_DESCRIPTORS {
                asked = true;
                assert!(sim.arrive(&frame(60, 0xA5)), "the host's question");
                let mut got = 0;
                card.receive(|f| {
                    assert_eq!(f, Some(&frame(60, 0xA5)[..]));
                    got += 1;
                });
                assert_eq!(got, 1);
            }
            continue;
        }
        assert!(card.send(&frame(42 + given, given as u8)), "datagram {given} with room");
        given += 1;
    }
    release(&sim, TX_DESCRIPTORS);
    let sent = sim.0.borrow().sent.clone();
    assert_eq!(sent.len(), datagrams, "every datagram on the wire, none lost");
    for (n, f) in sent.iter().enumerate() {
        assert_eq!(&f[..42 + n], &frame(42 + n, n as u8)[..], "datagram {n} in order");
    }
    assert!(waits > 0, "the ring filled, as it does on a real card");
    assert!(asked, "the host's question came mid-burst");
    assert_eq!(sim.reg32(reg::INTR_MASK) & 0xFFFF, 0, "never an interrupt unmasked");
}
