//! AAC-LC (K238, the last of its five formats): from untrusted bytes to
//! 16-bit samples. Step 1 read each channel's dequantized spectral
//! coefficients; step 2 makes the samples.
//!
//! An `.aac` file is a run of ADTS frames (`adts`), each a header and one
//! to four raw data blocks of 1024 samples per channel; an MP4 file
//! keeps the same raw data blocks and says what they are in an
//! AudioSpecificConfig (`config`). A raw data block (`element`) is a
//! list of elements - single channels, channel pairs, fill - and each
//! channel (`ics`) is a window layout, a codebook per band, scalefactors,
//! and Huffman-coded quantized spectral values (`huffman`, with the
//! standard's codebooks in `tables`), dequantized here.
//!
//! **Step 2** (`Stream`): the spectral tools (`tools`: perceptual noise
//! substitution, mid/side and intensity stereo, TNS), then the
//! filterbank (`filterbank`: the inverse MDCT through an FFT, the sine
//! and KBD windows with the shape switching between frames, overlap-add
//! for all four window sequences), then interleaved i16 samples, clipped.
//! `play` reads `.aac` (ADTS) files with it, and `.m4a` files through
//! `mp4` (m4a-1: the first audio track's AudioSpecificConfig and the
//! place of each sample, fed to `Stream::decode_raw`).
//!
//! **HE-AAC** (m8-small-1): spectral band replication and parametric
//! stereo (`sbr`, `sbr::ps`) on top of the core - see `Stream`.
//!
//! # Where it comes from
//!
//! Written here from the syntax and decoding process of ISO/IEC 14496-3
//! (subpart 4, general audio coding) and 13818-7 (MPEG-2 AAC, the same
//! for LC). No decoder's code was used; the codebooks' numbers were
//! recovered by script from one decoder's packed copy of the standard's
//! tables, and are checked to be complete prefix codes - see `tables`.
//!
//! # Untrusted input
//!
//! Every count and index read from a frame is checked against the
//! standard's bounds before it sizes or indexes anything; reading past a
//! frame's end gives zero bits and an error at the next check; every
//! loop that reads is bounded by the standard's counts or by the bits
//! left. The host tests cut, change and make up frames to hold it to
//! that: refused or read, never a panic.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod adts;
mod bits;
pub mod config;
pub mod element;
pub mod filterbank;
pub mod huffman;
pub mod ics;
mod maths;
pub mod mp4;
pub mod sbr;
pub mod tables;
pub mod tools;

#[cfg(test)]
mod tests;

