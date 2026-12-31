//! The driver's sequence, run against a simulated e1000.
//!
//! `Sim` is a card as the manual describes it: a reset forgets the
//! rings and reloads the address from the EEPROM; the tail registers
//! hand descriptors over, and the card works between its head and the
//! driver's tail - sending what the transmit descriptors name, filling
//! receive buffers with frames from "the wire" (`arrive`). It checks the
//! rules as it goes (rings set up and switched on before use, sizes, the
//! transmit command bits) and panics at the first one the driver breaks.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::vec::Vec;

const PHYSICAL: u64 = 0x0080_0000;
const MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];

#[derive(Default)]
struct State {
    registers: HashMap<usize, u32>,
    memory: Vec<u8>,
    time: u64,
    /// The address the EEPROM holds; None: an empty EEPROM.
    eeprom: Option<[u8; 6]>,
    /// Ticks a reset takes; u64::MAX: it never ends.
    reset_ticks: u64,
    reset_until: Option<u64>,
    resets: u32,
    /// Frames sent, as they left (padded, without the CRC).
    wire: Vec<Vec<u8>>,
    /// The card does not send: transmit descriptors stay its own.
    hold_transmit: bool,
    /// Frames that found no free receive descriptor.
    missed: u32,
    /// Frames bigger than one buffer are split across descriptors.
    split_big: bool,
    /// The last context descriptor (K58), as a card keeps it.
    context: [u8; 16],
    /// The bytes of a frame whose last data descriptor is still to come.
    gathering: Vec<u8>,
    /// Whether the frame being gathered is extended, and its options.
    options: u8,
    segmenting: bool,
    /// Every received frame's status and errors, as the card wrote them.
    rx_status: Vec<(u8, u8)>,
    /// Writes to the receive tail (net-fast-1: once a look).
    rdt_writes: u32,
}

/// The Internet checksum of `data` (the simulator's own).
fn sum(data: &[u8]) -> u16 {
    let mut total = 0u32;
    for pair in data.chunks(2) {
        total += u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
    }
    while total > 0xFFFF {
        total = (total & 0xFFFF) + (total >> 16);
    }
    !(total as u16)
}

/// A frame's IPv4 and TCP or UDP checksums, both right: what a card
/// that checks finds.
fn sums_right(frame: &[u8]) -> Option<bool> {
    if frame.len() < 34 || frame[12..14] != [0x08, 0x00] {
        return None;
    }
    let header = usize::from(frame[14] & 0xF) * 4;
    let protocol = frame[23];
    if protocol != 6 && protocol != 17 {
        return None;
    }
    let total = usize::from(u16::from_be_bytes([frame[16], frame[17]]));
    let segment = &frame[14 + header..14 + total];
    let mut pseudo = std::vec::Vec::new();
    pseudo.extend_from_slice(&frame[26..34]);
    pseudo.extend_from_slice(&[0, protocol]);
    pseudo.extend_from_slice(&(segment.len() as u16).to_be_bytes());
    pseudo.extend_from_slice(segment);
    Some(sum(&frame[14..14 + header]) == 0 && sum(&pseudo) == 0)
}

#[derive(Clone)]
struct Sim(Rc<RefCell<State>>);

impl State {
    fn register(&self, register: usize) -> u32 {
        self.registers.get(&register).copied().unwrap_or(0)
    }

    fn at(&mut self, physical: u64, length: usize) -> &mut [u8] {
        let start = physical.checked_sub(PHYSICAL).expect("an address below the DMA memory") as usize;
        assert!(start + length <= self.memory.len(), "an address past the DMA memory: {physical:#x}+{length}");
        &mut self.memory[start..start + length]
    }

    fn ring(&self, low: usize, high: usize, length: usize) -> (u64, usize) {
        let base = u64::from(self.register(low)) | u64::from(self.register(high)) << 32;
        let bytes = self.register(length) as usize;
        assert!(base.is_multiple_of(16), "a ring not on 16 bytes");
        assert!(bytes > 0 && bytes.is_multiple_of(128), "a ring length that is not a multiple of 128: {bytes}");
        (base, bytes / desc::SIZE)
    }

