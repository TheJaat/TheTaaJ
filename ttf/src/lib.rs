//! TrueType fonts (K117): text for every language that writes left to
//! right, drawn at any size - from the font files themselves.
//!
//! - `Font`: a font file's tables, read where they lie in it (`head`,
//!   `maxp`, `cmap`, `loca`, `glyf`, `hhea`, `hmtx`): which glyph draws a
//!   character, how wide it is, and its outline - contours of straight
//!   lines and quadratic curves, a composite glyph's parts put together.
//! - `rasterise`: an outline filled at a size, each pixel's coverage
//!   0 to 255 - how much of its square the glyph covers, worked out
//!   exactly from the area under each edge (the accumulation method of
//!   Raph Levien's font-rs), so edges are smooth without sampling.
//!   `rasterise_with` (text-1, K231) draws small sizes better, as `Render`
//!   says: light hinting (the x-height and the capitals' height put on
//!   whole pixels, as FreeType's light hinting does - only up and down,
//!   so the letters keep their shapes and widths), stem darkening (the
//!   strokes made a little wider at small sizes, as FreeType and macOS
//!   do: blended in linear light, as `gfx` now does, thin dark strokes
//!   on a light ground would otherwise fade), and subpixel (LCD)
//!   rendering - three coverages a pixel, one for each of its red, green
//!   and blue stripes, FreeType's default filter over them; off unless
//!   asked for, as it suits only LCD screens - with RGB stripes, or BGR
//!   ones (`Render::bgr`, m8-small-1: the three given blue first).
//! - `Fonts`: several fonts, tried in order for each character - the
//!   first that has it draws it (a fallback); and the glyphs drawn kept,
//!   so a terminal full of text rasterises each character once a size.
//! - `embedded`: the fonts TheTaaJ carries, DejaVu Sans Mono and DejaVu
//!   Sans (`fonts/`, with their licence).
//! - `c` (the `c` feature, k235-fonts-1): the C names libc links in,
//!   taaj/font.h - text measured and drawn for C programs (NetSurf).
//!
//! Everything here is a function of bytes: tested on the host, against
//! the real fonts. A font file is not trusted: every read is checked,
//! and a table that points outside the file is a glyph that is not there,
//! never a panic.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

#[cfg(feature = "c")]
pub mod c;
pub mod embedded;
pub mod layout;
pub mod shape;

/// The largest size drawn, in pixels per em: bigger is refused (a
/// glyph's pixels are kept in memory).
pub const SIZE_MAX: u32 = 256;

/// The widest and highest glyph drawn, in ems at the size drawn: no
/// real glyph comes near it (the widest ligatures are a few ems).
pub const GLYPH_EMS: u32 = 8;

/// How deep composite glyphs may nest (a file that loops is refused).
const DEPTH_MAX: u32 = 8;

/// How many glyphs one outline may be made of, counting every part of
/// every composite (pdf-1's review): depth alone let a glyph naming
/// itself 1,000 times, 8 deep, ask for 1000^8 parts. Real composites
/// have a few parts each.
const PARTS_MAX: u32 = 256;

/// What an outline has taken so far: its parts and its points.
struct Count {
    parts: u32,
    points: usize,
    max_points: usize,
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]))
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    u16_at(data, at).map(|v| v as i16)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*data.get(at)?, *data.get(at + 1)?, *data.get(at + 2)?, *data.get(at + 3)?]))
}

/// The character map a font's `cmap` table (at `cmap` in `data`) is read
/// with: Unicode's full range (3, 10: format 12) if there is one, else
/// its first plane (3, 1 or 0, x: format 4). Where it is, and its format.
fn choose_cmap(data: &[u8], cmap: usize) -> Option<(usize, u16)> {
    let subtables = u16_at(data, cmap + 2)? as usize;
    let mut best: Option<(u8, usize, u16)> = None;
    for n in 0..subtables {
        let record = cmap + 4 + 8 * n;
        let (platform, encoding) = (u16_at(data, record)?, u16_at(data, record + 2)?);
        let at = cmap + u32_at(data, record + 4)? as usize;
        let format = u16_at(data, at)?;
        let rank = match (platform, encoding, format) {
            (3, 10, 12) | (0, 4, 12) | (0, 6, 12) => 3,
            (3, 1, 4) | (0, _, 4) => 2,
            _ => continue,
        };
        if best.is_none_or(|(r, _, _)| rank > r) {
            best = Some((rank, at, format));
        }
    }
    best.map(|(_, at, format)| (at, format))
}

/// The glyph of `c` in the character map at `at`, of `format`; glyph 0
/// (the missing box) is None.
fn cmap_glyph(data: &[u8], at: usize, format: u16, c: char) -> Option<u16> {
    let c = c as u32;
    let glyph = match format {
        4 => {
            if c > 0xFFFF {
                return None;
            }
            let segments = (u16_at(data, at + 6)? / 2) as usize;
            let ends = at + 14;
            let starts = ends + 2 * segments + 2;
            let deltas = starts + 2 * segments;
            let ranges = deltas + 2 * segments;
            // The first segment whose end is at or past c: the ends are
            // sorted, so a binary search (CJK's map has thousands).
            let (mut lo, mut hi) = (0usize, segments);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if u32::from(u16_at(data, ends + 2 * mid)?) < c {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let n = lo;
            if n >= segments {
                return None;
            }
            let start = u32::from(u16_at(data, starts + 2 * n)?);
            if c < start {
                return None;
            }
            let delta = u16_at(data, deltas + 2 * n)?;
            let range = u16_at(data, ranges + 2 * n)? as usize;
            if range == 0 {
                (c as u16).wrapping_add(delta)
            } else {
                let index = ranges + 2 * n + range + 2 * (c - start) as usize;
                match u16_at(data, index)? {
                    0 => 0,
                    g => g.wrapping_add(delta),
                }
            }
        }
        12 => {
            let groups = u32_at(data, at + 12)? as usize;
            let (mut lo, mut hi) = (0usize, groups);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if u32_at(data, at + 16 + 12 * mid + 4)? < c {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if lo >= groups {
                return None;
            }
            let group = at + 16 + 12 * lo;
            let start = u32_at(data, group)?;
            if c < start {
                return None;
            }
            u16::try_from(u32_at(data, group + 8)?.checked_add(c - start)?).ok()?
        }
        _ => return None,
    };
    (glyph != 0).then_some(glyph)
}

/// Where a font file's table `tag` is, from its first bytes (the table
/// directory: 12 bytes and 16 a table); None if it has none, or `head`
/// is too short to say.
pub fn table_in(head: &[u8], tag: &[u8; 4]) -> Option<(usize, usize)> {
    let tables = u16_at(head, 4)? as usize;
    (0..tables).find_map(|n| {
        let record = 12 + 16 * n;
        (head.get(record..record + 4)? == tag).then_some(())?;
        Some((u32_at(head, record + 8)? as usize, u32_at(head, record + 12)? as usize))
    })
}

/// How many bytes of a font file hold its table directory, from its
/// first 12.
pub fn directory_size(first: &[u8]) -> Option<usize> {
    Some(12 + 16 * u16_at(first, 4)? as usize)
}

/// A font's character map alone, read from its file without the rest:
/// what a program keeps of a font on the disk it has not loaded, to know
/// whether it has a character (K117).
#[derive(Clone)]
pub struct CharMap {
    table: Vec<u8>,
    at: usize,
    format: u16,
}

impl CharMap {
    /// From the bytes of a `cmap` table; None if it has no Unicode map
    /// this reads.
    pub fn new(table: Vec<u8>) -> Option<CharMap> {
        let (at, format) = choose_cmap(&table, 0)?;
        Some(CharMap { table, at, format })
    }

    /// Whether the font has `c`.
    pub fn has(&self, c: char) -> bool {
        cmap_glyph(&self.table, self.at, self.format, c).is_some()
    }
}

/// A point of an outline, in font units, and whether it is on the curve
/// (else a quadratic curve's control point).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub on: bool,
}

/// A glyph's outline: its contours, each closed.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Outline {
    pub contours: Vec<Vec<Point>>,
}

