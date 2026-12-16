//! Layer III audio data to samples, as ISO/IEC 11172-3 2.4.3.4 and
//! annex A's decoder diagram (with 13818-3's changes for the half and
//! quarter rates) describe it, stage by stage:
//!
//! 1. side information: per granule and channel, how long its data is,
//!    which Huffman tables cover which part of the spectrum, the block
//!    type, the gains;
//! 2. scalefactors (MPEG-1's two groups with "scfsi" reuse between
//!    granules; MPEG-2's four partitions, read differently for the
//!    intensity-coded channel);
//! 3. Huffman decoding of the 576 quantized lines: pairs in up to three
//!    regions ("big values", with escape bits), then quadruples of
//!    -1/0/1 ("count1") until the granule's bits run out;
//! 4. requantization: |q|^(4/3) times 2^(gain/4), the gain built from
//!    the global gain, the scalefactors and (short blocks) the subblock
//!    gains;
//! 5. stereo: mid/side and intensity (MPEG-1's tangent positions,
//!    MPEG-2's power-of-two ones);
//! 6. reordering of short blocks' lines from scalefactor-band order to
//!    frequency order;
//! 7. alias reduction between the 32 subbands (long blocks);
//! 8. the inverse MDCT of each subband (36 points, or three of 12 for
//!    short blocks), windowed by block type and overlapped with the
//!    previous granule's second half;
//! 9. frequency inversion of the odd subbands, then `synth`.
//!
//! Every length and index that comes from the stream is checked: a
//! granule that contradicts itself is decoded as silence and the frame
//! is marked damaged, the rest of the stream goes on.

use alloc::vec;
use alloc::vec::Vec;

use crate::bits::Bits;
use crate::header::{Header, Mode};
use crate::maths;
use crate::synth::Synth;
/// What the decoder met, counted in the tests, so that they can tell
/// which paths the fixtures reach.
#[cfg(test)]
pub mod seen {
    use core::sync::atomic::{AtomicU32, Ordering};
    pub static TABLE: [AtomicU32; 32] = [const { AtomicU32::new(0) }; 32];
    pub static BLOCK: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
    pub static MIXED: AtomicU32 = AtomicU32::new(0);
    pub static ESCAPE: AtomicU32 = AtomicU32::new(0);
    pub static COUNT1: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    pub static SCFSI: AtomicU32 = AtomicU32::new(0);
    pub static PREFLAG: AtomicU32 = AtomicU32::new(0);
    pub static MS: AtomicU32 = AtomicU32::new(0);
    pub static INTENSITY: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    pub fn hit(c: &AtomicU32) {
        c.fetch_add(1, Ordering::Relaxed);
    }
}

macro_rules! seen {
    ($($c:tt)*) => {
        #[cfg(test)]
        seen::hit(&seen::$($c)*);
    };
}

use crate::tables::{ALIAS_C, BIG_TABLES, COUNT1_A, LEAF, NR_OF_SFB, Node, PRETAB, SFB_LONG, SFB_SHORT, SLEN};

/// One granule of one channel's side information.
#[derive(Clone, Copy, Default, Debug)]
struct Granule {
    part2_3_length: usize,
    big_values: usize,
    global_gain: i32,
    scalefac_compress: u32,
    window_switching: bool,
    block_type: u8,
    mixed: bool,
    table_select: [u8; 3],
    subblock_gain: [i32; 3],
    region0_count: usize,
    region1_count: usize,
    preflag: bool,
    scalefac_scale: bool,
    count1table_select: bool,
}

impl Granule {
    fn short(&self) -> bool {
        self.window_switching && self.block_type == 2
    }
}

struct SideInfo {
    main_data_begin: usize,
    scfsi: [[bool; 4]; 2],
    gr: [[Granule; 2]; 2],
}

/// Scalefactors of one channel, and for the intensity-coded channel
/// whether each is a usable intensity position.
#[derive(Clone, Copy, Default)]
struct Scalefactors {
    l: [u8; 22],
    s: [[u8; 3]; 13],
    ok_l: [bool; 22],
    ok_s: [[bool; 3]; 13],
}

/// A scalefactor band as the lines lie before reordering: long bands,
/// or for short blocks each band once per window, window by window.
#[derive(Clone, Copy, Default)]
struct Band {
    start: usize,
    end: usize,
    /// 0 to 2 for a short block's window, 3 for a long band.
    win: usize,
    sfb: usize,
}

