//! Host tests: the tables' shape, the readers' refusals, frames made
//! here bit by bit (an encoder of the syntax, below) read back exactly,
//! and frames cut, changed and made up - refused or read, never a panic.

use crate::adts::{self, Header};
use crate::element::Element;
use crate::huffman::{Book, Malformed};
use crate::ics::{self, Channel, EIGHT_SHORT, ONLY_LONG};
use crate::tables::{self, *};
use crate::{config, Decoder, Error};
use std::vec::Vec;

// ---- making frames ---------------------------------------------------

pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    bits: usize,
}

impl Writer {
    pub(crate) fn new() -> Writer {
        Writer { bytes: Vec::new(), bits: 0 }
    }
    pub(crate) fn put(&mut self, value: u32, n: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (value >> i) & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 0x80 >> (self.bits % 8);
            }
            self.bits += 1;
        }
    }
    fn code(&mut self, table: &[(u32, u8)], index: usize) {
        let (code, length) = table[index];
        self.put(code, u32::from(length));
    }
    pub(crate) fn align(&mut self) {
        while !self.bits.is_multiple_of(8) {
            self.put(0, 1);
        }
    }
}

fn spectral_table(codebook: u8) -> &'static [(u32, u8)] {
    match codebook {
        1 => &BOOK1,
        2 => &BOOK2,
        3 => &BOOK3,
        4 => &BOOK4,
        5 => &BOOK5,
        6 => &BOOK6,
        7 => &BOOK7,
        8 => &BOOK8,
        9 => &BOOK9,
        10 => &BOOK10,
        _ => &BOOK11,
    }
}

/// The largest value a book codes directly (11: up to 8191 by escape).
fn lav(codebook: u8) -> i32 {
    match codebook {
        1..=4 => 1 + i32::from(codebook > 2),
        5 | 6 => 4,
        7 | 8 => 7,
        9 | 10 => 12,
        _ => 8191,
    }
}

/// A channel to encode: long window with these sections (codebook,
/// bands), one scalefactor per band, the quantized values by line.
struct Plan {
    window_sequence: u8,
    grouping: u8,
    max_sfb: u8,
    global_gain: u8,
    /// Per group: (codebook, length in bands).
    sections: Vec<Vec<(u8, usize)>>,
    /// Per group, per band.
    scalefactors: Vec<Vec<i32>>,
    quantized: [i16; 1024],
}

fn put_escape(w: &mut Writer, value: u32) {
    // N ones, a zero, N + 4 bits; value = 2^(N+4) + bits.
    let n = 31 - value.leading_zeros() - 4;
    for _ in 0..n {
        w.put(1, 1);
    }
    w.put(0, 1);
    w.put(value - (1 << (n + 4)), n + 4);
}

fn put_info(w: &mut Writer, p: &Plan) {
    w.put(0, 1);
    w.put(u32::from(p.window_sequence), 2);
    w.put(0, 1);
    if p.window_sequence == EIGHT_SHORT {
        w.put(u32::from(p.max_sfb), 4);
        w.put(u32::from(p.grouping), 7);
    } else {
        w.put(u32::from(p.max_sfb), 6);
        w.put(0, 1);
    }
}

fn group_lengths(p: &Plan) -> Vec<usize> {
    if p.window_sequence != EIGHT_SHORT {
        return std::vec![1];
    }
    let mut g = std::vec![1usize];
    for i in 0..7 {
        if p.grouping & (1 << (6 - i)) != 0 {
            *g.last_mut().unwrap() += 1;
        } else {
            g.push(1);
        }
    }
    g
}

