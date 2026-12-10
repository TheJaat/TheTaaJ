//! CDC-NCM (usbnet-2): an NCM adapter's descriptors found, its NTB
//! parameters checked, blocks it sends checked whole - every offset and
//! length in them - and blocks sent to it laid out as it asks; then all
//! of it fuzzed.

use super::net::Random;
use super::sim::make::{ncm_config, ntb_answer};
use super::sim::{make, Sim};
use super::start;
use crate::device;
use crate::net::*;
use crate::xhci::{self, Controller, Event};
use std::vec::Vec;

fn frame(length: usize, seed: u8) -> Vec<u8> {
    (0..length).map(|n| (n as u8).wrapping_mul(29).wrapping_add(seed)).collect()
}

/// A block as a device builds one: the header, then each table at its
/// offset with its entries, then frames where `frames` puts them.
struct Block {
    bytes: Vec<u8>,
}

impl Block {
    fn new(length: usize, first_table: u16) -> Block {
        let mut bytes = std::vec![0u8; length];
        bytes[0..4].copy_from_slice(b"NCMH");
        bytes[4..6].copy_from_slice(&12u16.to_le_bytes());
        bytes[6..8].copy_from_slice(&5u16.to_le_bytes());
        bytes[8..10].copy_from_slice(&(length as u16).to_le_bytes());
        bytes[10..12].copy_from_slice(&first_table.to_le_bytes());
        Block { bytes }
    }
    fn u16(&mut self, at: usize, v: u16) {
        self.bytes[at..at + 2].copy_from_slice(&v.to_le_bytes());
    }
    /// A table at `at`: entries `entries` (offset, length), then (0, 0),
    /// the next table `next`. At least 16 bytes long (NCM10 3.3.1: an
    /// empty one has two (0, 0)s).
    fn table(&mut self, at: usize, next: u16, entries: &[(u16, u16)]) {
        let length = (8 + 4 * (entries.len() + 1)).max(16);
        self.bytes[at..at + 4].copy_from_slice(b"NCM0");
        self.u16(at + 4, length as u16);
        self.u16(at + 6, next);
        for (n, &(o, l)) in entries.iter().enumerate() {
            self.u16(at + 8 + 4 * n, o);
            self.u16(at + 10 + 4 * n, l);
        }
        self.u16(at + 8 + 4 * entries.len(), 0);
        self.u16(at + 10 + 4 * entries.len(), 0);
    }
    fn frame(&mut self, at: usize, f: &[u8]) {
        self.bytes[at..at + f.len()].copy_from_slice(f);
    }
}

/// A good block: two tables (at 12 and at 400), three frames - two in
/// the first, one in the second.
fn good() -> (Vec<u8>, [Vec<u8>; 3]) {
    let frames = [frame(60, 1), frame(100, 2), frame(1514, 3)];
    let mut b = Block::new(2200, 12);
    b.table(12, 400, &[(100, 60), (200, 100)]);
    b.table(400, 0, &[(500, 1514)]);
    b.frame(100, &frames[0]);
    b.frame(200, &frames[1]);
    b.frame(500, &frames[2]);
    (b.bytes, frames)
}

/// The blocks that came in, gathered and checked as usbnet does - each
/// piece's endpoint asked again, as usb does: each block's frames, or
/// why it was dropped.
fn received(controller: &mut Controller<Sim>, network: &device::Network, slot: u8, gatherer: &mut Gatherer) -> Vec<Result<Vec<Vec<u8>>, &'static str>> {
    let mut out = Vec::new();
    while let Some(event) = controller.next_event() {
        let Event::Transfer { slot: from, endpoint, code, remaining, .. } = event else { continue };
        assert_eq!(from, slot);
        if endpoint != network.in_dci {
            continue;
        }
        let made = if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            let moved = PIECE - (remaining as usize).min(PIECE);
            let data = controller.endpoint_data(slot, endpoint, moved).to_vec();
            gatherer.piece(&data)
        } else {
            gatherer.lost()
        };
        match made {
            Gathered::Block(block) => out.push(match ntb16(block) {
                Ok(ntb) => Ok((0..ntb.len()).map(|n| ntb.frame(block, n).unwrap().to_vec()).collect()),
                Err(_) => Err("malformed"),
            }),
            Gathered::Dropped(_) => out.push(Err("dropped")),
            Gathered::More => {}
        }
        controller.queue_in(slot, endpoint, PIECE).unwrap();
    }
    out
}

