//! The C names (the `c` feature, k235-fonts-1): libc links this crate
//! in, so a C program draws text with TheTaaJ's TrueType rasteriser
//! through `#include <taaj/font.h>` (libc/include/taaj/font.h says what
//! each call does). NetSurf's font back end (ports/netsurf/taaj-font.c)
//! is the first to use it.
//!
//! - The fonts: the two built in (`embedded`: DejaVu Sans Mono, then
//!   DejaVu Sans), then what a program adds - whole (`taaj_fonts_add`),
//!   or offered by name with only its character map read
//!   (`TaajFonts::offer`; libc's `taaj_fonts_load` offers /fonts' files)
//!   and loaded the first time it is wanted: a bold or italic face when
//!   text in its style is first drawn, any other the first time it is
//!   the only one with a character (Chinese, Japanese, Korean, the
//!   Indian scripts, Thai) - the way `gui::glyphs` does it.
//! - Families (k235-fonts-2): a face may be of a family (TAAJ_FONT_SANS,
//!   TAAJ_FONT_SERIF, in the style's word), drawn only when that family
//!   is asked for, before family 0's - the built-in monospace faces and
//!   the fonts to fall back on, which draw what a family has not. A
//!   family's faces are all read the first time it is drawn in a style
//!   they fit.
//! - A style the fonts have not a face for is made from the nearest one:
//!   bold drawn again a pixel or more to the right (and as much wider),
//!   italic each row moved right by a fifth of its height above the
//!   baseline - as `gui::glyphs` makes them for the terminal.
//! - A character no font has is a box; a character that takes no room
//!   (a control, a zero-width space, a direction mark) is nothing. No
//!   input is a crash: the text is not trusted to be UTF-8 (a broken
//!   byte is U+FFFD, alone), a font file not trusted to be a font.
//! - Measuring and drawing go through the same glyphs, kept by
//!   character, size and style in a cache of at most a given number of
//!   bytes (the least recently used go first): a string is exactly as
//!   wide as the pen moves drawing it, so a line broken by
//!   `taaj_font_split` and a caret put by `taaj_font_position` agree
//!   with what is drawn.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::slice;

use crate::{embedded, rasterise_with, CharMap, Font, Glyph, Render, SIZE_MAX};

/// The styles (TAAJ_FONT_BOLD, TAAJ_FONT_ITALIC), or'ed together.
pub const BOLD: u32 = 1;
pub const ITALIC: u32 = 2;
const STYLES: u32 = BOLD | ITALIC;
/// The families (k235-fonts-2), in the same word as the style, above
/// it: TAAJ_FONT_FAMILY(n) is n << 8. 0 is the built-in monospace
/// faces' and the fonts to fall back on; TAAJ_FONT_SANS and
/// TAAJ_FONT_SERIF are the ones NetSurf asks for. A face of a family is
/// drawn only for that family; a family with no face for a character is
/// drawn by family 0's.
pub const FAMILY_SHIFT: u32 = 8;
pub const FAMILY_MASK: u32 = 0xff << FAMILY_SHIFT;
pub const SANS: u32 = 1 << FAMILY_SHIFT;
pub const SERIF: u32 = 2 << FAMILY_SHIFT;
/// What of the word a glyph is kept by: the style and the family.
const WORD: u32 = STYLES | FAMILY_MASK;

/// The cache's bounds, in bytes (TAAJ_FONT_CACHE_MIN, _MAX, _DEFAULT): a
/// bound asked for is held between the first two, 0 is the third.
pub const CACHE_MIN: usize = 64 << 10;
pub const CACHE_MAX: usize = 64 << 20;
pub const CACHE_DEFAULT: usize = 2 << 20;
/// What a glyph kept costs besides its coverage: its key, its place in
/// the order and its numbers.
pub const ENTRY_COST: usize = 64;
/// The largest font file loaded (TAAJ_FONT_FILE_MAX): the biggest
/// TheTaaJ carries, Noto Sans CJK's, is 3.4 MB.
pub const FILE_MAX: usize = 32 << 20;
/// The most fonts held, built in, added and offered together
/// (TAAJ_FONT_FONTS_MAX).
pub const FONTS_MAX: usize = 64;
/// The most notes kept for `taaj_fonts_note`; older ones go.
const NOTES_MAX: usize = 16;

/// How a font file is read when it is wanted: its name (as offered) to
/// its bytes, None if it cannot be read.
pub type Reader = Box<dyn FnMut(&str) -> Option<Vec<u8>>>;

enum Data {
    Built(&'static [u8]),
    Owned(Vec<u8>),
}

impl Data {
    fn bytes(&self) -> &[u8] {
        match self {
            Data::Built(bytes) => bytes,
            Data::Owned(bytes) => bytes,
        }
    }
}

/// A font loaded: its bytes, and the style and family it is a face of.
struct Face {
    data: Data,
    style: u32,
    family: u32,
}

/// A font offered and not loaded yet: its name, the style it is a face
/// of, and its character map.
struct Offered {
    name: String,
    style: u32,
    family: u32,
    map: CharMap,
}

/// A glyph kept, and when it was last used.
struct Kept {
    glyph: Glyph,
    used: u64,
}

type Key = (u32, u32, u32); // character, size, style

/// The fonts and the glyphs drawn (`taaj_fonts`).
pub struct TaajFonts {
    faces: Vec<Face>,
    offered: Vec<Offered>,
    reader: Option<Reader>,
    kept: BTreeMap<Key, Kept>,
    order: BTreeMap<u64, Key>,
    clock: u64,
    /// How many glyphs were drawn: the cache's misses.
    draws: u64,
    bytes: usize,
    bound: usize,
    notes: VecDeque<String>,
    /// The note taaj_fonts_note gave last, ending in a zero byte.
    note: Vec<u8>,
}

/// The cache's bound for `asked` bytes: 0 is the default; the rest held
/// between CACHE_MIN and CACHE_MAX.
pub fn cache_bound(asked: usize) -> usize {
    if asked == 0 {
        CACHE_DEFAULT
    } else {
        asked.clamp(CACHE_MIN, CACHE_MAX)
    }
}

/// The size drawn for `size` pixels per em: none at 0 or below, at most
/// SIZE_MAX (a bigger one is drawn, and measured, at SIZE_MAX).
pub fn size_of(size: c_int) -> u32 {
    if size <= 0 {
        0
    } else {
        (size as u32).min(SIZE_MAX)
    }
}

/// The style a font file's name says it is a face of (DejaVu's and
/// Noto's names: "-Bold", "-Oblique" or "-Italic", "-BoldOblique" or
/// "-BoldItalic" before ".ttf"); None if it is not a ".ttf" file.
pub fn style_of_name(name: &str) -> Option<u32> {
    let stem = name.strip_suffix(".ttf")?;
    Some(if stem.ends_with("-BoldOblique") || stem.ends_with("-BoldItalic") {
        BOLD | ITALIC
    } else if stem.ends_with("-Bold") {
        BOLD
    } else if stem.ends_with("-Oblique") || stem.ends_with("-Italic") {
        ITALIC
    } else {
        0
    })
}

/// Whether `c` takes no room and draws nothing: the controls, the
/// zero-width spaces and joiners, the direction marks and embeddings,
/// the word joiner and invisible operators, the byte order mark.
pub fn zero_width(c: char) -> bool {
    matches!(c as u32, 0..=0x1f | 0x7f..=0x9f | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2064 | 0xfeff)
}

/// The character at byte `at` of `text`, and where the next begins: a
/// byte that does not begin a well-formed UTF-8 sequence (a stray
/// continuation, a sequence cut short, an overlong form, a surrogate,
/// past U+10FFFF) is U+FFFD, one byte long.
pub fn decode(text: &[u8], at: usize) -> (char, usize) {
    let bad = (char::REPLACEMENT_CHARACTER, at + 1);
    let Some(&first) = text.get(at) else { return bad };
    let (length, low, initial) = match first {
        0x00..=0x7f => return (first as char, at + 1),
        0xc2..=0xdf => (2, 0x80, u32::from(first & 0x1f)),
        0xe0..=0xef => (3, 0x800, u32::from(first & 0x0f)),
        0xf0..=0xf4 => (4, 0x1_0000, u32::from(first & 0x07)),
        _ => return bad,
    };
    let mut value = initial;
    for k in 1..length {
        match text.get(at + k) {
            Some(&byte) if byte & 0xc0 == 0x80 => value = (value << 6) | u32::from(byte & 0x3f),
            _ => return bad,
        }
    }
    match char::from_u32(value) {
        Some(c) if value >= low => (c, at + length),
        _ => bad,
    }
}

/// The box drawn for a character no font has, at `size`: an outline a
/// half em wide and seven tenths high, standing on the baseline, with a
/// tenth of an em either side.
pub fn missing_box(size: u32) -> Glyph {
    let width = (size / 2).max(3);
    let height = (size * 7 / 10).max(3);
    let side = (size / 10).max(1);
    let line = (size / 16).max(1);
    let mut coverage = vec![0u8; (width * height) as usize];
    for y in 0..height {
        for x in 0..width {
            if x < line || y < line || x >= width - line || y >= height - line {
                coverage[(y * width + x) as usize] = 255;
            }
        }
    }
    Glyph { width, height, left: side as i32, top: height as i32, advance: width + 2 * side, coverage, subpixel: false }
}

/// How far right bold is drawn again at `size`: a pixel, or a sixteenth
/// of an em at big sizes.
pub fn bold_offset(size: u32) -> u32 {
    (size / 16).max(1)
}

/// `glyph` made bold: drawn again `offset` pixels to the right (each
/// pixel the most of those it covers), as much wider, and the pen moved
/// as much further.
pub fn embolden(glyph: &Glyph, offset: u32) -> Glyph {
    let advance = glyph.advance + offset;
    if glyph.width == 0 || glyph.height == 0 {
        return Glyph { advance, ..glyph.clone() };
    }
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    let width = w + offset as usize;
    let mut coverage = vec![0u8; width * h];
    for y in 0..h {
        for x in 0..w {
            let c = glyph.coverage[y * w + x];
            for k in 0..=offset as usize {
                let out = &mut coverage[y * width + x + k];
                *out = (*out).max(c);
            }
        }
    }
    Glyph { width: width as u32, coverage, advance, ..glyph.clone() }
}

/// `glyph` made italic: each row moved right by a fifth of its height
/// above the baseline (rows below it, left), between two pixels as the
/// fraction says - a slant of about 11 degrees. The pen moves as before.
pub fn slant(glyph: &Glyph) -> Glyph {
    if glyph.width == 0 || glyph.height == 0 {
        return glyph.clone();
    }
    let (w, h) = (glyph.width as usize, glyph.height as usize);
    // Row r's middle is top - r - 1/2 above the baseline.
    let shift = |r: usize| (glyph.top as f32 - r as f32 - 0.5) / 5.0;
    let low = floor(shift(h - 1));
    let high = ceil(shift(0));
    let width = w + (high - low) as usize;
    let mut coverage = vec![0u8; width * h];
    for y in 0..h {
        let s = shift(y) - low as f32;
        let whole = s as usize;
        let part = s - whole as f32;
        for x in 0..w {
            let c = f32::from(glyph.coverage[y * w + x]);
            for (at, amount) in [(x + whole, c * (1.0 - part)), (x + whole + 1, c * part)] {
                if let Some(out) = coverage.get_mut(y * width + at) {
                    *out = (f32::from(*out) + amount + 0.5).min(255.0) as u8;
                }
            }
        }
    }
    Glyph { width: width as u32, left: glyph.left + low, coverage, ..glyph.clone() }
}

fn floor(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i - 1 } else { i }
}

