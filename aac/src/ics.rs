//! One channel's coded data, an individual_channel_stream (ISO/IEC
//! 14496-3, 4.4.2.7 and 4.6.2-4.6.3): its window and bands (`ics_info`),
//! which codebook codes each band (`section_data`), each band's
//! scalefactor, the pulses and TNS filters, and the Huffman-coded
//! spectral values - read, checked, and dequantized into 1024 spectral
//! coefficients. Turning those into samples (the inverse MDCT, windows,
//! TNS, noise and intensity) is step 2.
//!
//! Every count read from the stream is checked against what the standard
//! allows before it is used as a size or a bound, and every loop that
//! reads also stops when the bits run out, so no frame - cut, changed or
//! made up - can make this panic or run for long.

use crate::bits::Bits;
use crate::huffman::Book;
use crate::Error;
use alloc::boxed::Box;

pub const ONLY_LONG: u8 = 0;
pub const LONG_START: u8 = 1;
pub const EIGHT_SHORT: u8 = 2;
pub const LONG_STOP: u8 = 3;

pub const ZERO_HCB: u8 = 0;
pub const ESC_HCB: u8 = 11;
pub const RESERVED_HCB: u8 = 12;
pub const NOISE_HCB: u8 = 13;
pub const INTENSITY_HCB2: u8 = 14;
pub const INTENSITY_HCB: u8 = 15;

/// Most scalefactor bands in a window (32 kHz's long windows).
pub const BANDS_MAX: usize = 51;
/// TNS's highest filter order for AAC-LC (4.6.9.1, table 4.156: 12 for
/// long windows, 7 for short).
pub const TNS_ORDER_LONG: u8 = 12;
pub const TNS_ORDER_SHORT: u8 = 7;
/// The largest quantized value (an escape's most: 2^12 + 4095).
pub const QUANT_MAX: u32 = 8191;

/// The decoder's fixed parts: the twelve codebooks and the 4/3-power
/// table, made once.
pub struct Tools {
    pub scalefactor: Book,
    /// Spectral books 1-11 at [0..11].
    pub spectral: [Book; 11],
    pub pow43: alloc::vec::Vec<f32>,
}

/// The window and band layout of a channel (ics_info).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub window_sequence: u8,
    pub window_shape: u8,
    pub max_sfb: u8,
    /// How many windows each group holds (short windows: 1-8 groups
    /// summing to 8; long: one group of 1).
    pub group_lengths: [u8; 8],
    pub groups: u8,
}

impl Info {
    pub fn short(&self) -> bool {
        self.window_sequence == EIGHT_SHORT
    }
}

/// One TNS filter, as coded (applied in step 2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TnsFilter {
    pub length: u8,
    pub order: u8,
    /// Upward in frequency (direction 0) or downward (1).
    pub downward: bool,
    /// 3 or 4 bits a coefficient (coef_res), less one if compressed.
    pub coef_bits: u8,
    pub coefs: [u8; 12],
}

/// TNS's data for each window: up to three filters a long window, one a
/// short one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tns {
    /// coef_res per window: 0 = 3 bits, 1 = 4 bits.
    pub coef_res: [u8; 8],
    pub filters: [[TnsFilter; 3]; 8],
    pub counts: [u8; 8],
}

/// One channel, read and dequantized.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub info: Info,
    pub global_gain: u8,
    /// Each band's codebook, by group then band.
    pub codebooks: [[u8; BANDS_MAX]; 8],
    /// Each band's scalefactor - or, for an intensity band, its position;
    /// for a noise band, its energy.
    pub scalefactors: [[i32; BANDS_MAX]; 8],
    pub tns: Option<Tns>,
    /// The quantized spectral values, by window (window w's line i at
    /// w * 128 + i for short windows; line i at i for long ones).
    pub quantized: [i16; 1024],
    /// The same dequantized: sign(q) |q|^(4/3) 2^((sf - 100) / 4); 0 in
    /// zero, noise and intensity bands (step 2 fills the last two).
    pub coefficients: [f32; 1024],
}

/// The band tables for this stream's rate.
#[derive(Clone, Copy)]
pub struct Bands {
    pub long: &'static [u16],
    pub short: &'static [u16],
}

impl Bands {
    fn table(&self, info: &Info) -> &'static [u16] {
        if info.short() {
            self.short
        } else {
            self.long
        }
    }

    /// Where band `sfb` starts and ends in its window.
    pub fn range(&self, info: &Info, sfb: usize) -> (usize, usize) {
        let t = self.table(info);
        let start = if sfb == 0 { 0 } else { usize::from(t[sfb - 1]) };
        (start, usize::from(t[sfb]))
    }
}

