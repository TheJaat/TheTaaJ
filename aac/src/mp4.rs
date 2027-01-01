//! MP4 files (`.m4a`, ISO/IEC 14496-12 and 14496-14), read for their
//! first audio track (m4a-1): where its samples are and what they are.
//!
//! An MP4 file is a tree of boxes: a 32-bit size (1: a 64-bit size
//! follows the type; 0: to the end of the file), a four-letter type,
//! then the body. What is read here:
//!
//! - top level: `moov` (the index, before or after the samples), and
//!   in a fragmented file (k238-fmp4-1) the `moof`s after it, each
//!   indexing the samples of a fragment (`locate_moof`, `Audio::fragment`);
//! - `moov/mvhd`: the movie's timescale, which an edit's length is in;
//! - `moov/trak/mdia`: `hdlr` (the first track whose handler is `soun`),
//!   `mdhd` (its timescale and duration), and `trak/edts/elst` (one
//!   plain edit: its start is the encoder's delay to skip, its length
//!   what to play - the padding after it is not; anything else is
//!   refused);
//! - `udta/meta/ilst/----` (in `moov`, else in the track): iTunes'
//!   gapless information, `iTunSMPB`, used only when there is no edit
//!   list (m4a-2, `Audio::trim`);
//! - `minf/stbl`: `stsd`'s first entry, `mp4a`, with its `esds`
//!   (ES_Descriptor -> DecoderConfigDescriptor -> DecoderSpecificInfo:
//!   for AAC, the AudioSpecificConfig - `config::read`), and the sample
//!   tables: `stts` (durations), `stsc` (samples per chunk, in runs),
//!   `stsz` or `stz2` (each sample's size), `stco` or `co64` (each
//!   chunk's offset in the file).
//!
//! The samples are found by walking those tables together (`Samples`),
//! without a copy of them: a chunk's samples lie one after another from
//! its offset. `mdat` itself is never looked for.
//!
//! # Fragmented files (k238-fmp4-1)
//!
//! A fragmented file (ISO/IEC 14496-12, 8.8: what streaming servers,
//! DASH and HLS's fMP4, and many recorders write) has a `moov` with an
//! `mvex` - in it a `trex` per track, the defaults for its samples -
//! whose sample tables hold few samples or none, and then `moof`s, each
//! followed by its `mdat`. A `moof` has a `traf` per track: `tfhd` (the
//! track, where its data is counted from, defaults that override
//! `trex`'s) and `trun`s (runs of samples: their count, where the run's
//! data starts, and per sample the fields its flags say are there,
//! else the defaults). The samples of the track's `moov` tables come
//! first, then each fragment's, in the file's order. A `moof` before
//! the `moov`, or in a file whose `moov` has no `mvex`, is refused.
//!
//! A whole file in memory is read with `read`. A big one need not be
//! (m4a-2): its top-level boxes' headers are read one by one where they
//! lie (`header`), `moov` alone is read, and `read_moov` reads that -
//! the samples' offsets are still the file's, and each sample is read
//! from the file where `Samples` says it is.
//!
//! # Untrusted input
//!
//! Every box must lie inside its parent, every table's count inside its
//! box; a sample's bytes must lie inside the file, checked as it is
//! reached. The number of samples is bounded by the bytes of the size
//! table, or (all samples one size) by the file's length over that size,
//! so walking cannot run longer than the file is big. Nothing indexes
//! without a check, so nothing panics.

use crate::Error;

/// A box (or descriptor) running past its parent or the file.
const CUT: Error = Error::Malformed("an MP4 box cut short");
/// A `moof` where none can be: before `moov`, or with no `mvex` in it.
const STRAY_MOOF: Error = Error::Malformed("a moof box before the moov, or in a file whose moov has no mvex");

/// `a * b / c`, rounded to the nearest (halves away from 0), as
/// ffmpeg's av_rescale does; in u128, so no product overflows, and at
/// most u64::MAX. `c` is never 0 where it is called (0 gives 0).
pub fn rescale(a: u64, b: u64, c: u64) -> u64 {
    if c == 0 {
        return 0;
    }
    let c = u128::from(c);
    ((u128::from(a) * u128::from(b) + c / 2) / c).min(u128::from(u64::MAX)) as u64
}

/// A top-level box's header, read where it lies in a file (m4a-2): its
/// type, the header's length (8, or 16 with a 64-bit size), and the
/// whole box's size (None: to the end of the file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: [u8; 4],
    pub length: u64,
    pub size: Option<u64>,
}

/// The header of the box starting `bytes` (16 of them, or what is left
/// of the file if fewer). A size smaller than the header is refused, so
/// a walk from box to box always moves on.
pub fn header(bytes: &[u8]) -> Result<Header, Error> {
    if bytes.len() < 8 {
        return Err(CUT);
    }
    let (kind, length, size) = Boxes::header(bytes)?;
    Ok(Header { kind, length: length as u64, size })
}

fn be16(d: &[u8], at: usize) -> Result<u16, Error> {
    let b = d.get(at..at.checked_add(2).ok_or(CUT)?).ok_or(CUT)?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn be32(d: &[u8], at: usize) -> Result<u32, Error> {
    let b = d.get(at..at.checked_add(4).ok_or(CUT)?).ok_or(CUT)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn be64(d: &[u8], at: usize) -> Result<u64, Error> {
    Ok((u64::from(be32(d, at)?) << 32) | u64::from(be32(d, at + 4)?))
}

/// One box: its type and body, and whether the file ended inside it
/// (only at the top level, where a cut-short `mdat` still has samples).
#[derive(Clone, Copy, Debug)]
struct Atom<'a> {
    kind: [u8; 4],
    body: &'a [u8],
    cut: bool,
}

/// The boxes one after another in `data` (a file, or a box's body).
struct Boxes<'a> {
    data: &'a [u8],
    at: usize,
    /// The top level: a box running past the end is given, clamped and
    /// marked `cut`, and a partial header at the end ends the walk.
    top: bool,
}

