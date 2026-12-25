//! AVI files (K236's video player): the headers read, and the stream's
//! chunks found one by one - Motion JPEG video (each frame a JPEG, which
//! `jpeg` decodes) and PCM sound.
//!
//! An AVI is a RIFF file: chunks of a four-letter name, a 32-bit size and
//! that many bytes, some of them lists of more chunks.
//!
//! ```text
//! RIFF 'AVI '
//!   LIST 'hdrl'   avih (the main header), then a LIST 'strl' a stream:
//!                 strh (its kind and rate) and strf (its format)
//!   LIST 'movi'   the data: '00dc' a video frame of stream 0, '01wb'
//!                 sound of stream 1, perhaps inside LIST 'rec '
//!   idx1          an index: for each chunk its name, flags, place, size
//! ```
//!
//! **The file is not trusted** (it comes from anyone), and **it is never
//! read whole** (a film is gigabytes): the reader takes what it needs
//! through `Source::read_at`, a header or a chunk at a time.
//! - Every chunk's place and size are checked against what holds it (the
//!   file, its list) before anything is read or allocated; every index
//!   entry against the `movi` list.
//! - The headers are at most `HEADER_MAX`, a frame's data `FRAME_MAX`,
//!   a sound chunk `SOUND_MAX`; a frame is at most `PIXELS_MAX` pixels
//!   (4K's, 33 MB as RGBA) and `SIDE_MAX` a side.
//! - Absurd values are refused: more than `STREAMS_MAX` streams, a frame
//!   rate outside 1 to 120 a second (`FRAME_NS_*`), sound outside 8 to
//!   192 kHz, one or two channels, 8 or 16 bits.
//! - Every loop moves on by at least a chunk header, so none goes on for
//!   ever, whatever the sizes say.
//!
//! A file that breaks a rule is an `Error`, never a panic: `fuzz/`'s
//! `avi` target looks for one.

use alloc::vec::Vec;

/// Where the file's bytes come from: the file service, or memory on
/// the host.
pub trait Source {
    /// The file's length.
    fn length(&self) -> u64;
    /// Up to `out.len()` bytes from `offset`; how many (0 at the end).
    /// It may give fewer than asked (the file service's messages are
    /// smaller than a frame): `read_exact` asks again.
    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, ()>;
}

impl Source for &[u8] {
    fn length(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<usize, ()> {
        let Ok(at) = usize::try_from(offset) else { return Ok(0) };
        let Some(rest) = self.get(at..) else { return Ok(0) };
        let n = rest.len().min(out.len());
        out[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

/// The most bytes the headers (`LIST hdrl`) may have: a few hundred in
/// every real file.
pub const HEADER_MAX: u32 = 64 << 10;
/// The most streams: a film has a picture and a sound or two.
pub const STREAMS_MAX: usize = 8;
/// The biggest frame, in pixels: 4K's (3840 x 2160), 33 MB as RGBA.
pub const PIXELS_MAX: u64 = 3840 * 2160;
/// The longest side.
pub const SIDE_MAX: u32 = 8192;
/// The most bytes of one frame's JPEG: a 4K frame at the best quality is
/// a few MB.
pub const FRAME_MAX: u32 = 8 << 20;
/// The most bytes of one chunk of sound: a second of 192 kHz stereo.
pub const SOUND_MAX: u32 = 1 << 20;
/// A frame's shortest and longest time: 120 frames a second, and one.
pub const FRAME_NS_MIN: u64 = 1_000_000_000 / 120;
pub const FRAME_NS_MAX: u64 = 1_000_000_000;
/// The most entries an index may say it has: hours of film.
pub const INDEX_MAX: u32 = 1 << 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not an AVI (no `RIFF ... AVI `).
    NotAvi,
    /// The file could not be read.
    Read,
    /// A chunk, a list or an index entry reaches past what holds it.
    Bounds,
    /// Past a limit above.
    TooBig,
    /// Something this reader does not play, and why.
    Unsupported(&'static str),
    /// A header that cannot be right, and which.
    Corrupt(&'static str),
}

impl Error {
    pub fn describe(&self) -> &'static str {
        match self {
            Error::NotAvi => "not an AVI file",
            Error::Read => "the file could not be read",
            Error::Bounds => "a part of it reaches past its end",
            Error::TooBig => "bigger than this player takes",
            Error::Unsupported(why) | Error::Corrupt(why) => why,
        }
    }
}

/// The picture: Motion JPEG, `width` x `height`, a frame every
/// `frame_ns`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Video {
    pub stream: u8,
    pub width: u32,
    pub height: u32,
    pub frame_ns: u64,
    /// How many frames the header says - not trusted, for showing only.
    pub frames: u32,
}

/// The sound: PCM, `channels` of `bits` at `rate` a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    pub stream: u8,
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
}

impl Sound {
    /// The bytes of one moment: a sample of every channel.
    pub fn frame_bytes(&self) -> u32 {
        u32::from(self.channels) * u32::from(self.bits / 8)
    }
}

/// A file's headers, and where its data and index are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Avi {
    pub video: Video,
    pub sound: Option<Sound>,
    /// The first chunk of `movi`, and where the list ends.
    pub movi_start: u64,
    pub movi_end: u64,
    /// The index (`idx1`): where its entries begin, and how many.
    pub index: Option<(u64, u32)>,
}

/// What a chunk of `movi` holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Frame,
    Sound,
}

