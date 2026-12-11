//! JPEG (ITU T.81, JFIF): baseline and progressive, Huffman-coded, 8-bit
//! samples, one component (grey) or three (YCbCr, or RGB when an Adobe
//! marker says so), any sampling factors, restart intervals.
//!
//! A JPEG is markers: quantisation tables (DQT), Huffman tables (DHT),
//! the frame (SOF0/1 baseline, SOF2 progressive: the size, and each
//! component's sampling and table), then scans (SOS) of entropy-coded
//! data. The picture is 8x8 blocks of each component, each the DCT of
//! its samples: every block's 64 coefficients are decoded (all at once,
//! baseline; a band of them, and then their lower bits, scan by scan,
//! progressive), dequantised, inverse-transformed, and the components
//! put together - the chroma ones, if they were sampled less, enlarged.
//!
//! The inverse DCT is the integer one of `stb_image` (Sean Barrett's,
//! public domain), as libjpeg's "islow": exact enough, no floating
//! point. Not done: arithmetic coding, 12-bit samples, lossless JPEG,
//! CMYK - each an `Unsupported` error.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Error, Limits, Picture};

/// Where each of a block's 64 coefficients is, in zig-zag order.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57,
    50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// A Huffman table, canonical: for each code length, the largest code of
/// it and where its values start.
#[derive(Clone)]
struct Huffman {
    values: Vec<u8>,
    max_code: [i32; 18],
    offset: [i32; 17],
}

impl Huffman {
    fn new(counts: &[u8; 16], values: &[u8]) -> Result<Huffman, Error> {
        let mut max_code = [-1i32; 18];
        let mut offset = [0i32; 17];
        let (mut code, mut k) = (0i32, 0i32);
        for length in 0..16 {
            let count = i32::from(counts[length]);
            offset[length + 1] = k - code;
            if count > 0 {
                code += count;
                k += count;
                max_code[length + 1] = code - 1;
            }
            if code > 1 << (length + 1) {
                return Err(Error::Corrupt("a Huffman table with too many codes"));
            }
            code <<= 1;
        }
        max_code[17] = i32::MAX;
        Ok(Huffman { values: values.to_vec(), max_code, offset })
    }

    fn decode(&self, bits: &mut Bits) -> Result<u8, Error> {
        let mut code = 0i32;
        for length in 1..=16 {
            code = (code << 1) | bits.bit()? as i32;
            if code <= self.max_code[length] {
                let index = (code + self.offset[length]) as usize;
                return self.values.get(index).copied().ok_or(Error::Corrupt("a Huffman code past the table"));
            }
        }
        Err(Error::Corrupt("a Huffman code that is not one"))
    }
}

/// The entropy-coded bits of a scan: most significant first, 0xFF 0x00
/// standing for 0xFF; a marker (0xFF and anything else) ends them - its
/// bits are read as zeros, as libjpeg does, until the scan is over.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    buffer: u32,
    count: u32,
    /// A marker was reached: where it is.
    marker: Option<usize>,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8], at: usize) -> Bits<'a> {
        Bits { bytes, at, buffer: 0, count: 0, marker: None }
    }

    fn fill(&mut self) {
        while self.count <= 24 {
            let mut byte = 0u32;
            if self.marker.is_none() {
                match self.bytes.get(self.at) {
                    Some(&0xFF) => match self.bytes.get(self.at + 1) {
                        Some(0x00) => {
                            byte = 0xFF;
                            self.at += 2;
                        }
                        _ => self.marker = Some(self.at),
                    },
                    Some(&b) => {
                        byte = u32::from(b);
                        self.at += 1;
                    }
                    None => self.marker = Some(self.at),
                }
            }
            self.buffer |= byte << (24 - self.count);
            self.count += 8;
        }
    }

    fn bit(&mut self) -> Result<u32, Error> {
        self.bits(1)
    }

    fn bits(&mut self, n: u32) -> Result<u32, Error> {
        if n == 0 {
            return Ok(0);
        }
        self.fill();
        let value = self.buffer >> (32 - n);
        self.buffer <<= n;
        self.count -= n;
        Ok(value)
    }

    /// A value of `n` bits, extended to its sign (T.81's EXTEND).
    fn signed(&mut self, n: u32) -> Result<i32, Error> {
        if n == 0 {
            return Ok(0);
        }
        if n > 16 {
            return Err(Error::Corrupt("a coefficient of more than 16 bits"));
        }
        let value = self.bits(n)? as i32;
        Ok(if value < 1 << (n - 1) { value - (1 << n) + 1 } else { value })
    }

    /// At a restart marker: past it, and the bits begin afresh.
    fn restart(&mut self) -> Result<(), Error> {
        self.buffer = 0;
        self.count = 0;
        let at = self.marker.take().unwrap_or(self.at);
        match self.bytes.get(at..at + 2) {
            Some(&[0xFF, m]) if (0xD0..=0xD7).contains(&m) => {
                self.at = at + 2;
                Ok(())
            }
            _ => Err(Error::Corrupt("a restart marker missing")),
        }
    }

    /// Where the scan's data ends: the marker after it.
    fn end(&mut self) -> usize {
        // Past what is buffered, to the next marker.
        let mut at = self.marker.unwrap_or(self.at);
        while at + 1 < self.bytes.len() && !(self.bytes[at] == 0xFF && self.bytes[at + 1] != 0 && !(0xD0..=0xD7).contains(&self.bytes[at + 1])) {
            at += 1;
        }
        at
    }
}