    fn reset(&mut self) {
        self.resets += 1;
        self.registers.clear();
        if let Some(mac) = self.eeprom {
            self.registers.insert(reg::RAL0, u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]));
            self.registers.insert(reg::RAH0, u32::from(mac[4]) | u32::from(mac[5]) << 8 | reg::RAH_VALID);
        }
        // Link up after reset, as QEMU's card is.
        self.registers.insert(reg::STATUS, reg::STATUS_LU);
        self.reset_until = Some(self.time.saturating_add(self.reset_ticks));
    }

    fn cause(&mut self, why: u32) {
        let icr = self.register(reg::ICR) | why;
        self.registers.insert(reg::ICR, icr);
    }

    /// Sends what the transmit descriptors from head to tail name.
    fn transmit(&mut self) {
        if self.hold_transmit {
            return;
        }
        let tail = self.register(reg::TDT) as usize;
        let mut head = self.register(reg::TDH) as usize;
        if head == tail {
            return; // nothing handed over (the tail set to 0 at setup)
        }
        assert!(self.register(reg::TCTL) & reg::TCTL_EN != 0, "frames given before the transmitter was on");
        let (base, count) = self.ring(reg::TDBAL, reg::TDBAH, reg::TDLEN);
        assert!(tail < count, "a transmit tail past the ring");
        while head != tail {
            let d = base + (head * desc::SIZE) as u64;
            let descriptor = self.at(d, 16).to_vec();
            let address = u64::from_le_bytes(descriptor[0..8].try_into().unwrap());
            let length = usize::from(u16::from_le_bytes([descriptor[8], descriptor[9]]));
            let command = descriptor[desc::TX_COMMAND];
            assert!(command & desc::CMD_RS != 0, "no status asked for: the driver would never know it was sent");
            let extended = command & desc::CMD_DEXT != 0;
            if extended && descriptor[10] & 0xF0 == 0 {
                // A context (K58): kept for the frames after it.
                self.context.copy_from_slice(&descriptor);
                self.at(d + desc::TX_STATUS as u64, 1)[0] |= desc::DD;
                head = (head + 1) % count;
                continue;
            }
            assert!(command & desc::CMD_IFCS != 0, "a frame sent without its CRC");
            if extended {
                assert_eq!(descriptor[10] & 0xF0, desc::DTYP_DATA, "an extended descriptor of no kind known");
                self.options = descriptor[13];
                self.segmenting = command & desc::CMD_TSE != 0;
            }
            assert!(length <= BUFFER, "a descriptor of {length} bytes");
            let bytes = self.at(address, length).to_vec();
            self.gathering.extend_from_slice(&bytes);
            self.at(d + desc::TX_STATUS as u64, 1)[0] |= desc::DD;
            head = (head + 1) % count;
            if command & desc::CMD_EOP == 0 {
                assert!(extended, "a legacy frame in more than one descriptor");
                continue;
            }
            let frame = core::mem::take(&mut self.gathering);
            if !extended {
                assert!((WIRE_MIN..=1514).contains(&frame.len()), "a frame of {} bytes on the wire", frame.len());
                self.wire.push(frame);
                continue;
            }
            // The card pads a short frame after the sums (TCTL.PSP).
            let pad = self.register(reg::TCTL) & reg::TCTL_PSP != 0;
            let frames = self.offloaded(frame).into_iter().map(|mut f| {
                if pad && f.len() < WIRE_MIN {
                    f.resize(WIRE_MIN, 0);
                }
                f
            });
            self.wire.extend(frames);
        }
        self.registers.insert(reg::TDH, head as u32);
        self.cause(reg::INT_TXDW);
    }

    /// What the card makes of an extended frame (K58), as the context
    /// says: its TCP or UDP sum finished - or, a segment, cut into frames
    /// of MSS bytes of data, each with its IP length, its IP sum, its
    /// TCP sequence number, its flags and its sum right.
    fn offloaded(&self, frame: Vec<u8>) -> Vec<Vec<u8>> {
        let c = self.context;
        let (ipcss, ipcso, tucss, tucso) = (usize::from(c[0]), usize::from(c[1]), usize::from(c[4]), usize::from(c[5]));
        let tucmd = c[11];
        assert_eq!((ipcss, ipcso), (14, 24), "the IP sum's place");
        assert!(tucmd & desc::TUCMD_IP != 0, "not IPv4");
        let finish = |frame: &mut Vec<u8>| {
            // The field holds the pseudo-header's sum: summed with the
            // rest and inverted, as `sum` does.
            let s = sum(&frame[tucss..]);
            let s = if s == 0 && tucmd & desc::TUCMD_TCP == 0 { 0xFFFF } else { s };
            frame[tucso..tucso + 2].copy_from_slice(&s.to_be_bytes());
        };
        if !self.segmenting {
            assert!(self.options & desc::POPTS_TXSM != 0, "an extended frame with no sum to finish");
            assert!((14..=1514).contains(&frame.len()), "a frame of {} bytes on the wire", frame.len());
            let mut frame = frame;
            finish(&mut frame);
            return std::vec![frame];
        }
        assert!(tucmd & desc::CMD_TSE != 0 && tucmd & desc::TUCMD_TCP != 0, "a segment, but the context is not TCP and TSE");
        assert_eq!(self.options & (desc::POPTS_TXSM | desc::POPTS_IXSM), desc::POPTS_TXSM | desc::POPTS_IXSM, "a segment's sums not both asked for");
        let headers = usize::from(c[13]);
        let mss = usize::from(u16::from_le_bytes([c[14], c[15]]));
        let payload = usize::from(u16::from_le_bytes([c[8], c[9]])) | usize::from(c[10] & 0xF) << 16;
        assert_eq!(frame.len(), headers + payload, "PAYLEN and HDRLEN do not add up to the frame");
        assert!(mss > 0 && headers + mss <= 1514);
        let (head, data) = frame.split_at(headers);
        let sequence = u32::from_be_bytes(head[tucss + 4..tucss + 8].try_into().unwrap());
        let identification = u16::from_be_bytes([head[18], head[19]]);
        let pieces: Vec<&[u8]> = data.chunks(mss).collect();
        let mut out = Vec::new();
        for (n, piece) in pieces.iter().enumerate() {
            let mut f = head.to_vec();
            f.extend_from_slice(piece);
            let ip_length = (f.len() - 14) as u16;
            f[16..18].copy_from_slice(&ip_length.to_be_bytes());
            f[18..20].copy_from_slice(&identification.wrapping_add(n as u16).to_be_bytes());
            // As the card does: the sum over the header as it is - a
            // field the driver did not zero is summed in, and wrong.
            let ip = sum(&f[14..tucss]);
            f[24..26].copy_from_slice(&ip.to_be_bytes());
            f[tucss + 4..tucss + 8].copy_from_slice(&sequence.wrapping_add((n * mss) as u32).to_be_bytes());
            // FIN and PSH only on the last.
            if n + 1 < pieces.len() {
                f[tucss + 13] &= !(0x01 | 0x08);
            }
            // The pseudo-header's sum came without the length: add it.
            let tcp_length = (f.len() - tucss) as u16;
            let partial = u16::from_be_bytes([f[tucso], f[tucso + 1]]);
            let mut total = u32::from(partial) + u32::from(tcp_length);
            while total > 0xFFFF {
                total = (total & 0xFFFF) + (total >> 16);
            }
            f[tucso..tucso + 2].copy_from_slice(&(total as u16).to_be_bytes());
            let s = sum(&f[tucss..]);
            f[tucso..tucso + 2].copy_from_slice(&s.to_be_bytes());
            out.push(f);
        }
        out
    }

    /// A frame from the wire: filtered as the card filters, then put in
    /// the next receive buffer (or more than one, when `split_big`).
    fn arrive(&mut self, frame: &[u8]) {
        let rctl = self.register(reg::RCTL);
        if rctl & reg::RCTL_EN == 0 {
            return;
        }
        // A group's frame: if its bit in the multicast table is set, as
        // QEMU works it out (e1000x_rx_group_filter, offset 0).
        let group = frame[0] & 1 != 0 && frame[..6] != [0xFF; 6] && {
            let hash = ((usize::from(frame[5]) << 8 | usize::from(frame[4])) >> 4) & 0xFFF;
            self.register(reg::MTA + 4 * (hash >> 5)) & (1 << (hash & 0x1F)) != 0
        };
        let ours = frame[..6] == MAC || (frame[..6] == [0xFF; 6] && rctl & reg::RCTL_BAM != 0) || group;
        if !ours {
            return;
        }
        // The CRC is on the wire; the card keeps it unless told to strip.
        let mut bytes = frame.to_vec();
        if rctl & reg::RCTL_SECRC == 0 {
            bytes.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        }
        let (base, count) = self.ring(reg::RDBAL, reg::RDBAH, reg::RDLEN);
        let pieces: Vec<Vec<u8>> = if self.split_big { bytes.chunks(BUFFER).map(<[u8]>::to_vec).collect() } else { std::vec![bytes] };
        // All the descriptors it needs, or the frame is missed.
        let head = self.register(reg::RDH) as usize;
        let tail = self.register(reg::RDT) as usize;
        let free = (tail + count - head) % count;
        if free < pieces.len() {
            self.missed += 1;
            self.cause(reg::INT_RXO);
            return;
        }
        let mut head = head;
        for (n, piece) in pieces.iter().enumerate() {
            assert!(piece.len() <= BUFFER, "a frame bigger than the buffer size the driver set");
            let d = base + (head * desc::SIZE) as u64;
            let address = u64::from_le_bytes(self.at(d, 8).try_into().unwrap());
            self.at(address, piece.len()).copy_from_slice(piece);
            let descriptor = self.at(d + 8, 8);
            descriptor[0..2].copy_from_slice(&(piece.len() as u16).to_le_bytes());
            descriptor[4] = desc::DD | if n + 1 == pieces.len() { desc::EOP } else { 0 };
            descriptor[5] = 0;
            // The sums checked (K58), if the driver asked: IP and TCP or
            // UDP, each right or wrong; else "ignore this".
            let checking = self.register(reg::RXCSUM) & (reg::RXCSUM_IPOFLD | reg::RXCSUM_TUOFLD) == reg::RXCSUM_IPOFLD | reg::RXCSUM_TUOFLD;
            match (n + 1 == pieces.len(), checking, sums_right(frame)) {
                (true, true, Some(right)) => {
                    self.at(d + 8, 8)[4] |= desc::RX_IPCS | desc::RX_TCPCS;
                    if !right {
                        self.at(d + 8, 8)[5] = desc::RX_TCPE;
                    }
                }
                _ => self.at(d + 8, 8)[4] |= desc::RX_IXSM,
            }
            let written = self.at(d + 8, 8).to_vec();
            self.rx_status.push((written[4], written[5]));
            head = (head + 1) % count;
        }
        self.registers.insert(reg::RDH, head as u32);
        self.cause(reg::INT_RXT0);
    }
}

