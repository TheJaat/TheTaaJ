//! Ogg Opus files (RFC 7845): Ogg pages (RFC 3533) checked by their
//! CRC, the OpusHead header (channels, pre-skip, output gain, channel
//! mapping families 0 and 1), the OpusTags header (skipped), then the
//! audio packets, decoded one at a time, with the pre-skip dropped from
//! the start and the end trimmed to the last page's granule position.
//! Written from the RFCs.
//!
//! Streaming, as `flac::header`/`flac::frame`: `header` reads the first
//! page (OpusHead is alone on it) and says `Ok(None)` until it has it;
//! then `Stream::next` takes the bytes after it, a page at a time,
//! decoding the packets of the page it holds one per call. Nothing is
//! buffered but one page (at most 65307 bytes) and a packet that spans
//! pages (at most `MAX_PACKET` bytes).
//!
//! Not handled: chained files (a second stream after the first ends:
//! it is where decoding stops), a stream that does not start at granule
//! position 0 before its pre-skip (its start is taken as 0), and pages
//! of other streams multiplexed with it (skipped).

use alloc::vec::Vec;

use crate::decoder::{float_to_i16, Layout, MultiDecoder};
use crate::Error;

/// The longest packet taken across pages: more than 8 streams of 120 ms
/// at the largest frames need.
pub const MAX_PACKET: usize = 8 * 48 * 1275 + 1024;

const MAX_PAGE: usize = 27 + 255 + 255 * 255;

/// The CRC of Ogg pages: polynomial 0x04c11db7, not reflected, from 0.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in data {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04c1_1db7 } else { crc << 1 };
        }
    }
    crc
}

/// A page's header (RFC 3533 section 6) and where its parts are.
#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub continued: bool,
    pub first: bool,
    pub last: bool,
    pub granule: i64,
    pub serial: u32,
    pub sequence: u32,
    /// Segments: their lengths are `bytes[27..27 + segments]`.
    pub segments: usize,
    /// The whole page's length.
    pub length: usize,
}

/// Reads the page at the start of `bytes`: Ok(None) if it is not all
/// there yet. Its CRC must be right.
pub fn page(bytes: &[u8]) -> Result<Option<Page>, Error> {
    if bytes.len() < 27 {
        if !b"OggS".starts_with(&bytes[..bytes.len().min(4)]) {
            return Err(Error::Corrupt("no Ogg page where one should start"));
        }
        return Ok(None);
    }
    if &bytes[..4] != b"OggS" {
        return Err(Error::Corrupt("no Ogg page where one should start"));
    }
    if bytes[4] != 0 {
        return Err(Error::Unsupported("an Ogg page of a version after 0"));
    }
    let segments = usize::from(bytes[26]);
    if bytes.len() < 27 + segments {
        return Ok(None);
    }
    let body: usize = bytes[27..27 + segments].iter().map(|&b| usize::from(b)).sum();
    let length = 27 + segments + body;
    if bytes.len() < length {
        return Ok(None);
    }
    let le32 = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let stored = le32(22);
    let mut crc = crc32(&bytes[..22]);
    for _ in 0..4 {
        // The CRC field counts as zeros.
        crc = crc32_byte(crc, 0);
    }
    for &b in &bytes[26..length] {
        crc = crc32_byte(crc, b);
    }
    if crc != stored {
        return Err(Error::Corrupt("an Ogg page whose CRC is wrong"));
    }
    let mut g = [0u8; 8];
    g.copy_from_slice(&bytes[6..14]);
    Ok(Some(Page {
        continued: bytes[5] & 1 != 0,
        first: bytes[5] & 2 != 0,
        last: bytes[5] & 4 != 0,
        granule: i64::from_le_bytes(g),
        serial: le32(14),
        sequence: le32(18),
        segments,
        length,
    }))
}

fn crc32_byte(mut crc: u32, b: u8) -> u32 {
    crc ^= u32::from(b) << 24;
    for _ in 0..8 {
        crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04c1_1db7 } else { crc << 1 };
    }
    crc
}

/// What OpusHead says (RFC 7845 section 5.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub channels: usize,
    /// Samples (at 48 kHz) to drop from the start.
    pub pre_skip: usize,
    /// The rate of the encoder's input: only information.
    pub input_rate: u32,
    /// Gain to apply, in 1/256 dB.
    pub gain: i16,
    pub family: u8,
    pub layout: Layout,
    /// The stream's serial number.
    pub serial: u32,
}