#[derive(Clone, Copy, Default)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    table: usize,
    /// Its blocks across and down: as the MCUs cover them.
    blocks_w: usize,
    blocks_h: usize,
    /// Its blocks that hold the picture (a scan of it alone covers only
    /// these).
    real_w: usize,
    real_h: usize,
    dc_table: usize,
    ac_table: usize,
    predictor: i32,
}

struct Frame {
    width: usize,
    height: usize,
    progressive: bool,
    components: Vec<Component>,
    h_max: usize,
    v_max: usize,
    mcus_x: usize,
    mcus_y: usize,
    /// Each component's coefficients, block after block.
    coefficients: Vec<Vec<[i32; 64]>>,
}

pub fn decode(bytes: &[u8], limits: Limits) -> Result<Picture, Error> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return Err(Error::NotThisFormat);
    }
    let mut quant = [[0u16; 64]; 4];
    let mut dc: [Option<Huffman>; 4] = [None, None, None, None];
    let mut ac: [Option<Huffman>; 4] = [None, None, None, None];
    let mut frame: Option<Frame> = None;
    let mut restart_interval = 0usize;
    let mut adobe_transform: Option<u8> = None;
    let mut eob_run = 0u32;
    let mut at = 2;
    loop {
        // The next marker: any number of 0xFF fill bytes, then its code.
        while bytes.get(at) == Some(&0xFF) && bytes.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let marker = match bytes.get(at..at + 2) {
            Some(&[0xFF, m]) => m,
            Some(_) => return Err(Error::Corrupt("a marker was expected")),
            None => return Err(Error::Truncated),
        };
        at += 2;
        if marker == 0xD9 {
            break; // EOI
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue; // stray RST, TEM: no length
        }
        let length = bytes.get(at..at + 2).map(|l| usize::from(u16::from_be_bytes([l[0], l[1]]))).ok_or(Error::Truncated)?;
        if length < 2 {
            return Err(Error::Corrupt("a segment shorter than its length"));
        }
        let body = bytes.get(at + 2..at + length).ok_or(Error::Truncated)?;
        at += length;
        match marker {
            0xDB => read_dqt(body, &mut quant)?,
            0xC4 => read_dht(body, &mut dc, &mut ac)?,
            0xDD => {
                restart_interval = usize::from(u16::from_be_bytes(body.get(..2).ok_or(Error::Truncated)?.try_into().map_err(|_| Error::Truncated)?));
            }
            0xC0 | 0xC1 | 0xC2 => {
                if frame.is_some() {
                    return Err(Error::Corrupt("two frames"));
                }
                frame = Some(read_sof(body, marker == 0xC2, limits)?);
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Err(Error::Unsupported("a JPEG process other than baseline or progressive Huffman")),
            0xEE if body.starts_with(b"Adobe") && body.len() >= 12 => adobe_transform = Some(body[11]),
            0xDA => {
                let frame = frame.as_mut().ok_or(Error::Corrupt("a scan before the frame"))?;
                at = scan(bytes, at, body, frame, &dc, &ac, restart_interval, &mut eob_run)?;
            }
            _ => {} // APPn, COM and the rest: skipped
        }
    }
    let frame = frame.ok_or(Error::Corrupt("no frame"))?;
    Ok(finish(frame, &quant, adobe_transform))
}