impl Bus for Sim {
    fn read(&mut self, register: usize) -> u32 {
        let mut s = self.0.borrow_mut();
        if register == reg::CTRL && s.reset_until.is_some_and(|until| s.time >= until) {
            let control = s.register(reg::CTRL) & !reg::CTRL_RST;
            s.registers.insert(reg::CTRL, control);
            s.reset_until = None;
        }
        let value = s.register(register);
        if register == reg::ICR {
            s.registers.insert(reg::ICR, 0);
        }
        value
    }

    fn write(&mut self, register: usize, value: u32) {
        let mut s = self.0.borrow_mut();
        assert!(s.reset_until.is_none() || register == reg::CTRL, "register {register:#x} written during the reset");
        match register {
            reg::CTRL if value & reg::CTRL_RST != 0 => {
                s.reset();
                s.registers.insert(reg::CTRL, value);
            }
            reg::IMS => {
                let mask = s.register(reg::IMS) | value;
                s.registers.insert(reg::IMS, mask);
            }
            reg::IMC => {
                let mask = s.register(reg::IMS) & !value;
                s.registers.insert(reg::IMS, mask);
            }
            reg::RDT => {
                s.rdt_writes += 1;
                let (_, count) = s.ring(reg::RDBAL, reg::RDBAH, reg::RDLEN);
                assert!((value as usize) < count, "a receive tail past the ring");
                s.registers.insert(reg::RDT, value);
            }
            reg::TDT => {
                s.registers.insert(reg::TDT, value);
                s.transmit();
            }
            _ => {
                s.registers.insert(register, value);
            }
        }
    }

    fn pause(&mut self) {
        self.0.borrow_mut().time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }
}

fn sim() -> Sim {
    Sim(Rc::new(RefCell::new(State { memory: std::vec![0u8; layout::NEEDED], eeprom: Some(MAC), reset_ticks: 2, ..State::default() })))
}

fn start(sim: &Sim) -> Result<Card<Sim>, &'static str> {
    let base = sim.0.borrow_mut().memory.as_mut_ptr();
    // SAFETY: the simulator's memory, which lives as long as `sim`, the
    // card's only other user.
    let dma = unsafe { Dma::new(base, PHYSICAL, layout::NEEDED) };
    Card::start(sim.clone(), dma)
}

/// A frame for `to`, `length` bytes, its payload counting from `seed`.
fn frame(to: [u8; 6], length: usize, seed: u8) -> Vec<u8> {
    let mut f = to.to_vec();
    f.extend_from_slice(&[0x02, 0, 0, 0, 0, 1, 0x88, 0xB5]);
    f.extend((0..length - 14).map(|n| seed.wrapping_add(n as u8)));
    f
}

fn received(card: &mut Card<Sim>) -> Vec<Option<Vec<u8>>> {
    let mut out = Vec::new();
    card.receive(|frame, _| out.push(frame.map(<[u8]>::to_vec)));
    out
}

#[test]
fn the_groups_asked_for_are_taken_and_no_others() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    let solicited = [0x33, 0x33, 0xFF, 0x12, 0x34, 0x56];
    let everyone6 = [0x33, 0x33, 0, 0, 0, 1];
    let other = [0x33, 0x33, 0xFF, 0x12, 0x34, 0x57];
    sim.0.borrow_mut().arrive(&frame(solicited, 60, 1));
    assert!(received(&mut card).is_empty(), "no group before it is asked for");
    card.set_groups(&[solicited, everyone6]);
    for to in [solicited, everyone6, other] {
        sim.0.borrow_mut().arrive(&frame(to, 60, 1));
    }
    let got: Vec<[u8; 6]> = received(&mut card).into_iter().map(|frame| frame.unwrap()[..6].try_into().unwrap()).collect();
    assert_eq!(got, [solicited, everyone6]);
    // Asked for none: none again.
    card.set_groups(&[]);
    sim.0.borrow_mut().arrive(&frame(solicited, 60, 1));
    assert!(received(&mut card).is_empty());
    assert!((0..reg::MTA_WORDS).all(|n| sim.0.borrow().register(reg::MTA + 4 * n) == 0));
}