impl<'a> Boxes<'a> {
    fn new(data: &'a [u8]) -> Boxes<'a> {
        Boxes { data, at: 0, top: false }
    }

    fn top(data: &'a [u8]) -> Boxes<'a> {
        Boxes { data, at: 0, top: true }
    }

    /// `rest` is at least 8 bytes (both callers check).
    fn header(rest: &[u8]) -> Result<([u8; 4], usize, Option<u64>), Error> {
        let size = be32(rest, 0)?;
        let kind = [rest[4], rest[5], rest[6], rest[7]];
        let (length, total) = match size {
            0 => (8, None),
            1 => (16, Some(be64(rest, 8)?)),
            n => (8, Some(u64::from(n))),
        };
        if total.is_some_and(|t| t < length as u64) {
            return Err(Error::Malformed("an MP4 box smaller than its header"));
        }
        Ok((kind, length, total))
    }
}

impl<'a> Iterator for Boxes<'a> {
    type Item = Result<Atom<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.data.get(self.at..)?;
        // Fewer bytes than a header: padding some writers leave at the
        // end of a box (or, at the top, a file cut inside a header).
        if rest.len() < 8 {
            self.at = self.data.len();
            return None;
        }
        let (kind, length, total) = match Boxes::header(rest) {
            Ok(h) => h,
            Err(e) => {
                self.at = self.data.len();
                return if self.top && e == CUT { None } else { Some(Err(e)) };
            }
        };
        let total = total.unwrap_or(rest.len() as u64);
        let (end, cut) = if total <= rest.len() as u64 {
            (total as usize, false)
        } else if self.top {
            (rest.len(), true)
        } else {
            self.at = self.data.len();
            return Some(Err(CUT));
        };
        self.at += end;
        Some(Ok(Atom { kind, body: rest.get(length..end).unwrap_or(&[]), cut }))
    }
}

/// The first child of type `kind` in a box's body.
fn find<'a>(body: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, Error> {
    for atom in Boxes::new(body) {
        let atom = atom?;
        if &atom.kind == kind {
            return Ok(Some(atom.body));
        }
    }
    Ok(None)
}

fn need<'a>(body: &'a [u8], kind: &[u8; 4], missing: &'static str) -> Result<&'a [u8], Error> {
    find(body, kind)?.ok_or(Error::Malformed(missing))
}

/// A table of `count` entries of `width` bytes from `at` in a box's
/// body, all of it there.
fn table(body: &[u8], at: usize, count: u32, width: usize) -> Result<&[u8], Error> {
    let bytes = (count as usize).checked_mul(width).ok_or(CUT)?;
    body.get(at..).and_then(|t| t.get(..bytes)).ok_or(Error::Malformed("an MP4 table's count is more than its box holds"))
}

/// Each sample's size: one for all, or a table of 32-bit (`stsz`) or
/// 4-, 8- or 16-bit (`stz2`) entries.
#[derive(Clone, Copy, Debug)]
enum Sizes<'a> {
    Fixed(u32),
    Table { bits: u8, data: &'a [u8] },
}

impl Sizes<'_> {
    fn get(&self, i: u32) -> u32 {
        let i = i as usize;
        // The tables were checked to hold every sample's entry; a miss
        // would give 0, never a panic.
        match *self {
            Sizes::Fixed(n) => n,
            Sizes::Table { bits: 4, data } => data.get(i / 2).map_or(0, |b| u32::from(if i.is_multiple_of(2) { b >> 4 } else { b & 15 })),
            Sizes::Table { bits: 8, data } => data.get(i).map_or(0, |&b| u32::from(b)),
            Sizes::Table { bits: 16, data } => i.checked_mul(2).and_then(|at| be16(data, at).ok()).map_or(0, u32::from),
            Sizes::Table { data, .. } => i.checked_mul(4).and_then(|at| be32(data, at).ok()).unwrap_or(0),
        }
    }
}

/// The first audio track of an MP4 file, read: what it is, and where
/// its samples are.
#[derive(Clone, Copy, Debug)]
pub struct Audio<'a> {
    /// The whole file, if it was given (`read`); empty if only `moov`
    /// was (`read_moov`).
    file: &'a [u8],
    /// The file's length: every sample must lie inside it.
    length: u64,
    /// The movie's timescale (`mvhd`), which the edit's length is in; 0
    /// if there was none to read.
    pub movie_timescale: u32,
    /// The track's units of time a second, and its length in them
    /// (`mdhd`).
    pub timescale: u32,
    pub duration: u64,
    /// The sample entry's own channel count and rate in Hz (the
    /// decoder's configuration is what counts).
    pub channels: u16,
    pub rate: u32,
    /// The decoder configuration's objectTypeIndication: 0x40 MPEG-4
    /// audio, 0x66-0x68 MPEG-2 AAC, 0x69 and 0x6B MP3.
    pub object_type: u8,
    /// Its DecoderSpecificInfo: for AAC, the AudioSpecificConfig (empty
    /// if there was none).
    pub specific: &'a [u8],
    /// The edit list's start, in the track's timescale: the encoder's
    /// delay, to be skipped (0 without one).
    pub skip: u64,
    /// Whether there was an edit list (with an edit): then it, not
    /// iTunSMPB, says what to play.
    pub edited: bool,
    /// The edit's length, in the track's timescale (from the movie's,
    /// rounded): how much to play after the delay, the encoder's
    /// padding after it not. None: no edit, an edit of length 0, or no
    /// movie timescale to make it the track's.
    pub keep: Option<u64>,
    /// iTunes' gapless information (`iTunSMPB`), if it was there and
    /// read cleanly.
    pub gapless: Option<Gapless>,
    /// How many samples, and the sum of their durations (`stts`).
    pub samples: u32,
    pub stts_duration: u64,
    /// A fragmented file's track (k238-fmp4-1): its id and `trex`'s
    /// defaults; None if the file is not fragmented.
    pub fragmented: Option<Track>,
    sizes: Sizes<'a>,
    /// `stsc`'s entries, 12 bytes each, checked.
    runs: &'a [u8],
    /// `stco`'s (4 bytes each) or `co64`'s (8) chunk offsets.
    offsets: &'a [u8],
    wide: bool,
}