fn read_dqt(mut body: &[u8], quant: &mut [[u16; 64]; 4]) -> Result<(), Error> {
    while let [info, rest @ ..] = body {
        let (precision, id) = (info >> 4, usize::from(info & 15));
        if id > 3 {
            return Err(Error::Corrupt("a quantisation table numbered past 3"));
        }
        let size = if precision == 0 { 64 } else { 128 };
        let values = rest.get(..size).ok_or(Error::Truncated)?;
        for k in 0..64 {
            quant[id][k] = if precision == 0 { u16::from(values[k]) } else { u16::from_be_bytes([values[2 * k], values[2 * k + 1]]) };
        }
        body = &rest[size..];
    }
    Ok(())
}

fn read_dht(mut body: &[u8], dc: &mut [Option<Huffman>; 4], ac: &mut [Option<Huffman>; 4]) -> Result<(), Error> {
    while let [info, rest @ ..] = body {
        let (class, id) = (info >> 4, usize::from(info & 15));
        if class > 1 || id > 3 {
            return Err(Error::Corrupt("a Huffman table of a class or number JPEG does not have"));
        }
        let counts: [u8; 16] = rest.get(..16).ok_or(Error::Truncated)?.try_into().map_err(|_| Error::Truncated)?;
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        let values = rest.get(16..16 + total).ok_or(Error::Truncated)?;
        let table = Huffman::new(&counts, values)?;
        if class == 0 {
            dc[id] = Some(table);
        } else {
            ac[id] = Some(table);
        }
        body = &rest[16 + total..];
    }
    Ok(())
}

fn read_sof(body: &[u8], progressive: bool, limits: Limits) -> Result<Frame, Error> {
    let [precision, h0, h1, w0, w1, count, ref rest @ ..] = *body else { return Err(Error::Truncated) };
    if precision != 8 {
        return Err(Error::Unsupported("JPEG samples of other than 8 bits"));
    }
    let (height, width) = (usize::from(u16::from_be_bytes([h0, h1])), usize::from(u16::from_be_bytes([w0, w1])));
    if height == 0 {
        return Err(Error::Unsupported("a JPEG whose height comes later (DNL)"));
    }
    limits.check(width as u32, height as u32)?;
    if count != 1 && count != 3 {
        return Err(Error::Unsupported("a JPEG of other than one or three components"));
    }
    let mut components = Vec::new();
    for c in rest.chunks(3).take(usize::from(count)) {
        let [id, sampling, table] = *c else { return Err(Error::Truncated) };
        let (h, v) = (usize::from(sampling >> 4), usize::from(sampling & 15));
        if !(1..=4).contains(&h) || !(1..=4).contains(&v) || table > 3 {
            return Err(Error::Corrupt("a component's sampling or table out of range"));
        }
        components.push(Component { id, h, v, table: usize::from(table), ..Component::default() });
    }
    if components.len() != usize::from(count) {
        return Err(Error::Truncated);
    }
    let h_max = components.iter().map(|c| c.h).max().unwrap_or(1);
    let v_max = components.iter().map(|c| c.v).max().unwrap_or(1);
    // Each component's sampling must divide the largest: `finish`
    // enlarges a plane by the whole ratio. A 3 under a largest 2 (or a
    // 2 under a 3) made its plane smaller than the ratio says, and the
    // enlarging read past its end (video-1's fuzzing). libjpeg refuses
    // them too ("fractional sampling"); no encoder writes them.
    if components.iter().any(|c| h_max % c.h != 0 || v_max % c.v != 0) {
        return Err(Error::Unsupported("a JPEG sampled in fractions"));
    }
    let (mcus_x, mcus_y) = (width.div_ceil(8 * h_max), height.div_ceil(8 * v_max));
    let mut coefficients = Vec::new();
    for c in &mut components {
        c.blocks_w = mcus_x * c.h;
        c.blocks_h = mcus_y * c.v;
        c.real_w = (width * c.h).div_ceil(h_max).div_ceil(8);
        c.real_h = (height * c.v).div_ceil(v_max).div_ceil(8);
        coefficients.push(vec![[0i32; 64]; c.blocks_w * c.blocks_h]);
    }
    Ok(Frame { width, height, progressive, components, h_max, v_max, mcus_x, mcus_y, coefficients })
}

