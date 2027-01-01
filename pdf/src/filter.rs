//! Stream filters (ISO 32000-1, 7.4): what a stream's bytes are decoded
//! with. Every output bounded by `max` before it is allocated further.

use alloc::vec::Vec;

use crate::object::{Dict, Object};
use crate::{Error, Result};

/// A filter only pictures have: the bytes before it are handed to the
/// picture's decoder, not decoded here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PictureCodec {
    Dct,
    /// JPX, JBIG2, CCITT: not read (the picture is not drawn).
    Unsupported,
}

/// One filter, by its name (long or the inline-image abbreviation).
pub fn decode_one(name: &[u8], data: &[u8], parms: Option<&Dict>, max: usize) -> Result<Vec<u8>> {
    let out = match name {
        b"FlateDecode" | b"Fl" => flate(data, max)?,
        b"LZWDecode" | b"LZW" => {
            let early = parms.and_then(|p| p.get(b"EarlyChange")).and_then(Object::as_int).unwrap_or(1) != 0;
            lzw(data, max, early)?
        }
        b"ASCIIHexDecode" | b"AHx" => ascii_hex(data, max)?,
        b"ASCII85Decode" | b"A85" => ascii85(data, max)?,
        b"RunLengthDecode" | b"RL" => run_length(data, max)?,
        _ => return Err(Error::Broken("a filter this does not read")),
    };
    match name {
        b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW" => predict(out, parms),
        _ => Ok(out),
    }
}

pub fn picture_codec(name: &[u8]) -> Option<PictureCodec> {
    match name {
        b"DCTDecode" | b"DCT" => Some(PictureCodec::Dct),
        b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode" | b"CCF" => Some(PictureCodec::Unsupported),
        _ => None,
    }
}

/// zlib's wrapper, or none (some writers leave it out), or a stream cut
/// short: what could be read is kept.
fn flate(data: &[u8], max: usize) -> Result<Vec<u8>> {
    // Too big is final: tried again raw it would inflate as far again.
    let too_big = || Error::TooBig("a stream decoded");
    match image::inflate::zlib(data, max) {
        Ok(out) => return Ok(out),
        Err(image::Error::TooBig) => return Err(too_big()),
        Err(_) => {}
    }
    if data.len() > 2 {
        match image::inflate::inflate(&data[2..], max) {
            Ok(out) => return Ok(out),
            Err(image::Error::TooBig) => return Err(too_big()),
            Err(_) => {}
        }
    }
    image::inflate::inflate(data, max).map_err(|e| match e {
        image::Error::TooBig => Error::TooBig("a stream decoded"),
        _ => Error::Broken("a Flate stream that does not inflate"),
    })
}

fn push(out: &mut Vec<u8>, b: u8, max: usize) -> Result<()> {
    if out.len() >= max {
        return Err(Error::TooBig("a stream decoded"));
    }
    out.push(b);
    Ok(())
}

fn ascii_hex(data: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut high: Option<u8> = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => continue,
        };
        match high.take() {
            Some(h) => push(&mut out, h << 4 | v, max)?,
            None => high = Some(v),
        }
    }
    if let Some(h) = high {
        push(&mut out, h << 4, max)?;
    }
    Ok(out)
}

fn ascii85(data: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = [0u8; 5];
    let mut n = 0;
    let mut i = 0;
    if data.starts_with(b"<~") {
        i = 2;
    }
    while i < data.len() {
        let b = data[i];
        i += 1;
        match b {
            b'~' => break,
            b'z' if n == 0 => {
                for _ in 0..4 {
                    push(&mut out, 0, max)?;
                }
            }
            b'!'..=b'u' => {
                group[n] = b - b'!';
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u64, |v, &d| v * 85 + u64::from(d));
                    for byte in (v as u32).to_be_bytes() {
                        push(&mut out, byte, max)?;
                    }
                    n = 0;
                }
            }
            _ => {}
        }
    }
    if n > 1 {
        for slot in group.iter_mut().skip(n) {
            *slot = 84;
        }
        let v = group.iter().fold(0u64, |v, &d| v * 85 + u64::from(d));
        for &byte in (v as u32).to_be_bytes().iter().take(n - 1) {
            push(&mut out, byte, max)?;
        }
    }
    Ok(out)
}

fn run_length(data: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let length = data[i];
        i += 1;
        match length {
            128 => break,
            0..=127 => {
                let count = usize::from(length) + 1;
                let end = (i + count).min(data.len());
                for &b in &data[i..end] {
                    push(&mut out, b, max)?;
                }
                i = end;
            }
            _ => {
                let Some(&b) = data.get(i) else { break };
                i += 1;
                for _ in 0..(257 - usize::from(length)) {
                    push(&mut out, b, max)?;
                }
            }
        }
    }
    Ok(out)
}

