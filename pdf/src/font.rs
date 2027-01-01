//! A page's fonts (ISO 32000-1, 9.5-9.10): which glyph each code draws,
//! how far it moves the pen, what character it is, and the glyph's
//! outline.
//!
//! - Simple fonts (Type1, MMType1, TrueType): one byte a code, an
//!   encoding (a base and `/Differences`), `/Widths`.
//! - Type0 (composite): codes by the CMap's code space (Identity-H/V, or
//!   an embedded CMap), CIDs, `/W` widths; CIDFontType2 (TrueType, with
//!   CIDToGIDMap) and CIDFontType0 (CFF).
//! - Type3: glyphs are content streams (`content` runs them).
//! - The programs: embedded TrueType (FontFile2; `ttf`) and CFF
//!   (FontFile3; `cff`). A font with neither - not embedded, or an
//!   embedded Type 1 (FontFile), which is not read yet - is drawn with a
//!   stand-in chosen by the descriptor's flags and the font's name:
//!   DejaVu Sans Mono for fixed pitch, DejaVu Serif for serif, DejaVu
//!   Sans otherwise, bold and italic where there is such a face. The
//!   PDF's widths still place every glyph.
//! - ToUnicode CMaps (9.10.3) for the text; the encodings' glyph names
//!   when there is none.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::cff::Cff;
use crate::document::Document;
use crate::math::Matrix;
use crate::names::{self, Base};
use crate::object::{Dict, Lexer, Object, Token};
use crate::raster::Segment;

/// The stand-in faces, by what they stand in for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Sans = 0,
    SansBold = 1,
    SansItalic = 2,
    SansBoldItalic = 3,
    Serif = 4,
    SerifBold = 5,
    Mono = 6,
}

pub const FACES: usize = 7;

/// The stand-in fonts' files: those handed to the renderer (from
/// /fonts/sans and /fonts/serif), and the two built into `ttf`.
#[derive(Clone, Copy)]
pub struct StandIns<'a> {
    pub faces: [Option<&'a [u8]>; FACES],
}

impl<'a> StandIns<'a> {
    /// Only the built-in DejaVu Sans Mono: `ttf::embedded::SANS` is a
    /// subset with none of the Latin letters (fonts/README.txt), so it
    /// stands in for nothing.
    pub fn built_in() -> StandIns<'static> {
        let mut faces = [None; FACES];
        faces[Face::Mono as usize] = Some(ttf::embedded::MONO);
        StandIns { faces }
    }

    /// The face for `want`, or the nearest there is: bold or italic
    /// lost first, then serif, then the built-in Sans Mono (a page of
    /// Helvetica drawn in it is wider, but it is read).
    pub fn file(&self, want: Face) -> &'a [u8] {
        let order: &[Face] = match want {
            Face::Sans => &[Face::Sans],
            Face::SansBold => &[Face::SansBold, Face::Sans],
            Face::SansItalic => &[Face::SansItalic, Face::Sans],
            Face::SansBoldItalic => &[Face::SansBoldItalic, Face::SansBold, Face::SansItalic, Face::Sans],
            Face::Serif => &[Face::Serif, Face::Sans],
            Face::SerifBold => &[Face::SerifBold, Face::Serif, Face::SansBold, Face::Sans],
            Face::Mono => &[Face::Mono],
        };
        order.iter().find_map(|&f| self.faces[f as usize]).unwrap_or(ttf::embedded::MONO)
    }
}

/// The face standing in for a font with these descriptor flags and
/// this base name (Courier, Times-Bold, ArialMT, ...).
pub fn stand_in_for(flags: u32, name: &[u8]) -> Face {
    let lower: Vec<u8> = name.iter().map(|b| b.to_ascii_lowercase()).collect();
    let has = |w: &[u8]| lower.windows(w.len()).any(|x| x == w);
    let fixed = flags & 1 != 0 || has(b"courier") || has(b"mono") || has(b"consol");
    let serif = (flags & 2 != 0 || has(b"times") || has(b"serif") || has(b"roman") || has(b"georgia") || has(b"garamond") || has(b"cambria") || has(b"minion")) && !has(b"sans");
    let bold = flags & (1 << 18) != 0 || has(b"bold") || has(b"black") || has(b"heavy") || has(b"semibold");
    let italic = flags & (1 << 6) != 0 || has(b"italic") || has(b"oblique");
    match (fixed, serif, bold, italic) {
        (true, ..) => Face::Mono,
        (false, true, true, _) => Face::SerifBold,
        (false, true, false, _) => Face::Serif,
        (false, false, true, true) => Face::SansBoldItalic,
        (false, false, true, false) => Face::SansBold,
        (false, false, false, true) => Face::SansItalic,
        _ => Face::Sans,
    }
}

/// A CMap: how a string's bytes are cut into codes, and (for an encoding
/// CMap) each code's CID; (for ToUnicode) each code's characters.
#[derive(Clone, Debug, Default)]
pub struct CMap {
    /// (bytes, low, high).
    space: Vec<(u8, u32, u32)>,
    /// (low, high, first CID), sorted by low.
    cids: Vec<(u32, u32, u32)>,
    /// One code's characters.
    chars: BTreeMap<u32, Vec<char>>,
    /// (low, high, the first's characters): the last character counts
    /// up along the range.
    ranges: Vec<(u32, u32, Vec<char>)>,
}