/// One scan: its header in `header`, its data from `at` in `bytes`.
/// Where the next marker is.
#[allow(clippy::too_many_arguments)]
fn scan(
    bytes: &[u8],
    at: usize,
    header: &[u8],
    frame: &mut Frame,
    dc: &[Option<Huffman>; 4],
    ac: &[Option<Huffman>; 4],
    restart_interval: usize,
    eob_run: &mut u32,
) -> Result<usize, Error> {
    let [count, ref rest @ ..] = *header else { return Err(Error::Truncated) };
    let count = usize::from(count);
    if count == 0 || count > 4 || rest.len() < 2 * count + 3 {
        return Err(Error::Corrupt("a scan header of the wrong length"));
    }
    let mut members = Vec::new();
    for n in 0..count {
        let (id, tables) = (rest[2 * n], rest[2 * n + 1]);
        let index = frame.components.iter().position(|c| c.id == id).ok_or(Error::Corrupt("a scan of a component the frame has not"))?;
        let component = &mut frame.components[index];
        component.dc_table = usize::from(tables >> 4) & 3;
        component.ac_table = usize::from(tables & 15) & 3;
        members.push(index);
    }
    let (start, end, approx) = (usize::from(rest[2 * count]), usize::from(rest[2 * count + 1]), rest[2 * count + 2]);
    let (high, low) = (u32::from(approx >> 4), u32::from(approx & 15));
    if frame.progressive {
        if start > end || end > 63 || (start == 0 && end != 0) || (start > 0 && count != 1) || low > 13 {
            return Err(Error::Corrupt("a progressive scan's band or bits out of range"));
        }
    } else if start != 0 || end != 63 || approx != 0 {
        return Err(Error::Corrupt("a baseline scan that is not the whole of every block"));
    }
    for &index in &members {
        frame.components[index].predictor = 0;
    }
    *eob_run = 0;
    let mut bits = Bits::new(bytes, at);
    // One component alone: its own blocks, in order, as many as hold the
    // picture. Several: MCU by MCU, each component's h x v blocks.
    let single = members.len() == 1;
    let units = if single {
        let c = &frame.components[members[0]];
        c.real_w * c.real_h
    } else {
        frame.mcus_x * frame.mcus_y
    };
    for unit in 0..units {
        if restart_interval > 0 && unit > 0 && unit % restart_interval == 0 {
            bits.restart()?;
            for &index in &members {
                frame.components[index].predictor = 0;
            }
            *eob_run = 0;
        }
        for &index in &members {
            let component = frame.components[index];
            let blocks: Vec<usize> = if single {
                let (x, y) = (unit % component.real_w, unit / component.real_w);
                vec![y * component.blocks_w + x]
            } else {
                let (mx, my) = (unit % frame.mcus_x, unit / frame.mcus_x);
                (0..component.v).flat_map(|v| (0..component.h).map(move |h| (my * component.v + v) * component.blocks_w + mx * component.h + h)).collect()
            };
            for block in blocks {
                let dc_table = dc[component.dc_table].as_ref();
                let ac_table = ac[component.ac_table].as_ref();
                let coefficients = &mut frame.coefficients[index][block];
                let predictor = &mut frame.components[index].predictor;
                if !frame.progressive {
                    baseline_block(&mut bits, coefficients, predictor, dc_table, ac_table)?;
                } else if start == 0 {
                    dc_block(&mut bits, coefficients, predictor, dc_table, high, low)?;
                } else if high == 0 {
                    ac_first(&mut bits, coefficients, ac_table, start, end, low, eob_run)?;
                } else {
                    ac_refine(&mut bits, coefficients, ac_table, start, end, low, eob_run)?;
                }
            }
        }
    }
    Ok(bits.end())
}

