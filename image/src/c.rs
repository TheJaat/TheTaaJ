//! The C names (the `c` feature, k235-web-1): libc links this crate in,
//! so a C program decodes PNG and JPEG with `#include <taaj/image.h>`
//! (libc/include/taaj/image.h says what each call does). NetSurf's
//! image/png and image/jpeg content handlers are the first to use it.
//!
//! The bytes are not trusted - a web page's pictures are anyone's - so
//! every size is bounded before memory is taken for it: at most
//! `SIDE_MAX` pixels a side and `PIXELS_MAX` pixels in all, whatever a
//! caller asks for (a limit of 0, or one above these, is these), and a
//! file that is not what it says is NULL with the reason, never a crash.

use alloc::boxed::Box;
use core::ffi::{c_char, c_int};
use core::slice;

use crate::{decode, kind, Error, Kind, Limits, Picture};

/// The most pixels a side (TAAJ_IMAGE_SIDE_MAX): wider than any screen.
pub const SIDE_MAX: u32 = 8192;
/// The most pixels in all (TAAJ_IMAGE_PIXELS_MAX): 16 megapixels, 64 MiB
/// of RGBA - a 4096 x 4096 picture, or a 8192 x 2048 one.
pub const PIXELS_MAX: u64 = 16 << 20;

/// What taaj_image_kind answers.
pub const KIND_NONE: c_int = 0;
pub const KIND_PNG: c_int = 1;
pub const KIND_JPEG: c_int = 2;

/// A decoded picture (`struct taaj_image`).
pub struct TaajImage {
    picture: Picture,
}

/// The limits a decode is held to: the caller's, but never above the
/// most this file allows; 0 for the most.
pub fn limits(side_max: u32, pixels_max: u64) -> Limits {
    let side = if side_max == 0 || side_max > SIDE_MAX { SIDE_MAX } else { side_max };
    let pixels = if pixels_max == 0 || pixels_max > PIXELS_MAX { PIXELS_MAX } else { pixels_max };
    Limits { side, pixels }
}

/// Why, for C: each ends in a zero byte.
fn why(error: Error) -> &'static [u8] {
    match error {
        Error::NotThisFormat => b"not a PNG or a JPEG\0",
        Error::Truncated => b"cut short\0",
        Error::Corrupt(_) => b"broken: not what its format says\0",
        Error::Unsupported(_) => b"a kind of PNG or JPEG this decoder does not read\0",
        Error::TooBig => b"larger than the limit\0",
    }
}

/// `length` bytes at `data`, or none.
///
/// # Safety
/// Unless `length` is 0 or `data` is NULL, `data` must point to `length`
/// readable bytes.
unsafe fn input<'a>(data: *const u8, length: usize) -> &'a [u8] {
    if length == 0 || data.is_null() {
        &[]
    } else {
        // SAFETY: the caller's promise.
        unsafe { slice::from_raw_parts(data, length) }
    }
}

/// taaj_image_kind: the header's.
///
/// # Safety
/// `bytes` must point to `length` readable bytes unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_kind(bytes: *const u8, length: usize) -> c_int {
    // SAFETY: the caller's promise.
    match kind(unsafe { input(bytes, length) }) {
        Some(Kind::Png) => KIND_PNG,
        Some(Kind::Jpeg) => KIND_JPEG,
        None => KIND_NONE,
    }
}

/// taaj_image_decode: the header's.
///
/// # Safety
/// `bytes` must point to `length` readable bytes unless `length` is 0;
/// `reason` must be NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_decode(bytes: *const u8, length: usize, side_max: u32, pixels_max: u64, reason: *mut *const c_char) -> *mut TaajImage {
    let limits = limits(side_max, pixels_max);
    // SAFETY: the caller's promise.
    let result = decode(unsafe { input(bytes, length) }, limits).and_then(|picture| {
        // What the decoders promise, checked again here: a C program
        // reads width x height x 4 bytes from the pointer it is given.
        let size_ok = picture.width >= 1 && picture.height >= 1 && picture.width <= limits.side && picture.height <= limits.side;
        let count = u64::from(picture.width) * u64::from(picture.height);
        if size_ok && count <= limits.pixels && picture.pixels.len() as u64 == count {
            Ok(picture)
        } else {
            Err(Error::TooBig)
        }
    });
    match result {
        Ok(picture) => {
            if !reason.is_null() {
                // SAFETY: writable, as the caller says.
                unsafe { *reason = core::ptr::null() };
            }
            Box::into_raw(Box::new(TaajImage { picture }))
        }
        Err(error) => {
            if !reason.is_null() {
                // SAFETY: writable, as the caller says.
                unsafe { *reason = why(error).as_ptr().cast() };
            }
            core::ptr::null_mut()
        }
    }
}

