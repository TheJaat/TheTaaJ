//! CFF fonts (Adobe Technical Notes #5176 and #5177): the compact font
//! format PDF embeds as FontFile3 (Type1C, CIDFontType0C, OpenType) -
//! most fonts in today's PDFs. Read here: the INDEXes, the DICTs, the
//! charset, the encoding, CID-keyed fonts' FDSelect and per-FD Private
//! DICTs, and Type 2 charstrings run into outlines (subroutines, flex,
//! hint masks passed over, `endchar`'s accented characters).
//!
//! Untrusted: every offset checked; the stack, subroutine depth and
//! operator count bounded; an outline of more points than asked for is
//! an error. A glyph that does not run is drawn as nothing.

use alloc::vec::Vec;

use crate::names;
use crate::raster::Segment;

/// An INDEX, read as it is asked (pdf-1's review): where its offsets
/// are and how wide, so that reading it costs nothing however many items
/// it has - a font is parsed again for each glyph outline made.
#[derive(Clone, Copy, Debug, Default)]
struct Index {
    count: usize,
    size: usize,
    /// Where the offsets start, and where offset 1 points (the data's).
    offsets: usize,
    base: usize,
}

impl Index {
    /// The INDEX at `at`, and where it ends.
    fn read(data: &[u8], at: usize) -> Option<(Index, usize)> {
        // Every offset below is `at` plus a little: `at` in the data first.
        if at >= data.len() {
            return None;
        }
        let count = u16_at(data, at)? as usize;
        if count == 0 {
            return Some((Index::default(), at + 2));
        }
        let size = *data.get(at + 2)? as usize;
        if !(1..=4).contains(&size) {
            return None;
        }
        let offsets = at + 3;
        let base = offsets + (count + 1) * size - 1;
        let index = Index { count, size, offsets, base };
        // The first and the last offsets: the whole of it in the data.
        let (first, last) = (index.offset(data, 0)?, index.offset(data, count)?);
        if last < first || base + last > data.len() {
            return None;
        }
        Some((index, base + last))
    }

    fn offset(&self, data: &[u8], i: usize) -> Option<usize> {
        let p = self.offsets + i * self.size;
        let bytes = data.get(p..p + self.size)?;
        Some(bytes.iter().fold(0usize, |v, &b| v << 8 | b as usize))
    }

    fn get<'a>(&self, data: &'a [u8], i: usize) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let (a, b) = (self.offset(data, i)?, self.offset(data, i + 1)?);
        if b < a {
            return None;
        }
        data.get(self.base + a..self.base + b)
    }

    fn len(&self) -> usize {
        self.count
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*data.get(at)?, *data.get(at.checked_add(1)?)?]))
}

/// A DICT's entries: (operator, operands). Operators 12 x are 1200 + x.
fn dict(data: &[u8]) -> Vec<(u16, Vec<f64>)> {
    let mut out = Vec::new();
    let mut operands: Vec<f64> = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i];
        i += 1;
        match b0 {
            0..=21 => {
                let op = if b0 == 12 {
                    let Some(&b1) = data.get(i) else { break };
                    i += 1;
                    1200 + u16::from(b1)
                } else {
                    u16::from(b0)
                };
                out.push((op, core::mem::take(&mut operands)));
                if out.len() > 256 {
                    break;
                }
            }
            28 => {
                let Some(v) = u16_at(data, i) else { break };
                operands.push(f64::from(v as i16));
                i += 2;
            }
            29 => {
                let Some(b) = data.get(i..i + 4) else { break };
                operands.push(f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])));
                i += 4;
            }
            30 => {
                // A real, as packed decimal digits.
                let mut text: Vec<u8> = Vec::new();
                'nibbles: while let Some(&b) = data.get(i) {
                    i += 1;
                    for n in [b >> 4, b & 15] {
                        match n {
                            0..=9 => text.push(b'0' + n),
                            10 => text.push(b'.'),
                            11 => text.push(b'E'),
                            12 => text.extend_from_slice(b"E-"),
                            14 => text.push(b'-'),
                            15 => break 'nibbles,
                            _ => {}
                        }
                    }
                    if text.len() > 32 {
                        break;
                    }
                }
                operands.push(core::str::from_utf8(&text).ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0));
            }
            32..=246 => operands.push(f64::from(b0) - 139.0),
            247..=250 => {
                let Some(&b1) = data.get(i) else { break };
                i += 1;
                operands.push((f64::from(b0) - 247.0) * 256.0 + f64::from(b1) + 108.0);
            }
            251..=254 => {
                let Some(&b1) = data.get(i) else { break };
                i += 1;
                operands.push(-(f64::from(b0) - 251.0) * 256.0 - f64::from(b1) - 108.0);
            }
            _ => {}
        }
        if operands.len() > 48 {
            operands.clear();
        }
    }
    out
}