const LONG: usize = 3;

fn bands(h: &Header, g: &Granule) -> ([Band; 40], usize) {
    let r = h.rate_index();
    let mut out = [Band::default(); 40];
    let mut n = 0;
    let mut at = 0;
    let (long_bands, short_from) = if !g.short() {
        (22, 13)
    } else if g.mixed {
        (if h.lsf() { 6 } else { 8 }, 3)
    } else {
        (0, 0)
    };
    for sfb in 0..long_bands {
        let w = usize::from(SFB_LONG[r][sfb]);
        out[n] = Band { start: at, end: at + w, win: LONG, sfb };
        n += 1;
        at += w;
    }
    for sfb in short_from..13 {
        let w = usize::from(SFB_SHORT[r][sfb]);
        for win in 0..3 {
            out[n] = Band { start: at, end: at + w, win, sfb };
            n += 1;
            at += w;
        }
    }
    (out, n)
}

fn read_side_info(h: &Header, b: &mut Bits) -> Result<SideInfo, &'static str> {
    let nch = h.channels();
    let lsf = h.lsf();
    let mut si = SideInfo { main_data_begin: 0, scfsi: [[false; 4]; 2], gr: [[Granule::default(); 2]; 2] };
    if lsf {
        si.main_data_begin = b.read(8) as usize;
        b.read(if nch == 1 { 1 } else { 2 });
    } else {
        si.main_data_begin = b.read(9) as usize;
        b.read(if nch == 1 { 5 } else { 3 });
        for ch in 0..nch {
            for k in 0..4 {
                si.scfsi[ch][k] = b.bit() != 0;
            }
        }
    }
    let ngr = if lsf { 1 } else { 2 };
    for gr in 0..ngr {
        for ch in 0..nch {
            let g = &mut si.gr[gr][ch];
            g.part2_3_length = b.read(12) as usize;
            g.big_values = b.read(9) as usize;
            if g.big_values > 288 {
                return Err("big_values above 288");
            }
            g.global_gain = b.read(8) as i32;
            g.scalefac_compress = b.read(if lsf { 9 } else { 4 });
            g.window_switching = b.bit() != 0;
            if g.window_switching {
                g.block_type = b.read(2) as u8;
                if g.block_type == 0 {
                    return Err("window switching with a normal block");
                }
                g.mixed = b.bit() != 0;
                for t in 0..2 {
                    g.table_select[t] = b.read(5) as u8;
                }
                for w in 0..3 {
                    g.subblock_gain[w] = b.read(3) as i32;
                }
                // Implicit region counts: the first region ends at the
                // eighth long band, the second takes the rest.
                g.region0_count = 7;
                g.region1_count = 36;
            } else {
                for t in 0..3 {
                    g.table_select[t] = b.read(5) as u8;
                }
                g.region0_count = b.read(4) as usize;
                g.region1_count = b.read(3) as usize;
            }
            if !lsf {
                g.preflag = b.bit() != 0;
            }
            g.scalefac_scale = b.bit() != 0;
            g.count1table_select = b.bit() != 0;
        }
    }
    if b.over {
        return Err("side information cut short");
    }
    Ok(si)
}

/// MPEG-1 scalefactors (11172-3 2.4.2.7 and 2.4.3.4.3).
fn scalefactors_mpeg1(g: &Granule, scfsi: &[bool; 4], gr: usize, b: &mut Bits, sf: &mut Scalefactors) {
    let [slen1, slen2] = SLEN[g.scalefac_compress as usize & 15];
    let (slen1, slen2) = (u32::from(slen1), u32::from(slen2));
    if g.short() {
        let mut from = 0;
        if g.mixed {
            for sfb in 0..8 {
                sf.l[sfb] = b.read(slen1) as u8;
            }
            from = 3;
        }
        for sfb in from..12 {
            let bits = if sfb < 6 { slen1 } else { slen2 };
            for w in 0..3 {
                sf.s[sfb][w] = b.read(bits) as u8;
            }
        }
        sf.s[12] = [0; 3];
    } else {
        const GROUPS: [(usize, usize); 4] = [(0, 6), (6, 11), (11, 16), (16, 21)];
        for (k, &(from, to)) in GROUPS.iter().enumerate() {
            if gr == 1 && scfsi[k] {
                seen!(SCFSI);
                continue;
            }
            let bits = if k < 2 { slen1 } else { slen2 };
            for sfb in from..to {
                sf.l[sfb] = b.read(bits) as u8;
            }
        }
        sf.l[21] = 0;
    }
    // MPEG-1 intensity positions are 0 to 6; 7 (and more) means none.
    for sfb in 0..22 {
        sf.ok_l[sfb] = sf.l[sfb] < 7;
    }
    for sfb in 0..13 {
        for w in 0..3 {
            sf.ok_s[sfb][w] = sf.s[sfb][w] < 7;
        }
    }
}

