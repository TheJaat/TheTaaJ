//! Ogg Vorbis files: Ogg pages (RFC 3533) checked by their CRC, the
//! packets of the Vorbis stream gathered from them, the three headers,
//! then the audio packets decoded one at a time, with the start and the
//! end trimmed by the granule positions as the Vorbis specification
//! (appendix A.2) and libvorbis do. Written from RFC 3533 and the
//! specification.
//!
//! # Streaming
//!
//! `Decoder::push` takes bytes as they are read from the file, as many
//! as fit (it keeps at most two pages' worth, so memory stays bounded
//! however the file is fed); `Decoder::next` then decodes the next
//! packet from them, appending its samples, and says when it needs more
//! bytes. Nothing is decoded ahead: one packet per call.
//!
//! # Granule positions
//!
//! A page's granule position is the number of samples (a channel) the
//! stream has given by the end of the last packet that ends on it.
//! Decoding counts samples too, and where they disagree the page wins:
//!
//! - On the first page that has a position, decoding has given more
//!   samples than it says: the stream began part way through a block,
//!   and the excess is dropped from the start. The samples decoded
//!   before that page are held back until it arrives (at most
//!   `MAX_HELD` samples a channel; a stream that gives no position for
//!   longer is taken as starting at its first sample).
//! - On the last page (end of stream), the excess is dropped from the
//!   end: the encoder padded its last block.
//!
//! libvorbis does the same but can only trim the samples of the packet
//! that carries the position (its caller has taken the others); for
//! streams made by libvorbis the two agree, as no trimming of the start
//! is needed and the end's trimming is less than a packet.
//!
//! # What is refused or skipped
//!
//! Pages of other logical streams multiplexed with the Vorbis one are
//! skipped (the Vorbis stream is the first whose first packet is a
//! Vorbis identification header). A chained file - a second stream after
//! the first ends - ends decoding where the first stream ends; the
//! decoder says it is finished. A page whose CRC is wrong, or bytes that
//! are not a page, are an error once and skipped; a packet cut by a lost
//! page is dropped. Errors in the headers are final.

use alloc::vec::Vec;

use crate::decoder::Synthesis;
use crate::setup::{self, Comments, Info};
use crate::Error;

/// The longest packet taken: far more than any audio packet (eight
/// channels of a long block at 16 bits a coefficient are 64 KiB) or setup
/// header (libvorbisenc's are under 16 KiB). A longer one is dropped.
pub const MAX_PACKET: usize = 512 * 1024;

/// The longest page: its header, 255 lacing values, 255 segments of 255.
pub const MAX_PAGE: usize = 27 + 255 + 255 * 255;

/// The most samples a channel held back before the first granule
/// position (see the module's comment).
pub const MAX_HELD: usize = 1 << 17;

/// The CRC of Ogg pages: polynomial 0x04c11db7, not reflected, from 0.
pub fn crc32(data: &[u8]) -> u32 {
    data.iter().fold(0, |crc, &b| crc32_byte(crc, b))
}

fn crc32_byte(mut crc: u32, b: u8) -> u32 {
    crc ^= u32::from(b) << 24;
    for _ in 0..8 {
        crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04c1_1db7 } else { crc << 1 };
    }
    crc
}

/// A page's header (RFC 3533 section 6).
#[derive(Clone, Copy, Debug)]
pub struct Page {
    pub continued: bool,
    pub first: bool,
    pub last: bool,
    pub granule: i64,
    pub serial: u32,
    pub sequence: u32,
    /// The lacing values are `bytes[27..27 + segments]`.
    pub segments: usize,
    /// The whole page's length.
    pub length: usize,
}

