//! PNG (the W3C's Portable Network Graphics, third edition): a signature,
//! then chunks - each a length, a type, data and a CRC.
//!
//! What is read: IHDR (the size, bit depth, colour type, interlacing),
//! PLTE (a palette), tRNS (transparency: a palette's alphas, or the one
//! grey or RGB value that is transparent), the IDAT chunks (the image,
//! zlib-compressed, in as many chunks as the writer liked), IEND. Every
//! other chunk is skipped - but a critical one this decoder does not
//! know (its type's first letter upper case) is an error, as the format
//! asks. Every chunk's CRC is checked.
//!
//! The image is rows, each a filter byte and then its bytes, filtered
//! against the row above (none, sub, up, average, Paeth). Interlaced
//! (Adam7), it is seven smaller images, each of every eighth, fourth or
//! second pixel. Samples of 1, 2, 4, 8 or 16 bits; grey, RGB, a palette,
//! grey with alpha, RGBA. All become 8-bit RGBA: 16-bit samples keep
//! their high byte, smaller ones are scaled to the full 0..255.

use alloc::vec;
use alloc::vec::Vec;

use crate::{inflate, Error, Limits, Picture};

pub const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];

/// The colour types, and how many samples a pixel has.
fn channels(colour: u8) -> Option<usize> {
    match colour {
        0 => Some(1), // grey
        2 => Some(3), // RGB
        3 => Some(1), // palette index
        4 => Some(2), // grey and alpha
        6 => Some(4), // RGBA
        _ => None,
    }
}