/// MPEG-2 scalefactors (13818-3 2.4.3.2): scalefac_compress chooses the
/// bits of each of four partitions, one way for most channels and
/// another for the right channel of intensity stereo. Sets preflag.
fn scalefactors_lsf(g: &mut Granule, intensity_right: bool, b: &mut Bits, sf: &mut Scalefactors) {
    let sfc = g.scalefac_compress;
    let slen: [u32; 4];
    let row;
    let mut preflag = false;
    if !intensity_right {
        if sfc < 400 {
            slen = [(sfc >> 4) / 5, (sfc >> 4) % 5, (sfc & 15) >> 2, sfc & 3];
            row = 0;
        } else if sfc < 500 {
            let s = sfc - 400;
            slen = [(s >> 2) / 5, (s >> 2) % 5, s & 3, 0];
            row = 1;
        } else {
            let s = sfc - 500;
            slen = [s / 3, s % 3, 0, 0];
            row = 2;
            preflag = true;
        }
    } else {
        let isc = sfc >> 1;
        if isc < 180 {
            slen = [isc / 36, (isc % 36) / 6, (isc % 36) % 6, 0];
            row = 3;
        } else if isc < 244 {
            let s = isc - 180;
            slen = [(s & 63) >> 4, (s & 15) >> 2, s & 3, 0];
            row = 4;
        } else {
            let s = isc - 244;
            slen = [s / 3, s % 3, 0, 0];
            row = 5;
        }
    }
    g.preflag = preflag;
    let kind = if !g.short() {
        0
    } else if g.mixed {
        2
    } else {
        1
    };
    *sf = Scalefactors::default();
    // The slots in transmission order: long bands, then short bands
    // window by window.
    let long_count = match kind {
        0 => 21,
        2 => 6,
        _ => 0,
    };
    let short_from = if kind == 2 { 3 } else { 0 };
    let mut slot = 0usize;
    for k in 0..4 {
        let n = usize::from(NR_OF_SFB[row][kind][k]);
        let bits = slen[k];
        let illegal = (1u32 << bits) - 1;
        for _ in 0..n {
            let v = b.read(bits);
            let ok = bits == 0 || v != illegal;
            if slot < long_count {
                sf.l[slot] = v as u8;
                sf.ok_l[slot] = ok;
            } else {
                let i = slot - long_count;
                let sfb = short_from + i / 3;
                if sfb < 13 {
                    sf.s[sfb][i % 3] = v as u8;
                    sf.ok_s[sfb][i % 3] = ok;
                }
            }
            slot += 1;
        }
    }
}

