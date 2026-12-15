//! The three header packets (specification section 4.2): identification
//! (channels, rate, block sizes), comment (vendor and tags, kept for the
//! player to show), and setup - the codebooks, floors, residues,
//! mappings and modes every audio packet is decoded with.
//!
//! Everything read here is checked against everything it refers to, so
//! the audio decoder can index without failing: a floor's books exist, a
//! residue's books have vectors, a mapping's channels and submaps are in
//! range, a mode's mapping exists. libvorbis's further checks are made
//! too, so a setup it refuses is refused here (a residue's class book too
//! small for its classes, floor 1 with two points at the same place).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::bits::{ilog, Bits};
use crate::codebook::{Codebook, MAX_TOTAL_CACHE, MAX_TOTAL_ENTRIES};
use crate::Error;

/// The most channels decoded. Vorbis allows 255; the player plays 8
/// (the most for which the specification gives an order), and each
/// channel costs buffers of a long block.
pub const MAX_CHANNELS: usize = 8;

/// What the identification header says (section 4.2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// 1 to 8, in the order of section 4.3.9: mono; left, right; left,
    /// centre, right; front left, front right, rear left, rear right;
    /// then 5.0, 5.1, 6.1 and 7.1 as listed there.
    pub channels: usize,
    /// Samples a second a channel.
    pub rate: u32,
    /// The bit rates the encoder announced (0 or negative: not given).
    pub bitrate_maximum: i32,
    pub bitrate_nominal: i32,
    pub bitrate_minimum: i32,
    /// The short and long block sizes: powers of two from 64 to 8192.
    pub blocksize: [usize; 2],
}

/// Reads an identification header packet.
pub fn read_identification(p: &[u8]) -> Result<Info, Error> {
    if p.len() < 7 || p[0] != 1 || &p[1..7] != b"vorbis" {
        return Err(Error::NotVorbis);
    }
    let mut b = Bits::new(&p[7..]);
    let version = b.read(32).ok_or(Error::Truncated)?;
    if version != 0 {
        return Err(Error::Unsupported("a Vorbis version other than 0"));
    }
    let channels = b.read(8).ok_or(Error::Truncated)? as usize;
    let rate = b.read(32).ok_or(Error::Truncated)?;
    let bitrate_maximum = b.read(32).ok_or(Error::Truncated)? as i32;
    let bitrate_nominal = b.read(32).ok_or(Error::Truncated)? as i32;
    let bitrate_minimum = b.read(32).ok_or(Error::Truncated)? as i32;
    let b0 = b.read(4).ok_or(Error::Truncated)?;
    let b1 = b.read(4).ok_or(Error::Truncated)?;
    let framing = b.flag().ok_or(Error::Truncated)?;
    if channels == 0 {
        return Err(Error::Corrupt("a stream of no channels"));
    }
    if channels > MAX_CHANNELS {
        return Err(Error::Unsupported("more than 8 channels"));
    }
    if rate == 0 {
        return Err(Error::Corrupt("a sample rate of 0"));
    }
    if !(6..=13).contains(&b0) || !(6..=13).contains(&b1) || b0 > b1 {
        return Err(Error::Corrupt("block sizes out of range"));
    }
    if !framing {
        return Err(Error::Corrupt("no framing bit after the identification header"));
    }
    Ok(Info { channels, rate, bitrate_maximum, bitrate_nominal, bitrate_minimum, blocksize: [1 << b0, 1 << b1] })
}

/// What the comment header says (section 5): who made the stream, and
/// its tags ("TITLE=...", "ARTIST=..."), as text with anything that is
/// not UTF-8 replaced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    pub vendor: String,
    pub tags: Vec<String>,
}

/// The most tags kept: a stream may claim 2^32.
const MAX_TAGS: usize = 256;
/// The longest tag kept (longer ones are cut; pictures are tags too).
const MAX_TAG: usize = 1024;

