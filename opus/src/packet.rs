//! An Opus packet's table-of-contents byte and how its frames are packed
//! (RFC 6716 section 3), and the self-delimiting form multistream
//! packets use for all but their last stream (appendix B). Follows the
//! RFC's text and its requirements R1-R7; libopus's src/opus.c
//! (opus_packet_parse_impl) was the model for the order of the checks.

use crate::Error;

/// Which of the three codecs a frame uses (3.1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Silk,
    Hybrid,
    Celt,
}

/// The audio bandwidth (3.1): NB 4 kHz, MB 6 kHz, WB 8 kHz, SWB 12 kHz,
/// FB 20 kHz.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Bandwidth {
    Narrow,
    Medium,
    Wide,
    SuperWide,
    Full,
}

/// The table-of-contents byte, read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Toc {
    pub mode: Mode,
    pub bandwidth: Bandwidth,
    /// Samples a frame, at 48 kHz: 120 (2.5 ms) to 2880 (60 ms).
    pub frame_samples: usize,
    pub stereo: bool,
    /// The frame-count code c, 0 to 3.
    pub code: u8,
}

impl Toc {
    pub fn read(toc: u8) -> Toc {
        let config = toc >> 3;
        let (mode, bandwidth, frame_samples) = match config {
            0..=11 => {
                let bw = match config / 4 {
                    0 => Bandwidth::Narrow,
                    1 => Bandwidth::Medium,
                    _ => Bandwidth::Wide,
                };
                (Mode::Silk, bw, [480, 960, 1920, 2880][usize::from(config % 4)])
            }
            12..=15 => {
                let bw = if config < 14 { Bandwidth::SuperWide } else { Bandwidth::Full };
                (Mode::Hybrid, bw, [480, 960][usize::from(config % 2)])
            }
            _ => {
                let bw = match (config - 16) / 4 {
                    0 => Bandwidth::Narrow,
                    1 => Bandwidth::Wide,
                    2 => Bandwidth::SuperWide,
                    _ => Bandwidth::Full,
                };
                (Mode::Celt, bw, [120, 240, 480, 960][usize::from(config % 4)])
            }
        };
        Toc { mode, bandwidth, frame_samples, stereo: toc & 4 != 0, code: toc & 3 }
    }
}

/// The most frames a packet can have: 120 ms of 2.5 ms frames.
pub const MAX_FRAMES: usize = 48;
/// The largest frame (R2).
pub const MAX_FRAME_BYTES: usize = 1275;

/// A packet split into its frames.
#[derive(Clone, Debug)]
pub struct Packet<'a> {
    pub toc: Toc,
    frames: [&'a [u8]; MAX_FRAMES],
    count: usize,
    /// Bytes the packet took (for a self-delimited one, where the next
    /// stream's starts), padding included.
    pub length: usize,
}

impl<'a> Packet<'a> {
    pub fn frames(&self) -> &[&'a [u8]] {
        &self.frames[..self.count]
    }

    /// Samples a channel the whole packet holds, at 48 kHz.
    pub fn samples(&self) -> usize {
        self.count * self.toc.frame_samples
    }
}

/// A frame's length in one or two bytes (3.2.1): Ok((length, bytes)).
fn frame_length(data: &[u8]) -> Result<(usize, usize), Error> {
    match data {
        [] => Err(Error::Truncated),
        [b, ..] if *b < 252 => Ok((usize::from(*b), 1)),
        [_] => Err(Error::Truncated),
        [b0, b1, ..] => Ok((4 * usize::from(*b1) + usize::from(*b0), 2)),
    }
}

fn bad(why: &'static str) -> Error {
    Error::Corrupt(why)
}

