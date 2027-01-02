//! Content streams run (ISO 32000-1, 8 and 9): a page's operators onto
//! a canvas, or into its text.
//!
//! What is drawn: paths (fills by both rules, strokes), colours (Gray,
//! RGB, CMYK, their Cal and ICC forms by component count, Indexed,
//! Separation and DeviceN as ink, Lab by its lightness), constant alpha,
//! clipping to the clip path's bounding box, form XObjects, pictures
//! (image XObjects and inline images; 1 to 16 bits a component, masks
//! and soft masks, DCT), text in every font `font` reads, Type 3 glyphs.
//! What is passed over: shadings and patterns (their areas are left
//! unpainted), blend modes, the optional-content switches (everything
//! is drawn), dash patterns (lines are solid).
//!
//! Every operator is counted against the document's work budget, every
//! fill and picture by the pixels it touched; forms and Type 3 glyphs
//! nest at most `Limits::forms` deep and never into themselves.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;

use crate::document::{Document, Page};
use crate::filter::PictureCodec;
use crate::font::{Font, Glyph, StandIns};
use crate::math::{abs, Matrix};
use crate::object::{Dict, Lexer, Object, Token};
use crate::raster::{self, Canvas, Rect, Segment, StrokeStyle};
use crate::{Error, Result};

/// One character of a page's text, where it is: its box as fractions of
/// the page as shown (0 to 1, y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextChar {
    pub c: char,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// The matrix from a page's default user space to a device of `width` x
/// `height` showing it whole (turned by its Rotate, y down).
pub fn page_matrix(page: &Page, width: f32, height: f32) -> Matrix {
    let [x0, y0, x1, y1] = page.bounds;
    let (w, h) = page.size();
    let (sx, sy) = (width / w, height / h);
    Matrix(match page.rotate {
        90 => [0.0, sy, sx, 0.0, -y0 * sx, -x0 * sy],
        180 => [-sx, 0.0, 0.0, sy, x1 * sx, -y0 * sy],
        270 => [0.0, -sy, -sx, 0.0, y1 * sx, x1 * sy],
        _ => [sx, 0.0, 0.0, -sy, -x0 * sx, y1 * sy],
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    Lab,
    /// Separation, DeviceN: the first tint as ink on white.
    Ink(usize),
    Indexed(Rc<Space>, u32, Rc<[u8]>),
    Pattern,
}

impl Space {
    fn components(&self) -> usize {
        match self {
            Space::Gray | Space::Indexed(..) | Space::Pattern => 1,
            Space::Rgb | Space::Lab => 3,
            Space::Cmyk => 4,
            Space::Ink(n) => *n,
        }
    }

    /// `v` (components 0 to 1; an index for Indexed) as RGB.
    fn rgb(&self, v: &[f32]) -> [u8; 3] {
        let c = |i: usize| v.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let b = |x: f32| (x * 255.0 + 0.5) as u8;
        match self {
            Space::Gray => [b(c(0)); 3],
            Space::Rgb => [b(c(0)), b(c(1)), b(c(2))],
            Space::Cmyk => {
                let k = c(3);
                [b((1.0 - c(0)) * (1.0 - k)), b((1.0 - c(1)) * (1.0 - k)), b((1.0 - c(2)) * (1.0 - k))]
            }
            Space::Lab => [b(v.first().copied().unwrap_or(0.0).clamp(0.0, 100.0) / 100.0); 3],
            Space::Ink(_) => [b(1.0 - c(0)); 3],
            Space::Indexed(base, hival, lookup) => {
                let i = (v.first().copied().unwrap_or(0.0).max(0.0) as u32).min(*hival) as usize;
                let n = base.components();
                let entry: Vec<f32> = (0..n).map(|k| f32::from(*lookup.get(i * n + k).unwrap_or(&0)) / 255.0).collect();
                base.rgb(&entry)
            }
            Space::Pattern => [128; 3],
        }
    }
}

#[derive(Clone)]
struct State<'a> {
    ctm: Matrix,
    fill: [u8; 3],
    stroke: [u8; 3],
    fill_alpha: f32,
    stroke_alpha: f32,
    fill_space: Space,
    stroke_space: Space,
    fill_pattern: bool,
    stroke_pattern: bool,
    line_width: f32,
    cap: u8,
    clip: Rect,
    font: Option<Rc<Font<'a>>>,
    size: f32,
    char_spacing: f32,
    word_spacing: f32,
    hscale: f32,
    leading: f32,
    rise: f32,
    render: u8,
}

/// Where the page goes.
pub enum Output<'c, 'p> {
    Canvas(&'c mut Canvas<'p>),
    Text(&'c mut Vec<TextChar>),
}

/// A picture decoded.
struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 4]>,
}

/// The most text characters one page gives.
pub const TEXT_MAX: usize = 200_000;
/// The fonts a renderer keeps loaded, and their bytes at most.
const FONTS_KEPT: usize = 64;
const FONT_BYTES_KEPT: usize = 48 << 20;
/// The pictures kept decoded for a page, in pixels.
const PICTURES_KEPT: u64 = 8 << 20;

/// Runs pages of one document: its fonts and pictures kept between them.
pub struct Renderer<'d, 'a> {
    doc: &'d Document<'a>,
    stand_ins: StandIns<'a>,
    fonts: BTreeMap<u32, Rc<Font<'a>>>,
    pictures: BTreeMap<u32, Rc<Picture>>,
    pictures_kept: u64,
}