/// A fragmented file's track: its id (`tkhd`), which its `traf`s name,
/// and its samples' defaults from `trex`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Track {
    pub id: u32,
    pub description: u32,
    pub duration: u32,
    pub size: u32,
}

/// iTunes' gapless information, the `iTunSMPB` tag's text (" 00000000
/// 00000840 000001CA 0000000000046E00 ...", hex): the encoder's delay
/// and padding, and the original length, in samples at the track's
/// rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gapless {
    pub delay: u32,
    pub padding: u32,
    pub length: u64,
}

/// What to play of the decoded frames, at a rate (`Audio::trim`): skip
/// `skip` frames first, then play at most `keep` (None: to the end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trim {
    pub skip: u64,
    pub keep: Option<u64>,
}

/// Reads `file`, a whole MP4 file, for its first audio track.
pub fn read(file: &[u8]) -> Result<Audio<'_>, Error> {
    let mut moov = None;
    let mut moof = false;
    for atom in Boxes::top(file) {
        let atom = atom?;
        match &atom.kind {
            b"moov" if moov.is_none() => {
                if atom.cut {
                    return Err(CUT);
                }
                moov = Some(atom.body);
            }
            b"moof" if moov.is_none() => return Err(STRAY_MOOF),
            b"moof" => moof = true,
            _ => {}
        }
    }
    let moov = moov.ok_or(Error::Malformed("no moov box: not an MP4 file, or one cut short"))?;
    let audio = audio_in(moov, file, file.len() as u64)?;
    if moof && audio.fragmented.is_none() {
        return Err(STRAY_MOOF);
    }
    Ok(audio)
}

/// The most top-level boxes `locate_moov` passes before giving up: a
/// file of nothing but 8-byte boxes would otherwise be a read each.
/// Real files have a handful (ftyp, free, mdat, moov, udta, uuid ...).
pub const TOP_MOST: u32 = 4096;

/// The read `locate_moov` was given failed (the caller knows why).
pub const UNREADABLE: Error = Error::Malformed("an MP4 file that could not be read");

/// Where `moov`'s body is in a file of `length` bytes - its offset and
/// length - found by reading only the top-level boxes' headers (m4a-2),
/// each with `read(offset, buffer)`: how many bytes it put in `buffer`
/// (fewer at the end of the file), None if it failed. As `read` walks
/// the top level: the first `moov`, which must be all there; a `moof`
/// before it is refused (a fragmented file's comes after); a box to the end of the
/// file, or past it (a cut `mdat`), or a partial header, is the last.
pub fn locate_moov(length: u64, mut read: impl FnMut(u64, &mut [u8]) -> Option<usize>) -> Result<(u64, u64), Error> {
    const NO_MOOV: Error = Error::Malformed("no moov box: not an MP4 file, or one cut short");
    let mut at = 0u64;
    for _ in 0..TOP_MOST {
        let left = length.saturating_sub(at);
        if left < 8 {
            return Err(NO_MOOV);
        }
        let mut bytes = [0u8; 16];
        let want = left.min(16) as usize;
        let got = read(at, &mut bytes[..want]).ok_or(UNREADABLE)?.min(want);
        let h = match header(&bytes[..got]) {
            Ok(h) => h,
            Err(CUT) => return Err(NO_MOOV),
            Err(e) => return Err(e),
        };
        let size = h.size.unwrap_or(left);
        match &h.kind {
            b"moov" if size > left => return Err(CUT),
            b"moov" => return Ok((at + h.length, size - h.length)),
            b"moof" => return Err(STRAY_MOOF),
            _ if size >= left => return Err(NO_MOOV),
            _ => at += size,
        }
    }
    Err(Error::Unsupported("more boxes at an MP4 file's top level than are looked through for moov"))
}

/// Reads `moov`, the body of a file's `moov` box (after its header),
/// for the first audio track (m4a-2): the file is `length` bytes, and
/// the samples' offsets are in it, not in `moov`. `Audio::bytes` gives
/// nothing then - each sample is read from the file where `samples`
/// says. A fragmented file's (`Audio::fragmented`) further samples are
/// in the `moof`s after `moov`: `locate_moof`, then `Audio::fragment`.
pub fn read_moov(moov: &[u8], length: u64) -> Result<Audio<'_>, Error> {
    audio_in(moov, &[], length)
}