/// The quantized spectrum of one granule and channel, from its Huffman
/// codes; an error if the codes run past the granule's bits.
fn huffman(h: &Header, g: &Granule, b: &mut Bits, end: usize, q: &mut [i32; 576]) -> Result<(), &'static str> {
    *q = [0; 576];
    let r = h.rate_index();
    let big_end = g.big_values * 2;
    let long_edge = |n: usize| -> usize { SFB_LONG[r].iter().take(n.min(22)).map(|&w| usize::from(w)).sum() };
    let (r1, r2) = if g.window_switching {
        // Short blocks: three short bands in each of the three windows
        // (36 lines, 72 at 8 kHz).
        let r1 = if g.block_type == 2 && !g.mixed {
            SFB_SHORT[r][..3].iter().map(|&w| 3 * usize::from(w)).sum()
        } else if g.block_type == 2 {
            36
        } else {
            long_edge(8)
        };
        (r1, 576)
    } else {
        (long_edge(g.region0_count + 1), long_edge(g.region0_count + g.region1_count + 2))
    };
    let edges = [0, r1.min(big_end), r2.min(big_end).max(r1.min(big_end)), big_end];
    for region in 0..3 {
        let (from, to) = (edges[region], edges[region + 1]);
        if from >= to {
            continue;
        }
        let sel = usize::from(g.table_select[region]);
        if sel == 0 {
            continue;
        }
        let table = BIG_TABLES[sel].ok_or("Huffman table 4 or 14")?;
        seen!(TABLE[sel]);
        let mut i = from;
        while i < to {
            let leaf = walk(table.tree, b).ok_or("broken Huffman code")?;
            let mut x = i32::from((leaf >> 4) & 15);
            let mut y = i32::from(leaf & 15);
            if x == 15 && table.linbits > 0 {
                seen!(ESCAPE);
                x += b.read(table.linbits) as i32;
            }
            if x != 0 && b.bit() != 0 {
                x = -x;
            }
            if y == 15 && table.linbits > 0 {
                y += b.read(table.linbits) as i32;
            }
            if y != 0 && b.bit() != 0 {
                y = -y;
            }
            if b.over || b.pos() > end {
                return Err("big values past the granule's end");
            }
            q[i] = x;
            q[i + 1] = y;
            i += 2;
        }
    }
    // Count1: quadruples of -1, 0, 1 while bits remain. A quadruple that
    // would end past the granule's bits is padding, not data.
    let mut i = big_end;
    while i < 576 && b.pos() < end {
        seen!(COUNT1[usize::from(g.count1table_select)]);
        let v = if g.count1table_select {
            (b.read(4) ^ 15) as u16
        } else {
            match walk(&COUNT1_A, b) {
                Some(v) => v,
                None => break,
            }
        };
        let mut vals = [((v >> 3) & 1) as i32, ((v >> 2) & 1) as i32, ((v >> 1) & 1) as i32, (v & 1) as i32];
        for x in vals.iter_mut() {
            if *x != 0 && b.bit() != 0 {
                *x = -*x;
            }
        }
        if b.over || b.pos() > end {
            break;
        }
        for (k, &x) in vals.iter().enumerate() {
            if let Some(slot) = q.get_mut(i + k) {
                *slot = x;
            }
        }
        i += 4;
    }
    Ok(())
}

/// One Huffman code through a tree: the leaf's value.
fn walk(tree: &[Node], b: &mut Bits) -> Option<u16> {
    let mut node = 0usize;
    // No code is longer than 19 bits; the bound keeps a broken tree
    // (there is none: `tables` checks them when compiled) from looping.
    for _ in 0..20 {
        let next = tree.get(node)?[b.bit() as usize];
        if next & LEAF != 0 {
            return Some(next & 0xFF);
        }
        if next == 0 {
            return None;
        }
        node = usize::from(next);
    }
    None
}

/// The persistent state and tables of the Layer III decoder.
pub struct Layer3 {
    pow43: Vec<f32>,
    imdct36: Vec<f32>,
    imdct12: Vec<f32>,
    windows: [[f32; 36]; 4],
    short_window: [f32; 12],
    cs: [f32; 8],
    ca: [f32; 8],
    is_mpeg1: [(f32, f32); 7],
    overlap: Vec<[f32; 576]>,
    synth: [Synth; 2],
    scf: [Scalefactors; 2],
}

/// The biggest quantized magnitude: 15 plus 13 escape bits.
const MAX_Q: usize = 15 + 8191;