#[test]
fn the_models_are_known_by_their_numbers() {
    assert_eq!(model(0x8086, 0x100E), Some("82540EM"));
    assert_eq!(model(0x8086, 0x10D3), Some("82574L"));
    assert_eq!(model(0x8086, 0x2922), None, "an AHCI controller");
    assert_eq!(model(0x1AF4, 0x100E), None, "another vendor's");
}

#[test]
fn starting_resets_the_card_reads_its_address_and_switches_it_on() {
    let sim = sim();
    // What a driver before this one left: interrupts on, a ring.
    sim.0.borrow_mut().registers.insert(reg::IMS, reg::INTERRUPTS);
    let mut card = start(&sim).expect("the card starts");
    let s = sim.0.borrow();
    assert_eq!(s.resets, 1);
    assert_eq!(card.address, MAC);
    assert_eq!(s.register(reg::IMS), 0, "every interrupt masked until the driver wants them");
    let control = s.register(reg::CTRL);
    assert!(control & reg::CTRL_SLU != 0, "link up");
    assert_eq!(control & (reg::CTRL_RST | reg::CTRL_PHY_RST | reg::CTRL_LRST | reg::CTRL_VME | reg::CTRL_ILOS), 0);
    assert_eq!(s.register(reg::RCTL), reg::RCTL_EN | reg::RCTL_BAM | reg::RCTL_SECRC);
    assert_eq!(s.register(reg::TCTL) & (reg::TCTL_EN | reg::TCTL_PSP), reg::TCTL_EN | reg::TCTL_PSP);
    assert_eq!(s.ring(reg::RDBAL, reg::RDBAH, reg::RDLEN), (PHYSICAL + layout::RX_RING as u64, RX_DESCRIPTORS));
    assert_eq!(s.ring(reg::TDBAL, reg::TDBAH, reg::TDLEN), (PHYSICAL + layout::TX_RING as u64, TX_DESCRIPTORS));
    assert_eq!(s.register(reg::RDT) as usize, RX_DESCRIPTORS - 1, "all receive descriptors but one are the card's");
    assert_eq!((s.register(reg::TDH), s.register(reg::TDT)), (0, 0));
    assert!((0..reg::MTA_WORDS).all(|n| s.register(reg::MTA + 4 * n) == 0));
    drop(s);
    assert!(card.link_up());
    card.enable_interrupts();
    assert_eq!(sim.0.borrow().register(reg::IMS), reg::INTERRUPTS);
}

#[test]
fn a_card_that_is_not_ready_is_refused() {
    let sim = sim();
    sim.0.borrow_mut().eeprom = None;
    assert_eq!(start(&sim).err(), Some("the card has no Ethernet address (its EEPROM gave none)"));
    let sim = self::sim();
    sim.0.borrow_mut().reset_ticks = u64::MAX;
    assert_eq!(start(&sim).err(), Some("the card did not come out of its reset"));
    assert!(sim.0.borrow().time >= RESET_WAIT);
}

#[test]
fn frames_are_received_in_order_and_buffers_go_back() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    // Five rounds of twenty: round the ring three times.
    for round in 0..5u8 {
        for n in 0..20u8 {
            sim.0.borrow_mut().arrive(&frame(MAC, 60 + usize::from(n) * 70, round * 20 + n));
        }
        let got = received(&mut card);
        assert_eq!(got.len(), 20);
        for (n, f) in got.into_iter().enumerate() {
            assert_eq!(f, Some(frame(MAC, 60 + n * 70, round * 20 + n as u8)), "round {round}, frame {n}");
        }
    }
    assert_eq!(sim.0.borrow().missed, 0);
    assert!(received(&mut card).is_empty(), "nothing new");
    // Broadcasts come too; frames for others the card keeps back.
    sim.0.borrow_mut().arrive(&frame([0xFF; 6], 60, 1));
    sim.0.borrow_mut().arrive(&frame([0x52, 0x54, 0, 0, 0, 9], 60, 2));
    assert_eq!(received(&mut card), std::vec![Some(frame([0xFF; 6], 60, 1))]);
}

#[test]
fn a_full_ring_loses_frames_until_the_driver_looks() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    let arriving = RX_DESCRIPTORS + 9;
    for n in 0..arriving {
        sim.0.borrow_mut().arrive(&frame(MAC, 100, n as u8));
    }
    assert_eq!(sim.0.borrow().missed as usize, arriving - (RX_DESCRIPTORS - 1), "one descriptor is always the driver's");
    let got = received(&mut card);
    assert_eq!(got.len(), RX_DESCRIPTORS - 1);
    assert_eq!(got[0], Some(frame(MAC, 100, 0)));
    // Every buffer is the card's again.
    sim.0.borrow_mut().arrive(&frame(MAC, 100, 99));
    assert_eq!(received(&mut card), std::vec![Some(frame(MAC, 100, 99))]);
}

#[test]
fn damaged_and_oversized_frames_are_dropped_whole() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    // A frame the card found an error in (a bad CRC, say).
    sim.0.borrow_mut().arrive(&frame(MAC, 80, 1));
    let at = PHYSICAL + layout::RX_RING as u64 + desc::RX_ERRORS as u64;
    sim.0.borrow_mut().at(at, 1)[0] = 0x01;
    // One too big for a buffer: in two descriptors.
    sim.0.borrow_mut().split_big = true;
    sim.0.borrow_mut().arrive(&frame(MAC, 3000, 2));
    sim.0.borrow_mut().split_big = false;
    sim.0.borrow_mut().arrive(&frame(MAC, 90, 3));
    assert_eq!(received(&mut card), std::vec![None, None, Some(frame(MAC, 90, 3))]);
}

#[test]
fn frames_are_sent_padded_and_in_order() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    for n in 0..50u8 {
        assert!(card.send(&frame([0xFF; 6], 100 + usize::from(n), n)), "frame {n}");
    }
    let short = frame([0xFF; 6], 20, 7);
    assert!(card.send(&short));
    let s = sim.0.borrow();
    assert_eq!(s.wire.len(), 51);
    for (n, sent) in s.wire.iter().take(50).enumerate() {
        assert_eq!(sent, &frame([0xFF; 6], 100 + n, n as u8));
    }
    let mut padded = short.clone();
    padded.resize(WIRE_MIN, 0);
    assert_eq!(s.wire[50], padded, "a short frame filled up with zeroes");
    drop(s);
    assert!(!card.send(&std::vec![0u8; BUFFER + 1]), "too big");
}