/// A phone offering ECM and NCM: NCM's configuration is taken; its NTB
/// parameters asked for while its data interface is off; 16-bit blocks
/// asked for (it offers 32-bit too); its largest IN block (16 KiB) cut
/// to this driver's, in SET_NTB_INPUT_SIZE's 8-byte form (its NCM
/// descriptor says so); then the data interface on, the filter set.
#[test]
fn a_phone_is_set_up_with_ncm_over_ecm_and_its_blocks_agreed() {
    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::ncm_phone(ntb_answer(3, 16384, 16384, 4, 0, 4)));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).expect("it attaches");
    let network = attached.network.unwrap_or_else(|| panic!("{:?}", attached.storage_problem));
    assert_eq!(network.ecm.protocol, Protocol::Ncm { capabilities: 0x20 });
    assert_eq!(network.address, [0x02, 0x11, 0x22, 0x33, 0x44, 0x55]);
    assert_eq!(network.framing, Framing::Ncm(NtbLayout { in_max: NTB_IN_MAX as u16, out_max: NTB_OUT_MAX as u16, divisor: 4, remainder: 0, alignment: 4 }));
    let s = sim.0.borrow();
    let d = &s.devices[n];
    assert_eq!(d.configured, Some(2), "NCM's configuration, not ECM's");
    let wire = d.network.as_ref().unwrap();
    assert_eq!(wire.ntb_format, Some(0), "16-bit blocks");
    let mut size = (NTB_IN_MAX as u32).to_le_bytes().to_vec();
    size.extend_from_slice(&[0; 4]);
    assert_eq!(wire.input_size.as_deref(), Some(&size[..]));
    assert_eq!(d.settings.get(&1), Some(&1));
    assert_eq!(wire.filter, Some(FILTER));
}

/// One whose NTB parameters are refused, or that will not take this
/// driver's largest block, is not driven - and its data interface never
/// turned on.
#[test]
fn an_ncm_adapter_whose_blocks_cannot_be_agreed_is_not_driven() {
    for (answer, refuses, why) in [
        (ntb_answer(2, 16384, 16384, 4, 0, 4), false, "16-bit"),
        (ntb_answer(1, 1024, 16384, 4, 0, 4), false, "2048"),
        (ntb_answer(1, 16384, 1024, 4, 0, 4), false, "full frame"),
        (ntb_answer(1, 16384, 16384, 4, 0, 4)[..20].to_vec(), false, "cut short"),
        (ntb_answer(1, 16384, 16384, 4, 0, 4), true, "largest NTB"),
    ] {
        let sim = Sim::new(2, 2);
        let mut phone = make::ncm_phone(answer);
        phone.network.as_mut().unwrap().refuses_input_size = refuses;
        let n = sim.plug(1, phone);
        let mut controller = start(&sim).unwrap();
        let attached = device::attach(&mut controller, 1).expect("it attaches");
        assert!(attached.network.is_none());
        let problem = attached.storage_problem.unwrap();
        assert!(problem.contains(why), "{problem} - not {why}");
        assert!(sim.0.borrow().devices[n].settings.values().all(|&v| v == 0), "its data interface was turned on");
    }
}

/// Blocks in: one of two frames, one of exactly the largest set (no
/// short packet after it), a malformed one, then a good one - each
/// gathered whole, the bad one dropped and the next not harmed.
#[test]
fn blocks_come_in_and_a_bad_one_is_dropped_whole() {
    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::ncm_phone(ntb_answer(1, 16384, 16384, 4, 0, 4)));
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let network = attached.network.unwrap();
    let Framing::Ncm(ntb) = network.framing else { panic!("not NCM") };
    let mut gatherer = Gatherer::new(ntb.in_max);

    let (two, frames) = good();
    let mut largest = Block::new(NTB_IN_MAX, 12);
    largest.table(12, 0, &[(64, 1514), (NTB_IN_MAX as u16 - 100, 100)]);
    let big = [frame(1514, 9), frame(100, 8)];
    largest.frame(64, &big[0]);
    largest.frame(NTB_IN_MAX - 100, &big[1]);
    let mut bad = two.clone();
    bad[20] = 4; // the first frame inside the header
    for block in [&two, &largest.bytes, &bad, &two] {
        sim.frame(n, block);
    }
    let got = received(&mut controller, &network, attached.slot, &mut gatherer);
    assert_eq!(got, std::vec![Ok(frames.to_vec()), Ok(big.to_vec()), Err("malformed"), Ok(frames.to_vec())]);
}