/// Splits `data` into its frames. `self_delimited` reads the form of
/// appendix B (an extra length for the last frame), which ends before
/// the end of `data`.
pub fn parse(data: &[u8], self_delimited: bool) -> Result<Packet<'_>, Error> {
    let (&toc_byte, mut rest) = data.split_first().ok_or(Error::Truncated)?;
    let toc = Toc::read(toc_byte);
    let mut sizes = [0usize; MAX_FRAMES];
    let mut pad = 0usize;
    let count;
    let mut cbr = false;
    // The bytes left for the frames after the headers (and padding).
    let mut len = rest.len();
    let mut last_size = len;
    match toc.code {
        0 => count = 1,
        1 => {
            count = 2;
            cbr = true;
            if !self_delimited {
                if len % 2 != 0 {
                    return Err(bad("two equal frames in an odd number of bytes"));
                }
                last_size = len / 2;
                sizes[0] = last_size;
            }
        }
        2 => {
            count = 2;
            let (size, bytes) = frame_length(rest)?;
            len -= bytes;
            if size > len {
                return Err(bad("a frame longer than its packet"));
            }
            rest = &rest[bytes..];
            sizes[0] = size;
            last_size = len - size;
        }
        _ => {
            let (&ch, after) = rest.split_first().ok_or(Error::Truncated)?;
            rest = after;
            len -= 1;
            count = usize::from(ch & 0x3f);
            if count == 0 {
                return Err(bad("a packet of no frames"));
            }
            if count * toc.frame_samples > 5760 {
                return Err(bad("a packet longer than 120 ms"));
            }
            if ch & 0x40 != 0 {
                // Padding: bytes of 255 add 254 and go on; the last says
                // how many more (3.2.5).
                loop {
                    if len == 0 {
                        // What is left is all padding already.
                        return Err(bad("more padding than the packet has"));
                    }
                    let (&p, after) = rest.split_first().ok_or(Error::Truncated)?;
                    rest = after;
                    len -= 1;
                    let n = if p == 255 { 254 } else { usize::from(p) };
                    if n > len {
                        return Err(bad("more padding than the packet has"));
                    }
                    len -= n;
                    pad += n;
                    if p != 255 {
                        break;
                    }
                }
            }
            cbr = ch & 0x80 == 0;
            if !cbr {
                last_size = len;
                for size in sizes.iter_mut().take(count - 1) {
                    let (s, bytes) = frame_length(&rest[..len.min(rest.len())])?;
                    len -= bytes;
                    if s > len {
                        return Err(bad("a frame longer than its packet"));
                    }
                    rest = &rest[bytes..];
                    *size = s;
                    last_size = last_size.checked_sub(bytes + s).ok_or(bad("frames longer than their packet"))?;
                }
            } else if !self_delimited {
                last_size = len / count;
                if last_size * count != len {
                    return Err(bad("equal frames that do not divide the packet"));
                }
                for size in sizes.iter_mut().take(count - 1) {
                    *size = last_size;
                }
            }
        }
    }
    if self_delimited {
        let (size, bytes) = frame_length(&rest[..len.min(rest.len())])?;
        len -= bytes;
        if size > len {
            return Err(bad("a frame longer than its packet"));
        }
        rest = &rest[bytes..];
        if cbr {
            if size * count > len {
                return Err(bad("frames longer than their packet"));
            }
            for s in sizes.iter_mut().take(count - 1) {
                *s = size;
            }
        } else if bytes + size > last_size {
            return Err(bad("a frame longer than its packet"));
        }
        sizes[count - 1] = size;
    } else {
        if last_size > MAX_FRAME_BYTES {
            return Err(bad("a frame of more than 1275 bytes"));
        }
        sizes[count - 1] = last_size;
    }
    let mut frames: [&[u8]; MAX_FRAMES] = [&[]; MAX_FRAMES];
    let mut at = 0usize;
    for (frame, &size) in frames.iter_mut().zip(&sizes).take(count) {
        if size > MAX_FRAME_BYTES {
            return Err(bad("a frame of more than 1275 bytes"));
        }
        *frame = rest.get(at..at + size).ok_or(Error::Truncated)?;
        at += size;
    }
    let length = data.len() - rest.len() + at + pad;
    Ok(Packet { toc, frames, count, length })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_bytes() {
        let t = Toc::read(0b00001_0_00);
        assert_eq!((t.mode, t.bandwidth, t.frame_samples, t.stereo), (Mode::Silk, Bandwidth::Narrow, 960, false));
        let t = Toc::read(0b01111_1_01);
        assert_eq!((t.mode, t.bandwidth, t.frame_samples, t.stereo, t.code), (Mode::Hybrid, Bandwidth::Full, 960, true, 1));
        let t = Toc::read(0b10100_0_11);
        assert_eq!((t.mode, t.bandwidth, t.frame_samples, t.code), (Mode::Celt, Bandwidth::Wide, 120, 3));
        let t = Toc::read(0b01011_0_00);
        assert_eq!((t.mode, t.bandwidth, t.frame_samples), (Mode::Silk, Bandwidth::Wide, 2880));
    }

    #[test]
    fn the_four_codes() {
        // Code 0: one frame, the rest of the packet.
        let p = parse(&[0x00, 1, 2, 3], false).unwrap();
        assert_eq!(p.frames(), [&[1u8, 2, 3][..]]);
        // Code 1: two of the same size.
        let p = parse(&[0x01, 1, 2, 3, 4], false).unwrap();
        assert_eq!(p.frames(), [&[1u8, 2][..], &[3, 4][..]]);
        assert!(parse(&[0x01, 1, 2, 3], false).is_err());
        // Code 2: the first's length, then both.
        let p = parse(&[0x02, 1, 9, 8, 7], false).unwrap();
        assert_eq!(p.frames(), [&[9u8][..], &[8, 7][..]]);
        // A two-byte length: 252 + 4*1 = 256.
        let mut long = vec![0x02, 252, 1];
        long.extend(std::iter::repeat(5).take(300));
        let p = parse(&long, false).unwrap();
        assert_eq!((p.frames()[0].len(), p.frames()[1].len()), (256, 44));
        // Code 3, CBR: 3 frames of 2 bytes.
        let p = parse(&[0x03, 3, 1, 1, 2, 2, 3, 3], false).unwrap();
        assert_eq!(p.frames().len(), 3);
        assert_eq!(p.frames()[2], [3, 3]);
        // Code 3, VBR with padding of 2: lengths 1 and 2, then the last.
        let p = parse(&[0x03, 0x80 | 0x40 | 3, 2, 1, 2, 7, 8, 8, 9, 9, 9, 0, 0], false).unwrap();
        assert_eq!(p.frames(), [&[7u8][..], &[8, 8][..], &[9, 9, 9][..]]);
        assert_eq!(p.length, 13);
    }

    #[test]
    fn malformed_packets_are_refused() {
        // Empty.
        assert_eq!(parse(&[], false).unwrap_err(), Error::Truncated);
        // Code 2 with a first frame past the end.
        assert!(parse(&[0x02, 10, 1, 2], false).is_err());
        // Code 2 with a two-byte length cut off.
        assert!(parse(&[0x02, 253], false).is_err());
        // Code 3 without its count byte, with a count of 0, and with more
        // than 120 ms (49 frames of 2.5 ms; 3 of 60 ms).
        assert!(parse(&[0x03], false).is_err());
        assert!(parse(&[0x03, 0], false).is_err());
        assert!(parse(&[0x83, 49], false).is_err());
        assert!(parse(&[0x1b, 3], false).is_err());
        // Padding that says more than there is, and padding bytes of 255
        // running off the end (each adds 254).
        assert!(parse(&[0x03, 0x41, 10, 1, 2], false).is_err());
        assert!(parse(&[0x03, 0x41, 255, 255, 255], false).is_err());
        let mut pad = vec![0x03, 0x41, 255, 0];
        pad.extend(std::iter::repeat(0).take(254));
        assert!(parse(&pad, false).is_ok());
        pad.pop();
        assert!(parse(&pad, false).is_err());
        // A run of 255s that uses up the packet exactly, then wants one
        // more padding byte (found by fuzzing: it underflowed).
        let mut run = vec![0x03, 0x41, 255];
        run.extend(std::iter::repeat(0).take(253));
        assert!(parse(&run, false).is_err());
        // VBR lengths adding up to more than the packet.
        assert!(parse(&[0x03, 0x83, 2, 2, 1, 1, 1], false).is_err());
        // CBR frames that do not divide what is left.
        assert!(parse(&[0x03, 0x02, 1, 2, 3], false).is_err());
        // A last frame of more than 1275 bytes.
        assert!(parse(&vec![0u8; 1277], false).is_err());
        assert!(parse(&vec![0u8; 1276], false).is_ok());
    }

    #[test]
    fn self_delimited() {
        // Code 0 with its length, then the next stream's bytes.
        let p = parse(&[0x00, 2, 5, 6, 0xaa, 0xbb], true).unwrap();
        assert_eq!(p.frames(), [&[5u8, 6][..]]);
        assert_eq!(p.length, 4);
        // Code 1: one length for both.
        let p = parse(&[0x01, 1, 5, 6, 0xaa], true).unwrap();
        assert_eq!(p.frames(), [&[5u8][..], &[6][..]]);
        assert_eq!(p.length, 4);
        assert!(parse(&[0x01, 3, 5, 6], true).is_err());
    }
}