#[test]
fn a_busy_card_is_waited_for() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    sim.0.borrow_mut().hold_transmit = true;
    for n in 0..TX_DESCRIPTORS - 1 {
        assert!(card.send(&frame([0xFF; 6], 60, n as u8)), "frame {n}");
    }
    assert!(card.transmit_full());
    assert!(!card.send(&frame([0xFF; 6], 60, 99)), "no room: one descriptor stays empty");
    assert!(sim.0.borrow().wire.is_empty());
    // The card catches up: the tail write makes it send what it holds.
    sim.0.borrow_mut().hold_transmit = false;
    sim.0.borrow_mut().transmit();
    assert!(!card.transmit_full());
    assert!(card.send(&frame([0xFF; 6], 60, 100)));
    let s = sim.0.borrow();
    assert_eq!(s.wire.len(), TX_DESCRIPTORS);
    assert_eq!(s.wire[TX_DESCRIPTORS - 1][14], 100);
}

#[test]
fn reading_the_cause_clears_it() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.enable_interrupts();
    sim.0.borrow_mut().arrive(&frame(MAC, 60, 0));
    assert!(card.send(&frame([0xFF; 6], 60, 0)));
    assert_eq!(card.interrupt_seen(), reg::INT_RXT0 | reg::INT_TXDW);
    assert_eq!(card.interrupt_seen(), 0);
}

#[test]
fn a_second_driver_starts_over() {
    let sim = sim();
    let mut first = start(&sim).unwrap();
    for n in 0..5u8 {
        sim.0.borrow_mut().arrive(&frame(MAC, 60, n));
        first.send(&frame([0xFF; 6], 60, n));
    }
    drop(first);
    // A restarted driver: the same memory, the card reset again.
    let mut second = start(&sim).unwrap();
    assert_eq!(sim.0.borrow().resets, 2);
    assert!(received(&mut second).is_empty(), "the old frames are forgotten with the old ring");
    sim.0.borrow_mut().arrive(&frame(MAC, 60, 42));
    assert_eq!(received(&mut second), std::vec![Some(frame(MAC, 60, 42))]);
    assert!(second.send(&frame([0xFF; 6], 60, 43)));
    assert_eq!(sim.0.borrow().wire.last().unwrap()[14], 43);
}

/// An IPv4 frame from 10.0.2.2 to 10.0.2.15 carrying `segment` (UDP or
/// TCP, `protocol`), its IP sum right; the segment's own sum as given.
fn ip_frame(protocol: u8, segment: &[u8]) -> Vec<u8> {
    let mut f = MAC.to_vec();
    f.extend_from_slice(&[0x02, 0, 0, 0, 0, 1, 0x08, 0x00]);
    let total = (20 + segment.len()) as u16;
    f.extend_from_slice(&[0x45, 0]);
    f.extend_from_slice(&total.to_be_bytes());
    f.extend_from_slice(&[0x12, 0x34, 0, 0, 64, protocol, 0, 0, 10, 0, 2, 2, 10, 0, 2, 15]);
    let ip = sum(&f[14..34]);
    f[24..26].copy_from_slice(&ip.to_be_bytes());
    f.extend_from_slice(segment);
    f
}

/// The pseudo-header's sum, folded and not inverted (what the stack
/// leaves in the field for the card); `length` 0 for a segment to cut.
fn pseudo(protocol: u8, length: usize) -> [u8; 2] {
    let mut bytes = std::vec![10, 0, 2, 2, 10, 0, 2, 15, 0, protocol];
    bytes.extend_from_slice(&(length as u16).to_be_bytes());
    (!sum(&bytes)).to_be_bytes()
}

#[test]
fn the_card_finishes_a_checksum() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    let mut udp = std::vec![0x13, 0x88, 0, 53, 0, 18, 0, 0];
    udp.extend_from_slice(b"ten bytes!");
    udp[6..8].copy_from_slice(&pseudo(17, 18));
    let frame = ip_frame(17, &udp);
    assert_eq!(sums_right(&frame), Some(false), "as the stack leaves it");
    assert!(card.send_offloaded(&frame, Offload { checksum_start: 34, checksum_offset: 6, segment: 0 }));
    sim.0.borrow_mut().transmit();
    let s = sim.0.borrow();
    assert_eq!(s.wire.len(), 1);
    assert_eq!(sums_right(&s.wire[0][..frame.len()]), Some(true));
    drop(s);
    // A segment to cut up, before the driver said there may be: refused.
    assert!(!card.send_offloaded(&frame, Offload { checksum_start: 34, checksum_offset: 16, segment: 1460 }));
}

#[test]
fn a_short_frame_is_summed_here_and_padded() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    // A SYN with its MSS option: 24 bytes of TCP, a frame of 58.
    let mut tcp = std::vec![0xC0, 0x00, 0, 80, 0, 0, 0x10, 0, 0, 0, 0, 0, 0x60, 0x02, 0x20, 0, 0, 0, 0, 0, 2, 4, 0x05, 0xB4];
    tcp[16..18].copy_from_slice(&pseudo(6, 24));
    let frame = ip_frame(6, &tcp);
    assert_eq!(frame.len(), 58);
    assert!(card.send_offloaded(&frame, Offload { checksum_start: 34, checksum_offset: 16, segment: 0 }));
    sim.0.borrow_mut().transmit();
    let s = sim.0.borrow();
    assert_eq!(s.wire[0].len(), WIRE_MIN);
    assert_eq!(sums_right(&s.wire[0]), Some(true));
    // Sent the ordinary way: no context descriptor for it.
    assert_eq!(s.context, [0; 16]);
}