fn ceil(x: f32) -> i32 {
    -floor(-x)
}

impl Default for TaajFonts {
    fn default() -> TaajFonts {
        TaajFonts::new(0)
    }
}

impl TaajFonts {
    /// The built-in fonts, glyphs kept in at most `cache_bound(bound)`
    /// bytes.
    pub fn new(bound: usize) -> TaajFonts {
        let faces = [embedded::MONO, embedded::SANS].into_iter().map(|bytes| Face { data: Data::Built(bytes), style: 0, family: 0 }).collect();
        TaajFonts {
            faces,
            offered: Vec::new(),
            reader: None,
            kept: BTreeMap::new(),
            order: BTreeMap::new(),
            clock: 0,
            draws: 0,
            bytes: 0,
            bound: cache_bound(bound),
            notes: VecDeque::new(),
            note: Vec::new(),
        }
    }

    fn full(&self) -> bool {
        self.faces.len() + self.offered.len() >= FONTS_MAX
    }

    /// A font file, whole: a face of `style` (0 for regular, or one to
    /// fall back on) and of the family in its upper bits (0, SANS,
    /// SERIF, ...), after those there are. False if it is not a
    /// TrueType font this reads, or FONTS_MAX are held.
    pub fn add(&mut self, style: u32, bytes: Vec<u8>) -> bool {
        if self.full() || bytes.len() > FILE_MAX || Font::parse(&bytes).is_none() {
            return false;
        }
        self.faces.push(Face { data: Data::Owned(bytes), style: style & STYLES, family: style & FAMILY_MASK });
        self.forget();
        true
    }

    /// A font file by `name`, its character map `map`, a face of `style`:
    /// loaded through the reader when it is first wanted. False if
    /// FONTS_MAX are held.
    pub fn offer(&mut self, name: String, style: u32, map: CharMap) -> bool {
        if self.full() {
            return false;
        }
        self.offered.push(Offered { name, style: style & STYLES, family: style & FAMILY_MASK, map });
        true
    }

    /// How offered fonts are read.
    pub fn set_reader(&mut self, reader: Reader) {
        self.reader = Some(reader);
    }

    /// How many fonts are loaded (the built-in ones too), and how many
    /// offered wait.
    pub fn counts(&self) -> (usize, usize) {
        (self.faces.len(), self.offered.len())
    }

    /// The bytes the glyphs kept take, and how many there are.
    pub fn cached(&self) -> (usize, usize) {
        (self.bytes, self.kept.len())
    }

    /// How many glyphs were drawn, not found in the cache.
    pub fn draws(&self) -> u64 {
        self.draws
    }

    /// The cache's bound, in bytes.
    pub fn bound(&self) -> usize {
        self.bound
    }

    /// The oldest note not given yet: a font loaded, or one refused.
    pub fn next_note(&mut self) -> Option<String> {
        self.notes.pop_front()
    }

    fn say(&mut self, note: String) {
        if self.notes.len() >= NOTES_MAX {
            self.notes.pop_front();
        }
        self.notes.push_back(note);
    }

