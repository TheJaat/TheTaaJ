//! Opus (K238): Opus audio packets (RFC 6716, with the corrections of
//! RFC 8251) and Ogg Opus files (RFC 7845) decoded to samples at
//! 48 kHz, for `play`.
//!
//! Opus is two codecs in one: SILK (`silk`), a linear-prediction speech
//! codec of 8, 12 or 16 kHz, and CELT (`celt`, `bands`, `mdct`), a
//! transform codec up to 20 kHz; a packet's table of contents
//! (`packet`) says which, or both at once ("hybrid": SILK below 8 kHz,
//! CELT above), and how many frames of 2.5 to 60 ms it holds. Both read
//! their symbols with one range decoder (`range`). `decoder` puts them
//! together, with the switches between them, stereo, and streams of
//! more than two channels; `ogg` reads the file around the packets.
//!
//! # Where it comes from
//!
//! The RFC's normative part is its reference code, and a decoder that
//! is to match the reference's output bit for bit where the format is
//! integer (SILK, all of CELT's parsing and bit allocation) has to
//! follow it closely: this crate is a translation into Rust of the
//! decoder of libopus 1.5.2 (the floating-point build), file by file as
//! each module's comment says, with its tables generated from libopus's
//! sources. libopus is under a 3-clause BSD licence, which applies to
//! the parts translated from it; its copyright notice is
//!
//! > Copyright 2001-2023 Xiph.Org, Skype Limited, Octasic,
//! > Jean-Marc Valin, Timothy B. Terriberry,
//! > CSIRO, Gregory Maxwell, Mark Borgerding,
//! > Erik de Castro Lopo, Mozilla, Amazon
//!
//! and the licence's full text (its conditions, disclaimer and patent
//! notes) is kept unchanged in `LICENSE-libopus` beside this crate (a
//! copy of libopus's COPYING file).
//!
//! The Ogg layer (`ogg`), `maths`, and the tests' harness are written
//! from RFC 7845, RFC 3533 and RFC 6716 here; the tests' opus_compare is
//! a port of libopus's src/opus_compare.c (RFC 6716 appendix A.2).
//!
//! # Untrusted input
//!
//! The bytes are not trusted: no input can make the decoder panic,
//! overflow (the fixed-point arithmetic that may wrap in C wraps
//! explicitly here) or allocate more than a packet's samples (120 ms a
//! channel) and an Ogg page; `fuzz/`'s target looks for it. A broken
//! packet is an `Error`.
//!
//! # Not here
//!
//! Packet loss concealment: a lost packet is silence, not libopus's
//! extrapolation (and the 2.5 ms libopus extrapolates when a stream
//! switches between CELT and SILK without a redundant frame is silence
//! faded into the new frame). SILK's in-band redundancy (LBRR, used
//! only to conceal a loss) is read and dropped. Output is 48 kHz only.
//! Ogg Opus channel mapping family 255 (and 2, 3: ambisonics) is
//! refused; families 0 and 1 (up to 8 channels) are read.
//!
//! No standard library outside the tests: `maths` has its own sqrt,
//! exp2, log2 and cosine.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod bands;
mod celt;
mod celt_tables;
pub mod decoder;
mod maths;
mod mdct;
pub mod ogg;
pub mod packet;
mod range;
mod silk;
mod silk_tables;

#[cfg(test)]
mod tests;

pub use decoder::{Decoder, Layout, MultiDecoder};

/// Why a packet or file could not be decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Not an Ogg Opus file: no Ogg page, or no OpusHead in it.
    NotOpus,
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
            Error::NotOpus => "not an Ogg Opus file",
            Error::Truncated => "it ends early",
            Error::Corrupt(why) => why,
            Error::Unsupported(what) => what,
        }
    }
}