/// LZW (7.4.4): 9 to 12-bit codes, 256 clears, 257 ends; `early`, the
/// code width grows one code early (the default).
fn lzw(data: &[u8], max: usize, early: bool) -> Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    // The table: each entry a (prefix code, last byte, length).
    let mut prefix = [0u16; 4096];
    let mut last = [0u8; 4096];
    let mut length = [0u16; 4096];
    for c in 0..256 {
        last[c] = c as u8;
        length[c] = 1;
    }
    let mut next = 258usize;
    let mut width = 9u32;
    let mut previous: Option<u16> = None;
    let (mut bits, mut count, mut at) = (0u32, 0u32, 0usize);
    let mut scratch: Vec<u8> = Vec::new();
    loop {
        while count < width {
            let Some(&b) = data.get(at) else { return Ok(out) };
            at += 1;
            bits = bits << 8 | u32::from(b);
            count += 8;
        }
        let code = ((bits >> (count - width)) & ((1 << width) - 1)) as usize;
        count -= width;
        bits &= (1 << count) - 1;
        if code == 256 {
            next = 258;
            width = 9;
            previous = None;
            continue;
        }
        if code == 257 {
            return Ok(out);
        }
        // The string for `code`, written out backwards.
        let string = |c: usize, scratch: &mut Vec<u8>| {
            scratch.clear();
            let mut c = c;
            let mut guard = 0;
            loop {
                scratch.push(last[c]);
                if length[c] <= 1 || guard > 4096 {
                    break;
                }
                c = usize::from(prefix[c]);
                guard += 1;
            }
            scratch.reverse();
        };
        let first;
        if code < next && (code < 256 || length[code] > 0) {
            string(code, &mut scratch);
            first = scratch[0];
        } else if code == next {
            let Some(p) = previous else { return Err(Error::Broken("an LZW code before its table entry")) };
            string(usize::from(p), &mut scratch);
            first = scratch[0];
            scratch.push(first);
        } else {
            return Err(Error::Broken("an LZW code past the table"));
        }
        if out.len() + scratch.len() > max {
            return Err(Error::TooBig("a stream decoded"));
        }
        out.extend_from_slice(&scratch);
        if let Some(p) = previous {
            if next < 4096 {
                prefix[next] = p;
                last[next] = first;
                length[next] = length[usize::from(p)].saturating_add(1);
                next += 1;
            }
        }
        previous = Some(code as u16);
        let grow = if early { next + 1 } else { next };
        width = match grow {
            ..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
    }
}

/// The predictors (7.4.4.4): TIFF's 2 (8 bits a component) and PNG's
/// 10-15 (each row its own filter byte).
fn predict(data: Vec<u8>, parms: Option<&Dict>) -> Result<Vec<u8>> {
    let Some(parms) = parms else { return Ok(data) };
    let get = |key: &[u8], default: i64| parms.get(key).and_then(Object::as_int).unwrap_or(default);
    let predictor = get(b"Predictor", 1);
    if predictor < 2 {
        return Ok(data);
    }
    let colors = get(b"Colors", 1).clamp(1, 32) as usize;
    let bpc = get(b"BitsPerComponent", 8).clamp(1, 16) as usize;
    let columns = get(b"Columns", 1).clamp(1, 1 << 24) as usize;
    let bytes_per_pixel = (colors * bpc).div_ceil(8);
    // A row no longer than the data (which holds one row at most then):
    // /Columns from the file must not size an allocation.
    let row = (colors * bpc * columns).div_ceil(8).min(data.len().max(1));
    if predictor == 2 {
        if bpc != 8 {
            return Ok(data);
        }
        let mut data = data;
        for line in data.chunks_mut(row) {
            for i in bytes_per_pixel..line.len() {
                line[i] = line[i].wrapping_add(line[i - bytes_per_pixel]);
            }
        }
        return Ok(data);
    }
    let mut out = Vec::with_capacity(data.len());
    let mut previous = alloc::vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        let (&kind, bytes) = match chunk.split_first() {
            Some(split) => split,
            None => break,
        };
        let mut line = alloc::vec![0u8; row];
        line[..bytes.len()].copy_from_slice(bytes);
        for i in 0..row {
            let a = if i >= bytes_per_pixel { line[i - bytes_per_pixel] } else { 0 };
            let b = previous[i];
            let c = if i >= bytes_per_pixel { previous[i - bytes_per_pixel] } else { 0 };
            let add = match kind {
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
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
                _ => 0,
            };
            line[i] = line[i].wrapping_add(add);
        }
        out.extend_from_slice(&line[..bytes.len()]);
        previous = line;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_filters() {
        assert_eq!(ascii_hex(b"48 65 6c6c6f>", 100).unwrap(), b"Hello");
        assert_eq!(ascii_hex(b"4", 100).unwrap(), b"\x40");
        assert_eq!(ascii85(b"87cURD]i,\"Ebo7~>", 100).unwrap(), b"Hello World");
        assert_eq!(ascii85(b"z~>", 100).unwrap(), b"\0\0\0\0");
        assert_eq!(run_length(&[2, b'a', b'b', b'c', 254, b'x', 128], 100).unwrap(), b"abcxxx");
        assert!(run_length(&[129, b'x'], 10).is_err(), "128 bytes past the bound of 10");
    }

    #[test]
    fn lzw_the_specifications_example() {
        // ISO 32000-1, 7.4.4.2: 45 45 45 45 45 65 45 45 45 66.
        let coded = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
        assert_eq!(lzw(&coded, 100, true).unwrap(), [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
        assert!(lzw(&[0xff; 64], 100, true).is_err() || lzw(&[0xff; 64], 100, true).unwrap().len() <= 100);
    }

    #[test]
    fn png_predictors() {
        let mut parms = Dict::default();
        parms.0.push((b"Predictor"[..].into(), Object::Int(12)));
        parms.0.push((b"Columns"[..].into(), Object::Int(3)));
        // Row 1 "up" over zeros, row 2 "up" adds row 1.
        let data = alloc::vec![2, 1, 2, 3, 2, 1, 1, 1];
        assert_eq!(predict(data, Some(&parms)).unwrap(), [1, 2, 3, 2, 3, 4]);
    }
}