fn entry(d: &[(u16, Vec<f64>)], op: u16) -> Option<&[f64]> {
    d.iter().find(|(o, _)| *o == op).map(|(_, v)| &v[..])
}

fn offset(d: &[(u16, Vec<f64>)], op: u16, data_len: usize) -> Option<usize> {
    let v = *entry(d, op)?.first()?;
    (v >= 0.0 && v < data_len as f64).then_some(v as usize)
}

#[derive(Clone, Debug, Default)]
struct Private {
    subrs: Index,
}

/// A CFF font, read.
pub struct Cff<'a> {
    data: &'a [u8],
    charstrings: Index,
    global: Index,
    privates: Vec<Private>,
    /// For a CID-keyed font: each glyph's FD.
    fd_select: Vec<u8>,
    /// Each glyph's SID (a name's font) or CID (a CID-keyed font's).
    charset: Vec<u16>,
    /// Where the charset is (its offset, or 0-2 for the predefined ones),
    /// for `parse_outlines`, which reads it only when asked.
    charset_at: f64,
    strings: Index,
    pub cid_keyed: bool,
    /// The font's own encoding: code to glyph.
    encoding: [u16; 256],
    /// FontMatrix: glyph space to text space.
    pub matrix: [f32; 6],
}

impl<'a> Cff<'a> {
    /// The font in `data`: a bare CFF, or an OpenType font's `CFF ` table.
    pub fn parse(data: &'a [u8]) -> Option<Cff<'a>> {
        Cff::parse_with(data, true)
    }

    /// The font for its outlines only: no charset, no encoding (reading
    /// them costs in proportion to the glyphs, and a font is parsed again
    /// for each outline made). `glyph_by_*` and `cid_of` find nothing.
    pub fn parse_outlines(data: &'a [u8]) -> Option<Cff<'a>> {
        Cff::parse_with(data, false)
    }

    fn parse_with(data: &'a [u8], names: bool) -> Option<Cff<'a>> {
        let data = if data.starts_with(b"OTTO") {
            let (at, length) = ttf::table_in(data, b"CFF ")?;
            data.get(at..at.checked_add(length)?)?
        } else {
            data
        };
        let header = *data.get(2)? as usize;
        let (_names, at) = Index::read(data, header)?;
        let (tops, at) = Index::read(data, at)?;
        let (strings, at) = Index::read(data, at)?;
        let (global, _) = Index::read(data, at)?;
        let top = dict(tops.get(data, 0)?);
        let charstrings = Index::read(data, offset(&top, 17, data.len())?)?.0;
        let glyphs = charstrings.len();
        if glyphs == 0 {
            return None;
        }
        let cid_keyed = entry(&top, 1230).is_some();
        let private_of = |d: &[(u16, Vec<f64>)]| -> Private {
            let Some(p) = entry(d, 18) else { return Private::default() };
            if p.len() < 2 || p[0] < 0.0 || p[1] < 0.0 {
                return Private::default();
            }
            let (size, at) = (p[0] as usize, p[1] as usize);
            let Some(bytes) = data.get(at..at.saturating_add(size)) else { return Private::default() };
            let pd = dict(bytes);
            let subrs = entry(&pd, 19).and_then(|v| v.first().copied()).filter(|&v| v >= 0.0).and_then(|v| Index::read(data, at.checked_add(v as usize)?)).map(|(i, _)| i).unwrap_or_default();
            Private { subrs }
        };
        let mut privates = Vec::new();
        let mut fd_select = Vec::new();
        if cid_keyed {
            let fds = Index::read(data, offset(&top, 1236, data.len())?)?.0;
            for i in 0..fds.len().min(256) {
                privates.push(private_of(&dict(fds.get(data, i)?)));
            }
            if let Some(at) = offset(&top, 1237, data.len()) {
                fd_select = read_fd_select(data, at, glyphs).unwrap_or_default();
            }
        } else {
            privates.push(private_of(&top));
        }
        let charset_at = entry(&top, 15).and_then(|v| v.first().copied()).unwrap_or(0.0);
        let charset = if !names { Vec::new() } else { read_charset(data, charset_at, glyphs).unwrap_or_else(|| (0..glyphs as u16).collect()) };
        let mut font = Cff { data, charstrings, global, privates, fd_select, charset, charset_at, strings, cid_keyed, encoding: [0; 256], matrix: [0.001, 0.0, 0.0, 0.001, 0.0, 0.0] };
        if let Some(m) = entry(&top, 1207) {
            if m.len() == 6 && m.iter().all(|v| v.is_finite() && v.abs() < 1000.0) && (m[0] * m[3] - m[1] * m[2]).abs() > 1e-12 {
                font.matrix = [m[0] as f32, m[1] as f32, m[2] as f32, m[3] as f32, m[4] as f32, m[5] as f32];
            }
        }
        if names && !cid_keyed {
            font.read_encoding(entry(&top, 16).and_then(|v| v.first().copied()).unwrap_or(0.0));
        }
        Some(font)
    }

    pub fn glyph_count(&self) -> usize {
        self.charstrings.len()
    }

    /// The name of string `sid`.
    fn string(&self, sid: u16) -> Option<&'a [u8]> {
        let sid = sid as usize;
        if sid < names::STANDARD_STRINGS.len() {
            return Some(names::STANDARD_STRINGS[sid].0.as_bytes());
        }
        if sid < 391 {
            return None;
        }
        self.strings.get(self.data, sid - 391)
    }

    /// The glyph named `name` (a name-keyed font).
    pub fn glyph_by_name(&self, name: &[u8]) -> Option<u16> {
        if self.cid_keyed {
            return None;
        }
        let find = |charset: &[u16]| charset.iter().position(|&sid| self.string(sid) == Some(name)).map(|g| g as u16).filter(|&g| g != 0);
        if self.charset.is_empty() {
            // Parsed for outlines only: read now (seac's two glyphs).
            return find(&read_charset(self.data, self.charset_at, self.glyph_count()).unwrap_or_else(|| (0..self.glyph_count() as u16).collect::<Vec<_>>()));
        }
        find(&self.charset)
    }

    /// The glyph of `cid` (a CID-keyed font), or `cid` itself in one that
    /// is not.
    pub fn glyph_by_cid(&self, cid: u16) -> Option<u16> {
        if !self.cid_keyed {
            return ((cid as usize) < self.glyph_count()).then_some(cid);
        }
        self.charset.iter().position(|&c| c == cid).map(|g| g as u16)
    }

    /// The CID of `glyph` (a CID-keyed font: its charset's), or the
    /// glyph's number in one that is not.
    pub fn cid_of(&self, glyph: u16) -> Option<u16> {
        if !self.cid_keyed {
            return ((glyph as usize) < self.glyph_count()).then_some(glyph);
        }
        self.charset.get(glyph as usize).copied()
    }

    /// The glyph the font's own encoding gives `code`.
    pub fn glyph_by_code(&self, code: u8) -> Option<u16> {
        let g = self.encoding[code as usize];
        (g != 0).then_some(g)
    }

    /// The glyph's name (a name-keyed font): for its Unicode value.
    pub fn glyph_name(&self, glyph: u16) -> Option<&'a [u8]> {
        if self.cid_keyed {
            return None;
        }
        self.string(*self.charset.get(glyph as usize)?)
    }

    fn read_encoding(&mut self, at: f64) {
        if at == 0.0 {
            // Standard: each code's name, found in the charset.
            for code in 0..=255u8 {
                if let Some(name) = names::standard_name(code) {
                    self.encoding[code as usize] = self.glyph_by_name(name.as_bytes()).unwrap_or(0);
                }
            }
            return;
        }
        if at == 1.0 || at < 0.0 || at >= self.data.len() as f64 {
            return; // Expert: small capitals and figures - none mapped
        }
        let at = at as usize;
        let data = self.data;
        let Some(&format) = data.get(at) else { return };
        let glyphs = self.glyph_count();
        let mut p = at + 1;
        match format & 0x7f {
            0 => {
                let Some(&n) = data.get(p) else { return };
                p += 1;
                for g in 1..=n as usize {
                    let Some(&code) = data.get(p) else { return };
                    p += 1;
                    if g < glyphs {
                        self.encoding[code as usize] = g as u16;
                    }
                }
            }
            1 => {
                let Some(&n) = data.get(p) else { return };
                p += 1;
                let mut g = 1usize;
                for _ in 0..n {
                    let (Some(&first), Some(&left)) = (data.get(p), data.get(p + 1)) else { return };
                    p += 2;
                    for c in first as usize..=(first as usize + left as usize).min(255) {
                        if g < glyphs {
                            self.encoding[c] = g as u16;
                        }
                        g += 1;
                    }
                }
            }
            _ => return,
        }
        if format & 0x80 != 0 {
            let Some(&n) = data.get(p) else { return };
            p += 1;
            for _ in 0..n {
                let (Some(&code), Some(sid)) = (data.get(p), u16_at(data, p + 1)) else { return };
                p += 3;
                if let Some(g) = self.charset.iter().position(|&s| s == sid) {
                    self.encoding[code as usize] = g as u16;
                }
            }
        }
    }

    /// Glyph `glyph`'s outline, in glyph space (FontMatrix not applied);
    /// None if its charstring does not run.
    pub fn outline(&self, glyph: u16, max_points: usize) -> Option<Vec<Segment>> {
        let mut run = Run { font: self, path: Vec::new(), stack: Vec::new(), x: 0.0, y: 0.0, stems: 0, width_done: false, open: false, ops: 0, max_points, done: false };
        run.glyph(glyph, 0)?;
        if run.open {
            run.path.push(Segment::Close);
        }
        Some(run.path)
    }

    fn private_of(&self, glyph: u16) -> Option<&Private> {
        let fd = if self.cid_keyed { *self.fd_select.get(glyph as usize).unwrap_or(&0) as usize } else { 0 };
        self.privates.get(fd)
    }
}

fn read_charset(data: &[u8], at: f64, glyphs: usize) -> Option<Vec<u16>> {
    if at <= 2.0 {
        // ISOAdobe (and the expert sets, taken as it): glyph i is SID i.
        return Some((0..glyphs.min(65535) as u16).collect());
    }
    if at >= data.len() as f64 {
        return None;
    }
    let at = at as usize;
    let mut out = alloc::vec![0u16];
    let format = *data.get(at)?;
    let mut p = at + 1;
    while out.len() < glyphs {
        match format {
            0 => {
                out.push(u16_at(data, p)?);
                p += 2;
            }
            1 | 2 => {
                let first = u16_at(data, p)?;
                let left = if format == 1 {
                    let l = *data.get(p + 2)? as u16;
                    p += 3;
                    l
                } else {
                    let l = u16_at(data, p + 2)?;
                    p += 4;
                    l
                };
                for k in 0..=left {
                    if out.len() >= glyphs {
                        break;
                    }
                    out.push(first.wrapping_add(k));
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

fn read_fd_select(data: &[u8], at: usize, glyphs: usize) -> Option<Vec<u8>> {
    let format = *data.get(at)?;
    match format {
        0 => Some(data.get(at + 1..at + 1 + glyphs)?.to_vec()),
        3 => {
            let ranges = u16_at(data, at + 1)? as usize;
            let mut out = alloc::vec![0u8; glyphs];
            for r in 0..ranges {
                let p = at + 3 + r * 3;
                let first = u16_at(data, p)? as usize;
                let fd = *data.get(p + 2)?;
                let next = u16_at(data, p + 3)? as usize;
                for slot in out.iter_mut().take(next.min(glyphs)).skip(first) {
                    *slot = fd;
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// One charstring run: the path made, the stack, the pen.
struct Run<'f, 'a> {
    font: &'f Cff<'a>,
    path: Vec<Segment>,
    stack: Vec<f32>,
    x: f32,
    y: f32,
    stems: usize,
    width_done: bool,
    open: bool,
    ops: u32,
    max_points: usize,
    done: bool,
}

const STACK_MAX: usize = 48;
const OPS_MAX: u32 = 100_000;

fn bias(count: usize) -> i32 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

impl Run<'_, '_> {
    fn glyph(&mut self, glyph: u16, depth: u32) -> Option<()> {
        let code = self.font.charstrings.get(self.font.data, glyph as usize)?;
        let private = self.font.private_of(glyph).cloned().unwrap_or_default();
        self.run(code, &private, depth)?;
        Some(())
    }

    fn point(&mut self) -> Option<()> {
        if self.path.len() >= self.max_points {
            return None;
        }
        Some(())
    }

    fn move_to(&mut self, dx: f32, dy: f32) -> Option<()> {
        if self.open {
            self.path.push(Segment::Close);
        }
        self.x += dx;
        self.y += dy;
        self.point()?;
        self.path.push(Segment::Move(self.x, self.y));
        self.open = true;
        Some(())
    }

    fn line(&mut self, dx: f32, dy: f32) -> Option<()> {
        self.x += dx;
        self.y += dy;
        self.point()?;
        self.path.push(Segment::Line(self.x, self.y));
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn curve(&mut self, dxa: f32, dya: f32, dxb: f32, dyb: f32, dxc: f32, dyc: f32) -> Option<()> {
        let (x1, y1) = (self.x + dxa, self.y + dya);
        let (x2, y2) = (x1 + dxb, y1 + dyb);
        self.x = x2 + dxc;
        self.y = y2 + dyc;
        self.point()?;
        self.path.push(Segment::Curve(x1, y1, x2, y2, self.x, self.y));
        Some(())
    }

    /// The width, if this first stack-clearing operator has one: an
    /// argument more than it takes.
    fn width(&mut self, odd_means_width: bool) {
        if !self.width_done && odd_means_width && !self.stack.is_empty() {
            self.stack.remove(0);
        }
        self.width_done = true;
    }

    fn run(&mut self, code: &[u8], private: &Private, depth: u32) -> Option<()> {
        if depth > 10 {
            return None;
        }
        let mut i = 0;
        while i < code.len() && !self.done {
            self.ops += 1;
            if self.ops > OPS_MAX {
                return None;
            }
            let b0 = code[i];
            i += 1;
            match b0 {
                28 => {
                    let v = u16_at(code, i)? as i16;
                    i += 2;
                    self.push(f32::from(v))?;
                }
                32..=246 => self.push(f32::from(b0) - 139.0)?,
                247..=250 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    self.push((f32::from(b0) - 247.0) * 256.0 + f32::from(b1) + 108.0)?;
                }
                251..=254 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    self.push(-(f32::from(b0) - 251.0) * 256.0 - f32::from(b1) - 108.0)?;
                }
                255 => {
                    let b = code.get(i..i + 4)?;
                    i += 4;
                    self.push(i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32 / 65536.0)?;
                }
                1 | 3 | 18 | 23 => {
                    self.width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                }
                19 | 20 => {
                    self.width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                    i += self.stems.div_ceil(8);
                }
                21 => {
                    self.width(self.stack.len() > 2);
                    let (dx, dy) = (self.arg(0)?, self.arg(1)?);
                    self.move_to(dx, dy)?;
                    self.stack.clear();
                }
                22 => {
                    self.width(self.stack.len() > 1);
                    let dx = self.arg(0)?;
                    self.move_to(dx, 0.0)?;
                    self.stack.clear();
                }
                4 => {
                    self.width(self.stack.len() > 1);
                    let dy = self.arg(0)?;
                    self.move_to(0.0, dy)?;
                    self.stack.clear();
                }
                5 => {
                    let s = core::mem::take(&mut self.stack);
                    for p in s.chunks_exact(2) {
                        self.line(p[0], p[1])?;
                    }
                }
                6 | 7 => {
                    let s = core::mem::take(&mut self.stack);
                    let mut horizontal = b0 == 6;
                    for &d in &s {
                        if horizontal {
                            self.line(d, 0.0)?;
                        } else {
                            self.line(0.0, d)?;
                        }
                        horizontal = !horizontal;
                    }
                }
                8 => {
                    let s = core::mem::take(&mut self.stack);
                    for c in s.chunks_exact(6) {
                        self.curve(c[0], c[1], c[2], c[3], c[4], c[5])?;
                    }
                }
                24 => {
                    let s = core::mem::take(&mut self.stack);
                    if s.len() < 8 {
                        return None;
                    }
                    let curves = (s.len() - 2) / 6;
                    for c in s[..curves * 6].chunks_exact(6) {
                        self.curve(c[0], c[1], c[2], c[3], c[4], c[5])?;
                    }
                    self.line(s[curves * 6], s[curves * 6 + 1])?;
                }
                25 => {
                    let s = core::mem::take(&mut self.stack);
                    if s.len() < 8 {
                        return None;
                    }
                    let lines = (s.len() - 6) / 2;
                    for p in s[..lines * 2].chunks_exact(2) {
                        self.line(p[0], p[1])?;
                    }
                    let c = &s[lines * 2..];
                    self.curve(c[0], c[1], c[2], c[3], c[4], c[5])?;
                }
                26 | 27 => {
                    let s = core::mem::take(&mut self.stack);
                    let (mut first, rest) = if s.len() % 4 == 1 { (s[0], &s[1..]) } else { (0.0, &s[..]) };
                    for c in rest.chunks_exact(4) {
                        if b0 == 26 {
                            self.curve(first, c[0], c[1], c[2], 0.0, c[3])?;
                        } else {
                            self.curve(c[0], first, c[1], c[2], c[3], 0.0)?;
                        }
                        first = 0.0;
                    }
                }
                30 | 31 => {
                    let s = core::mem::take(&mut self.stack);
                    let mut horizontal = b0 == 31;
                    let n = s.len() / 4;
                    for k in 0..n {
                        let c = &s[k * 4..k * 4 + 4];
                        let last = if k == n - 1 && s.len() % 4 == 1 { s[s.len() - 1] } else { 0.0 };
                        if horizontal {
                            self.curve(c[0], 0.0, c[1], c[2], last, c[3])?;
                        } else {
                            self.curve(0.0, c[0], c[1], c[2], c[3], last)?;
                        }
                        horizontal = !horizontal;
                    }
                }
                10 | 29 => {
                    let index = self.stack.pop()? as i32;
                    let subrs = if b0 == 10 { &private.subrs } else { &self.font.global };
                    let n = index.checked_add(bias(subrs.len()))?;
                    let sub = subrs.get(self.font.data, usize::try_from(n).ok()?)?;
                    self.run(sub, private, depth + 1)?;
                }
                11 => return Some(()),
                14 => {
                    if self.stack.len() >= 4 {
                        // seac: an accented character from two glyphs
                        // of StandardEncoding.
                        self.width(self.stack.len() == 5);
                        let n = self.stack.len();
                        let (adx, ady, bchar, achar) = (self.stack[n - 4], self.stack[n - 3], self.stack[n - 2], self.stack[n - 1]);
                        self.stack.clear();
                        let by = |c: f32| names::standard_name(c as u8).and_then(|name| self.font.glyph_by_name(name.as_bytes()));
                        let (base, accent) = (by(bchar)?, by(achar)?);
                        if depth > 8 {
                            return None;
                        }
                        let (x0, y0) = (self.x, self.y);
                        // Each part its own charstring, width and all.
                        self.width_done = false;
                        self.glyph(base, depth + 2)?;
                        if self.open {
                            self.path.push(Segment::Close);
                            self.open = false;
                        }
                        self.done = false;
                        self.x = x0 + adx;
                        self.y = y0 + ady;
                        self.width_done = false;
                        self.stack.clear();
                        self.glyph(accent, depth + 2)?;
                    } else {
                        self.width(self.stack.len() == 1);
                    }
                    if self.open {
                        self.path.push(Segment::Close);
                        self.open = false;
                    }
                    self.done = true;
                    return Some(());
                }
                12 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    let s = core::mem::take(&mut self.stack);
                    match b1 {
                        35 if s.len() >= 12 => {
                            self.curve(s[0], s[1], s[2], s[3], s[4], s[5])?;
                            self.curve(s[6], s[7], s[8], s[9], s[10], s[11])?;
                        }
                        34 if s.len() >= 7 => {
                            let y = self.y;
                            self.curve(s[0], 0.0, s[1], s[2], s[3], 0.0)?;
                            self.curve(s[4], 0.0, s[5], y - self.y, s[6], 0.0)?;
                        }
                        36 if s.len() >= 9 => {
                            let y = self.y;
                            self.curve(s[0], s[1], s[2], s[3], s[4], 0.0)?;
                            self.curve(s[5], 0.0, s[6], s[7], s[8], y - self.y - s[7])?;
                        }
                        37 if s.len() >= 11 => {
                            let dx: f32 = s[0] + s[2] + s[4] + s[6] + s[8];
                            let dy: f32 = s[1] + s[3] + s[5] + s[7] + s[9];
                            let (dx6, dy6) = if crate::math::abs(dx) > crate::math::abs(dy) { (s[10], -dy) } else { (-dx, s[10]) };
                            self.curve(s[0], s[1], s[2], s[3], s[4], s[5])?;
                            self.curve(s[6], s[7], s[8], s[9], dx6, dy6)?;
                        }
                        // Arithmetic and storage (rare): not run - the
                        // glyph is not drawn.
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn push(&mut self, v: f32) -> Option<()> {
        if self.stack.len() >= STACK_MAX {
            return None;
        }
        self.stack.push(v);
        Some(())
    }

    fn arg(&self, i: usize) -> Option<f32> {
        self.stack.get(i).copied()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A small name-keyed CFF font: .notdef and "A" (a box, drawn with
    /// a subroutine), and "B" (flex and hvcurveto), for the tests here
    /// and the crate's PDF tests.
    pub fn sample() -> Vec<u8> {
        fn index(items: &[&[u8]]) -> Vec<u8> {
            let mut out = (items.len() as u16).to_be_bytes().to_vec();
            if items.is_empty() {
                return out;
            }
            out.push(4);
            let mut at = 1u32;
            out.extend_from_slice(&at.to_be_bytes());
            for item in items {
                at += item.len() as u32;
                out.extend_from_slice(&at.to_be_bytes());
            }
            for item in items {
                out.extend_from_slice(item);
            }
            out
        }
        fn int(v: i32) -> Vec<u8> {
            let mut o = alloc::vec![29];
            o.extend_from_slice(&v.to_be_bytes());
            o
        }
        let cs_int = |v: i32| -> Vec<u8> {
            let mut o = alloc::vec![28];
            o.extend_from_slice(&(v as i16).to_be_bytes());
            o
        };
        let mut notdef = cs_int(500);
        notdef.push(14);
        // "A": width 600, move to (100,0), call subr 0 (a 400x700 box's
        // three sides and the close), endchar.
        let mut a = Vec::new();
        for v in [600, 100, 0] {
            a.extend(cs_int(v));
        }
        a.push(21);
        a.extend(cs_int(-107)); // subr 0 with bias 107
        a.push(10);
        a.push(14);
        let mut subr = Vec::new();
        for v in [400, 700, -400] {
            subr.extend(cs_int(v));
        }
        subr.push(6); // hlineto 400, vlineto 700, hlineto -400
        subr.push(11);
        // "B": move, hvcurveto, flex, endchar.
        let mut b = Vec::new();
        for v in [100, 100] {
            b.extend(cs_int(v));
        }
        b.push(21);
        for v in [100, 50, 50, 100] {
            b.extend(cs_int(v));
        }
        b.push(31);
        for v in [10, 10, 10, 10, 10, 10, 10, -10, 10, -10, 10, -10, 50] {
            b.extend(cs_int(v));
        }
        b.extend([12, 35, 14]);
        let charstrings = index(&[&notdef, &a, &b]);
        let mut private = Vec::new();
        private.extend(int(0)); // Subrs at the Private DICT's size, set below
        private.push(19);
        let strings = index(&[]);
        let global = index(&[]);
        // Layout: header, Name INDEX, Top DICT INDEX, String INDEX,
        // Global Subrs, charset, CharStrings, Private, Subrs.
        let header = [1u8, 0, 4, 4];
        let names = index(&[b"Sample"]);
        // charset, CharStrings (each an int and the operator), Private
        // (two ints and the operator): 6 + 6 + 11.
        let top_len = 23;
        let top_index_len = 2 + 1 + 8 + top_len;
        let charset_at = header.len() + names.len() + top_index_len + strings.len() + global.len();
        // charset format 0: glyph 1 is SID 34 ("A"), glyph 2 SID 35 ("B").
        let charset = [0u8, 0, 34, 0, 35];
        let charstrings_at = charset_at + charset.len();
        let private_at = charstrings_at + charstrings.len();
        let private_len = private.len();
        let mut private = Vec::new();
        private.extend(int(private_len as i32));
        private.push(19);
        let subrs = index(&[&subr]);
        let mut top = Vec::new();
        top.extend(int(charset_at as i32));
        top.push(15);
        top.extend(int(charstrings_at as i32));
        top.push(17);
        top.extend(int(private_len as i32));
        top.extend(int(private_at as i32));
        top.push(18);
        assert_eq!(top.len(), top_len);
        let tops = index(&[&top]);
        assert_eq!(tops.len(), top_index_len);
        let mut out = Vec::new();
        out.extend(header);
        out.extend(names);
        out.extend(tops);
        out.extend(strings);
        out.extend(global);
        out.extend(charset);
        out.extend(charstrings);
        out.extend(private);
        out.extend(subrs);
        out
    }

    #[test]
    fn a_small_font_is_read_and_its_glyphs_run() {
        let data = sample();
        let font = Cff::parse(&data).expect("the sample parses");
        assert_eq!(font.glyph_count(), 3);
        assert_eq!(font.glyph_by_name(b"A"), Some(1));
        assert_eq!(font.glyph_by_code(b'B'), Some(2), "the standard encoding through the charset");
        assert_eq!(font.glyph_name(1), Some(&b"A"[..]));
        let a = font.outline(1, 1000).unwrap();
        assert_eq!(a, alloc::vec![Segment::Move(100.0, 0.0), Segment::Line(500.0, 0.0), Segment::Line(500.0, 700.0), Segment::Line(100.0, 700.0), Segment::Close]);
        let b = font.outline(2, 1000).unwrap();
        assert_eq!(b.iter().filter(|s| matches!(s, Segment::Curve(..))).count(), 3);
        assert!(font.outline(1, 2).is_none(), "more points than allowed");
    }

    #[test]
    fn every_cut_and_changed_byte_is_no_panic() {
        let data = sample();
        for n in 0..data.len() {
            if let Some(f) = Cff::parse(&data[..n]) {
                for g in 0..3 {
                    let _ = f.outline(g, 1000);
                }
            }
            for v in [0u8, 1, 12, 28, 255, 0x80] {
                let mut d = data.clone();
                d[n] = v;
                if let Some(f) = Cff::parse(&d) {
                    for g in 0..3 {
                        let _ = f.outline(g, 1000);
                    }
                    let _ = f.glyph_by_name(b"A");
                }
            }
        }
    }
}