fn audio_in<'a>(moov: &'a [u8], file: &'a [u8], length: u64) -> Result<Audio<'a>, Error> {
    let mvex = find(moov, b"mvex")?;
    // The movie's timescale: only an edit's length needs it, so a
    // missing or bad mvhd leaves the end untrimmed, as before m4a-2.
    let movie_timescale = match find(moov, b"mvhd") {
        Ok(Some(mvhd)) => match mvhd.first() {
            Some(0) => be32(mvhd, 12).unwrap_or(0),
            Some(1) => be32(mvhd, 20).unwrap_or(0),
            _ => 0,
        },
        _ => 0,
    };
    let gapless = udta_gapless(moov);
    let movie = Movie { file, length, timescale: movie_timescale, gapless, mvex };
    for atom in Boxes::new(moov) {
        let atom = atom?;
        if &atom.kind == b"trak" {
            if let Some(audio) = track(&movie, atom.body)? {
                return Ok(audio);
            }
        }
    }
    Err(Error::Unsupported("an MP4 file with no audio track"))
}

/// What a track needs of the movie around it.
struct Movie<'a> {
    file: &'a [u8],
    length: u64,
    timescale: u32,
    gapless: Option<Gapless>,
    /// `mvex`, if the file is fragmented.
    mvex: Option<&'a [u8]>,
}

/// `iTunSMPB` in a box's `udta` (moov's, or a track's), if it is there
/// and reads cleanly: anything odd about it, and it is not used - it is
/// a hint, never a reason to refuse a file.
fn udta_gapless(parent: &[u8]) -> Option<Gapless> {
    let udta = find(parent, b"udta").ok()??;
    let meta = find(udta, b"meta").ok()??;
    // `meta` is a full box in MP4 files (4 bytes of version and flags
    // first), a plain one in QuickTime's: there its first child, `hdlr`,
    // starts at once.
    let children = if meta.get(4..8) == Some(b"hdlr") { meta } else { meta.get(4..)? };
    let ilst = find(children, b"ilst").ok()??;
    for item in Boxes::new(ilst) {
        let item = item.ok()?;
        if &item.kind != b"----" {
            continue;
        }
        // `mean` and `name` (full boxes: then the text), `data` (a type
        // and a locale, 4 bytes each: then the value).
        let (mut mean, mut name, mut data) = (None, None, None);
        for part in Boxes::new(item.body) {
            let part = part.ok()?;
            match &part.kind {
                b"mean" => mean = part.body.get(4..),
                b"name" => name = part.body.get(4..),
                b"data" if data.is_none() => data = part.body.get(8..),
                _ => {}
            }
        }
        if mean == Some(&b"com.apple.iTunes"[..]) && name == Some(&b"iTunSMPB"[..]) {
            return smpb(data?);
        }
    }
    None
}

/// iTunSMPB's text: hex words split by spaces - a reserved word, the
/// delay, the padding, the original length (64 bits), then more not
/// read. A delay of 16384 or more is not believed (as ffmpeg).
pub fn smpb(text: &[u8]) -> Option<Gapless> {
    let text = core::str::from_utf8(text).ok()?.trim_end_matches('\0');
    let mut words = text.split_ascii_whitespace();
    let mut hex = |most: usize| words.next().filter(|w| w.len() <= most && w.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|w| u64::from_str_radix(w, 16).ok());
    hex(8)?;
    let (delay, padding, length) = (hex(8)?, hex(8)?, hex(16)?);
    if delay >= 16384 {
        return None;
    }
    Some(Gapless { delay: delay as u32, padding: padding as u32, length })
}