    /// A font added: the glyphs kept may now be drawn by another.
    fn forget(&mut self) {
        self.kept.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// Offered font `n` loaded (or refused), and no longer offered.
    fn load(&mut self, n: usize) {
        let offered = self.offered.remove(n);
        let bytes = self.reader.as_mut().and_then(|read| read(&offered.name));
        match bytes {
            Some(bytes) if bytes.len() <= FILE_MAX && Font::parse(&bytes).is_some() => {
                self.faces.push(Face { data: Data::Owned(bytes), style: offered.style, family: offered.family });
                self.forget();
                self.say(alloc::format!("font {} loaded", offered.name));
            }
            _ => self.say(alloc::format!("font {}: not there, or not a font this reads; left out", offered.name)),
        }
    }

    /// The faces offered for what `word` asks, loaded, the first time
    /// text in it is drawn: of family 0, those of a style in it (not the
    /// regular ones, which are loaded for a character only they have);
    /// of another family, every face of a style in it, the regular too -
    /// a family's own faces come before family 0's.
    fn load_styles(&mut self, word: u32) {
        let (style, family) = (word & STYLES, word & FAMILY_MASK);
        while let Some(n) = self.offered.iter().position(|o| o.family == family && o.style & !style == 0 && (o.style != 0 || family != 0)) {
            self.load(n);
        }
    }

    /// Whether the fonts have a face of `family` (TAAJ_FONT_SANS, ...),
    /// loaded or offered.
    pub fn has_family(&self, family: u32) -> bool {
        let family = family & FAMILY_MASK;
        self.faces.iter().any(|f| f.family == family) || self.offered.iter().any(|o| o.family == family)
    }

    /// The face that draws `c` in `style`, its glyph, and the style left
    /// to make: of the faces whose style is part of `style`, those with
    /// the most of it first, in the order they came.
    fn find(&self, c: char, word: u32) -> Option<(usize, u16, u32)> {
        let (style, family) = (word & STYLES, word & FAMILY_MASK);
        // The family's own faces first, then family 0's; of each, the
        // most of the style first.
        let mut best: Option<(usize, u16, u32, (bool, u32))> = None;
        for (n, face) in self.faces.iter().enumerate() {
            if face.style & !style != 0 || (face.family != family && face.family != 0) {
                continue;
            }
            let rank = (face.family != family, (style & !face.style).count_ones());
            if best.is_some_and(|(_, _, _, best)| best <= rank) {
                continue;
            }
            if let Some(glyph) = Font::parse(face.data.bytes()).and_then(|font| font.glyph(c)) {
                best = Some((n, glyph, style & !face.style, rank));
            }
        }
        best.map(|(n, glyph, left, _)| (n, glyph, left))
    }

    /// `c` drawn at `size` in `word`'s style and family, from the fonts.
    fn draw(&mut self, c: char, size: u32, word: u32) -> Glyph {
        let (style, family) = (word & STYLES, word & FAMILY_MASK);
        if size == 0 || zero_width(c) {
            return Glyph::default();
        }
        self.load_styles(word);
        let mut found = self.find(c, word);
        if found.is_none() {
            if let Some(n) = self.offered.iter().position(|o| o.style & !style == 0 && (o.family == family || o.family == 0) && o.map.has(c)) {
                self.load(n);
                found = self.find(c, word);
            }
        }
        let drawn = found.and_then(|(n, glyph, left)| {
            let font = Font::parse(self.faces[n].data.bytes())?;
            rasterise_with(&font, glyph, size, Render::DEFAULT).map(|g| (g, left))
        });
        let Some((mut glyph, left)) = drawn else { return missing_box(size) };
        if left & ITALIC != 0 {
            glyph = slant(&glyph);
        }
        if left & BOLD != 0 {
            glyph = embolden(&glyph, bold_offset(size));
        }
        glyph
    }

    /// `c` at `size` in `style`, kept: drawn the first time, from the
    /// cache after.
    pub fn glyph(&mut self, c: char, size: u32, style: u32) -> &Glyph {
        let key = (c as u32, size, style & WORD);
        self.clock += 1;
        let now = self.clock;
        if let Some(kept) = self.kept.get_mut(&key) {
            self.order.remove(&kept.used);
            kept.used = now;
            self.order.insert(now, key);
        } else {
            let glyph = self.draw(c, size, key.2);
            self.draws += 1;
            // Drawing may have loaded a font, and so emptied the cache.
            self.bytes += glyph.coverage.len() + ENTRY_COST;
            self.kept.insert(key, Kept { glyph, used: now });
            self.order.insert(now, key);
            // The least recently used go, never the one just drawn.
            while self.bytes > self.bound && self.kept.len() > 1 {
                let Some((_, oldest)) = self.order.pop_first() else { break };
                if let Some(gone) = self.kept.remove(&oldest) {
                    self.bytes -= gone.glyph.coverage.len() + ENTRY_COST;
                }
            }
        }
        &self.kept[&key].glyph
    }

    /// How far the pen moves for the character at `at`, and where the
    /// next begins.
    fn step(&mut self, text: &[u8], at: usize, size: u32, style: u32) -> (i32, usize) {
        let (c, next) = decode(text, at);
        (self.glyph(c, size, style).advance as i32, next)
    }

    /// How wide `text` is, in pixels: how far the pen moves drawing it.
    pub fn width(&mut self, text: &[u8], size: u32, style: u32) -> i32 {
        let (mut at, mut pen) = (0, 0i32);
        while at < text.len() {
            let (advance, next) = self.step(text, at, size, style);
            pen = pen.saturating_add(advance);
            at = next;
        }
        pen
    }

    /// The character boundary nearest `x` (the earlier of two as near):
    /// its byte offset and where it is.
    pub fn position(&mut self, text: &[u8], size: u32, style: u32, x: i32) -> (usize, i32) {
        let (mut at, mut pen) = (0, 0i32);
        while at < text.len() {
            let (advance, next) = self.step(text, at, size, style);
            let after = pen.saturating_add(advance);
            if x <= after {
                return if x - pen <= after - x { (at, pen) } else { (next, after) };
            }
            (at, pen) = (next, after);
        }
        (at, pen)
    }

    /// Where to break `text` to fit `x` pixels (NetSurf's layout table's
    /// split): at the last space (not the first byte) before the text
    /// passes `x` - its offset and how wide the text before it is; or,
    /// if there is none, the whole text and its width (no break).
    pub fn split(&mut self, text: &[u8], size: u32, style: u32, x: i32) -> (usize, i32) {
        let (mut at, mut pen) = (0, 0i32);
        let mut space: Option<(usize, i32)> = None;
        while at < text.len() {
            if at > 0 && text[at] == b' ' {
                space = Some((at, pen));
            }
            let (advance, next) = self.step(text, at, size, style);
            pen = pen.saturating_add(advance);
            if pen > x {
                if let Some(space) = space {
                    return space;
                }
            }
            at = next;
        }
        (at, pen)
    }
}

/// What taaj_font_next fills in (`struct taaj_glyph`).
#[repr(C)]
pub struct TaajGlyph {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub advance: i32,
    pub coverage: *const u8,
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

/// taaj_fonts_new: the header's.
#[no_mangle]
pub extern "C" fn taaj_fonts_new(cache_bytes: usize) -> *mut TaajFonts {
    Box::into_raw(Box::new(TaajFonts::new(cache_bytes)))
}

/// taaj_fonts_add: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts; `data` must point to `length`
/// readable bytes unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_add(fonts: *mut TaajFonts, style: u32, data: *const u8, length: usize) -> c_int {
    // SAFETY: NULL or live fonts.
    let Some(fonts) = (unsafe { fonts.as_mut() }) else { return -1 };
    if length > FILE_MAX {
        return -1;
    }
    // SAFETY: the caller's promise.
    let bytes = unsafe { input(data, length) }.to_vec();
    if fonts.add(style, bytes) {
        0
    } else {
        -1
    }
}

/// taaj_fonts_note: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_note(fonts: *mut TaajFonts) -> *const c_char {
    // SAFETY: NULL or live fonts.
    let Some(fonts) = (unsafe { fonts.as_mut() }) else { return core::ptr::null() };
    match fonts.next_note() {
        Some(note) => {
            fonts.note.clear();
            fonts.note.extend(note.bytes().filter(|&b| b != 0));
            fonts.note.push(0);
            fonts.note.as_ptr().cast()
        }
        None => core::ptr::null(),
    }
}

/// taaj_fonts_cached: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_cached(fonts: *const TaajFonts) -> usize {
    // SAFETY: NULL or live fonts.
    unsafe { fonts.as_ref() }.map_or(0, |fonts| fonts.cached().0)
}

/// taaj_fonts_has_family: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_has_family(fonts: *const TaajFonts, family: u32) -> c_int {
    // SAFETY: NULL or live fonts.
    unsafe { fonts.as_ref() }.map_or(0, |fonts| c_int::from(fonts.has_family(family)))
}

/// taaj_fonts_free: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts, not used again.
#[no_mangle]
pub unsafe extern "C" fn taaj_fonts_free(fonts: *mut TaajFonts) {
    if !fonts.is_null() {
        // SAFETY: from Box::into_raw, given back once.
        drop(unsafe { Box::from_raw(fonts) });
    }
}

/// taaj_font_width: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts; `text` must point to `length`
/// readable bytes unless `length` is 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_font_width(fonts: *mut TaajFonts, style: u32, size: c_int, text: *const c_char, length: usize) -> c_int {
    // SAFETY: NULL or live fonts.
    let Some(fonts) = (unsafe { fonts.as_mut() }) else { return 0 };
    // SAFETY: the caller's promise.
    fonts.width(unsafe { input(text.cast(), length) }, size_of(size), style)
}

/// The answer of position and split, given back.
///
/// # Safety
/// `actual_x` must be NULL or writable.
unsafe fn answer((offset, x): (usize, i32), actual_x: *mut c_int) -> usize {
    if !actual_x.is_null() {
        // SAFETY: writable, as the caller says.
        unsafe { *actual_x = x };
    }
    offset
}

/// taaj_font_position: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts; `text` must point to `length`
/// readable bytes unless `length` is 0; `actual_x` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_font_position(fonts: *mut TaajFonts, style: u32, size: c_int, text: *const c_char, length: usize, x: c_int, actual_x: *mut c_int) -> usize {
    // SAFETY: NULL or live fonts.
    let found = match unsafe { fonts.as_mut() } {
        // SAFETY: the caller's promise.
        Some(fonts) => fonts.position(unsafe { input(text.cast(), length) }, size_of(size), style, x),
        None => (0, 0),
    };
    // SAFETY: as the caller says.
    unsafe { answer(found, actual_x) }
}

/// taaj_font_split: the header's.
///
/// # Safety
/// As taaj_font_position.
#[no_mangle]
pub unsafe extern "C" fn taaj_font_split(fonts: *mut TaajFonts, style: u32, size: c_int, text: *const c_char, length: usize, x: c_int, actual_x: *mut c_int) -> usize {
    // SAFETY: NULL or live fonts.
    let found = match unsafe { fonts.as_mut() } {
        // SAFETY: the caller's promise.
        Some(fonts) => fonts.split(unsafe { input(text.cast(), length) }, size_of(size), style, x),
        None => (length, 0),
    };
    // SAFETY: as the caller says.
    unsafe { answer(found, actual_x) }
}