impl<'d, 'a> Renderer<'d, 'a> {
    pub fn new(doc: &'d Document<'a>, stand_ins: StandIns<'a>) -> Renderer<'d, 'a> {
        Renderer { doc, stand_ins, fonts: BTreeMap::new(), pictures: BTreeMap::new(), pictures_kept: 0 }
    }

    /// Draws page `n` onto `canvas` (filled white first), scaled to fit it.
    pub fn render(&mut self, n: usize, canvas: &mut Canvas) -> Result<()> {
        let page = self.doc.page(n)?.clone();
        self.doc.budget.refill(&self.doc.limits);
        canvas.clear([255, 255, 255]);
        let m = page_matrix(&page, canvas.width as f32, canvas.height as f32);
        let clip = canvas.bounds();
        self.run_page(&page, m, clip, &mut Output::Canvas(canvas))
    }

    /// Page `n`'s text, in the order it is drawn.
    pub fn text(&mut self, n: usize) -> Result<Vec<TextChar>> {
        let page = self.doc.page(n)?.clone();
        self.doc.budget.refill(&self.doc.limits);
        let m = page_matrix(&page, 1.0, 1.0);
        let mut out = Vec::new();
        let clip = Rect { x0: -1.0, y0: -1.0, x1: 2.0, y1: 2.0 };
        self.run_page(&page, m, clip, &mut Output::Text(&mut out))?;
        Ok(out)
    }

    fn run_page(&mut self, page: &Page, m: Matrix, clip: Rect, out: &mut Output) -> Result<()> {
        let contents = self.doc.get_in(&page.dict, b"Contents");
        let mut data = Vec::new();
        let streams: Vec<Object> = match &contents {
            Object::Array(a) => a.iter().take(10_000).filter_map(|o| self.doc.resolve(o).ok()).collect(),
            other => alloc::vec![other.clone()],
        };
        for s in streams {
            if let Object::Stream(s) = s {
                // A broken stream among several: the others are drawn.
                if let Ok(d) = self.doc.decode(&s) {
                    data.extend_from_slice(&d);
                    data.push(b'\n');
                }
            }
        }
        let resources = page.resources.as_ref().and_then(|r| self.doc.resolve(r).ok()).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
        let state = State {
            ctm: m,
            fill: [0; 3],
            stroke: [0; 3],
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            fill_space: Space::Gray,
            stroke_space: Space::Gray,
            fill_pattern: false,
            stroke_pattern: false,
            line_width: 1.0,
            cap: 0,
            clip,
            font: None,
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            hscale: 1.0,
            leading: 0.0,
            rise: 0.0,
            render: 0,
        };
        let mut run = Run { r: self, out, text_last: None };
        let mut visiting = Vec::new();
        match run.content(&data, &resources, state, 0, &mut visiting) {
            // Too much work: what was drawn so far stays, and it is said.
            Err(e) => Err(e),
            Ok(()) => Ok(()),
        }
    }

    fn font(&mut self, object: &Object) -> Option<Rc<Font<'a>>> {
        if let Object::Ref(n, _) = object {
            if let Some(f) = self.fonts.get(n) {
                return Some(f.clone());
            }
        }
        let dict = self.doc.resolve(object).ok()?.as_dict()?.clone();
        let font = Rc::new(Font::load(self.doc, &dict, &self.stand_ins));
        if let Object::Ref(n, _) = object {
            // Bounded by count and by bytes (their programs and outlines,
            // as they are now): past either, all let go.
            let held: usize = self.fonts.values().map(|f| f.size()).sum();
            if self.fonts.len() >= FONTS_KEPT || held + font.size() > FONT_BYTES_KEPT {
                self.fonts.clear();
            }
            self.fonts.insert(*n, font.clone());
        }
        Some(font)
    }
}

struct Run<'r, 'd, 'a, 'c, 'p> {
    r: &'r mut Renderer<'d, 'a>,
    out: &'r mut Output<'c, 'p>,
    /// The last character's end and baseline (device), its size: for
    /// the spaces and line ends the text needs between runs.
    text_last: Option<(f32, f32, f32)>,
}

fn number(o: &Object) -> f32 {
    o.as_f32().unwrap_or(0.0)
}