fn put_channel(w: &mut Writer, p: &Plan, rate_index: usize, with_info: bool) {
    let (long, short) = tables::bands(rate_index).unwrap();
    let table = if p.window_sequence == EIGHT_SHORT { short } else { long };
    let range = |sfb: usize| (if sfb == 0 { 0 } else { usize::from(table[sfb - 1]) }, usize::from(table[sfb]));
    w.put(u32::from(p.global_gain), 8);
    if with_info {
        put_info(w, p);
    }
    let (bits, escape) = if p.window_sequence == EIGHT_SHORT { (3, 7) } else { (5, 31) };
    let groups = group_lengths(p);
    let mut codebooks = std::vec![std::vec![0u8; usize::from(p.max_sfb)]; groups.len()];
    for (g, sections) in p.sections.iter().enumerate() {
        let mut k = 0;
        for &(cb, mut len) in sections {
            w.put(u32::from(cb), 4);
            codebooks[g][k..k + len].fill(cb);
            k += len;
            while len >= escape {
                w.put(escape as u32, bits);
                len -= escape;
            }
            w.put(len as u32, bits);
        }
        assert_eq!(k, usize::from(p.max_sfb));
    }
    let mut scale = i32::from(p.global_gain);
    for (g, cbs) in codebooks.iter().enumerate() {
        for (sfb, &cb) in cbs.iter().enumerate() {
            if cb != 0 {
                let sf = p.scalefactors[g][sfb];
                w.code(&SCALEFACTOR, (sf - scale + 60) as usize);
                scale = sf;
            }
        }
    }
    w.put(0, 3); // no pulses, TNS or gain control
    let mut window = 0;
    for (g, cbs) in codebooks.iter().enumerate() {
        for (sfb, &cb) in cbs.iter().enumerate() {
            if cb == 0 {
                continue;
            }
            let (start, end) = range(sfb);
            for wi in window..window + groups[g] {
                let base = if p.window_sequence == EIGHT_SHORT { wi * 128 } else { 0 };
                let (dim, signed, radix, offset) = match cb {
                    1 | 2 => (4, true, 3, 1),
                    3 | 4 => (4, false, 3, 0),
                    5 | 6 => (2, true, 9, 4),
                    7 | 8 => (2, false, 8, 0),
                    9 | 10 => (2, false, 13, 0),
                    _ => (2, false, 17, 0),
                };
                let mut k = start;
                while k < end {
                    let vals: Vec<i32> = (0..dim).map(|i| i32::from(p.quantized[base + k + i])).collect();
                    let mut index = 0usize;
                    for &v in &vals {
                        let coded = if signed { v + offset } else { v.abs().min(if cb == 11 { 16 } else { i32::MAX }) };
                        index = index * radix + coded as usize;
                    }
                    w.code(spectral_table(cb), index);
                    if !signed {
                        for &v in &vals {
                            if v != 0 {
                                w.put(u32::from(v < 0), 1);
                            }
                        }
                        if cb == 11 {
                            for &v in &vals {
                                if v.abs() >= 16 {
                                    put_escape(w, v.unsigned_abs());
                                }
                            }
                        }
                    }
                    k += dim;
                }
            }
        }
        window += groups[g];
    }
}

fn adts_header(length: usize, rate_index: u32, channels: u32) -> Vec<u8> {
    let mut w = Writer::new();
    w.put(0xFFF, 12);
    w.put(0, 1); // MPEG-4
    w.put(0, 2);
    w.put(1, 1); // no CRC
    w.put(1, 2); // LC
    w.put(rate_index, 4);
    w.put(0, 1);
    w.put(channels, 3);
    w.put(0, 4);
    w.put(length as u32, 13);
    w.put(0x7FF, 11);
    w.put(0, 2);
    w.bytes
}

/// A whole ADTS frame around a raw data block written by `body`.
fn frame(rate_index: u32, channels: u32, body: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::new();
    body(&mut w);
    w.put(7, 3); // ID_END
    w.align();
    let mut out = adts_header(7 + w.bytes.len(), rate_index, channels);
    out.extend_from_slice(&w.bytes);
    out
}

fn single(rate_index: u32, plan: &Plan) -> Vec<u8> {
    frame(rate_index, 1, |w| {
        w.put(0, 3); // ID_SCE
        w.put(0, 4);
        put_channel(w, plan, rate_index as usize, true);
    })
}

fn the_channel(f: &crate::Frame) -> &Channel {
    match &f.blocks[0][0] {
        Element::Single { channel, .. } => channel,
        e => panic!("not a single channel: {e:?}"),
    }
}