/// What is at the start of some bytes.
enum Found {
    Page(Page),
    /// Not all of a page yet.
    Partial,
    /// Not a page, or a page whose CRC is wrong.
    Bad(&'static str),
}

fn page(bytes: &[u8]) -> Found {
    let n = bytes.len().min(4);
    if bytes[..n] != b"OggS"[..n] {
        return Found::Bad("bytes that are not an Ogg page");
    }
    if bytes.len() < 27 {
        return Found::Partial;
    }
    if bytes[4] != 0 {
        return Found::Bad("an Ogg page of a version after 0");
    }
    let segments = usize::from(bytes[26]);
    if bytes.len() < 27 + segments {
        return Found::Partial;
    }
    let body: usize = bytes[27..27 + segments].iter().map(|&b| usize::from(b)).sum();
    let length = 27 + segments + body;
    if bytes.len() < length {
        return Found::Partial;
    }
    let le32 = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut crc = crc32(&bytes[..22]);
    for _ in 0..4 {
        // The CRC field counts as zeros.
        crc = crc32_byte(crc, 0);
    }
    for &b in &bytes[26..length] {
        crc = crc32_byte(crc, b);
    }
    if crc != le32(22) {
        return Found::Bad("an Ogg page whose CRC is wrong");
    }
    let mut g = [0u8; 8];
    g.copy_from_slice(&bytes[6..14]);
    Found::Page(Page {
        continued: bytes[5] & 1 != 0,
        first: bytes[5] & 2 != 0,
        last: bytes[5] & 4 != 0,
        granule: i64::from_le_bytes(g),
        serial: le32(14),
        sequence: le32(18),
        segments,
        length,
    })
}

enum State {
    /// Waiting for the identification header, then the comment and setup
    /// headers.
    Identification,
    Comment,
    Setup,
    Audio,
    Failed(Error),
    Finished,
}

/// A streaming Ogg Vorbis decoder.
pub struct Decoder {
    /// Bytes pushed and not yet taken as pages: `input[start..]`.
    input: Vec<u8>,
    start: usize,
    /// No page has been read yet (garbage before the first page means it
    /// is not an Ogg file).
    any_page: bool,
    /// The page being taken apart, and its next segment.
    page: Vec<u8>,
    current: Option<Page>,
    segment: usize,
    /// A packet being gathered (across pages), and whether part of it was
    /// lost.
    packet: Vec<u8>,
    broken: bool,
    serial: Option<u32>,
    next_sequence: Option<u32>,
    state: State,
    info: Option<Info>,
    comments: Option<Comments>,
    synthesis: Option<Synthesis>,
    /// The granule position as decoding counts it (None before the first
    /// page that gives one), and the samples decoded in all.
    granule: Option<i64>,
    total: u64,
    /// Samples held back until the first granule position.
    holding: bool,
    held: Vec<f32>,
    /// For `next_i16`.
    float: Vec<f32>,
}

/// A packet out of the pages: where it ends gives it the page's granule
/// position (-1 if another packet ends after it on the page), and the
/// end of stream flag.
struct PacketMeta {
    granule: i64,
    end: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Decoder::new()
    }
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            input: Vec::new(),
            start: 0,
            any_page: false,
            page: Vec::new(),
            current: None,
            segment: 0,
            packet: Vec::new(),
            broken: false,
            serial: None,
            next_sequence: None,
            state: State::Identification,
            info: None,
            comments: None,
            synthesis: None,
            granule: None,
            total: 0,
            holding: true,
            held: Vec::new(),
            float: Vec::new(),
        }
    }

    /// The identification header, once read: channels, rate.
    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    /// The comment header, once read.
    pub fn comments(&self) -> Option<&Comments> {
        self.comments.as_ref()
    }

    /// The stream has ended (its last page is decoded, or a chained
    /// stream began): `next` gives nothing more. Also after an error in
    /// the headers, which `next` then gives again each time.
    pub fn finished(&self) -> bool {
        matches!(self.state, State::Finished | State::Failed(_)) && self.held.is_empty()
    }

    /// Takes bytes of the file, in order: returns how many it took. It
    /// takes all of them while it holds less than two pages; push the rest
    /// again after `next` has used some.
    pub fn push(&mut self, bytes: &[u8]) -> usize {
        if self.start > 0 {
            self.input.drain(..self.start);
            self.start = 0;
        }
        let room = (2 * MAX_PAGE).saturating_sub(self.input.len());
        let n = room.min(bytes.len());
        self.input.extend_from_slice(&bytes[..n]);
        n
    }

    /// Decodes the next packet of what was pushed, appending its samples
    /// (interleaved, unclipped floats; about -1 to 1) to `out`.
    /// Ok(Some(n)): a packet was taken and `n` samples a channel appended
    /// (0 for a header, the first audio packet, or samples held back).
    /// Ok(None): more bytes are needed - or the stream is finished. An
    /// error is for something skipped (a page, a packet), and decoding can
    /// go on after it, except for errors in the headers, which stay.
    pub fn next(&mut self, out: &mut Vec<f32>) -> Result<Option<usize>, Error> {
        loop {
            match self.state {
                State::Failed(e) => return Err(e),
                State::Finished if self.held.is_empty() => return Ok(None),
                State::Finished => {
                    let channels = self.info.as_ref().map_or(1, |i| i.channels);
                    let n = self.held.len() / channels;
                    out.append(&mut self.held);
                    return Ok(Some(n));
                }
                _ => {}
            }
            let meta = match self.next_packet() {
                Ok(Some(m)) => m,
                Ok(None) => return Ok(None),
                Err(e) => {
                    if !matches!(self.state, State::Audio) {
                        self.state = State::Failed(e);
                    }
                    return Err(e);
                }
            };
            let packet = core::mem::take(&mut self.packet);
            let r = self.take_packet(&packet, &meta, out);
            self.packet = packet;
            self.packet.clear();
            if meta.end && matches!(self.state, State::Audio) {
                self.finish();
            }
            match r {
                Ok(n) => return Ok(Some(n)),
                Err(e) => {
                    if !matches!(self.state, State::Audio | State::Finished) {
                        self.state = State::Failed(e);
                    }
                    return Err(e);
                }
            }
        }
    }

    /// As `next`, with 16-bit samples: x * 32768 rounded and clipped, as
    /// libvorbisfile's ov_read gives them.
    pub fn next_i16(&mut self, out: &mut Vec<i16>) -> Result<Option<usize>, Error> {
        let mut f = core::mem::take(&mut self.float);
        f.clear();
        let r = self.next(&mut f);
        out.extend(f.iter().map(|&x| to_i16(x)));
        self.float = f;
        r
    }

    /// The stream ends. Anything held back goes out with the next call
    /// of `next`.
    fn finish(&mut self) {
        self.holding = false;
        self.state = State::Finished;
    }

    fn take_packet(&mut self, packet: &[u8], meta: &PacketMeta, out: &mut Vec<f32>) -> Result<usize, Error> {
        match self.state {
            State::Identification => {
                self.info = Some(setup::read_identification(packet)?);
                self.state = State::Comment;
                Ok(0)
            }
            State::Comment => {
                self.comments = Some(setup::read_comments(packet)?);
                self.state = State::Setup;
                Ok(0)
            }
            State::Setup => {
                let info = self.info.clone().ok_or(Error::NotVorbis)?;
                let s = setup::read_setup(packet, &info)?;
                self.synthesis = Some(Synthesis::new(info, s));
                self.state = State::Audio;
                Ok(0)
            }
            State::Audio => self.audio(packet, meta, out),
            State::Failed(e) => Err(e),
            State::Finished => Ok(0),
        }
    }

    /// An audio packet, with the granule position's bookkeeping (as
    /// libvorbis's vorbis_synthesis_blockin).
    fn audio(&mut self, packet: &[u8], meta: &PacketMeta, out: &mut Vec<f32>) -> Result<usize, Error> {
        let Some(synthesis) = self.synthesis.as_mut() else { return Err(Error::NotVorbis) };
        let channels = synthesis.info().channels;
        let holding = self.holding;
        let target: &mut Vec<f32> = if holding { &mut self.held } else { out };
        let before = target.len();
        let frames = synthesis.decode(packet, target)?;
        self.total = self.total.saturating_add(frames as u64);
        // The samples that may be trimmed: what is held, or this packet's.
        let available = (target.len() - if holding { 0 } else { before }) / channels;
        let mut drop_start = 0usize;
        let mut drop_end = 0usize;
        let clamp = |x: i128| -> usize { x.clamp(0, available as i128) as usize };
        match self.granule {
            None => {
                if meta.granule != -1 {
                    self.granule = Some(meta.granule);
                    let extra = i128::from(self.total) - i128::from(meta.granule);
                    if extra > 0 {
                        if meta.end {
                            drop_end = clamp(extra);
                        } else {
                            drop_start = clamp(extra);
                        }
                    }
                }
            }
            Some(g) => {
                let g = g.saturating_add(frames as i64);
                self.granule = Some(g);
                if meta.granule != -1 && g != meta.granule {
                    let extra = i128::from(g) - i128::from(meta.granule);
                    if extra > 0 && meta.end {
                        drop_end = clamp(extra);
                    }
                    self.granule = Some(meta.granule);
                }
            }
        }
        let first = if holding { 0 } else { before };
        if drop_end > 0 {
            target.truncate(target.len() - drop_end * channels);
        }
        if drop_start > 0 {
            target.drain(first..first + drop_start * channels);
        }
        let mut given = if holding { 0 } else { (target.len() - before) / channels };
        if holding && (self.granule.is_some() || self.held.len() / channels > MAX_HELD) {
            given = self.held.len() / channels;
            out.append(&mut self.held);
            self.holding = false;
        }
        Ok(given)
    }

    /// The next packet of the Vorbis stream into `self.packet`.
    fn next_packet(&mut self) -> Result<Option<PacketMeta>, Error> {
        loop {
            if let Some(p) = self.current {
                if let Some(meta) = self.gather(p) {
                    return Ok(Some(meta));
                }
                continue;
            }
            // The next page of the stream.
            let bytes = &self.input[self.start..];
            if bytes.is_empty() {
                return Ok(None);
            }
            match page(bytes) {
                Found::Partial => return Ok(None),
                Found::Bad(why) => {
                    if !self.any_page {
                        return Err(Error::NotVorbis);
                    }
                    // Skip to the next capture pattern after this byte.
                    let skip = bytes[1..].windows(4).position(|w| w == b"OggS").map(|i| i + 1);
                    let keep = bytes.len().saturating_sub(3);
                    self.start += skip.unwrap_or(keep.max(1));
                    self.broken = true;
                    return Err(Error::Corrupt(why));
                }
                Found::Page(p) => {
                    self.any_page = true;
                    self.page.clear();
                    self.page.extend_from_slice(&bytes[..p.length]);
                    self.start += p.length;
                    self.take_page(p)?;
                }
            }
        }
    }

    /// A page has been read: is it ours?
    fn take_page(&mut self, p: Page) -> Result<(), Error> {
        let Some(serial) = self.serial else {
            if !p.first {
                // Every stream's first page comes before any other page.
                return Err(Error::NotVorbis);
            }
            // The first packet of a stream begins its first page.
            let body = &self.page[27 + p.segments..];
            if body.starts_with(b"\x01vorbis") {
                self.serial = Some(p.serial);
                self.next_sequence = Some(p.sequence.wrapping_add(1));
                self.current = Some(p);
                self.segment = 0;
            }
            return Ok(());
        };
        if p.serial != serial {
            if p.first && matches!(self.state, State::Audio) {
                // A chained stream: this one is over.
                self.finish();
            }
            return Ok(());
        }
        if self.next_sequence != Some(p.sequence) {
            // A page was lost: the packet across it is gone.
            self.broken = true;
        }
        self.next_sequence = Some(p.sequence.wrapping_add(1));
        if p.continued != !self.packet.is_empty() {
            // A continuation without its start, or a start without its
            // continuation.
            self.broken = true;
        }
        self.current = Some(p);
        self.segment = 0;
        Ok(())
    }

    /// Gathers segments of the current page up to the end of a packet:
    /// Some once one is complete. A packet that lost a part is dropped.
    fn gather(&mut self, p: Page) -> Option<PacketMeta> {
        loop {
            let mut at = 27 + p.segments + self.page[27..27 + self.segment].iter().map(|&b| usize::from(b)).sum::<usize>();
            let mut complete = false;
            while self.segment < p.segments {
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
            // The last packet to end on the page carries its position.
            let last = !self.page[27 + self.segment..27 + p.segments].iter().any(|&l| l < 255);
            if self.segment >= p.segments {
                self.current = None;
                if p.last && !complete && matches!(self.state, State::Audio) {
                    // The stream ends inside a packet.
                    self.finish();
                }
            }
            if !complete {
                return None;
            }
            if core::mem::replace(&mut self.broken, false) {
                self.packet.clear();
                if last && p.last && matches!(self.state, State::Audio) {
                    self.finish();
                }
                if self.current.is_none() {
                    return None;
                }
                continue;
            }
            return Some(PacketMeta { granule: if last { p.granule } else { -1 }, end: last && p.last });
        }
    }
}