/// One font file, its tables found.
#[derive(Clone, Copy)]
pub struct Font<'a> {
    data: &'a [u8],
    glyf: usize,
    glyf_end: usize,
    loca: usize,
    loca_long: bool,
    hmtx: usize,
    long_metrics: u16,
    glyphs: u16,
    /// The character map used: where, and its format (4 or 12).
    cmap: usize,
    cmap_format: u16,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    /// OS/2's typographic ascender and descender, or hhea's if it has
    /// none: the box a line of it is meant to fit (K117: a font from the
    /// disk is sized to put it in a cell).
    pub typo_ascender: i16,
    pub typo_descender: i16,
    /// The tops of 'x', 'o' and 'H' (font units): what light hinting
    /// puts on whole pixels - the round letters' overshoot fitted, the
    /// flat tops then rounded (0 if the font has not the letter).
    pub x_height: f32,
    pub x_overshoot: f32,
    pub cap_height: f32,
    /// The layout tables, if it has them (K117's shaping).
    gdef: Option<usize>,
    gsub: Option<usize>,
    gpos: Option<usize>,
}

impl<'a> Font<'a> {
    /// The font in `data`; None if it is not a TrueType font this reads
    /// (an outline font with `glyf`, a Unicode character map).
    pub fn parse(data: &'a [u8]) -> Option<Font<'a>> {
        Font::parse_with(data, true)
    }

    /// The font in `data` for its outlines and advances only (pdf-1): a
    /// font embedded in a PDF is often a subset with no Unicode character
    /// map, or none at all - its glyphs are chosen by number, or by the
    /// PDF's own encodings (the `pdf` crate reads any `cmap` itself).
    /// `glyph` then finds nothing; `outline` and `advance` work as for
    /// `parse`.
    pub fn parse_outlines(data: &'a [u8]) -> Option<Font<'a>> {
        Font::parse_with(data, false)
    }

    fn parse_with(data: &'a [u8], unicode: bool) -> Option<Font<'a>> {
        let version = u32_at(data, 0)?;
        if version != 0x0001_0000 && version != 0x7472_7565 {
            return None; // not TrueType outlines ('OTTO' is CFF)
        }
        let tables = u16_at(data, 4)? as usize;
        let table = |tag: &[u8; 4]| -> Option<(usize, usize)> {
            (0..tables).find_map(|n| {
                let record = 12 + 16 * n;
                (data.get(record..record + 4)? == tag).then_some(())?;
                let offset = u32_at(data, record + 8)? as usize;
                let length = u32_at(data, record + 12)? as usize;
                (offset.checked_add(length)? <= data.len()).then_some((offset, length))
            })
        };
        let (head, _) = table(b"head")?;
        let (maxp, _) = table(b"maxp")?;
        let cmap = table(b"cmap").map(|(at, _)| at);
        let (loca, _) = table(b"loca")?;
        let (glyf, glyf_length) = table(b"glyf")?;
        let (hhea, _) = table(b"hhea")?;
        let (hmtx, _) = table(b"hmtx")?;
        let units_per_em = u16_at(data, head + 18)?;
        if units_per_em == 0 {
            return None;
        }
        let loca_long = i16_at(data, head + 50)? != 0;
        let glyphs = u16_at(data, maxp + 4)?;
        // Format 0 is none this reads: `glyph` finds nothing.
        let (cmap, cmap_format) = match cmap.and_then(|cmap| choose_cmap(data, cmap)) {
            Some(found) => found,
            None if !unicode => (0, 0),
            None => return None,
        };
        let mut font = Font {
            data,
            glyf,
            glyf_end: glyf + glyf_length,
            loca,
            loca_long,
            hmtx,
            long_metrics: u16_at(data, hhea + 34)?,
            glyphs,
            cmap,
            cmap_format,
            units_per_em,
            ascender: i16_at(data, hhea + 4)?,
            descender: i16_at(data, hhea + 6)?,
            line_gap: i16_at(data, hhea + 8)?,
            typo_ascender: table(b"OS/2").and_then(|(at, _)| i16_at(data, at + 68)).unwrap_or(i16_at(data, hhea + 4)?),
            typo_descender: table(b"OS/2").and_then(|(at, _)| i16_at(data, at + 70)).unwrap_or(i16_at(data, hhea + 6)?),
            gdef: table(b"GDEF").map(|(at, _)| at),
            gsub: table(b"GSUB").map(|(at, _)| at),
            gpos: table(b"GPOS").map(|(at, _)| at),
            x_height: 0.0,
            x_overshoot: 0.0,
            cap_height: 0.0,
        };
        let top = |c: char| font.glyph(c).and_then(|g| font.outline(g)).and_then(|o| o.contours.iter().flatten().map(|p| p.y).reduce(f32::max)).unwrap_or(0.0);
        let (x_height, x_overshoot, cap_height) = (top('x'), top('o'), top('H'));
        font.x_height = x_height;
        font.x_overshoot = x_overshoot.max(x_height);
        font.cap_height = cap_height;
        Some(font)
    }

    /// Its layout tables (GDEF, GSUB, GPOS): what shapes text.
    pub fn layout(&self) -> layout::Layout<'a> {
        layout::Layout::new(self.data, self.gdef, self.gsub, self.gpos)
    }

    /// How many glyphs it has.
    pub fn glyph_count(&self) -> u16 {
        self.glyphs
    }

    /// The glyph that draws `c`; None if the font has none (glyph 0, the
    /// "missing" box, is not taken as one).
    pub fn glyph(&self, c: char) -> Option<u16> {
        cmap_glyph(self.data, self.cmap, self.cmap_format, c)
    }

    /// How far the pen moves after `glyph`, in font units.
    pub fn advance(&self, glyph: u16) -> u16 {
        let n = glyph.min(self.long_metrics.saturating_sub(1)) as usize;
        u16_at(self.data, self.hmtx + 4 * n).unwrap_or(0)
    }

    /// Where `glyph`'s data lies in `glyf`; None for an empty glyph (a
    /// space) or one outside the table.
    fn glyph_data(&self, glyph: u16) -> Option<&'a [u8]> {
        if glyph >= self.glyphs {
            return None;
        }
        let n = glyph as usize;
        let (start, end) = if self.loca_long {
            (u32_at(self.data, self.loca + 4 * n)? as usize, u32_at(self.data, self.loca + 4 * n + 4)? as usize)
        } else {
            (2 * u16_at(self.data, self.loca + 2 * n)? as usize, 2 * u16_at(self.data, self.loca + 2 * n + 2)? as usize)
        };
        let (start, end) = (self.glyf.checked_add(start)?, self.glyf.checked_add(end)?);
        (start < end && end <= self.glyf_end).then(|| &self.data[start..end])
    }

    /// `glyph`'s outline, in font units; an empty one for a glyph with
    /// nothing to draw. None if its data is broken.
    pub fn outline(&self, glyph: u16) -> Option<Outline> {
        self.outline_within(glyph, usize::MAX)
    }

    /// `outline`, None if it has more than `max_points` points in all,
    /// counting every part of a composite - stopped before they are made
    /// (pdf-1's review, round 2: 256 parts of 65,535 points each is ~200
    /// MB of points, from a glyph of a few kilobytes).
    pub fn outline_within(&self, glyph: u16, max_points: usize) -> Option<Outline> {
        let mut outline = Outline::default();
        let mut count = Count { parts: 0, points: 0, max_points };
        self.add_glyph(glyph, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut outline, 0, &mut count)?;
        Some(outline)
    }

    /// Adds `glyph`'s contours, transformed by `m` ([a, b, c, d, e, f]:
    /// x' = a x + c y + e, y' = b x + d y + f), to `outline`.
    fn add_glyph(&self, glyph: u16, m: [f32; 6], outline: &mut Outline, depth: u32, count: &mut Count) -> Option<()> {
        count.parts += 1;
        if depth > DEPTH_MAX || count.parts > PARTS_MAX {
            return None;
        }
        let Some(data) = self.glyph_data(glyph) else { return Some(()) };
        let contours = i16_at(data, 0)?;
        if contours >= 0 {
            return self.add_simple(data, contours as usize, m, outline, count);
        }
        // A composite: other glyphs, each moved, perhaps scaled.
        const WORDS: u16 = 0x0001;
        const XY_VALUES: u16 = 0x0002;
        const SCALE: u16 = 0x0008;
        const MORE: u16 = 0x0020;
        const XY_SCALE: u16 = 0x0040;
        const TWO_BY_TWO: u16 = 0x0080;
        let mut at = 10;
        loop {
            let flags = u16_at(data, at)?;
            let part = u16_at(data, at + 2)?;
            at += 4;
            let (dx, dy) = if flags & WORDS != 0 {
                at += 4;
                (f32::from(i16_at(data, at - 4)?), f32::from(i16_at(data, at - 2)?))
            } else {
                at += 2;
                (f32::from(*data.get(at - 2)? as i8), f32::from(*data.get(at - 1)? as i8))
            };
            // Matching points instead of offsets: rare, and not done -
            // the part is put where it is drawn, unmoved.
            let (dx, dy) = if flags & XY_VALUES != 0 { (dx, dy) } else { (0.0, 0.0) };
            let f2dot14 = |at: usize| i16_at(data, at).map(|v| f32::from(v) / 16384.0);
            let (a, b, c, d) = if flags & SCALE != 0 {
                at += 2;
                let s = f2dot14(at - 2)?;
                (s, 0.0, 0.0, s)
            } else if flags & XY_SCALE != 0 {
                at += 4;
                (f2dot14(at - 4)?, 0.0, 0.0, f2dot14(at - 2)?)
            } else if flags & TWO_BY_TWO != 0 {
                at += 8;
                (f2dot14(at - 8)?, f2dot14(at - 6)?, f2dot14(at - 4)?, f2dot14(at - 2)?)
            } else {
                (1.0, 0.0, 0.0, 1.0)
            };
            // The part's transform, then the whole's.
            let part_m = [
                m[0] * a + m[2] * b,
                m[1] * a + m[3] * b,
                m[0] * c + m[2] * d,
                m[1] * c + m[3] * d,
                m[0] * dx + m[2] * dy + m[4],
                m[1] * dx + m[3] * dy + m[5],
            ];
            self.add_glyph(part, part_m, outline, depth + 1, count)?;
            if flags & MORE == 0 {
                return Some(());
            }
        }
    }

    fn add_simple(&self, data: &[u8], contours: usize, m: [f32; 6], outline: &mut Outline, count: &mut Count) -> Option<()> {
        let mut ends = Vec::with_capacity(contours);
        for n in 0..contours {
            ends.push(u16_at(data, 10 + 2 * n)? as usize);
        }
        let points = match ends.last() {
            Some(&last) => last + 1,
            None => return Some(()),
        };
        count.points = count.points.saturating_add(points);
        if count.points > count.max_points {
            return None;
        }
        let instructions = u16_at(data, 10 + 2 * contours)? as usize;
        let mut at = 12 + 2 * contours + instructions;
        // The flags, with their repeats.
        const ON: u8 = 0x01;
        const X_SHORT: u8 = 0x02;
        const Y_SHORT: u8 = 0x04;
        const REPEAT: u8 = 0x08;
        const X_SAME: u8 = 0x10;
        const Y_SAME: u8 = 0x20;
        let mut flags = Vec::with_capacity(points);
        while flags.len() < points {
            let flag = *data.get(at)?;
            at += 1;
            flags.push(flag);
            if flag & REPEAT != 0 {
                let times = *data.get(at)?;
                at += 1;
                for _ in 0..times {
                    flags.push(flag);
                }
            }
        }
        flags.truncate(points);
        // The coordinates: each a change from the one before.
        let mut read = |short: u8, same: u8| -> Option<Vec<i32>> {
            let mut values = Vec::with_capacity(points);
            let mut value = 0i32;
            for &flag in &flags {
                if flag & short != 0 {
                    let delta = i32::from(*data.get(at)?);
                    at += 1;
                    value += if flag & same != 0 { delta } else { -delta };
                } else if flag & same == 0 {
                    value += i32::from(i16_at(data, at)?);
                    at += 2;
                }
                values.push(value);
            }
            Some(values)
        };
        let xs = read(X_SHORT, X_SAME)?;
        let ys = read(Y_SHORT, Y_SAME)?;
        let mut start = 0;
        for &end in &ends {
            if end < start || end >= points {
                return None;
            }
            let contour = (start..=end)
                .map(|n| {
                    let (x, y) = (xs[n] as f32, ys[n] as f32);
                    Point { x: m[0] * x + m[2] * y + m[4], y: m[1] * x + m[3] * y + m[5], on: flags[n] & ON != 0 }
                })
                .collect();
            outline.contours.push(contour);
            start = end + 1;
        }
        Some(())
    }
}

/// A glyph drawn: `width` x `height` coverage values, row by row from the
/// top, 0 (none) to 255 (all); its top-left corner `left` pixels right of
/// the pen and `top` pixels above the baseline. `advance`: how far the
/// pen moves after it, in pixels (rounded).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Glyph {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub advance: u32,
    pub coverage: Vec<u8>,
    /// Subpixel (`Render::subpixel`): three coverages a pixel, red,
    /// green, blue - left to right on an RGB screen, right to left on a
    /// BGR one (`Render::bgr`) - `coverage` is 3 x `width` x `height`.
    pub subpixel: bool,
}