#[test]
fn the_card_cuts_a_segment_into_frames() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.allow_segments();
    // A TCP header (20 bytes, ACK and PSH and FIN), then 5000 bytes.
    let mut tcp = std::vec![0xC0, 0x00, 0, 80, 0, 0, 0x10, 0, 0, 0, 0, 1, 0x50, 0x19, 0x20, 0, 0, 0, 0, 0];
    tcp.extend((0..5000u32).map(|n| (n * 13) as u8));
    tcp[16..18].copy_from_slice(&pseudo(6, 0));
    let frame = ip_frame(6, &tcp);
    assert_eq!(frame.len(), 54 + 5000);
    assert!(card.send_offloaded(&frame, Offload { checksum_start: 34, checksum_offset: 16, segment: 1460 }));
    sim.0.borrow_mut().transmit();
    let s = sim.0.borrow();
    // 1460, 1460, 1460 and 620 bytes of data, each frame whole and right.
    assert_eq!(s.wire.iter().map(|f| f.len() - 54).collect::<Vec<_>>(), [1460, 1460, 1460, 620]);
    let mut data = Vec::new();
    for (n, f) in s.wire.iter().enumerate() {
        assert_eq!(sums_right(f), Some(true), "frame {n}");
        let sequence = u32::from_be_bytes(f[38..42].try_into().unwrap());
        assert_eq!(sequence, 0x1000 + (n as u32) * 1460);
        let fin_psh = f[47] & 0x09;
        assert_eq!(fin_psh, if n == 3 { 0x09 } else { 0 }, "FIN and PSH on the last only");
        data.extend_from_slice(&f[54..]);
    }
    assert_eq!(data, tcp[20..]);
    drop(s);
    // Room for the longest is kept: with fewer descriptors free than it
    // takes, the ring is full.
    sim.0.borrow_mut().hold_transmit = true;
    assert!(!card.transmit_full());
    let big = ip_frame(6, &std::vec![0u8; SEGMENTED_MAX - 34]);
    let mut sent = 0;
    while !card.transmit_full() {
        let mut segment = big.clone();
        segment[46] = 0x50;
        assert!(card.send_offloaded(&segment, Offload { checksum_start: 34, checksum_offset: 16, segment: 1460 }));
        sent += 1;
    }
    // (TX_DESCRIPTORS - 1) free at first: as many longest frames as fit.
    assert_eq!(sent, (TX_DESCRIPTORS - 1) / MOST_PER_FRAME, "as many longest frames as fit, and then not another");
}

#[test]
fn a_hint_that_does_not_fit_its_frame_is_refused_not_a_panic() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.allow_segments();
    let tcp = |data: usize| {
        let mut tcp = std::vec![0xC0, 0x00, 0, 80, 0, 0, 0x10, 0, 0, 0, 0, 1, 0x50, 0x10, 0x20, 0, 0, 0, 0, 0];
        tcp.extend((0..data).map(|n| n as u8));
        ip_frame(6, &tcp)
    };
    // A segment hinted as UDP's sum (at 6) on a frame that ends 8 bytes
    // past `checksum_start`: its TCP header's length byte (start + 12) is
    // past the end.
    let short = &tcp(0)[..34 + 8];
    assert!(!card.send_offloaded(short, Offload { checksum_start: 34, checksum_offset: 6, segment: 1460 }));
    // A segment whose sum is not TCP's: refused, whatever its length.
    assert!(!card.send_offloaded(&tcp(3000), Offload { checksum_start: 34, checksum_offset: 6, segment: 1460 }));
    // A TCP header that says it is longer than the frame.
    let mut long = tcp(0);
    long[46] = 0xF0;
    assert!(!card.send_offloaded(&long, Offload { checksum_start: 34, checksum_offset: 16, segment: 1460 }));
    // Headers past 255 bytes (HDRLEN is a byte): `checksum_start` 220 and
    // a 60-byte TCP header.
    let mut far = std::vec![0u8; 220 + 60 + 2000];
    far[12..14].copy_from_slice(&[0x08, 0x00]);
    far[14] = 0x45;
    far[220 + 12] = 0xF0;
    assert!(!card.send_offloaded(&far, Offload { checksum_start: 220, checksum_offset: 16, segment: 1460 }));
    // A sum's place past 255 (TUCSO is a byte), not segmenting.
    assert!(!card.send_offloaded(&far[..1000], Offload { checksum_start: 250, checksum_offset: 16, segment: 0 }));
    // Nothing went to the card.
    sim.0.borrow_mut().transmit();
    assert!(sim.0.borrow().wire.is_empty());
    // And a right one still goes.
    assert!(card.send_offloaded(&tcp(3000), Offload { checksum_start: 34, checksum_offset: 16, segment: 1460 }));
}

#[test]
fn what_the_card_checked_is_said() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    let mut udp = std::vec![0, 53, 0x13, 0x88, 0, 12, 0, 0, 1, 2, 3, 4];
    let mut pseudo_and = std::vec![10, 0, 2, 2, 10, 0, 2, 15, 0, 17, 0, 12];
    pseudo_and.extend_from_slice(&udp);
    udp[6..8].copy_from_slice(&sum(&pseudo_and).to_be_bytes());
    let good = ip_frame(17, &udp);
    let mut bad = good.clone();
    *bad.last_mut().unwrap() ^= 0xFF;
    sim.0.borrow_mut().arrive(&good);
    sim.0.borrow_mut().arrive(&bad);
    sim.0.borrow_mut().arrive(&frame(MAC, 60, 1));
    let mut seen = Vec::new();
    card.receive(|frame, checked| seen.push((frame.map(<[u8]>::to_vec), checked)));
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0], (Some(good.clone()), true), "checked, and right");
    assert_eq!(seen[1], (Some(bad.clone()), false), "a wrong sum: passed on, not checked - the stack sums it again");
    assert_eq!(seen[2].1, false, "not IP: not checked");
}

#[test]
fn too_little_or_misaligned_dma_memory_is_refused() {
    let sim = sim();
    let base = sim.0.borrow_mut().memory.as_mut_ptr();
    // SAFETY: the simulator's memory, as in `start`; the card is refused
    // before it would touch it.
    let short = unsafe { Dma::new(base, PHYSICAL, layout::NEEDED - 1) };
    assert!(Card::start(sim.clone(), short).is_err());
    // SAFETY: as above.
    let odd = unsafe { Dma::new(base, PHYSICAL + 8, layout::NEEDED) };
    assert!(Card::start(sim.clone(), odd).is_err());
}

#[test]
fn a_short_frame_whose_checksum_would_fall_outside_it_is_not_sent() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    let frame = frame(MAC, 40, 1);
    assert!(!card.send_offloaded(&frame, Offload { checksum_start: 34, checksum_offset: 6, segment: 0 }));
}