impl Layer3 {
    pub fn new() -> Layer3 {
        let pow43 = (0..=MAX_Q).map(|i| (i as f64 * maths::cbrt(i as f64)) as f32).collect();
        let pi = maths::PI;
        let mut imdct36 = vec![0f32; 36 * 18];
        for i in 0..36 {
            for k in 0..18 {
                imdct36[i * 18 + k] = maths::cos(pi / 72.0 * (2 * i + 1 + 18) as f64 * (2 * k + 1) as f64) as f32;
            }
        }
        let mut imdct12 = vec![0f32; 12 * 6];
        for i in 0..12 {
            for k in 0..6 {
                imdct12[i * 6 + k] = maths::cos(pi / 24.0 * (2 * i + 1 + 6) as f64 * (2 * k + 1) as f64) as f32;
            }
        }
        let long = |i: usize| maths::sin(pi / 36.0 * (i as f64 + 0.5)) as f32;
        let short = |i: usize| maths::sin(pi / 12.0 * (i as f64 + 0.5)) as f32;
        let mut windows = [[0f32; 36]; 4];
        for i in 0..36 {
            windows[0][i] = long(i);
            windows[1][i] = match i {
                0..=17 => long(i),
                18..=23 => 1.0,
                24..=29 => short(i - 18),
                _ => 0.0,
            };
            windows[3][i] = match i {
                0..=5 => 0.0,
                6..=11 => short(i - 6),
                12..=17 => 1.0,
                _ => long(i),
            };
        }
        let mut short_window = [0f32; 12];
        for (i, w) in short_window.iter_mut().enumerate() {
            *w = short(i);
        }
        let mut cs = [0f32; 8];
        let mut ca = [0f32; 8];
        for i in 0..8 {
            let c = ALIAS_C[i];
            let d = maths::sqrt(1.0 + c * c);
            cs[i] = (1.0 / d) as f32;
            ca[i] = (c / d) as f32;
        }
        let mut is_mpeg1 = [(0f32, 0f32); 7];
        for (p, k) in is_mpeg1.iter_mut().enumerate() {
            let (s, c) = maths::sincos(p as f64 * pi / 12.0);
            *k = ((s / (s + c)) as f32, (c / (s + c)) as f32);
        }
        Layer3 {
            pow43,
            imdct36,
            imdct12,
            windows,
            short_window,
            cs,
            ca,
            is_mpeg1,
            overlap: vec![[0f32; 576]; 2],
            synth: [Synth::new(), Synth::new()],
            scf: [Scalefactors::default(); 2],
        }
    }

    /// Forgets the previous frames (after a seek or a gap).
    pub fn reset(&mut self) {
        for o in self.overlap.iter_mut() {
            *o = [0.0; 576];
        }
        self.synth[0].reset();
        self.synth[1].reset();
    }

    /// main_data_begin of a frame's side information, or None if the
    /// side information is too short to say.
    pub fn main_data_begin(h: &Header, side: &[u8]) -> Option<usize> {
        let b0 = usize::from(*side.first()?);
        let b1 = usize::from(*side.get(1)?);
        Some(if h.lsf() { b0 } else { (b0 << 1) | (b1 >> 7) })
    }

    /// Decodes one frame: `side` is its side information, `main` its
    /// main data (from the reservoir and the frame itself, starting at
    /// main_data_begin), or None if the reservoir does not reach back
    /// that far (the frame is then silence). `out` gets the frame's
    /// samples, interleaved. Returns whether the frame was damaged.
    pub fn decode_frame(&mut self, h: &Header, side: &[u8], main: Option<&[u8]>, out: &mut Vec<f32>) -> bool {
        let nch = h.channels();
        let ngr = if h.lsf() { 1 } else { 2 };
        let si = read_side_info(h, &mut Bits::new(side));
        let mut damaged = si.is_err() || main.is_none();
        let main = main.unwrap_or(&[]);
        let mut pos = 0usize;
        let mut q = [[0i32; 576]; 2];
        let mut xr = [[0f32; 576]; 2];
        let start = out.len();
        out.resize(start + ngr * 576 * nch, 0.0);
        for gr in 0..ngr {
            let mut gran = [Granule::default(); 2];
            let mut good = [false; 2];
            if let Ok(si) = &si {
                for ch in 0..nch {
                    let mut g = si.gr[gr][ch];
                    let end = pos + g.part2_3_length;
                    if end > main.len() * 8 {
                        damaged = true;
                        pos = end;
                        continue;
                    }
                    let mut b = Bits::at(main, pos);
                    let sf = &mut self.scf[ch];
                    if h.lsf() {
                        let intensity_right = ch == 1 && h.mode == Mode::JointStereo && h.mode_extension & 1 != 0;
                        scalefactors_lsf(&mut g, intensity_right, &mut b, sf);
                    } else {
                        if gr == 0 {
                            *sf = Scalefactors::default();
                        }
                        scalefactors_mpeg1(&g, &si.scfsi[ch], gr, &mut b, sf);
                    }
                    if b.over || b.pos() > end {
                        damaged = true;
                        pos = end;
                        continue;
                    }
                    match huffman(h, &g, &mut b, end, &mut q[ch]) {
                        Ok(()) => good[ch] = true,
                        Err(_) => {
                            q[ch] = [0; 576];
                            damaged = true;
                        }
                    }
                    gran[ch] = g;
                    pos = end;
                }
            }
            for ch in 0..nch {
                xr[ch] = [0.0; 576];
                if good[ch] {
                    self.requantize(h, &gran[ch], &self.scf[ch], &q[ch], &mut xr[ch]);
                }
            }
            if nch == 2 && h.mode == Mode::JointStereo && good[0] && good[1] {
                self.stereo(h, &gran[1], &q[1], &mut xr);
            }
            for ch in 0..nch {
                let g = &gran[ch];
                let x = &mut xr[ch];
                if g.short() {
                    reorder(h, g, x);
                }
                if good[ch] {
                    seen!(BLOCK[usize::from(g.block_type)]);
                    if g.mixed {
                        seen!(MIXED);
                    }
                    if g.preflag {
                        seen!(PREFLAG);
                    }
                }
                self.alias(g, x);
                let mut time = [[0f32; 32]; 18];
                self.imdct(g, x, ch, &mut time);
                let base = start + gr * 576 * nch;
                let synth = &mut self.synth[ch];
                for (slot, t) in time.iter().enumerate() {
                    let mut pcm = [0f32; 32];
                    synth.run(t, &mut pcm);
                    for (j, &v) in pcm.iter().enumerate() {
                        out[base + (slot * 32 + j) * nch + ch] = v;
                    }
                }
            }
        }
        damaged
    }