fn table<'a>(table: Option<&'a Huffman>) -> Result<&'a Huffman, Error> {
    table.ok_or(Error::Corrupt("a scan uses a Huffman table never given"))
}

fn baseline_block(bits: &mut Bits, block: &mut [i32; 64], predictor: &mut i32, dc: Option<&Huffman>, ac: Option<&Huffman>) -> Result<(), Error> {
    let size = table(dc)?.decode(bits)?;
    *predictor = predictor.wrapping_add(bits.signed(u32::from(size))?);
    block[0] = *predictor;
    let ac = table(ac)?;
    let mut k = 1;
    while k < 64 {
        let symbol = ac.decode(bits)?;
        let (run, size) = (usize::from(symbol >> 4), u32::from(symbol & 15));
        if size == 0 {
            if run != 15 {
                break; // end of block
            }
            k += 16;
            continue;
        }
        k += run;
        if k > 63 {
            return Err(Error::Corrupt("a coefficient past the block's 64th"));
        }
        block[ZIGZAG[k]] = bits.signed(size)?;
        k += 1;
    }
    Ok(())
}

fn dc_block(bits: &mut Bits, block: &mut [i32; 64], predictor: &mut i32, dc: Option<&Huffman>, high: u32, low: u32) -> Result<(), Error> {
    if high == 0 {
        let size = table(dc)?.decode(bits)?;
        *predictor = predictor.wrapping_add(bits.signed(u32::from(size))?);
        block[0] = predictor.wrapping_mul(1 << low);
    } else if bits.bit()? == 1 {
        block[0] |= 1 << low;
    }
    Ok(())
}

fn ac_first(bits: &mut Bits, block: &mut [i32; 64], ac: Option<&Huffman>, start: usize, end: usize, low: u32, eob_run: &mut u32) -> Result<(), Error> {
    if *eob_run > 0 {
        *eob_run -= 1;
        return Ok(());
    }
    let ac = table(ac)?;
    let mut k = start;
    while k <= end {
        let symbol = ac.decode(bits)?;
        let (run, size) = (u32::from(symbol >> 4), u32::from(symbol & 15));
        if size == 0 {
            if run < 15 {
                *eob_run = (1 << run) - 1 + bits.bits(run)?;
                break;
            }
            k += 16;
            continue;
        }
        k += run as usize;
        if k > 63 {
            return Err(Error::Corrupt("a coefficient past the block's 64th"));
        }
        block[ZIGZAG[k]] = bits.signed(size)?.wrapping_mul(1 << low);
        k += 1;
    }
    Ok(())
}

/// A refinement scan of a band (T.81, G.1.2.3): one more bit of each
/// coefficient already non-zero, and new ones of magnitude one.
fn ac_refine(bits: &mut Bits, block: &mut [i32; 64], ac: Option<&Huffman>, start: usize, end: usize, low: u32, eob_run: &mut u32) -> Result<(), Error> {
    let (plus, minus) = (1i32 << low, -1i32 << low);
    let mut k = start;
    // Every non-zero coefficient met gets its correction bit.
    let refine = |bits: &mut Bits, coefficient: &mut i32| -> Result<(), Error> {
        if bits.bit()? == 1 && *coefficient & plus == 0 {
            *coefficient += if *coefficient >= 0 { plus } else { minus };
        }
        Ok(())
    };
    if *eob_run == 0 {
        let ac = table(ac)?;
        while k <= end {
            let symbol = ac.decode(bits)?;
            let (mut run, size) = (i32::from(symbol >> 4), symbol & 15);
            let mut value = 0;
            match size {
                0 => {
                    if run < 15 {
                        *eob_run = (1 << run) + bits.bits(run as u32)?;
                        break;
                    }
                    // ZRL: sixteen zeros skipped (non-zeros refined).
                }
                1 => value = if bits.bit()? == 1 { plus } else { minus },
                _ => return Err(Error::Corrupt("a refinement of more than one bit")),
            }
            while k <= end {
                let coefficient = &mut block[ZIGZAG[k]];
                if *coefficient != 0 {
                    refine(bits, coefficient)?;
                } else {
                    if run == 0 {
                        if value != 0 {
                            *coefficient = value;
                        }
                        k += 1;
                        break;
                    }
                    run -= 1;
                }
                k += 1;
            }
        }
    }
    if *eob_run > 0 {
        // Past the end of block: the non-zero ones still refined.
        while k <= end {
            let coefficient = &mut block[ZIGZAG[k]];
            if *coefficient != 0 {
                refine(bits, coefficient)?;
            }
            k += 1;
        }
        *eob_run -= 1;
    }
    Ok(())
}