#[test]
fn msix_routes_each_cause_to_its_vector_as_linux_does() {
    // Linux's layout for vectors 0, 1, 2: 0x8 | 0x9 << 8 | 0xA << 16,
    // and bit 31.
    assert_eq!(reg::msix::ivar(0, 1, 2), 0x800A_0908);
    // All on one vector: the fallback with a single line.
    assert_eq!(reg::msix::ivar(0, 0, 0), 0x8008_0808);
    let sim = sim();
    let mut card = start(&sim).unwrap();
    sim.0.borrow_mut().registers.insert(reg::msix::CTRL_EXT, reg::msix::CTRL_EXT_IAME | 0x40);
    card.enable_msix(0, 1, 2);
    let s = sim.0.borrow();
    assert_eq!(s.register(reg::msix::IVAR), 0x800A_0908);
    assert_ne!(s.register(reg::msix::RFCTL) & reg::msix::RFCTL_ACK_DIS, 0);
    // IAME cleared, PBA_CLR and EIAME set, the rest kept.
    assert_eq!(s.register(reg::msix::CTRL_EXT), 0x40 | reg::msix::CTRL_EXT_PBA_CLR | reg::msix::CTRL_EXT_EIAME);
    assert_eq!(s.register(reg::msix::EIAC), reg::msix::RXQ0 | reg::msix::TXQ0);
    let mask = reg::msix::RXQ0 | reg::msix::TXQ0 | reg::msix::OTHER | reg::msix::OTHER_CAUSES;
    assert_eq!(s.register(reg::IMS), mask);
    drop(s);
    // A message masked its causes (EIAME): seen, they are let again.
    sim.0.borrow_mut().registers.insert(reg::IMS, 0);
    sim.0.borrow_mut().registers.insert(reg::ICR, reg::msix::RXQ0);
    assert_eq!(card.interrupt_seen(), reg::msix::RXQ0);
    assert_eq!(sim.0.borrow().register(reg::IMS), mask);
}

#[test]
#[should_panic(expected = "an MSI-X vector the 82574L does not have")]
fn msix_refuses_a_vector_past_the_table() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.enable_msix(0, 1, 5);
}

#[test]
fn without_msix_an_interrupt_seen_changes_no_mask() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.enable_interrupts();
    sim.0.borrow_mut().registers.insert(reg::IMS, 0x4);
    let _ = card.interrupt_seen();
    assert_eq!(sim.0.borrow().register(reg::IMS), 0x4, "MSI and the 82540's path unchanged");
}

#[test]
fn a_card_quiesced_takes_no_frame_and_raises_nothing() {
    // K83 (m7-power-1): before D3hot - no interrupt left on, receiving
    // and sending off, the other bits of both kept.
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.enable_interrupts();
    assert_ne!(sim.0.borrow().register(reg::IMS), 0);
    let (rctl, tctl) = (sim.0.borrow().register(reg::RCTL), sim.0.borrow().register(reg::TCTL));
    assert!(rctl & reg::RCTL_EN != 0 && tctl & reg::TCTL_EN != 0);
    card.quiesce();
    let s = sim.0.borrow();
    assert_eq!(s.register(reg::IMS), 0, "every interrupt masked");
    assert_eq!(s.register(reg::RCTL), rctl & !reg::RCTL_EN, "receiving off, the rest kept");
    assert_eq!(s.register(reg::TCTL), tctl & !reg::TCTL_EN, "sending off, the rest kept");
}

#[test]
fn a_card_woken_from_d3hot_is_set_up_again_with_the_same_memory() {
    // K83 (big-pm-1): runtime power management. The driver lets the card
    // sleep only with nothing left to send; out of D3hot it was reset (the
    // simulator's reset stands for it), and `wake` sets it up again.
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.allow_segments();
    sim.0.borrow_mut().hold_transmit = true;
    assert!(card.send(&frame([0xFF; 6], 60, 1)));
    assert!(!card.idle(), "a frame still held by the card: not idle");
    sim.0.borrow_mut().hold_transmit = false;
    sim.0.borrow_mut().transmit();
    assert!(card.idle(), "all sent: idle");
    for n in 0..3u8 {
        sim.0.borrow_mut().arrive(&frame(MAC, 60, n));
    }
    assert_eq!(received(&mut card).len(), 3);
    card.enable_interrupts();
    card.quiesce();
    sim.0.borrow_mut().reset();
    sim.0.borrow_mut().reset_until = None;
    card.wake().unwrap();
    {
        let s = sim.0.borrow();
        assert_eq!(s.resets, 3, "start's reset, D3hot's, and wake's own");
        assert!(s.register(reg::RCTL) & reg::RCTL_EN != 0 && s.register(reg::TCTL) & reg::TCTL_EN != 0, "receiving and sending again");
        assert_eq!(s.register(reg::IMS), 0, "interrupts off until the driver gives them");
        assert_eq!(s.register(reg::RDT), (RX_DESCRIPTORS - 1) as u32, "the receive ring the card's again");
    }
    // Frames both ways, from the rings' starts.
    sim.0.borrow_mut().arrive(&frame(MAC, 60, 42));
    assert_eq!(received(&mut card), std::vec![Some(frame(MAC, 60, 42))]);
    assert!(card.send(&frame([0xFF; 6], 60, 43)));
    assert_eq!(sim.0.borrow().wire.last().unwrap()[14], 43);
    assert_eq!(sim.0.borrow().register(reg::TDT), 1, "the transmit ring from its start");
    assert!(card.idle());
}

#[test]
fn a_card_that_wakes_as_another_is_refused() {
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.quiesce();
    sim.0.borrow_mut().eeprom = Some([0x52, 0x54, 0, 0x12, 0x34, 0x99]);
    assert_eq!(card.wake(), Err("the card woke with another Ethernet address"));
    sim.0.borrow_mut().eeprom = None;
    assert!(card.wake().is_err(), "no address at all");
}