use alloc::boxed::Box;
use alloc::vec::Vec;
use element::Element;
use ics::{Bands, Channel};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Error {
    /// No ADTS sync word where a frame should start.
    NotAdts,
    /// The bytes end before what they say is there.
    Truncated,
    /// Against the standard's syntax or bounds.
    Malformed(&'static str),
    /// Valid, but not something this decoder does (yet).
    Unsupported(&'static str),
}

impl Error {
    pub fn describe(&self) -> &'static str {
        match self {
            Error::NotAdts => "not an ADTS (.aac) frame",
            Error::Truncated => "an AAC frame cut short",
            Error::Malformed(what) | Error::Unsupported(what) => what,
        }
    }
}

/// One ADTS frame, read: its header and each raw data block's elements.
#[derive(Debug, PartialEq)]
pub struct Frame {
    pub header: adts::Header,
    pub blocks: Vec<Vec<element::Element>>,
}

/// The decoder's tables, made once (the codebooks as trees, checked;
/// the 4/3-power table).
pub struct Decoder {
    tools: ics::Tools,
}

impl Decoder {
    pub fn new() -> Decoder {
        use tables::*;
        // The tables are checked by the tests; a failure here would be a
        // build of broken tables, not anything a file can cause.
        let book = |t: &[(u32, u8)]| huffman::Book::new(t).expect("the standard's codebooks are complete prefix codes");
        Decoder {
            tools: ics::Tools {
                scalefactor: book(&SCALEFACTOR),
                spectral: [
                    book(&BOOK1),
                    book(&BOOK2),
                    book(&BOOK3),
                    book(&BOOK4),
                    book(&BOOK5),
                    book(&BOOK6),
                    book(&BOOK7),
                    book(&BOOK8),
                    book(&BOOK9),
                    book(&BOOK10),
                    book(&BOOK11),
                ],
                pow43: ics::pow43_table(),
            },
        }
    }

    /// The ADTS frame at the start of `data` (more may follow it).
    pub fn frame(&self, data: &[u8]) -> Result<Frame, Error> {
        let (header, bytes) = adts::frame(data)?;
        let (long, short) = tables::bands(usize::from(header.rate_index)).ok_or(Error::Malformed("a reserved sampling rate index"))?;
        let bands = ics::Bands { long, short };
        let mut b = bits::Bits::new(&bytes[header.length()..]);
        let mut blocks = Vec::new();
        for _ in 0..header.blocks {
            blocks.push(element::raw_data_block(&mut b, &self.tools, &bands)?);
            if header.crc && header.blocks > 1 {
                b.skip(16); // the block's own CRC (not checked: step 1)
            }
            if b.over {
                return Err(Error::Truncated);
            }
        }
        Ok(Frame { header, blocks })
    }

    /// One raw data block, as an MP4 sample holds it, for the config's
    /// rate.
    pub fn raw_block(&self, config: &config::Config, data: &[u8]) -> Result<Vec<element::Element>, Error> {
        let (long, short) = tables::bands(usize::from(config.rate_index)).ok_or(Error::Malformed("a reserved sampling rate index"))?;
        let mut b = bits::Bits::new(data);
        element::raw_data_block(&mut b, &self.tools, &ics::Bands { long, short })
    }
}

impl Default for Decoder {
    fn default() -> Decoder {
        Decoder::new()
    }
}

/// A channel's memory between frames: the second half of its last
/// window (added to the next frame's first) and that window's shape
/// (the next window's rising half takes it).
struct Memory {
    overlap: Box<[f32; 1024]>,
    shape: u8,
}

/// How many channels a channel configuration (table 1.19) lays out: 1-6
/// as numbered, 7 the 7.1 layout.
pub fn channels(config: u8) -> usize {
    match config {
        7 => 8,
        n => usize::from(n),
    }
}

/// A stream being decoded to samples: the decoder's tables, the
/// filterbank, each output channel's memory, and the noise generator.
///
/// The channels come out in the order of the block's elements (a pair
/// as its two), as many as the channel configuration says: a block
/// with fewer leaves the rest silent, one with more has the extra
/// dropped. A change of rate or configuration starts the memories
/// afresh (a new stream glued on).
///
/// **HE-AAC** (m8-small-1): when the config signals SBR, or the first
/// frame carries SBR payloads (implicit signalling, as every ADTS file
/// and many MP4 files do), every channel element goes through SBR
/// (`sbr`), and a raw data block gives 2048 samples a channel at twice
/// the core's rate. A mono stream whose first frame has parametric
/// stereo (HE-AAC v2), or whose config signals it, comes out as two
/// channels. Whether SBR is used is settled by the first frame, so the
/// rate never changes under a player.
pub struct Stream {
    decoder: Decoder,
    filterbank: filterbank::Filterbank,
    memory: Vec<Memory>,
    noise: tools::Noise,
    rate_index: u8,
    /// The channel configuration's count (the core's), and the count
    /// that comes out (two for a mono core with PS).
    core: usize,
    channels: usize,
    /// Whether the first frame has been seen (SBR and PS settled).
    settled: bool,
    sbr: Option<SbrState>,
    shared: Option<Box<sbr::Shared>>,
    samples: Box<[f32; 1024]>,
}

/// The SBR of each channel element, by its place in the block.
struct SbrState {
    elements: Vec<sbr::Sbr>,
    /// The mono core's output is two channels (PS).
    stereo: bool,
    /// No block decoded yet (PS in it may still make two channels).
    fresh: bool,
}

impl Default for Stream {
    fn default() -> Stream {
        Stream::new()
    }
}

impl Stream {
    pub fn new() -> Stream {
        Stream {
            decoder: Decoder::new(),
            filterbank: filterbank::Filterbank::new(),
            memory: Vec::new(),
            noise: tools::Noise(0x1F2E_3D4C),
            rate_index: 0,
            core: 0,
            channels: 0,
            settled: false,
            sbr: None,
            shared: None,
            samples: Box::new([0.0; 1024]),
        }
    }

    /// The rate in Hz and the channel count of the last frame decoded
    /// (0 channels before the first) - with SBR, twice the core's rate.
    pub fn rate(&self) -> u32 {
        let core = tables::RATES.get(usize::from(self.rate_index)).copied().unwrap_or(0);
        if self.sbr.is_some() {
            2 * core
        } else {
            core
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Whether SBR is in use (HE-AAC), and parametric stereo.
    pub fn sbr(&self) -> bool {
        self.sbr.is_some()
    }

    pub fn ps(&self) -> bool {
        self.sbr.as_ref().is_some_and(|s| s.stereo)
    }

    /// The ADTS frame at the start of `data`: its samples appended to
    /// `out`, interleaved, 1024 a channel per raw data block (2048 with
    /// SBR). Returns the frame's length in bytes (where the next one
    /// starts). On an error nothing is appended and the memories are as
    /// before.
    pub fn decode(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<usize, Error> {
        let frame = self.decoder.frame(data)?;
        let length = frame.header.frame_length;
        let found = frame.blocks.iter().flatten().any(|e| matches!(e, Element::Sbr { .. }));
        self.start(frame.header.rate_index, channels(frame.header.channels_config), found, false);
        for block in frame.blocks {
            self.block(block, out)?;
        }
        Ok(length)
    }

    /// One raw data block, as an MP4 sample holds it, for the config's
    /// rate and channels.
    pub fn decode_raw(&mut self, config: &config::Config, data: &[u8], out: &mut Vec<i16>) -> Result<(), Error> {
        let block = self.decoder.raw_block(config, data)?;
        let count = channels(config.channels_config);
        if count == 0 {
            return Err(Error::Unsupported("channels laid out by a program config element"));
        }
        let found = config.sbr || block.iter().any(|e| matches!(e, Element::Sbr { .. }));
        self.start(config.rate_index, count, found, config.ps);
        self.block(block, out)
    }

    /// A new rate or layout starts afresh; the first frame settles SBR
    /// (`sbr`: SBR signalled or found) and an explicitly signalled PS.
    fn start(&mut self, rate_index: u8, channels: usize, sbr: bool, ps: bool) {
        if rate_index != self.rate_index || channels != self.core || !self.settled {
            self.rate_index = rate_index;
            self.core = channels;
            self.channels = channels;
            self.memory = (0..channels).map(|_| Memory { overlap: Box::new([0.0; 1024]), shape: filterbank::SINE }).collect();
            // SBR's output rates are those of its tables: a core of 8 to
            // 48 kHz.
            let core = tables::RATES.get(usize::from(rate_index)).copied().unwrap_or(0);
            self.sbr = if sbr && (8000..=48000).contains(&core) {
                if self.shared.is_none() {
                    self.shared = Some(Box::new(sbr::Shared::new()));
                }
                Some(SbrState { elements: Vec::new(), stereo: ps && channels == 1, fresh: true })
            } else {
                None
            };
            if self.sbr.as_ref().is_some_and(|s| s.stereo) {
                self.channels = 2;
            }
            self.settled = true;
        }
    }

    fn block(&mut self, block: Vec<Element>, out: &mut Vec<i16>) -> Result<(), Error> {
        let (long, short) = tables::bands(usize::from(self.rate_index)).ok_or(Error::Malformed("a reserved sampling rate index"))?;
        let bands = Bands { long, short };
        if self.sbr.is_some() {
            return self.block_sbr(&bands, block, out);
        }
        let first = out.len();
        out.resize(first + 1024 * self.channels, 0);
        let frame = &mut out[first..];
        let mut slot = 0;
        let stride = self.channels;
        let mut put = |samples: &[f32; 1024], slot: usize| {
            if slot < stride {
                for (i, &v) in samples.iter().enumerate() {
                    frame[i * stride + slot] = to_i16(v);
                }
            }
        };
        for element in block {
            match element {
                Element::Single { mut channel, .. } | Element::Lfe { mut channel, .. } => {
                    tools::noise(&bands, &mut channel, None, &mut self.noise);
                    if self.finish(&bands, &mut channel, slot) {
                        put(&self.samples, slot);
                    }
                    slot += 1;
                }
                Element::Pair { mid_side, mut left, mut right, .. } => {
                    tools::noise(&bands, &mut left, Some((&mut right, &mid_side)), &mut self.noise);
                    tools::mid_side(&bands, &mid_side, &mut left, &mut right);
                    tools::intensity(&bands, &mid_side, &left, &mut right);
                    if self.finish(&bands, &mut left, slot) {
                        put(&self.samples, slot);
                    }
                    if self.finish(&bands, &mut right, slot + 1) {
                        put(&self.samples, slot + 1);
                    }
                    slot += 2;
                }
                Element::Sbr { .. } => {}
            }
        }
        Ok(())
    }

    /// A block through SBR: each channel element's SBR payload read
    /// first (the first block settles PS), then its core samples made
    /// and doubled.
    fn block_sbr(&mut self, bands: &Bands, block: Vec<Element>, out: &mut Vec<i16>) -> Result<(), Error> {
        let shared = self.shared.as_deref().expect("made with the SBR state");
        let state = self.sbr.as_mut().expect("checked by the caller");
        let mono = self.core == 1;
        // The channel elements' places, and SBR's payloads read into
        // them. Only the elements within the configuration's channels
        // get SBR (the rest are dropped, as without it).
        let rate = 2 * tables::RATES.get(usize::from(self.rate_index)).copied().unwrap_or(0);
        let (mut place, mut slot) = (0usize, 0usize);
        let mut last: Option<usize> = None;
        for element in &block {
            match element {
                Element::Single { .. } | Element::Lfe { .. } | Element::Pair { .. } => {
                    let pair = matches!(element, Element::Pair { .. });
                    last = None;
                    if slot < self.core {
                        if state.elements.len() <= place {
                            state.elements.push(sbr::Sbr::new(rate, pair, mono));
                        } else if state.elements[place].pair() != pair {
                            state.elements[place] = sbr::Sbr::new(rate, pair, mono);
                        }
                        last = Some(place);
                        place += 1;
                    }
                    slot += if pair { 2 } else { 1 };
                }
                Element::Sbr { crc, data } => {
                    if let Some(at) = last.take() {
                        state.elements[at].read(shared, data, *crc);
                    }
                }
            }
        }
        if state.fresh && mono && !state.stereo && state.elements.first().is_some_and(|e| e.ps.started()) {
            // PS in the first block: two channels from the start.
            state.stereo = true;
            self.channels = 2;
        }
        state.fresh = false;
        let stride = self.channels;
        let first = out.len();
        out.resize(first + 2048 * stride, 0);
        let frame = &mut out[first..];
        let mut core = [alloc::vec![0.0f32; 1024], alloc::vec![0.0f32; 1024]];
        let mut doubled = [alloc::vec![0.0f32; 2048], alloc::vec![0.0f32; 2048]];
        let (mut slot, mut core_slot, mut place) = (0, 0, 0);
        for element in block {
            let pair = matches!(element, Element::Pair { .. });
            if matches!(element, Element::Sbr { .. }) {
                continue;
            }
            if core_slot >= self.core {
                break;
            }
            core_slot += if pair { 2 } else { 1 };
            let count = match element {
                Element::Single { mut channel, .. } | Element::Lfe { mut channel, .. } => {
                    tools::noise(bands, &mut channel, None, &mut self.noise);
                    self.finish(bands, &mut channel, core_slot - 1);
                    core[0].copy_from_slice(&self.samples[..]);
                    1
                }
                Element::Pair { mid_side, mut left, mut right, .. } => {
                    tools::noise(bands, &mut left, Some((&mut right, &mid_side)), &mut self.noise);
                    tools::mid_side(bands, &mid_side, &mut left, &mut right);
                    tools::intensity(bands, &mid_side, &left, &mut right);
                    self.finish(bands, &mut left, core_slot - 2);
                    core[0].copy_from_slice(&self.samples[..]);
                    self.finish(bands, &mut right, core_slot - 1);
                    core[1].copy_from_slice(&self.samples[..]);
                    2
                }
                Element::Sbr { .. } => continue,
            };
            let state = self.sbr.as_mut().expect("checked by the caller");
            let shared = self.shared.as_deref().expect("made with the SBR state");
            let stereo = count == 1 && state.stereo;
            let [d0, d1] = &mut doubled;
            state.elements[place].apply(shared, [&core[0], &core[1]], [d0, d1], stereo);
            let made = if stereo { 2 } else { count };
            for (c, samples) in doubled.iter().enumerate().take(made) {
                if slot + c < stride {
                    for (i, &v) in samples.iter().enumerate() {
                        frame[i * stride + slot + c] = to_i16(v);
                    }
                }
            }
            slot += made;
            place += 1;
        }
        Ok(())
    }

    /// TNS and the filterbank for one channel into `samples`, with the
    /// memory of its slot (false, and nothing made, past the
    /// configuration's channels).
    fn finish(&mut self, bands: &Bands, channel: &mut Channel, slot: usize) -> bool {
        let Some(memory) = self.memory.get_mut(slot) else { return false };
        tools::tns(bands, self.rate_index, channel);
        self.filterbank.frame(&channel.info, memory.shape, &channel.coefficients, &mut memory.overlap, &mut self.samples);
        memory.shape = channel.info.window_shape;
        true
    }
}

/// A sample to 16 bits: rounded to the nearest, clipped to the range
/// (NaN, which only a broken stream's overflow could make, as 0).
pub fn to_i16(v: f32) -> i16 {
    let r = if v >= 0.0 { v + 0.5 } else { v - 0.5 };
    r as i16
}