/// A `trak`: its audio, if its handler is `soun`.
fn track<'a>(movie: &Movie<'a>, trak: &'a [u8]) -> Result<Option<Audio<'a>>, Error> {
    let Some(mdia) = find(trak, b"mdia")? else { return Ok(None) };
    let Some(hdlr) = find(mdia, b"hdlr")? else { return Ok(None) };
    if be32(hdlr, 8)? != u32::from_be_bytes(*b"soun") {
        return Ok(None);
    }
    let (file, length) = (movie.file, movie.length);
    let edited = match find(trak, b"edts")? {
        Some(edts) => match find(edts, b"elst")? {
            Some(elst) => edit(elst)?,
            None => None,
        },
        None => None,
    };
    let mdhd = need(mdia, b"mdhd", "an MP4 track with no mdhd")?;
    let (timescale, duration) = match mdhd.first() {
        Some(0) => (be32(mdhd, 12)?, u64::from(be32(mdhd, 16)?)),
        Some(1) => (be32(mdhd, 20)?, be64(mdhd, 24)?),
        Some(_) => return Err(Error::Unsupported("an mdhd box of a version after 1")),
        None => return Err(CUT),
    };
    if timescale == 0 {
        return Err(Error::Malformed("an MP4 track's timescale is 0"));
    }
    // The edit's length, from the movie's timescale to the track's (an
    // edit of length 0 says nothing of the end).
    let (skip, keep) = match edited {
        Some((start, 0)) => (start, None),
        Some((start, _)) if movie.timescale == 0 => (start, None),
        Some((start, length)) => (start, Some(rescale(length, u64::from(timescale), u64::from(movie.timescale)))),
        None => (0, None),
    };
    let gapless = movie.gapless.or_else(|| udta_gapless(trak));
    let minf = need(mdia, b"minf", "an MP4 track with no minf")?;
    let stbl = need(minf, b"stbl", "an MP4 track with no sample table")?;

    // The sample description: the first entry (`stsc` must use only it).
    let stsd = need(stbl, b"stsd", "an MP4 track with no stsd")?;
    if be32(stsd, 4)? == 0 {
        return Err(Error::Malformed("an MP4 sample description with no entries"));
    }
    let entry = Boxes::new(stsd.get(8..).ok_or(CUT)?).next().ok_or(CUT)??;
    let (channels, rate, object_type, specific) = match &entry.kind {
        b"mp4a" => mp4a(entry.body)?,
        b"enca" => return Err(Error::Unsupported("an encrypted MP4 audio track")),
        _ => return Err(Error::Unsupported("an MP4 audio track that is not MPEG-4 audio (mp4a)")),
    };

    // Durations: checked and summed (the length, if the edit says
    // nothing).
    let stts = need(stbl, b"stts", "an MP4 track with no stts")?;
    let count = be32(stts, 4)?;
    let mut stts_duration = 0u64;
    for e in table(stts, 8, count, 8)?.as_chunks::<8>().0 {
        let (n, delta) = (be32(e, 0)?, be32(e, 4)?);
        stts_duration = stts_duration.saturating_add(u64::from(n) * u64::from(delta));
    }

    // Sizes: how many samples there are.
    let (samples, sizes) = if let Some(stsz) = find(stbl, b"stsz")? {
        let (size, count) = (be32(stsz, 4)?, be32(stsz, 8)?);
        if size == 0 {
            (count, Sizes::Table { bits: 32, data: table(stsz, 12, count, 4)? })
        } else {
            // All one size: as many as the file could hold, no more.
            if count > 0 && u64::from(count) * u64::from(size) > length {
                return Err(Error::Malformed("an MP4 track says more sample data than the file holds"));
            }
            (count, Sizes::Fixed(size))
        }
    } else if let Some(stz2) = find(stbl, b"stz2")? {
        let (bits, count) = (*stz2.get(7).ok_or(CUT)?, be32(stz2, 8)?);
        if !matches!(bits, 4 | 8 | 16) {
            return Err(Error::Malformed("an stz2 field size other than 4, 8 or 16"));
        }
        let bytes = (u64::from(count) * u64::from(bits)).div_ceil(8);
        let data = stz2.get(12..).filter(|d| d.len() as u64 >= bytes).ok_or(Error::Malformed("an MP4 table's count is more than its box holds"))?;
        (count, Sizes::Table { bits, data })
    } else {
        return Err(Error::Malformed("an MP4 track with no sample sizes (stsz or stz2)"));
    };

    // Chunks: their runs, checked once here so the walk need not.
    let stsc = need(stbl, b"stsc", "an MP4 track with no stsc")?;
    let runs = table(stsc, 8, be32(stsc, 4)?, 12)?;
    let mut previous = 0;
    for e in runs.as_chunks::<12>().0 {
        let (first, per_chunk, description) = (be32(e, 0)?, be32(e, 4)?, be32(e, 8)?);
        if (previous == 0 && first != 1) || first <= previous {
            return Err(Error::Malformed("an stsc whose chunk runs do not start at 1 and rise"));
        }
        if per_chunk == 0 {
            return Err(Error::Malformed("an stsc run of chunks with no samples"));
        }
        if description != 1 {
            return Err(Error::Unsupported("an MP4 track with more than one sample description"));
        }
        previous = first;
    }
    let (offsets, wide) = if let Some(stco) = find(stbl, b"stco")? {
        (table(stco, 8, be32(stco, 4)?, 4)?, false)
    } else if let Some(co64) = find(stbl, b"co64")? {
        (table(co64, 8, be32(co64, 4)?, 8)?, true)
    } else {
        return Err(Error::Malformed("an MP4 track with no chunk offsets (stco or co64)"));
    };
    if samples > 0 && runs.is_empty() {
        return Err(Error::Malformed("an MP4 track with samples but no stsc runs"));
    }
    let fragmented = match movie.mvex {
        Some(mvex) => Some(trex(mvex, track_id(trak)?)?),
        None => None,
    };
    let movie_timescale = movie.timescale;
    Ok(Some(Audio {
        file,
        length,
        movie_timescale,
        timescale,
        duration,
        channels,
        rate,
        object_type,
        specific,
        skip,
        edited: edited.is_some(),
        keep,
        gapless,
        samples,
        stts_duration,
        fragmented,
        sizes,
        runs,
        offsets,
        wide,
    }))
}

/// The track's id, from `tkhd` (version 0: two 32-bit times first;
/// 1: two 64-bit).
fn track_id(trak: &[u8]) -> Result<u32, Error> {
    let tkhd = need(trak, b"tkhd", "a fragmented MP4 track with no tkhd")?;
    let id = match tkhd.first() {
        Some(0) => be32(tkhd, 12)?,
        Some(1) => be32(tkhd, 20)?,
        Some(_) => return Err(Error::Unsupported("a tkhd box of a version after 1")),
        None => return Err(CUT),
    };
    if id == 0 {
        return Err(Error::Malformed("an MP4 track whose id is 0"));
    }
    Ok(id)
}

/// The `trex` in `mvex` for track `id`: its defaults (a full box: the
/// track, the description index, duration, size, flags).
fn trex(mvex: &[u8], id: u32) -> Result<Track, Error> {
    for atom in Boxes::new(mvex) {
        let atom = atom?;
        if &atom.kind == b"trex" && be32(atom.body, 4)? == id {
            let b = atom.body;
            return Ok(Track { id, description: be32(b, 8)?, duration: be32(b, 12)?, size: be32(b, 16)? });
        }
    }
    Err(Error::Malformed("a fragmented MP4 track with no trex"))
}