/// Reads OpusHead from an identification header packet.
pub fn parse_head(p: &[u8], serial: u32) -> Result<Head, Error> {
    if p.len() < 8 || &p[..8] != b"OpusHead" {
        return Err(Error::NotOpus);
    }
    if p.len() < 19 {
        return Err(Error::Truncated);
    }
    if p[8] >> 4 != 0 {
        return Err(Error::Unsupported("an Ogg Opus version this decoder does not know"));
    }
    let channels = usize::from(p[9]);
    if channels == 0 {
        return Err(Error::Corrupt("a stream of no channels"));
    }
    let pre_skip = usize::from(u16::from_le_bytes([p[10], p[11]]));
    let input_rate = u32::from_le_bytes([p[12], p[13], p[14], p[15]]);
    let gain = i16::from_le_bytes([p[16], p[17]]);
    let family = p[18];
    let mut mapping = [255u8; 255];
    let layout = match family {
        0 => {
            if channels > 2 {
                return Err(Error::Corrupt("more than 2 channels in mapping family 0"));
            }
            mapping[0] = 0;
            mapping[1] = 1;
            Layout { channels, streams: 1, coupled: channels - 1, mapping }
        }
        1 => {
            if channels > 8 {
                return Err(Error::Corrupt("more than 8 channels in mapping family 1"));
            }
            if p.len() < 21 + channels {
                return Err(Error::Truncated);
            }
            let streams = usize::from(p[19]);
            let coupled = usize::from(p[20]);
            if streams == 0 || coupled > streams || streams + coupled > 255 {
                return Err(Error::Corrupt("an impossible channel mapping"));
            }
            mapping[..channels].copy_from_slice(&p[21..21 + channels]);
            Layout { channels, streams, coupled, mapping }
        }
        _ => return Err(Error::Unsupported("an Ogg Opus channel mapping family other than 0 and 1")),
    };
    Ok(Head { channels, pre_skip, input_rate, gain, family, layout, serial })
}

/// Reads the first page of an Ogg Opus file, which holds OpusHead
/// alone: Ok(None) until `bytes` has all of it; then the header and the
/// page's length.
pub fn header(bytes: &[u8]) -> Result<Option<(Head, usize)>, Error> {
    let p = match page(bytes) {
        Ok(Some(p)) => p,
        Ok(None) => return Ok(None),
        Err(Error::Corrupt(_)) if !bytes.starts_with(b"OggS") => return Err(Error::NotOpus),
        Err(e) => return Err(e),
    };
    if !p.first || p.continued {
        return Err(Error::NotOpus);
    }
    let lacing = &bytes[27..27 + p.segments];
    // The page must hold one whole packet.
    let mut len = 0usize;
    for (i, &l) in lacing.iter().enumerate() {
        len += usize::from(l);
        if l < 255 {
            if i + 1 != lacing.len() {
                return Err(Error::Corrupt("more than OpusHead on its page"));
            }
            let body = &bytes[27 + p.segments..27 + p.segments + len];
            return Ok(Some((parse_head(body, p.serial)?, p.length)));
        }
    }
    Err(Error::Corrupt("OpusHead does not end on its page"))
}

/// The audio of an Ogg Opus stream after its first page.
pub struct Stream {
    head: Head,
    decoder: MultiDecoder,
    /// The page being taken apart, and the segment next to read.
    page: Vec<u8>,
    info: Option<Page>,
    segment: usize,
    /// A packet begun on an earlier page (or being assembled).
    packet: Vec<u8>,
    /// The packet was cut by a lost or skipped page: dropped when done.
    broken: bool,
    /// Packets read, counting OpusTags (packet 0).
    packets: u64,
    next_sequence: Option<u32>,
    /// Samples decoded so far, pre-skip included (granule position).
    position: u64,
    finished: bool,
    float: Vec<f32>,
}

impl Stream {
    pub fn new(head: Head) -> Result<Stream, Error> {
        let mut decoder = MultiDecoder::new(head.layout.clone())?;
        decoder.set_gain(head.gain);
        Ok(Stream {
            head,
            decoder,
            page: Vec::new(),
            info: None,
            segment: 0,
            packet: Vec::new(),
            broken: false,
            packets: 0,
            next_sequence: None,
            position: 0,
            finished: false,
            float: Vec::new(),
        })
    }

    pub fn head(&self) -> &Head {
        &self.head
    }

    /// The stream's end page has been read and all its packets decoded.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// The final range of the last packet's decoding (for tests).
    pub fn final_range(&self) -> u32 {
        self.decoder.final_range()
    }

    /// One step: decodes the next packet of the page it holds,
    /// appending its samples (interleaved, 16 bits, soft-clipped as
    /// libopus's opus_decode) to `out`; or, when that page is done, takes
    /// the next page from the start of `bytes`. Ok(None): `bytes` does not
    /// hold all of the next page. Ok(Some((used, samples))): `used` bytes
    /// were taken (a page, or 0 when a packet was decoded) and `samples` a
    /// channel appended (0 for a page, a header, a packet that goes on to
    /// the next page, or the pre-skip). An error takes no bytes: a page
    /// that is not right (its CRC) stays an error, and a packet that is
    /// not right is dropped, so the next call goes on after it.
    ///
    /// A packet cut by a missing page (a gap in the page numbers) is
    /// dropped, not concealed.
    pub fn next(&mut self, bytes: &[u8], out: &mut Vec<i16>) -> Result<Option<(usize, usize)>, Error> {
        let mut f = core::mem::take(&mut self.float);
        f.clear();
        let r = self.next_float(bytes, &mut f);
        if let Ok(Some(_)) = r {
            out.extend(f.iter().map(|&x| float_to_i16(x)));
        }
        self.float = f;
        r
    }