/// The Adam7 passes: where each starts, and its steps across and down.
const PASSES: [(usize, usize, usize, usize); 7] = [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

struct Header {
    width: u32,
    height: u32,
    depth: u8,
    colour: u8,
    interlaced: bool,
}

pub fn decode(bytes: &[u8], limits: Limits) -> Result<Picture, Error> {
    if !bytes.starts_with(&SIGNATURE) {
        return Err(Error::NotThisFormat);
    }
    let mut at = SIGNATURE.len();
    let mut header: Option<Header> = None;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut alphas: Vec<u8> = Vec::new();
    let mut transparent: Option<[u16; 3]> = None;
    let mut data = Vec::new();
    loop {
        let head = bytes.get(at..at + 8).ok_or(Error::Truncated)?;
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind: [u8; 4] = [head[4], head[5], head[6], head[7]];
        let body = bytes.get(at + 8..at.checked_add(8 + length).ok_or(Error::Truncated)?).ok_or(Error::Truncated)?;
        let crc_at = at + 8 + length;
        let crc = bytes.get(crc_at..crc_at + 4).ok_or(Error::Truncated)?;
        if crc32(&bytes[at + 4..crc_at]) != u32::from_be_bytes([crc[0], crc[1], crc[2], crc[3]]) {
            return Err(Error::Corrupt("a chunk's CRC does not match"));
        }
        at = crc_at + 4;
        match &kind {
            b"IHDR" => {
                let [w0, w1, w2, w3, h0, h1, h2, h3, depth, colour, compression, filter, interlace] = *body else {
                    return Err(Error::Corrupt("IHDR is not 13 bytes"));
                };
                let (width, height) = (u32::from_be_bytes([w0, w1, w2, w3]), u32::from_be_bytes([h0, h1, h2, h3]));
                let depth_ok = match colour {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    2 | 4 | 6 => matches!(depth, 8 | 16),
                    _ => false,
                };
                if !depth_ok || compression != 0 || filter != 0 || interlace > 1 {
                    return Err(Error::Corrupt("IHDR asks for what PNG does not have"));
                }
                limits.check(width, height)?;
                header = Some(Header { width, height, depth, colour, interlaced: interlace == 1 });
            }
            b"PLTE" => {
                if body.len() % 3 != 0 || body.len() > 3 * 256 {
                    return Err(Error::Corrupt("a palette of a length PNG does not have"));
                }
                palette = body.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
            }
            b"tRNS" => match header.as_ref().map(|h| h.colour) {
                Some(3) => alphas = body.to_vec(),
                Some(0) if body.len() == 2 => transparent = Some([u16::from_be_bytes([body[0], body[1]]); 3]),
                Some(2) if body.len() == 6 => {
                    let value = |n: usize| u16::from_be_bytes([body[2 * n], body[2 * n + 1]]);
                    transparent = Some([value(0), value(1), value(2)]);
                }
                _ => return Err(Error::Corrupt("tRNS where it cannot be")),
            },
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" => break,
            // A critical chunk not known here: the picture cannot be right.
            _ if kind[0].is_ascii_uppercase() => return Err(Error::Unsupported("a critical PNG chunk this decoder does not know")),
            _ => {}
        }
    }
    let header = header.ok_or(Error::Corrupt("no IHDR"))?;
    if header.colour == 3 && palette.is_empty() {
        return Err(Error::Corrupt("a palette picture with no palette"));
    }
    let channels = channels(header.colour).ok_or(Error::Corrupt("a colour type PNG does not have"))?;
    let bits_per_pixel = channels * usize::from(header.depth);
    let (width, height) = (header.width as usize, header.height as usize);
    // How many bytes the filtered image is, at most: so the inflater is
    // stopped before it can make more.
    let row_bytes = |w: usize| (w * bits_per_pixel).div_ceil(8);
    let expected = if header.interlaced {
        PASSES
            .iter()
            .map(|&(x0, y0, dx, dy)| {
                let (w, h) = (width.saturating_sub(x0).div_ceil(dx), height.saturating_sub(y0).div_ceil(dy));
                if w == 0 || h == 0 { 0 } else { h * (1 + row_bytes(w)) }
            })
            .sum()
    } else {
        height * (1 + row_bytes(width))
    };
    let raw = inflate::zlib(&data, expected)?;
    if raw.len() < expected {
        return Err(Error::Truncated);
    }
    let mut pixels = vec![[0u8; 4]; width * height];
    let sample = Sampler { depth: header.depth, colour: header.colour, palette: &palette, alphas: &alphas, transparent };
    if header.interlaced {
        let mut at = 0;
        for &(x0, y0, dx, dy) in &PASSES {
            let (w, h) = (width.saturating_sub(x0).div_ceil(dx), height.saturating_sub(y0).div_ceil(dy));
            if w == 0 || h == 0 {
                continue;
            }
            let size = h * (1 + row_bytes(w));
            let rows = unfilter(&raw[at..at + size], h, row_bytes(w), bits_per_pixel.div_ceil(8))?;
            at += size;
            for y in 0..h {
                let row = &rows[y * row_bytes(w)..(y + 1) * row_bytes(w)];
                for x in 0..w {
                    pixels[(y0 + y * dy) * width + x0 + x * dx] = sample.pixel(row, x)?;
                }
            }
        }
    } else {
        let rows = unfilter(&raw[..expected], height, row_bytes(width), bits_per_pixel.div_ceil(8))?;
        for y in 0..height {
            let row = &rows[y * row_bytes(width)..(y + 1) * row_bytes(width)];
            for x in 0..width {
                pixels[y * width + x] = sample.pixel(row, x)?;
            }
        }
    }
    Ok(Picture { width: header.width, height: header.height, pixels })
}

/// The rows of an image of `height` rows of `stride` bytes, each after
/// its filter byte, unfiltered; `bpp` is the bytes a pixel is (at least
/// one) - how far back "the pixel to the left" is.
fn unfilter(raw: &[u8], height: usize, stride: usize, bpp: usize) -> Result<Vec<u8>, Error> {
    let mut out = vec![0u8; height * stride];
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        let (done, rest) = out.split_at_mut(y * stride);
        let previous = if y > 0 { &done[(y - 1) * stride..] } else { &[][..] };
        let row = &mut rest[..stride];
        for i in 0..stride {
            let a = if i >= bpp { row[i - bpp] } else { 0 };
            let b = previous.get(i).copied().unwrap_or(0);
            let c = if i >= bpp { previous.get(i - bpp).copied().unwrap_or(0) } else { 0 };
            let predicted = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => paeth(a, b, c),
                _ => return Err(Error::Corrupt("a row filter PNG does not have")),
            };
            row[i] = line[i].wrapping_add(predicted);
        }
    }
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Reads pixel `x` of an unfiltered row, as RGBA.
struct Sampler<'a> {
    depth: u8,
    colour: u8,
    palette: &'a [[u8; 3]],
    alphas: &'a [u8],
    transparent: Option<[u16; 3]>,
}