/// Reads a comment header packet. A packet that is a comment header but
/// broken inside gives what could be read: tags are only shown, so they
/// are no reason to refuse a stream.
pub fn read_comments(p: &[u8]) -> Result<Comments, Error> {
    if p.len() < 7 || p[0] != 3 || &p[1..7] != b"vorbis" {
        return Err(Error::Corrupt("no comment header after the identification header"));
    }
    let mut c = Comments::default();
    let mut at = 7usize;
    let field = |at: &mut usize| -> Option<&[u8]> {
        let len = u32::from_le_bytes(p.get(*at..*at + 4)?.try_into().ok()?) as usize;
        *at += 4;
        let s = p.get(*at..at.checked_add(len)?)?;
        *at += len;
        Some(s)
    };
    let Some(vendor) = field(&mut at) else { return Ok(c) };
    c.vendor = text(vendor);
    let Some(count) = p.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) else { return Ok(c) };
    at += 4;
    for _ in 0..count {
        let Some(tag) = field(&mut at) else { break };
        if c.tags.len() < MAX_TAGS {
            c.tags.push(text(tag));
        }
    }
    Ok(c)
}

fn text(bytes: &[u8]) -> String {
    let bytes = &bytes[..bytes.len().min(MAX_TAG)];
    String::from_utf8_lossy(bytes).into_owned()
}

/// Floor 0 (section 6.2.1): a curve from line spectral pairs.
pub struct Floor0 {
    pub order: usize,
    pub rate: u32,
    pub bark_map_size: u32,
    pub amplitude_bits: u32,
    pub amplitude_offset: u32,
    pub books: Vec<usize>,
}

/// Floor 1 (section 7.2.2): a curve of straight lines between points.
pub struct Floor1 {
    pub partition_class: Vec<usize>,
    pub class_dimensions: [usize; 16],
    pub class_subclasses: [u32; 16],
    pub class_masterbook: [usize; 16],
    /// Per class, the book of each subclass (None: values are 0).
    pub subclass_books: [[Option<usize>; 8]; 16],
    pub multiplier: i32,
    /// The points' positions (X list): 0 and 2^rangebits first.
    pub x: Vec<i32>,
    /// For each point from the third, the points before it nearest
    /// below and above (section 9.2.4 and 9.2.5).
    pub low: Vec<usize>,
    pub high: Vec<usize>,
    /// The points in order of position.
    pub sorted: Vec<usize>,
}

pub enum Floor {
    Zero(Floor0),
    One(Floor1),
}

/// A residue (section 8.6.1).
pub struct Residue {
    /// 0, 1 or 2.
    pub kind: u16,
    pub begin: usize,
    pub end: usize,
    pub partition_size: usize,
    pub classifications: usize,
    pub classbook: usize,
    /// For each class, the book of each of the 8 passes.
    pub books: Vec<[Option<usize>; 8]>,
    /// Passes with a book in any class (libvorbis reads no class words
    /// at all when there are none).
    pub stages: usize,
    /// Class combinations a class word codes: classifications to the
    /// class book's dimensions (at most its entries).
    pub partvals: usize,
}

/// A mapping (section 4.2.4, mapping type 0).
pub struct Mapping {
    /// Coupling steps: (magnitude channel, angle channel).
    pub coupling: Vec<(usize, usize)>,
    /// Each channel's submap.
    pub mux: Vec<usize>,
    /// Each submap's floor and residue.
    pub submaps: Vec<(usize, usize)>,
}

pub struct Mode {
    pub long: bool,
    pub mapping: usize,
}

/// The setup header, all of it.
pub struct Setup {
    pub codebooks: Vec<Codebook>,
    pub floors: Vec<Floor>,
    pub residues: Vec<Residue>,
    pub mappings: Vec<Mapping>,
    pub modes: Vec<Mode>,
}

fn read(b: &mut Bits, n: u32) -> Result<u32, Error> {
    b.read(n).ok_or(Error::Truncated)
}

fn read_usize(b: &mut Bits, n: u32) -> Result<usize, Error> {
    read(b, n).map(|v| v as usize)
}

