//! AAC-LC (K238, the last of its five formats), step 1: from untrusted
//! bytes to each channel's dequantized spectral coefficients.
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
//! **Step 2**, not built yet: the samples - mid/side and intensity
//! stereo, perceptual noise substitution, TNS, the inverse MDCT with its
//! sine and KBD windows, overlap-add - and `play` reading `.aac` and
//! `.m4a`. Until then nothing uses this crate but its tests.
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
pub mod huffman;
pub mod ics;
pub mod tables;

#[cfg(test)]
mod tests;

use alloc::vec::Vec;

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