impl Sampler<'_> {
    /// Sample `n` of a row, as it is (1 to 16 bits).
    fn raw(&self, row: &[u8], n: usize) -> u16 {
        match self.depth {
            16 => u16::from_be_bytes([row[2 * n], row[2 * n + 1]]),
            8 => u16::from(row[n]),
            d => {
                let bit = n * usize::from(d);
                let shift = 8 - usize::from(d) - bit % 8;
                u16::from((row[bit / 8] >> shift) & ((1u8 << d) - 1))
            }
        }
    }

    /// A sample scaled to 8 bits.
    fn eight(&self, value: u16) -> u8 {
        match self.depth {
            16 => (value >> 8) as u8,
            8 => value as u8,
            d => (u32::from(value) * 255 / ((1 << d) - 1)) as u8,
        }
    }

    fn pixel(&self, row: &[u8], x: usize) -> Result<[u8; 4], Error> {
        Ok(match self.colour {
            0 => {
                let v = self.raw(row, x);
                let g = self.eight(v);
                [g, g, g, if self.transparent.is_some_and(|t| t[0] == v) { 0 } else { 255 }]
            }
            2 => {
                let v = [self.raw(row, 3 * x), self.raw(row, 3 * x + 1), self.raw(row, 3 * x + 2)];
                [self.eight(v[0]), self.eight(v[1]), self.eight(v[2]), if self.transparent == Some(v) { 0 } else { 255 }]
            }
            3 => {
                let index = usize::from(self.raw(row, x));
                let [r, g, b] = *self.palette.get(index).ok_or(Error::Corrupt("a palette index past the palette"))?;
                [r, g, b, self.alphas.get(index).copied().unwrap_or(255)]
            }
            4 => {
                let g = self.eight(self.raw(row, 2 * x));
                [g, g, g, self.eight(self.raw(row, 2 * x + 1))]
            }
            _ => {
                let s = |c: usize| self.eight(self.raw(row, 4 * x + c));
                [s(0), s(1), s(2), s(3)]
            }
        })
    }
}

/// CRC-32 (ISO 3309, as zlib's), bit by bit: chunks are small.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! case {
        ($name:literal) => {
            (
                $name,
                &include_bytes!(concat!("../testdata/", $name, ".png"))[..],
                &include_bytes!(concat!("../testdata/", $name, ".rgba"))[..],
            )
        };
    }

    #[test]
    fn every_colour_type_depth_filter_and_interlacing_decodes_exactly() {
        // Made by testdata's generator (python, zlib): 13x11, every row a
        // filter in turn, the IDAT split in two around a tEXt chunk.
        let cases = [
            case!("grey1"),
            case!("grey2"),
            case!("grey4"),
            case!("grey8"),
            case!("grey16"),
            case!("grey8-trns"),
            case!("rgb8"),
            case!("rgb16"),
            case!("rgb8-trns"),
            case!("rgba8"),
            case!("rgba16"),
            case!("greya8"),
            case!("greya16"),
            case!("palette1"),
            case!("palette2"),
            case!("palette4"),
            case!("palette8"),
            case!("palette4-trns"),
            case!("rgba8-adam7"),
            case!("grey2-adam7"),
            case!("palette8-adam7"),
        ];
        for (name, png, rgba) in cases {
            let picture = decode(png, Limits::default()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!((picture.width, picture.height), (13, 11), "{name}");
            let got: Vec<u8> = picture.pixels.iter().flatten().copied().collect();
            assert_eq!(got, rgba, "{name}");
        }
    }

    #[test]
    fn broken_files_are_errors() {
        let png = include_bytes!("../testdata/rgb8.png");
        assert_eq!(decode(&png[..20], Limits::default()), Err(Error::Truncated));
        assert_eq!(decode(b"not a png", Limits::default()), Err(Error::NotThisFormat));
        let mut wrong = png.to_vec();
        wrong[20] ^= 1; // inside IHDR: its CRC no longer matches
        assert!(matches!(decode(&wrong, Limits::default()), Err(Error::Corrupt(_))));
        assert_eq!(decode(png, Limits { side: 12, pixels: 1000 }), Err(Error::TooBig));
        // Every byte flipped in turn: an error or a picture, never a panic.
        for at in 0..png.len() {
            let mut bytes = png.to_vec();
            bytes[at] ^= 0x5A;
            let _ = decode(&bytes, Limits::default());
        }
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(paeth(10, 20, 15), 15);
    }
}