#[test]
fn interrupts_are_throttled_as_linux_does_and_by_the_option() {
    // K246 (big-pm-1): ITR in 256 ns units, Linux's 1000000000 / (rate * 256).
    assert_eq!(throttle_interval(0), 0, "no limit");
    assert_eq!(throttle_interval(THROTTLE_DEFAULT), 195);
    assert_eq!(throttle_interval(8000), 488);
    assert_eq!(throttle_interval(1), 0xFFFF, "the register's 16 bits at most");
    assert_eq!(throttle_interval(3_906_250), 1);
    assert_eq!(throttle_interval(u32::MAX), 1, "never 0 (which is no limit) for a limit");
    assert_eq!(throttle_option(""), Ok(None));
    assert_eq!(throttle_option("e1000.itr=8000"), Ok(Some(8000)));
    assert_eq!(throttle_option("e1000.itr=8000 e1000.itr=off"), Ok(Some(0)), "the last counts");
    assert_eq!(throttle_option("e1000.itr=0 e1000.itr=3000"), Ok(Some(3000)));
    assert_eq!(throttle_option("e1000.itr=4000000"), Ok(Some(0)), "past what the register can say: no limit");
    assert_eq!(throttle_option("e1000.itr=fast"), Err("fast"));
    assert_eq!(throttle_option("nvme.itr=5 e1000.idle=3"), Ok(None));

    let sim = sim();
    let mut card = start(&sim).unwrap();
    assert_eq!(card.moderate(THROTTLE_DEFAULT), 195);
    assert_eq!(sim.0.borrow().register(reg::ITR), 195);
    assert_eq!(sim.0.borrow().register(reg::msix::eitr(0)), 0, "no EITR without MSI-X");
    card.enable_msix(0, 1, 2);
    card.moderate(8000);
    let s = sim.0.borrow();
    assert_eq!(s.register(reg::ITR), 488);
    for entry in 0..reg::msix::ENTRIES {
        assert_eq!(s.register(reg::msix::eitr(entry)), 488, "entry {entry}'s EITR");
    }
    assert_eq!(reg::msix::eitr(4), 0x00F8);
}

#[test]
fn batched_sends_tell_the_card_once_a_batch() {
    // net-fast-1: with batch_sends, TDT is written by kick, by a full
    // ring, or every TELL_AFTER frames - never left unwritten.
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.batch_sends();
    for n in 0..5u8 {
        assert!(card.send(&frame([0xFF; 6], 60, n)));
    }
    assert!(sim.0.borrow().wire.is_empty(), "not told yet");
    assert_eq!(sim.0.borrow().register(reg::TDT), 0);
    card.kick();
    assert_eq!(sim.0.borrow().wire.len(), 5, "told once, all five sent");
    assert_eq!(sim.0.borrow().register(reg::TDT), 5);
    card.kick();
    assert_eq!(sim.0.borrow().wire.len(), 5, "nothing more to tell");
    // TELL_AFTER frames: told without a kick.
    for n in 0..TELL_AFTER {
        assert!(card.send(&frame([0xFF; 6], 60, n as u8)));
    }
    assert_eq!(sim.0.borrow().wire.len(), 5 + TELL_AFTER);
    // A full ring: told before it says so.
    sim.0.borrow_mut().hold_transmit = true;
    let mut more = 0;
    while !card.transmit_full() {
        assert!(card.send(&frame([0xFF; 6], 60, 7)));
        more += 1;
    }
    assert_eq!(sim.0.borrow().register(reg::TDT) as usize, (5 + TELL_AFTER + more) % TX_DESCRIPTORS, "every frame told");
    sim.0.borrow_mut().hold_transmit = false;
    sim.0.borrow_mut().transmit();
    assert_eq!(sim.0.borrow().wire.len(), 5 + TELL_AFTER + more);
    // Not asked for: told of each, as before.
    let sim = self::sim();
    let mut card = start(&sim).unwrap();
    assert!(card.send(&frame([0xFF; 6], 60, 1)));
    assert_eq!(sim.0.borrow().wire.len(), 1);
}

#[test]
fn the_receive_tail_is_written_once_a_look() {
    // net-fast-1: one RDT write for every frame taken in one call, to
    // the last descriptor given back.
    let sim = sim();
    let mut card = start(&sim).unwrap();
    let writes = sim.0.borrow().rdt_writes;
    for n in 0..20u8 {
        sim.0.borrow_mut().arrive(&frame(MAC, 100, n));
    }
    assert_eq!(received(&mut card).len(), 20);
    assert_eq!(sim.0.borrow().rdt_writes, writes + 1);
    assert_eq!(sim.0.borrow().register(reg::RDT), 19);
    assert!(received(&mut card).is_empty());
    assert_eq!(sim.0.borrow().rdt_writes, writes + 1, "nothing taken, nothing written");
}

#[test]
fn receive_buffers_are_given_back_in_batches_when_asked() {
    // net-fast-1, `give_back_in_batches`: RDT written once RX_TELL_AFTER
    // buffers are untold, to the last given back - never more held back.
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.give_back_in_batches();
    let writes = sim.0.borrow().rdt_writes;
    let tail = sim.0.borrow().register(reg::RDT);
    let mut sent = 0u8;
    for _ in 0..RX_TELL_AFTER - 1 {
        sim.0.borrow_mut().arrive(&frame(MAC, 100, sent));
        sent += 1;
        assert_eq!(received(&mut card).len(), 1);
    }
    assert_eq!(sim.0.borrow().rdt_writes, writes, "fewer than RX_TELL_AFTER: not yet");
    assert_eq!(sim.0.borrow().register(reg::RDT), tail);
    sim.0.borrow_mut().arrive(&frame(MAC, 100, sent));
    assert_eq!(received(&mut card).len(), 1);
    assert_eq!(sim.0.borrow().rdt_writes, writes + 1);
    assert_eq!(sim.0.borrow().register(reg::RDT) as usize, RX_TELL_AFTER - 1);
    // A whole ring's worth, round its end, all arrive: the card is never
    // short of more than RX_TELL_AFTER buffers.
    for n in 0..3 * RX_DESCRIPTORS {
        sim.0.borrow_mut().arrive(&frame(MAC, 100, n as u8));
        assert_eq!(received(&mut card).len(), 1, "frame {n}");
    }
}

#[test]
fn a_queue_vector_is_answered_without_reading_its_cause() {
    // net-fast-1: on an MSI-X vector of the queues alone, ICR is not
    // read (EIAC cleared those causes); the mask is let again. Without
    // MSI-X it is the ordinary answer.
    let sim = sim();
    let mut card = start(&sim).unwrap();
    card.enable_msix(0, 1, 2);
    let mask = sim.0.borrow().register(reg::IMS);
    sim.0.borrow_mut().registers.insert(reg::IMS, 0);
    sim.0.borrow_mut().registers.insert(reg::ICR, reg::msix::OTHER);
    card.queue_interrupt_seen();
    assert_eq!(sim.0.borrow().register(reg::IMS), mask);
    assert_eq!(sim.0.borrow().register(reg::ICR), reg::msix::OTHER, "not read: the other vector's cause is left for it");
    let sim = self::sim();
    let mut card = start(&sim).unwrap();
    card.enable_interrupts();
    sim.0.borrow_mut().registers.insert(reg::ICR, reg::INT_RXT0);
    card.queue_interrupt_seen();
    assert_eq!(sim.0.borrow().register(reg::ICR), 0, "MSI: read, as before");
}