/// How a glyph is drawn (text-1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Render {
    /// The x-height and the capitals' height put on whole pixels.
    pub hinting: bool,
    /// Strokes widened at small sizes (`darkening`).
    pub darken: bool,
    /// Three coverages a pixel, for an LCD's stripes.
    pub subpixel: bool,
    /// With `subpixel`: the stripes blue, green, red from the left (a
    /// BGR panel, or an RGB one upside down), not red, green, blue -
    /// each pixel's three are still given red first, the one on its
    /// right edge now. Nothing without `subpixel`.
    pub bgr: bool,
}

impl Render {
    /// The outline as it is: what `rasterise` draws.
    pub const PLAIN: Render = Render { hinting: false, darken: false, subpixel: false, bgr: false };
    /// What the desktop draws with: hinted and darkened, no subpixels.
    pub const DEFAULT: Render = Render { hinting: true, darken: true, subpixel: false, bgr: false };
}

impl Default for Render {
    fn default() -> Render {
        Render::DEFAULT
    }
}

/// How much wider strokes are drawn at `size` pixels per em, in pixels:
/// three tenths of a pixel at 9 and below, falling to nothing at 18 -
/// about what FreeType's stem darkening adds to a regular weight's
/// one-pixel stems at these sizes, and less than a bold's.
pub fn darkening(size: u32) -> f32 {
    let size = size as f32;
    ((18.0 - size) / 30.0).clamp(0.0, 0.3)
}