const CMAP_ENTRIES_MAX: usize = 200_000;

fn code_of(bytes: &[u8]) -> u32 {
    bytes.iter().take(4).fold(0u32, |v, &b| v << 8 | u32::from(b))
}

fn utf16(bytes: &[u8]) -> Vec<char> {
    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
    char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).take(16).collect()
}

impl CMap {
    /// A CMap stream's text, read for its code space, CIDs and
    /// characters - what PostScript the CMap is, is not run: only these
    /// sections are looked for.
    pub fn parse(text: &[u8]) -> CMap {
        let mut cmap = CMap::default();
        let mut lexer = Lexer::new(text, 0);
        let mut entries = 0usize;
        let mut operands: Vec<Object> = Vec::new();
        let mut section: &[u8] = b"";
        while let Some(token) = lexer.token() {
            if entries > CMAP_ENTRIES_MAX {
                break;
            }
            match token {
                Token::Keyword(k) if k.starts_with(b"begin") => {
                    section = match k {
                        b"begincodespacerange" => b"space",
                        b"begincidrange" => b"cidrange",
                        b"begincidchar" => b"cidchar",
                        b"beginbfchar" => b"bfchar",
                        b"beginbfrange" => b"bfrange",
                        _ => b"",
                    };
                    operands.clear();
                }
                Token::Keyword(k) if k.starts_with(b"end") => {
                    section = b"";
                    operands.clear();
                }
                Token::Keyword(_) => operands.clear(),
                t => {
                    let Ok(o) = lexer.object_from(t, 4) else { break };
                    operands.push(o);
                    let need = match section {
                        b"space" | b"cidchar" | b"bfchar" => 2,
                        b"cidrange" | b"bfrange" => 3,
                        _ => {
                            operands.clear();
                            continue;
                        }
                    };
                    if operands.len() < need {
                        continue;
                    }
                    entries += 1;
                    let ops = core::mem::take(&mut operands);
                    match section {
                        b"space" => {
                            if let (Some(lo), Some(hi)) = (ops[0].as_str(), ops[1].as_str()) {
                                if (1..=4).contains(&lo.len()) && lo.len() == hi.len() {
                                    cmap.space.push((lo.len() as u8, code_of(lo), code_of(hi)));
                                }
                            }
                        }
                        b"cidrange" => {
                            if let (Some(lo), Some(hi), Some(cid)) = (ops[0].as_str(), ops[1].as_str(), ops[2].as_int()) {
                                if cid >= 0 && code_of(lo) <= code_of(hi) {
                                    cmap.cids.push((code_of(lo), code_of(hi), cid.min(i64::from(u32::MAX)) as u32));
                                }
                            }
                        }
                        b"cidchar" => {
                            if let (Some(c), Some(cid)) = (ops[0].as_str(), ops[1].as_int()) {
                                if cid >= 0 {
                                    cmap.cids.push((code_of(c), code_of(c), cid.min(i64::from(u32::MAX)) as u32));
                                }
                            }
                        }
                        b"bfchar" => {
                            if let (Some(c), Some(dst)) = (ops[0].as_str(), ops[1].as_str()) {
                                cmap.chars.insert(code_of(c), utf16(dst));
                            }
                        }
                        b"bfrange" => {
                            let (Some(lo), Some(hi)) = (ops[0].as_str(), ops[1].as_str()) else { continue };
                            let (lo, hi) = (code_of(lo), code_of(hi));
                            if lo > hi {
                                continue;
                            }
                            match &ops[2] {
                                Object::Str(s) => cmap.ranges.push((lo, hi, utf16(s))),
                                Object::Array(a) => {
                                    for (i, d) in a.iter().enumerate().take((hi - lo) as usize + 1).take(65536) {
                                        if let Some(s) = d.as_str() {
                                            cmap.chars.insert(lo + i as u32, utf16(s));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        cmap.cids.sort_by_key(|c| c.0);
        cmap.ranges.sort_by_key(|r| r.0);
        cmap
    }

    /// The length of the code at the start of `bytes`, by the code
    /// space; `default` if it has none.
    pub fn code_length(&self, bytes: &[u8], default: usize) -> usize {
        if self.space.is_empty() {
            return default.min(bytes.len()).max(1);
        }
        for n in 1..=4u8 {
            if bytes.len() < n as usize {
                break;
            }
            let c = code_of(&bytes[..n as usize]);
            if self.space.iter().any(|&(len, lo, hi)| len == n && (lo..=hi).contains(&c)) {
                return n as usize;
            }
        }
        // Not in the code space: the shortest code's length (9.7.6.3).
        self.space.iter().map(|s| s.0 as usize).min().unwrap_or(1).min(bytes.len()).max(1)
    }

    pub fn cid(&self, code: u32) -> Option<u32> {
        let i = self.cids.partition_point(|c| c.0 <= code);
        self.cids[..i].iter().rev().take(64).find(|c| code <= c.1).and_then(|c| c.2.checked_add(code - c.0))
    }

    pub fn chars(&self, code: u32) -> Option<Vec<char>> {
        if let Some(c) = self.chars.get(&code) {
            return Some(c.clone());
        }
        let i = self.ranges.partition_point(|r| r.0 <= code);
        let r = self.ranges[..i].iter().rev().take(64).find(|r| code <= r.1)?;
        let mut out = r.2.clone();
        let last = out.pop()?;
        out.push((last as u32).checked_add(code - r.0).and_then(char::from_u32).unwrap_or('\u{FFFD}'));
        Some(out)
    }

    pub fn has_chars(&self) -> bool {
        !self.chars.is_empty() || !self.ranges.is_empty()
    }
}

/// A font program's bytes: decoded from the file, or a stand-in's.
#[derive(Clone)]
enum Bytes<'a> {
    Owned(Rc<[u8]>),
    Borrowed(&'a [u8]),
}

impl Bytes<'_> {
    /// The bytes this font holds of its own (an embedded program), not
    /// counting what it borrows.
    fn owned(&self) -> usize {
        match self {
            Bytes::Owned(b) => b.len(),
            Bytes::Borrowed(_) => 0,
        }
    }

    fn get(&self) -> &[u8] {
        match self {
            Bytes::Owned(b) => b,
            Bytes::Borrowed(b) => b,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Program {
    TrueType,
    Cff,
    /// A stand-in (TrueType): glyphs by character.
    StandIn,
}

/// What one code draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    /// A glyph of the font's program.
    Id(u16),
    /// Nothing (a space, or a code with no glyph).
    None,
}

/// A Type 3 font's glyphs: content streams.
pub struct Type3 {
    pub matrix: Matrix,
    pub procs: BTreeMap<u8, Object>,
    pub resources: Option<Object>,
}

/// A font, loaded.
pub struct Font<'a> {
    bytes: Bytes<'a>,
    program: Program,
    composite: bool,
    /// Simple fonts: each code's glyph and characters.
    simple_glyphs: Vec<Glyph>,
    simple_chars: Vec<Option<char>>,
    /// Simple fonts: each code's width (1000 to the text space unit;
    /// NaN: not given).
    simple_widths: Vec<f32>,
    missing_width: f32,
    /// Composite fonts.
    encoding: Option<CMap>,
    cid_widths: Vec<(u32, u32, f32)>,
    default_width: f32,
    cid_to_gid: Option<Vec<u16>>,
    /// A CID-keyed CFF font's charset, CID to glyph (read once).
    cff_cids: Option<BTreeMap<u16, u16>>,
    pub vertical: bool,
    to_unicode: Option<CMap>,
    /// Glyph space to text space (TrueType's 1/unitsPerEm, CFF's
    /// FontMatrix).
    units: Matrix,
    outlines: RefCell<BTreeMap<u16, Option<Rc<Vec<Segment>>>>>,
    /// The segments in `outlines`.
    outline_segments: core::cell::Cell<usize>,
    max_points: usize,
    pub type3: Option<Type3>,
}

const OUTLINES_MAX: usize = 4096;
/// The segments a font keeps made, in all (~28 bytes each: 1.8 MB): a
/// font's cache is let go whole past it, so a renderer holding many
/// fonts holds no more than this each.
const OUTLINE_SEGMENTS_MAX: usize = 65_536;

/// A `cmap` table's glyph for `code` in the subtable of (platform,
/// encoding): formats 0, 4, 6 and 12.
pub fn cmap_lookup(data: &[u8], platform: u16, encoding: u16, code: u32) -> Option<u16> {
    let u16_at = |at: usize| -> Option<u16> { Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?])) };
    let u32_at = |at: usize| -> Option<u32> { Some(u32::from_be_bytes([*data.get(at)?, *data.get(at + 1)?, *data.get(at + 2)?, *data.get(at + 3)?])) };
    let (cmap, _) = ttf::table_in(data, b"cmap")?;
    let count = u16_at(cmap + 2)? as usize;
    let sub = (0..count.min(64)).find_map(|n| {
        let r = cmap + 4 + 8 * n;
        (u16_at(r)? == platform && u16_at(r + 2)? == encoding).then(|| u32_at(r + 4)).flatten()
    })?;
    let at = cmap.checked_add(sub as usize)?;
    let glyph = match u16_at(at)? {
        0 => u16::from(*data.get(at + 6 + (code.min(255) as usize))?).min(if code > 255 { 0 } else { u16::MAX }),
        4 => {
            if code > 0xFFFF {
                return None;
            }
            let segments = (u16_at(at + 6)? / 2) as usize;
            let ends = at + 14;
            let starts = ends + 2 * segments + 2;
            let deltas = starts + 2 * segments;
            let offsets = deltas + 2 * segments;
            let s = (0..segments).find(|&s| u16_at(ends + 2 * s).is_some_and(|e| u32::from(e) >= code))?;
            let start = u32::from(u16_at(starts + 2 * s)?);
            if code < start {
                return None;
            }
            let delta = u16_at(deltas + 2 * s)?;
            let offset = u16_at(offsets + 2 * s)?;
            if offset == 0 {
                (code as u16).wrapping_add(delta)
            } else {
                let p = offsets + 2 * s + offset as usize + 2 * (code - start) as usize;
                let g = u16_at(p)?;
                if g == 0 {
                    0
                } else {
                    g.wrapping_add(delta)
                }
            }
        }
        6 => {
            let first = u32::from(u16_at(at + 6)?);
            let n = u32::from(u16_at(at + 8)?);
            if code < first || code >= first + n {
                return None;
            }
            u16_at(at + 10 + 2 * (code - first) as usize)?
        }
        12 => {
            let groups = u32_at(at + 12)? as usize;
            let g = (0..groups.min(100_000)).find_map(|i| {
                let p = at + 16 + 12 * i;
                let (s, e, g) = (u32_at(p)?, u32_at(p + 4)?, u32_at(p + 8)?);
                (s..=e).contains(&code).then(|| g.checked_add(code - s)).flatten()
            })?;
            u16::try_from(g).ok()?
        }
        _ => return None,
    };
    (glyph != 0).then_some(glyph)
}

/// A simple font's encoding: its base, and its differences' names.
fn simple_encoding(doc: &Document, dict: &Dict, symbolic: bool) -> (Base, Vec<Option<Rc<[u8]>>>) {
    let mut differences: Vec<Option<Rc<[u8]>>> = alloc::vec![None; 256];
    let encoding = doc.get_in(dict, b"Encoding");
    let base_of = |name: &[u8]| match name {
        b"WinAnsiEncoding" => Some(Base::WinAnsi),
        b"MacRomanEncoding" => Some(Base::MacRoman),
        b"StandardEncoding" => Some(Base::Standard),
        _ => None,
    };
    let default = if symbolic { Base::Builtin } else { Base::Standard };
    let base = match &encoding {
        Object::Name(n) => base_of(n).unwrap_or(default),
        Object::Dict(d) => {
            let base = d.get(b"BaseEncoding").and_then(Object::as_name).and_then(base_of).unwrap_or(default);
            if let Some(Object::Array(a)) = d.get(b"Differences").map(|o| doc.resolve(o).unwrap_or(Object::Null)) {
                let mut code = 0i64;
                for item in a.iter() {
                    match item {
                        Object::Int(c) => code = *c,
                        Object::Name(n) => {
                            if (0..256).contains(&code) {
                                differences[code as usize] = Some(n.clone());
                            }
                            code = code.saturating_add(1);
                        }
                        _ => {}
                    }
                }
            }
            base
        }
        _ => default,
    };
    (base, differences)
}

impl<'a> Font<'a> {
    /// Roughly what this font holds in memory: its embedded program and
    /// the outlines it has made (for the renderer's bound on its fonts).
    pub fn size(&self) -> usize {
        self.bytes.owned() + self.outline_segments.get() * core::mem::size_of::<Segment>()
    }

    /// The font `dict` (a page's resource), loaded; fonts it cannot read
    /// stand in with `stand_ins`.
    pub fn load(doc: &Document, dict: &Dict, stand_ins: &StandIns<'a>) -> Font<'a> {
        let subtype = doc.get_in(dict, b"Subtype");
        let base_name = doc.get_in(dict, b"BaseFont");
        let name: &[u8] = base_name.as_name().unwrap_or(b"");
        let mut font = Font {
            bytes: Bytes::Borrowed(stand_ins.file(Face::Sans)),
            program: Program::StandIn,
            composite: false,
            simple_glyphs: alloc::vec![Glyph::None; 256],
            simple_chars: alloc::vec![None; 256],
            simple_widths: alloc::vec![f32::NAN; 256],
            missing_width: f32::NAN,
            encoding: None,
            cid_widths: Vec::new(),
            default_width: 1000.0,
            cid_to_gid: None,
            cff_cids: None,
            vertical: false,
            to_unicode: None,
            units: Matrix([1.0 / 2048.0, 0.0, 0.0, 1.0 / 2048.0, 0.0, 0.0]),
            outlines: RefCell::new(BTreeMap::new()),
            outline_segments: core::cell::Cell::new(0),
            max_points: doc.limits.glyph_points,
            type3: None,
        };
        if let Object::Stream(s) = doc.get_in(dict, b"ToUnicode") {
            if let Ok(text) = doc.decode(&s) {
                font.to_unicode = Some(CMap::parse(&text));
            }
        }
        if subtype.is_name(b"Type0") {
            font.composite = true;
            font.load_composite(doc, dict, stand_ins);
        } else if subtype.is_name(b"Type3") {
            font.load_type3(doc, dict);
        } else {
            font.load_simple(doc, dict, name, stand_ins);
        }
        font
    }

    fn descriptor(doc: &Document, dict: &Dict) -> Dict {
        doc.get_in(dict, b"FontDescriptor").as_dict().cloned().unwrap_or_default()
    }

    /// The embedded program, if one this reads: TrueType or CFF.
    fn program_of(&mut self, doc: &Document, descriptor: &Dict) -> bool {
        for (key, program) in [(&b"FontFile2"[..], Program::TrueType), (b"FontFile3", Program::Cff)] {
            let Object::Stream(s) = doc.get_in(descriptor, key) else { continue };
            let Ok(bytes) = doc.decode(&s) else { continue };
            // FontFile3 /OpenType may hold TrueType outlines.
            let program = if program == Program::Cff && ttf::Font::parse_outlines(&bytes).is_some() { Program::TrueType } else { program };
            let ok = match program {
                Program::TrueType => ttf::Font::parse_outlines(&bytes).map(|f| {
                    self.units = Matrix([1.0 / f32::from(f.units_per_em), 0.0, 0.0, 1.0 / f32::from(f.units_per_em), 0.0, 0.0]);
                }),
                _ => Cff::parse(&bytes).map(|f| {
                    let m = f.matrix;
                    self.units = Matrix(m);
                }),
            };
            if ok.is_some() {
                self.bytes = Bytes::Owned(Rc::from(bytes));
                self.program = program;
                return true;
            }
        }
        false
    }

    fn use_stand_in(&mut self, face: &'a [u8]) {
        self.bytes = Bytes::Borrowed(face);
        self.program = Program::StandIn;
        if let Some(f) = ttf::Font::parse(face) {
            self.units = Matrix([1.0 / f32::from(f.units_per_em), 0.0, 0.0, 1.0 / f32::from(f.units_per_em), 0.0, 0.0]);
        }
    }

    fn load_simple(&mut self, doc: &Document, dict: &Dict, name: &[u8], stand_ins: &StandIns<'a>) {
        let descriptor = Font::descriptor(doc, dict);
        let flags = descriptor.get(b"Flags").and_then(Object::as_int).unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
        let symbolic = flags & 4 != 0 && flags & 32 == 0;
        // The widths.
        let first = doc.get_in(dict, b"FirstChar").as_int().unwrap_or(0);
        if let Object::Array(widths) = doc.get_in(dict, b"Widths") {
            for (i, w) in widths.iter().enumerate().take(256) {
                let code = first.saturating_add(i as i64);
                if (0..256).contains(&code) {
                    if let Some(w) = doc.resolve(w).ok().and_then(|w| w.as_f32()) {
                        self.simple_widths[code as usize] = w;
                    }
                }
            }
        }
        self.missing_width = descriptor.get(b"MissingWidth").and_then(Object::as_f32).unwrap_or(f32::NAN);
        let (base, differences) = simple_encoding(doc, dict, symbolic);
        // Each code's character: its name's, else the base encoding's.
        for code in 0..256usize {
            self.simple_chars[code] = match &differences[code] {
                Some(n) => names::unicode_of(n),
                None => names::decode(base, code as u8),
            };
        }
        let embedded = self.program_of(doc, &descriptor);
        if !embedded {
            self.use_stand_in(stand_ins.file(stand_in_for(flags, name)));
        }
        // The program read once for all 256 codes.
        let bytes = self.bytes.clone();
        let cff = if self.program == Program::Cff { Cff::parse(bytes.get()) } else { None };
        let truetype = if self.program == Program::StandIn { ttf::Font::parse(bytes.get()) } else { None };
        for code in 0..256usize {
            self.simple_glyphs[code] = self.simple_glyph(code as u8, base, differences[code].as_deref(), symbolic, cff.as_ref(), truetype.as_ref());
        }
        // Widths not given: the glyphs' own advances, worked out once.
        if matches!(self.program, Program::TrueType | Program::StandIn) && !(self.missing_width.is_finite() && self.missing_width > 0.0) {
            if let Some(f) = ttf::Font::parse_outlines(bytes.get()) {
                for code in 0..256usize {
                    if let (false, Glyph::Id(g)) = (self.simple_widths[code].is_finite(), self.simple_glyphs[code]) {
                        self.simple_widths[code] = f32::from(f.advance(g)) * 1000.0 / f32::from(f.units_per_em);
                    }
                }
            }
        }
        // A font with no ToUnicode and no encoding worth the name: the
        // CFF font's own glyph names say what the characters are.
        if let Some(cff) = cff {
            {
                for code in 0..256usize {
                    if self.simple_chars[code].is_none() || base == Base::Builtin {
                        if let Glyph::Id(g) = self.simple_glyphs[code] {
                            if let Some(c) = cff.glyph_name(g).and_then(names::unicode_of) {
                                self.simple_chars[code] = Some(c);
                            }
                        }
                    }
                }
            }
        }
    }

    fn simple_glyph(&self, code: u8, base: Base, difference: Option<&[u8]>, symbolic: bool, cff: Option<&Cff>, stand_in: Option<&ttf::Font>) -> Glyph {
        let data = self.bytes.get();
        let found = match self.program {
            Program::TrueType => {
                let unicode = self.simple_chars[code as usize];
                let c = u32::from(code);
                let by_30 = || [c, 0xF000 + c, 0xF100 + c, 0xF200 + c].into_iter().find_map(|k| cmap_lookup(data, 3, 0, k));
                let by_31 = || unicode.and_then(|u| cmap_lookup(data, 3, 1, u as u32).or_else(|| cmap_lookup(data, 0, 3, u as u32)));
                let by_10 = || cmap_lookup(data, 1, 0, c);
                let g = if symbolic || base == Base::Builtin { by_30().or_else(by_10).or_else(by_31) } else { by_31().or_else(by_10).or_else(by_30) };
                // A subset with no table at all: codes are glyphs.
                g.or_else(|| {
                    let font = ttf::Font::parse_outlines(data)?;
                    (ttf::table_in(data, b"cmap").is_none() && u16::from(code) < font.glyph_count()).then_some(u16::from(code))
                })
            }
            Program::Cff => {
                let Some(cff) = cff else { return Glyph::None };
                let name: Option<&[u8]> = match difference {
                    Some(n) => Some(n),
                    None => match base {
                        Base::Builtin => None,
                        Base::Standard => names::standard_name(code).map(str::as_bytes),
                        _ => self.simple_chars[code as usize].and_then(names::name_of).map(str::as_bytes),
                    },
                };
                name.and_then(|n| cff.glyph_by_name(n)).or_else(|| cff.glyph_by_code(code))
            }
            Program::StandIn => {
                let c = self.simple_chars[code as usize].or_else(|| (code >= 0x20).then_some(code as char));
                c.and_then(|c| stand_in?.glyph(c))
            }
        };
        found.map(Glyph::Id).unwrap_or(Glyph::None)
    }

    fn load_composite(&mut self, doc: &Document, dict: &Dict, stand_ins: &StandIns<'a>) {
        match doc.get_in(dict, b"Encoding") {
            Object::Name(n) => {
                self.vertical = n.ends_with(b"-V");
                // Identity-H/V: 2-byte codes, CID = code. Other named
                // CMaps are read as Identity too (not carried yet).
                self.encoding = None;
            }
            Object::Stream(s) => {
                if let Ok(text) = doc.decode(&s) {
                    let cmap = CMap::parse(&text);
                    self.vertical = s.dict.get(b"WMode").and_then(Object::as_int) == Some(1);
                    self.encoding = Some(cmap);
                }
            }
            _ => {}
        }
        let descendant = match doc.get_in(dict, b"DescendantFonts") {
            Object::Array(a) => a.first().and_then(|o| doc.resolve(o).ok()).and_then(|o| o.as_dict().cloned()).unwrap_or_default(),
            _ => Dict::default(),
        };
        self.default_width = doc.get_in(&descendant, b"DW").as_f32().unwrap_or(1000.0);
        if let Object::Array(w) = doc.get_in(&descendant, b"W") {
            let items: Vec<Object> = w.iter().map(|o| doc.resolve(o).unwrap_or(Object::Null)).collect();
            let mut i = 0;
            while i < items.len() && self.cid_widths.len() < 100_000 {
                let Some(first) = items[i].as_int() else { break };
                match items.get(i + 1) {
                    Some(Object::Array(ws)) => {
                        for (k, w) in ws.iter().enumerate() {
                            if let Some(w) = doc.resolve(w).ok().and_then(|w| w.as_f32()) {
                                let c = (first.max(0) as u64 + k as u64).min(u64::from(u32::MAX)) as u32;
                                self.cid_widths.push((c, c, w));
                            }
                        }
                        i += 2;
                    }
                    Some(last) => {
                        let (Some(last), Some(w)) = (last.as_int(), items.get(i + 2).and_then(Object::as_f32)) else { break };
                        if first >= 0 && last >= first {
                            self.cid_widths.push((first.min(u32::MAX as i64) as u32, last.min(u32::MAX as i64) as u32, w));
                        }
                        i += 3;
                    }
                    None => break,
                }
            }
        }
        self.cid_widths.sort_by_key(|w| w.0);
        let descriptor = Font::descriptor(doc, &descendant);
        if let Object::Stream(s) = doc.get_in(&descendant, b"CIDToGIDMap") {
            if let Ok(map) = doc.decode(&s) {
                self.cid_to_gid = Some(map.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).take(1 << 20).collect());
            }
        }
        let embedded = self.program_of(doc, &descriptor);
        if self.program == Program::Cff {
            if let Some(cff) = Cff::parse(self.bytes.get()) {
                self.cff_cids = Some((0..cff.glyph_count().min(65536) as u32).filter_map(|g| Some((cff.cid_of(g as u16)?, g as u16))).collect());
            }
        }
        if !embedded {
            let flags = descriptor.get(b"Flags").and_then(Object::as_int).unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32;
            let name = doc.get_in(dict, b"BaseFont");
            self.use_stand_in(stand_ins.file(stand_in_for(flags, name.as_name().unwrap_or(b""))));
        }
    }

    fn load_type3(&mut self, doc: &Document, dict: &Dict) {
        let matrix = match doc.get_in(dict, b"FontMatrix") {
            Object::Array(a) if a.len() == 6 => {
                let v: Vec<f32> = a.iter().filter_map(|o| doc.resolve(o).ok()?.as_f32()).collect();
                if v.len() == 6 {
                    Matrix([v[0], v[1], v[2], v[3], v[4], v[5]])
                } else {
                    Matrix([0.001, 0.0, 0.0, 0.001, 0.0, 0.0])
                }
            }
            _ => Matrix([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]),
        };
        if !matrix.is_finite() || matrix.inverse().is_none() {
            return;
        }
        let (_, differences) = simple_encoding(doc, dict, true);
        let procs = doc.get_in(dict, b"CharProcs");
        let mut map = BTreeMap::new();
        if let Some(procs) = procs.as_dict() {
            for (code, name) in differences.iter().enumerate() {
                if let Some(name) = name {
                    if let Some(p) = procs.get(name) {
                        map.insert(code as u8, p.clone());
                    }
                    self.simple_chars[code] = names::unicode_of(name);
                }
            }
        }
        let first = doc.get_in(dict, b"FirstChar").as_int().unwrap_or(0);
        if let Object::Array(widths) = doc.get_in(dict, b"Widths") {
            for (i, w) in widths.iter().enumerate().take(256) {
                let code = first.saturating_add(i as i64);
                if let (true, Some(w)) = ((0..256).contains(&code), doc.resolve(w).ok().and_then(|w| w.as_f32())) {
                    // In glyph space: to thousandths of text space.
                    self.simple_widths[code as usize] = w * matrix.0[0] * 1000.0;
                }
            }
        }
        self.type3 = Some(Type3 { matrix, procs: map, resources: dict.get(b"Resources").cloned() });
    }

    /// The codes in `bytes`: (code, its bytes' length).
    pub fn codes(&self, bytes: &[u8]) -> Vec<(u32, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            let n = if self.composite {
                match &self.encoding {
                    Some(cmap) => cmap.code_length(&bytes[i..], 2),
                    None => 2.min(bytes.len() - i),
                }
            } else {
                1
            };
            out.push((code_of(&bytes[i..i + n]), n));
            i += n;
        }
        out
    }

    fn cid(&self, code: u32) -> u32 {
        match &self.encoding {
            Some(cmap) => cmap.cid(code).unwrap_or(0),
            None => code,
        }
    }

    /// How far `code` moves the pen, in thousandths of the text space.
    pub fn width(&self, code: u32) -> f32 {
        if self.composite {
            let cid = self.cid(code);
            let i = self.cid_widths.partition_point(|w| w.0 <= cid);
            return self.cid_widths[..i].iter().rev().take(64).find(|w| cid <= w.1).map(|w| w.2).unwrap_or(self.default_width);
        }
        let w = self.simple_widths.get(code as usize).copied().unwrap_or(f32::NAN);
        if w.is_finite() {
            return w;
        }
        if self.missing_width.is_finite() && self.missing_width > 0.0 {
            return self.missing_width;
        }
        if self.type3.is_some() {
            return 0.0;
        }
        500.0
    }

    /// The glyph `code` draws.
    pub fn glyph(&self, code: u32) -> Glyph {
        if !self.composite {
            return self.simple_glyphs.get(code as usize).copied().unwrap_or(Glyph::None);
        }
        let cid = self.cid(code);
        let gid = match self.program {
            Program::TrueType => match &self.cid_to_gid {
                Some(map) => map.get(cid as usize).copied(),
                None => u16::try_from(cid).ok(),
            },
            Program::Cff => self.cff_cids.as_ref().and_then(|m| m.get(&u16::try_from(cid).ok()?).copied()),
            Program::StandIn => self.chars(code).first().and_then(|&c| ttf::Font::parse(self.bytes.get())?.glyph(c)),
        };
        match gid {
            Some(g) if g != 0 => Glyph::Id(g),
            _ => Glyph::None,
        }
    }

    /// What `code` stands for; empty if not known.
    pub fn chars(&self, code: u32) -> Vec<char> {
        if let Some(c) = self.to_unicode.as_ref().and_then(|t| t.chars(code)) {
            return c;
        }
        if !self.composite {
            return self.simple_chars.get(code as usize).copied().flatten().into_iter().collect();
        }
        Vec::new()
    }

    /// Whether the code is a single byte 32 (word spacing applies to it).
    pub fn is_space(&self, code: u32, length: usize) -> bool {
        code == 32 && length == 1
    }

    /// The glyph's outline in text space (one unit an em); None for none.
    pub fn outline(&self, glyph: u16) -> Option<Rc<Vec<Segment>>> {
        if let Some(o) = self.outlines.borrow().get(&glyph) {
            return o.clone();
        }
        let made = self.make_outline(glyph).map(Rc::new);
        let size = made.as_ref().map_or(0, |o| o.len());
        let mut cache = self.outlines.borrow_mut();
        if cache.len() >= OUTLINES_MAX || self.outline_segments.get() + size > OUTLINE_SEGMENTS_MAX {
            cache.clear();
            self.outline_segments.set(0);
        }
        cache.insert(glyph, made.clone());
        self.outline_segments.set(self.outline_segments.get() + size);
        made
    }

    fn make_outline(&self, glyph: u16) -> Option<Vec<Segment>> {
        let m = self.units;
        let data = self.bytes.get();
        let path = match self.program {
            Program::Cff => Cff::parse_outlines(data)?.outline(glyph, self.max_points)?,
            Program::TrueType | Program::StandIn => {
                let font = ttf::Font::parse_outlines(data)?;
                // Bounded as it is made, every part of a composite counted.
                let outline = font.outline_within(glyph, self.max_points)?;
                quadratic_to_path(&outline)
            }
        };
        Some(path.into_iter().map(|s| transform(&s, &m)).collect())
    }
}

fn transform(s: &Segment, m: &Matrix) -> Segment {
    let p = |x: f32, y: f32| m.apply(x, y);
    match *s {
        Segment::Move(x, y) => {
            let (x, y) = p(x, y);
            Segment::Move(x, y)
        }
        Segment::Line(x, y) => {
            let (x, y) = p(x, y);
            Segment::Line(x, y)
        }
        Segment::Curve(a, b, c, d, e, f) => {
            let ((a, b), (c, d), (e, f)) = (p(a, b), p(c, d), p(e, f));
            Segment::Curve(a, b, c, d, e, f)
        }
        Segment::Close => Segment::Close,
    }
}

/// TrueType's contours (quadratic, with implied on-curve points between
/// two off-curve ones) as a path of lines and cubics.
pub fn quadratic_to_path(outline: &ttf::Outline) -> Vec<Segment> {
    let mut out = Vec::new();
    for contour in &outline.contours {
        let n = contour.len();
        if n < 2 {
            continue;
        }
        // Start on an on-curve point, or between the first two.
        let start_index = contour.iter().position(|p| p.on);
        let (sx, sy, first) = match start_index {
            Some(i) => (contour[i].x, contour[i].y, i),
            None => ((contour[0].x + contour[1].x) / 2.0, (contour[0].y + contour[1].y) / 2.0, 0),
        };
        out.push(Segment::Move(sx, sy));
        let (mut cx, mut cy) = (sx, sy);
        let mut control: Option<(f32, f32)> = None;
        let quad = |out: &mut Vec<Segment>, (x0, y0): (f32, f32), (qx, qy): (f32, f32), (x1, y1): (f32, f32)| {
            out.push(Segment::Curve(x0 + 2.0 / 3.0 * (qx - x0), y0 + 2.0 / 3.0 * (qy - y0), x1 + 2.0 / 3.0 * (qx - x1), y1 + 2.0 / 3.0 * (qy - y1), x1, y1));
        };
        for k in 1..=n {
            let p = contour[(first + k) % n];
            match (p.on, control) {
                (true, None) => {
                    out.push(Segment::Line(p.x, p.y));
                    (cx, cy) = (p.x, p.y);
                }
                (true, Some(q)) => {
                    quad(&mut out, (cx, cy), q, (p.x, p.y));
                    (cx, cy) = (p.x, p.y);
                    control = None;
                }
                (false, None) => control = Some((p.x, p.y)),
                (false, Some(q)) => {
                    let mid = ((q.0 + p.x) / 2.0, (q.1 + p.y) / 2.0);
                    quad(&mut out, (cx, cy), q, mid);
                    (cx, cy) = mid;
                    control = Some((p.x, p.y));
                }
            }
        }
        if let Some(q) = control {
            quad(&mut out, (cx, cy), q, (sx, sy));
        }
        out.push(Segment::Close);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stand_ins_by_flags_and_name() {
        assert_eq!(stand_in_for(0, b"Helvetica"), Face::Sans);
        assert_eq!(stand_in_for(0, b"Helvetica-BoldOblique"), Face::SansBoldItalic);
        assert_eq!(stand_in_for(0, b"Times-Roman"), Face::Serif);
        assert_eq!(stand_in_for(0, b"Times-Bold"), Face::SerifBold);
        assert_eq!(stand_in_for(0, b"Courier"), Face::Mono);
        assert_eq!(stand_in_for(2, b"ABCDEF+Unknown"), Face::Serif);
        assert_eq!(stand_in_for(1, b"X"), Face::Mono);
        assert_eq!(stand_in_for(1 << 18, b"X"), Face::SansBold);
        assert_eq!(stand_in_for(0, b"DejaVuSans"), Face::Sans, "'sans' beats 'serif'-like words");
        let built = StandIns::built_in();
        assert_eq!(built.file(Face::SerifBold).len(), ttf::embedded::MONO.len(), "nothing but Mono built in");
        assert_eq!(built.file(Face::Mono).len(), ttf::embedded::MONO.len());
    }

    #[test]
    fn cmaps_code_spaces_cids_and_characters() {
        let text = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
            2 begincodespacerange <00> <80> <8140> <FFFF> endcodespacerange\n\
            1 begincidrange <8140> <817F> 100 endcidrange\n\
            2 beginbfchar <41> <0041> <42> <D83DDE00> endbfchar\n\
            1 beginbfrange <61> <63> <0061> endbfrange\n\
            1 beginbfrange <70> <71> [<0066006C> <0078>] endbfrange\n\
            endcmap CMapName currentdict /CMap defineresource pop end end";
        let cmap = CMap::parse(text);
        assert_eq!(cmap.code_length(b"\x41\x81", 2), 1);
        assert_eq!(cmap.code_length(b"\x81\x41", 2), 2);
        assert_eq!(cmap.cid(0x8142), Some(102));
        assert_eq!(cmap.cid(0x41), None);
        assert_eq!(cmap.chars(0x41), Some(alloc::vec!['A']));
        assert_eq!(cmap.chars(0x42), Some(alloc::vec!['😀']));
        assert_eq!(cmap.chars(0x62), Some(alloc::vec!['b']));
        assert_eq!(cmap.chars(0x70), Some(alloc::vec!['f', 'l']));
        assert_eq!(cmap.chars(0x71), Some(alloc::vec!['x']));
        assert_eq!(cmap.chars(0x64), None);
        // Garbage: no panic, nothing found.
        let junk = CMap::parse(b"begincodespacerange <> <FFFFFFFFFF> endcodespacerange beginbfrange <FF> <00> <0041> endbfrange beginbfchar ( [");
        assert_eq!(junk.code_length(b"\x01\x02", 2), 2);
    }

    #[test]
    fn truetype_outlines_become_paths_and_cmaps_are_read() {
        let font = ttf::Font::parse(ttf::embedded::MONO).unwrap();
        let o = font.outline(font.glyph('o').unwrap()).unwrap();
        let path = quadratic_to_path(&o);
        assert!(path.iter().any(|s| matches!(s, Segment::Curve(..))));
        assert_eq!(path.iter().filter(|s| matches!(s, Segment::Close)).count(), 2, "o has two contours");
        assert_eq!(cmap_lookup(ttf::embedded::MONO, 3, 1, 'o' as u32), font.glyph('o'));
        assert_eq!(cmap_lookup(ttf::embedded::MONO, 7, 7, 'o' as u32), None);
    }
}