/// taaj_font_next: the header's.
///
/// # Safety
/// `fonts` must be NULL or live fonts; `text` must point to `length`
/// readable bytes unless `length` is 0; `glyph` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_font_next(fonts: *mut TaajFonts, style: u32, size: c_int, text: *const c_char, length: usize, at: usize, glyph: *mut TaajGlyph) -> usize {
    // SAFETY: NULL or writable.
    let Some(out) = (unsafe { glyph.as_mut() }) else { return length };
    *out = TaajGlyph { left: 0, top: 0, width: 0, height: 0, advance: 0, coverage: core::ptr::null() };
    // SAFETY: NULL or live fonts.
    let Some(fonts) = (unsafe { fonts.as_mut() }) else { return length };
    if at >= length {
        return length;
    }
    // SAFETY: the caller's promise.
    let text = unsafe { input(text.cast(), length) };
    let (c, next) = decode(text, at);
    let drawn = fonts.glyph(c, size_of(size), style);
    *out = TaajGlyph {
        left: drawn.left,
        top: drawn.top,
        width: drawn.width,
        height: drawn.height,
        advance: drawn.advance as i32,
        coverage: if drawn.coverage.is_empty() { core::ptr::null() } else { drawn.coverage.as_ptr() },
    };
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ffi::CStr;
    use std::collections::HashMap;

    /// A font file of fonts/disk, or of fonts/sans and fonts/serif
    /// ("sans/NAME").
    fn disk(name: &str) -> Vec<u8> {
        let place = if name.contains('/') { "" } else { "disk/" };
        std::fs::read(std::format!("{}/../fonts/{place}{name}", env!("CARGO_MANIFEST_DIR"))).expect("fonts/disk")
    }

    /// The family a test font's place says: fonts/sans, fonts/serif, or
    /// fonts/disk's 0.
    fn family_of(name: &str) -> u32 {
        if name.starts_with("sans/") {
            SANS
        } else if name.starts_with("serif/") {
            SERIF
        } else {
            0
        }
    }

    /// The character map of a font file, as libc reads it from a file.
    fn map_of(bytes: &[u8]) -> CharMap {
        let size = crate::directory_size(&bytes[..12]).unwrap();
        let (at, length) = crate::table_in(&bytes[..size], b"cmap").unwrap();
        CharMap::new(bytes[at..at + length].to_vec()).unwrap()
    }

    /// Fonts with the disk's offered, read from memory; the names read
    /// counted.
    fn with_disk(bound: usize, names: &[&str]) -> (TaajFonts, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
        let mut fonts = TaajFonts::new(bound);
        let mut files = HashMap::new();
        for name in names {
            let bytes = disk(name);
            let file = name.rsplit('/').next().unwrap();
            assert!(fonts.offer(String::from(*name), style_of_name(file).unwrap() | family_of(name), map_of(&bytes)));
            files.insert(String::from(*name), bytes);
        }
        let read = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = read.clone();
        fonts.set_reader(Box::new(move |name| {
            log.borrow_mut().push(String::from(name));
            files.get(name).cloned()
        }));
        (fonts, read)
    }

    /// `text` drawn as a C program draws it, through taaj_font_next, on
    /// a canvas: the pen's end, and the inked pixels' left and right
    /// edges (x from the pen's start).
    fn drawn(fonts: &mut TaajFonts, text: &[u8], size: c_int, style: u32) -> (i32, Option<(i32, i32)>, usize) {
        let (mut at, mut pen, mut ink, mut glyphs) = (0, 0i32, None::<(i32, i32)>, 0);
        while at < text.len() {
            let mut g = TaajGlyph { left: 9, top: 9, width: 9, height: 9, advance: 9, coverage: core::ptr::null() };
            let next = unsafe { taaj_font_next(fonts, style, size, text.as_ptr().cast(), text.len(), at, &mut g) };
            assert!(next > at && next <= text.len(), "the next character is further on");
            if g.width > 0 && g.height > 0 {
                assert!(!g.coverage.is_null());
                let cover = unsafe { slice::from_raw_parts(g.coverage, (g.width * g.height) as usize) };
                for y in 0..g.height {
                    for x in 0..g.width {
                        if cover[(y * g.width + x) as usize] > 0 {
                            let px = pen + g.left + x as i32;
                            ink = Some(ink.map_or((px, px + 1), |(l, r)| (l.min(px), r.max(px + 1))));
                        }
                    }
                }
            }
            pen += g.advance;
            at = next;
            glyphs += 1;
        }
        (pen, ink, glyphs)
    }

    fn width(fonts: &mut TaajFonts, text: &[u8], size: c_int, style: u32) -> i32 {
        unsafe { taaj_font_width(fonts, style, size, text.as_ptr().cast(), text.len()) }
    }

    fn position(fonts: &mut TaajFonts, text: &[u8], size: c_int, x: i32) -> (usize, i32) {
        position_as(fonts, text, size, 0, x)
    }

    fn position_as(fonts: &mut TaajFonts, text: &[u8], size: c_int, style: u32, x: i32) -> (usize, i32) {
        let mut actual = -7;
        let offset = unsafe { taaj_font_position(fonts, style, size, text.as_ptr().cast(), text.len(), x, &mut actual) };
        (offset, actual)
    }

    fn split(fonts: &mut TaajFonts, text: &[u8], size: c_int, x: i32) -> (usize, i32) {
        split_as(fonts, text, size, 0, x)
    }

    fn split_as(fonts: &mut TaajFonts, text: &[u8], size: c_int, style: u32, x: i32) -> (usize, i32) {
        let mut actual = -7;
        let offset = unsafe { taaj_font_split(fonts, style, size, text.as_ptr().cast(), text.len(), x, &mut actual) };
        (offset, actual)
    }

    /// Every boundary of `text` (by `decode`) and the pen there.
    fn boundaries(fonts: &mut TaajFonts, text: &[u8], size: c_int, style: u32) -> Vec<(usize, i32)> {
        let mut out = vec![(0, 0)];
        let mut at = 0;
        while at < text.len() {
            at = decode(text, at).1;
            out.push((at, width(fonts, &text[..at], size, style)));
        }
        out
    }

    /// Measuring agrees with drawing: the pen ends where the width says,
    /// the ink stays near the pen's path, every boundary is found again
    /// by position, and position and split give boundaries and their x.
    fn consistent(fonts: &mut TaajFonts, text: &str, size: c_int, style: u32) {
        let bytes = text.as_bytes();
        let w = width(fonts, bytes, size, style);
        let (pen, ink, glyphs) = drawn(fonts, bytes, size, style);
        assert_eq!(pen, w, "{text:?} at {size}: the pen ends where the width says");
        assert_eq!(glyphs, text.chars().count());
        if let Some((left, right)) = ink {
            let slack = size / 3 + 2;
            assert!(left >= -slack && right <= w + slack, "{text:?}: ink {left}..{right} outside 0..{w}");
        }
        {
            let marks = boundaries(fonts, bytes, size, style);
            assert_eq!(marks.last().unwrap().1, w);
            for &(offset, x) in &marks {
                // That boundary, or another at the same x (after a
                // character that takes no room).
                let found = position_as(fonts, bytes, size, style, x);
                assert!(found.1 == x && marks.contains(&found), "{text:?}: the boundary at {offset}: {found:?}");
                assert!(marks.iter().filter(|m| m.1 == x).count() > 1 || found.0 == offset, "{text:?}: the boundary at {offset}");
            }
            for x in [-5, 0, 1, w / 3, w / 2, w - 1, w, w + 50] {
                let found = position_as(fonts, bytes, size, style, x);
                assert!(marks.contains(&found), "{text:?}: position({x}) = {found:?} is a boundary");
                // The nearest: no boundary nearer.
                assert!(marks.iter().all(|&(_, bx)| (bx - x).abs() >= (found.1 - x).abs()), "{text:?}: position({x}) is the nearest");
                let (offset, actual) = split_as(fonts, bytes, size, style, x);
                assert!(marks.contains(&(offset, actual)), "{text:?}: split({x}) = {offset}, {actual}");
                if offset < bytes.len() {
                    assert_eq!(bytes[offset], b' ', "split at a space");
                    assert!(offset > 0, "never a break before the first character");
                    assert!(actual <= x || !bytes[1..offset].contains(&b' '), "{text:?}: split({x}): past the width only with no space before");
                }
            }
        }
    }

    const WEB: [&str; 7] = ["sans/DejaVuSans.ttf", "sans/DejaVuSans-Bold.ttf", "sans/DejaVuSans-Oblique.ttf", "sans/DejaVuSans-BoldOblique.ttf", "serif/DejaVuSerif.ttf", "serif/DejaVuSerif-Bold.ttf", "NotoSansCJK-Regular.ttf"];

    /// The face `name` alone draws `c`: what the fonts must give for it.
    fn alone(name: &str, c: char, size: u32) -> Glyph {
        let bytes = disk(name);
        let font = Font::parse(&bytes).unwrap();
        rasterise_with(&font, font.glyph(c).unwrap(), size, Render::DEFAULT).unwrap()
    }

    #[test]
    fn families_are_proportional_and_measured_as_drawn() {
        let (mut fonts, read) = with_disk(0, &WEB);
        // Offered, not yet read: the families are there.
        assert!(fonts.has_family(SANS) && fonts.has_family(SERIF | BOLD));
        assert!(read.borrow().is_empty());
        // Monospace (family 0): every letter as wide; the families'
        // faces are not read for it.
        let (i, m) = (width(&mut fonts, b"i", 16, 0), width(&mut fonts, b"m", 16, 0));
        assert_eq!(i, m, "monospace");
        assert!(read.borrow().is_empty());
        for family in [SANS, SERIF] {
            let (i, m) = (width(&mut fonts, b"i", 16, family), width(&mut fonts, b"m", 16, family));
            assert!(2 * i < m, "family {family:#x}: i {i} narrower than m {m}");
            assert_ne!(width(&mut fonts, b"Proportional", 16, family), width(&mut fonts, b"Proportional", 16, 0));
        }
        assert_eq!(*read.borrow(), ["sans/DejaVuSans.ttf", "serif/DejaVuSerif.ttf"], "each family's regular face, when the family is first drawn");
        for family in [0, SANS, SERIF] {
            for style in [0, BOLD, ITALIC, BOLD | ITALIC] {
                consistent(&mut fonts, "Proportional text, ÆØÅ and 中文", 16, family | style);
            }
        }
        assert_eq!(read.borrow().len(), 7, "the bold and oblique faces when drawn, and the CJK font for the Chinese");
        assert!(fonts.has_family(SANS) && fonts.has_family(SERIF) && fonts.has_family(0));
        assert!(!fonts.has_family(3 << FAMILY_SHIFT));
        assert!(!TaajFonts::new(0).has_family(SANS));
        // Measuring and splitting agree in a proportional face: a break at
        // a space, the part before it no wider than asked.
        let text = b"iiii mmmm iiii mmmm";
        let all = width(&mut fonts, text, 16, SANS);
        assert_eq!(split_as(&mut fonts, text, 16, SANS, all), (text.len(), all), "it all fits: no break");
        let w10 = width(&mut fonts, &text[..9], 16, SANS);
        assert_eq!(split_as(&mut fonts, text, 16, SANS, w10 + 1), (9, w10));
    }

    /// A family's face draws only for it: a character only DejaVu Sans
    /// has is a box in monospace and in serif, and asking for it there
    /// does not read DejaVu Sans.
    #[test]
    fn a_family_draws_only_for_itself() {
        let sans = disk("sans/DejaVuSans.ttf");
        let sans = Font::parse(&sans).unwrap();
        let cjk = disk("NotoSansCJK-Regular.ttf");
        let cjk = Font::parse(&cjk).unwrap();
        let serif = disk("serif/DejaVuSerif.ttf");
        let serif = Font::parse(&serif).unwrap();
        let (mono, small) = (Font::parse(embedded::MONO).unwrap(), Font::parse(embedded::SANS).unwrap());
        let only = (0x80u32..0x3000)
            .filter_map(char::from_u32)
            .find(|&c| !zero_width(c) && sans.glyph(c).is_some() && [&mono, &small, &cjk, &serif].iter().all(|f| f.glyph(c).is_none()))
            .expect("a character only DejaVu Sans has");
        let (mut fonts, read) = with_disk(0, &WEB);
        for word in [0, SERIF, BOLD, SERIF | ITALIC] {
            assert_eq!(fonts.glyph(only, 16, word), &missing_box(16), "{only:?} in {word:#x}");
        }
        assert!(!read.borrow().iter().any(|name| name.starts_with("sans/")), "DejaVu Sans not read: {:?}", read.borrow());
        assert_ne!(fonts.glyph(only, 16, SANS), &missing_box(16));
        // Once DejaVu Sans is read, still not for the others.
        for word in [0, SERIF, BOLD, SERIF | ITALIC] {
            assert_eq!(fonts.glyph(only, 16, word), &missing_box(16), "{only:?} in {word:#x}, DejaVu Sans read");
        }
    }

    #[test]
    fn each_family_is_chosen() {
        let (mut fonts, _) = with_disk(0, &WEB);
        let plain = TaajFonts::new(0).glyph('a', 16, 0).clone();
        // Each family and style its own face's glyph.
        for (word, name) in [(SANS, "sans/DejaVuSans.ttf"), (SANS | BOLD, "sans/DejaVuSans-Bold.ttf"), (SANS | ITALIC, "sans/DejaVuSans-Oblique.ttf"), (SANS | BOLD | ITALIC, "sans/DejaVuSans-BoldOblique.ttf"), (SERIF, "serif/DejaVuSerif.ttf"), (SERIF | BOLD, "serif/DejaVuSerif-Bold.ttf")] {
            assert_eq!(fonts.glyph('a', 16, word), &alone(name, 'a', 16), "{word:#x}: {name}");
        }
        // Serif italic has no face: made from Serif's regular, not taken
        // from Sans or from a monospace oblique.
        assert_eq!(fonts.glyph('a', 16, SERIF | ITALIC), &slant(&alone("serif/DejaVuSerif.ttf", 'a', 16)));
        assert_eq!(fonts.glyph('a', 16, SERIF | BOLD | ITALIC), &slant(&alone("serif/DejaVuSerif-Bold.ttf", 'a', 16)));
        // Monospace is untouched by the families' faces.
        assert_eq!(fonts.glyph('a', 16, 0), &plain);
        // A character a family has not: family 0's (the CJK font).
        let han = fonts.glyph('中', 16, SANS).clone();
        assert_ne!(han, missing_box(16));
        assert_eq!(han, alone("NotoSansCJK-Regular.ttf", '中', 16));
        assert_eq!(fonts.glyph('中', 16, SERIF), &han);
        // A family with no faces: family 0's.
        assert_eq!(fonts.glyph('a', 16, 7 << FAMILY_SHIFT), &plain);
        // Box drawing, which DejaVu Sans has and the families must use
        // first, before the built-in monospace.
        assert_eq!(fonts.glyph('─', 16, SANS), &alone("sans/DejaVuSans.ttf", '─', 16));
        // Of two faces as good, the first: a second regular Sans after
        // DejaVu Sans does not draw Sans's 'a'.
        let mut two = TaajFonts::new(0);
        assert!(two.add(SANS, disk("sans/DejaVuSans.ttf")));
        assert!(two.add(SANS, disk("serif/DejaVuSerif.ttf")));
        assert_eq!(two.glyph('a', 16, SANS), &alone("sans/DejaVuSans.ttf", 'a', 16));
        // Any family number of the eight bits is its own.
        let mut far = TaajFonts::new(0);
        assert!(far.add(0x10 << FAMILY_SHIFT, disk("serif/DejaVuSerif.ttf")));
        assert!(far.has_family(0x10 << FAMILY_SHIFT) && !far.has_family(4 << FAMILY_SHIFT));
        assert_eq!(far.glyph('a', 16, 0x10 << FAMILY_SHIFT), &alone("serif/DejaVuSerif.ttf", 'a', 16));
        assert_eq!(far.glyph('a', 16, 0), &plain);
        // Faces added whole take the family from the word too.
        let mut added = TaajFonts::new(0);
        assert!(added.add(SERIF, disk("serif/DejaVuSerif.ttf")));
        assert!(added.has_family(SERIF) && !added.has_family(SANS));
        assert_eq!(added.glyph('a', 16, SERIF), &alone("serif/DejaVuSerif.ttf", 'a', 16));
        assert_eq!(added.glyph('a', 16, SANS), &plain, "no Sans: family 0's");
        assert_eq!(added.glyph('a', 16, 0), &plain);
    }

    #[test]
    fn ascii_measured_as_drawn() {
        let mut fonts = TaajFonts::new(0);
        for size in [1, 7, 12, 16, 24, 48] {
            consistent(&mut fonts, "NetSurf on TheTaaJ", size, 0);
            consistent(&mut fonts, "A paragraph below the block, and a link.", size, 0);
            consistent(&mut fonts, " leading and  double  spaces ", size, 0);
        }
        // Each character's advance, its glyph's: monospace, all one.
        let w = width(&mut fonts, b"iiii", 16, 0);
        assert_eq!(w, width(&mut fonts, b"WWWW", 16, 0));
        assert!(w > 4 * 8 && w < 4 * 12, "DejaVu Sans Mono at 16 is about 10 pixels a character: {w}");
        // Anti-aliased: grey levels between none and all.
        let g = fonts.glyph('S', 24, 0).clone();
        let mut greys: Vec<u8> = g.coverage.iter().copied().filter(|&c| c > 0 && c < 255).collect();
        greys.sort();
        greys.dedup();
        assert!(greys.len() > 10, "{} grey levels", greys.len());
    }

    /// Ties and edges, by hand: the earlier of two boundaries as near,
    /// the earlier of two at one x; a break at the last space that
    /// fits, never at the first byte, none when all fits.
    #[test]
    fn positions_and_splits_by_hand() {
        let mut fonts = TaajFonts::new(0);
        let size = (8..40).find(|&s| width(&mut fonts, b"a", s, 0) % 2 == 0).unwrap();
        let a = width(&mut fonts, b"a", size, 0);
        assert_eq!(position(&mut fonts, b"ab", size, a / 2), (0, 0), "half way: the earlier");
        assert_eq!(position(&mut fonts, b"ab", size, a / 2 + 1), (1, a));
        assert_eq!(position(&mut fonts, b"ab", size, a), (1, a));
        assert_eq!(position(&mut fonts, "a\u{200b}b".as_bytes(), size, a), (1, a), "before the zero-width space");
        let text = b"aa bb cc";
        let w5 = width(&mut fonts, &text[..5], size, 0);
        let all = width(&mut fonts, text, size, 0);
        assert_eq!(split(&mut fonts, text, size, w5 + 1), (5, w5), "the last space that fits");
        assert_eq!(split(&mut fonts, text, size, w5), (5, w5));
        assert_eq!(split(&mut fonts, text, size, all), (8, all), "it all fits: no break");
        assert_eq!(split(&mut fonts, text, size, all - 1), (5, w5));
        assert_eq!(split(&mut fonts, text, size, 1), (2, 2 * a), "past the width at the first space");
        assert_eq!(split(&mut fonts, b" aa", size, 1), (3, 3 * a), "not at the first byte");
        assert_eq!(split(&mut fonts, b" aa bb", size, 1), (3, 3 * a));
    }

    #[test]
    fn latin1_measured_as_drawn() {
        let mut fonts = TaajFonts::new(0);
        for size in [9, 16, 30] {
            consistent(&mut fonts, "Grüße, señor: café à la carte, £5 ½ ©", size, 0);
            consistent(&mut fonts, "ÆØÅ æøå ÿ ¿ ¡ «»", size, BOLD);
            consistent(&mut fonts, "ÆØÅ æøå ÿ ¿ ¡ «»", size, ITALIC);
        }
        // Drawn by the built-in face: not a box.
        assert_ne!(fonts.glyph('ü', 16, 0), &missing_box(16));
        assert_ne!(fonts.glyph('½', 16, 0), &missing_box(16));
    }

    #[test]
    fn cjk_falls_back_to_the_disk_and_is_measured_as_drawn() {
        let (mut fonts, read) = with_disk(0, &["NotoSansCJK-Regular.ttf", "NotoSansThai-Regular.ttf"]);
        consistent(&mut fonts, "Latin only", 16, 0);
        assert!(read.borrow().is_empty(), "no font read before one is wanted");
        assert_eq!(fonts.counts(), (2, 2));
        consistent(&mut fonts, "NetSurf 中文 日本語 한국어", 16, 0);
        assert_eq!(*read.borrow(), ["NotoSansCJK-Regular.ttf"], "the CJK font read, once, and only it");
        assert_eq!(fonts.next_note().as_deref(), Some("font NotoSansCJK-Regular.ttf loaded"));
        assert_eq!(fonts.next_note(), None);
        assert_eq!(fonts.counts(), (3, 1));
        // A CJK character is about an em wide, Latin about six tenths.
        let han = width(&mut fonts, "中".as_bytes(), 20, 0);
        assert!((18..=22).contains(&han), "中 at 20: {han}");
        assert_ne!(fonts.glyph('中', 20, 0), &missing_box(20));
        // Bold and italic of a font that has neither: made.
        consistent(&mut fonts, "中文 bold", 16, BOLD);
        consistent(&mut fonts, "中文 italic", 16, ITALIC);
        assert_eq!(width(&mut fonts, "中".as_bytes(), 20, BOLD), han + bold_offset(20) as i32);
        assert_eq!(read.borrow().len(), 1);
    }

    #[test]
    fn cjk_without_a_font_is_boxes() {
        let mut fonts = TaajFonts::new(0);
        consistent(&mut fonts, "中文 and Latin", 16, 0);
        assert_eq!(fonts.glyph('中', 16, 0), &missing_box(16));
        assert_eq!(width(&mut fonts, "中文".as_bytes(), 16, 0), 2 * missing_box(16).advance as i32);
        // Offered, but the file cannot be read: boxes, and a note.
        let bytes = disk("NotoSansCJK-Regular.ttf");
        fonts.offer(String::from("gone.ttf"), 0, map_of(&bytes));
        fonts.set_reader(Box::new(|_| None));
        assert_eq!(fonts.glyph('日', 16, 0), &missing_box(16));
        assert!(fonts.next_note().unwrap().starts_with("font gone.ttf: not there"));
        assert_eq!(fonts.counts(), (2, 0), "not offered again");
    }

    #[test]
    fn style_faces_loaded_when_their_style_is_drawn() {
        let names = ["DejaVuSansMono-Bold.ttf", "DejaVuSansMono-Oblique.ttf", "DejaVuSansMono-BoldOblique.ttf"];
        let (mut fonts, read) = with_disk(0, &names);
        let plain = fonts.glyph('a', 16, 0).clone();
        assert!(read.borrow().is_empty());
        let bold = fonts.glyph('a', 16, BOLD).clone();
        assert_eq!(*read.borrow(), ["DejaVuSansMono-Bold.ttf"], "only the bold face, when bold is drawn");
        // The bold face's own glyph: as wide a pen as the regular (the
        // faces are monospace alike), not made bold again.
        assert_eq!(bold.advance, plain.advance);
        assert_ne!(bold.coverage, plain.coverage);
        let both = fonts.glyph('a', 16, BOLD | ITALIC).clone();
        assert_eq!(read.borrow().len(), 3, "bold italic loads the oblique faces too");
        assert_eq!(both.advance, plain.advance);
        for style in [0, BOLD, ITALIC, BOLD | ITALIC] {
            consistent(&mut fonts, "Styled text, ÆØÅ", 16, style);
        }
        // A regular face added after the bold one: bold is still the
        // bold face's (the most of the style first), regular the first's.
        assert!(fonts.add(0, embedded::MONO.to_vec()));
        assert_eq!(fonts.glyph('a', 16, BOLD), &bold);
        assert_eq!(fonts.glyph('a', 16, 0), &plain);
        // A face only of a style draws only that style.
        let mut italic_only = TaajFonts::new(0);
        assert!(italic_only.add(ITALIC, disk("NotoSansCJK-Regular.ttf")));
        assert_eq!(italic_only.glyph('中', 16, 0), &missing_box(16));
        assert_eq!(italic_only.glyph('中', 16, BOLD), &missing_box(16));
        assert_ne!(italic_only.glyph('中', 16, ITALIC), &missing_box(16));
        assert_ne!(italic_only.glyph('中', 16, BOLD | ITALIC), &missing_box(16));
        // Without the faces, made: bold a pixel wider, italic as wide.
        let mut made = TaajFonts::new(0);
        assert_eq!(made.glyph('a', 16, BOLD).advance, plain.advance + 1);
        assert_eq!(made.glyph('a', 16, ITALIC).advance, plain.advance);
        assert_eq!(made.glyph('a', 16, BOLD | ITALIC).advance, plain.advance + 1);
    }

    #[test]
    fn names_say_the_style() {
        assert_eq!(style_of_name("DejaVuSansMono-Bold.ttf"), Some(BOLD));
        assert_eq!(style_of_name("DejaVuSansMono-Oblique.ttf"), Some(ITALIC));
        assert_eq!(style_of_name("X-Italic.ttf"), Some(ITALIC));
        assert_eq!(style_of_name("DejaVuSansMono-BoldOblique.ttf"), Some(BOLD | ITALIC));
        assert_eq!(style_of_name("X-BoldItalic.ttf"), Some(BOLD | ITALIC));
        assert_eq!(style_of_name("NotoSansCJK-Regular.ttf"), Some(0));
        assert_eq!(style_of_name("LICENSE-OFL.txt"), None);
        assert_eq!(style_of_name("Bold.ttf.txt"), None);
    }

    #[test]
    fn zero_width_and_zero_size() {
        let mut fonts = TaajFonts::new(0);
        for c in ['\u{200b}', '\u{200d}', '\u{feff}', '\n', '\u{7f}', '\u{85}', '\u{202e}', '\u{2060}'] {
            assert!(zero_width(c));
            assert_eq!(fonts.glyph(c, 16, 0), &Glyph::default(), "{c:?} draws nothing");
        }
        for c in [' ', 'a', '\u{a0}', '\u{2010}', '\u{2065}'] {
            assert!(!zero_width(c), "{c:?}");
        }
        assert_eq!(width(&mut fonts, "a\u{200b}b".as_bytes(), 16, 0), width(&mut fonts, b"ab", 16, 0));
        consistent(&mut fonts, "zero\u{200b}width\u{feff}", 16, 0);
        // A size of 0 or less: nothing drawn, nothing wide.
        for size in [0, -1, i32::MIN] {
            assert_eq!(width(&mut fonts, b"text", size, 0), 0);
            assert_eq!(drawn(&mut fonts, b"text", size, 0), (0, None, 4));
            assert_eq!(position(&mut fonts, b"text", size, 10), (4, 0));
        }
        assert_eq!(width(&mut fonts, b"", 16, 0), 0);
        assert_eq!(position(&mut fonts, b"", 16, 10), (0, 0));
        assert_eq!(split(&mut fonts, b"", 16, 10), (0, 0));
    }

    #[test]
    fn huge_sizes_are_drawn_at_the_largest() {
        let mut fonts = TaajFonts::new(0);
        assert_eq!(size_of(1), 1);
        assert_eq!(size_of(SIZE_MAX as c_int), SIZE_MAX);
        assert_eq!(size_of(SIZE_MAX as c_int + 1), SIZE_MAX);
        assert_eq!(size_of(i32::MAX), SIZE_MAX);
        let largest = width(&mut fonts, b"Huge", SIZE_MAX as c_int, 0);
        assert!(largest > 4 * 100);
        assert_eq!(width(&mut fonts, b"Huge", 1 << 30, 0), largest);
        assert!(width(&mut fonts, b"Huge", SIZE_MAX as c_int / 2, 0) < largest);
        consistent(&mut fonts, "Huge", 1 << 20, 0);
        // A long text's width does not overflow.
        let long = vec![b'W'; 100_000];
        assert!(width(&mut fonts, &long, i32::MAX, 0) > 0);
    }

    #[test]
    fn broken_utf8_is_replacement_characters() {
        assert_eq!(decode(b"a", 0), ('a', 1));
        assert_eq!(decode("é".as_bytes(), 0), ('é', 2));
        assert_eq!(decode("中".as_bytes(), 0), ('中', 3));
        assert_eq!(decode("😀".as_bytes(), 0), ('😀', 4));
        let r = char::REPLACEMENT_CHARACTER;
        for bad in [&b"\x80"[..], b"\xc0\x80", b"\xc1\xbf", b"\xe0\x80\x80", b"\xed\xa0\x80", b"\xf0\x80\x80\x80", b"\xf4\x90\x80\x80", b"\xf5\x80\x80\x80", b"\xff", b"\xe4\xb8", b"\xc3", b"\xc3a"] {
            assert_eq!(decode(bad, 0), (r, 1), "{bad:x?}");
        }
        assert_eq!(decode(b"\xc2\x80", 0), ('\u{80}', 2), "the lowest two-byte form");
        assert_eq!(decode(b"\xe0\xa0\x80", 0), ('\u{800}', 3));
        assert_eq!(decode(b"\xf0\x90\x80\x80", 0), ('\u{10000}', 4));
        assert_eq!(decode(b"\xf4\x8f\xbf\xbf", 0), ('\u{10ffff}', 4));
        assert_eq!(decode(b"", 0), (r, 1));
        let mut fonts = TaajFonts::new(0);
        let text = b"ok\xff\xc3(\xe4\xb8\xadend\xe4";
        let (pen, _, glyphs) = drawn(&mut fonts, text, 16, 0);
        assert_eq!(glyphs, 10);
        assert_eq!(pen, width(&mut fonts, text, 16, 0));
        // Every position and split is a boundary decode gives.
        let marks = boundaries(&mut fonts, text, 16, 0);
        for x in 0..pen + 10 {
            assert!(marks.contains(&position(&mut fonts, text, 16, x)));
            assert!(marks.contains(&split(&mut fonts, text, 16, x)));
        }
    }

    #[test]
    fn malformed_fonts_are_refused_or_boxes() {
        let mut fonts = TaajFonts::new(0);
        let add = |fonts: &mut TaajFonts, bytes: &[u8]| unsafe { taaj_fonts_add(fonts, 0, bytes.as_ptr(), bytes.len()) };
        assert_eq!(add(&mut fonts, b""), -1);
        assert_eq!(add(&mut fonts, b"not a font at all"), -1);
        assert_eq!(add(&mut fonts, &embedded::MONO[..1000]), -1, "cut short");
        let mut cff = embedded::MONO.to_vec();
        cff[..4].copy_from_slice(b"OTTO");
        assert_eq!(add(&mut fonts, &cff), -1, "CFF outlines");
        assert_eq!(unsafe { taaj_fonts_add(&mut fonts, 0, core::ptr::null(), 100) }, -1);
        assert_eq!(unsafe { taaj_fonts_add(core::ptr::null_mut(), 0, embedded::MONO.as_ptr(), embedded::MONO.len()) }, -1);
        assert_eq!(fonts.counts(), (2, 0));
        // A font whose glyphs are garbage, added first in its style: what
        // it claims to draw is a box or a glyph, never a crash.
        let mut broken = embedded::MONO.to_vec();
        let size = crate::directory_size(&broken[..12]).unwrap();
        let (glyf, length) = crate::table_in(&broken[..size], b"glyf").unwrap();
        let mut seed = 12345u32;
        for byte in &mut broken[glyf..glyf + length] {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *byte = (seed >> 16) as u8;
        }
        assert_eq!(unsafe { taaj_fonts_add(&mut fonts, BOLD, broken.as_ptr(), broken.len()) }, 0);
        for style in [0, BOLD, BOLD | ITALIC] {
            for size in [1, 16, 200] {
                consistent(&mut fonts, "Garbage glyphs: ÆØÅ", size, style);
            }
        }
        // Every table pointing past the end: refused.
        let mut past = embedded::MONO.to_vec();
        for n in 0..usize::from(u16::from_be_bytes([past[4], past[5]])) {
            let record = 12 + 16 * n;
            past[record + 8..record + 12].copy_from_slice(&u32::MAX.to_be_bytes());
        }
        assert_eq!(add(&mut fonts, &past), -1);
        // An offered font that turns out not to be one: left out.
        let bytes = disk("NotoSansCJK-Regular.ttf");
        fonts.offer(String::from("lies.ttf"), 0, map_of(&bytes));
        fonts.set_reader(Box::new(|_| Some(b"garbage".to_vec())));
        assert_eq!(fonts.glyph('中', 16, 0), &missing_box(16));
        assert!(fonts.next_note().unwrap().contains("not a font this reads"));
    }

    #[test]
    fn null_fonts_and_out_of_range_calls() {
        let text = b"text";
        let mut actual = 5;
        unsafe {
            assert_eq!(taaj_font_width(core::ptr::null_mut(), 0, 16, text.as_ptr().cast(), 4), 0);
            assert_eq!(taaj_font_position(core::ptr::null_mut(), 0, 16, text.as_ptr().cast(), 4, 3, &mut actual), 0);
            assert_eq!(actual, 0);
            assert_eq!(taaj_font_split(core::ptr::null_mut(), 0, 16, text.as_ptr().cast(), 4, 3, &mut actual), 4);
            assert!(taaj_fonts_note(core::ptr::null_mut()).is_null());
            assert_eq!(taaj_fonts_cached(core::ptr::null()), 0);
            taaj_fonts_free(core::ptr::null_mut());
            let fonts = taaj_fonts_new(0);
            let mut g = TaajGlyph { left: 1, top: 1, width: 1, height: 1, advance: 1, coverage: core::ptr::null() };
            assert_eq!(taaj_font_next(fonts, 0, 16, text.as_ptr().cast(), 4, 4, &mut g), 4, "at the end");
            assert_eq!((g.width, g.advance), (0, 0));
            assert_eq!(taaj_font_next(fonts, 0, 16, text.as_ptr().cast(), 4, 99, &mut g), 4);
            assert_eq!(taaj_font_next(fonts, 0, 16, text.as_ptr().cast(), 4, 0, core::ptr::null_mut()), 4);
            assert_eq!(taaj_font_next(core::ptr::null_mut(), 0, 16, text.as_ptr().cast(), 4, 0, &mut g), 4);
            assert_eq!(taaj_font_width(fonts, 0, 16, core::ptr::null(), 4), 0, "NULL text is none");
            assert_eq!(taaj_font_position(fonts, 0, 16, text.as_ptr().cast(), 4, 1000, core::ptr::null_mut()), 4);
            // A style past the two: the two only, kept as theirs.
            let before = taaj_fonts_cached(fonts);
            taaj_font_width(fonts, 0xffff_0000, 16, text.as_ptr().cast(), 4);
            assert_eq!(taaj_fonts_cached(fonts), before, "the same glyphs");
            assert_eq!(taaj_font_width(fonts, 0xffff_00fc, 16, text.as_ptr().cast(), 4), taaj_font_width(fonts, 0, 16, text.as_ptr().cast(), 4));
            assert_eq!(taaj_font_width(fonts, 0xffff_00ff, 16, text.as_ptr().cast(), 4), taaj_font_width(fonts, BOLD | ITALIC, 16, text.as_ptr().cast(), 4));
            // A family with no faces: family 0's.
            assert_eq!(taaj_font_width(fonts, 0x0000_ff00, 16, text.as_ptr().cast(), 4), taaj_font_width(fonts, 0, 16, text.as_ptr().cast(), 4));
            assert_eq!(taaj_fonts_has_family(fonts, SANS), 0);
            assert_eq!(taaj_fonts_has_family(core::ptr::null(), 0), 0);
            taaj_fonts_free(fonts);
        }
    }

    #[test]
    fn notes_through_c() {
        let (mut fonts, _) = with_disk(0, &["NotoSansThai-Regular.ttf"]);
        fonts.glyph('ก', 16, 0);
        unsafe {
            let note = taaj_fonts_note(&mut fonts);
            assert_eq!(CStr::from_ptr(note).to_str().unwrap(), "font NotoSansThai-Regular.ttf loaded");
            assert!(taaj_fonts_note(&mut fonts).is_null());
        }
        // At most NOTES_MAX kept: the oldest go.
        let mut many = TaajFonts::new(0);
        for n in 0..NOTES_MAX + 5 {
            many.say(std::format!("{n}"));
        }
        assert_eq!(many.next_note().as_deref(), Some("5"));
    }

    #[test]
    fn the_cache_is_bounded() {
        assert_eq!(cache_bound(0), CACHE_DEFAULT);
        assert_eq!(cache_bound(1), CACHE_MIN);
        assert_eq!(cache_bound(CACHE_MIN - 1), CACHE_MIN);
        assert_eq!(cache_bound(CACHE_MIN), CACHE_MIN);
        assert_eq!(cache_bound(CACHE_MIN + 1), CACHE_MIN + 1);
        assert_eq!(cache_bound(CACHE_MAX), CACHE_MAX);
        assert_eq!(cache_bound(CACHE_MAX + 1), CACHE_MAX);
        assert_eq!(cache_bound(usize::MAX), CACHE_MAX);
        let mut fonts = TaajFonts::new(1);
        assert_eq!(fonts.bound(), CACHE_MIN);
        let text = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut unbounded = TaajFonts::new(CACHE_MAX);
        for size in [80, 120, 160] {
            let w = width(&mut fonts, text.as_bytes(), size, 0);
            assert_eq!(w, width(&mut unbounded, text.as_bytes(), size, 0), "the same widths, kept or not");
            let (bytes, count) = fonts.cached();
            assert!(bytes <= CACHE_MIN, "{bytes} bytes kept");
            assert!(count < text.len(), "some went: {count} kept");
            // What is kept adds up.
            let sum: usize = fonts.kept.values().map(|k| k.glyph.coverage.len() + ENTRY_COST).sum();
            assert_eq!(sum, bytes);
            assert_eq!(fonts.order.len(), fonts.kept.len());
            assert_eq!(unsafe { taaj_fonts_cached(&fonts) }, bytes);
            consistent(&mut fonts, text, size, 0);
        }
        // One glyph bigger than the bound is kept alone, and drawn.
        let mut cjk = TaajFonts::new(1);
        cjk.glyph('a', 16, 0);
        let big = cjk.glyph('█', SIZE_MAX, BOLD | ITALIC).clone();
        assert!(big.coverage.len() > CACHE_MIN, "{} bytes", big.coverage.len());
        assert_eq!(cjk.cached(), (big.coverage.len() + ENTRY_COST, 1));
        assert_eq!(cjk.glyph('a', 16, 0).advance, fonts.glyph('a', 16, 0).advance);
        assert_eq!(cjk.cached().1, 1, "the big one went for the next");
        // The least recently used go first: one used again stays.
        let mut lru = TaajFonts::new(1);
        lru.glyph('A', 120, 0);
        for c in "BCDEFGHIJKLMNOPQRSTUVWXYZ".chars() {
            lru.glyph('A', 120, 0);
            lru.glyph(c, 120, 0);
        }
        assert!(lru.kept.contains_key(&('A' as u32, 120, 0)));
        assert_eq!(lru.draws(), 26, "A drawn once: kept as it was used");
        assert!(!lru.kept.contains_key(&('B' as u32, 120, 0)));
        assert!(lru.cached().0 <= CACHE_MIN);
    }

    #[test]
    fn at_most_fonts_max_fonts() {
        let mut fonts = TaajFonts::new(0);
        let map = map_of(embedded::SANS);
        let mut taken = 0;
        while fonts.offer(String::from("x.ttf"), 0, map.clone()) {
            taken += 1;
            assert!(taken <= FONTS_MAX);
        }
        assert_eq!(taken, FONTS_MAX - 2);
        assert_eq!(fonts.counts(), (2, FONTS_MAX - 2));
        assert!(!fonts.add(0, embedded::SANS.to_vec()));
        let mut added = TaajFonts::new(0);
        assert!(added.add(0, embedded::SANS.to_vec()));
        assert_eq!(added.counts(), (3, 0));
        assert!(!added.add(0, vec![0; FILE_MAX + 1]));
        // A real font made longer than the most: refused for its size.
        let mut long = embedded::SANS.to_vec();
        long.resize(FILE_MAX + 1, 0);
        assert!(Font::parse(&long).is_some());
        assert!(!added.add(0, long));
        assert_eq!(added.counts(), (3, 0));
    }

    #[test]
    fn made_styles() {
        let g = Glyph { width: 2, height: 2, left: 1, top: 2, advance: 3, coverage: vec![255, 0, 0, 128], subpixel: false };
        let b = embolden(&g, 2);
        assert_eq!((b.width, b.height, b.left, b.top, b.advance), (4, 2, 1, 2, 5));
        assert_eq!(b.coverage, [255, 255, 255, 0, 0, 128, 128, 128]);
        let empty = Glyph { advance: 4, ..Glyph::default() };
        assert_eq!(embolden(&empty, 1).advance, 5);
        assert_eq!(slant(&empty), empty);
        // Rows 1.5 and 0.5 above the baseline: moved 0.3 and 0.1 right.
        let s = slant(&g);
        assert_eq!((s.width, s.left, s.advance), (3, 1, 3));
        assert_eq!(s.coverage, [179, 77, 0, 0, 115, 13]);
        // A glyph below the baseline moves left there.
        let low = Glyph { top: -5, ..g.clone() };
        let s = slant(&low);
        assert_eq!(s.left, low.left - 2);
        // Ink is kept: the sums are as before, give or take rounding.
        let real = TaajFonts::new(0).glyph('M', 40, 0).clone();
        let before: u32 = real.coverage.iter().map(|&c| u32::from(c)).sum();
        let after: u32 = slant(&real).coverage.iter().map(|&c| u32::from(c)).sum();
        assert!(after.abs_diff(before) < before / 50, "{before} {after}");
        assert_eq!(bold_offset(1), 1);
        assert_eq!(bold_offset(31), 1);
        assert_eq!(bold_offset(32), 2);
        assert_eq!(bold_offset(256), 16);
    }

    #[test]
    fn the_missing_box() {
        let b = missing_box(20);
        assert_eq!((b.width, b.height, b.left, b.top, b.advance), (10, 14, 2, 14, 14));
        assert_eq!(b.coverage[0], 255);
        assert_eq!(b.coverage[(5 * 10 + 5) as usize], 0, "hollow");
        assert_eq!(b.coverage.len(), 140);
        let tiny = missing_box(1);
        assert_eq!((tiny.width, tiny.height, tiny.advance), (3, 3, 5));
        let huge = missing_box(SIZE_MAX);
        assert_eq!(huge.coverage.len(), (huge.width * huge.height) as usize);
    }
}
