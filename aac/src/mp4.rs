//! MP4 files (`.m4a`, ISO/IEC 14496-12 and 14496-14), read for their
//! first audio track (m4a-1): where its samples are and what they are.
//!
//! An MP4 file is a tree of boxes: a 32-bit size (1: a 64-bit size
//! follows the type; 0: to the end of the file), a four-letter type,
//! then the body. What is read here:
//!
//! - top level: `moov` (the index, before or after the samples) and
//!   `moof`, refused (fragmented files are not read);
//! - `moov/trak/mdia`: `hdlr` (the first track whose handler is `soun`),
//!   `mdhd` (its timescale and duration), and `trak/edts/elst` (one
//!   plain edit, whose start is the encoder's delay to skip; anything
//!   else is refused);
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
const FRAGMENTED: Error = Error::Unsupported("fragmented MP4 not supported");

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
    file: &'a [u8],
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
    /// How many samples, and the sum of their durations (`stts`).
    pub samples: u32,
    pub stts_duration: u64,
    sizes: Sizes<'a>,
    /// `stsc`'s entries, 12 bytes each, checked.
    runs: &'a [u8],
    /// `stco`'s (4 bytes each) or `co64`'s (8) chunk offsets.
    offsets: &'a [u8],
    wide: bool,
}

/// Reads `file`, a whole MP4 file, for its first audio track.
pub fn read(file: &[u8]) -> Result<Audio<'_>, Error> {
    let mut moov = None;
    for atom in Boxes::top(file) {
        let atom = atom?;
        match &atom.kind {
            b"moov" if moov.is_none() => {
                if atom.cut {
                    return Err(CUT);
                }
                moov = Some(atom.body);
            }
            b"moof" => return Err(FRAGMENTED),
            _ => {}
        }
    }
    let moov = moov.ok_or(Error::Malformed("no moov box: not an MP4 file, or one cut short"))?;
    if find(moov, b"mvex")?.is_some() {
        return Err(FRAGMENTED);
    }
    for atom in Boxes::new(moov) {
        let atom = atom?;
        if &atom.kind == b"trak" {
            if let Some(audio) = track(file, atom.body)? {
                return Ok(audio);
            }
        }
    }
    Err(Error::Unsupported("an MP4 file with no audio track"))
}

/// A `trak`: its audio, if its handler is `soun`.
fn track<'a>(file: &'a [u8], trak: &'a [u8]) -> Result<Option<Audio<'a>>, Error> {
    let Some(mdia) = find(trak, b"mdia")? else { return Ok(None) };
    let Some(hdlr) = find(mdia, b"hdlr")? else { return Ok(None) };
    if be32(hdlr, 8)? != u32::from_be_bytes(*b"soun") {
        return Ok(None);
    }
    let skip = match find(trak, b"edts")? {
        Some(edts) => match find(edts, b"elst")? {
            Some(elst) => edit(elst)?,
            None => 0,
        },
        None => 0,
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
            if count > 0 && u64::from(count) * u64::from(size) > file.len() as u64 {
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
    Ok(Some(Audio { file, timescale, duration, channels, rate, object_type, specific, skip, samples, stts_duration, sizes, runs, offsets, wide }))
}

/// An edit list: one plain edit (rate 1, not empty) is the encoder's
/// delay to skip - what AAC files' writers put there. More is refused.
fn edit(elst: &[u8]) -> Result<u64, Error> {
    const REFUSED: Error = Error::Unsupported("an MP4 edit list other than one plain edit");
    let version = *elst.first().ok_or(CUT)?;
    match be32(elst, 4)? {
        0 => Ok(0),
        1 => {
            let (start, rate) = match version {
                0 => (i64::from(be32(elst, 12)? as i32), be32(elst, 16)?),
                1 => (be64(elst, 16)? as i64, be32(elst, 24)?),
                _ => return Err(Error::Unsupported("an elst box of a version after 1")),
            };
            // -1 is an empty edit (silence first); rate 1.0 is 0x00010000.
            if start < 0 || rate != 0x0001_0000 {
                return Err(REFUSED);
            }
            Ok(start as u64)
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
    /// Each sample's place in the file, in order.
    pub fn samples(&self) -> Samples<'a> {
        Samples { audio: *self, index: 0, chunk: 0, run: 0, left: 0, offset: 0, done: false }
    }

    /// The bytes of a sample `Samples` gave (empty if it is not in the
    /// file, which `Samples` has checked it is).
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
        let end = self.offset.checked_add(u64::from(size)).filter(|&end| end <= a.file.len() as u64);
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
