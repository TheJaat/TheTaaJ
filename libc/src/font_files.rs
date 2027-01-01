//! taaj/font.h (k235-fonts-1): text for C programs. The calls that need
//! nothing of the machine are the ttf crate's C names (ttf/src/c.rs,
//! host-tested there, linked in by lib.rs); this one is libc's, because
//! it reads files:
//!
//! - `taaj_fonts_load`: every `*.ttf` file in a directory (the system's
//!   is /fonts, TAAJ_FONT_DIR, where tools/put-fonts.sh puts them)
//!   offered to the fonts - only its table directory and character map
//!   read now, with pread; the whole file read, through the same open
//!   and read a C program has, the first time it is wanted (a bold or
//!   italic face when text in its style is drawn, another font when it
//!   is the only one with a character), as `gui::glyphs` reads them;
//! - `taaj_fonts_load_family` (k235-fonts-2): the same, each file a face
//!   of a family (TAAJ_FONT_SANS for /fonts/sans, TAAJ_FONT_SERIF for
//!   /fonts/serif), all read the first time the family is drawn.

use core::ffi::{c_char, c_void, CStr};

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use ttf::c::{style_of_name, TaajFonts, FAMILY_MASK, FILE_MAX};
use ttf::CharMap;

use crate::descriptors::{__taaj_open, close, pread, read};
use crate::status::{closedir, opendir, readdir, DT_REG};

/// The largest character map read: Noto Sans CJK's is 70 KiB; a font
/// with every Unicode character mapped one by one would be 1.3 MiB.
const MAP_MAX: usize = 4 << 20;

/// `length` bytes of `fd` from `offset`, all of them, or None.
fn bytes_at(fd: i32, offset: usize, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    let mut got = 0;
    while got < length {
        // SAFETY: `bytes` is writable from `got` for `length - got` bytes.
        let n = unsafe { pread(fd, bytes[got..].as_mut_ptr().cast::<c_void>(), length - got, (offset + got) as i64) };
        if n <= 0 {
            return None;
        }
        got += n as usize;
    }
    Some(bytes)
}

/// A string ending in a zero byte: `text`'s bytes, then the zero.
fn terminated(text: &str) -> Vec<u8> {
    let mut path = Vec::with_capacity(text.len() + 1);
    path.extend_from_slice(text.as_bytes());
    path.push(0);
    path
}

/// The character map of the font file at `path`, from its table
/// directory and `cmap` table only.
fn map_of(path: &str) -> Option<CharMap> {
    let c_path = terminated(path);
    // SAFETY: ends in a zero byte.
    let fd = unsafe { __taaj_open(c_path.as_ptr().cast(), 0) };
    if fd < 0 {
        return None;
    }
    let map = (|| {
        let first = bytes_at(fd, 0, 12)?;
        let directory = bytes_at(fd, 0, ttf::directory_size(&first)?)?;
        let (at, length) = ttf::table_in(&directory, b"cmap")?;
        if length > MAP_MAX {
            return None;
        }
        CharMap::new(bytes_at(fd, at, length)?)
    })();
    close(fd);
    map
}

/// The whole of the file at `path`, if it is no longer than FILE_MAX:
/// how the fonts read one they want.
fn whole(path: &str) -> Option<Vec<u8>> {
    let c_path = terminated(path);
    // SAFETY: ends in a zero byte.
    let fd = unsafe { __taaj_open(c_path.as_ptr().cast(), 0) };
    if fd < 0 {
        return None;
    }
    let mut bytes = Vec::new();
    let mut piece = vec![0u8; 64 << 10];
    let result = loop {
        // SAFETY: `piece` is writable for its length.
        let n = unsafe { read(fd, piece.as_mut_ptr().cast::<c_void>(), piece.len()) };
        if n < 0 {
            break None;
        }
        if n == 0 {
            break Some(bytes);
        }
        bytes.extend_from_slice(&piece[..n as usize]);
        if bytes.len() > FILE_MAX {
            break None;
        }
    };
    close(fd);
    result
}

/// taaj_fonts_load: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts; `directory` NULL or a string
/// ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_load(fonts: *mut TaajFonts, directory: *const c_char) -> usize {
    // SAFETY: the caller's promises.
    unsafe { taaj_fonts_load_family(fonts, 0, directory) }
}