pub fn read_info(b: &mut Bits, bands: &Bands) -> Result<Info, Error> {
    if b.flag() {
        return Err(Error::Malformed("ics_reserved_bit set"));
    }
    let window_sequence = b.read(2) as u8;
    let window_shape = b.read(1) as u8;
    let mut group_lengths = [0u8; 8];
    let mut groups = 1u8;
    let max_sfb;
    if window_sequence == EIGHT_SHORT {
        max_sfb = b.read(4) as u8;
        let grouping = b.read(7);
        group_lengths[0] = 1;
        // Bit 6 says whether window 1 joins window 0's group, and so on.
        for i in 0..7 {
            if grouping & (1 << (6 - i)) != 0 {
                group_lengths[usize::from(groups) - 1] += 1;
            } else {
                groups += 1;
                group_lengths[usize::from(groups) - 1] = 1;
            }
        }
    } else {
        max_sfb = b.read(6) as u8;
        group_lengths[0] = 1;
        if b.flag() {
            return Err(Error::Unsupported("prediction (AAC Main or LTP), not in AAC-LC"));
        }
    }
    if b.over {
        return Err(Error::Truncated);
    }
    let info = Info { window_sequence, window_shape, max_sfb, group_lengths, groups };
    if usize::from(max_sfb) > bands.table(&info).len() {
        return Err(Error::Malformed("max_sfb past the window's bands"));
    }
    Ok(info)
}

/// Each band's codebook (section_data, 4.6.2.3.2).
fn read_sections(b: &mut Bits, info: &Info, codebooks: &mut [[u8; BANDS_MAX]; 8]) -> Result<(), Error> {
    let bits = if info.short() { 3 } else { 5 };
    let escape = (1u32 << bits) - 1;
    let max_sfb = usize::from(info.max_sfb);
    for group in codebooks.iter_mut().take(usize::from(info.groups)) {
        let mut k = 0usize;
        while k < max_sfb {
            let codebook = b.read(4) as u8;
            if codebook == RESERVED_HCB {
                return Err(Error::Malformed("the reserved codebook 12"));
            }
            let mut length = 0usize;
            loop {
                let more = b.read(bits);
                length += more as usize;
                if more != escape || b.over || length > max_sfb {
                    break;
                }
            }
            if b.over {
                return Err(Error::Truncated);
            }
            // A zero-length section is allowed (and does nothing); each
            // still costs bits, so their number is bounded by the frame.
            if k + length > max_sfb {
                return Err(Error::Malformed("a section past max_sfb"));
            }
            group[k..k + length].fill(codebook);
            k += length;
        }
    }
    Ok(())
}

/// Each band's scalefactor (scale_factor_data, 4.6.2.3.3 and 4.6.13).
fn read_scalefactors(b: &mut Bits, tools: &Tools, info: &Info, global_gain: u8, codebooks: &[[u8; BANDS_MAX]; 8], out: &mut [[i32; BANDS_MAX]; 8]) -> Result<(), Error> {
    let mut scale = i32::from(global_gain);
    let mut position = 0i32;
    let mut noise = i32::from(global_gain) - 90;
    let mut first_noise = true;
    for g in 0..usize::from(info.groups) {
        for sfb in 0..usize::from(info.max_sfb) {
            out[g][sfb] = match codebooks[g][sfb] {
                ZERO_HCB => 0,
                INTENSITY_HCB | INTENSITY_HCB2 => {
                    position += tools.scalefactor.decode(b) as i32 - 60;
                    position
                }
                NOISE_HCB => {
                    if first_noise {
                        first_noise = false;
                        noise += b.read(9) as i32 - 256;
                    } else {
                        noise += tools.scalefactor.decode(b) as i32 - 60;
                    }
                    noise
                }
                _ => {
                    scale += tools.scalefactor.decode(b) as i32 - 60;
                    if !(0..=255).contains(&scale) {
                        return Err(Error::Malformed("a scalefactor outside 0-255"));
                    }
                    scale
                }
            };
            if b.over {
                return Err(Error::Truncated);
            }
        }
    }
    Ok(())
}

/// Pulses (pulse_data, 4.6.3.3): up to four values made larger, in a
/// long window only.
struct Pulses {
    count: usize,
    start_sfb: usize,
    offsets: [u8; 4],
    amplitudes: [u8; 4],
}

fn read_pulses(b: &mut Bits) -> Pulses {
    let count = b.read(2) as usize + 1;
    let start_sfb = b.read(6) as usize;
    let mut offsets = [0u8; 4];
    let mut amplitudes = [0u8; 4];
    for i in 0..count {
        offsets[i] = b.read(5) as u8;
        amplitudes[i] = b.read(4) as u8;
    }
    Pulses { count, start_sfb, offsets, amplitudes }
}

