//! Pictures (K122): PNG and JPEG files decoded to pixels, for the image
//! viewer and icons (K121).
//!
//! - `inflate`: DEFLATE (RFC 1951) and its zlib wrapper (RFC 1950) -
//!   what PNG compresses with.
//! - `deflate`: the other way, for `png::encode` (paint-1): one block of
//!   fixed codes, greedy LZ77.
//! - `png`: every colour type and bit depth, the five filters, Adam7
//!   interlacing, transparency (`tRNS`); every chunk's CRC checked.
//!   `png::encode` writes one: RGB or RGBA, a filter chosen per row.
//! - `jpeg`: baseline and progressive, Huffman-coded, any sampling of
//!   one or three components, restart intervals; YCbCr to RGB.
//!
//! The bytes are not trusted: a picture comes from a file anyone may have
//! written. Every read is checked, every size bounded before anything is
//! allocated (`Limits`), and a file that is not what it says is an
//! `Error`, never a panic - which `fuzz/`'s targets look for.
//!
//! The result is always 8-bit RGBA (`Picture`): what a window's pixels
//! are made from.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::vec::Vec;

pub mod avi;
/// The C names (taaj/image.h, k235-web-1).
#[cfg(feature = "c")]
pub mod c;
pub mod deflate;
pub mod inflate;
pub mod jpeg;
pub mod png;

/// Why a picture could not be decoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    /// Not a file of this kind: its signature or header is wrong.
    NotThisFormat,
    /// It ends before what it says is in it.
    Truncated,
    /// Something in it contradicts the format.
    Corrupt(&'static str),
    /// A part of the format this decoder does not do (12-bit JPEG,
    /// arithmetic coding).
    Unsupported(&'static str),
    /// Bigger than `Limits` allow.
    TooBig,
}

impl Error {
    pub fn describe(&self) -> &'static str {
        match self {
            Error::NotThisFormat => "not a picture of that kind",
            Error::Truncated => "cut short",
            Error::Corrupt(why) | Error::Unsupported(why) => why,
            Error::TooBig => "too big",
        }
    }
}

/// How big a picture may be: its width and height, and its pixels in all
/// - checked before memory is taken for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limits {
    pub side: u32,
    pub pixels: u64,
}

impl Default for Limits {
    /// 16384 a side, 64 megapixels (256 MiB of RGBA): more than a screen
    /// shows, less than a program can hold.
    fn default() -> Self {
        Limits { side: 16384, pixels: 64 * 1024 * 1024 }
    }
}

impl Limits {
    fn check(&self, width: u32, height: u32) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("a picture of no pixels"));
        }
        if width > self.side || height > self.side || u64::from(width) * u64::from(height) > self.pixels {
            return Err(Error::TooBig);
        }
        Ok(())
    }
}

/// A decoded picture: `width` x `height` pixels, row by row from the top,
/// each [red, green, blue, alpha].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Picture {
    /// As big as fits in `width` x `height`, its proportions kept: made
    /// smaller by averaging the pixels each new one covers (a box filter:
    /// smooth, no aliasing), never made bigger. At least one pixel each
    /// way.
    pub fn fitted(&self, width: u32, height: u32) -> Picture {
        let (w, h) = (u64::from(self.width), u64::from(self.height));
        let scale_w = u64::from(width.max(1)) * h;
        let scale_h = u64::from(height.max(1)) * w;
        if w <= u64::from(width) && h <= u64::from(height) {
            return self.clone();
        }
        // The side that has to shrink more decides.
        let (new_w, new_h) = if scale_w <= scale_h { (u64::from(width.max(1)), (u64::from(width.max(1)) * h / w).max(1)) } else { ((u64::from(height.max(1)) * w / h).max(1), u64::from(height.max(1))) };
        let mut pixels = Vec::with_capacity((new_w * new_h) as usize);
        for y in 0..new_h {
            let (y0, y1) = (y * h / new_h, ((y + 1) * h / new_h).max(y * h / new_h + 1));
            for x in 0..new_w {
                let (x0, x1) = (x * w / new_w, ((x + 1) * w / new_w).max(x * w / new_w + 1));
                let mut sum = [0u64; 4];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let p = self.pixels[(sy * w + sx) as usize];
                        for c in 0..4 {
                            sum[c] += u64::from(p[c]);
                        }
                    }
                }
                let n = (y1 - y0) * (x1 - x0);
                pixels.push([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, (sum[3] / n) as u8]);
            }
        }
        Picture { width: new_w as u32, height: new_h as u32, pixels }
    }
}