pub(crate) struct Rng(pub(crate) u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ---- the tables ------------------------------------------------------

type Table = &'static [(u32, u8)];

fn all_books() -> Vec<(&'static str, Table, usize)> {
    std::vec![
        ("scalefactor", &SCALEFACTOR[..], 121),
        ("1", &BOOK1[..], 81),
        ("2", &BOOK2[..], 81),
        ("3", &BOOK3[..], 81),
        ("4", &BOOK4[..], 81),
        ("5", &BOOK5[..], 81),
        ("6", &BOOK6[..], 81),
        ("7", &BOOK7[..], 64),
        ("8", &BOOK8[..], 64),
        ("9", &BOOK9[..], 169),
        ("10", &BOOK10[..], 169),
        ("11", &BOOK11[..], 289),
    ]
}

#[test]
fn every_codebook_is_a_complete_prefix_code_of_the_standards_size() {
    for (name, table, size) in all_books() {
        assert_eq!(table.len(), size, "book {name}");
        // Kraft's sum, exactly: the sum of 2^-length is 1.
        let kraft: u64 = table.iter().map(|&(_, l)| 1u64 << (32 - l)).sum();
        assert_eq!(kraft, 1u64 << 32, "book {name}: not complete");
        assert!(Book::new(table).is_ok(), "book {name}");
        for (i, &(c, l)) in table.iter().enumerate() {
            for &(c2, l2) in &table[i + 1..] {
                let (short, long, ls, ll) = if l <= l2 { (c, c2, l, l2) } else { (c2, c, l2, l) };
                assert!(long >> (ll - ls) != short, "book {name}: a codeword starts another");
            }
        }
    }
}

#[test]
fn codewords_are_the_standards() {
    // Spot values from the printed tables (4.A.2's first rows, and the
    // one-bit codewords of the books that have one).
    assert_eq!(BOOK1[0], (0x7f8, 11));
    assert_eq!(BOOK1[40], (0x0, 1)); // (0, 0, 0, 0)
    assert_eq!(BOOK2[40], (0x0, 3));
    assert_eq!(BOOK3[0], (0x0, 1));
    assert_eq!(BOOK5[40], (0x0, 1)); // (0, 0)
    assert_eq!(BOOK7[0], (0x0, 1));
    assert_eq!(SCALEFACTOR[60], (0x0, 1)); // no change
    assert_eq!(SCALEFACTOR[0], (0x3ffe8, 18));
    assert_eq!(SCALEFACTOR.iter().map(|&(_, l)| l).max(), Some(19));
}

#[test]
fn a_broken_table_is_refused() {
    // One codeword lost: incomplete.
    assert_eq!(Book::new(&BOOK1[1..]).err(), Some(Malformed::Incomplete));
    // A codeword repeated: not prefix-free.
    let mut t = BOOK1.to_vec();
    t[1] = t[0];
    assert!(matches!(Book::new(&t), Err(Malformed::NotPrefixFree(_))));
    // Wider than its length.
    assert_eq!(Book::new(&[(2, 1), (0, 1)]).err(), Some(Malformed::BadCode(0)));
}

#[test]
fn the_band_tables_rise_to_the_window_with_the_standards_counts() {
    let counts = [(41, 12), (41, 12), (47, 12), (49, 14), (49, 14), (51, 14), (47, 15), (47, 15), (43, 15), (43, 15), (43, 15), (40, 15)];
    for (rate, &(nl, ns)) in counts.iter().enumerate() {
        let (long, short) = tables::bands(rate).unwrap();
        assert_eq!((long.len(), short.len()), (nl, ns), "rate index {rate}");
        for (t, end) in [(long, 1024u16), (short, 128)] {
            assert_eq!(*t.last().unwrap(), end);
            assert!(t.windows(2).all(|p| p[0] < p[1]));
            assert!(t.iter().all(|&e| e % 4 == 0), "a band not a multiple of 4 lines");
        }
    }
    assert!(tables::bands(12).is_none());
}

#[test]
fn dequantizing_is_the_standards() {
    assert_eq!(ics::gain(100), 1.0);
    assert_eq!(ics::gain(104), 2.0);
    assert_eq!(ics::gain(96), 0.5);
    assert!((ics::gain(102) - core::f32::consts::SQRT_2).abs() < 1e-6);
    let p = ics::pow43_table();
    assert_eq!(p.len(), 8192);
    assert_eq!((p[0], p[1], p[8], p[27], p[64]), (0.0, 1.0, 16.0, 81.0, 256.0));
    let x = 8191f64;
    assert!((f64::from(p[8191]) - x * x.cbrt()).abs() / (x * x.cbrt()) < 1e-6);
    assert!(p.windows(2).all(|w| w[0] < w[1]));
}

// ---- the readers -----------------------------------------------------

#[test]
fn an_adts_header_is_read_and_its_refusals_said() {
    let h = adts_header(300, 4, 2);
    let header = Header::read(&h).unwrap();
    assert_eq!((header.object_type, header.rate(), header.channels_config, header.frame_length, header.blocks, header.crc), (2, 44100, 2, 300, 1, false));
    assert_eq!(header.length(), 7);
    let mut bad = h.clone();
    bad[0] = 0xFE;
    assert_eq!(Header::read(&bad), Err(Error::NotAdts));
    let mut layer = h.clone();
    layer[1] |= 0x02;
    assert_eq!(Header::read(&layer), Err(Error::NotAdts));
    let mut main = h.clone();
    main[2] &= 0x3F; // profile 0: Main
    assert!(matches!(Header::read(&main), Err(Error::Unsupported(_))));
    let mut rate = h.clone();
    rate[2] = (rate[2] & 0xC3) | (13 << 2);
    assert!(matches!(Header::read(&rate), Err(Error::Malformed(_))));
    let pce = adts_header(300, 4, 0);
    assert!(matches!(Header::read(&pce), Err(Error::Unsupported(_))));
    let short = adts_header(6, 4, 2);
    assert!(matches!(Header::read(&short), Err(Error::Malformed(_))));
    assert_eq!(Header::read(&h[..6]), Err(Error::Truncated));
}

#[test]
fn the_first_frame_is_found_after_junk() {
    let f = silence(4);
    let mut data = std::vec![0x12, 0xFF, 0x00, 0x49, 0x44];
    let junk = data.len();
    data.extend_from_slice(&f);
    data.extend_from_slice(&f);
    assert_eq!(adts::sync(&data), Some(junk));
    assert_eq!(adts::sync(&[0u8; 40]), None);
}

#[test]
fn an_audio_specific_config_is_read() {
    // AAC-LC, 44.1 kHz, stereo: 00010 0100 0010 0 0 0.
    assert_eq!(config::read(&[0x12, 0x10]), Ok(config::Config::lc(4, 2)));
    // HE-AAC (5): 22.05 kHz stereo, the output at 44.1 kHz, the core
    // AAC-LC (sbr::tests has more).
    assert_eq!(config::read(&[0x2B, 0x92, 0x08, 0x00]), Ok(config::Config { object_type: 2, rate_index: 7, channels_config: 2, sbr: true, ps: false }));
    // HE-AAC whose core is itself HE-AAC: malformed.
    assert_eq!(config::read(&[0x2B, 0x92, 0x14, 0x00]), Err(Error::Malformed("SBR signalled as its own core")));
    // 960-sample frames.
    assert!(matches!(config::read(&[0x12, 0x14]), Err(Error::Unsupported(_))));
    // An escaped object type (31 + 6 bits: 32 + 0 = 32, layer 1).
    assert!(matches!(config::read(&[0xF8, 0x01, 0x10, 0x00]), Err(Error::Unsupported(_))));
    assert_eq!(config::read(&[0x12]), Err(Error::Truncated));
}

// ---- whole frames ----------------------------------------------------

fn silence(rate_index: u32) -> Vec<u8> {
    let (long, _) = tables::bands(rate_index as usize).unwrap();
    let plan = Plan {
        window_sequence: ONLY_LONG,
        grouping: 0,
        max_sfb: long.len() as u8,
        global_gain: 100,
        sections: std::vec![std::vec![(0, long.len())]],
        scalefactors: std::vec![std::vec![0; long.len()]],
        quantized: [0; 1024],
    };
    single(rate_index, &plan)
}

#[test]
fn a_silent_frame_reads_as_zero_coefficients() {
    let d = Decoder::new();
    for rate in [3u32, 4, 5, 8, 11] {
        let f = d.frame(&silence(rate)).unwrap();
        assert_eq!(f.blocks.len(), 1);
        let c = the_channel(&f);
        assert!(c.coefficients.iter().all(|&x| x == 0.0));
        assert!(c.quantized.iter().all(|&x| x == 0));
        assert_eq!(c.info.window_sequence, ONLY_LONG);
    }
}

/// Random values for a band coded with `cb`, within what it codes.
fn fill(rng: &mut Rng, cb: u8, out: &mut [i16]) {
    let most = lav(cb);
    for v in out.iter_mut() {
        let mag = match cb {
            11 => match rng.below(4) {
                0 => rng.below(16) as i32,
                1 => 16 + rng.below(200) as i32,
                2 => rng.below(8192) as i32,
                _ => 0,
            },
            _ => rng.below(most as u64 + 1) as i32,
        };
        *v = if rng.below(2) == 0 { mag as i16 } else { -(mag as i16) };
    }
}

#[test]
fn every_spectral_book_reads_back_what_was_coded() {
    let d = Decoder::new();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (long, _) = tables::bands(4).unwrap();
    for round in 0..40 {
        // Sections of every book, scalefactors wandering within reach.
        let mut sections = Vec::new();
        let mut quantized = [0i16; 1024];
        let mut scalefactors = std::vec![0i32; long.len()];
        let mut sfb = 0usize;
        let mut sf = 100i32;
        let max_sfb = 20 + (round % 29);
        while sfb < max_sfb {
            let len = (1 + rng.below(4) as usize).min(max_sfb - sfb);
            let cb = (rng.below(12)) as u8; // 0-11
            sections.push((cb, len));
            for b in sfb..sfb + len {
                if cb != 0 {
                    sf = (sf + rng.below(21) as i32 - 10).clamp(60, 160);
                    scalefactors[b] = sf;
                    let start = if b == 0 { 0 } else { usize::from(long[b - 1]) };
                    fill(&mut rng, cb, &mut quantized[start..usize::from(long[b])]);
                }
            }
            sfb += len;
        }
        let plan = Plan { window_sequence: ONLY_LONG, grouping: 0, max_sfb: max_sfb as u8, global_gain: 100, sections: std::vec![sections], scalefactors: std::vec![scalefactors.clone()], quantized };
        let f = d.frame(&single(4, &plan)).unwrap_or_else(|e| panic!("round {round}: {e:?}"));
        let c = the_channel(&f);
        assert_eq!(c.quantized, quantized, "round {round}");
        for b in 0..max_sfb {
            let start = if b == 0 { 0 } else { usize::from(long[b - 1]) };
            for k in start..usize::from(long[b]) {
                let q = f64::from(quantized[k]);
                let want = if c.codebooks[0][b] == 0 { 0.0 } else { q.signum() * q.abs().powf(4.0 / 3.0) * 2f64.powf((f64::from(scalefactors[b]) - 100.0) / 4.0) };
                let got = f64::from(c.coefficients[k]);
                assert!((got - want).abs() <= want.abs() * 1e-5 + 1e-30, "round {round} line {k}: {got} vs {want}");
            }
        }
    }
}

#[test]
fn short_windows_are_grouped_and_laid_out_by_window() {
    let d = Decoder::new();
    let mut rng = Rng(7);
    let (_, short) = tables::bands(3).unwrap();
    // Windows 0-2 in one group, then five groups of one.
    let grouping = 0b110_0000;
    let groups = 6;
    let max_sfb = 14u8;
    let mut quantized = [0i16; 1024];
    let mut sections = Vec::new();
    let mut scalefactors = Vec::new();
    let mut window = 0;
    for g in 0..groups {
        let cb = [1u8, 7, 11, 5, 0, 9][g];
        sections.push(std::vec![(cb, usize::from(max_sfb))]);
        scalefactors.push(std::vec![90 + g as i32; usize::from(max_sfb)]);
        let len = if g == 0 { 3 } else { 1 };
        if cb != 0 {
            for w in window..window + len {
                fill(&mut rng, cb, &mut quantized[w * 128..w * 128 + 128]);
            }
        }
        window += len;
    }
    let plan = Plan { window_sequence: EIGHT_SHORT, grouping, max_sfb, global_gain: 90, sections, scalefactors, quantized };
    let f = d.frame(&single(3, &plan)).unwrap();
    let c = the_channel(&f);
    assert_eq!(c.info.groups, 6);
    assert_eq!(&c.info.group_lengths[..6], &[3, 1, 1, 1, 1, 1]);
    assert_eq!(c.quantized, quantized);
    assert_eq!(usize::from(*short.last().unwrap()), 128);
}

#[test]
fn a_pair_with_a_common_window_and_mid_side_reads_both_channels() {
    let d = Decoder::new();
    let mut rng = Rng(99);
    let (long, _) = tables::bands(4).unwrap();
    let max_sfb = 10u8;
    let mut plans = Vec::new();
    for _ in 0..2 {
        let mut quantized = [0i16; 1024];
        fill(&mut rng, 5, &mut quantized[..usize::from(long[9])]);
        plans.push(Plan { window_sequence: ONLY_LONG, grouping: 0, max_sfb, global_gain: 110, sections: std::vec![std::vec![(5, 10)]], scalefactors: std::vec![std::vec![110; 10]], quantized });
    }
    let bytes = frame(4, 2, |w| {
        w.put(1, 3); // ID_CPE
        w.put(3, 4);
        w.put(1, 1); // common window
        put_info(w, &plans[0]);
        w.put(1, 2); // ms per band
        for sfb in 0..10 {
            w.put(sfb % 2, 1);
        }
        put_channel(w, &plans[0], 4, false);
        put_channel(w, &plans[1], 4, false);
    });
    let f = d.frame(&bytes).unwrap();
    match &f.blocks[0][0] {
        Element::Pair { tag, common_window, mid_side, left, right } => {
            assert_eq!((*tag, *common_window, mid_side.mode), (3, true, 1));
            assert_eq!(mid_side.used[0], 0b10_1010_1010);
            assert!(mid_side.used(0, 1) && !mid_side.used(0, 0));
            assert_eq!(left.quantized, plans[0].quantized);
            assert_eq!(right.quantized, plans[1].quantized);
            assert_eq!(left.info, right.info);
        }
        e => panic!("{e:?}"),
    }
}

#[test]
fn fill_and_data_elements_are_passed_over() {
    let d = Decoder::new();
    let plan_frame = frame(4, 1, |w| {
        w.put(6, 3); // FIL, 20 bytes: 15 then 6 (15 + 6 - 1)
        w.put(15, 4);
        w.put(6, 8);
        for _ in 0..20 {
            w.put(0xA5, 8);
        }
        w.put(4, 3); // DSE, aligned, 3 bytes
        w.put(0, 4);
        w.put(1, 1);
        w.put(3, 8);
        w.align();
        w.put(0xFFFFFF, 24);
        w.put(0, 3); // SCE: silence over no bands
        w.put(0, 4);
        w.put(100, 8);
        w.put(0, 1);
        w.put(0, 2);
        w.put(0, 1);
        w.put(0, 6); // max_sfb 0
        w.put(0, 1);
        w.put(0, 3); // no pulses, TNS, gain control
    });
    let f = d.frame(&plan_frame).unwrap();
    assert_eq!(f.blocks[0].len(), 1);
}

#[test]
fn what_is_not_aac_lc_is_refused_saying_so() {
    let d = Decoder::new();
    let cce = frame(4, 1, |w| w.put(2, 3));
    assert!(matches!(d.frame(&cce), Err(Error::Unsupported(_))));
    let pce = frame(4, 1, |w| w.put(5, 3));
    assert!(matches!(d.frame(&pce), Err(Error::Unsupported(_))));
    // Prediction (Main profile) in ics_info.
    let predicted = frame(4, 1, |w| {
        w.put(0, 3);
        w.put(0, 4);
        w.put(100, 8);
        w.put(0, 1);
        w.put(0, 2);
        w.put(0, 1);
        w.put(1, 6);
        w.put(1, 1);
    });
    assert!(matches!(d.frame(&predicted), Err(Error::Unsupported(_))));
    // max_sfb past the window's bands (63 > 49).
    let past = frame(4, 1, |w| {
        w.put(0, 3);
        w.put(0, 4);
        w.put(100, 8);
        w.put(0, 1);
        w.put(0, 2);
        w.put(0, 1);
        w.put(63, 6);
        w.put(0, 1);
    });
    assert!(matches!(d.frame(&past), Err(Error::Malformed(_))));
}

/// A frame with something of everything: long bands in every book,
/// escapes, then a short-window frame - the base for the robustness
/// tests.
fn rich() -> Vec<Vec<u8>> {
    let mut rng = Rng(0xDEAD_BEEF);
    let (long, _) = tables::bands(4).unwrap();
    let mut quantized = [0i16; 1024];
    let mut sections = Vec::new();
    let mut scalefactors = std::vec![0; 22];
    for (i, cb) in (0u8..=11).enumerate() {
        sections.push((cb, 2));
        for b in 2 * i..2 * i + 2 {
            if b < 22 && cb != 0 {
                scalefactors[b] = 100 + b as i32;
                let start = if b == 0 { 0 } else { usize::from(long[b - 1]) };
                fill(&mut rng, cb, &mut quantized[start..usize::from(long[b])]);
            }
        }
    }
    sections.truncate(11);
    let long_plan = Plan { window_sequence: ONLY_LONG, grouping: 0, max_sfb: 22, global_gain: 100, sections: std::vec![sections], scalefactors: std::vec![scalefactors], quantized };
    let mut short_q = [0i16; 1024];
    for w in 0..8 {
        fill(&mut rng, 11, &mut short_q[w * 128..w * 128 + 64]);
    }
    let short_plan = Plan {
        window_sequence: EIGHT_SHORT,
        grouping: 0b101_0101,
        max_sfb: 9,
        global_gain: 100,
        sections: (0..4).map(|_| std::vec![(11u8, 9usize)]).collect(),
        scalefactors: (0..4).map(|_| std::vec![100; 9]).collect(),
        quantized: short_q,
    };
    std::vec![single(4, &long_plan), single(3, &short_plan)]
}

#[test]
fn the_rich_frames_read() {
    let d = Decoder::new();
    for f in rich() {
        d.frame(&f).unwrap();
    }
}

#[test]
fn a_cut_or_changed_frame_is_refused_or_read_never_a_panic() {
    let d = Decoder::new();
    for f in rich() {
        for n in 0..f.len() {
            let _ = d.frame(&f[..n]);
        }
        for i in 0..f.len() {
            for change in [0xFFu8, 0x01, 0x80, 0x10] {
                let mut g = f.clone();
                g[i] ^= change;
                let _ = d.frame(&g);
            }
        }
    }
}

#[test]
fn made_up_frames_are_refused_or_read_never_a_panic() {
    let d = Decoder::new();
    let mut rng = Rng(12345);
    for i in 0..3000 {
        let len = 7 + rng.below(600) as usize;
        let mut f: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        // Most with a header that reads, so the body is what is tested.
        if i % 4 != 0 {
            let h = adts_header(len, rng.below(12) as u32, 1 + rng.below(7) as u32);
            f[..7].copy_from_slice(&h);
        }
        let _ = d.frame(&f);
        let c = config::Config::lc(rng.below(12) as u8, 2);
        let _ = d.raw_block(&c, &f);
    }
}

// ---- step 2: the samples ---------------------------------------------

mod samples;

// ---- m4a-1: MP4 files -----------------------------------------------

mod mp4;