/// The coefficients to pixels: dequantised, inverse-transformed, the
/// components enlarged to the picture's size and made RGB.
fn finish(frame: Frame, quant: &[[u16; 64]; 4], adobe_transform: Option<u8>) -> Picture {
    let mut planes: Vec<(Vec<u8>, usize, usize)> = Vec::new();
    for (index, component) in frame.components.iter().enumerate() {
        let (w, h) = (component.blocks_w * 8, component.blocks_h * 8);
        let mut plane = vec![0u8; w * h];
        let q = &quant[component.table];
        for by in 0..component.blocks_h {
            for bx in 0..component.blocks_w {
                let block = &frame.coefficients[index][by * component.blocks_w + bx];
                // Dequantised, and kept to what a real picture's coefficient
                // can be (a broken file's are anything): the transform's
                // sums then stay in range.
                let mut dequantised = [0i64; 64];
                for k in 0..64 {
                    dequantised[ZIGZAG[k]] = (i64::from(block[ZIGZAG[k]]) * i64::from(q[k])).clamp(-(1 << 20), 1 << 20);
                }
                idct(&dequantised, &mut plane[by * 8 * w + bx * 8..], w);
            }
        }
        planes.push((plane, w, h));
    }
    let (width, height) = (frame.width, frame.height);
    let mut pixels = vec![[0u8, 0, 0, 255]; width * height];
    // A sample of component `c` for picture pixel (x, y): its plane is
    // `h/h_max` as wide - enlarged by nearest neighbour, with the chroma
    // centred between the pixels it covers (as libjpeg's "fancy"
    // upsampling does, linearly).
    let sample = |c: usize, x: usize, y: usize| -> i32 {
        let (plane, w, _) = &planes[c];
        let component = &frame.components[c];
        let (sx, sy) = (frame.h_max / component.h, frame.v_max / component.v);
        if sx == 1 && sy == 1 {
            return i32::from(plane[y * w + x]);
        }
        // Linear between the two nearest samples on each axis.
        let fx = (2 * x as i32 + 1) * 1 - sx as i32;
        let fy = (2 * y as i32 + 1) * 1 - sy as i32;
        let (x0, tx) = ((fx.max(0) / (2 * sx as i32)) as usize, fx.max(0) % (2 * sx as i32));
        let (y0, ty) = ((fy.max(0) / (2 * sy as i32)) as usize, fy.max(0) % (2 * sy as i32));
        let w_max = (frame.width * component.h).div_ceil(frame.h_max).max(1);
        let h_max = (frame.height * component.v).div_ceil(frame.v_max).max(1);
        let (x1, y1) = ((x0 + 1).min(w_max - 1), (y0 + 1).min(h_max - 1));
        let (x0, y0) = (x0.min(w_max - 1), y0.min(h_max - 1));
        let at = |x: usize, y: usize| i32::from(plane[y * w + x]);
        let (dx, dy) = (2 * sx as i32, 2 * sy as i32);
        let top = at(x0, y0) * (dx - tx) + at(x1, y0) * tx;
        let bottom = at(x0, y1) * (dx - tx) + at(x1, y1) * tx;
        (top * (dy - ty) + bottom * ty + dx * dy / 2) / (dx * dy)
    };
    let rgb_as_is = adobe_transform == Some(0);
    for y in 0..height {
        for x in 0..width {
            let pixel = &mut pixels[y * width + x];
            if planes.len() == 1 {
                let g = sample(0, x, y) as u8;
                *pixel = [g, g, g, 255];
            } else if rgb_as_is {
                *pixel = [sample(0, x, y) as u8, sample(1, x, y) as u8, sample(2, x, y) as u8, 255];
            } else {
                let (luma, cb, cr) = (sample(0, x, y), sample(1, x, y) - 128, sample(2, x, y) - 128);
                // JFIF's conversion, in fixed point (16 bits of fraction).
                let clamp = |v: i32| ((v + 32768) >> 16).clamp(0, 255) as u8;
                let l = luma << 16;
                *pixel = [clamp(l + 91881 * cr), clamp(l - 22554 * cb - 46802 * cr), clamp(l + 116130 * cb), 255];
            }
        }
    }
    Picture { width: width as u32, height: height as u32, pixels }
}