impl<'a> Run<'_, '_, 'a, '_, '_> {
    fn doc(&self) -> &Document<'a> {
        self.r.doc
    }

    /// `category`/`name` in `resources` (Font, XObject, ExtGState,
    /// ColorSpace...), unresolved (its reference kept: a font's number).
    fn resource(&self, resources: &Dict, category: &[u8], name: &[u8]) -> Option<Object> {
        // Dictionary lookups are linear: each charged by the keys it may
        // pass (pdf-1's review, round 2: a resource dictionary of a
        // million keys, looked in by every operator). A budget used up
        // here stops the page at its next operator.
        let doc = self.doc();
        let _ = doc.budget.spend((resources.0.len() / 64) as u64);
        let cat = doc.get_in(resources, category);
        let cat = cat.as_dict()?;
        let _ = doc.budget.spend((cat.0.len() / 64) as u64);
        cat.get(name).cloned()
    }

    fn space(&self, object: &Object, resources: &Dict, depth: u32) -> Space {
        if depth > 4 {
            return Space::Gray;
        }
        let doc = self.doc();
        let object = doc.resolve(object).unwrap_or(Object::Null);
        let by_name = |n: &[u8]| -> Option<Space> {
            Some(match n {
                b"DeviceGray" | b"G" | b"CalGray" => Space::Gray,
                b"DeviceRGB" | b"RGB" | b"CalRGB" => Space::Rgb,
                b"DeviceCMYK" | b"CMYK" => Space::Cmyk,
                b"Pattern" => Space::Pattern,
                b"Lab" => Space::Lab,
                b"Indexed" | b"I" => Space::Gray,
                _ => return None,
            })
        };
        match &object {
            Object::Name(n) => by_name(n).or_else(|| self.resource(resources, b"ColorSpace", n).map(|o| self.space(&o, resources, depth + 1))).unwrap_or(Space::Gray),
            Object::Array(a) => {
                let family = a.first().and_then(|o| doc.resolve(o).ok()).and_then(|o| o.as_name().map(<[u8]>::to_vec)).unwrap_or_default();
                match &family[..] {
                    b"ICCBased" => {
                        let n = a.get(1).and_then(|o| doc.resolve(o).ok()).and_then(|o| o.as_dict().and_then(|d| d.get(b"N")).and_then(Object::as_int)).unwrap_or(3);
                        match n {
                            1 => Space::Gray,
                            4 => Space::Cmyk,
                            _ => Space::Rgb,
                        }
                    }
                    b"Indexed" | b"I" => {
                        let base = a.get(1).map(|b| self.space(b, resources, depth + 1)).unwrap_or(Space::Rgb);
                        let hival = a.get(2).and_then(|o| doc.resolve(o).ok()).and_then(|o| o.as_int()).unwrap_or(0).clamp(0, 255) as u32;
                        let lookup: Vec<u8> = match a.get(3).and_then(|o| doc.resolve(o).ok()) {
                            Some(Object::Str(s)) => s.to_vec(),
                            Some(Object::Stream(s)) => doc.decode(&s).unwrap_or_default(),
                            _ => Vec::new(),
                        };
                        Space::Indexed(Rc::new(base), hival, lookup.into())
                    }
                    b"Separation" => Space::Ink(1),
                    b"DeviceN" => Space::Ink(a.get(1).and_then(|o| doc.resolve(o).ok()).and_then(|o| o.as_array().map(<[Object]>::len)).unwrap_or(1).clamp(1, 32)),
                    b"Pattern" => Space::Pattern,
                    other => by_name(other).unwrap_or(Space::Gray),
                }
            }
            _ => Space::Gray,
        }
    }

    fn content(&mut self, data: &[u8], resources: &Dict, state: State<'a>, depth: u32, visiting: &mut Vec<u32>) -> Result<()> {
        let mut lexer = Lexer::new(data, 0);
        let mut operands: Vec<Object> = Vec::new();
        let mut stack: Vec<State<'a>> = Vec::new();
        let mut gs = state;
        let mut path: Vec<Segment> = Vec::new();
        let (mut cx, mut cy) = (0.0f32, 0.0f32);
        let mut clip_next: Option<bool> = None;
        let mut tm = Matrix::IDENTITY;
        let mut tlm = Matrix::IDENTITY;
        while let Some(token) = lexer.token() {
            let op = match token {
                Token::Keyword(k) if !matches!(k, b"true" | b"false" | b"null") => k,
                t => {
                    if operands.len() < 512 {
                        operands.push(lexer.object_from(t, 16).unwrap_or(Object::Null));
                    }
                    continue;
                }
            };
            self.doc().budget.spend(1)?;
            let f = |i: usize| operands.get(i).map(number).unwrap_or(0.0);
            match op {
                b"q" => {
                    if stack.len() < 256 {
                        stack.push(gs.clone());
                    }
                }
                b"Q" => {
                    if let Some(s) = stack.pop() {
                        gs = s;
                    }
                }
                b"cm" if operands.len() >= 6 => {
                    let m = Matrix([f(0), f(1), f(2), f(3), f(4), f(5)]);
                    if m.is_finite() {
                        gs.ctm = m.then(&gs.ctm);
                    }
                }
                b"w" => gs.line_width = f(0).max(0.0),
                b"J" => gs.cap = f(0).clamp(0.0, 2.0) as u8,
                b"gs" => {
                    if let Some(name) = operands.first().and_then(Object::as_name) {
                        if let Some(d) = self.resource(resources, b"ExtGState", name).and_then(|o| self.doc().resolve(&o).ok()) {
                            if let Some(d) = d.as_dict() {
                                self.doc().budget.spend((d.0.len() / 8) as u64)?;
                                if let Some(a) = d.get(b"ca").and_then(Object::as_f32) {
                                    gs.fill_alpha = a.clamp(0.0, 1.0);
                                }
                                if let Some(a) = d.get(b"CA").and_then(Object::as_f32) {
                                    gs.stroke_alpha = a.clamp(0.0, 1.0);
                                }
                                if let Some(w) = d.get(b"LW").and_then(Object::as_f32) {
                                    gs.line_width = w.max(0.0);
                                }
                                if let Some(Object::Array(fa)) = d.get(b"Font") {
                                    if let (Some(font), Some(size)) = (fa.first(), fa.get(1).and_then(Object::as_f32)) {
                                        gs.font = self.r.font(font);
                                        gs.size = size;
                                    }
                                }
                            }
                        }
                    }
                }
                b"m" => {
                    (cx, cy) = (f(0), f(1));
                    if path.len() < raster::EDGES_MAX {
                        path.push(Segment::Move(cx, cy));
                    }
                }
                b"l" => {
                    (cx, cy) = (f(0), f(1));
                    if path.len() < raster::EDGES_MAX {
                        path.push(Segment::Line(cx, cy));
                    }
                }
                b"c" | b"v" | b"y" => {
                    let (x1, y1, x2, y2, x3, y3) = match op {
                        b"c" => (f(0), f(1), f(2), f(3), f(4), f(5)),
                        b"v" => (cx, cy, f(0), f(1), f(2), f(3)),
                        _ => (f(0), f(1), f(2), f(3), f(2), f(3)),
                    };
                    (cx, cy) = (x3, y3);
                    if path.len() < raster::EDGES_MAX {
                        path.push(Segment::Curve(x1, y1, x2, y2, x3, y3));
                    }
                }
                b"h" if path.len() < raster::EDGES_MAX => path.push(Segment::Close),
                b"re" => {
                    let (x, y, w, h) = (f(0), f(1), f(2), f(3));
                    if path.len() < raster::EDGES_MAX {
                        path.extend([Segment::Move(x, y), Segment::Line(x + w, y), Segment::Line(x + w, y + h), Segment::Line(x, y + h), Segment::Close]);
                    }
                    (cx, cy) = (x, y);
                }
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    if matches!(op, b"s" | b"b" | b"b*") {
                        path.push(Segment::Close);
                    }
                    let fill = matches!(op, b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*");
                    let stroke = matches!(op, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
                    let even_odd = matches!(op, b"f*" | b"B*" | b"b*");
                    if let Output::Canvas(canvas) = self.out {
                        if fill && !gs.fill_pattern {
                            let polys = raster::flatten(&path, &gs.ctm);
                            let work = canvas.fill_within(&polys, even_odd, gs.fill, gs.fill_alpha, &gs.clip, self.r.doc.budget.left().saturating_mul(256));
                            self.r.doc.budget.spend(work / 256)?;
                        }
                        if stroke && !gs.stroke_pattern {
                            let polys = raster::stroke(&path, &gs.ctm, StrokeStyle { width: gs.line_width, cap: gs.cap });
                            let work = canvas.fill_within(&polys, false, gs.stroke, gs.stroke_alpha, &gs.clip, self.r.doc.budget.left().saturating_mul(256));
                            self.r.doc.budget.spend(work / 256)?;
                        }
                    }
                    if let Some(_even_odd) = clip_next.take() {
                        // The clip path's bounding box (a rectangle's is
                        // exact; any other shape is clipped to its box).
                        let b = raster::bounds(&raster::flatten(&path, &gs.ctm)).unwrap_or(Rect { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 });
                        gs.clip = gs.clip.intersect(&b);
                    }
                    path.clear();
                }
                b"W" => clip_next = Some(false),
                b"W*" => clip_next = Some(true),
                // Colours.
                b"g" | b"G" | b"rg" | b"RG" | b"k" | b"K" => {
                    let space = match op {
                        b"g" | b"G" => Space::Gray,
                        b"rg" | b"RG" => Space::Rgb,
                        _ => Space::Cmyk,
                    };
                    let v: Vec<f32> = (0..space.components()).map(f).collect();
                    let rgb = space.rgb(&v);
                    if op[0].is_ascii_lowercase() {
                        gs.fill = rgb;
                        gs.fill_space = space;
                        gs.fill_pattern = false;
                    } else {
                        gs.stroke = rgb;
                        gs.stroke_space = space;
                        gs.stroke_pattern = false;
                    }
                }
                b"cs" | b"CS" => {
                    let space = operands.first().map(|o| self.space(o, resources, 0)).unwrap_or(Space::Gray);
                    let initial: Vec<f32> = match &space {
                        Space::Cmyk => alloc::vec![0.0, 0.0, 0.0, 1.0],
                        Space::Ink(_) => alloc::vec![1.0],
                        _ => alloc::vec![0.0],
                    };
                    let rgb = space.rgb(&initial);
                    let pattern = space == Space::Pattern;
                    if op == b"cs" {
                        (gs.fill, gs.fill_space, gs.fill_pattern) = (rgb, space, pattern);
                    } else {
                        (gs.stroke, gs.stroke_space, gs.stroke_pattern) = (rgb, space, pattern);
                    }
                }
                b"sc" | b"scn" | b"SC" | b"SCN" => {
                    let fill = op[0] == b's';
                    let space = if fill { gs.fill_space.clone() } else { gs.stroke_space.clone() };
                    // A pattern's name: not painted (patterns not drawn).
                    let pattern = operands.last().is_some_and(|o| o.as_name().is_some()) || space == Space::Pattern;
                    let v: Vec<f32> = operands.iter().filter_map(Object::as_f32).collect();
                    let rgb = space.rgb(&v);
                    if fill {
                        (gs.fill, gs.fill_pattern) = (rgb, pattern);
                    } else {
                        (gs.stroke, gs.stroke_pattern) = (rgb, pattern);
                    }
                }
                // Text.
                b"BT" => {
                    tm = Matrix::IDENTITY;
                    tlm = Matrix::IDENTITY;
                }
                b"ET" => {}
                b"Tc" => gs.char_spacing = f(0),
                b"Tw" => gs.word_spacing = f(0),
                b"Tz" => gs.hscale = f(0) / 100.0,
                b"TL" => gs.leading = f(0),
                b"Ts" => gs.rise = f(0),
                b"Tr" => gs.render = f(0).clamp(0.0, 7.0) as u8,
                b"Tf" => {
                    if let Some(name) = operands.first().and_then(Object::as_name) {
                        gs.font = self.resource(resources, b"Font", name).and_then(|o| self.r.font(&o));
                    }
                    gs.size = f(1);
                }
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        gs.leading = -f(1);
                    }
                    tlm = Matrix([1.0, 0.0, 0.0, 1.0, f(0), f(1)]).then(&tlm);
                    tm = tlm;
                }
                b"Tm" if operands.len() >= 6 => {
                    let m = Matrix([f(0), f(1), f(2), f(3), f(4), f(5)]);
                    if m.is_finite() {
                        tlm = m;
                        tm = m;
                    }
                }
                b"T*" => {
                    tlm = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, -gs.leading]).then(&tlm);
                    tm = tlm;
                }
                b"Tj" | b"'" | b"\"" | b"TJ" => {
                    if op == b"\"" {
                        gs.word_spacing = f(0);
                        gs.char_spacing = f(1);
                    }
                    if matches!(op, b"'" | b"\"") {
                        tlm = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, -gs.leading]).then(&tlm);
                        tm = tlm;
                    }
                    let items: Vec<Object> = match (op, operands.last()) {
                        (b"TJ", Some(Object::Array(a))) => a.to_vec(),
                        (_, Some(o)) => alloc::vec![o.clone()],
                        _ => Vec::new(),
                    };
                    for item in items {
                        match item {
                            Object::Str(s) => self.show(&s, &gs, &mut tm, resources, depth, visiting)?,
                            o => {
                                let adjust = number(&o);
                                tm = Matrix([1.0, 0.0, 0.0, 1.0, -adjust / 1000.0 * gs.size * gs.hscale, 0.0]).then(&tm);
                            }
                        }
                    }
                }
                // Pictures and forms.
                b"Do" => {
                    if let Some(name) = operands.first().and_then(Object::as_name) {
                        if let Some(o) = self.resource(resources, b"XObject", name) {
                            // Its dictionary is looked in a dozen times.
                            if let Ok(x) = self.doc().resolve(&o) {
                                if let Some(d) = x.as_dict() {
                                    self.doc().budget.spend((d.0.len() / 4) as u64)?;
                                }
                            }
                            self.xobject(&o, resources, &gs, depth, visiting)?;
                        }
                    }
                }
                b"BI" => {
                    self.inline_image(&mut lexer, resources, &gs)?;
                }
                _ => {}
            }
            operands.clear();
            lexer.items = 0;
        }
        Ok(())
    }

    /// One string of text shown, the text matrix moved past it.
    fn show(&mut self, bytes: &[u8], gs: &State<'a>, tm: &mut Matrix, resources: &Dict, depth: u32, visiting: &mut Vec<u32>) -> Result<()> {
        let Some(font) = gs.font.clone() else { return Ok(()) };
        for (code, length) in font.codes(bytes) {
            self.doc().budget.spend(1)?;
            let w = font.width(code) / 1000.0;
            let scale = Matrix([gs.size * gs.hscale, 0.0, 0.0, gs.size, 0.0, gs.rise]);
            let trm = scale.then(tm).then(&gs.ctm);
            let visible = !matches!(gs.render, 3 | 7);
            match self.out {
                Output::Canvas(_) if visible => {
                    if let Some(t3) = &font.type3 {
                        if let Some(proc_) = t3.procs.get(&(code as u8)).cloned() {
                            let m = t3.matrix.then(&trm);
                            let res = t3.resources.as_ref().and_then(|r| self.doc().resolve(r).ok()).and_then(|r| r.as_dict().cloned()).unwrap_or_else(|| resources.clone());
                            let mut glyph_state = gs.clone();
                            glyph_state.ctm = m;
                            glyph_state.font = None;
                            self.form_like(&proc_, &res, glyph_state, depth, visiting)?;
                        }
                    } else if let Glyph::Id(g) = font.glyph(code) {
                        if let Some(outline) = font.outline(g) {
                            self.r.doc.budget.spend(outline.len() as u64 / 8)?;
                            if let Output::Canvas(canvas) = self.out {
                                let polys = raster::flatten(&outline, &trm);
                                let work = canvas.fill_within(&polys, false, gs.fill, gs.fill_alpha, &gs.clip, self.r.doc.budget.left().saturating_mul(256));
                                self.r.doc.budget.spend(work / 256)?;
                            }
                        }
                    }
                }
                Output::Text(text) => {
                    let chars = font.chars(code);
                    let (x0, y0) = trm.apply(0.0, -0.2);
                    let (x1, y1) = trm.apply(w.max(0.1), 0.8);
                    let (bx0, bx1, by0, by1) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
                    let (base_x, base_y) = trm.apply(0.0, 0.0);
                    let size = abs(by1 - by0).max(1e-6);
                    if let Some((end_x, line_y, last_size)) = self.text_last {
                        if abs(base_y - line_y) > 0.5 * last_size.max(size) {
                            push_char(text, '\n', bx0, by0, bx0, by1);
                        } else if base_x - end_x > 0.15 * size && text.last().is_some_and(|c| c.c != ' ') {
                            push_char(text, ' ', end_x, by0, base_x, by1);
                        }
                    }
                    let n = chars.len().max(1) as f32;
                    for (i, &c) in chars.iter().enumerate() {
                        let (a, b) = (bx0 + (bx1 - bx0) * i as f32 / n, bx0 + (bx1 - bx0) * (i + 1) as f32 / n);
                        if !c.is_control() {
                            push_char(text, c, a, by0, b, by1);
                        }
                    }
                    let (end_x, _) = trm.apply(w, 0.0);
                    self.text_last = Some((end_x, base_y, size));
                }
                _ => {}
            }
            let spacing = gs.char_spacing + if font.is_space(code, length) { gs.word_spacing } else { 0.0 };
            if font.vertical {
                let ty = -w * gs.size + spacing;
                *tm = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, ty]).then(tm);
            } else {
                let tx = (w * gs.size + spacing) * gs.hscale;
                *tm = Matrix([1.0, 0.0, 0.0, 1.0, tx, 0.0]).then(tm);
            }
        }
        Ok(())
    }

    fn xobject(&mut self, object: &Object, resources: &Dict, gs: &State<'a>, depth: u32, visiting: &mut Vec<u32>) -> Result<()> {
        let Ok(Object::Stream(stream)) = self.doc().resolve(object) else { return Ok(()) };
        let subtype = stream.dict.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
        match subtype {
            b"Image" => {
                if let Output::Canvas(_) = self.out {
                    let number = if let Object::Ref(n, _) = object { Some(*n) } else { None };
                    if let Some(picture) = self.picture(&stream.dict, self.doc().raw(&stream), resources, gs, number) {
                        self.draw_picture(&picture, gs)?;
                    }
                }
                Ok(())
            }
            b"Form" => {
                let mut state = gs.clone();
                if let Some(Object::Array(m)) = stream.dict.get(b"Matrix").map(|o| self.doc().resolve(o).unwrap_or(Object::Null)) {
                    if m.len() == 6 {
                        let v: Vec<f32> = m.iter().map(number).collect();
                        let m = Matrix([v[0], v[1], v[2], v[3], v[4], v[5]]);
                        if m.is_finite() {
                            state.ctm = m.then(&gs.ctm);
                        }
                    }
                }
                if let Some(Object::Array(b)) = stream.dict.get(b"BBox").map(|o| self.doc().resolve(o).unwrap_or(Object::Null)) {
                    if b.len() == 4 {
                        let v: Vec<f32> = b.iter().map(number).collect();
                        let bbox = alloc::vec![Segment::Move(v[0], v[1]), Segment::Line(v[2], v[1]), Segment::Line(v[2], v[3]), Segment::Line(v[0], v[3]), Segment::Close];
                        if let Some(r) = raster::bounds(&raster::flatten(&bbox, &state.ctm)) {
                            state.clip = state.clip.intersect(&r);
                        }
                    }
                }
                let res = stream.dict.get(b"Resources").and_then(|r| self.doc().resolve(r).ok()).and_then(|r| r.as_dict().cloned()).unwrap_or_else(|| resources.clone());
                let number = if let Object::Ref(n, _) = object { Some(*n) } else { None };
                if let Some(n) = number {
                    if visiting.contains(&n) {
                        return Ok(()); // a form drawing itself
                    }
                    visiting.push(n);
                }
                let done = self.form_like(&Object::Stream(stream.clone()), &res, state, depth, visiting);
                if number.is_some() {
                    visiting.pop();
                }
                done
            }
            _ => Ok(()),
        }
    }

    /// A form's (or a Type 3 glyph's) content, run in `state`.
    fn form_like(&mut self, object: &Object, resources: &Dict, state: State<'a>, depth: u32, visiting: &mut Vec<u32>) -> Result<()> {
        if depth >= self.doc().limits.forms {
            return Ok(());
        }
        if let Object::Ref(n, _) = object {
            if visiting.contains(n) {
                return Ok(());
            }
        }
        let Ok(Object::Stream(s)) = self.doc().resolve(object) else { return Ok(()) };
        let Ok(data) = self.doc().decode(&s) else { return Ok(()) };
        let saved = self.text_last;
        let done = self.content(&data, resources, state, depth + 1, visiting);
        if let Output::Canvas(_) = self.out {
            self.text_last = saved;
        }
        done
    }

    fn draw_picture(&mut self, picture: &Picture, gs: &State<'a>) -> Result<()> {
        if let Output::Canvas(canvas) = self.out {
            let work = canvas.picture(picture.width, picture.height, &picture.pixels, &gs.ctm, gs.fill_alpha, &gs.clip);
            // A unit for 64 pixels, as fills are charged.
            self.r.doc.budget.spend(work / 64)?;
        }
        Ok(())
    }

    fn inline_image(&mut self, lexer: &mut Lexer, resources: &Dict, gs: &State<'a>) -> Result<()> {
        let mut dict = Dict::default();
        loop {
            match lexer.token() {
                None => return Ok(()),
                Some(Token::Keyword(b"ID")) => break,
                Some(Token::Name(key)) => {
                    let value = lexer.object(8).unwrap_or(Object::Null);
                    if dict.0.len() < 64 {
                        dict.0.push((key, value));
                    }
                }
                Some(_) => {}
            }
        }
        // One white-space byte after ID, then the data.
        let start = (lexer.pos + 1).min(lexer.data.len());
        let get = |long: &[u8], short: &[u8]| dict.get(long).or_else(|| dict.get(short)).cloned();
        let filtered = get(b"Filter", b"F").is_some();
        let w = get(b"Width", b"W").and_then(|o| o.as_int()).unwrap_or(0);
        let h = get(b"Height", b"H").and_then(|o| o.as_int()).unwrap_or(0);
        let bpc = get(b"BitsPerComponent", b"BPC").and_then(|o| o.as_int()).unwrap_or(1);
        let mask = get(b"ImageMask", b"IM").is_some_and(|o| o == Object::Bool(true));
        let comps = if mask { 1 } else { get(b"ColorSpace", b"CS").map(|o| self.space(&o, resources, 0).components()).unwrap_or(1) as i64 };
        let side = i64::from(self.doc().limits.picture_side);
        let length = if !filtered && (1..=side).contains(&w) && (1..=side).contains(&h) && (1..=16).contains(&bpc) {
            // Each at most 16384 x 32 x 16: no overflow.
            usize::try_from((w * comps.min(32) * bpc + 7) / 8 * h).ok().filter(|&n| n <= lexer.data.len() - start)
        } else {
            None
        };
        let end = match length {
            Some(n) => start + n,
            None => {
                // "EI" after white space, then white space or the end.
                let data = lexer.data;
                let mut p = start;
                loop {
                    let Some(q) = data[p.min(data.len())..].windows(2).position(|x| x == b"EI") else { break data.len() };
                    let q = p + q;
                    if q > start && crate::object::is_white(data[q - 1]) && data.get(q + 2).is_none_or(|&b| crate::object::is_white(b)) {
                        break q - 1;
                    }
                    p = q + 2;
                }
            }
        };
        let raw = &lexer.data[start..end.max(start)];
        lexer.pos = end;
        // Past the EI.
        let save = lexer.pos;
        match lexer.token() {
            Some(Token::Keyword(b"EI")) => {}
            _ => lexer.pos = save,
        }
        if let Output::Canvas(_) = self.out {
            // The abbreviations as their names, for `picture`.
            let mut full = Dict::default();
            for (k, v) in &dict.0 {
                let long: &[u8] = match &k[..] {
                    b"W" => b"Width",
                    b"H" => b"Height",
                    b"BPC" => b"BitsPerComponent",
                    b"CS" => b"ColorSpace",
                    b"IM" => b"ImageMask",
                    b"D" => b"Decode",
                    b"F" => b"Filter",
                    b"DP" => b"DecodeParms",
                    other => other,
                };
                let v = match (long, v) {
                    (b"Filter", Object::Name(n)) => Object::Name(long_filter(n)),
                    (b"Filter", Object::Array(a)) => Object::Array(Rc::new(a.iter().map(|o| match o { Object::Name(n) => Object::Name(long_filter(n)), o => o.clone() }).collect())),
                    _ => v.clone(),
                };
                full.0.push((long.into(), v));
            }
            if let Some(picture) = self.picture(&full, raw, resources, gs, None) {
                self.draw_picture(&picture, gs)?;
            }
        }
        Ok(())
    }

    /// A picture decoded to RGBA (kept for its object number); None if it
    /// cannot be read - it is then not drawn.
    fn picture(&mut self, dict: &Dict, raw: &[u8], resources: &Dict, gs: &State<'a>, kept_as: Option<u32>) -> Option<Rc<Picture>> {
        let mask = dict.get(b"ImageMask").is_some_and(|o| *o == Object::Bool(true));
        if let (Some(n), false) = (kept_as, mask) {
            if let Some(p) = self.r.pictures.get(&n) {
                return Some(p.clone());
            }
        }
        let doc = self.doc();
        let limits = doc.limits;
        let int = |k: &[u8]| doc.get_in(dict, k).as_int();
        let (w, h) = (int(b"Width")?, int(b"Height")?);
        if w <= 0 || h <= 0 || w > i64::from(limits.picture_side) || h > i64::from(limits.picture_side) || (w * h) as u64 > limits.picture_pixels {
            return None;
        }
        let (w, h) = (w as u32, h as u32);
        let (data, codec) = doc.decode_bytes(raw, dict).ok()?;
        let mut pixels: Vec<[u8; 4]> = match codec {
            Some(PictureCodec::Dct) => {
                let p = image::jpeg::decode(&data, image::Limits { side: limits.picture_side, pixels: limits.picture_pixels }).ok()?;
                doc.budget.decoded(p.pixels.len() * 4).ok()?;
                if p.width != w || p.height != h {
                    // The JPEG's own size wins.
                    return self.keep(kept_as, Picture { width: p.width, height: p.height, pixels: p.pixels }, mask);
                }
                p.pixels
            }
            Some(PictureCodec::Unsupported) => return None,
            None => {
                let bpc = if mask { 1 } else { int(b"BitsPerComponent").unwrap_or(8) };
                if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
                    return None;
                }
                let space = if mask { Space::Gray } else { self.space(&dict.get(b"ColorSpace").cloned().unwrap_or(Object::Name(b"DeviceGray"[..].into())), resources, 0) };
                let n = space.components();
                let decode: Vec<f32> = doc.get_in(dict, b"Decode").as_array().map(|a| a.iter().map(number).collect()).unwrap_or_default();
                let max = ((1u32 << bpc) - 1) as f32;
                let row = (w as usize * n * bpc as usize).div_ceil(8);
                let mut out = Vec::with_capacity(w as usize * h as usize);
                let mut v = alloc::vec![0f32; n];
                let sample = |bytes: &[u8], bit: usize| -> u32 {
                    match bpc {
                        8 => u32::from(*bytes.get(bit / 8).unwrap_or(&0)),
                        16 => u32::from(*bytes.get(bit / 8).unwrap_or(&0)),
                        _ => {
                            let b = u32::from(*bytes.get(bit / 8).unwrap_or(&0));
                            (b >> (8 - bpc as usize - bit % 8)) & ((1 << bpc) - 1)
                        }
                    }
                };
                let bpc_u = bpc as usize;
                let indexed = matches!(space, Space::Indexed(..));
                for y in 0..h as usize {
                    let line = data.get(y * row..(y + 1) * row).unwrap_or(&[]);
                    for x in 0..w as usize {
                        for (k, slot) in v.iter_mut().enumerate() {
                            let s = sample(line, (x * n + k) * bpc_u) as f32;
                            let s = if bpc == 16 { s / 255.0 * max } else { s };
                            *slot = match (decode.get(2 * k), decode.get(2 * k + 1)) {
                                (Some(&d0), Some(&d1)) => d0 + s * (d1 - d0) / max,
                                _ if indexed => s,
                                _ => s / max,
                            };
                        }
                        if mask {
                            // 0 paints, unless Decode is [1 0].
                            let paints = v[0] < 0.5;
                            out.push(if paints { [gs.fill[0], gs.fill[1], gs.fill[2], 255] } else { [0, 0, 0, 0] });
                        } else {
                            let [r, g, b] = space.rgb(&v);
                            out.push([r, g, b, 255]);
                        }
                    }
                    if y % 64 == 0 {
                        doc.budget.spend(w as u64 / 16).ok()?;
                    }
                }
                out
            }
        };
        // A soft mask: its gray as each pixel's alpha.
        if let Object::Stream(smask) = doc.get_in(dict, b"SMask") {
            let sd = &smask.dict;
            let (sw, sh) = (doc.get_in(sd, b"Width").as_int().unwrap_or(0), doc.get_in(sd, b"Height").as_int().unwrap_or(0));
            let bpc = doc.get_in(sd, b"BitsPerComponent").as_int().unwrap_or(8);
            if (1..=i64::from(limits.picture_side)).contains(&sw) && (1..=i64::from(limits.picture_side)).contains(&sh) && bpc == 8 && (sw * sh) as u64 <= limits.picture_pixels {
                if let Ok((alpha, None)) = doc.decode_picture(&smask) {
                    let (sw, sh) = (sw as usize, sh as usize);
                    for y in 0..h as usize {
                        for x in 0..w as usize {
                            let (ax, ay) = (x * sw / w as usize, y * sh / h as usize);
                            if let (Some(a), Some(px)) = (alpha.get(ay * sw + ax), pixels.get_mut(y * w as usize + x)) {
                                px[3] = *a;
                            }
                        }
                    }
                }
            }
        }
        self.keep(kept_as, Picture { width: w, height: h, pixels }, mask)
    }

    fn keep(&mut self, number: Option<u32>, picture: Picture, mask: bool) -> Option<Rc<Picture>> {
        let picture = Rc::new(picture);
        let size = u64::from(picture.width) * u64::from(picture.height);
        if let (Some(n), false) = (number, mask) {
            if self.r.pictures_kept + size > PICTURES_KEPT {
                self.r.pictures.clear();
                self.r.pictures_kept = 0;
            }
            if size <= PICTURES_KEPT {
                self.r.pictures.insert(n, picture.clone());
                self.r.pictures_kept += size;
            }
        }
        Some(picture)
    }
}

fn long_filter(n: &[u8]) -> Rc<[u8]> {
    let long: &[u8] = match n {
        b"AHx" => b"ASCIIHexDecode",
        b"A85" => b"ASCII85Decode",
        b"LZW" => b"LZWDecode",
        b"Fl" => b"FlateDecode",
        b"RL" => b"RunLengthDecode",
        b"DCT" => b"DCTDecode",
        b"CCF" => b"CCITTFaxDecode",
        other => other,
    };
    long.into()
}

fn push_char(text: &mut Vec<TextChar>, c: char, x0: f32, y0: f32, x1: f32, y1: f32) {
    if text.len() >= TEXT_MAX {
        return;
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return;
    }
    let clamp = |v: f32| v.clamp(0.0, 1.0);
    text.push(TextChar { c, x0: clamp(x0.min(x1)), y0: clamp(y0.min(y1)), x1: clamp(x0.max(x1)), y1: clamp(y0.max(y1)) });
}

/// Stops an unused warning for `Error` in builds where only `Result` is used.
#[allow(dead_code)]
fn _error(e: Error) -> Error {
    e
}