fn floor(x: f32) -> f32 {
    let i = x as i32 as f32;
    if i > x { i - 1.0 } else { i }
}

fn ceil(x: f32) -> f32 {
    -floor(-x)
}

fn abs(x: f32) -> f32 {
    if x < 0.0 { -x } else { x }
}

/// A square root without the standard library (no_std): the float's
/// exponent halved for a first guess, then Newton's steps - three are
/// within a float's precision for the lengths of an outline's edges.
fn sqrt(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut r = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..3 {
        r = 0.5 * (r + x / r);
    }
    r
}

/// `glyph` of `font` drawn `size` pixels per em, the outline as it is
/// (`Render::PLAIN`); None if the size is 0 or past SIZE_MAX, the
/// glyph's data is broken, or it is more than GLYPH_EMS ems across.
pub fn rasterise(font: &Font, glyph: u16, size: u32) -> Option<Glyph> {
    rasterise_with(font, glyph, size, Render::PLAIN)
}

/// Font units up and down to pixels, light hinting's way when asked, as
/// FreeType's autohinter does it (`af_latin_metrics_scale_dim`): the
/// small letters' height, with the round ones' overshoot ('o'), fitted
/// to whole pixels - rounded up from three eighths of a pixel (`(v + 40)
/// & ~63` in its 64ths: small letters are better a pixel taller than
/// squashed) - and the glyph scaled up or down by as much; then the flat
/// tops, the x-height and the capitals' height, each rounded to a pixel's
/// edge at that scale, what is between them stretched to fit, what is
/// above the capitals at the glyph's scale. For DejaVu Sans Mono at 9 to
/// 14 pixels, the heights FreeType gives, every one (text_quality.rs).
struct Vertical {
    scale: f32,
    hinting: bool,
    x_height: f32,
    x_pixels: f32,
    below_x: f32,
    cap_height: f32,
    cap_pixels: f32,
    below_cap: f32,
}

impl Vertical {
    fn new(font: &Font, scale: f32, hinting: bool) -> Vertical {
        let (x_height, cap_height) = (font.x_height, font.cap_height);
        let usable = x_height > 0.0 && cap_height > x_height;
        let shoot = font.x_overshoot * scale;
        // The glyph's own scale once the small letters are fitted.
        let fitted = if usable { scale * floor(shoot + 0.625).max(1.0) / shoot } else { scale };
        let x_pixels = floor(x_height * fitted + 0.5).max(1.0);
        let cap_pixels = floor(cap_height * fitted + 0.5).max(x_pixels + 1.0);
        Vertical {
            scale: if hinting && usable { fitted } else { scale },
            hinting: hinting && usable,
            x_height,
            x_pixels,
            below_x: fitted,
            cap_height,
            cap_pixels,
            below_cap: if usable { (cap_pixels - x_pixels) / (cap_height - x_height) } else { scale },
        }
    }

    fn map(&self, y: f32) -> f32 {
        if !self.hinting {
            return y * self.scale;
        }
        // A flat edge a little off a reference height (a quarter of a
        // pixel) is taken to be on it, as the autohinter's blue zones
        // take it: DejaVu's 'z' is 2 units above its 'x'.
        let fuzz = 0.25 / self.scale;
        let y = [0.0, self.x_height, self.cap_height].into_iter().find(|r| abs(y - r) <= fuzz).unwrap_or(y);
        if y <= self.x_height {
            y * self.below_x
        } else if y <= self.cap_height {
            self.x_pixels + (y - self.x_height) * self.below_cap
        } else {
            self.cap_pixels + (y - self.cap_height) * self.scale
        }
    }
}

/// The contours (in pixels, y up) made `amount` pixels wider, half on
/// each side, sideways only (FreeType's `FT_Outline_EmboldenXY` with no
/// height): each point moved out along its two edges' normals, so a
/// stroke widens and what light hinting put on whole pixels up and down
/// stays there.
fn embolden(contours: &mut [Vec<Point>], amount: f32) {
    // Which way round the outline goes (its area's sign, y up): outward
    // is left of the way a clockwise contour goes, right of the other.
    let mut area = 0.0;
    for contour in contours.iter() {
        for (n, p) in contour.iter().enumerate() {
            let q = &contour[(n + 1) % contour.len()];
            area += p.x * q.y - q.x * p.y;
        }
    }
    let clockwise = area < 0.0;
    let half = amount / 2.0;
    for contour in contours.iter_mut() {
        let n = contour.len();
        if n < 3 {
            continue;
        }
        let original = contour.clone();
        let distinct = |from: usize, step: isize| -> Option<(f32, f32)> {
            let here = original[from];
            (1..n).find_map(|k| {
                let other = original[((from as isize + step * k as isize).rem_euclid(n as isize)) as usize];
                let (dx, dy) = (here.x - other.x, here.y - other.y);
                let length = sqrt(dx * dx + dy * dy);
                (length > 1e-4).then(|| (-step as f32 * dx / length, -step as f32 * dy / length))
            })
        };
        for i in 0..n {
            let (Some(incoming), Some(outgoing)) = (distinct(i, -1), distinct(i, 1)) else { continue };
            let outward = |(dx, dy): (f32, f32)| if clockwise { (-dy, dx) } else { (dy, -dx) };
            let (a, b) = (outward(incoming), outward(outgoing));
            // The miter: the sum of the normals over 1 + their dot, so a
            // corner's two sides both move by `half`; a needle-sharp one
            // is held to twice that.
            let d = (1.0 + a.0 * b.0 + a.1 * b.1).max(0.5);
            contour[i].x += (a.0 + b.0) / d * half;
        }
    }
}