/// taaj_fonts_load_family: the header's (k235-fonts-2).
///
/// # Safety
/// `fonts` must be NULL or live fonts; `directory` NULL or a string
/// ending in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_load_family(fonts: *mut TaajFonts, family: u32, directory: *const c_char) -> usize {
    // SAFETY: NULL or live fonts, as the caller says.
    let Some(fonts) = (unsafe { fonts.as_mut() }) else { return 0 };
    if directory.is_null() {
        return 0;
    }
    // SAFETY: a string ending in a zero byte, as the caller says.
    let Ok(prefix) = unsafe { CStr::from_ptr(directory) }.to_str() else { return 0 };
    // SAFETY: as above.
    let dir = unsafe { opendir(directory) };
    if dir.is_null() {
        return 0;
    }
    let mut names: Vec<String> = Vec::new();
    loop {
        // SAFETY: an open directory.
        let entry = unsafe { readdir(dir) };
        // SAFETY: NULL at the end, else readdir's entry, live until the
        // next call.
        let Some(entry) = (unsafe { entry.as_ref() }) else { break };
        let name: Vec<u8> = entry.d_name.iter().take_while(|&&b| b != 0).map(|&b| b as u8).collect();
        if entry.d_type == DT_REG {
            if let Ok(name) = String::from_utf8(name) {
                if style_of_name(&name).is_some() {
                    names.push(name);
                }
            }
        }
    }
    // SAFETY: opened above, closed once.
    unsafe { closedir(dir) };
    // In byte order, whatever order the directory gave: the order they
    // are tried in.
    names.sort();
    let mut offered = 0;
    for name in names {
        let path = if prefix.ends_with('/') { alloc::format!("{prefix}{name}") } else { alloc::format!("{prefix}/{name}") };
        let Some(style) = style_of_name(&name) else { continue };
        if let Some(map) = map_of(&path) {
            if fonts.offer(path, style | (family & FAMILY_MASK), map) {
                offered += 1;
            }
        }
    }
    if offered > 0 {
        fonts.set_reader(Box::new(|path| whole(path)));
    }
    offered
}

// The numbers include/taaj/font.h says, checked at every build against
// the crate's: a header that drifted would have C ask for a style or a
// bound that is not there.
const _: () = {
    assert!(ttf::c::BOLD == 1 && ttf::c::ITALIC == 2); // TAAJ_FONT_BOLD, _ITALIC
    assert!(ttf::c::SANS == 1 << 8 && ttf::c::SERIF == 2 << 8 && ttf::c::FAMILY_SHIFT == 8); // TAAJ_FONT_SANS, _SERIF, TAAJ_FONT_FAMILY
    assert!(ttf::SIZE_MAX == 256); // TAAJ_FONT_SIZE_MAX
    assert!(ttf::c::CACHE_MIN == 64 << 10); // TAAJ_FONT_CACHE_MIN
    assert!(ttf::c::CACHE_MAX == 64 << 20); // TAAJ_FONT_CACHE_MAX
    assert!(ttf::c::CACHE_DEFAULT == 2 << 20); // TAAJ_FONT_CACHE_DEFAULT
    assert!(ttf::c::FILE_MAX == 32 << 20); // TAAJ_FONT_FILE_MAX
    assert!(ttf::c::FONTS_MAX == 64); // TAAJ_FONT_FONTS_MAX
    // struct taaj_glyph: five 32-bit fields and a pointer - 32 bytes on
    // the 64-bit CPUs (the pointer at 24, after 4 of padding), 24 on
    // i686 (ILP32, the pointer at 20).
    #[cfg(target_pointer_width = "64")]
    assert!(core::mem::size_of::<ttf::c::TaajGlyph>() == 32 && core::mem::offset_of!(ttf::c::TaajGlyph, coverage) == 24);
    #[cfg(target_pointer_width = "32")]
    assert!(core::mem::size_of::<ttf::c::TaajGlyph>() == 24 && core::mem::offset_of!(ttf::c::TaajGlyph, coverage) == 20);
};