/// Blocks out: one frame each, laid out as agreed, read back by the
/// device whole - a zero-length packet after one that fills its last
/// packet.
#[test]
fn blocks_go_out_laid_out_as_agreed() {
    // Divisor 8, remainder 2, alignment 16: the table at 16, the frame
    // at 34.
    let sim = Sim::new(2, 2);
    let n = sim.plug(1, make::ncm_phone(ntb_answer(1, 16384, 34 + 1514, 8, 2, 16)));
    sim.0.borrow_mut().devices[n].network.as_mut().unwrap().out_max = Some(34 + 1514);
    let mut controller = start(&sim).unwrap();
    let attached = device::attach(&mut controller, 1).unwrap();
    let network = attached.network.unwrap();
    let Framing::Ncm(layout) = network.framing else { panic!("not NCM") };
    assert_eq!(network.out_max(), 34 + 1514);
    let mut zeros = 0;
    let mut sent = Vec::new();
    for (sequence, length) in [60usize, 1024 - 34, FRAME_MAX, 100].into_iter().enumerate() {
        let f = frame(length, sequence as u8);
        let mut out = [0u8; NTB_OUT_MAX];
        let n = ntb16_out(&f, &layout, sequence as u16, &mut out).unwrap();
        assert_eq!(controller.bulk_out_frame(attached.slot, network.out_dci, &out[..n], network.zero_length_after(n)), Ok(n));
        zeros += u32::from(network.zero_length_after(n));
        sent.push(out[..n].to_vec());
    }
    // The block of 1024 fills two packets: a zero-length one after it.
    // (None after a block of the largest size: the unit test of
    // ntb_zero_length_after; no full frame lays out to a multiple of 512.)
    assert_eq!(zeros, 1);
    let s = sim.0.borrow();
    let wire = s.devices[n].network.as_ref().unwrap();
    assert_eq!(wire.sent, sent);
    for (block, length) in wire.sent.iter().zip([60, 1024 - 34, FRAME_MAX, 100]) {
        let ntb = ntb16(block).unwrap();
        assert_eq!(ntb.frame(block, 0).unwrap().len(), length);
        assert_eq!(u16::from_le_bytes([block[10], block[11]]), 16);
    }
}

#[test]
fn an_ncm_adapter_is_found_and_needs_its_ncm_descriptor() {
    let c = ncm_config(1, 0x20);
    let found = ecm(&c).unwrap().unwrap();
    assert_eq!(found.protocol, Protocol::Ncm { capabilities: 0x20 });
    assert_eq!((found.control, found.data, found.alternate, found.address_string), (0, 1, 1, 7));
    assert_eq!((found.bulk_in, found.bulk_out), ((0x82, 512), (0x02, 512)));
    // Without its NCM descriptor (made a header descriptor's copy).
    let mut c = ncm_config(1, 0);
    let at = c.windows(3).position(|w| w == [6, 0x24, 0x1A]).unwrap();
    c[at + 2] = 0x00;
    assert_eq!(ecm(&c), Some(Err(Refusal::NoNcmDescriptor)));
    // An ECM adapter is still ECM.
    let mut c = ncm_config(1, 0);
    c[9 + 6] = 0x06;
    assert_eq!(ecm(&c).unwrap().unwrap().protocol, Protocol::Ecm);
}