/// The inverse DCT of one block into `out` (rows `stride` apart), the
/// samples level-shifted back by 128 and clamped - stb_image's.
fn idct(input: &[i64; 64], out: &mut [u8], stride: usize) {
    const fn f2f(x: f64) -> i64 {
        (x * 4096.0 + 0.5) as i64
    }
    let mut v = [0i64; 64];
    // Columns.
    for i in 0..8 {
        let s = |k: usize| input[k * 8 + i];
        if (1..8).all(|k| s(k) == 0) {
            let dc = s(0) * 4;
            for k in 0..8 {
                v[k * 8 + i] = dc;
            }
            continue;
        }
        let (t0, t1, t2, t3, x0, x1, x2, x3) = idct_1d(s(0), s(1), s(2), s(3), s(4), s(5), s(6), s(7), f2f);
        let (x0, x1, x2, x3) = (x0 + 512, x1 + 512, x2 + 512, x3 + 512);
        v[i] = (x0 + t3) >> 10;
        v[56 + i] = (x0 - t3) >> 10;
        v[8 + i] = (x1 + t2) >> 10;
        v[48 + i] = (x1 - t2) >> 10;
        v[16 + i] = (x2 + t1) >> 10;
        v[40 + i] = (x2 - t1) >> 10;
        v[24 + i] = (x3 + t0) >> 10;
        v[32 + i] = (x3 - t0) >> 10;
    }
    // Rows.
    for row in 0..8 {
        let s = |k: usize| v[row * 8 + k];
        let (t0, t1, t2, t3, x0, x1, x2, x3) = idct_1d(s(0), s(1), s(2), s(3), s(4), s(5), s(6), s(7), f2f);
        // The level shift (+128) and rounding, folded into the constant.
        let bias = 65536 + (128 << 17);
        let (x0, x1, x2, x3) = (x0 + bias, x1 + bias, x2 + bias, x3 + bias);
        let clamp = |x: i64| (x >> 17).clamp(0, 255) as u8;
        let line = &mut out[row * stride..row * stride + 8];
        line[0] = clamp(x0 + t3);
        line[7] = clamp(x0 - t3);
        line[1] = clamp(x1 + t2);
        line[6] = clamp(x1 - t2);
        line[2] = clamp(x2 + t1);
        line[5] = clamp(x2 - t1);
        line[3] = clamp(x3 + t0);
        line[4] = clamp(x3 - t0);
    }
}

