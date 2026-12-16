//! The decoder a player uses: it is given the file's bytes in pieces of
//! any size, finds the frames among whatever else is there (tags at the
//! start and end, junk between frames), keeps the bit reservoir across
//! frames, and gives back samples frame by frame.
//!
//! Finding frames: a frame starts with 11 set bits, which audio data and
//! tags contain by chance often enough. So the decoder only locks on to
//! a header if the two headers that its length and theirs point to are
//! there and agree with it (same version, layer, sample rate, mono or
//! not); once locked, each next frame must start where the last one
//! ended, and if it does not, the lock is dropped and the search starts
//! again one byte on. A stream shorter than three frames is accepted at
//! the very start of the file only, when the whole file is known.
//!
//! ID3v2 tags are skipped by their stated length (without buffering
//! them: a tag may hold megabytes of pictures); ID3v1, APE and Lyrics3
//! tags at the end are junk to the search and never pass its check.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::header::{self, Gapless, Header, Parsed};
use crate::layer3::Layer3;
use crate::Error;

/// The input buffer's size: three of the longest frames (1729 bytes,
/// Layer II at 384 kbit/s and 32 kHz) fit with room to spare.
const BUF_CAP: usize = 16 * 1024;

/// Main data kept from earlier frames for the bit reservoir: the most a
/// frame may reach back is 511 bytes (MPEG-1's 9-bit main_data_begin).
const RESERVOIR: usize = 1024;

/// The decoder's delay in samples (the filter bank's, 528 + 1), which a
/// LAME tag's encoder delay does not include.
pub const DECODER_DELAY: u32 = 529;

/// The stream's format.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Info {
    pub sample_rate: u32,
    pub channels: usize,
}

/// What one call of `next_f32` / `next_i16` decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame {
    pub sample_rate: u32,
    pub channels: usize,
    /// Samples per channel appended to `out`: the frame's 1152 or 576,
    /// fewer where gapless trimming cut them.
    pub samples: usize,
    pub bitrate_kbps: u32,
    /// The frame was broken (bad CRC, side information or Huffman data,
    /// or its bit reservoir was missing): all or part of it is silence.
    pub damaged: bool,
}

enum Check {
    Accept(Header),
    Reject,
    NeedMore,
}