/// A chunk of data: what, and where its bytes are (`size` of them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub what: What,
    pub offset: u64,
    pub size: u32,
}

fn read_exact(source: &mut impl Source, offset: u64, out: &mut [u8]) -> Result<(), Error> {
    let mut done = 0;
    while done < out.len() {
        let n = source.read_at(offset + done as u64, &mut out[done..]).map_err(|()| Error::Read)?;
        if n == 0 {
            return Err(Error::Bounds);
        }
        done += n;
    }
    Ok(())
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A chunk header at `at` inside `[at, end)`: its name, where its data
/// begins and ends (the end checked against `end`), and where the next
/// chunk is (sizes are padded to even).
fn header(source: &mut impl Source, at: u64, end: u64) -> Result<([u8; 4], u64, u64, u64), Error> {
    if at.checked_add(8).is_none_or(|h| h > end) {
        return Err(Error::Bounds);
    }
    let mut h = [0u8; 8];
    read_exact(source, at, &mut h)?;
    let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
    let data = at + 8;
    let data_end = data + size;
    if data_end > end {
        return Err(Error::Bounds);
    }
    let next = (data_end + (size & 1)).min(end);
    Ok(([h[0], h[1], h[2], h[3]], data, data_end, next))
}

/// What kind of film a file is that is not an AVI, by its first bytes
/// (k236-video-1): "MP4" for an ISO base media file (an `ftyp` box
/// first), "Matroska or WebM" for an EBML file - the films of H.264 and
/// VP9 that `vplay` plays. None for anything else, or too few bytes.
pub fn film_kind(head: &[u8]) -> Option<&'static str> {
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        Some("MP4")
    } else if head.len() >= 4 && head[..4] == [0x1a, 0x45, 0xdf, 0xa3] {
        Some("Matroska or WebM")
    } else {
        None
    }
}