#[test]
fn ntb_parameters_are_checked_and_odd_alignments_made_ncms_smallest() {
    // A phone's: 16 KiB in, 16 KiB out, divisor 4, alignment 4.
    let setup = ntb_parameters(&ntb_answer(1, 16384, 16384, 4, 0, 4), 0).unwrap();
    assert_eq!(setup.layout, NtbLayout { in_max: NTB_IN_MAX as u16, out_max: NTB_OUT_MAX as u16, divisor: 4, remainder: 0, alignment: 4 });
    assert!(!setup.set_format);
    // Its in block is more than this driver's: told, in 4 bytes - or 8,
    // when its NCM descriptor says so.
    let (data, length) = setup.input_size.unwrap();
    assert_eq!((&data[..4], length), (&(NTB_IN_MAX as u32).to_le_bytes()[..], 4));
    let setup = ntb_parameters(&ntb_answer(3, 16384, 16384, 4, 0, 4), 0x20).unwrap();
    assert_eq!(setup.input_size.unwrap().1, 8);
    assert!(setup.set_format, "32-bit offered too: 16-bit asked for");
    // Its in block exactly NCM's least: taken, nothing to tell.
    let setup = ntb_parameters(&ntb_answer(1, 2048, 2048, 4, 0, 4), 0).unwrap();
    assert_eq!((setup.layout.in_max, setup.input_size), (2048, None));
    // Odd alignments: 4. A remainder past its divisor: 0. A divisor
    // and alignment of 256 are taken.
    let setup = ntb_parameters(&ntb_answer(1, 8192, 8192, 6, 2, 1024), 0).unwrap();
    assert_eq!((setup.layout.divisor, setup.layout.remainder, setup.layout.alignment), (4, 2, 4));
    let setup = ntb_parameters(&ntb_answer(1, 8192, 8192, 8, 9, 0), 0).unwrap();
    assert_eq!((setup.layout.divisor, setup.layout.remainder, setup.layout.alignment), (8, 0, 4));
    let setup = ntb_parameters(&ntb_answer(1, 8192, 8192, 256, 255, 256), 0).unwrap();
    assert_eq!((setup.layout.divisor, setup.layout.remainder, setup.layout.alignment), (256, 255, 256));
    // Refused.
    let refused = |b: &[u8]| match ntb_parameters(b, 0) {
        Err(Refusal::Ntb(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(refused(&ntb_answer(1, 8192, 8192, 4, 0, 4)[..27]).contains("cut short"));
    let mut b = ntb_answer(1, 8192, 8192, 4, 0, 4);
    b[0] = 30;
    assert!(refused(&b).contains("28 bytes"));
    assert!(refused(&ntb_answer(2, 8192, 8192, 4, 0, 4)).contains("16-bit"));
    assert!(refused(&ntb_answer(1, 2047, 8192, 4, 0, 4)).contains("2048"));
    assert!(refused(&ntb_answer(1, 8192, 1500, 4, 0, 4)).contains("full frame"));
    // Just big enough for a full frame laid out: 12 + 16 header and
    // table, the frame at 28.
    assert!(ntb_parameters(&ntb_answer(1, 8192, 28 + 1514, 4, 0, 4), 0).is_ok());
    assert!(ntb_parameters(&ntb_answer(1, 8192, 28 + 1513, 4, 0, 4), 0).is_err());
}

#[test]
fn a_good_block_gives_its_frames_in_order() {
    let (block, frames) = good();
    let ntb = ntb16(&block).unwrap();
    assert_eq!((ntb.sequence, ntb.len()), (5, 3));
    for (n, f) in frames.iter().enumerate() {
        assert_eq!(ntb.frame(&block, n), Some(&f[..]));
    }
    assert_eq!(ntb.frame(&block, 3), None);
    // Bytes after wBlockLength are not looked at.
    let mut longer = block.clone();
    longer.extend_from_slice(&[0xFF; 100]);
    assert_eq!(ntb16(&longer), Ok(ntb));
    // A block with no frames (a table of only (0, 0)s) is one.
    let mut b = Block::new(64, 12);
    b.table(12, 0, &[]);
    assert!(ntb16(&b.bytes).unwrap().is_empty());
}

#[test]
fn every_wrong_offset_and_length_drops_the_block_whole() {
    let (good, _) = good();
    let wrong = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut b = good.clone();
        change(&mut b);
        ntb16(&b).err()
    };
    let put = |b: &mut Vec<u8>, at: usize, v: u16| b[at..at + 2].copy_from_slice(&v.to_le_bytes());
    assert_eq!(ntb16(&good[..11]), Err(Malformed::Short));
    assert_eq!(wrong(&|b| b[3] = b'h'), Some(Malformed::Header));
    assert_eq!(wrong(&|b| b[0..4].copy_from_slice(b"ncmh")), Some(Malformed::Header), "a 32-bit block");
    assert_eq!(wrong(&|b| put(b, 4, 16)), Some(Malformed::Header));
    assert_eq!(wrong(&|b| put(b, 8, 11)), Some(Malformed::BlockLength));
    assert_eq!(wrong(&|b| put(b, 8, 2201)), Some(Malformed::Short), "longer than what came");
    // wBlockLength cutting the last frame: outside.
    assert_eq!(wrong(&|b| put(b, 8, 2000)), Some(Malformed::FrameOutside));
    // The first table: none, unaligned, in the header, past the block.
    assert_eq!(wrong(&|b| put(b, 10, 0)), Some(Malformed::TableIndex));
    assert_eq!(wrong(&|b| put(b, 10, 14)), Some(Malformed::TableIndex));
    assert_eq!(wrong(&|b| put(b, 10, 8)), Some(Malformed::TableIndex));
    assert_eq!(wrong(&|b| put(b, 10, 2196)), Some(Malformed::TableIndex));
    assert_eq!(wrong(&|b| b[15] = b'1'), Some(Malformed::TableSignature), "NCM1: CRCs");
    // A table's length: too short, unaligned, past the block.
    assert_eq!(wrong(&|b| put(b, 16, 12)), Some(Malformed::TableLength));
    assert_eq!(wrong(&|b| put(b, 16, 22)), Some(Malformed::TableLength));
    assert_eq!(wrong(&|b| { put(b, 10, 2188); b[2188..2192].copy_from_slice(b"NCM0"); put(b, 2192, 16) }), Some(Malformed::TableLength));
    // The next table: back to the first (a loop), unaligned, into the
    // first.
    assert_eq!(wrong(&|b| put(b, 400 + 6, 12)), Some(Malformed::Tables));
    assert_eq!(wrong(&|b| put(b, 18, 402)), Some(Malformed::TableIndex));
    assert_eq!(wrong(&|b| { put(b, 18, 16); }), Some(Malformed::TableSignature));
    // No (0, 0): the table's length cut to its two entries.
    assert_eq!(wrong(&|b| put(b, 16, 16)), Some(Malformed::NoEnd));
    // An entry: half zero, frames too short, too long, in the header,
    // past the block, starting in a table.
    assert_eq!(wrong(&|b| put(b, 20, 0)), Some(Malformed::HalfEntry));
    assert_eq!(wrong(&|b| put(b, 22, 0)), Some(Malformed::HalfEntry));
    assert_eq!(wrong(&|b| put(b, 22, 13)), Some(Malformed::FrameLength));
    assert_eq!(wrong(&|b| put(b, 22, 1515)), Some(Malformed::FrameLength));
    assert_eq!(wrong(&|b| put(b, 20, 4)), Some(Malformed::FrameOutside));
    assert_eq!(wrong(&|b| put(b, 20, 2190)), Some(Malformed::FrameOutside));
    assert_eq!(wrong(&|b| put(b, 20, 404)), Some(Malformed::FrameOutside));
    assert_eq!(wrong(&|b| put(b, 20, 390)), Some(Malformed::FrameOutside), "running into a table");
    // More tables than NDPS_MAX: a chain of empty ones.
    let mut b = Block::new(400, 12);
    for n in 0..9 {
        let at = 12 + 16 * n;
        b.table(at, if n < 8 { (at + 16) as u16 } else { 0 }, &[]);
    }
    assert_eq!(ntb16(&b.bytes), Err(Malformed::Tables));
    // Tables that overlap.
    let mut b = Block::new(400, 12);
    b.table(12, 20, &[]);
    b.table(20, 0, &[]);
    b.u16(16, 16);
    assert!(ntb16(&b.bytes).is_err());
    // More frames than DATAGRAMS_MAX.
    let entries: Vec<(u16, u16)> = (0..=DATAGRAMS_MAX).map(|_| (300, 14)).collect();
    let mut b = Block::new(400, 12);
    b.table(12, 0, &entries);
    assert_eq!(ntb16(&b.bytes), Err(Malformed::TooManyFrames));
}

#[test]
fn blocks_sent_are_laid_out_as_asked_and_read_back() {
    for (divisor, remainder, alignment) in [(4, 0, 4), (4, 2, 4), (8, 6, 16), (256, 255, 256), (32, 0, 128), (16, 14, 8)] {
        let layout = NtbLayout { in_max: 2048, out_max: NTB_OUT_MAX as u16, divisor, remainder, alignment }.checked().unwrap();
        for length in [FRAME_MIN, 60, 511, 512, FRAME_MAX] {
            let f = frame(length, length as u8);
            let mut out = [0u8; NTB_OUT_MAX];
            let n = ntb16_out(&f, &layout, 9, &mut out).unwrap();
            let ntb = ntb16(&out[..n]).unwrap();
            assert_eq!((ntb.sequence, ntb.len()), (9, 1));
            assert_eq!(ntb.frame(&out[..n], 0), Some(&f[..]));
            let table = usize::from(u16::from_le_bytes([out[10], out[11]]));
            let at = usize::from(u16::from_le_bytes([out[table + 8], out[table + 9]]));
            assert_eq!(table % usize::from(alignment), 0);
            assert_eq!(at % usize::from(divisor), usize::from(remainder));
            assert_eq!(n, at + length);
        }
    }
    let layout = NtbLayout { in_max: 2048, out_max: 28 + 1514, divisor: 4, remainder: 0, alignment: 4 }.checked().unwrap();
    let mut out = [0u8; NTB_OUT_MAX];
    assert_eq!(ntb16_out(&frame(1514, 0), &layout, 0, &mut out), Some(1542));
    assert_eq!(ntb16_out(&frame(13, 0), &layout, 0, &mut out), None);
    assert_eq!(ntb16_out(&frame(1515, 0), &layout, 0, &mut out), None);
    // A layout this driver does not make is not one.
    assert_eq!(NtbLayout { in_max: 2048, out_max: 2048, divisor: 4, remainder: 4, alignment: 4 }.checked(), None);
    assert_eq!(NtbLayout { in_max: 2047, out_max: 2048, divisor: 4, remainder: 0, alignment: 4 }.checked(), None);
    assert_eq!(NtbLayout { in_max: 2048, out_max: 2049, divisor: 4, remainder: 0, alignment: 4 }.checked(), None);
    assert_eq!(NtbLayout { in_max: 2048, out_max: 2048, divisor: 12, remainder: 0, alignment: 4 }.checked(), None);
    // The zero-length packet: after a block that fills its packet,
    // unless it is the largest the device takes.
    assert!(ntb_zero_length_after(1024, 512, 2048));
    assert!(!ntb_zero_length_after(2048, 512, 2048));
    assert!(!ntb_zero_length_after(1000, 512, 2048));
}

#[test]
fn blocks_are_gathered_from_pieces_and_end_at_their_largest() {
    let mut g = Gatherer::new(2048);
    assert_eq!(g.piece(&[1; PIECE]), Gathered::More);
    // A block of exactly the largest set ends with no short packet.
    assert_eq!(g.piece(&[2; PIECE]), Gathered::Block(&[[1u8; PIECE], [2; PIECE]].concat()));
    // A short piece ends one.
    assert_eq!(g.piece(&[3; PIECE]), Gathered::More);
    assert_eq!(g.piece(&[4; 10]), Gathered::Block(&[[3u8; PIECE].as_slice(), &[4; 10]].concat()));
    // A zero-length packet alone: nothing.
    assert_eq!(g.piece(&[]), Gathered::More);
    // Past the largest: dropped at its end, never written past it.
    let mut g = Gatherer::new(3000);
    assert_eq!(g.piece(&[5; PIECE]), Gathered::More);
    assert_eq!(g.piece(&[5; PIECE]), Gathered::More);
    assert_eq!(g.piece(&[5; PIECE]), Gathered::More, "3072 > 3000: too long, kept going to its end");
    assert_eq!(g.piece(&[5; 1]), Gathered::Dropped(Thrown::TooLong));
    // A failed transfer drops the block; a piece longer than asked
    // breaks it.
    assert_eq!(g.piece(&[6; PIECE]), Gathered::More);
    assert_eq!(g.lost(), Gathered::Dropped(Thrown::Broken));
    assert_eq!(g.lost(), Gathered::More);
    assert_eq!(g.piece(&[7; PIECE + 1]), Gathered::Dropped(Thrown::Broken));
    // Past NTB_IN_MAX is NTB_IN_MAX.
    let mut g = Gatherer::new(u16::MAX);
    for _ in 0..NTB_IN_MAX / PIECE - 1 {
        assert_eq!(g.piece(&[8; PIECE]), Gathered::More);
    }
    assert!(matches!(g.piece(&[8; PIECE]), Gathered::Block(b) if b.len() == NTB_IN_MAX));
}

/// Fuzzing: blocks mutated from good ones, blocks of noise with a good
/// header, and NTB parameters of noise - nothing panics; a block taken
/// has every frame inside it, FRAME_MIN to FRAME_MAX, past the header,
/// at most DATAGRAMS_MAX; parameters taken make a layout that is one.
#[test]
fn everything_an_ncm_adapter_says_is_fuzzed() {
    let mut r = Random(0x9E37_79B9_7F4A_7C15);
    let (good, _) = good();
    let mut taken = 0;
    let rounds = if cfg!(miri) { 100 } else { 50_000 };
    for round in 0..rounds {
        let block = match round % 3 {
            0 => {
                let mut b = good.clone();
                for _ in 0..1 + r.below(4) {
                    let at = r.below(b.len().min(600));
                    b[at] = r.next() as u8;
                }
                if r.below(4) == 0 {
                    b.truncate(1 + r.below(b.len()));
                }
                b
            }
            1 => {
                // The header and first table's words chosen small, so
                // the walk goes far.
                let length = 12 + r.below(600);
                let mut b: Vec<u8> = (0..length).map(|_| r.next() as u8).collect();
                b[0..4].copy_from_slice(b"NCMH");
                b[4..6].copy_from_slice(&12u16.to_le_bytes());
                b[8..10].copy_from_slice(&((length - r.below(4).min(length - 12)) as u16).to_le_bytes());
                b[10..12].copy_from_slice(&((r.below(length / 4 + 1) * 4) as u16).to_le_bytes());
                for at in (12..length.saturating_sub(4)).step_by(4) {
                    if r.below(3) == 0 {
                        b[at..at + 4].copy_from_slice(b"NCM0");
                    } else if r.below(2) == 0 {
                        let v = (r.below(length + 2)) as u16;
                        b[at..at + 2].copy_from_slice(&v.to_le_bytes());
                    }
                }
                b
            }
            _ => (0..r.below(80)).map(|_| r.next() as u8).collect(),
        };
        if let Ok(ntb) = ntb16(&block) {
            taken += 1;
            let length = usize::from(u16::from_le_bytes([block[8], block[9]]));
            assert!(ntb.len() <= DATAGRAMS_MAX);
            for n in 0..ntb.len() {
                let f = ntb.frame(&block, n).expect("a frame taken is inside the block");
                assert!((FRAME_MIN..=FRAME_MAX).contains(&f.len()));
                let at = f.as_ptr() as usize - block.as_ptr() as usize;
                assert!(at >= 12 && at + f.len() <= length, "{at} {} {length}", f.len());
            }
        }
        let answer: Vec<u8> = (0..r.below(40)).map(|_| r.next() as u8).collect();
        let mut answer = answer;
        if answer.len() >= 2 && r.below(2) == 0 {
            answer[0] = 28;
            answer[1] = 0;
        }
        if let Ok(setup) = ntb_parameters(&answer, r.next() as u8) {
            assert_eq!(setup.layout.checked(), Some(setup.layout));
            let mut out = [0u8; NTB_OUT_MAX];
            let n = ntb16_out(&frame(FRAME_MAX, 1), &setup.layout, 0, &mut out).expect("a full frame fits");
            assert!(ntb16(&out[..n]).is_ok());
        }
    }
    assert!(taken > rounds / 100, "only {taken} blocks taken: the fuzzing is not reaching the frames");
}