/// FreeType's default LCD filter (`FT_LCD_FILTER_DEFAULT`): five taps
/// over the subpixels, in 256ths - colour fringes softened, the sum one.
const LCD_FILTER: [u32; 5] = [8, 77, 86, 77, 8];

/// `glyph` of `font` at `size` pixels per em, drawn as `render` says.
pub fn rasterise_with(font: &Font, glyph: u16, size: u32, render: Render) -> Option<Glyph> {
    if size == 0 || size > SIZE_MAX {
        return None;
    }
    let scale = size as f32 / f32::from(font.units_per_em);
    let outline = font.outline(glyph)?;
    let advance = (f32::from(font.advance(glyph)) * scale + 0.5) as u32;
    // Into pixels, y up: hinted and widened if asked.
    let vertical = Vertical::new(font, scale, render.hinting);
    let mut contours: Vec<Vec<Point>> = outline.contours.iter().map(|c| c.iter().map(|p| Point { x: p.x * scale, y: vertical.map(p.y), on: p.on }).collect()).collect();
    let amount = if render.darken { darkening(size) } else { 0.0 };
    if amount > 0.0 {
        embolden(&mut contours, amount);
    }
    // The bounds, from the points (a curve stays inside its points).
    let mut bounds: Option<(f32, f32, f32, f32)> = None;
    for point in contours.iter().flatten() {
        let (x, y) = (point.x, point.y);
        bounds = Some(match bounds {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    }
    let Some((x0, y0, x1, y1)) = bounds else {
        return Some(Glyph { advance, subpixel: render.subpixel, ..Glyph::default() });
    };
    // Hinted edges are on whole pixels, give or take a float's error: not
    // a row of nothing above them (a hundredth of a pixel is nothing).
    let slack = if render.hinting { 0.01 } else { 0.0 };
    let (mut left, bottom, mut right, top) = (floor(x0 + slack) as i32, floor(y0 + slack) as i32, ceil(x1 - slack) as i32, ceil(y1 - slack) as i32);
    if render.subpixel {
        // The filter spreads each subpixel two to either side: a pixel
        // more each side holds it.
        left -= 1;
        right += 1;
    }
    let width = (right - left).max(1) as u32;
    let height = (top - bottom).max(1) as u32;
    // A glyph more than GLYPH_EMS ems across or high is not drawn: its
    // pixels are kept in memory, and a font whose unitsPerEm is small and
    // whose points are far apart would ask for gigabytes (fuzz-more-1).
    let side_max = GLYPH_EMS * size + 2;
    if width > side_max || height > side_max {
        return None;
    }
    let across = if render.subpixel { 3 } else { 1 };
    let mut raster = Raster::new(width as usize * across, height as usize);
    // Pixels to the bitmap: y down, from its top-left corner; three
    // columns a pixel for subpixels.
    let place = |p: &Point| ((p.x - left as f32) * across as f32, top as f32 - p.y);
    for contour in &contours {
        raster.contour(contour, &place);
    }
    let mut coverage = raster.coverage();
    if render.subpixel {
        let row = width as usize * 3;
        let mut filtered = vec![0u8; coverage.len()];
        for (from, to) in coverage.chunks(row).zip(filtered.chunks_mut(row)) {
            for (i, out) in to.iter_mut().enumerate() {
                let mut sum = 0;
                for (k, weight) in LCD_FILTER.iter().enumerate() {
                    if let Some(&c) = (i + k).checked_sub(2).and_then(|j| from.get(j)) {
                        sum += weight * u32::from(c);
                    }
                }
                *out = ((sum + 128) >> 8).min(255) as u8;
            }
        }
        coverage = filtered;
        // A BGR screen's stripes the other way round: the filter is
        // symmetric, so the left stripe's coverage is the right one's.
        if render.bgr {
            for pixel in coverage.chunks_mut(3) {
                pixel.swap(0, 2);
            }
        }
    }
    Some(Glyph { width, height, left, top, advance, coverage, subpixel: render.subpixel })
}

/// The area each edge leaves under it, row by row; summed along a row,
/// the coverage (font-rs's accumulation buffer).
struct Raster {
    width: usize,
    height: usize,
    area: Vec<f32>,
}

impl Raster {
    fn new(width: usize, height: usize) -> Raster {
        Raster { width, height, area: vec![0.0; width * height + 4] }
    }

    /// A closed contour of on and off points: lines between on points,
    /// quadratic curves through off ones, an on point implied between
    /// two off points.
    fn contour(&mut self, points: &[Point], place: &impl Fn(&Point) -> (f32, f32)) {
        let n = points.len();
        if n < 2 {
            return;
        }
        let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        // Start on an on point - or, if there is none, between the first
        // two off points.
        let first_on = points.iter().position(|p| p.on);
        let (start, begin) = match first_on {
            Some(i) => (place(&points[i]), i),
            None => (mid(place(&points[0]), place(&points[1])), 0),
        };
        let mut pen = start;
        let mut control: Option<(f32, f32)> = None;
        for k in 1..=n {
            let point = &points[(begin + k) % n];
            let here = place(point);
            match (point.on, control) {
                (true, None) => {
                    self.line(pen, here);
                    pen = here;
                }
                (true, Some(c)) => {
                    self.curve(pen, c, here);
                    pen = here;
                    control = None;
                }
                (false, None) => control = Some(here),
                (false, Some(c)) => {
                    let between = mid(c, here);
                    self.curve(pen, c, between);
                    pen = between;
                    control = Some(here);
                }
            }
        }
        match control {
            Some(c) => self.curve(pen, c, start),
            None => self.line(pen, start),
        }
    }

    /// A quadratic curve, as lines: enough that none strays a tenth of a
    /// pixel from it.
    fn curve(&mut self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) {
        let (dx, dy) = (p0.0 - 2.0 * p1.0 + p2.0, p0.1 - 2.0 * p1.1 + p2.1);
        let deviation = (dx * dx + dy * dy) as u32;
        // Segments grow as the fourth root of the bend (font-rs). A bend
        // of a hostile font's size (u32::MAX, the cast's most) is the most
        // segments, not an overflow (fuzz-more-1).
        let segments = (1 + isqrt(isqrt(deviation.saturating_mul(16).saturating_add(1)))).min(64);
        let mut pen = p0;
        for i in 1..=segments {
            let t = i as f32 / segments as f32;
            let u = 1.0 - t;
            let next = (u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0, u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1);
            self.line(pen, next);
            pen = next;
        }
    }

    /// One straight edge: the area it leaves, in each pixel it crosses.
    fn line(&mut self, p0: (f32, f32), p1: (f32, f32)) {
        if p0.1 == p1.1 {
            return;
        }
        let (direction, p0, p1) = if p0.1 < p1.1 { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1.0 - p0.0) / (p1.1 - p0.1);
        let mut x = p0.0;
        let y_start = p0.1.max(0.0);
        if p0.1 < 0.0 {
            x -= p0.1 * dxdy;
        }
        let first = floor(y_start) as usize;
        let last = (ceil(p1.1) as usize).min(self.height);
        for y in first..last {
            let row = y * self.width;
            let dy = p1.1.min((y + 1) as f32) - p0.1.max(y as f32);
            let next = x + dxdy * dy;
            let d = dy * direction;
            let (x0, x1) = if x < next { (x, next) } else { (next, x) };
            let x0floor = floor(x0);
            let x0i = x0floor as i32;
            let x1ceil = ceil(x1);
            let x1i = x1ceil as i32;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x + next) - x0floor;
                self.add(row, x0i, d - d * xmf);
                self.add(row, x0i + 1, d * xmf);
            } else {
                let s = 1.0 / (x1 - x0);
                let x0f = x0 - x0floor;
                let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
                let x1f = x1 - x1ceil + 1.0;
                let am = 0.5 * s * x1f * x1f;
                self.add(row, x0i, d * a0);
                if x1i == x0i + 2 {
                    self.add(row, x0i + 1, d * (1.0 - a0 - am));
                } else {
                    let a1 = s * (1.5 - x0f);
                    self.add(row, x0i + 1, d * (a1 - a0));
                    for xi in x0i + 2..x1i - 1 {
                        self.add(row, xi, d * s);
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.add(row, x1i - 1, d * (1.0 - a2 - am));
                }
                self.add(row, x1i, d * am);
            }
            x = next;
        }
    }

    /// Adds to pixel `x` of the row starting at `row`; left of the
    /// bitmap counts at its first pixel, right of it at the next row's
    /// first (`coverage`).
    fn add(&mut self, row: usize, x: i32, value: f32) {
        let x = x.max(0) as usize;
        if x <= self.width {
            if let Some(cell) = self.area.get_mut(row + x) {
                *cell += value;
            }
        }
    }

    /// The sum runs on through the whole bitmap, not row by row: what an
    /// edge leaves past a row's last pixel is the next row's first, and
    /// cancels there (the edge's other side came back to zero in it).
    fn coverage(&self) -> Vec<u8> {
        let mut sum = 0.0;
        self.area[..self.width * self.height]
            .iter()
            .map(|&area| {
                sum += area;
                (abs(sum).min(1.0) * 255.0 + 0.5) as u8
            })
            .collect()
    }
}

fn isqrt(n: u32) -> u32 {
    let mut root = 0u32;
    // checked, not saturating: a saturated square is u32::MAX, never past
    // n = u32::MAX, and the root ran on until it overflowed (fuzz-more-1).
    while (root + 1).checked_mul(root + 1).is_some_and(|square| square <= n) {
        root += 1;
    }
    root
}

/// Several fonts, tried in order: the first that has a character draws
/// it. And the glyphs drawn, kept by character and size.
pub struct Fonts<'a> {
    fonts: Vec<Font<'a>>,
    kept: Vec<(char, u32, Option<Glyph>)>,
    /// How many glyphs are kept at most; past it, the oldest go.
    keep: usize,
}