/// Reads a setup header packet for a stream of `info`.
pub fn read_setup(p: &[u8], info: &Info) -> Result<Setup, Error> {
    if p.len() < 7 || p[0] != 5 || &p[1..7] != b"vorbis" {
        return Err(Error::Corrupt("no setup header after the comment header"));
    }
    let mut b = Bits::new(&p[7..]);
    let b = &mut b;
    let channels = info.channels;

    let count = read_usize(b, 8)? + 1;
    let mut codebooks = Vec::with_capacity(count);
    let mut budget = MAX_TOTAL_ENTRIES;
    let mut cache_budget = MAX_TOTAL_CACHE;
    for _ in 0..count {
        codebooks.push(Codebook::read(b, &mut budget, &mut cache_budget)?);
    }
    let books = codebooks.len();
    let book = |b: &mut Bits| -> Result<usize, Error> {
        let n = read_usize(b, 8)?;
        if n >= books {
            return Err(Error::Corrupt("a codebook that is not there"));
        }
        Ok(n)
    };

    // Time domain transforms: placeholders, all must be 0.
    let count = read_usize(b, 6)? + 1;
    for _ in 0..count {
        if read(b, 16)? != 0 {
            return Err(Error::Corrupt("a time domain transform other than 0"));
        }
    }

    let count = read_usize(b, 6)? + 1;
    let mut floors = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = read(b, 16)?;
        floors.push(match kind {
            0 => {
                let order = read_usize(b, 8)?;
                let rate = read(b, 16)?;
                let bark_map_size = read(b, 16)?;
                let amplitude_bits = read(b, 6)?;
                let amplitude_offset = read(b, 8)?;
                let n = read_usize(b, 4)? + 1;
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    let k = book(b)?;
                    if !codebooks[k].has_vectors() || codebooks[k].dimensions == 0 {
                        return Err(Error::Corrupt("a floor 0 book without vectors"));
                    }
                    list.push(k);
                }
                if order < 1 || rate < 1 || bark_map_size < 1 {
                    return Err(Error::Corrupt("a floor 0 of no order, rate or bark map"));
                }
                Floor::Zero(Floor0 { order, rate, bark_map_size, amplitude_bits, amplitude_offset, books: list })
            }
            1 => Floor::One(read_floor1(b, &book, books)?),
            _ => return Err(Error::Corrupt("a floor type other than 0 and 1")),
        });
    }

    let count = read_usize(b, 6)? + 1;
    let mut residues = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = read(b, 16)?;
        if kind > 2 {
            return Err(Error::Corrupt("a residue type other than 0, 1 and 2"));
        }
        let begin = read_usize(b, 24)?;
        let end = read_usize(b, 24)?;
        let partition_size = read_usize(b, 24)? + 1;
        let classifications = read_usize(b, 6)? + 1;
        let classbook = book(b)?;
        let mut cascade = Vec::with_capacity(classifications);
        for _ in 0..classifications {
            let low = read(b, 3)?;
            let high = if b.flag().ok_or(Error::Truncated)? { read(b, 5)? } else { 0 };
            cascade.push(high << 3 | low);
        }
        let mut list = Vec::with_capacity(classifications);
        for &c in &cascade {
            let mut passes = [None; 8];
            for (j, slot) in passes.iter_mut().enumerate() {
                if c & (1 << j) != 0 {
                    let k = book(b)?;
                    if !codebooks[k].has_vectors() || codebooks[k].dimensions == 0 {
                        return Err(Error::Corrupt("a residue book without vectors"));
                    }
                    *slot = Some(k);
                }
            }
            list.push(passes);
        }
        // The class book's entries must hold every combination of
        // classes its dimensions code (libvorbis refuses it otherwise).
        let cb = &codebooks[classbook];
        let mut combinations = 1usize;
        for _ in 0..cb.dimensions {
            combinations = combinations.saturating_mul(classifications);
            if combinations > cb.entries {
                return Err(Error::Corrupt("a residue class book too small for its classes"));
            }
        }
        if cb.dimensions == 0 {
            return Err(Error::Corrupt("a residue class book of no dimensions"));
        }
        let stages = cascade.iter().map(|&c| 32 - c.leading_zeros() as usize).max().unwrap_or(0);
        residues.push(Residue { kind: kind as u16, begin, end, partition_size, classifications, classbook, books: list, stages, partvals: combinations });
    }

    let count = read_usize(b, 6)? + 1;
    let mut mappings = Vec::with_capacity(count);
    for _ in 0..count {
        if read(b, 16)? != 0 {
            return Err(Error::Corrupt("a mapping type other than 0"));
        }
        let submaps = if b.flag().ok_or(Error::Truncated)? { read_usize(b, 4)? + 1 } else { 1 };
        let mut coupling = Vec::new();
        if b.flag().ok_or(Error::Truncated)? {
            let steps = read_usize(b, 8)? + 1;
            let bits = ilog(channels as u32 - 1);
            for _ in 0..steps {
                let magnitude = read_usize(b, bits)?;
                let angle = read_usize(b, bits)?;
                if magnitude == angle || magnitude >= channels || angle >= channels {
                    return Err(Error::Corrupt("a coupling step of impossible channels"));
                }
                coupling.push((magnitude, angle));
            }
        }
        if read(b, 2)? != 0 {
            return Err(Error::Corrupt("a mapping's reserved bits are not 0"));
        }
        let mut mux = vec![0usize; channels];
        if submaps > 1 {
            for m in mux.iter_mut() {
                *m = read_usize(b, 4)?;
                if *m >= submaps {
                    return Err(Error::Corrupt("a channel in a submap that is not there"));
                }
            }
        }
        let mut list = Vec::with_capacity(submaps);
        for _ in 0..submaps {
            read(b, 8)?; // a time configuration, unused
            let floor = read_usize(b, 8)?;
            let residue = read_usize(b, 8)?;
            if floor >= floors.len() || residue >= residues.len() {
                return Err(Error::Corrupt("a submap's floor or residue is not there"));
            }
            list.push((floor, residue));
        }
        mappings.push(Mapping { coupling, mux, submaps: list });
    }

    let count = read_usize(b, 6)? + 1;
    let mut modes = Vec::with_capacity(count);
    for _ in 0..count {
        let long = b.flag().ok_or(Error::Truncated)?;
        let window = read(b, 16)?;
        let transform = read(b, 16)?;
        let mapping = read_usize(b, 8)?;
        if window != 0 || transform != 0 {
            return Err(Error::Corrupt("a mode's window or transform type is not 0"));
        }
        if mapping >= mappings.len() {
            return Err(Error::Corrupt("a mode's mapping is not there"));
        }
        modes.push(Mode { long, mapping });
    }
    if !b.flag().ok_or(Error::Truncated)? {
        return Err(Error::Corrupt("no framing bit after the setup header"));
    }
    Ok(Setup { codebooks, floors, residues, mappings, modes })
}