/// One dimension of the inverse DCT (stb_image's STBI__IDCT_1D).
#[allow(clippy::too_many_arguments)]
fn idct_1d(s0: i64, s1: i64, s2: i64, s3: i64, s4: i64, s5: i64, s6: i64, s7: i64, f2f: impl Fn(f64) -> i64) -> (i64, i64, i64, i64, i64, i64, i64, i64) {
    let (p2, p3) = (s2, s6);
    let p1 = (p2 + p3)*(f2f(0.5411961));
    let t2 = p1 + p3*(f2f(-1.847759065));
    let t3 = p1 + p2*(f2f(0.765366865));
    let (p2, p3) = (s0, s4);
    let t0 = (p2 + p3)*4096;
    let t1 = (p2 - p3)*4096;
    let (x0, x3, x1, x2) = (t0 + t3, t0 - t3, t1 + t2, t1 - t2);
    let (mut t0, mut t1, mut t2, mut t3) = (s7, s5, s3, s1);
    let p3 = t0 + t2;
    let p4 = t1 + t3;
    let p1 = t0 + t3;
    let p2 = t1 + t2;
    let p5 = (p3 + p4)*(f2f(1.175875602));
    t0 = t0*(f2f(0.298631336));
    t1 = t1*(f2f(2.053119869));
    t2 = t2*(f2f(3.072711026));
    t3 = t3*(f2f(1.501321110));
    let p1 = p5 + p1*(f2f(-0.899976223));
    let p2 = p5 + p2*(f2f(-2.562915447));
    let p3 = p3*(f2f(-1.961570560));
    let p4 = p4*(f2f(-0.390180644));
    (t0 + p1 + p3, t1 + p2 + p4, t2 + p2 + p3, t3 + p1 + p4, x0, x1, x2, x3)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a decoded picture is from libjpeg-turbo's (`sharp`, which
    /// made the files): the mean difference of a sample, and the largest.
    fn distance(jpeg: &[u8], reference: &[u8]) -> (f64, u8) {
        let picture = decode(jpeg, Limits::default()).unwrap();
        assert_eq!((picture.width, picture.height), (37, 29));
        let got: Vec<u8> = picture.pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        assert_eq!(got.len(), reference.len());
        let total: u64 = got.iter().zip(reference).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        let most = got.iter().zip(reference).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        (total as f64 / got.len() as f64, most)
    }

    #[test]
    fn baseline_progressive_and_grey_pictures_match_libjpegs() {
        let cases: [(&str, &[u8], &[u8]); 5] = [
            ("base444", include_bytes!("../testdata/base444.jpg"), include_bytes!("../testdata/base444.rgb")),
            ("base420", include_bytes!("../testdata/base420.jpg"), include_bytes!("../testdata/base420.rgb")),
            ("prog420", include_bytes!("../testdata/prog420.jpg"), include_bytes!("../testdata/prog420.rgb")),
            ("prog444", include_bytes!("../testdata/prog444.jpg"), include_bytes!("../testdata/prog444.rgb")),
            ("grey", include_bytes!("../testdata/grey.jpg"), include_bytes!("../testdata/grey.rgb")),
        ];
        for (name, jpeg, reference) in cases {
            let (mean, most) = distance(jpeg, reference);
            // The IDCTs differ in their last bit; the chroma enlarging a
            // little more where colours meet.
            assert!(mean < 2.0 && most <= 40, "{name}: mean {mean}, most {most}");
        }
    }

    #[test]
    fn broken_files_are_errors_never_panics() {
        let jpeg = include_bytes!("../testdata/prog420.jpg");
        assert_eq!(decode(&jpeg[..2], Limits::default()), Err(Error::Truncated));
        assert_eq!(decode(b"\x89PNG", Limits::default()), Err(Error::NotThisFormat));
        assert_eq!(decode(jpeg, Limits { side: 30, pixels: 10_000 }), Err(Error::TooBig));
        for name in ["base420", "prog444"] {
            let jpeg: &[u8] = if name == "base420" { include_bytes!("../testdata/base420.jpg") } else { include_bytes!("../testdata/prog444.jpg") };
            for at in 2..jpeg.len() {
                for flip in [0x01, 0x80, 0xFF] {
                    let mut bytes = jpeg.to_vec();
                    bytes[at] ^= flip;
                    let _ = decode(&bytes, Limits::default());
                }
            }
            // Cut anywhere.
            for end in 0..jpeg.len() {
                let _ = decode(&jpeg[..end], Limits::default());
            }
        }
    }

    #[test]
    fn fractional_sampling_is_refused() {
        // Found by fuzzing the AVI reader (video-1): components sampled
        // 1x1, 3x3 and 3x2 - the third's 2 does not divide the largest
        // vertical 3, its plane is two thirds of the picture's height, and
        // the enlarging read past its end. libjpeg refuses these too.
        let jpeg = include_bytes!("../testdata/fractional.jpg");
        assert_eq!(decode(jpeg, Limits::default()), Err(Error::Unsupported("a JPEG sampled in fractions")));
    }

    #[test]
    fn huffman_tables_that_cannot_be_are_refused() {
        // Three codes of one bit.
        let mut counts = [0u8; 16];
        counts[0] = 3;
        assert!(Huffman::new(&counts, &[1, 2, 3]).is_err());
    }
}