/// Reads the headers of the AVI in `source`.
pub fn open(source: &mut impl Source) -> Result<Avi, Error> {
    let length = source.length();
    if length < 12 {
        return Err(Error::NotAvi);
    }
    let mut riff = [0u8; 12];
    read_exact(source, 0, &mut riff)?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"AVI " {
        return Err(Error::NotAvi);
    }
    // A file cut short (a download stopped) still plays as far as it
    // goes: the RIFF's end is the file's, if that is sooner.
    let riff_end = (8 + u64::from(u32::from_le_bytes([riff[4], riff[5], riff[6], riff[7]]))).min(length);
    let mut headers: Option<(Video, Option<Sound>)> = None;
    let mut movi = None;
    let mut index = None;
    let mut at = 12;
    while at + 8 <= riff_end {
        let (name, data, data_end, next) = match header(source, at, riff_end) {
            Ok(found) => found,
            // The data list of a file cut short: kept as far as it goes.
            Err(Error::Bounds) if movi.is_none() && headers.is_some() => {
                let mut h = [0u8; 12];
                read_exact(source, at, &mut h)?;
                if &h[0..4] == b"LIST" && &h[8..12] == b"movi" {
                    (*b"LIST", at + 8, riff_end, riff_end)
                } else {
                    return Err(Error::Bounds);
                }
            }
            Err(e) => return Err(e),
        };
        if &name == b"LIST" {
            if data_end - data < 4 {
                return Err(Error::Bounds);
            }
            let mut kind = [0u8; 4];
            read_exact(source, data, &mut kind)?;
            match &kind {
                b"hdrl" if headers.is_none() => {
                    let size = data_end - data - 4;
                    if size > u64::from(HEADER_MAX) {
                        return Err(Error::TooBig);
                    }
                    let mut bytes = alloc::vec![0u8; size as usize];
                    read_exact(source, data + 4, &mut bytes)?;
                    headers = Some(read_headers(&bytes)?);
                }
                b"movi" if movi.is_none() => movi = Some((data + 4, data_end)),
                _ => {}
            }
        } else if &name == b"idx1" && index.is_none() {
            let count = (data_end - data) / 16;
            if count > u64::from(INDEX_MAX) {
                return Err(Error::TooBig);
            }
            index = Some((data, count as u32));
        }
        if next <= at {
            break; // cannot happen (next >= at + 8), but never loop
        }
        at = next;
    }
    let (video, sound) = headers.ok_or(Error::Corrupt("no headers (LIST hdrl)"))?;
    let (movi_start, movi_end) = movi.ok_or(Error::Corrupt("no data (LIST movi)"))?;
    Ok(Avi { video, sound, movi_start, movi_end, index })
}

/// The `hdrl` list's chunks (already in memory, at most HEADER_MAX):
/// the first video stream and the first sound stream.
fn read_headers(bytes: &[u8]) -> Result<(Video, Option<Sound>), Error> {
    let mut video = None;
    let mut sound = None;
    let mut streams = 0usize;
    let mut source: &[u8] = bytes;
    let end = bytes.len() as u64;
    let mut at = 0;
    while at + 8 <= end {
        let (name, data, data_end, next) = header(&mut source, at, end)?;
        if &name == b"LIST" && data_end - data >= 4 && &bytes[data as usize..data as usize + 4] == b"strl" {
            if streams == STREAMS_MAX {
                return Err(Error::Unsupported("more streams than a film has"));
            }
            let stream = streams as u8;
            streams += 1;
            let list = &bytes[data as usize + 4..data_end as usize];
            let (strh, strf) = stream_chunks(list)?;
            match strh.get(0..4) {
                Some(b"vids") if video.is_none() => video = Some(read_video(stream, strh, strf)?),
                Some(b"auds") if sound.is_none() => sound = Some(read_sound(stream, strf)?),
                _ => {}
            }
        }
        at = next;
    }
    let video = video.ok_or(Error::Unsupported("no video stream"))?;
    Ok((video, sound))
}

/// A stream list's `strh` and `strf`.
fn stream_chunks(list: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let (mut strh, mut strf) = (None, None);
    let mut source: &[u8] = list;
    let end = list.len() as u64;
    let mut at = 0;
    while at + 8 <= end {
        let (name, data, data_end, next) = header(&mut source, at, end)?;
        let body = &list[data as usize..data_end as usize];
        match &name {
            b"strh" if strh.is_none() => strh = Some(body),
            b"strf" if strf.is_none() => strf = Some(body),
            _ => {}
        }
        at = next;
    }
    match (strh, strf) {
        (Some(h), Some(f)) => Ok((h, f)),
        _ => Err(Error::Corrupt("a stream without its strh or strf")),
    }
}