/// The most points floor 1 may have: 2 and 63 more (libvorbis's limit,
/// VIF_POSIT; the specification's is 65 in all).
const MAX_FLOOR1_POINTS: usize = 65;

fn read_floor1(b: &mut Bits, book: &dyn Fn(&mut Bits) -> Result<usize, Error>, books: usize) -> Result<Floor1, Error> {
    let partitions = read_usize(b, 5)?;
    let mut partition_class = Vec::with_capacity(partitions);
    let mut classes = 0usize;
    for _ in 0..partitions {
        let c = read_usize(b, 4)?;
        classes = classes.max(c + 1);
        partition_class.push(c);
    }
    let mut class_dimensions = [0usize; 16];
    let mut class_subclasses = [0u32; 16];
    let mut class_masterbook = [0usize; 16];
    let mut subclass_books = [[None; 8]; 16];
    for c in 0..classes {
        class_dimensions[c] = read_usize(b, 3)? + 1;
        class_subclasses[c] = read(b, 2)?;
        if class_subclasses[c] > 0 {
            class_masterbook[c] = book(b)?;
        }
        for j in 0..(1usize << class_subclasses[c]) {
            let n = read_usize(b, 8)?;
            // Stored plus one: 0 is "no book".
            subclass_books[c][j] = match n {
                0 => None,
                _ if n - 1 < books => Some(n - 1),
                _ => return Err(Error::Corrupt("a codebook that is not there")),
            };
        }
    }
    let multiplier = read(b, 2)? as i32 + 1;
    let rangebits = read(b, 4)?;
    let mut x = vec![0i32, 1i32 << rangebits];
    for &c in &partition_class {
        for _ in 0..class_dimensions[c] {
            if x.len() >= MAX_FLOOR1_POINTS {
                return Err(Error::Corrupt("a floor 1 of too many points"));
            }
            x.push(read(b, rangebits)? as i32);
        }
    }
    let n = x.len();
    let mut sorted: Vec<usize> = (0..n).collect();
    sorted.sort_by_key(|&i| x[i]);
    if sorted.windows(2).any(|w| x[w[0]] == x[w[1]]) {
        return Err(Error::Corrupt("two floor 1 points at one place"));
    }
    let mut low = vec![0usize; n];
    let mut high = vec![1usize; n];
    for i in 2..n {
        let (mut lo, mut hi) = (0usize, 1usize);
        for j in 0..i {
            if x[j] < x[i] && x[j] > x[lo] {
                lo = j;
            }
            if x[j] > x[i] && x[j] < x[hi] {
                hi = j;
            }
        }
        low[i] = lo;
        high[i] = hi;
    }
    Ok(Floor1 { partition_class, class_dimensions, class_subclasses, class_masterbook, subclass_books, multiplier, x, low, high, sorted })
}