/// The next `moof` at or after `from` in a file of `length` bytes,
/// found as `locate_moov` finds `moov` (the top-level headers alone,
/// each with `read`): the offset of its box (what its data is counted
/// from), of its body, and the body's length. None at the end of the
/// file (or at a box to its end, or a partial header). A `moof` must
/// be all there; at most `TOP_MOST` boxes are passed in one call.
pub fn locate_moof(length: u64, from: u64, mut read: impl FnMut(u64, &mut [u8]) -> Option<usize>) -> Result<Option<(u64, u64, u64)>, Error> {
    let mut at = from;
    for _ in 0..TOP_MOST {
        let left = length.saturating_sub(at);
        if left < 8 {
            return Ok(None);
        }
        let mut bytes = [0u8; 16];
        let want = left.min(16) as usize;
        let got = read(at, &mut bytes[..want]).ok_or(UNREADABLE)?.min(want);
        let h = match header(&bytes[..got]) {
            Ok(h) => h,
            Err(CUT) => return Ok(None),
            Err(e) => return Err(e),
        };
        let size = h.size.unwrap_or(left);
        match &h.kind {
            b"moof" if size > left => return Err(CUT),
            b"moof" => return Ok(Some((at, at + h.length, size - h.length))),
            _ if size >= left => return Ok(None),
            _ => at += size,
        }
    }
    Err(Error::Unsupported("more boxes between an MP4 file's fragments than are looked through"))
}

/// An edit list: one plain edit (rate 1, not empty) is the encoder's
/// delay to skip, and its length what to play (in the movie's
/// timescale) - what AAC files' writers put there. More is refused.
/// None: no edit (a list of none).
fn edit(elst: &[u8]) -> Result<Option<(u64, u64)>, Error> {
    const REFUSED: Error = Error::Unsupported("an MP4 edit list other than one plain edit");
    let version = *elst.first().ok_or(CUT)?;
    match be32(elst, 4)? {
        0 => Ok(None),
        1 => {
            let (length, start, rate) = match version {
                0 => (u64::from(be32(elst, 8)?), i64::from(be32(elst, 12)? as i32), be32(elst, 16)?),
                1 => (be64(elst, 8)?, be64(elst, 16)? as i64, be32(elst, 24)?),
                _ => return Err(Error::Unsupported("an elst box of a version after 1")),
            };
            // -1 is an empty edit (silence first); rate 1.0 is 0x00010000.
            if start < 0 || rate != 0x0001_0000 {
                return Err(REFUSED);
            }
            Ok(Some((start as u64, length)))
        }
        _ => Err(REFUSED),
    }
}

/// An `mp4a` sample entry: channels, rate, and its `esds`' object type
/// and DecoderSpecificInfo.
fn mp4a(body: &[u8]) -> Result<(u16, u32, u8, &[u8]), Error> {
    // SampleEntry (6 reserved, the data reference index), then
    // AudioSampleEntry: a version (QuickTime's sound description
    // version: 1 and 2 add 16 and 36 bytes), revision, vendor, channel
    // count, sample size, compression id, packet size, 16.16 rate.
    let channels = be16(body, 16)?;
    let rate = be32(body, 24)? >> 16;
    let children = match be16(body, 8)? {
        0 => 28,
        1 => 44,
        2 => 64,
        _ => return Err(Error::Unsupported("a QuickTime sound description of a version after 2")),
    };
    let children = body.get(children..).ok_or(CUT)?;
    // `esds` among the children, or (QuickTime) inside a `wave` box.
    let esds = match find(children, b"esds")? {
        Some(esds) => esds,
        None => match find(children, b"wave")? {
            Some(wave) => need(wave, b"esds", "an mp4a entry with no esds")?,
            None => return Err(Error::Malformed("an mp4a entry with no esds")),
        },
    };
    let (object_type, specific) = esds_config(esds.get(4..).ok_or(CUT)?)?;
    Ok((channels, rate, object_type, specific))
}

/// One descriptor (ISO/IEC 14496-1, 8.3.3): a tag, a size in one to
/// four bytes of seven bits (the top bit says another follows), the
/// body. Returns the tag, the body and what follows.
fn descriptor(d: &[u8]) -> Result<(u8, &[u8], &[u8]), Error> {
    let tag = *d.first().ok_or(CUT)?;
    let mut size = 0usize;
    let mut at = 1;
    loop {
        let b = *d.get(at).ok_or(CUT)?;
        size = (size << 7) | usize::from(b & 0x7F);
        at += 1;
        if b & 0x80 == 0 {
            break;
        }
        if at == 5 {
            return Err(Error::Malformed("a descriptor size longer than four bytes"));
        }
    }
    let end = at.checked_add(size).ok_or(CUT)?;
    let body = d.get(at..end).ok_or(CUT)?;
    Ok((tag, body, &d[end..]))
}

/// The first descriptor tagged `tag` in `d`.
fn find_descriptor(mut d: &[u8], tag: u8) -> Result<Option<&[u8]>, Error> {
    // A byte or two of padding after the last is passed over.
    while d.len() >= 2 {
        let (t, body, rest) = descriptor(d)?;
        if t == tag {
            return Ok(Some(body));
        }
        d = rest;
    }
    Ok(None)
}

/// `esds`' descriptors: the ES_Descriptor (tag 3), in it the
/// DecoderConfigDescriptor (4), in that the DecoderSpecificInfo (5).
fn esds_config(d: &[u8]) -> Result<(u8, &[u8]), Error> {
    let es = find_descriptor(d, 3)?.ok_or(Error::Malformed("an esds box with no ES_Descriptor"))?;
    // ES_ID, then flags: a depended-on stream's id, a URL, an OCR
    // stream's id, each there if its flag is set.
    let flags = *es.get(2).ok_or(CUT)?;
    let mut at = 3;
    if flags & 0x80 != 0 {
        at += 2;
    }
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*es.get(at).ok_or(CUT)?);
    }
    if flags & 0x20 != 0 {
        at += 2;
    }
    let decoder = find_descriptor(es.get(at..).ok_or(CUT)?, 4)?.ok_or(Error::Malformed("an esds box with no DecoderConfigDescriptor"))?;
    // objectTypeIndication, the stream type (5: audio) and flags, the
    // buffer size (3 bytes), the maximum and average bit rates.
    let object_type = *decoder.first().ok_or(CUT)?;
    if decoder.get(1).ok_or(CUT)? >> 2 != 5 {
        return Err(Error::Malformed("an audio track's decoder config is not for an audio stream"));
    }
    let specific = find_descriptor(decoder.get(13..).ok_or(CUT)?, 5)?.unwrap_or(&[]);
    Ok((object_type, specific))
}

