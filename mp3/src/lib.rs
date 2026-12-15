//! MP3 (K238): MPEG-1, MPEG-2 and MPEG-2.5 Audio Layer III decoded to
//! samples, for `play`.
//!
//! An MP3 file is a run of frames, each a 4-byte header and 1152 (MPEG-1)
//! or 576 (MPEG-2 and 2.5, the "low sampling frequencies") samples per
//! channel of transform-coded audio. `header` reads the headers (and the
//! Xing/LAME tag an encoder puts in place of the first frame, which says
//! how many samples of padding to cut for gapless playback); `stream`
//! finds the frames among the tags and junk of a real file, given in
//! pieces of any size, and keeps the "bit reservoir" (a frame's data may
//! start in the frames before it); `layer3` turns a frame's data into
//! the 32 subbands' samples - Huffman decoding, requantization, stereo,
//! the inverse MDCT - and `synth` the subbands into PCM.
//!
//! # Where it comes from
//!
//! Written here from the algorithm as ISO/IEC 11172-3 (MPEG-1 audio,
//! clause 2.4 and annexes A and B) and ISO/IEC 13818-3 (its extension to
//! 16, 22.05 and 24 kHz) describe it, with the de-facto MPEG-2.5
//! extension (8, 11.025, 12 kHz) as decoders have long read it. The
//! tables (`tables`: Huffman codes, scalefactor bands, the synthesis
//! window) are the standards' annex B tables, transcribed; the Huffman
//! tables are checked to be complete prefix codes when the crate is
//! compiled. No code was taken from another decoder; in particular none
//! from libmpg123 or LAME (LGPL), which serve only as the reference the
//! host tests compare against (`tools/mp3-fixtures.py`, through Python's
//! ctypes, makes the test files with LAME and decodes them with
//! libmpg123). The Xing/Info tag and the LAME tag's delay and padding
//! fields are read as their public descriptions lay them out.
//!
//! Where the standards leave room (or MPEG-2.5 has none), the decoder
//! does what the reference does, as the tests found: a short block's
//! first Huffman region is its first three short bands in each window
//! (36 lines, 72 at 8 kHz); an MPEG-2 intensity position is illegal at
//! 2^slen - 1 only in a partition of more than 0 bits; LAME puts its
//! Info tag where it would be without a CRC even in a frame that has
//! one; the tag's frame count does not count the tag's frame, and
//! trimming removes the encoder's delay plus the decoder's 529 samples
//! at the start and leaves exactly the samples the encoder was given.
//!
//! # Untrusted input
//!
//! The bytes are not trusted: every length, index and table lookup that
//! comes from the stream is checked, no input can make the decoder panic
//! or allocate more than its fixed buffers (16 KiB of input, a frame of
//! samples, 1 KiB of reservoir) and what the caller asks for; `fuzz/`'s
//! target looks for it. A frame whose data contradicts itself is decoded
//! as silence (in whole or per granule) and reported damaged; finding
//! frames starts again after junk.
//!
//! # Not here
//!
//! Layers I and II (refused: `Error::Unsupported`) and free-format
//! streams (bit-rate index 0, refused). Ancillary data is ignored, and
//! so is the emphasis flag (no de-emphasis filter; no encoder uses it).
//! (CRC-protected frames are checked; a mismatch makes the frame
//! silence.) Seeking is the caller's: push bytes from anywhere, the
//! decoder finds the next frame, and the frames whose reservoir lies
//! before that point are silence.
//!
//! Tested against the reference only as far as an encoder or a changed
//! bit reaches: mixed blocks at MPEG-1 rates only (no encoder writes
//! them; MPEG-2's mixed blocks and MPEG-2.5's 8 kHz ones, where the long
//! part is 72 lines but the long transforms 36, follow the standard and
//! are untested), dual-channel mode not at all (decoded as stereo).
//!
//! No standard library outside the tests: `maths` has its own sine,
//! cosine and cube root for the tables made when a decoder is created.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod bits;
pub mod header;
mod layer3;
mod maths;
pub mod stream;
mod synth;
mod tables;

#[cfg(test)]
mod tests;

pub use header::Gapless;
pub use stream::{decode, decode_with, to_i16, Decoder, Frame, Info, DECODER_DELAY};

/// Why a file could not be decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// No MPEG audio frames found in it.
    NotMp3,
    /// MPEG audio, but not something this decoder does.
    Unsupported(&'static str),
}

impl Error {
    pub fn describe(&self) -> &'static str {
        match self {
            Error::NotMp3 => "not an MP3 file",
            Error::Unsupported(what) => what,
        }
    }
}