impl Decoder {
    #[cfg(test)]
    pub(crate) fn stats(&self) -> Option<crate::decoder::Stats> {
        self.synthesis.as_ref().map(|s| s.stats.clone())
    }
}

/// x * 32768 (in single precision), rounded to nearest with ties to
/// even as the FPU's lrintf that libvorbisfile uses, and clipped to 16
/// bits. NaN gives 0.
pub fn to_i16(x: f32) -> i16 {
    let v = f64::from(x * 32768.0);
    if !(v > -40000.0) {
        return if v != v { 0 } else { -32768 };
    }
    if v > 40000.0 {
        return 32767;
    }
    let t = v as i32;
    let floor = if f64::from(t) > v { t - 1 } else { t };
    let frac = v - f64::from(floor);
    let r = if frac > 0.5 || (frac == 0.5 && floor & 1 != 0) { floor + 1 } else { floor };
    r.clamp(-32768, 32767) as i16
}

/// Decodes a whole Ogg Vorbis file to floats, at most `most` samples a
/// channel (the tests', the fuzzer's). Stops at the first error.
pub fn decode(bytes: &[u8], most: usize) -> Result<(Info, Vec<f32>), Error> {
    let mut d = Decoder::new();
    let mut at = 0;
    let mut out = Vec::new();
    loop {
        match d.next(&mut out)? {
            Some(_) => {
                if let Some(info) = d.info() {
                    if out.len() / info.channels >= most {
                        break;
                    }
                }
            }
            None if d.finished() => break,
            None if at < bytes.len() => at += d.push(&bytes[at..]),
            None => break,
        }
    }
    let info = d.info().cloned().ok_or(if bytes.is_empty() { Error::NotVorbis } else { Error::Truncated })?;
    if !matches!(d.state, State::Audio | State::Finished) {
        return Err(Error::Truncated);
    }
    // Held samples of a stream cut short go out too.
    out.append(&mut d.held);
    out.truncate(most.saturating_mul(info.channels));
    Ok((info, out))
}

/// As `decode`, to 16-bit samples.
pub fn decode_i16(bytes: &[u8], most: usize) -> Result<(Info, Vec<i16>), Error> {
    let (info, f) = decode(bytes, most)?;
    Ok((info, f.iter().map(|&x| to_i16(x)).collect()))
}