impl<'a> Fonts<'a> {
    /// `fonts`, the first tried first; `keep` glyphs kept at most.
    pub fn new(fonts: Vec<Font<'a>>, keep: usize) -> Fonts<'a> {
        Fonts { fonts, kept: Vec::new(), keep: keep.max(1) }
    }

    /// Which font draws `c` (its place in the list), and its glyph.
    pub fn find(&self, c: char) -> Option<(usize, u16)> {
        self.fonts.iter().enumerate().find_map(|(n, font)| font.glyph(c).map(|glyph| (n, glyph)))
    }

    /// `c` drawn at `size` pixels per em, by the first font that has it;
    /// None if none does.
    pub fn glyph(&mut self, c: char, size: u32) -> Option<&Glyph> {
        let at = match self.kept.iter().position(|(k, s, _)| *k == c && *s == size) {
            Some(at) => at,
            None => {
                let drawn = self.find(c).and_then(|(n, glyph)| rasterise(&self.fonts[n], glyph, size));
                if self.kept.len() >= self.keep {
                    self.kept.remove(0);
                }
                self.kept.push((c, size, drawn));
                self.kept.len() - 1
            }
        };
        self.kept[at].2.as_ref()
    }

    /// The first font's ascender at `size`, in pixels: where the baseline
    /// goes below a line's top.
    pub fn ascent(&self, size: u32) -> i32 {
        self.fonts.first().map_or(0, |font| (i32::from(font.ascender) * size as i32 + i32::from(font.units_per_em) / 2) / i32::from(font.units_per_em))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// pdf-1's review: a composite glyph naming itself as its parts,
    /// many times, is refused after PARTS_MAX parts - not 1000^8.
    #[test]
    fn a_composite_of_itself_is_refused_quickly() {
        let mut data = embedded::MONO.to_vec();
        let table = |data: &[u8], tag: &[u8; 4]| {
            let tables = u16_at(data, 4).unwrap() as usize;
            let r = (0..tables).map(|n| 12 + 16 * n).find(|&r| &data[r..r + 4] == tag).unwrap();
            (u32_at(data, r + 8).unwrap() as usize, u32_at(data, r + 12).unwrap() as usize)
        };
        let font = Font::parse(embedded::MONO).unwrap();
        let glyph = font.glyph('a').unwrap();
        // Glyph 'a''s data made a composite of 'a', MORE each time.
        let (glyf, _) = table(&data, b"glyf");
        let (start, end) = {
            let f = Font::parse(&data).unwrap();
            let d = f.glyph_data(glyph).unwrap();
            let at = d.as_ptr() as usize - data.as_ptr() as usize;
            (at, at + d.len())
        };
        assert!(start >= glyf && end - start >= 18);
        data[start..start + 2].copy_from_slice(&(-1i16).to_be_bytes());
        let mut at = start + 10;
        while at + 8 <= end {
            let more = if at + 16 <= end { 0x0020u16 } else { 0 };
            data[at..at + 2].copy_from_slice(&(more | 0x0002).to_be_bytes());
            data[at + 2..at + 4].copy_from_slice(&glyph.to_be_bytes());
            data[at + 4..at + 6].copy_from_slice(&[0, 0]);
            at += 6;
        }
        let f = Font::parse(&data).unwrap();
        assert!(f.outline(glyph).is_none());
        // And a glyph with more points than asked for is refused.
        let font = Font::parse(embedded::MONO).unwrap();
        let points = font.outline(glyph).unwrap().contours.iter().map(Vec::len).sum::<usize>();
        assert!(points > 4);
        assert!(font.outline_within(glyph, points).is_some());
        assert!(font.outline_within(glyph, 4).is_none());
    }

    /// pdf-1: a font whose `cmap` is gone (as many a PDF's subsets) is
    /// refused by `parse` and read by `parse_outlines`, its outlines and
    /// advances the same.
    #[test]
    fn a_font_with_no_character_map_is_read_for_its_outlines() {
        let mut data = embedded::MONO.to_vec();
        let tables = u16_at(&data, 4).unwrap() as usize;
        let record = (0..tables).map(|n| 12 + 16 * n).find(|&r| &data[r..r + 4] == b"cmap").unwrap();
        data[record..record + 4].copy_from_slice(b"xmap");
        assert!(Font::parse(&data).is_none());
        let bare = Font::parse_outlines(&data).expect("outlines");
        let whole = Font::parse(embedded::MONO).unwrap();
        let a = whole.glyph('a').unwrap();
        assert_eq!(bare.glyph('a'), None);
        assert_eq!(bare.outline(a), whole.outline(a));
        assert_eq!(bare.advance(a), whole.advance(a));
        assert_eq!(bare.units_per_em, whole.units_per_em);
    }

    #[test]
    fn a_character_map_alone_and_the_table_directory() {
        let data = embedded::SANS;
        let size = directory_size(&data[..12]).unwrap();
        let (at, length) = table_in(&data[..size], b"cmap").unwrap();
        let map = CharMap::new(data[at..at + length].to_vec()).unwrap();
        assert!(map.has('ש') && !map.has('中'));
        assert!(table_in(&data[..size], b"XXXX").is_none());
        assert!(CharMap::new(vec![0; 4]).is_none(), "no subtables");
        let font = Font::parse(embedded::MONO).unwrap();
        assert_eq!((font.typo_ascender, font.typo_descender), (1556, -492));
    }

    fn mono() -> Font<'static> {
        Font::parse(embedded::MONO).expect("DejaVu Sans Mono")
    }

    fn sans() -> Font<'static> {
        Font::parse(embedded::SANS).expect("DejaVu Sans")
    }