fn read_tns(b: &mut Bits, info: &Info) -> Result<Tns, Error> {
    let mut tns = Tns::default();
    let (windows, count_bits, length_bits, order_bits, order_max) = if info.short() { (8, 1, 4, 3, TNS_ORDER_SHORT) } else { (1, 2, 6, 5, TNS_ORDER_LONG) };
    for w in 0..windows {
        let count = b.read(count_bits) as u8;
        tns.counts[w] = count;
        if count == 0 {
            continue;
        }
        let coef_res = b.read(1) as u8;
        tns.coef_res[w] = coef_res;
        for filter in tns.filters[w].iter_mut().take(usize::from(count)) {
            filter.length = b.read(length_bits) as u8;
            filter.order = b.read(order_bits) as u8;
            if filter.order > order_max {
                return Err(Error::Malformed("a TNS filter's order past AAC-LC's most"));
            }
            if filter.order > 0 {
                filter.downward = b.flag();
                let compress = b.read(1) as u8;
                filter.coef_bits = coef_res + 3 - compress;
                for c in 0..usize::from(filter.order) {
                    filter.coefs[c] = b.read(u32::from(filter.coef_bits)) as u8;
                }
            }
        }
    }
    if b.over {
        return Err(Error::Truncated);
    }
    Ok(tns)
}

/// A spectral book's shape: values a codeword, signed or not, and the
/// base its values are coded in (with the signed books' offset).
fn shape(codebook: u8) -> (usize, bool, usize, i32) {
    match codebook {
        1 | 2 => (4, true, 3, 1),
        3 | 4 => (4, false, 3, 0),
        5 | 6 => (2, true, 9, 4),
        7 | 8 => (2, false, 8, 0),
        9 | 10 => (2, false, 13, 0),
        _ => (2, false, 17, 0), // 11: 16 is the escape
    }
}

/// An escape's value (4.6.3.3): N ones, a zero, then N + 4 bits; the
/// value 2^(N+4) plus them. N past 8 would pass 8191: refused.
fn escape(b: &mut Bits) -> Result<u32, Error> {
    let mut n = 0u32;
    while b.flag() {
        n += 1;
        if n > 8 {
            return Err(Error::Malformed("an escape past 8191"));
        }
    }
    let value = (1u32 << (n + 4)) + b.read(n + 4);
    if b.over {
        return Err(Error::Truncated);
    }
    Ok(value)
}

/// One codeword's values, into `out[..dim]`.
fn read_tuple(b: &mut Bits, tools: &Tools, codebook: u8, out: &mut [i32; 4]) -> Result<usize, Error> {
    let (dim, signed, base, offset) = shape(codebook);
    let index = tools.spectral[usize::from(codebook) - 1].decode(b);
    let mut rest = index;
    for i in (0..dim).rev() {
        out[i] = (rest % base) as i32 - offset;
        rest /= base;
    }
    if !signed {
        for v in out.iter_mut().take(dim) {
            if *v != 0 && b.flag() {
                *v = -*v;
            }
        }
        if codebook == ESC_HCB {
            for v in out.iter_mut().take(dim) {
                if v.unsigned_abs() == 16 {
                    let e = escape(b)? as i32;
                    *v = if *v < 0 { -e } else { e };
                }
            }
        }
    }
    if b.over {
        return Err(Error::Truncated);
    }
    Ok(dim)
}

/// 2^((sf - 100) / 4), the band's gain.
pub fn gain(scalefactor: i32) -> f32 {
    const QUARTERS: [f32; 4] = [1.0, 1.189_207_1, core::f32::consts::SQRT_2, 1.681_792_8];
    let e = scalefactor - 100;
    let whole = e.div_euclid(4);
    // Scalefactors are 0-255, so 2^whole is between 2^-25 and 2^38: a
    // normal f32, made from its exponent bits.
    f32::from_bits(((whole + 127) as u32) << 23) * QUARTERS[e.rem_euclid(4) as usize]
}

/// x^(4/3) for x in 0..=8191 (the dequantizer's table).
pub fn pow43_table() -> alloc::vec::Vec<f32> {
    (0..=QUANT_MAX).map(|x| pow43(f64::from(x)) as f32).collect()
}

/// x^(4/3) as x times its cube root - Newton's method from a guess
/// within a factor of two (core has no cbrt).
fn pow43(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let mut y = 1.0f64;
    while y * y * y < x {
        y *= 2.0;
    }
    for _ in 0..60 {
        let next = y - (y * y * y - x) / (3.0 * y * y);
        if (next - y).abs() <= y * 1e-15 {
            y = next;
            break;
        }
        y = next;
    }
    x * y
}