pub struct Decoder {
    buf: Vec<u8>,
    /// Bytes still to drop from the input (the rest of an ID3v2 tag).
    skip: usize,
    ended: bool,
    lock: Option<Header>,
    /// The last stream locked on to: after junk, its frames are known.
    last_lock: Option<Header>,
    /// Nothing but tags yet: no frame, no junk.
    stream_start: bool,
    first_frame: bool,
    reservoir: Vec<u8>,
    main: Vec<u8>,
    pcm: Vec<f32>,
    l3: Box<Layer3>,
    gapless_on: bool,
    gapless: Option<Gapless>,
    to_skip: u64,
    remaining: Option<u64>,
    info: Option<Info>,
    free_format: u32,
    last_free: [u8; 3],
    frames: u64,
    damaged: u64,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder {
            buf: Vec::with_capacity(BUF_CAP),
            skip: 0,
            ended: false,
            lock: None,
            last_lock: None,
            stream_start: true,
            first_frame: true,
            reservoir: Vec::with_capacity(RESERVOIR),
            main: Vec::with_capacity(RESERVOIR + 2048),
            pcm: Vec::with_capacity(1152 * 2),
            l3: Box::new(Layer3::new()),
            gapless_on: true,
            gapless: None,
            to_skip: 0,
            remaining: None,
            info: None,
            free_format: 0,
            last_free: [0; 3],
            frames: 0,
            damaged: 0,
        }
    }

    /// Whether to cut the encoder's delay and padding off, as a LAME
    /// tag gives them (on by default). Set it before the first frame.
    pub fn set_gapless(&mut self, on: bool) {
        self.gapless_on = on;
    }

    /// What the first frame's Xing/Info (LAME) tag said, if it had one.
    pub fn gapless(&self) -> Option<Gapless> {
        self.gapless
    }

    /// The format of the last frame decoded.
    pub fn info(&self) -> Option<Info> {
        self.info
    }

    /// Frames decoded so far, and how many of them were damaged.
    pub fn frames(&self) -> (u64, u64) {
        (self.frames, self.damaged)
    }

    /// Gives the decoder more of the file. Returns how many bytes it
    /// took: fewer than given when its buffer is full, and then `next_*`
    /// must be called before more can go in.
    pub fn push(&mut self, bytes: &[u8]) -> usize {
        let mut used = 0;
        if self.skip > 0 {
            let n = self.skip.min(bytes.len());
            self.skip -= n;
            used = n;
        }
        let room = BUF_CAP - self.buf.len();
        let n = room.min(bytes.len() - used);
        self.buf.extend_from_slice(&bytes[used..used + n]);
        used + n
    }

    /// Says that all of the file has been pushed: the last frames can be
    /// decoded without waiting for what would follow them.
    pub fn finish(&mut self) {
        self.ended = true;
    }

    /// True once `finish` was called and nothing decodable is left.
    pub fn finished(&self) -> bool {
        self.ended && self.buf.len() < 4
    }

    /// Decodes the next frame, appending its samples (interleaved,
    /// nominally within -1 to 1, not clipped) to `out`. `Ok(None)`: more
    /// input is needed, or after `finish`, the end.
    pub fn next_f32(&mut self, out: &mut Vec<f32>) -> Result<Option<Frame>, Error> {
        loop {
            let (h, len) = match self.find_frame() {
                Some(found) => found,
                None => return Ok(None),
            };
            if h.layer != 3 {
                self.buf.drain(..len);
                return Err(Error::Unsupported("MPEG audio Layer I or II (only Layer III is decoded)"));
            }
            if let Some(frame) = self.frame(h, len, out) {
                return Ok(Some(frame));
            }
        }
    }

    /// As `next_f32`, in 16 bits (rounded, clipped).
    pub fn next_i16(&mut self, out: &mut Vec<i16>) -> Result<Option<Frame>, Error> {
        let mut f = core::mem::take(&mut self.pcm);
        f.clear();
        let r = self.next_f32(&mut f);
        out.extend(f.iter().map(|&x| to_i16(x)));
        self.pcm = f;
        r
    }

    /// Why nothing was decoded, for a whole file that gave no audio.
    fn no_audio(&self) -> Error {
        if self.free_format >= 8 {
            Error::Unsupported("free-format bit rate")
        } else {
            Error::NotMp3
        }
    }

    /// Decodes the frame at the start of the buffer (or reads its
    /// Xing/LAME tag); None if it gave no samples to report.
    fn frame(&mut self, h: Header, len: usize, out: &mut Vec<f32>) -> Option<Frame> {
        let first = core::mem::replace(&mut self.first_frame, false);
        self.stream_start = false;
        let nch = h.channels();
        let spf = h.samples();
        if first {
            if let Some(tag) = header::info_tag(&h, &self.buf[..len]) {
                self.buf.drain(..len);
                self.gapless = Some(tag);
                if self.gapless_on && tag.lame {
                    self.to_skip = u64::from(tag.delay + DECODER_DELAY);
                    self.remaining = tag.frames.map(|f| {
                        (u64::from(f) * spf as u64).saturating_sub(u64::from(tag.delay) + u64::from(tag.padding))
                    });
                }
                return None;
            }
        }
        let side_at = 4 + if h.crc { 2 } else { 0 };
        let main_at = side_at + h.side_info_len();
        let mut damaged = false;
        self.pcm.clear();
        if main_at > len {
            // A frame too short for its own side information.
            damaged = true;
            self.pcm.resize(spf * nch, 0.0);
            self.l3.reset();
        } else {
            let frame = &self.buf[..len];
            let side = &frame[side_at..main_at];
            let crc_ok = !h.crc || header::crc16(frame, side) == u16::from_be_bytes([frame[4], frame[5]]);
            let begin = Layer3::main_data_begin(&h, side).unwrap_or(usize::MAX);
            self.main.clear();
            let main = if crc_ok && begin <= self.reservoir.len() {
                self.main.extend_from_slice(&self.reservoir[self.reservoir.len() - begin..]);
                self.main.extend_from_slice(&frame[main_at..]);
                Some(&self.main[..])
            } else {
                damaged |= !crc_ok;
                None
            };
            damaged |= self.l3.decode_frame(&h, side, main, &mut self.pcm);
            // The frame's main data joins the reservoir.
            self.reservoir.extend_from_slice(&frame[main_at..]);
            if self.reservoir.len() > RESERVOIR {
                let cut = self.reservoir.len() - RESERVOIR;
                self.reservoir.drain(..cut);
            }
        }
        self.buf.drain(..len);
        self.frames += 1;
        self.damaged += u64::from(damaged);
        self.info = Some(Info { sample_rate: h.sample_rate(), channels: nch });
        // Gapless trimming.
        let mut from = 0usize;
        let mut to = spf;
        if self.to_skip > 0 {
            let k = self.to_skip.min(spf as u64);
            from = k as usize;
            self.to_skip -= k;
        }
        if let Some(rem) = self.remaining {
            let n = rem.min((to - from) as u64);
            to = from + n as usize;
            self.remaining = Some(rem - n);
        }
        out.extend_from_slice(&self.pcm[from * nch..to * nch]);
        Some(Frame {
            sample_rate: h.sample_rate(),
            channels: nch,
            samples: to - from,
            bitrate_kbps: h.bitrate_kbps(),
            damaged,
        })
    }

    /// The next frame at the start of the buffer, after dropping tags
    /// and junk before it: its header and length, all of it buffered.
    fn find_frame(&mut self) -> Option<(Header, usize)> {
        loop {
            if self.skip > 0 {
                let n = self.skip.min(self.buf.len());
                self.buf.drain(..n);
                self.skip -= n;
                if self.skip > 0 {
                    return None;
                }
            }
            if self.buf.len() < 4 {
                if self.ended {
                    self.buf.clear();
                }
                return None;
            }
            if let Some(lock) = self.lock {
                if let Parsed::Frame(h) = Header::parse(&self.buf) {
                    if h.same_stream(&lock) {
                        let len = h.frame_len();
                        if self.buf.len() >= len {
                            return Some((h, len));
                        }
                        if self.ended {
                            // A last frame cut short: dropped.
                            self.buf.clear();
                        }
                        return None;
                    }
                }
                self.lock = None;
            }
            // An ID3v2 tag here?
            if self.buf.starts_with(b"ID3") {
                if self.buf.len() < 10 && !self.ended {
                    return None;
                }
                if let Some(n) = header::id3v2_len(&self.buf) {
                    self.skip = n;
                    continue;
                }
            }
            let mut p = 0;
            let mut restart = false;
            while p + 4 <= self.buf.len() {
                if p > 0 && self.buf[p..].starts_with(b"ID3") && self.buf.len() - p < 10 && !self.ended {
                    // Whether a tag starts here: ten bytes tell.
                    self.drop_junk(p);
                    return None;
                }
                if p > 0 && self.buf[p..].starts_with(b"ID3") && header::id3v2_len(&self.buf[p..]).is_some() {
                    self.drop_junk(p);
                    restart = true;
                    break;
                }
                match self.check(p) {
                    Check::Accept(h) => {
                        self.drop_junk(p);
                        self.lock = Some(h);
                        self.last_lock = Some(h);
                        restart = true;
                        break;
                    }
                    Check::Reject => p += 1,
                    Check::NeedMore => {
                        self.drop_junk(p);
                        return None;
                    }
                }
            }
            if restart {
                continue;
            }
            if self.ended {
                self.buf.clear();
                return None;
            }
            // Keep the last three bytes: a header or tag may start there.
            let keep = self.buf.len().min(3);
            self.drop_junk(self.buf.len() - keep);
            return None;
        }
    }

    fn drop_junk(&mut self, n: usize) {
        if n > 0 {
            self.buf.drain(..n);
            self.stream_start = false;
        }
    }

    /// Is there a frame at `p` that the headers after it agree with?
    fn check(&mut self, p: usize) -> Check {
        let buf = &self.buf;
        let h = match Header::parse(&buf[p..]) {
            Parsed::Frame(h) => h,
            Parsed::FreeFormat => {
                let key = [buf[p + 1], buf[p + 2] & 0xFC, buf[p + 3]];
                if key == self.last_free {
                    self.free_format = self.free_format.saturating_add(1);
                }
                self.last_free = key;
                return Check::Reject;
            }
            Parsed::Invalid => return Check::Reject,
        };
        // Two headers must follow and agree; one, for a stream already
        // locked on to before junk.
        let known = self.last_lock.is_some_and(|l| l.same_stream(&h));
        let mut at = p + h.frame_len();
        for _ in 0..if known { 1 } else { 2 } {
            // A chain cut short by the end of the file, or by a tag
            // (which only follows the last frame), is enough at the very
            // start of the file, or for frames of the stream already
            // locked on to before some junk.
            let short_ok = (self.stream_start && p == 0) || known;
            // Eight bytes tell a header from a tag ("APETAGEX").
            if at + 8 > buf.len() && !self.ended {
                return Check::NeedMore;
            }
            if at + 4 > buf.len() {
                return if short_ok && at <= buf.len() { Check::Accept(h) } else { Check::Reject };
            }
            if is_tag(&buf[at..]) {
                return if short_ok { Check::Accept(h) } else { Check::Reject };
            }
            match Header::parse(&buf[at..]) {
                Parsed::Frame(n) if n.same_stream(&h) => at += n.frame_len(),
                _ => return Check::Reject,
            }
        }
        Check::Accept(h)
    }
}

