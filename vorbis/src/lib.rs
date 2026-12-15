//! Vorbis (K238): Ogg Vorbis files (Vorbis I as Xiph.Org's
//! specification defines it, in an Ogg container, RFC 3533) decoded to
//! samples, for `play`.
//!
//! Vorbis is a transform codec: each packet is a block of 64 to 8192
//! samples a channel, coded as a spectral envelope (the "floor": `floor`)
//! times a fine structure (the "residue": `residue`), both read with
//! Huffman-coded codebooks (`codebook`) that the stream itself defines in
//! its setup header (`setup`). Channels may be coupled (stereo as
//! magnitude and angle); an inverse MDCT (`mdct`) turns each block's
//! spectrum into samples, and the blocks overlap by half under a window
//! (`decoder`). `ogg` reads the file around the packets and trims the
//! start and the end by the pages' granule positions.
//!
//! # Use
//!
//! As the player reads a file piece by piece:
//!
//! ```
//! # fn play(_: &[f32]) {}
//! # let file: &[u8] = &[];
//! let mut decoder = vorbis::Decoder::new();
//! let mut at = 0;
//! let mut samples = Vec::new();
//! loop {
//!     match decoder.next(&mut samples) {
//!         Ok(Some(_)) => {
//!             play(&samples);
//!             samples.clear();
//!         }
//!         Ok(None) if decoder.finished() || at == file.len() => break,
//!         Ok(None) => at += decoder.push(&file[at..]),
//!         Err(e) if decoder.finished() => panic!("{}", e.describe()),
//!         Err(_) => {} // a broken page or packet, skipped
//!     }
//! }
//! ```
//!
//! `Decoder::info` gives the channels (1 to 8, in the order of section
//! 4.3.9 of the specification) and the rate once the first header is
//! read; samples are interleaved floats (`next`) or 16-bit integers
//! (`next_i16`). `decode` does a whole file at once.
//!
//! # Where it comes from
//!
//! Written from the Vorbis I specification and RFC 3533; no code is
//! translated from libvorbis or any other decoder. Where the
//! specification leaves a choice open, or libvorbis's behaviour differs
//! from its letter on broken streams, this decoder does what libvorbis
//! 1.3 does - which values a short packet leaves as zero, which
//! codebooks and setups are refused, the window chosen by the real block
//! sizes - so that its output can be compared with libvorbis's sample
//! for sample (each module says where). The one table of numbers, floor
//! 1's dB-to-amplitude table (section 10.1), is the specification's; its
//! values were checked against the copy compiled into libvorbis 1.3.7.
//! The host tests compare the output with libvorbis's on files made by
//! libvorbisenc (`tools/vorbis-fixtures.py`).
//!
//! # Untrusted input
//!
//! The bytes are not trusted: no input can make the decoder panic,
//! overflow or allocate without bound. Every count and index read from
//! the stream is checked; codebooks are limited (`codebook`) so that
//! a setup header's tables stay within a few megabytes, a packet to
//! `ogg::MAX_PACKET`, and the samples held back before the first granule
//! position to `ogg::MAX_HELD`. A broken page or packet is an `Error`,
//! and decoding goes on after it; a broken header is final. `fuzz/`'s
//! target looks for the cases this misses.
//!
//! # Not here
//!
//! Chained files: decoding ends where the first stream ends. More than
//! 8 channels (Vorbis allows 255). Seeking. Floor 0 and residue type 0
//! are implemented from the specification, but no encoder in use writes
//! them, so the tests have no reference files for them.
//!
//! No standard library outside the tests: `maths` has its own sine,
//! cosine, arctangent, exponential and square root.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod bits;
mod codebook;
mod decoder;
mod floor;
mod maths;
mod mdct;
pub mod ogg;
mod residue;
pub mod setup;

#[cfg(test)]
mod tests;

pub use ogg::{decode, decode_i16, Decoder};
pub use setup::{Comments, Info};

/// Why a file, page or packet could not be decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Not an Ogg Vorbis file: no Ogg page, or no Vorbis identification
    /// header in it.
    NotVorbis,
    /// It ends before what it says is in it.
    Truncated,
    /// Something in it contradicts the format (or its CRC).
    Corrupt(&'static str),
    /// Valid, but not something this decoder does.
    Unsupported(&'static str),
}

impl Error {
    pub fn describe(&self) -> &'static str {
        match self {
            Error::NotVorbis => "not an Ogg Vorbis file",
            Error::Truncated => "it ends early",
            Error::Corrupt(why) => why,
            Error::Unsupported(what) => what,
        }
    }
}