    /// As `next`, with floats (soft-clipped as for 16 bits, so the two
    /// agree).
    pub fn next_float(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<Option<(usize, usize)>, Error> {
        if self.info.is_none() {
            if self.finished {
                return Ok(Some((0, 0)));
            }
            let Some(p) = page(bytes)? else { return Ok(None) };
            let used = p.length;
            if p.serial != self.head.serial {
                // Another stream's page: not ours.
                if p.first && self.packets > 0 && self.next_sequence.is_some() {
                    // A chained stream begins: this one is over.
                    self.finished = true;
                }
                return Ok(Some((used, 0)));
            }
            if let Some(seq) = self.next_sequence {
                if p.sequence != seq {
                    // A page was lost: the packet across it is gone.
                    self.broken = true;
                }
            }
            self.next_sequence = Some(p.sequence.wrapping_add(1));
            if !p.continued && !self.packet.is_empty() {
                self.broken = true;
            }
            if p.continued && self.packet.is_empty() {
                // The end of a packet whose start we never saw.
                self.broken = true;
            }
            self.page.clear();
            self.page.extend_from_slice(&bytes[..p.length.min(MAX_PAGE)]);
            self.info = Some(p);
            self.segment = 0;
            return Ok(Some((used, 0)));
        }
        let info = self.info.unwrap_or(Page { continued: false, first: false, last: true, granule: 0, serial: 0, sequence: 0, segments: 0, length: 0 });
        // Gather segments up to the end of a packet.
        let mut at = 27 + info.segments + self.page[27..27 + self.segment].iter().map(|&b| usize::from(b)).sum::<usize>();
        let mut complete = false;
        while self.segment < info.segments {
            let l = usize::from(self.page[27 + self.segment]);
            if self.packet.len() + l <= MAX_PACKET {
                self.packet.extend_from_slice(&self.page[at..at + l]);
            } else {
                self.broken = true;
            }
            at += l;
            self.segment += 1;
            if l < 255 {
                complete = true;
                break;
            }
        }
        // Is this the page's last complete packet? (Its granule position
        // is then where the packet ends.)
        let last_on_page = !self.page[27 + self.segment..27 + info.segments].iter().any(|&l| l < 255);
        if self.segment >= info.segments {
            self.info = None;
            if info.last && !complete {
                self.finished = true;
            }
        }
        if !complete {
            return Ok(Some((0, 0)));
        }
        let packet = core::mem::take(&mut self.packet);
        let broken = core::mem::replace(&mut self.broken, false);
        let number = self.packets;
        self.packets += 1;
        let mut samples = 0;
        if number == 0 {
            if !packet.starts_with(b"OpusTags") && !broken {
                self.packet = packet;
                self.packet.clear();
                return Err(Error::Corrupt("no OpusTags after OpusHead"));
            }
        } else if !broken {
            let c = self.head.channels;
            let base = out.len();
            let r = self.decoder.decode_native(&packet, true, out);
            let n = match r {
                Ok(n) => n,
                Err(e) => {
                    out.truncate(base);
                    self.packet = packet;
                    self.packet.clear();
                    return Err(e);
                }
            };
            // Keep [pre_skip, end) of the stream's positions.
            let start = self.position;
            let end = start + n as u64;
            self.position = end;
            let mut keep_to = end;
            if info.last && last_on_page && info.granule >= 0 {
                keep_to = keep_to.min(info.granule as u64);
            }
            let keep_from = start.max(self.head.pre_skip as u64);
            let (from, to) = if keep_to > keep_from { ((keep_from - start) as usize, (keep_to - start) as usize) } else { (0, 0) };
            out.copy_within(base + from * c..base + to * c, base);
            out.truncate(base + (to - from) * c);
            samples = to - from;
            if info.last && last_on_page {
                self.finished = true;
                self.info = None;
            }
        }
        self.packet = packet;
        self.packet.clear();
        Ok(Some((0, samples)))
    }
}

/// Decodes a whole Ogg Opus file to 16-bit samples, at most `most`
/// samples a channel (the tests', the fuzzer's).
pub fn decode(bytes: &[u8], most: usize) -> Result<(Head, Vec<i16>), Error> {
    let (head, mut at) = header(bytes)?.ok_or(Error::Truncated)?;
    let mut stream = Stream::new(head.clone())?;
    let mut out = Vec::new();
    while !stream.finished() && out.len() / head.channels < most {
        match stream.next(&bytes[at..], &mut out)? {
            Some((used, _)) => at += used,
            None if at >= bytes.len() => break,
            None => return Err(Error::Truncated),
        }
    }
    out.truncate(most.saturating_mul(head.channels));
    Ok((head, out))
}