fn read_video(stream: u8, strh: &[u8], strf: &[u8]) -> Result<Video, Error> {
    let handler = strh.get(4..8).ok_or(Error::Corrupt("a short strh"))?;
    let scale = u32_at(strh, 20).ok_or(Error::Corrupt("a short strh"))?;
    let rate = u32_at(strh, 24).ok_or(Error::Corrupt("a short strh"))?;
    let frames = u32_at(strh, 32).ok_or(Error::Corrupt("a short strh"))?;
    let width = u32_at(strf, 4).ok_or(Error::Corrupt("a short video format"))? as i32;
    let height = u32_at(strf, 8).ok_or(Error::Corrupt("a short video format"))? as i32;
    let compression = strf.get(16..20).ok_or(Error::Corrupt("a short video format"))?;
    let mjpeg = |four: &[u8]| four.eq_ignore_ascii_case(b"MJPG");
    if !mjpeg(compression) && !mjpeg(handler) {
        return Err(Error::Unsupported("video that is not Motion JPEG"));
    }
    // A negative height is a picture stored from the top: its size is
    // the same.
    let (width, height) = (width.unsigned_abs(), height.unsigned_abs());
    if width == 0 || height == 0 {
        return Err(Error::Corrupt("a frame of no pixels"));
    }
    if width > SIDE_MAX || height > SIDE_MAX || u64::from(width) * u64::from(height) > PIXELS_MAX {
        return Err(Error::TooBig);
    }
    if rate == 0 || scale == 0 {
        return Err(Error::Corrupt("a frame rate of nothing"));
    }
    let frame_ns = u64::from(scale) * 1_000_000_000 / u64::from(rate);
    if !(FRAME_NS_MIN..=FRAME_NS_MAX).contains(&frame_ns) {
        return Err(Error::Unsupported("a frame rate outside 1 to 120 a second"));
    }
    Ok(Video { stream, width, height, frame_ns, frames })
}

fn read_sound(stream: u8, strf: &[u8]) -> Result<Sound, Error> {
    let short = Error::Corrupt("a short sound format");
    let tag = u16_at(strf, 0).ok_or(short)?;
    let channels = u16_at(strf, 2).ok_or(short)?;
    let rate = u32_at(strf, 4).ok_or(short)?;
    let align = u16_at(strf, 12).ok_or(short)?;
    let bits = u16_at(strf, 14).ok_or(short)?;
    if tag != 1 {
        return Err(Error::Unsupported("sound that is not PCM"));
    }
    if !(1..=2).contains(&channels) || !matches!(bits, 8 | 16) || !(8000..=192_000).contains(&rate) {
        return Err(Error::Unsupported("sound outside 8-192 kHz, 1-2 channels, 8 or 16 bits"));
    }
    if u32::from(align) != u32::from(channels) * u32::from(bits / 8) {
        return Err(Error::Corrupt("a sound block size that is not its samples'"));
    }
    Ok(Sound { stream, rate, channels, bits })
}

/// What a chunk's name says: its stream (two digits), and the kind.
fn chunk_kind(avi: &Avi, name: &[u8; 4]) -> Option<What> {
    if !name[0].is_ascii_digit() || !name[1].is_ascii_digit() {
        return None;
    }
    let stream = (name[0] - b'0') * 10 + (name[1] - b'0');
    match &name[2..4] {
        b"dc" | b"db" if stream == avi.video.stream => Some(What::Frame),
        b"wb" if avi.sound.is_some_and(|s| s.stream == stream) => Some(What::Sound),
        _ => None,
    }
}

/// The data's chunks in order, as they come in the file: a position, no
/// more - nothing is kept but where the next one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunks {
    at: u64,
    /// Where the list being read ends: `movi`'s, or a `rec ` list's
    /// inside it.
    end: u64,
}

impl Chunks {
    pub fn new(avi: &Avi) -> Chunks {
        Chunks { at: avi.movi_start, end: avi.movi_end }
    }

    /// From a chunk's header at `at` (an index entry's place, checked).
    pub fn from(avi: &Avi, at: u64) -> Chunks {
        Chunks { at: at.clamp(avi.movi_start, avi.movi_end), end: avi.movi_end }
    }

    /// The next frame or sound chunk; None at the end. Other chunks
    /// (JUNK, other streams, `ix##` indexes) are passed over; `rec `
    /// lists are gone into. A chunk past the size allowed for its kind
    /// is `TooBig`. A file cut short ends at its last whole chunk.
    pub fn next(&mut self, avi: &Avi, source: &mut impl Source) -> Result<Option<Chunk>, Error> {
        loop {
            if self.at + 8 > self.end {
                if self.end < avi.movi_end {
                    // The end of a `rec ` list: back to movi's.
                    self.end = avi.movi_end;
                    continue;
                }
                return Ok(None);
            }
            let (name, data, data_end, next) = match header(source, self.at, self.end) {
                Ok(found) => found,
                // Cut short: the last chunk is not whole.
                Err(Error::Bounds) => return Ok(None),
                Err(e) => return Err(e),
            };
            if &name == b"LIST" {
                // Gone into: its chunks are next, up to its end.
                // (`data + 4` is past this header: always onwards.)
                self.at = (data + 4).min(data_end);
                self.end = data_end;
                continue;
            }
            self.at = next;
            let size = (data_end - data) as u32;
            match chunk_kind(avi, &name) {
                Some(What::Frame) if size > FRAME_MAX => return Err(Error::TooBig),
                Some(What::Sound) if size > SOUND_MAX => return Err(Error::TooBig),
                Some(what) => return Ok(Some(Chunk { what, offset: data, size })),
                None => {}
            }
        }
    }
}