/// taaj_image_width: the header's.
///
/// # Safety
/// `image` must be NULL or a live image.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_width(image: *const TaajImage) -> u32 {
    // SAFETY: NULL or a live image.
    unsafe { image.as_ref() }.map_or(0, |image| image.picture.width)
}

/// taaj_image_height: the header's.
///
/// # Safety
/// `image` must be NULL or a live image.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_height(image: *const TaajImage) -> u32 {
    // SAFETY: NULL or a live image.
    unsafe { image.as_ref() }.map_or(0, |image| image.picture.height)
}

/// taaj_image_pixels: the header's.
///
/// # Safety
/// `image` must be NULL or a live image.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_pixels(image: *const TaajImage) -> *const u8 {
    // SAFETY: NULL or a live image.
    unsafe { image.as_ref() }.map_or(core::ptr::null(), |image| image.picture.pixels.as_ptr().cast())
}

/// taaj_image_opaque: the header's.
///
/// # Safety
/// `image` must be NULL or a live image.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_opaque(image: *const TaajImage) -> c_int {
    // SAFETY: NULL or a live image.
    unsafe { image.as_ref() }.map_or(0, |image| c_int::from(image.picture.pixels.iter().all(|p| p[3] == 255)))
}

/// taaj_image_free: the header's.
///
/// # Safety
/// `image` must be NULL or a live image, not used again.
#[no_mangle]
pub unsafe extern "C" fn taaj_image_free(image: *mut TaajImage) {
    if !image.is_null() {
        // SAFETY: from Box::into_raw, given back once.
        drop(unsafe { Box::from_raw(image) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use core::ffi::CStr;

    fn decoded(bytes: &[u8], side: u32, pixels: u64) -> Result<(u32, u32, Vec<u8>, bool), &'static str> {
        let mut reason: *const c_char = core::ptr::null();
        unsafe {
            let image = taaj_image_decode(bytes.as_ptr(), bytes.len(), side, pixels, &mut reason);
            if image.is_null() {
                assert!(!reason.is_null());
                return Err(CStr::from_ptr(reason).to_str().unwrap());
            }
            assert!(reason.is_null());
            let (w, h) = (taaj_image_width(image), taaj_image_height(image));
            let pixels = slice::from_raw_parts(taaj_image_pixels(image), (w * h * 4) as usize).to_vec();
            let opaque = taaj_image_opaque(image) == 1;
            taaj_image_free(image);
            Ok((w, h, pixels, opaque))
        }
    }

    /// Good files, decoded through the C calls to exactly what the
    /// crate's own decoders give: the PNG's expected pixels, and the
    /// JPEG's as jpeg::decode makes them.
    #[test]
    fn good_pictures_through_the_c_calls() {
        let png = include_bytes!("../testdata/rgba8.png");
        let expected = include_bytes!("../testdata/rgba8.rgba");
        assert_eq!(unsafe { taaj_image_kind(png.as_ptr(), png.len()) }, KIND_PNG);
        let (w, h, pixels, opaque) = decoded(png, 0, 0).unwrap();
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        assert_eq!(&pixels[..], &expected[..]);
        assert_eq!(opaque, expected.chunks(4).all(|p| p[3] == 255));
        let jpeg = include_bytes!("../testdata/base420.jpg");
        // The crate's own decoding (jpeg.rs matches it to libjpeg's).
        let expected = crate::jpeg::decode(jpeg, Limits::default()).unwrap();
        assert_eq!(unsafe { taaj_image_kind(jpeg.as_ptr(), jpeg.len()) }, KIND_JPEG);
        let (w, h, pixels, opaque) = decoded(jpeg, 0, 0).unwrap();
        assert_eq!((w, h), (37, 29));
        let want: Vec<u8> = expected.pixels.iter().flatten().copied().collect();
        assert_eq!(pixels, want);
        assert!(opaque, "a JPEG has no transparency");
        let progressive = include_bytes!("../testdata/prog444.jpg");
        assert!(decoded(progressive, 0, 0).is_ok());
        let trns = include_bytes!("../testdata/palette4-trns.png");
        assert!(!decoded(trns, 0, 0).unwrap().3, "transparent pixels: not opaque");
    }

    /// Broken files: NULL with a reason, never a panic - each test file
    /// cut at every length, and every byte of the header changed.
    #[test]
    fn broken_pictures_are_refused() {
        assert_eq!(decoded(b"", 0, 0), Err("not a PNG or a JPEG"));
        assert_eq!(decoded(b"GIF89a....", 0, 0), Err("not a PNG or a JPEG"));
        assert_eq!(unsafe { taaj_image_kind(core::ptr::null(), 0) }, KIND_NONE);
        unsafe {
            let mut reason: *const c_char = core::ptr::null();
            assert!(taaj_image_decode(core::ptr::null(), 0, 0, 0, &mut reason).is_null());
            assert!(!reason.is_null());
            assert!(taaj_image_decode(core::ptr::null(), 0, 0, 0, core::ptr::null_mut()).is_null(), "no reason asked for");
            assert_eq!(taaj_image_width(core::ptr::null()), 0);
            assert_eq!(taaj_image_height(core::ptr::null()), 0);
            assert!(taaj_image_pixels(core::ptr::null()).is_null());
            assert_eq!(taaj_image_opaque(core::ptr::null()), 0);
            taaj_image_free(core::ptr::null_mut());
        }
        let files: [&[u8]; 3] = [include_bytes!("../testdata/rgb8.png"), include_bytes!("../testdata/base444.jpg"), include_bytes!("../testdata/prog420.jpg")];
        for file in files {
            for cut in 0..file.len() {
                assert!(decoded(&file[..cut], 0, 0).is_err(), "cut at {cut} of {}", file.len());
            }
            for at in 0..file.len().min(200) {
                for flip in [0x01u8, 0x80, 0xFF] {
                    let mut changed = file.to_vec();
                    changed[at] ^= flip;
                    // Decoded or refused; never a panic, never pixels that
                    // do not match the size said.
                    if let Ok((w, h, pixels, _)) = decoded(&changed, 0, 0) {
                        assert_eq!(pixels.len(), (w * h * 4) as usize);
                    }
                }
            }
        }
    }

    /// The bounds: the caller's, held to; never above the most.
    #[test]
    fn sizes_are_bounded() {
        let jpeg = include_bytes!("../testdata/base444.jpg"); // 37 x 29
        assert!(decoded(jpeg, 37, 37 * 29).is_ok(), "exactly the limit");
        assert_eq!(decoded(jpeg, 36, 0), Err("larger than the limit"), "a side too long");
        assert_eq!(decoded(jpeg, 0, 37 * 29 - 1), Err("larger than the limit"), "a pixel too many");
        assert_eq!(limits(0, 0), Limits { side: SIDE_MAX, pixels: PIXELS_MAX });
        assert_eq!(limits(u32::MAX, u64::MAX), Limits { side: SIDE_MAX, pixels: PIXELS_MAX }, "never above the most");
        assert_eq!(limits(SIDE_MAX + 1, PIXELS_MAX + 1), Limits { side: SIDE_MAX, pixels: PIXELS_MAX });
        assert_eq!(limits(100, 5000), Limits { side: 100, pixels: 5000 });
        assert_eq!(limits(SIDE_MAX, PIXELS_MAX), Limits { side: SIDE_MAX, pixels: PIXELS_MAX });
        // The decoders' own check (Limits::check), at its edges: the shim's
        // check after decoding must not be the only one.
        let edge = Limits { side: 2000, pixels: 1000 };
        assert_eq!(edge.check(1000, 1), Ok(()));
        assert_eq!(edge.check(1001, 1), Err(Error::TooBig), "one pixel past");
        assert_eq!(edge.check(2001, 0), Err(Error::Corrupt("a picture of no pixels")));
        assert_eq!(Limits { side: 10, pixels: 1000 }.check(11, 1), Err(Error::TooBig), "one past a side");
        // A PNG whose header says 8193 x 1, and one 4097 x 4097 (more
        // pixels than the most): refused before anything is decoded.
        for (w, h) in [(SIDE_MAX + 1, 1), (4097, 4097), (u32::MAX, u32::MAX)] {
            let png = header_only_png(w, h);
            assert_eq!(decoded(&png, u32::MAX, u64::MAX), Err("larger than the limit"), "{w} x {h}");
        }
        // And one just inside the most is not refused for its size (it
        // is refused only because it has no pixel data).
        assert_ne!(decoded(&header_only_png(SIDE_MAX, 2), 0, 0), Err("larger than the limit"));
    }

    /// A PNG of just its signature, IHDR (8-bit RGBA) and IEND.
    fn header_only_png(width: u32, height: u32) -> Vec<u8> {
        let mut png = crate::png::SIGNATURE.to_vec();
        let mut chunk = |kind: &[u8; 4], data: &[u8]| {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut body = kind.to_vec();
            body.extend_from_slice(data);
            png.extend_from_slice(&body);
            png.extend_from_slice(&crate::png::crc32(&body).to_be_bytes());
        };
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(b"IHDR", &ihdr);
        chunk(b"IEND", &[]);
        png
    }
}