    fn requantize(&self, h: &Header, g: &Granule, sf: &Scalefactors, q: &[i32; 576], xr: &mut [f32; 576]) {
        let (list, n) = bands(h, g);
        let shift = if g.scalefac_scale { 4 } else { 2 };
        for band in &list[..n] {
            let e = if band.win == LONG {
                let pre = if g.preflag { i32::from(PRETAB[band.sfb]) } else { 0 };
                g.global_gain - 210 - shift * (i32::from(sf.l[band.sfb]) + pre)
            } else {
                g.global_gain - 210 - 8 * g.subblock_gain[band.win] - shift * i32::from(sf.s[band.sfb][band.win])
            };
            let scale = maths::pow2_quarter(e);
            for i in band.start..band.end {
                let v = q[i];
                if v != 0 {
                    let m = self.pow43[(v.unsigned_abs() as usize).min(MAX_Q)] * scale;
                    xr[i] = if v < 0 { -m } else { m };
                }
            }
        }
    }

    /// Joint stereo: intensity positions in the right channel's bands
    /// above its last non-zero line, mid/side elsewhere if it is on.
    fn stereo(&self, h: &Header, g1: &Granule, q1: &[i32; 576], xr: &mut [[f32; 576]; 2]) {
        let ms = h.mode_extension & 2 != 0;
        let intensity = h.mode_extension & 1 != 0;
        let [left, right] = xr;
        let mid_side = |left: &mut [f32; 576], right: &mut [f32; 576], from: usize, to: usize| {
            const R: f32 = core::f32::consts::FRAC_1_SQRT_2;
            for i in from..to {
                let (m, s) = (left[i], right[i]);
                left[i] = (m + s) * R;
                right[i] = (m - s) * R;
            }
        };
        if !intensity {
            if ms {
                seen!(MS);
                mid_side(left, right, 0, 576);
            }
            return;
        }
        let sf = &self.scf[1];
        let (list, n) = bands(h, g1);
        let list = &list[..n];
        // The last band of each kind (long, and each short window) that
        // has a non-zero line in the right channel.
        let mut last = [-1isize; 4];
        for (bi, band) in list.iter().enumerate() {
            if q1[band.start..band.end].iter().any(|&v| v != 0) {
                last[band.win] = bi as isize;
            }
        }
        let short_nonzero = last[..3].iter().any(|&l| l >= 0);
        let eligible = |bi: usize| -> bool {
            let band = &list[bi];
            if band.win == LONG {
                bi as isize > last[LONG] && !short_nonzero
            } else {
                bi as isize > last[band.win]
            }
        };
        let lsf = h.lsf();
        let is_scale = g1.scalefac_compress & 1;
        for (bi, band) in list.iter().enumerate() {
            if eligible(bi) {
                // The last band has no scalefactor of its own: it takes
                // the one below if that one is intensity-coded too.
                let last_band = (band.win == LONG && band.sfb == 21) || (band.win != LONG && band.sfb == 12);
                let below = if band.win == LONG { 1 } else { 3 };
                let (pos, ok) = if last_band {
                    if bi >= below && eligible(bi - below) {
                        let prev = &list[bi - below];
                        if prev.win == LONG {
                            (sf.l[prev.sfb], sf.ok_l[prev.sfb])
                        } else {
                            (sf.s[prev.sfb][prev.win], sf.ok_s[prev.sfb][prev.win])
                        }
                    } else {
                        (if lsf { 0 } else { 3 }, true)
                    }
                } else if band.win == LONG {
                    (sf.l[band.sfb], sf.ok_l[band.sfb])
                } else {
                    (sf.s[band.sfb][band.win], sf.ok_s[band.sfb][band.win])
                };
                if ok {
                    seen!(INTENSITY[usize::from(lsf)]);
                    let (kl, kr) = if !lsf {
                        self.is_mpeg1[usize::from(pos).min(6)]
                    } else {
                        let p = i32::from(pos);
                        let step = if is_scale == 0 { 1 } else { 2 };
                        if p == 0 {
                            (1.0, 1.0)
                        } else if p & 1 == 1 {
                            (maths::pow2_quarter(-step * ((p + 1) / 2)), 1.0)
                        } else {
                            (1.0, maths::pow2_quarter(-step * (p / 2)))
                        }
                    };
                    for i in band.start..band.end {
                        let v = left[i];
                        left[i] = v * kl;
                        right[i] = v * kr;
                    }
                    continue;
                }
            }
            if ms {
                mid_side(left, right, band.start, band.end);
            }
        }
    }