/// A chunk's bytes, read into `out` (resized to it). The size is checked
/// by `Chunks::next` already: at most FRAME_MAX.
pub fn read_chunk(source: &mut impl Source, chunk: &Chunk, out: &mut Vec<u8>) -> Result<(), Error> {
    if chunk.size > FRAME_MAX.max(SOUND_MAX) {
        return Err(Error::TooBig);
    }
    out.clear();
    out.resize(chunk.size as usize, 0);
    read_exact(source, chunk.offset, out)
}

/// The index entries, read a piece at a time: each a chunk's name,
/// flags, and its header's place - checked against `movi`.
pub struct Index {
    at: u64,
    left: u32,
    /// Added to an entry's offset for the file's place: `movi`'s name's
    /// place (the format's rule) or 0 (writers that put the file's own
    /// place), found from the first entry.
    base: Option<u64>,
    buffer: [u8; 16 * 64],
    have: usize,
    used: usize,
}

/// One index entry: a frame, where its chunk's header is, and the
/// keyframe flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub what: What,
    /// The place of its chunk's header in the file.
    pub at: u64,
    pub size: u32,
}

impl Index {
    pub fn new(avi: &Avi) -> Option<Index> {
        let (at, left) = avi.index?;
        Some(Index { at, left, base: None, buffer: [0; 16 * 64], have: 0, used: 0 })
    }

    /// The next entry for the video or sound stream; None at the end.
    /// An entry outside `movi` is `Bounds`.
    pub fn next(&mut self, avi: &Avi, source: &mut impl Source) -> Result<Option<Entry>, Error> {
        loop {
            if self.used == self.have {
                if self.left == 0 {
                    return Ok(None);
                }
                let n = (self.left as usize).min(self.buffer.len() / 16);
                read_exact(source, self.at, &mut self.buffer[..n * 16])?;
                self.at += n as u64 * 16;
                self.left -= n as u32;
                (self.have, self.used) = (n * 16, 0);
            }
            let e = &self.buffer[self.used..self.used + 16];
            self.used += 16;
            let name = [e[0], e[1], e[2], e[3]];
            let offset = u64::from(u32::from_le_bytes([e[8], e[9], e[10], e[11]]));
            let size = u32::from_le_bytes([e[12], e[13], e[14], e[15]]);
            let Some(what) = chunk_kind(avi, &name) else { continue };
            let base = match self.base {
                Some(base) => base,
                None => {
                    // The format says from `movi`'s name (4 before the
                    // first chunk); some writers give the file's place.
                    let relative = avi.movi_start - 4;
                    let base = if self.points_at(source, relative + offset, &name) { relative } else { 0 };
                    self.base = Some(base);
                    base
                }
            };
            let at = base + offset;
            let end = at.checked_add(8 + u64::from(size)).ok_or(Error::Bounds)?;
            if at < avi.movi_start || end > avi.movi_end {
                return Err(Error::Bounds);
            }
            return Ok(Some(Entry { what, at, size }));
        }
    }

    fn points_at(&self, source: &mut impl Source, at: u64, name: &[u8; 4]) -> bool {
        let mut h = [0u8; 4];
        read_exact(source, at, &mut h).is_ok() && &h == name
    }
}

/// Where the `frame`-th frame's chunk header is, by the index (None
/// without one, or with fewer frames): for going to a time. Reads the
/// index from the start, a piece at a time.
pub fn frame_at(avi: &Avi, source: &mut impl Source, frame: u64) -> Result<Option<u64>, Error> {
    let Some(mut index) = Index::new(avi) else { return Ok(None) };
    let mut n = 0u64;
    while let Some(entry) = index.next(avi, source)? {
        if entry.what == What::Frame {
            if n == frame {
                return Ok(Some(entry.at));
            }
            n += 1;
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