    /// A glyph as rows of characters: '#' mostly covered, '+' partly,
    /// '.' not.
    fn picture(glyph: &Glyph) -> Vec<String> {
        glyph
            .coverage
            .chunks(glyph.width as usize)
            .map(|row| row.iter().map(|&c| if c > 192 { '#' } else if c > 32 { '+' } else { '.' }).collect())
            .collect()
    }

    #[test]
    fn the_fonts_are_read() {
        let font = mono();
        assert_eq!(font.units_per_em, 2048);
        assert!(font.ascender > 0 && font.descender < 0);
        // Subsets (fonts/README): the monospaced font's scripts and
        // symbols, and only the Hebrew and Arabic of DejaVu Sans.
        assert!(font.glyphs > 1500, "{}", font.glyphs);
        let sans = sans();
        assert!(sans.glyphs > 100 && sans.glyphs < font.glyphs, "{}", sans.glyphs);
        // Not fonts.
        assert!(Font::parse(b"").is_none());
        assert!(Font::parse(b"OTTO\0\0\0\0\0\0\0\0").is_none());
        assert!(Font::parse(&embedded::MONO[..100]).is_none(), "cut short: its tables are past the end");
    }

    #[test]
    fn characters_find_their_glyphs() {
        let font = mono();
        for c in ['A', 'z', '0', 'é', 'ß', 'Ж', 'Ω', 'ł', '€', '─', '█', 'ش', 'ა', 'Ա', '✓', '∑'] {
            assert!(font.glyph(c).is_some(), "{c}");
        }
        assert_ne!(font.glyph('A'), font.glyph('B'));
        // Not in the monospaced font, but in DejaVu Sans: Hebrew.
        assert!(font.glyph('ש').is_none());
        assert!(sans().glyph('ש').is_some());
        // Nowhere: Chinese, Korean, Thai, Devanagari, and a character
        // past the first plane.
        for c in ['中', 'ㄱ', 'ก', 'अ'] {
            assert!(sans().glyph(c).is_none(), "{c}");
        }
        assert!(font.glyph('\u{1F600}').is_none());
    }

    #[test]
    fn a_monospaced_font_moves_the_pen_the_same_for_all() {
        let font = mono();
        let width = font.advance(font.glyph('M').unwrap());
        for c in ['i', 'W', 'é', 'Ж', '─'] {
            assert_eq!(font.advance(font.glyph(c).unwrap()), width, "{c}");
        }
        let sans = sans();
        // DejaVu Sans is proportional: Hebrew's yod is narrower than shin.
        assert!(sans.advance(sans.glyph('י').unwrap()) < sans.advance(sans.glyph('ש').unwrap()));
    }

    #[test]
    fn an_l_is_drawn_where_it_should_be() {
        // 'l' at 32 pixels: a tall stroke from above the x-height down
        // to the baseline, nothing below it.
        let font = mono();
        let glyph = rasterise(&font, font.glyph('l').unwrap(), 32).unwrap();
        assert!(glyph.top >= 22 && glyph.top <= 25, "top {}", glyph.top);
        assert!(glyph.height as i32 - glyph.top <= 1, "on the baseline");
        assert_eq!(glyph.advance, 19, "1233 units of 2048, at 32: 19.3");
        let full = glyph.coverage.iter().filter(|&&c| c == 255).count();
        // The stem is about 2.6 pixels wide and 20 tall: at least one
        // pixel fully covered on each of its rows.
        assert!(full >= 20, "a solid stroke: {full}");
        // Every coverage between 0 and 255, and some partly: smooth edges.
        assert!(glyph.coverage.iter().any(|&c| c > 0 && c < 255));
    }

    #[test]
    fn an_o_has_a_hole() {
        let font = mono();
        let glyph = rasterise(&font, font.glyph('o').unwrap(), 40).unwrap();
        let rows = picture(&glyph);
        let middle = &rows[rows.len() / 2];
        // Ink, then the hole, then ink.
        let ink: Vec<bool> = middle.chars().map(|c| c == '#').collect();
        let first = ink.iter().position(|&i| i).unwrap();
        let last = ink.iter().rposition(|&i| i).unwrap();
        assert!(ink[first..=last].iter().filter(|&&i| !i).count() >= 8, "{middle}");
    }

    #[test]
    fn an_accented_letter_is_a_composite_of_two() {
        // DejaVu builds 'é' from 'e' and an accent.
        let font = mono();
        let e = font.outline(font.glyph('e').unwrap()).unwrap();
        let e_acute = font.outline(font.glyph('é').unwrap()).unwrap();
        assert!(e_acute.contours.len() > e.contours.len());
        let glyph = rasterise(&font, font.glyph('é').unwrap(), 32).unwrap();
        let plain = rasterise(&font, font.glyph('e').unwrap(), 32).unwrap();
        assert!(glyph.top > plain.top, "the accent above the e");
    }