/// Does a tag (ID3v1, APE, Lyrics3, ID3v2) start here?
fn is_tag(b: &[u8]) -> bool {
    b.starts_with(b"TAG") || b.starts_with(b"APETAGEX") || b.starts_with(b"LYRICS") || b.starts_with(b"ID3")
}

/// A sample in 16 bits, rounded to nearest, clipped.
pub fn to_i16(x: f32) -> i16 {
    let v = x * 32768.0;
    let r = if v >= 0.0 { v + 0.5 } else { v - 0.5 };
    if r >= 32767.0 {
        32767
    } else if r <= -32768.0 {
        -32768
    } else {
        r as i16
    }
}

/// Decodes a whole file (gapless-trimmed if it has a LAME tag), at most
/// `most` samples (all channels counted). A file with frames of other
/// layers among Layer III ones gives the Layer III audio.
pub fn decode(bytes: &[u8], most: usize) -> Result<(Info, Vec<f32>), Error> {
    decode_with(bytes, most, true)
}

/// As `decode`, choosing whether to trim.
pub fn decode_with(bytes: &[u8], most: usize, gapless: bool) -> Result<(Info, Vec<f32>), Error> {
    let mut d = Decoder::new();
    d.set_gapless(gapless);
    let mut at = 0;
    let mut out = Vec::new();
    let mut err = None;
    loop {
        at += d.push(&bytes[at..]);
        if at == bytes.len() {
            d.finish();
        }
        match d.next_f32(&mut out) {
            Ok(Some(_)) => {
                if out.len() >= most {
                    out.truncate(most);
                    break;
                }
            }
            Ok(None) => {
                if at == bytes.len() || d.buf.len() == BUF_CAP {
                    // The end; or (it cannot happen) no progress.
                    break;
                }
            }
            Err(e) => {
                err.get_or_insert(e);
            }
        }
    }
    match d.info() {
        Some(info) => Ok((info, out)),
        None => Err(err.unwrap_or_else(|| d.no_audio())),
    }
}