    fn alias(&self, g: &Granule, x: &mut [f32; 576]) {
        let bounds = if g.short() {
            if g.mixed {
                1
            } else {
                return;
            }
        } else {
            31
        };
        for sb in 1..=bounds {
            for i in 0..8 {
                let lo = 18 * sb - 1 - i;
                let hi = 18 * sb + i;
                let (a, b) = (x[lo], x[hi]);
                x[lo] = a * self.cs[i] - b * self.ca[i];
                x[hi] = b * self.cs[i] + a * self.ca[i];
            }
        }
    }

    fn imdct(&mut self, g: &Granule, x: &[f32; 576], ch: usize, time: &mut [[f32; 32]; 18]) {
        let overlap = &mut self.overlap[ch];
        for sb in 0..32 {
            let input = &x[sb * 18..sb * 18 + 18];
            let mut out = [0f32; 36];
            let short = g.short() && !(g.mixed && sb < 2);
            if input.iter().any(|&v| v != 0.0) {
                if short {
                    for w in 0..3 {
                        for i in 0..12 {
                            let row = &self.imdct12[i * 6..i * 6 + 6];
                            let mut s = 0f32;
                            for k in 0..6 {
                                s += input[3 * k + w] * row[k];
                            }
                            out[6 + 6 * w + i] += s * self.short_window[i];
                        }
                    }
                } else {
                    let bt = if g.window_switching && !(g.mixed && sb < 2) { usize::from(g.block_type) } else { 0 };
                    let win = &self.windows[if bt == 2 { 0 } else { bt }];
                    for i in 0..36 {
                        let row = &self.imdct36[i * 18..i * 18 + 18];
                        let mut s = 0f32;
                        for k in 0..18 {
                            s += input[k] * row[k];
                        }
                        out[i] = s * win[i];
                    }
                }
            }
            let prev = &mut overlap[sb * 18..sb * 18 + 18];
            for i in 0..18 {
                let mut v = out[i] + prev[i];
                prev[i] = out[18 + i];
                if sb & 1 == 1 && i & 1 == 1 {
                    v = -v;
                }
                time[i][sb] = v;
            }
        }
    }
}

/// Short blocks' lines from band order (window after window within each
/// band) to frequency order (the three windows interleaved).
fn reorder(h: &Header, g: &Granule, x: &mut [f32; 576]) {
    let r = h.rate_index();
    let (mut at, from) = if g.mixed {
        let long = if h.lsf() { 6 } else { 8 };
        (SFB_LONG[r][..long].iter().map(|&w| usize::from(w)).sum::<usize>(), 3)
    } else {
        (0, 0)
    };
    let mut tmp = [0f32; 576];
    for sfb in from..13 {
        let w = usize::from(SFB_SHORT[r][sfb]);
        let band = &x[at..at + 3 * w];
        for win in 0..3 {
            for i in 0..w {
                tmp[3 * i + win] = band[win * w + i];
            }
        }
        x[at..at + 3 * w].copy_from_slice(&tmp[..3 * w]);
        at += 3 * w;
    }
}