    #[test]
    fn sizes_scale_and_bad_sizes_are_refused() {
        let font = mono();
        let a = font.glyph('A').unwrap();
        let small = rasterise(&font, a, 12).unwrap();
        let big = rasterise(&font, a, 48).unwrap();
        assert!(big.height >= 3 * small.height && big.width >= 3 * small.width);
        assert!(rasterise(&font, a, 0).is_none());
        assert!(rasterise(&font, a, SIZE_MAX + 1).is_none());
        // A space: nothing to draw, but it moves the pen.
        let space = rasterise(&font, font.glyph(' ').unwrap(), 20).unwrap();
        assert_eq!((space.width, space.coverage.len()), (0, 0));
        assert!(space.advance > 0);
    }

    #[test]
    fn the_whole_area_is_counted_once() {
        // A square of 2x2 pixels at a pixel's offset: exactly 4 covered.
        let mut raster = Raster::new(4, 4);
        let square = [(1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (1.0, 3.0)];
        let points: Vec<Point> = square.iter().map(|&(x, y)| Point { x, y, on: true }).collect();
        raster.contour(&points, &|p| (p.x, p.y));
        let coverage = raster.coverage();
        assert_eq!(coverage.iter().filter(|&&c| c == 255).count(), 4);
        assert_eq!(coverage.iter().filter(|&&c| c == 0).count(), 12);
        // Half a pixel off: each edge pixel half covered.
        let mut raster = Raster::new(4, 4);
        raster.contour(&points, &|p| (p.x + 0.5, p.y));
        let coverage = raster.coverage();
        assert_eq!(&coverage[4..8], &[0, 128, 255, 128]);
        // A diagonal edge crossing many pixels, and an edge left of the
        // bitmap and above it: no panic, coverage kept in range.
        let mut raster = Raster::new(3, 3);
        let wild = [(-5.0, -5.0), (10.0, 1.0), (2.0, 9.0)];
        let points: Vec<Point> = wild.iter().map(|&(x, y)| Point { x, y, on: true }).collect();
        raster.contour(&points, &|p| (p.x, p.y));
        assert_eq!(raster.coverage().len(), 9);
    }

    #[test]
    fn curves_through_off_points_and_contours_of_off_points_only() {
        // Four off points: a circle-like curve, every on point implied.
        let mut raster = Raster::new(10, 10);
        let ring = [(5.0, 0.0), (10.0, 5.0), (5.0, 10.0), (0.0, 5.0)];
        let points: Vec<Point> = ring.iter().map(|&(x, y)| Point { x, y, on: false }).collect();
        raster.contour(&points, &|p| (p.x, p.y));
        let coverage = raster.coverage();
        assert_eq!(coverage[5 * 10 + 5], 255, "the middle");
        assert_eq!(coverage[0], 0, "the corner");
        // Too few points: nothing.
        let mut raster = Raster::new(2, 2);
        raster.contour(&[Point { x: 1.0, y: 1.0, on: true }], &|p| (p.x, p.y));
        assert!(raster.coverage().iter().all(|&c| c == 0));
    }

    #[test]
    fn a_broken_font_is_refused_or_draws_nothing_never_panics() {
        // Every byte of the font's first two kilobytes flipped in turn:
        // whatever is parsed, its glyphs are looked up and drawn safely.
        let mut data = embedded::MONO[..embedded::MONO.len()].to_vec();
        for at in (0..2048).step_by(7) {
            data[at] ^= 0xFF;
            if let Some(font) = Font::parse(&data) {
                for c in ['A', 'é', 'Ж'] {
                    if let Some(glyph) = font.glyph(c) {
                        let _ = rasterise(&font, glyph, 16);
                    }
                }
                let _ = rasterise(&font, u16::MAX, 16);
            }
            data[at] ^= 0xFF;
        }
        // A glyph past the font's count, and glyph 0.
        let font = mono();
        assert!(font.outline(u16::MAX).is_some_and(|o| o.contours.is_empty()));
    }

    #[test]
    fn the_second_font_draws_what_the_first_has_not() {
        let mut fonts = Fonts::new(vec![mono(), sans()], 3);
        assert_eq!(fonts.find('A').map(|(n, _)| n), Some(0));
        assert_eq!(fonts.find('ש').map(|(n, _)| n), Some(1), "Hebrew, from DejaVu Sans");
        assert_eq!(fonts.find('中'), None);
        assert!(fonts.glyph('ש', 20).is_some());
        assert!(fonts.glyph('中', 20).is_none());
        // Kept: asked again, the same; past three, the oldest go.
        let a = fonts.glyph('A', 20).unwrap().clone();
        assert_eq!(fonts.glyph('A', 20), Some(&a));
        fonts.glyph('B', 20);
        fonts.glyph('C', 20);
        assert_eq!(fonts.kept.len(), 3);
        assert!(fonts.kept.iter().all(|(c, _, _)| *c != 'ש'));
        assert!(fonts.ascent(20) > 10 && fonts.ascent(20) < 20);
        assert_eq!(Fonts::new(Vec::new(), 0).ascent(20), 0);
    }

    /// fuzz-more-1: a curve whose bend is past what a u32 holds (a
    /// hostile font's points, scaled) is drawn in the most segments; it
    /// overflowed `deviation * 16` and panicked.
    #[test]
    fn a_curve_bent_past_a_u32() {
        let mut raster = Raster::new(4, 4);
        raster.curve((0.0, 0.0), (1.0e6, 1.0e6), (0.0, 4.0));
        raster.curve((0.0, 0.0), (f32::MAX, -f32::MAX), (4.0, 4.0));
        assert_eq!(raster.coverage().len(), 16);
    }

    /// fuzz-more-1: a font whose unitsPerEm is small makes its glyphs
    /// many ems wide: refused, not drawn into a bitmap of hundreds of
    /// megabytes (or, from points farther apart, of gigabytes).
    #[test]
    fn a_glyph_too_many_ems_across_is_not_drawn() {
        let mut data = embedded::MONO.to_vec();
        let size = directory_size(&data[..12]).unwrap();
        let (head, _) = table_in(&data[..size], b"head").unwrap();
        // 16, the least the standard allows: DejaVu Sans Mono's 2048 units
        // an em are then 128 ems.
        data[head + 18..head + 20].copy_from_slice(&16u16.to_be_bytes());
        let font = Font::parse(&data).unwrap();
        let w = font.glyph('W').unwrap();
        assert!(rasterise(&font, w, 64).is_none());
        assert!(rasterise_with(&font, w, 64, Render::DEFAULT).is_none());
        // The real font, at the largest size, still draws.
        let font = mono();
        let w = font.glyph('W').unwrap();
        assert!(rasterise(&font, w, SIZE_MAX).is_some_and(|g| g.width > 100 && g.width < 300));
    }

    #[test]
    fn small_helpers() {
        assert_eq!((floor(-0.5), floor(1.5), floor(2.0)), (-1.0, 1.0, 2.0));
        assert_eq!((ceil(-0.5), ceil(1.5), ceil(2.0)), (0.0, 2.0, 2.0));
        assert_eq!((isqrt(0), isqrt(15), isqrt(16)), (0, 3, 4));
        assert_eq!(isqrt(u32::MAX), 65535, "fuzz-more-1: once ran past u16 and overflowed");
    }
}