/// Which kind a file is, by its first bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Png,
    Jpeg,
}

pub fn kind(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(&png::SIGNATURE) {
        Some(Kind::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(Kind::Jpeg)
    } else {
        None
    }
}

/// A PNG or a JPEG, whichever it is.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Picture, Error> {
    match kind(bytes) {
        Some(Kind::Png) => png::decode(bytes, limits),
        Some(Kind::Jpeg) => jpeg::decode(bytes, limits),
        None => Err(Error::NotThisFormat),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_known_by_its_first_bytes() {
        assert_eq!(kind(&png::SIGNATURE), Some(Kind::Png));
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(Kind::Jpeg));
        assert_eq!(kind(b"GIF89a"), None);
        assert_eq!(decode(b"GIF89a", Limits::default()), Err(Error::NotThisFormat));
        for error in [Error::NotThisFormat, Error::Truncated, Error::Corrupt("x"), Error::Unsupported("y"), Error::TooBig] {
            assert!(!error.describe().is_empty());
        }
    }

    #[test]
    fn a_picture_is_fitted_smaller_never_bigger() {
        // 4x2: white on the left half, black on the right.
        let w = [255, 255, 255, 255];
        let b = [0, 0, 0, 255];
        let picture = Picture { width: 4, height: 2, pixels: alloc::vec![w, w, b, b, w, w, b, b] };
        assert_eq!(picture.fitted(10, 10), picture, "it fits: as it is");
        let half = picture.fitted(2, 2);
        assert_eq!((half.width, half.height), (2, 1), "the width decides, proportions kept");
        assert_eq!(half.pixels, alloc::vec![w, b]);
        let one = picture.fitted(1, 1);
        assert_eq!(one.pixels, alloc::vec![[127, 127, 127, 255]], "the average");
        let tall = Picture { width: 1, height: 4, pixels: alloc::vec![w; 4] };
        assert_eq!(tall.fitted(4, 2).height, 2, "the height decides");
        assert_eq!(tall.fitted(0, 0).height, 1);
    }

    #[test]
    fn limits_are_checked_before_anything_is_taken() {
        let limits = Limits { side: 100, pixels: 1000 };
        assert_eq!(limits.check(100, 10), Ok(()));
        assert_eq!(limits.check(101, 1), Err(Error::TooBig));
        assert_eq!(limits.check(50, 50), Err(Error::TooBig));
        assert_eq!(limits.check(0, 5), Err(Error::Corrupt("a picture of no pixels")));
    }

    /// The icons programs draw (K122, `user/icons`, made by
    /// `tools/make-icons.py`): PNGs this crate decodes, 16x16, clear
    /// where they are drawn so.
    #[test]
    fn the_icons_decode() {
        let limits = Limits { side: 64, pixels: 64 * 64 };
        for (name, bytes) in [("folder", &include_bytes!("../../user/icons/folder.png")[..]), ("file", include_bytes!("../../user/icons/file.png")), ("picture", include_bytes!("../../user/icons/picture.png"))] {
            assert_eq!(kind(bytes), Some(Kind::Png), "{name}");
            let icon = decode(bytes, limits).unwrap_or_else(|e| panic!("{name}: {}", e.describe()));
            assert_eq!((icon.width, icon.height), (16, 16), "{name}");
            assert_eq!(icon.pixels[0][3], 0, "{name}: its corner clear");
            assert!(icon.pixels.iter().filter(|p| p[3] == 255).count() > 100, "{name}: mostly drawn");
        }
    }
}
