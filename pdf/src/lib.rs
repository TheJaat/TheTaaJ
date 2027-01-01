//! PDF files (pdf-1, K297): read, drawn into pixels, and their text
//! taken out - for `pdfrender`, the renderer that runs with no grants,
//! and `pdfview`, the window that starts it.
//!
//! - `object`: the syntax - numbers, strings, names, arrays,
//!   dictionaries, streams, references - read from untrusted bytes.
//! - `document`: the cross-reference tables and streams, object streams,
//!   a table rebuilt by scanning when the file's is missing or wrong, the
//!   page tree.
//! - `filter`: the stream filters (Flate with predictors, LZW, ASCIIHex,
//!   ASCII85, RunLength; DCT through `image::jpeg`).
//! - `content`: the content streams run - paths, colours, pictures,
//!   forms, text - onto a `raster::Canvas`, or into text.
//! - `raster`: anti-aliased filling of paths (non-zero and even-odd),
//!   strokes made into fills, pictures drawn through a matrix.
//! - `font`, `cff`, `names`: the fonts - embedded TrueType and CFF, Type 3,
//!   stand-ins chosen by the font's flags - and the encodings.
//! - `protocol`: what pdfview and pdfrender say to each other, every
//!   answer checked by the side that reads it.
//! - `view`: pdfview's logic - zoom, fit, scroll, pages, search, its
//!   cache - with no window in it.
//!
//! The bytes are not trusted. Every size is bounded (`Limits`), every
//! read checked, every loop counted against a work budget; a file that
//! is not what it says is an `Error` or is drawn as far as it can be,
//! never a panic (`fuzz/src/bin/pdf.rs` looks for one). The renderer is
//! also a process with no grants: this crate is the first wall, not the
//! only one.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod cff;
pub mod content;
pub mod document;
pub mod filter;
pub mod font;
pub mod math;
pub mod names;
pub mod object;
pub mod protocol;
pub mod raster;
pub mod view;

pub use document::Document;

use core::cell::Cell;

/// Why a file, or a page of it, could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a PDF, or broken past what a rebuilt table mends.
    Broken(&'static str),
    /// A limit passed (`Limits`): the name of the limit.
    TooBig(&'static str),
    /// The work budget spent: a page that would take too long.
    TooMuchWork,
    /// Encrypted (the standard security handler is not read yet).
    Encrypted,
    /// No such page.
    NoPage,
}

impl Error {
    pub fn describe(&self) -> &'static str {
        match self {
            Error::Broken(why) => why,
            Error::TooBig(what) => what,
            Error::TooMuchWork => "too much work",
            Error::Encrypted => "it is encrypted",
            Error::NoPage => "no such page",
        }
    }
}

pub type Result<T> = core::result::Result<T, Error>;

/// Every bound on what a file may make the renderer do.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most objects the cross-reference may name.
    pub objects: usize,
    /// The most bytes one stream may decode to.
    pub stream: usize,
    /// The most bytes decoded in one call (an open, a page drawn).
    pub decoded: u64,
    /// The most operators, and kilobytes decoded, one call may take.
    pub work: u64,
    /// How deep arrays and dictionaries nest.
    pub depth: u32,
    /// How deep forms and Type 3 glyphs nest.
    pub forms: u32,
    /// The most pages.
    pub pages: usize,
    /// The widest or tallest picture, and the most pixels one may have.
    pub picture_side: u32,
    pub picture_pixels: u64,
    /// The most points one glyph's outline may have.
    pub glyph_points: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            objects: 1_000_000,
            stream: 64 << 20,
            decoded: 256 << 20,
            work: 10_000_000,
            depth: 64,
            forms: 12,
            pages: 100_000,
            picture_side: 16384,
            picture_pixels: 32 << 20,
            glyph_points: 20_000,
        }
    }
}

/// The work a call may still do: operators and decoded kilobytes, and
/// decoded bytes. Spent as it goes; `Error::TooMuchWork` when empty.
#[derive(Debug)]
pub struct Budget {
    work: Cell<u64>,
    decoded: Cell<u64>,
}

impl Budget {
    pub fn new(limits: &Limits) -> Budget {
        Budget { work: Cell::new(limits.work), decoded: Cell::new(limits.decoded) }
    }

    /// `n` units of work spent.
    pub fn spend(&self, n: u64) -> Result<()> {
        let left = self.work.get();
        if left < n {
            self.work.set(0);
            return Err(Error::TooMuchWork);
        }
        self.work.set(left - n);
        Ok(())
    }

    /// `n` bytes decoded: counted as bytes, and as work (a unit a KiB).
    pub fn decoded(&self, n: usize) -> Result<()> {
        let n = n as u64;
        let left = self.decoded.get();
        if left < n {
            self.decoded.set(0);
            return Err(Error::TooBig("all that is decoded at once"));
        }
        self.decoded.set(left - n);
        self.spend(n / 1024)
    }

    /// The work left in this call.
    pub fn left(&self) -> u64 {
        self.work.get()
    }

    /// The bytes that may still be decoded in this call.
    pub fn decoded_left(&self) -> u64 {
        self.decoded.get()
    }

    pub fn refill(&self, limits: &Limits) {
        self.work.set(limits.work);
        self.decoded.set(limits.decoded);
    }
}