impl<'a> Audio<'a> {
    /// What to play of the frames decoded at `rate` (m4a-2): the edit
    /// list's start and length if there is one (as ffmpeg, it comes
    /// first), else iTunSMPB's delay and original length (in samples at
    /// the track's rate, so `rate` should be it), else everything. A
    /// start at or past the whole track (`stts`), which would leave
    /// nothing, is not believed: then everything plays; a length that
    /// comes to 0 frames, neither: then the end is not trimmed. Nothing here
    /// can trim more than is decoded - `keep` is at most what to play,
    /// and the player stops at the decoder's end whichever comes first.
    pub fn trim(&self, rate: u32) -> Trim {
        const ALL: Trim = Trim { skip: 0, keep: None };
        let rate = u64::from(rate);
        let timescale = u64::from(self.timescale);
        let whole = rescale(self.stts_duration, rate, timescale);
        let trim = if self.edited {
            Trim { skip: rescale(self.skip, rate, timescale), keep: self.keep.map(|keep| rescale(keep, rate, timescale)) }
        } else if let Some(g) = self.gapless {
            Trim { skip: u64::from(g.delay), keep: (g.length > 0).then_some(g.length) }
        } else {
            ALL
        };
        if whole > 0 && trim.skip >= whole {
            return ALL;
        }
        // An edit so short it rounds to no frame would play nothing:
        // not believed either, the end is left as it is.
        Trim { keep: trim.keep.filter(|&keep| keep > 0), ..trim }
    }

    /// The samples of a fragment of this track: `moof` is the body of a
    /// `moof` box that starts at `start` in the file (`locate_moof`).
    /// Its first `traf` for this track is read (a fragment has one per
    /// track); none - a fragment of other tracks only - gives no samples.
    /// Each sample's place is checked as it is reached, as `samples`'.
    pub fn fragment<'m>(&self, moof: &'m [u8], start: u64) -> Result<Fragment<'m>, Error> {
        let Some(track) = self.fragmented else { return Err(STRAY_MOOF) };
        let mut first = true;
        for atom in Boxes::new(moof) {
            let atom = atom?;
            if &atom.kind != b"traf" {
                continue;
            }
            let tfhd = need(atom.body, b"tfhd", "a track fragment with no tfhd")?;
            let flags = be32(tfhd, 0)? & 0x00FF_FFFF;
            if be32(tfhd, 4)? != track.id {
                first = false;
                continue;
            }
            // The optional fields, in order, each there if its flag is:
            // where the data is counted from, the sample description,
            // and defaults for duration, size and flags.
            let mut at = 8;
            let mut field = |bit: u32, width: usize| -> Result<Option<u64>, Error> {
                if flags & bit == 0 {
                    return Ok(None);
                }
                let v = if width == 8 { be64(tfhd, at)? } else { u64::from(be32(tfhd, at)?) };
                at += width;
                Ok(Some(v))
            };
            let base_offset = field(0x01, 8)?;
            let description = field(0x02, 4)?.map_or(track.description, |d| d as u32);
            field(0x08, 4)?;
            let size = field(0x10, 4)?.map_or(track.size, |s| s as u32);
            field(0x20, 4)?;
            if description > 1 {
                return Err(Error::Unsupported("an MP4 track with more than one sample description"));
            }
            // A fragment that says it is empty (duration-is-empty).
            if flags & 0x01_0000 != 0 {
                return Ok(Fragment::none());
            }
            // The data counted from the box's start - given; or the
            // moof's (default-base-is-moof, or the first traf, whose
            // data starts at the moof without the flag).
            let base = match base_offset {
                Some(base) => base,
                None if first || flags & 0x02_0000 != 0 => start,
                None => return Err(Error::Unsupported("a track fragment whose data follows another track's")),
            };
            return Ok(Fragment { truns: Boxes::new(atom.body), length: self.length, size, entries: &[], width: 0, size_at: None, index: 0, left: 0, offset: base, base, done: false });
        }
        Ok(Fragment::none())
    }

    /// The file's length, as given (`read`: the file's own).
    pub fn length(&self) -> u64 {
        self.length
    }

    /// Each sample's place in the file, in order.
    pub fn samples(&self) -> Samples<'a> {
        Samples { audio: *self, index: 0, chunk: 0, run: 0, left: 0, offset: 0, done: false }
    }

    /// The bytes of a sample `Samples` gave (empty if it is not in the
    /// file, which `Samples` has checked it is - or if only `moov` was
    /// given, `read_moov`: then the caller reads them from the file).
    pub fn bytes(&self, (offset, size): (u64, u32)) -> &'a [u8] {
        let Ok(start) = usize::try_from(offset) else { return &[] };
        self.file.get(start..).and_then(|s| s.get(..size as usize)).unwrap_or(&[])
    }

    fn chunks(&self) -> usize {
        self.offsets.len() / if self.wide { 8 } else { 4 }
    }

    fn chunk_offset(&self, chunk: usize) -> u64 {
        if self.wide {
            be64(self.offsets, chunk * 8).unwrap_or(u64::MAX)
        } else {
            be32(self.offsets, chunk * 4).map_or(u64::MAX, u64::from)
        }
    }

    /// The `stsc` run's first chunk (numbered from 1) and samples a
    /// chunk.
    fn run(&self, run: usize) -> (u64, u32) {
        (be32(self.runs, run * 12).map_or(u64::MAX, u64::from), be32(self.runs, run * 12 + 4).unwrap_or(1))
    }
}