/// One individual_channel_stream. With a common window (in a pair), the
/// pair's `info` is given; otherwise it is read here.
pub fn read_channel(b: &mut Bits, tools: &Tools, bands: &Bands, common: Option<Info>) -> Result<Box<Channel>, Error> {
    let global_gain = b.read(8) as u8;
    let info = match common {
        Some(info) => info,
        None => read_info(b, bands)?,
    };
    let mut channel = Box::new(Channel {
        info,
        global_gain,
        codebooks: [[0; BANDS_MAX]; 8],
        scalefactors: [[0; BANDS_MAX]; 8],
        tns: None,
        quantized: [0; 1024],
        coefficients: [0.0; 1024],
    });
    read_sections(b, &info, &mut channel.codebooks)?;
    read_scalefactors(b, tools, &info, global_gain, &channel.codebooks, &mut channel.scalefactors)?;
    let pulses = if b.flag() {
        if info.short() {
            return Err(Error::Malformed("pulses in a short window"));
        }
        Some(read_pulses(b))
    } else {
        None
    };
    if b.flag() {
        channel.tns = Some(read_tns(b, &info)?);
    }
    if b.flag() {
        return Err(Error::Unsupported("gain control (AAC SSR), not in AAC-LC"));
    }
    if b.over {
        return Err(Error::Truncated);
    }
    read_spectrum(b, tools, bands, &mut channel)?;
    if let Some(p) = pulses {
        add_pulses(&p, bands, &mut channel)?;
    }
    dequantize(tools, bands, &mut channel);
    Ok(channel)
}

/// The spectral values (spectral_data, 4.6.3.3): for each group, each
/// band of each section, each window of the group in turn, the band's
/// lines a codeword's worth at a time. Every band's width is a multiple
/// of 4, so no codeword crosses a window.
fn read_spectrum(b: &mut Bits, tools: &Tools, bands: &Bands, channel: &mut Channel) -> Result<(), Error> {
    let info = channel.info;
    let mut window = 0usize;
    let mut values = [0i32; 4];
    for g in 0..usize::from(info.groups) {
        let in_group = usize::from(info.group_lengths[g]);
        for sfb in 0..usize::from(info.max_sfb) {
            let codebook = channel.codebooks[g][sfb];
            if matches!(codebook, ZERO_HCB | NOISE_HCB | INTENSITY_HCB | INTENSITY_HCB2) {
                continue;
            }
            let (start, end) = bands.range(&info, sfb);
            for w in window..window + in_group {
                let base = if info.short() { w * 128 } else { 0 };
                let mut k = start;
                while k < end {
                    let dim = read_tuple(b, tools, codebook, &mut values)?;
                    for (i, v) in values.iter().take(dim).enumerate() {
                        // |v| <= 8191: an i16.
                        channel.quantized[base + k + i] = *v as i16;
                    }
                    k += dim;
                }
            }
        }
        window += in_group;
    }
    Ok(())
}

/// Pulses added to the values (4.6.3.3: away from zero).
fn add_pulses(p: &Pulses, bands: &Bands, channel: &mut Channel) -> Result<(), Error> {
    if p.start_sfb >= usize::from(channel.info.max_sfb) {
        return Err(Error::Malformed("pulses starting past max_sfb"));
    }
    let (mut k, _) = bands.range(&channel.info, p.start_sfb);
    for i in 0..p.count {
        k += usize::from(p.offsets[i]);
        if k >= 1024 {
            return Err(Error::Malformed("a pulse past the window"));
        }
        let q = i32::from(channel.quantized[k]);
        let amp = i32::from(p.amplitudes[i]);
        let new = if q > 0 { q + amp } else { q - amp };
        if new.unsigned_abs() > QUANT_MAX {
            return Err(Error::Malformed("a pulse past 8191"));
        }
        channel.quantized[k] = new as i16;
    }
    Ok(())
}

fn dequantize(tools: &Tools, bands: &Bands, channel: &mut Channel) {
    let info = channel.info;
    let mut window = 0usize;
    for g in 0..usize::from(info.groups) {
        let in_group = usize::from(info.group_lengths[g]);
        for sfb in 0..usize::from(info.max_sfb) {
            let codebook = channel.codebooks[g][sfb];
            if matches!(codebook, ZERO_HCB | NOISE_HCB | INTENSITY_HCB | INTENSITY_HCB2) {
                continue;
            }
            let scale = gain(channel.scalefactors[g][sfb]);
            let (start, end) = bands.range(&info, sfb);
            for w in window..window + in_group {
                let base = if info.short() { w * 128 } else { 0 };
                for k in base + start..base + end {
                    let q = channel.quantized[k];
                    let magnitude = tools.pow43[usize::from(q.unsigned_abs())];
                    channel.coefficients[k] = if q < 0 { -magnitude } else { magnitude } * scale;
                }
            }
        }
        window += in_group;
    }
}