/// The samples of a track, as (offset, size) in the file: the chunks in
/// order, each holding as many samples as its `stsc` run says, one
/// after another from its offset. An error (the tables run out, or a
/// sample lies outside the file) is given once, and ends the walk.
pub struct Samples<'a> {
    audio: Audio<'a>,
    index: u32,
    /// The next chunk to open, from 0.
    chunk: usize,
    /// The `stsc` run that chunk is in.
    run: usize,
    /// Samples left in the open chunk, and where the next starts.
    left: u32,
    offset: u64,
    done: bool,
}

impl Samples<'_> {
    fn step(&mut self) -> Result<(u64, u32), Error> {
        let a = &self.audio;
        if self.left == 0 {
            if self.chunk >= a.chunks() {
                return Err(Error::Malformed("an MP4 track has more samples than its chunks hold"));
            }
            let runs = a.runs.len() / 12;
            while self.run + 1 < runs && a.run(self.run + 1).0 <= self.chunk as u64 + 1 {
                self.run += 1;
            }
            self.left = a.run(self.run).1; // checked: not 0
            self.offset = a.chunk_offset(self.chunk);
            self.chunk += 1;
        }
        let size = a.sizes.get(self.index);
        let end = self.offset.checked_add(u64::from(size)).filter(|&end| end <= a.length);
        let Some(end) = end else { return Err(Error::Malformed("an MP4 sample lies past the end of the file (cut short?)")) };
        let sample = (self.offset, size);
        self.offset = end;
        self.left -= 1;
        self.index += 1;
        Ok(sample)
    }
}

impl Iterator for Samples<'_> {
    type Item = Result<(u64, u32), Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.index >= self.audio.samples {
            return None;
        }
        let step = self.step();
        self.done = step.is_err();
        Some(step)
    }
}

/// The samples of one track's fragment (`Audio::fragment`), as
/// (offset, size) in the file: each `trun` in order, its samples one
/// after another from where it says its data starts (or where the run
/// before it ended). As `Samples`: an error is given once, and ends the
/// walk; a run's count is bounded by its table's bytes, or (every
/// sample the default size) by the file's length over that size.
pub struct Fragment<'m> {
    truns: Boxes<'m>,
    length: u64,
    /// The default sample size (`tfhd`'s, else `trex`'s).
    size: u32,
    /// The open run's per-sample entries, each `width` bytes, its size
    /// at `size_at` in each if the run gives sizes.
    entries: &'m [u8],
    width: usize,
    size_at: Option<usize>,
    index: usize,
    left: u32,
    /// Where the next sample starts; what a run's data offset is from.
    offset: u64,
    base: u64,
    done: bool,
}

impl<'m> Fragment<'m> {
    fn none() -> Fragment<'m> {
        Fragment { truns: Boxes::new(&[]), length: 0, size: 0, entries: &[], width: 0, size_at: None, index: 0, left: 0, offset: 0, base: 0, done: true }
    }

    /// Opens a `trun`: its flags say which fields are there - a data
    /// offset (0x1, signed, from the base), the first sample's flags
    /// (0x4), then per sample a duration (0x100), size (0x200), flags
    /// (0x400) and composition time offset (0x800), 4 bytes each.
    fn open(&mut self, trun: &'m [u8]) -> Result<(), Error> {
        let flags = be32(trun, 0)? & 0x00FF_FFFF;
        let count = be32(trun, 4)?;
        let mut at = 8;
        if flags & 0x01 != 0 {
            let delta = i64::from(be32(trun, at)? as i32);
            self.offset = self.base.checked_add_signed(delta).ok_or(Error::Malformed("a track run's data offset before the file's start"))?;
            at += 4;
        }
        if flags & 0x04 != 0 {
            at += 4;
        }
        let width = 4 * (flags & 0xF00).count_ones() as usize;
        self.size_at = (flags & 0x200 != 0).then_some(if flags & 0x100 != 0 { 4 } else { 0 });
        self.entries = table(trun, at, count, width)?;
        if self.size_at.is_none() && count > 0 {
            if self.size == 0 {
                return Err(Error::Malformed("a track run whose samples have no size"));
            }
            if u64::from(count) * u64::from(self.size) > self.length {
                return Err(Error::Malformed("an MP4 track says more sample data than the file holds"));
            }
        }
        self.width = width;
        self.index = 0;
        self.left = count;
        Ok(())
    }

    fn step(&mut self) -> Option<Result<(u64, u32), Error>> {
        while self.left == 0 {
            let atom = match self.truns.next()? {
                Ok(atom) => atom,
                Err(e) => return Some(Err(e)),
            };
            if &atom.kind == b"trun" {
                if let Err(e) = self.open(atom.body) {
                    return Some(Err(e));
                }
            }
        }
        let size = match self.size_at {
            // The run's table was checked to hold every entry.
            Some(o) => self.index.checked_mul(self.width).and_then(|at| be32(self.entries, at + o).ok()).unwrap_or(0),
            None => self.size,
        };
        let end = self.offset.checked_add(u64::from(size)).filter(|&end| end <= self.length);
        let Some(end) = end else { return Some(Err(Error::Malformed("an MP4 sample lies past the end of the file (cut short?)"))) };
        let sample = (self.offset, size);
        self.offset = end;
        self.left -= 1;
        self.index += 1;
        Some(Ok(sample))
    }
}

impl Iterator for Fragment<'_> {
    type Item = Result<(u64, u32), Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let step = self.step();
        self.done = !matches!(step, Some(Ok(_)));
        step
    }
}
