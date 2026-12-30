//! Characters beyond ASCII in a grid of cells (K43, K117): the terminal,
//! the editor and the toolkit draw ASCII in TheTaaJ's own 5x8 font, as
//! before, and everything else with TrueType glyphs (`ttf`), sized and
//! placed to sit among them.
//!
//! - **The fonts.** DejaVu Sans Mono draws first, then DejaVu Sans
//!   (Hebrew, more Arabic): both built into the program. What neither has
//!   - Chinese, Japanese, Korean, the Indian scripts, Thai - is in a font
//!   on the disk (`/fonts`, `FontFiles`), loaded the first time a
//!   character of it is drawn (the user's decision of 2026-11-30): until
//!   then only its character map is read, to know what it has. A
//!   character no font has is a box, as fonts show a missing glyph.
//! - **The cells.** A character takes the cells `script::cells` says: a
//!   Chinese character two, a mark none - drawn with the letter before
//!   it. A cluster (a letter and its accents, an Indic syllable) is drawn
//!   as one, shaped (`ttf::shape`), across the cells its characters take.
//! - **The order.** `line` lays a line out: Arabic's letters joined,
//!   Hebrew and Arabic run right to left (the bidirectional algorithm,
//!   `script::bidi`), brackets mirrored there - the clusters in the order
//!   they are shown, each at its first cell.
//!
//! The built-in fonts' capitals are as tall as the bitmap font's (9.6
//! pixels per em for each font pixel), on its baseline. A font from the
//! disk is sized to fit its own line - its typographic ascender to its
//! descender - in the cell, on the same baseline.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use gfx::{Format, Rect, Surface};
use script::{arabic, bidi, cluster, Bidi};
use ttf::{rasterise_with, CharMap, Font, Glyph, Render};

/// Glyphs kept, drawn once each: a screen of text uses a few hundred.
const KEEP: usize = 512;
/// `Glyphs::places`' slots: twice KEEP, so that few glyphs share one.
const PLACES: usize = 1024;
const _: () = assert!(KEEP < u16::MAX as usize);

/// A glyph's slot in `Glyphs::places`: its font, glyph and size hashed
/// (FNV-1a).
fn place_of(font: usize, glyph: u16, size: u32) -> usize {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for word in [font as u64, u64::from(glyph), u64::from(size)] {
        hash ^= word;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    (hash ^ (hash >> 32)) as usize % PLACES
}

/// While the disk's fonts cannot be listed, how many characters go
/// without before they are asked for again.
const RETRY: u32 = 64;

/// The largest font file read from the disk: Noto Sans CJK's subset is
/// 3.4 MB (fonts/README.txt).
const FILE_MAX: u64 = 8 << 20;

/// DejaVu Sans Mono's other faces, on the disk (term-14): bold, oblique
/// and bold oblique - the same characters as the built-in regular face
/// (tools/make-fonts.py's MONO). Not fallbacks for characters: only
/// drawn in for text in those styles.
pub const STYLE_FONTS: [&str; 3] = ["DejaVuSansMono-Bold.ttf", "DejaVuSansMono-Oblique.ttf", "DejaVuSansMono-BoldOblique.ttf"];

/// Where the style faces' fonts are numbered (`Glyphs::font`), past any
/// count of the disk's.
const STYLED: usize = 1 << 16;

/// A style face (term-14), loaded only when asked (`load_styles`), never
/// while a glyph is drawn: a cell drawn in a style before it is loaded,
/// or whose face is damaged or missing, has bold and italic made from the
/// regular face, as before.
enum Styled {
    /// Not drawn in yet.
    Unwanted,
    /// Text in it was drawn: to be loaded at `load_styles`.
    Wanted,
    Loaded(Font<'static>),
    /// Not there, not read, or not a font this reads: never asked again.
    Failed,
}

/// Where a program's fonts come from (`/fonts` on the disk): implemented
/// by the program, with its file service (`taaj::fonts`).
pub trait FontFiles {
    /// The names of the font files there are; None if they cannot be
    /// asked for now (the file service is not up yet, or is being
    /// replaced) - they are asked for again later.
    fn names(&mut self) -> Option<Vec<String>>;
    /// Bytes of `name` from `offset`, as many as fit in `out` (fewer at
    /// its end); None if it cannot be read.
    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Option<usize>;
    /// Its size in bytes.
    fn size(&mut self, name: &str) -> Option<u64>;
    /// A line for the program's log: a font loaded, or not.
    fn note(&mut self, _line: &str) {}
}

/// A font on the disk: its character map, and the font once loaded.
struct OnDisk {
    name: String,
    map: CharMap,
    font: Option<Font<'static>>,
    /// It is not a font this reads: not tried again.
    broken: bool,
    /// It could not be read (the file service did not answer in time):
    /// how many more times it is wanted before it is read again - not
    /// at every character, or a stuck service would stop the drawing
    /// each time.
    wait: u32,
}

struct Kept {
    font: usize,
    glyph: u16,
    size: u32,
    drawn: Option<Glyph>,
}

/// The fonts, and the size they are drawn at for cells of a scale.
pub struct Glyphs {
    /// The built-in fonts: DejaVu Sans Mono, then DejaVu Sans.
    built_in: Vec<Font<'static>>,
    disk: Vec<OnDisk>,
    files: Option<Box<dyn FontFiles>>,
    /// The disk's fonts have been looked for.
    looked: bool,
    /// Characters no font had since the disk could not be asked: after
    /// RETRY of them it is asked again.
    misses: u32,
    kept: Vec<Kept>,
    /// Where in `kept` a glyph was put, by its key's hash (gui-fast-1):
    /// the place plus one, 0 for none - a glyph found in one look, not by
    /// going through up to KEEP of them for every one drawn. A place
    /// another glyph took since is told by its key, and then `kept` is
    /// gone through as before.
    places: Box<[u16; PLACES]>,
    /// Where the next glyph kept goes once `kept` is full: the oldest
    /// is replaced (it was taken out, and every one after it moved down).
    next: usize,
    /// Pixels per em of the built-in fonts: the bitmap font's capitals
    /// are 7 font pixels tall, DejaVu's 0.729 em - so 9.6 pixels per em
    /// for each font pixel.
    size: u32,
    /// The bitmap font's baseline, below a cell's top: under its seventh
    /// row, where ',' and 'g' go on into the eighth.
    baseline: i32,
    /// ASCII is drawn here too (K272: the terminal's TrueType face), not
    /// left to the caller's bitmap font.
    ascii: bool,
    /// The look glyphs are drawn in (K272, for K269's attributes): bold
    /// and italic made from the one face there is (`put`).
    bold: bool,
    italic: bool,
    /// How glyphs are drawn (text-1): hinted and darkened, in grey,
    /// unless `set_render` says otherwise.
    render: Render,
    /// The style faces (term-14), in STYLE_FONTS' order.
    styles: [Styled; 3],
}

/// One cluster of a line, as shown: characters `start..end` of the
/// line's `chars`, at cell `cell` from its left, `cells` wide.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Item {
    pub start: usize,
    pub end: usize,
    pub cell: usize,
    pub cells: usize,
    /// It runs right to left (its level is odd).
    pub rtl: bool,
}

/// A line laid out: its characters as drawn (Arabic's in their joined
/// forms, brackets mirrored where they run right to left), and its
/// clusters in the order shown, left to right.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Line {
    pub chars: Vec<char>,
    pub items: Vec<Item>,
    /// The cells it takes.
    pub cells: usize,
}

impl Line {
    /// The item that holds character `n` (of the text as given), if any.
    pub fn item_of(&self, n: usize) -> Option<&Item> {
        self.items.iter().find(|item| (item.start..item.end).contains(&n))
    }

    /// The cell character `n` is shown at: its cluster's first cell (or,
    /// past the end, the cell after the line). Where a cursor before it
    /// goes.
    pub fn cell_of(&self, n: usize) -> usize {
        match self.item_of(n) {
            Some(item) => item.cell,
            None => self.cells,
        }
    }

    /// The character at cell `cell`: the first of the cluster shown
    /// there; the text's length past the end.
    pub fn at_cell(&self, cell: usize) -> usize {
        self.items.iter().find(|item| (item.cell..item.cell + item.cells).contains(&cell)).map_or(self.chars.len(), |item| item.start)
    }
}

/// The glyphs of `face` (a style face, small-term-1) for a cluster
/// `shaped` by `regular`: each placed glyph's character's own in `face`.
/// None if a glyph placed is no character's own in `regular` (a ligature,
/// a substitution) or `face` lacks the character.
fn style_glyphs(regular: &Font, face: &Font, chars: &[char], shaped: &ttf::shape::Shaped) -> Option<Vec<u16>> {
    shaped.glyphs.iter().map(|placed| chars.iter().find(|&&c| regular.glyph(c) == Some(placed.glyph)).and_then(|&c| face.glyph(c))).collect()
}

/// Whether `c` needs nothing of `line`'s: one cell, not a mark, not
/// right to left. Most text, so most lines take the short way.
fn plain(c: char) -> bool {
    (c as u32) < 0x0300
}

/// `text` laid out (see `Line`): its clusters, Arabic joined, in the
/// order the bidirectional algorithm shows them.
pub fn line(text: &[char]) -> Line {
    if text.iter().all(|&c| plain(c)) {
        let items = (0..text.len()).map(|n| Item { start: n, end: n + 1, cell: n, cells: 1, rtl: false }).collect();
        return Line { chars: text.to_vec(), items, cells: text.len() };
    }
    let arabic_letters = text.iter().any(|&c| matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF));
    let shaped = if arabic_letters { arabic::shape(text) } else { text.iter().map(|&c| arabic::Shaped { c, joined: false }).collect() };
    // An alef that went into a lam-alef is drawn by the ligature: here a
    // zero-width space, which shapes to nothing.
    let mut chars: Vec<char> = shaped.iter().map(|s| if s.joined { '\u{200B}' } else { s.c }).collect();
    // Clusters; an alef that went into a lam-alef goes into its cluster.
    let mut clusters: Vec<cluster::Cluster> = Vec::new();
    for c in cluster::clusters(text) {
        match clusters.last_mut() {
            Some(last) if shaped[c.start].joined => {
                last.end = c.end;
                last.cells += c.cells;
            }
            _ => clusters.push(c),
        }
    }
    // Their levels: all 0 unless something runs right to left.
    let rtl = text.iter().any(|&c| {
        matches!(script::bidi_class(c), Bidi::R | Bidi::AL | Bidi::AN | Bidi::RLE | Bidi::RLO | Bidi::RLI | Bidi::FSI | Bidi::LRE | Bidi::LRO | Bidi::LRI)
    });
    let levels: Vec<u8> = if rtl {
        let levels = bidi::levels(text, None);
        let line = levels.line(0, text.len());
        clusters.iter().map(|c| line[c.start]).collect()
    } else {
        vec![0; clusters.len()]
    };
    let order = if rtl { bidi::reorder(&levels) } else { (0..clusters.len()).collect() };
    let mut items = Vec::with_capacity(clusters.len());
    let mut cell = 0;
    for &k in &order {
        let c = clusters[k];
        let odd = levels[k] % 2 == 1;
        if odd {
            for ch in &mut chars[c.start..c.end] {
                *ch = script::mirror(*ch);
            }
        }
        items.push(Item { start: c.start, end: c.end, cell, cells: c.cells, rtl: odd });
        cell += c.cells;
    }
    Line { chars, items, cells: cell }
}

impl Glyphs {
    /// For cells whose font pixels are `scale` x `scale`. None if the
    /// fonts TheTaaJ carries cannot be read (they always can: a test says).
    pub fn new(scale: usize) -> Option<Glyphs> {
        let built_in = vec![Font::parse(ttf::embedded::MONO)?, Font::parse(ttf::embedded::SANS)?];
        let scale = scale.max(1) as u32;
        Some(Glyphs { built_in, disk: Vec::new(), files: None, looked: false, misses: 0, kept: Vec::new(), places: Box::new([0; PLACES]), next: 0, size: (scale * 96 + 5) / 10, baseline: 7 * scale as i32, ascii: false, bold: false, italic: false, render: Render::DEFAULT, styles: [Styled::Unwanted, Styled::Unwanted, Styled::Unwanted] })
    }

    /// Back to the bitmap font's cells at `scale` (`new`'s size and
    /// baseline), the caller drawing ASCII.
    pub fn set_scale(&mut self, scale: usize) {
        let scale = scale.max(1) as u32;
        (self.size, self.baseline, self.ascii) = ((scale * 96 + 5) / 10, 7 * scale as i32, false);
    }

    /// The built-in fonts at `size` pixels per em on a baseline
    /// `baseline` below a cell's top, ASCII drawn here too (K272: the
    /// terminal zoomed; `gui::terminal::mono_cell` gives the numbers).
    /// The glyphs kept stay: they are kept by size.
    pub fn set_size(&mut self, size: u32, baseline: i32) {
        (self.size, self.baseline, self.ascii) = (size.clamp(1, ttf::SIZE_MAX), baseline, true);
    }

    /// Bold and italic for what is drawn next (K272). In DejaVu Sans
    /// Mono's own bold and oblique faces once they are loaded from the
    /// disk (term-14, `load_styles`); until then, or without them, made
    /// from the regular face: bold the glyph again a pixel to the right
    /// (more at big sizes), italic each row moved right by a fifth of its
    /// height above the baseline - a slant of about 11 degrees, as
    /// oblique faces have. The faces are not built in: each would be
    /// another 0.2 MB in the kernel's image (fonts/README.txt).
    pub fn set_style(&mut self, bold: bool, italic: bool) {
        (self.bold, self.italic) = (bold, italic);
    }

    /// Whether this draws `c` (rather than the caller's bitmap font):
    /// `wanted`'s, and ASCII too after `set_size`.
    pub fn draws(&self, c: char) -> bool {
        Glyphs::wanted(c) || (self.ascii && c.is_ascii_graphic())
    }

    /// The fonts on the disk, from `files`: looked for at the first
    /// character the built-in fonts have not.
    pub fn set_files(&mut self, files: Box<dyn FontFiles>) {
        self.files = Some(files);
        self.looked = false;
    }

    /// Whether fonts from the disk can be loaded.
    pub fn has_files(&self) -> bool {
        self.files.is_some()
    }

    /// How glyphs are drawn from now on - subpixels for an LCD, say: the
    /// glyphs kept are drawn again.
    pub fn set_render(&mut self, render: Render) {
        if render != self.render {
            self.render = render;
            self.kept.clear();
            self.places.fill(0);
            self.next = 0;
        }
    }

    pub fn render(&self) -> Render {
        self.render
    }

    /// Pixels per em the built-in fonts are drawn at.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Whether `c` is drawn here, not by the bitmap font: everything but
    /// printable ASCII (and the space, which is nothing).
    pub fn wanted(c: char) -> bool {
        !(c == ' ' || c.is_ascii_graphic())
    }

    /// The names of the disk's fonts that have been loaded.
    pub fn loaded(&self) -> Vec<&str> {
        self.disk.iter().filter(|d| d.font.is_some()).map(|d| d.name.as_str()).collect()
    }

    /// Whether text was drawn in a style whose face is still to be
    /// loaded (term-14): the program calls `load_styles` when it is idle.
    pub fn styles_wanted(&self) -> bool {
        self.files.is_some() && self.styles.iter().any(|s| matches!(s, Styled::Wanted))
    }

    /// The style faces text was drawn in, loaded from the disk (term-14):
    /// called by the program when it is idle, never while drawing, so a
    /// style switch does not wait for the disk. Read and parsed as the
    /// disk's other fonts are (FILE_MAX, `read_exactly`, `Font::parse`),
    /// and a face must have the regular face's 'M', its cell's measure: a
    /// file missing, short, damaged or of another font is Failed, logged,
    /// and the made-up styles stay. Whether any was loaded: the text in
    /// it is then to be drawn again.
    pub fn load_styles(&mut self) -> bool {
        let Some(files) = self.files.as_mut() else { return false };
        let mut any = false;
        for (k, name) in STYLE_FONTS.iter().enumerate() {
            if !matches!(self.styles[k], Styled::Wanted) {
                continue;
            }
            let font = files
                .size(name)
                .filter(|&size| size <= FILE_MAX)
                .and_then(|size| read_exactly(files, name, 0, size as usize))
                .and_then(|bytes| {
                    // Kept for as long as the program runs, as the disk's
                    // other fonts: its glyphs are drawn from it.
                    let bytes: &'static [u8] = Vec::leak(bytes);
                    Font::parse(bytes)
                })
                .filter(|font| font.glyph('M').is_some());
            self.styles[k] = match font {
                Some(font) => {
                    files.note(&alloc::format!("[fonts] loaded {name}: {} glyphs", font.glyph_count()));
                    any = true;
                    Styled::Loaded(font)
                }
                None => {
                    files.note(&alloc::format!("[fonts] {name}: not there or not a font this reads; bold and italic made from the regular face"));
                    Styled::Failed
                }
            };
        }
        // Glyphs drawn before in the made-up style are kept under the
        // regular face's number, not the style's: nothing to forget.
        any
    }

    /// The style face for what is drawn next, if bold or italic is asked
    /// for and it is loaded: its font number. If it is not, marked
    /// wanted, for `load_styles`.
    fn style_face(&mut self) -> Option<usize> {
        let k = match (self.bold, self.italic) {
            (false, false) => return None,
            (true, false) => 0,
            (false, true) => 1,
            (true, true) => 2,
        };
        match self.styles[k] {
            Styled::Loaded(_) => Some(STYLED + k),
            Styled::Unwanted if self.files.is_some() => {
                self.styles[k] = Styled::Wanted;
                None
            }
            _ => None,
        }
    }

    /// The disk's fonts: each one's character map read (its table
    /// directory, then its cmap table), nothing more.
    fn look(&mut self) {
        let Some(files) = self.files.as_mut() else {
            self.looked = true;
            return;
        };
        let Some(mut names) = files.names() else { return };
        self.looked = true;
        names.sort();
        for name in names {
            // The style faces are no character's fallback (term-14).
            if !name.ends_with(".ttf") || STYLE_FONTS.contains(&name.as_str()) || self.disk.iter().any(|d| d.name == name) {
                continue;
            }
            let map = read_exactly(files, &name, 0, 12)
                .and_then(|first| ttf::directory_size(&first))
                .filter(|&size| size <= 12 + 16 * 64)
                .and_then(|size| read_exactly(files, &name, 0, size))
                .and_then(|directory| ttf::table_in(&directory, b"cmap"))
                .filter(|&(_, length)| length <= 1 << 20)
                .and_then(|(at, length)| read_exactly(files, &name, at as u64, length))
                .and_then(CharMap::new);
            match map {
                Some(map) => self.disk.push(OnDisk { name, map, font: None, broken: false, wait: 0 }),
                None => files.note(&alloc::format!("[fonts] {name}: not a font this reads")),
            }
        }
    }

    /// Font `n` of the disk's, loaded whole.
    fn load(&mut self, n: usize) -> bool {
        if self.disk[n].font.is_some() {
            return true;
        }
        if self.disk[n].broken {
            return false;
        }
        if self.disk[n].wait > 0 {
            self.disk[n].wait -= 1;
            return false;
        }
        let Some(files) = self.files.as_mut() else { return false };
        let name = self.disk[n].name.clone();
        let Some(bytes) = files.size(&name).filter(|&s| s <= FILE_MAX).and_then(|size| read_exactly(files, &name, 0, size as usize)) else {
            files.note(&alloc::format!("[fonts] {name} could not be read; asked for again later"));
            self.disk[n].wait = RETRY;
            return false;
        };
        // Kept for as long as the program runs: its glyphs are drawn from
        // it, and a font is loaded once.
        let bytes: &'static [u8] = Vec::leak(bytes);
        match Font::parse(bytes) {
            Some(font) => {
                files.note(&alloc::format!("[fonts] loaded {name}: {} glyphs", font.glyph_count()));
                self.disk[n].font = Some(font);
                true
            }
            None => {
                files.note(&alloc::format!("[fonts] {name}: not a font this reads"));
                self.disk[n].broken = true;
                false
            }
        }
    }

    /// Which font draws `c`: a built-in one (0, 1), else one of the disk's
    /// (2 and on), loaded if it has not been.
    fn font_for(&mut self, c: char) -> Option<usize> {
        if let Some(n) = self.built_in.iter().position(|f| f.glyph(c).is_some()) {
            return Some(n);
        }
        if !self.looked {
            // Not too often while the disk cannot be asked: once for the
            // first character, then after every RETRY.
            if self.misses % RETRY == 0 {
                self.look();
            }
            self.misses = self.misses.wrapping_add(1);
        }
        let n = self.disk.iter().position(|d| !d.broken && d.map.has(c))?;
        self.load(n).then_some(self.built_in.len() + n)
    }

    fn font(&self, n: usize) -> Option<&Font<'static>> {
        if let Some(k) = n.checked_sub(STYLED) {
            return match self.styles.get(k)? {
                Styled::Loaded(font) => Some(font),
                _ => None,
            };
        }
        match n.checked_sub(self.built_in.len()) {
            None => self.built_in.get(n),
            Some(d) => self.disk.get(d)?.font.as_ref(),
        }
    }

    /// Font `n`'s size and baseline (below the cell's top) in a cell
    /// `height` high.
    fn metrics(&self, n: usize, height: u32) -> (u32, i32) {
        let Some(font) = self.font(n).filter(|_| n >= self.built_in.len() && n < STYLED) else {
            return (self.size, self.baseline);
        };
        let line = i32::from(font.typo_ascender) - i32::from(font.typo_descender);
        if line <= 0 {
            return (self.size, self.baseline);
        }
        let em = i32::from(font.units_per_em);
        let size = ((height as i32 * em) / line).clamp(1, ttf::SIZE_MAX as i32) as u32;
        // Its ascender above the bitmap font's baseline, if that fits;
        // else as much as the cell's top allows.
        let ascent = (i32::from(font.typo_ascender) * size as i32 + em / 2) / em;
        (size, self.baseline.max(ascent.min(height as i32)))
    }

    /// Glyph `glyph` of font `n`, drawn at `size`: kept.
    fn image(&mut self, n: usize, glyph: u16, size: u32) -> Option<&Glyph> {
        let is = |k: &Kept| k.font == n && k.glyph == glyph && k.size == size;
        let hash = place_of(n, glyph, size);
        let hinted = usize::from(self.places[hash]).checked_sub(1).filter(|&at| self.kept.get(at).is_some_and(is));
        let at = match hinted.or_else(|| self.kept.iter().position(is)) {
            Some(at) => at,
            None => {
                let render = self.render;
                let drawn = self.font(n).and_then(|font| rasterise_with(font, glyph, size, render));
                if self.kept.len() < KEEP {
                    self.kept.push(Kept { font: n, glyph, size, drawn });
                    self.kept.len() - 1
                } else {
                    let at = self.next;
                    self.next = (self.next + 1) % KEEP;
                    self.kept[at] = Kept { font: n, glyph, size, drawn };
                    at
                }
            }
        };
        self.places[hash] = at as u16 + 1;
        self.kept[at].drawn.as_ref()
    }

    /// `c` in `colour`, in the cell whose top-left corner is (x, y) and
    /// `width` x `height` big - over what is there (the cell's paper,
    /// drawn first by the caller).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, surface: &mut Surface, format: &Format, c: char, x: i32, y: i32, width: u32, height: u32, colour: u32) {
        self.draw_cluster(surface, format, &[c], x, y, width, height, colour);
    }

    /// A cluster - a letter and its marks, an Indic syllable, a wide
    /// character - shaped and drawn in the cells from (x, y), `width` x
    /// `height` together, in the middle of them; smaller if it would be
    /// wider than they are.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_cluster(&mut self, surface: &mut Surface, format: &Format, chars: &[char], x: i32, y: i32, width: u32, height: u32, colour: u32) {
        if chars.is_empty() {
            return;
        }
        let base = base_of(chars);
        let Some(n) = self.font_for(base) else {
            missing(surface, x, y, width, height, self.baseline, colour);
            return;
        };
        let (mut size, baseline) = self.metrics(n, height);
        let Some(font) = self.font(n).copied() else { return };
        let baseline = y + baseline;
        // A lam-alef ligature is followed by the alef it took in, made a
        // zero-width space (`line`): one glyph all the same.
        let alone = chars.len() == 1 || chars[1..].iter().all(|&c| c == '\u{200B}');
        if alone && n < self.built_in.len() {
            // One character: its glyph, in the middle by its advance (as
            // the terminal has drawn since K43). DejaVu Sans Mono's, in
            // its bold or oblique face if that is loaded and has it
            // (term-14) - drawn as it is, not made bold again.
            let styled = if n == 0 { self.style_face().and_then(|s| Some((s, self.font(s)?.glyph(base)?))) } else { None };
            let (n, glyph, style) = match styled {
                Some((s, glyph)) => (s, glyph, (false, false)),
                None => match font.glyph(base) {
                    Some(glyph) => (n, glyph, (self.bold, self.italic)),
                    None => return,
                },
            };
            let mut origin = x;
            let mut advance = 0;
            let em_size = self.size;
            if let Some(image) = self.image(n, glyph, size) {
                (origin, advance) = (x + (width as i32 - image.advance as i32) / 2, image.advance as i32);
                put(surface, format, origin + image.left, baseline - image.top, image, baseline, colour, style, em_size);
            }
            // A joined Arabic letter, narrower than its cell: the joining
            // stroke (a tatweel's) across the gap on the sides it joins -
            // the right for the letter before it, the left for the one
            // after - so a word is joined as it is written.
            // The tatweel of the face the letter was drawn in.
            if let (Some((before, after)), Some(tatweel)) = (script::joining_sides(base), self.font(n).and_then(|f| f.glyph('\u{0640}'))) {
                let right = x + width as i32;
                if let Some(image) = self.image(n, tatweel, size) {
                    let top = baseline - image.top;
                    // As many as the gap takes (a ligature's cells are
                    // two): out from the letter to the cell's edge.
                    let step = (image.advance as i32).max(1);
                    let mut at = origin;
                    while after && at > x {
                        at -= step;
                        clipped(surface, format, at + image.left, top, image, (x, origin), colour);
                    }
                    let mut at = origin + advance;
                    while before && at < right {
                        clipped(surface, format, at + image.left, top, image, (origin + advance, right), colour);
                        at += step;
                    }
                }
            }
            return;
        }
        let shaped = ttf::shape::shape(&font, chars);
        // A cluster of DejaVu Sans Mono's - a letter and its marks, as
        // "e" and U+0301 - in its bold or oblique face (small-term-1,
        // K272), as a character alone is. The faces on the disk have no
        // layout tables (fonts/disk: no GDEF or GPOS, their marks would
        // take room and stand beside the letter), so the cluster is
        // placed by the regular face and each glyph drawn from the style
        // face: the same character's, if every glyph placed is a
        // character's own (no ligature or substitution) and the face has
        // it. Else the style made up, as before.
        let styled = if n == 0 {
            self.style_face().and_then(|s| {
                let face = *self.font(s)?;
                Some((s, style_glyphs(&font, &face, chars, &shaped)?))
            })
        } else {
            None
        };
        let (n, style) = match styled {
            Some((s, _)) => (s, (false, false)),
            None => (n, (self.bold, self.italic)),
        };
        let style_glyphs = styled.map(|(_, glyphs)| glyphs);
        let em = i32::from(font.units_per_em).max(1);
        let mut run = (shaped.advance * size as i32 + em / 2) / em;
        if run > width as i32 && run > 0 {
            size = (size * width / run as u32).max(1);
            run = (shaped.advance * size as i32 + em / 2) / em;
        }
        let left = x + (width as i32 - run) / 2;
        for (k, placed) in shaped.glyphs.iter().enumerate() {
            let (gx, gy) = ((placed.x * size as i32 + em / 2) / em, (placed.y * size as i32 + em / 2) / em);
            let em_size = self.size;
            let glyph = style_glyphs.as_ref().map_or(placed.glyph, |glyphs| glyphs[k]);
            if let Some(image) = self.image(n, glyph, size) {
                put(surface, format, left + gx + image.left, baseline - gy - image.top, image, baseline, colour, style, em_size);
            }
        }
    }

    /// A line laid out (`line`) drawn from (x, y): each cluster in its
    /// cells, `cell_width` x `height` each, in `colour(item)`; the ASCII
    /// ones by `ascii` (the bitmap font, drawn by the caller, given the
    /// x, the byte and the colour; '?' for a control character). At most
    /// `cells` cells.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        surface: &mut Surface,
        format: &Format,
        line: &Line,
        (x, y): (i32, i32),
        (cell_width, height): (u32, u32),
        cells: usize,
        colour: &impl Fn(&Item) -> u32,
        ascii: &mut impl FnMut(&mut Surface, i32, u8, u32),
    ) {
        self.draw_line_styled(surface, format, line, (x, y), (cell_width, height), cells, colour, &|_| (false, false), ascii);
    }

    /// `draw_line`, each cluster bold or italic as `style(item)` says
    /// (`set_style`) - the terminal's rows beyond ASCII. The ASCII ones'
    /// style is the caller's, as their drawing is.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_line_styled(
        &mut self,
        surface: &mut Surface,
        format: &Format,
        line: &Line,
        (x, y): (i32, i32),
        (cell_width, height): (u32, u32),
        cells: usize,
        colour: &impl Fn(&Item) -> u32,
        style: &impl Fn(&Item) -> (bool, bool),
        ascii: &mut impl FnMut(&mut Surface, i32, u8, u32),
    ) {
        let before = (self.bold, self.italic);
        let items = &line.items;
        let mut k = 0;
        while k < items.len() {
            let item = items[k];
            k += 1;
            if item.cell + item.cells > cells {
                continue;
            }
            let at = x + (item.cell as u32 * cell_width) as i32;
            let chars = &line.chars[item.start..item.end];
            let ink = colour(&item);
            if chars.len() == 1 && chars[0].is_control() {
                ascii(surface, at, b'?', ink);
                continue;
            }
            if chars.len() == 1 && !self.draws(chars[0]) {
                ascii(surface, at, chars[0] as u8, ink);
                continue;
            }
            // A word of a font from the disk (Devanagari, Thai, ...): its
            // clusters shaped and drawn together across their cells, so
            // its letters join as they do in print - Devanagari's line
            // along the top unbroken - rather than each alone in its
            // cells. Left to right only: the scripts that run right to
            // left are the built-in fonts', drawn a cluster at a time.
            let font = self.font_for(base_of(chars));
            let mut end = k;
            if !item.rtl && font.is_some_and(|n| n >= self.built_in.len()) {
                while end < items.len() {
                    let next = items[end];
                    let next_chars = &line.chars[next.start..next.end];
                    let joins = !next.rtl
                        && colour(&next) == ink
                        && style(&next) == style(&item)
                        && next.cell == items[end - 1].cell + items[end - 1].cells
                        && next.cell + next.cells <= cells
                        && next_chars.iter().all(|&c| Glyphs::wanted(c) && !c.is_control() && c != ' ')
                        && self.font_for(base_of(next_chars)) == font;
                    if !joins {
                        break;
                    }
                    end += 1;
                }
            }
            let (bold, italic) = style(&item);
            self.set_style(bold, italic);
            if end == k {
                self.draw_cluster(surface, format, chars, at, y, cell_width * item.cells as u32, height, ink);
            } else {
                let word: Vec<char> = items[k - 1..end].iter().flat_map(|i| line.chars[i.start..i.end].iter().copied()).collect();
                let width: usize = items[k - 1..end].iter().map(|i| i.cells).sum();
                self.draw_cluster(surface, format, &word, at, y, cell_width * width as u32, height, ink);
                k = end;
            }
        }
        (self.bold, self.italic) = before;
    }
}

/// `image` drawn with its top-left corner at (x, y), in the style asked
/// for (`Glyphs::set_style`): bold drawn twice, `size / 16` pixels apart
/// (at least one); italic a row at a time, each moved right a fifth of
/// its height above `baseline`.
#[allow(clippy::too_many_arguments)]
fn put(surface: &mut Surface, format: &Format, x: i32, y: i32, image: &Glyph, baseline: i32, colour: u32, (bold, italic): (bool, bool), size: u32) {
    let weight = (size / 16).max(1) as i32;
    // Three coverages a pixel for subpixels (text-1's `Render`).
    let across = if image.subpixel { 3 } else { 1 };
    let stride = image.width as usize * across;
    if stride == 0 {
        return;
    }
    for pass in 0..1 + i32::from(bold) {
        let dx = pass * weight;
        if !italic {
            laid(surface, format, x + dx, y, image, colour);
            continue;
        }
        for (r, row) in image.coverage.chunks(stride).enumerate() {
            let at = y + r as i32;
            let slant = (baseline - at).max(0) / 5;
            if image.subpixel {
                surface.coverage_rgb(x + dx + slant, at, image.width, row, colour, format);
            } else {
                surface.coverage(x + dx + slant, at, image.width, row, colour, format);
            }
        }
    }
}

/// `image` drawn at (x, y), only its columns from `from` to `to`.
fn clipped(surface: &mut Surface, format: &Format, x: i32, y: i32, image: &Glyph, (from, to): (i32, i32), colour: u32) {
    let first = (from - x).clamp(0, image.width as i32) as usize;
    let last = (to - x).clamp(0, image.width as i32) as usize;
    if first >= last {
        return;
    }
    // Three coverages a pixel for subpixels.
    let across = if image.subpixel { 3 } else { 1 };
    let stride = image.width as usize * across;
    let rows = image.coverage.len() / stride.max(1);
    let width = last - first;
    let mut part = Vec::with_capacity(width * across * rows);
    for row in image.coverage.chunks(stride).take(rows) {
        part.extend_from_slice(&row[first * across..last * across]);
    }
    if image.subpixel {
        surface.coverage_rgb(x + first as i32, y, width as u32, &part, colour, format);
    } else {
        surface.coverage(x + first as i32, y, width as u32, &part, colour, format);
    }
}

/// `image` laid on the surface with its top-left corner at (x, y): grey
/// coverage, or three a pixel for subpixels.
fn laid(surface: &mut Surface, format: &Format, x: i32, y: i32, image: &Glyph, colour: u32) {
    if image.subpixel {
        surface.coverage_rgb(x, y, image.width, &image.coverage, colour, format);
    } else {
        surface.coverage(x, y, image.width, &image.coverage, colour, format);
    }
}

/// The character a cluster is drawn by the font of: its first that is
/// not a mark.
fn base_of(chars: &[char]) -> char {
    chars.iter().copied().find(|&c| !script::extends(c)).unwrap_or(chars[0])
}

/// `length` bytes of `name` from `offset`, read in as many pieces as the
/// file service answers with; None if it has fewer.
fn read_exactly(files: &mut Box<dyn FontFiles>, name: &str, offset: u64, length: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; length];
    let mut got = 0;
    while got < length {
        let n = files.read(name, offset + got as u64, &mut bytes[got..])?;
        if n == 0 {
            return None;
        }
        got += n;
    }
    Some(bytes)
}

/// An empty box, for a character no font has: a cell's width less a
/// pixel each side, from the capitals' top to the baseline.
fn missing(surface: &mut Surface, x: i32, y: i32, width: u32, height: u32, baseline: i32, colour: u32) {
    let top = y + (height as i32 - 1).min(baseline) - baseline;
    let bottom = y + baseline;
    let boxed = Rect::new(x + 1, top.max(y), width.saturating_sub(2), (bottom - top.max(y)).max(1) as u32);
    surface.fill(Rect::new(boxed.x, boxed.y, boxed.width, 1), colour);
    surface.fill(Rect::new(boxed.x, boxed.y + boxed.height as i32 - 1, boxed.width, 1), colour);
    surface.fill(Rect::new(boxed.x, boxed.y, 1, boxed.height), colour);
    surface.fill(Rect::new(boxed.x + boxed.width as i32 - 1, boxed.y, 1, boxed.height), colour);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use alloc::string::ToString;
    use std::collections::HashMap;

    /// The fonts of fonts/disk, as a program's file service gives them.
    pub(crate) struct Disk {
        files: HashMap<String, Vec<u8>>,
        notes: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        /// Reads past the first MiB that fail, as a service that does not
        /// answer in time: how many more. (The character maps are all in
        /// the first MiB; the CJK font's glyphs go on to 3.4 MB.)
        pub(crate) failing: std::rc::Rc<std::cell::Cell<u32>>,
        /// Whether listing fails, as before the file service is up.
        pub(crate) down: std::rc::Rc<std::cell::Cell<bool>>,
    }

    impl Disk {
        pub(crate) fn new() -> (Disk, std::rc::Rc<std::cell::RefCell<Vec<String>>>) {
            let mut files = HashMap::new();
            let dir = std::format!("{}/../fonts/disk", env!("CARGO_MANIFEST_DIR"));
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                files.insert(path.file_name().unwrap().to_str().unwrap().to_string(), std::fs::read(&path).unwrap());
            }
            files.insert("README.txt".to_string(), b"not a font".to_vec());
            files.insert("broken.ttf".to_string(), b"not a font either".to_vec());
            let notes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            (Disk { files, notes: notes.clone(), failing: Default::default(), down: Default::default() }, notes)
        }
    }

    impl FontFiles for Disk {
        fn names(&mut self) -> Option<Vec<String>> {
            (!self.down.get()).then(|| self.files.keys().cloned().collect())
        }
        fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Option<usize> {
            if offset >= 1 << 20 && self.failing.get() > 0 {
                self.failing.set(self.failing.get() - 1);
                return None;
            }
            let data = self.files.get(name)?;
            let from = (offset as usize).min(data.len());
            // A little at a time, as a file service answers.
            let n = out.len().min(data.len() - from).min(4000);
            out[..n].copy_from_slice(&data[from..from + n]);
            Some(n)
        }
        fn size(&mut self, name: &str) -> Option<u64> {
            self.files.get(name).map(|d| d.len() as u64)
        }
        fn note(&mut self, line: &str) {
            self.notes.borrow_mut().push(line.to_string());
        }
    }

    /// Cells `cells` x 1 at scale 2 (12x20 each) with `text` drawn white
    /// on black: which pixels it lit, as rows of '#' and '.'.
    fn drawn(glyphs: &mut Glyphs, text: &str, cells: usize) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let width = 12 * cells;
        let mut pixels = vec![0u32; width * 20];
        let mut surface = Surface::new(&mut pixels, width as u32, 20, width).unwrap();
        glyphs.draw_cluster(&mut surface, &Format::XRGB8888, &chars, 0, 0, width as u32, 20, 0xFFFFFF);
        pixels.chunks(width).map(|row| row.iter().map(|&p| if p & 0xFF > 128 { '#' } else { '.' }).collect()).collect()
    }

    fn cell(c: char) -> Vec<String> {
        drawn(&mut Glyphs::new(2).unwrap(), &c.to_string(), 1)
    }

    fn lit(rows: &[String]) -> usize {
        rows.iter().map(|r| r.matches('#').count()).sum()
    }

    #[test]
    fn a_sized_face_draws_ascii_too_in_its_styles() {
        let mut glyphs = Glyphs::new(2).unwrap();
        assert!(!glyphs.draws('A'));
        let (_, _, baseline) = crate::terminal::mono_cell(20);
        glyphs.set_size(20, baseline as i32);
        assert!(glyphs.draws('A') && glyphs.draws('é') && !glyphs.draws(' '));
        let regular = drawn(&mut glyphs, "H", 1);
        assert!(lit(&regular) > 20, "{regular:#?}");
        glyphs.set_style(true, false);
        let bold = drawn(&mut glyphs, "H", 1);
        assert!(lit(&bold) > lit(&regular) + 10, "bold has more ink");
        glyphs.set_style(false, true);
        let italic = drawn(&mut glyphs, "l", 1);
        glyphs.set_style(false, false);
        let upright = drawn(&mut glyphs, "l", 1);
        // The top of an italic 'l' is further right than an upright one's.
        let first = |rows: &[String], top: bool| {
            let row = if top { rows.iter().find(|r| r.contains('#')) } else { rows.iter().rev().find(|r| r.contains('#')) };
            row.unwrap().find('#').unwrap()
        };
        assert!(first(&italic, true) > first(&upright, true) + 1, "{italic:#?}");
        assert!(first(&italic, false) <= first(&upright, false) + 1, "the foot, on the baseline, hardly moves");
        // Back to the bitmap font's cells.
        glyphs.set_scale(2);
        assert!(!glyphs.draws('A') && glyphs.size() == 19);
    }

    /// A glyphs at 20 pixels per em with `disk` as its files.
    fn sized_with(disk: Disk) -> Glyphs {
        let mut glyphs = Glyphs::new(2).unwrap();
        let (_, _, baseline) = crate::terminal::mono_cell(20);
        glyphs.set_size(20, baseline as i32);
        glyphs.set_files(Box::new(disk));
        glyphs
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn bold_and_italic_come_from_their_own_faces_once_loaded() {
        // term-14: drawn made-up first, the face wanted, not read while
        // drawing; loaded when the program says, then drawn in it.
        let (disk, notes) = Disk::new();
        let mut glyphs = sized_with(disk);
        glyphs.set_style(true, false);
        let made_up = drawn(&mut glyphs, "H", 1);
        assert!(glyphs.styles_wanted(), "bold was drawn: its face is wanted");
        assert!(notes.borrow().iter().all(|n| !n.contains("Bold")), "nothing read while drawing: {:?}", notes.borrow());
        let started = std::time::Instant::now();
        assert!(glyphs.load_styles());
        let took = started.elapsed();
        std::println!("the bold face loaded in {took:?}");
        assert!(!glyphs.styles_wanted());
        assert!(notes.borrow().iter().any(|n| n.starts_with("[fonts] loaded DejaVuSansMono-Bold.ttf")), "{:?}", notes.borrow());
        let real = drawn(&mut glyphs, "H", 1);
        assert_ne!(real, made_up, "the bold face's H, not the regular one drawn twice");
        assert!(lit(&real) > 20);
        // Italic, and bold italic: each wanted alone.
        glyphs.set_style(false, true);
        let made_up_italic = drawn(&mut glyphs, "l", 1);
        glyphs.set_style(true, true);
        drawn(&mut glyphs, "l", 1);
        assert!(glyphs.load_styles());
        glyphs.set_style(false, true);
        let italic = drawn(&mut glyphs, "l", 1);
        assert_ne!(italic, made_up_italic);
        glyphs.set_style(false, false);
        let upright = drawn(&mut glyphs, "l", 1);
        let first = |rows: &[String]| rows.iter().find(|r| r.contains('#')).unwrap().find('#').unwrap();
        assert!(first(&italic) > first(&upright), "the oblique face leans: {italic:#?}");
        // Regular text is never drawn from them, nor any character's
        // fallback: the disk's fonts listed leave them out.
        assert!(!glyphs.loaded().iter().any(|name| name.starts_with("DejaVuSansMono")), "{:?}", glyphs.loaded());
    }

    #[test]
    fn a_clusters_glyphs_are_the_style_faces_own() {
        // small-term-1: placed by the regular face, each glyph the same
        // character's in the style face; none if one is not there. The
        // oblique face: fewer glyphs, so numbered apart from the regular.
        let (disk, _) = Disk::new();
        let oblique = Font::parse(Box::leak(disk.files["DejaVuSansMono-Oblique.ttf"].clone().into_boxed_slice())).unwrap();
        let regular = Font::parse(ttf::embedded::MONO).unwrap();
        let base = ('\u{400}'..='\u{52F}').find(|&c| oblique.glyph(c).is_some() && regular.glyph(c).is_some() && oblique.glyph(c) != regular.glyph(c)).expect("a letter numbered apart");
        let chars = [base, '\u{308}'];
        let shaped = ttf::shape::shape(&regular, &chars);
        assert_eq!(style_glyphs(&regular, &oblique, &chars, &shaped), Some(vec![oblique.glyph(base).unwrap(), oblique.glyph('\u{308}').unwrap()]));
        let lacking = ('\u{A0}'..='\u{52F}').find(|&c| regular.glyph(c).is_some() && oblique.glyph(c).is_none()).expect("a character the oblique face lacks");
        let missing = ['e', lacking];
        assert_eq!(style_glyphs(&regular, &oblique, &missing, &ttf::shape::shape(&regular, &missing)), None, "the face lacks {lacking:?}");
        let mut other = ttf::shape::shape(&regular, &chars);
        other.glyphs[0].glyph = regular.glyph('Q').unwrap();
        assert_eq!(style_glyphs(&regular, &oblique, &chars, &other), None, "a glyph no character of the cluster's");
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_letter_and_its_marks_come_from_the_style_faces_too() {
        // small-term-1 (K272): a cluster of DejaVu Sans Mono's - "e" and
        // a combining acute, "ж" and a diaeresis - in the bold or oblique
        // face once loaded, as a character alone is; the style made up
        // before, and for a cluster the face lacks a character of.
        let (disk, _) = Disk::new();
        let mut glyphs = sized_with(disk);
        let clusters = ["e\u{301}", "\u{436}\u{308}", "A\u{30A}"];
        glyphs.set_style(false, false);
        let upright: Vec<_> = clusters.iter().map(|c| drawn(&mut glyphs, c, 1)).collect();
        for (bold, italic) in [(true, false), (false, true)] {
            glyphs.set_style(bold, italic);
            let made_up: Vec<_> = clusters.iter().map(|c| drawn(&mut glyphs, c, 1)).collect();
            assert!(glyphs.styles_wanted(), "drawn in a style: its face wanted");
            assert!(glyphs.load_styles());
            for (k, cluster) in clusters.iter().enumerate() {
                let real = drawn(&mut glyphs, cluster, 1);
                assert_ne!(real, made_up[k], "{cluster:?}: the style face's, not the regular one made up");
                assert_ne!(real, upright[k], "{cluster:?}");
                assert!(lit(&real) > 20, "{cluster:?}");
            }
        }
        // A cluster the face has not every character of (a mark only
        // DejaVu Sans has, U+05B4 Hebrew hiriq, after a Latin letter):
        // the style made up from the regular face, as before.
        let made_up = {
            let mut fresh = sized_with(Disk::new().0);
            fresh.set_style(true, false);
            drawn(&mut fresh, "e\u{5B4}", 1)
        };
        glyphs.set_style(true, false);
        let mixed = drawn(&mut glyphs, "e\u{5B4}", 1);
        assert!(lit(&mixed) > 10, "{mixed:#?}");
        assert_eq!(mixed, made_up);
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_style_face_missing_or_damaged_leaves_the_made_up_style() {
        // term-14: whatever the file holds, no panic - the made-up style
        // drawn as without a disk, and the face not asked for again.
        let without = {
            let mut glyphs = Glyphs::new(2).unwrap();
            let (_, _, baseline) = crate::terminal::mono_cell(20);
            glyphs.set_size(20, baseline as i32);
            glyphs.set_style(true, false);
            drawn(&mut glyphs, "H", 1)
        };
        let bold = "DejaVuSansMono-Bold.ttf";
        let real = Disk::new().0.files[bold].clone();
        let thai = Disk::new().0.files["NotoSansThai-Regular.ttf"].clone();
        let mut flipped = real.clone();
        // Its table directory's offsets made nonsense.
        for byte in &mut flipped[12..12 + 16 * 4] {
            *byte ^= 0xA5;
        }
        let cases: [(&str, Option<Vec<u8>>); 6] = [
            ("missing", None),
            ("empty", Some(Vec::new())),
            ("cut short", Some(real[..real.len() / 3].to_vec())),
            ("its directory damaged", Some(flipped)),
            ("not a font", Some(b"MZ not a font".to_vec())),
            ("a font without the Latin letters", Some(thai)),
        ];
        for (what, bytes) in cases {
            let (mut disk, notes) = Disk::new();
            match bytes {
                Some(bytes) => {
                    disk.files.insert(bold.to_string(), bytes);
                }
                None => {
                    disk.files.remove(bold);
                }
            }
            let mut glyphs = sized_with(disk);
            glyphs.set_style(true, false);
            assert_eq!(drawn(&mut glyphs, "H", 1), without, "{what}: before loading");
            assert!(!glyphs.load_styles(), "{what}");
            assert!(notes.borrow().iter().any(|n| n.contains(bold) && n.contains("made from the regular face")), "{what}: {:?}", notes.borrow());
            assert_eq!(drawn(&mut glyphs, "H", 1), without, "{what}: after");
            assert!(!glyphs.styles_wanted(), "{what}: not asked for again");
        }
    }

    #[test]
    fn without_files_no_style_face_is_wanted() {
        let mut glyphs = Glyphs::new(2).unwrap();
        glyphs.set_style(true, true);
        drawn(&mut glyphs, "é", 1);
        assert!(!glyphs.styles_wanted() && !glyphs.load_styles());
    }

    #[test]
    fn only_what_is_not_printable_ascii_is_drawn_here() {
        assert!(!Glyphs::wanted('a') && !Glyphs::wanted(' ') && !Glyphs::wanted('~'));
        assert_eq!(Glyphs::new(2).unwrap().size(), 19, "9.6 a font pixel");
        assert_eq!(Glyphs::new(0).unwrap().size(), 10, "at least scale 1");
        assert!(Glyphs::wanted('é') && Glyphs::wanted('Ж') && Glyphs::wanted('中'));
    }

    #[test]
    fn subpixels_are_drawn_with_a_colour_of_their_own_at_the_edges() {
        let colours = |glyphs: &mut Glyphs| -> Vec<u32> {
            let mut pixels = vec![0u32; 12 * 20];
            let mut surface = Surface::new(&mut pixels, 12, 20, 12).unwrap();
            glyphs.draw_cluster(&mut surface, &Format::XRGB8888, &['é'], 0, 0, 12, 20, 0xFFFFFF);
            pixels.iter().copied().filter(|p| ((p >> 16) & 0xFF) != (p & 0xFF)).collect()
        };
        let mut glyphs = Glyphs::new(2).unwrap();
        assert!(!glyphs.has_files());
        assert_eq!(glyphs.render(), Render::DEFAULT);
        assert!(colours(&mut glyphs).is_empty(), "white on black in greys");
        let lcd = Render { subpixel: true, ..Render::DEFAULT };
        glyphs.set_render(lcd);
        assert_eq!(glyphs.render(), lcd);
        assert!(!colours(&mut glyphs).is_empty(), "drawn again: red and blue differ at an edge");
        glyphs.set_render(Render::DEFAULT);
        assert!(colours(&mut glyphs).is_empty(), "and back");
    }

    #[test]
    fn bgr_subpixels_draw_rgbs_red_as_blue() {
        // m8-small-1: each pixel's red and blue swapped, drawn the same
        // place - through `subpixel::Subpixel`, as the display's event
        // sets it.
        use crate::subpixel::Subpixel;
        let draw = |way: Subpixel| -> Vec<u32> {
            let mut glyphs = Glyphs::new(2).unwrap();
            glyphs.set_render(way.render(glyphs.render()));
            let mut pixels = vec![0u32; 12 * 20];
            let mut surface = Surface::new(&mut pixels, 12, 20, 12).unwrap();
            glyphs.draw_cluster(&mut surface, &Format::XRGB8888, &['é'], 0, 0, 12, 20, 0xFFFFFF);
            pixels
        };
        let (rgb, bgr) = (draw(Subpixel::Rgb), draw(Subpixel::Bgr));
        let swapped = |p: u32| (p & 0x00FF00) | ((p >> 16) & 0xFF) | ((p & 0xFF) << 16);
        assert_eq!(rgb.iter().map(|&p| swapped(p)).collect::<Vec<_>>(), bgr);
        assert_ne!(rgb, bgr, "an edge is coloured by its side");
        assert!(draw(Subpixel::Grey).iter().all(|p| (p >> 16) & 0xFF == p & 0xFF), "grey: red and blue alike");
    }

    #[test]
    fn a_glyph_is_cut_to_the_columns_asked_for() {
        // Three columns by two rows, each column its own coverage.
        for (subpixel, across) in [(false, 1), (true, 3)] {
            let row: Vec<u8> = [255u8, 0, 255].iter().flat_map(|&c| vec![c; across]).collect();
            let image = Glyph { width: 3, left: 0, top: 0, coverage: [row.clone(), row].concat(), subpixel, ..Default::default() };
            let cut = |columns: (i32, i32)| -> Vec<u32> {
                let mut pixels = vec![0u32; 4 * 2];
                let mut surface = Surface::new(&mut pixels, 4, 2, 4).unwrap();
                clipped(&mut surface, &Format::XRGB8888, 1, 0, &image, columns, 0xFFFFFF);
                assert_eq!(pixels[..4], pixels[4..], "both rows alike");
                pixels[..4].to_vec()
            };
            assert_eq!(cut((0, 4)), [0, 0xFFFFFF, 0, 0xFFFFFF]);
            assert_eq!(cut((2, 4)), [0, 0, 0, 0xFFFFFF], "its first column cut off");
            assert_eq!(cut((0, 3)), [0, 0xFFFFFF, 0, 0], "its last");
            assert_eq!(cut((4, 4)), [0; 4], "nothing left of it");
        }
    }

    #[test]
    // Reads fonts/disk: not under Miri, whose isolation has no files.
    #[cfg_attr(miri, ignore)]
    fn a_disk_that_does_not_answer_is_asked_again_later() {
        // The file service not up yet: no fonts, a box - and after RETRY
        // more characters it is asked again, and is there.
        let (disk, notes) = Disk::new();
        let (down, failing) = (disk.down.clone(), disk.failing.clone());
        down.set(true);
        let mut glyphs = Glyphs::new(2).unwrap();
        glyphs.set_files(alloc::boxed::Box::new(disk));
        let boxed = drawn(&mut glyphs, "中", 2);
        down.set(false);
        for _ in 1..RETRY {
            assert_eq!(drawn(&mut glyphs, "中", 2), boxed, "not asked again at once");
        }
        // The RETRYth: asked again, and the font found - but its read
        // fails part way.
        failing.set(1);
        assert_eq!(drawn(&mut glyphs, "中", 2), boxed);
        // Noted, a box still, and read again only after RETRY more.
        assert!(notes.borrow().iter().any(|n| n.contains("NotoSansCJK-Regular.ttf could not be read")), "{:?}", notes.borrow());
        for _ in 0..RETRY {
            drawn(&mut glyphs, "中", 2);
        }
        assert_ne!(drawn(&mut glyphs, "中", 2), boxed, "read the second time");
        assert_eq!(glyphs.loaded(), ["NotoSansCJK-Regular.ttf"]);
    }

    #[test]
    fn joined_arabic_letters_touch_across_wide_cells() {
        // Beh beh in two cells 18 wide (the terminal's at scale 2), shown
        // right to left: the final form in the left cell, the initial in
        // the right. One row of pixels lit from the final's tail (x 4) to
        // the initial's end (x 26), across both gaps - the joining
        // stroke. Without it, each letter is an 11-pixel glyph in the
        // middle of its cell, 7 pixels from the next.
        let chars: Vec<char> = "\u{628}\u{628}".chars().collect();
        let laid = line(&chars);
        let mut glyphs = Glyphs::new(2).unwrap();
        let mut pixels = vec![0u32; 36 * 34];
        let mut surface = Surface::new(&mut pixels, 36, 34, 36).unwrap();
        glyphs.draw_line(&mut surface, &Format::XRGB8888, &laid, (0, 0), (18, 34), 2, &|_| 0xFFFFFF, &mut |_: &mut Surface, _, _, _| {});
        let joined = (0..34).any(|row| (4..=26).all(|x| pixels[row * 36 + x] & 0xFF > 64));
        assert!(joined, "no row joins the two letters");
    }

    #[test]
    #[cfg_attr(miri, ignore)] // reads the disk's fonts
    fn a_line_is_drawn_in_each_items_style() {
        // A terminal's row with `é` in it (term-14, night-b8): bold asks
        // for the bold face and is not drawn as plain; the style is the
        // item's alone, and the glyphs' own is as it was afterwards.
        let (disk, _) = Disk::new();
        let mut glyphs = sized_with(disk);
        let chars: Vec<char> = "éé".chars().collect();
        let laid = line(&chars);
        let row = |glyphs: &mut Glyphs, bold: fn(&Item) -> (bool, bool)| {
            let mut pixels = vec![0u32; 24 * 20];
            let mut surface = Surface::new(&mut pixels, 24, 20, 24).unwrap();
            glyphs.draw_line_styled(&mut surface, &Format::XRGB8888, &laid, (0, 0), (12, 20), 2, &|_| 0xFFFFFF, &bold, &mut |_: &mut Surface, _, _, _| {});
            let half = |from: usize| -> Vec<u32> { (0..20).flat_map(|y| pixels[y * 24 + from..y * 24 + from + 12].to_vec()).collect() };
            (half(0), half(12))
        };
        let (plain, plain_too) = row(&mut glyphs, |_| (false, false));
        assert_eq!(plain, plain_too);
        assert!(!glyphs.styles_wanted());
        let (first, second) = row(&mut glyphs, |item| (item.cell == 1, false));
        assert_eq!(first, plain, "the first is not bold");
        assert_ne!(second, plain, "the second is");
        assert!(glyphs.styles_wanted(), "and its face is asked for");
        assert_eq!((glyphs.bold, glyphs.italic), (false, false));
    }

    #[test]
    fn a_capital_sits_on_the_bitmap_fonts_baseline_as_tall_as_its_capitals() {
        let rows = cell('Ж');
        let lit: Vec<usize> = (0..20).filter(|&r| rows[r].contains('#')).collect();
        let (first, last) = (*lit.first().unwrap(), *lit.last().unwrap());
        // The bitmap font's capitals: rows 0 to 13 at scale 2.
        assert!(first <= 1, "top {first}:\n{}", rows.join("\n"));
        assert!((12..=13).contains(&last), "bottom {last}:\n{}", rows.join("\n"));
        // Inside its cell, across most of it.
        let columns: Vec<usize> = (0..12).filter(|&c| rows.iter().any(|row| row.as_bytes()[c] == b'#')).collect();
        assert!(columns.len() >= 8);
    }

    #[test]
    fn the_second_font_and_a_box_for_what_none_has() {
        // Hebrew: only in DejaVu Sans.
        assert!(cell('ש').iter().any(|row| row.contains('#')));
        // Chinese, with no disk: in neither - a box, its corners lit.
        let rows = cell('中');
        assert_eq!(&rows[0][1..3], "##");
        assert_eq!(rows[13].as_bytes()[10], b'#');
        assert!(!rows[16].contains('#'), "nothing below the baseline");
    }

    #[test]
    // Reads fonts/disk: not under Miri, whose isolation has no files.
    #[cfg_attr(miri, ignore)]
    fn a_font_from_the_disk_is_loaded_when_first_needed() {
        let (disk, notes) = Disk::new();
        let mut glyphs = Glyphs::new(2).unwrap();
        glyphs.set_files(Box::new(disk));
        // Latin needs nothing from the disk.
        drawn(&mut glyphs, "é", 1);
        assert!(glyphs.loaded().is_empty());
        // 中: the CJK font, loaded; across two cells, not a box.
        let rows = drawn(&mut glyphs, "中", 2);
        assert_eq!(glyphs.loaded(), vec!["NotoSansCJK-Regular.ttf"]);
        assert!(lit(&rows) > 40, "{}", rows.join("\n"));
        assert_ne!(&rows[0][1..3], "##", "not the box");
        // Its middle stroke goes most of the way across both cells.
        let widest = rows.iter().map(|r| r.matches('#').count()).max().unwrap();
        assert!(widest >= 14, "{}", rows.join("\n"));
        // Devanagari: its own font, a second load; the first is kept.
        drawn(&mut glyphs, "क", 1);
        assert_eq!(glyphs.loaded(), vec!["NotoSansCJK-Regular.ttf", "NotoSansDevanagari-Regular.ttf"]);
        let notes = notes.borrow();
        assert!(notes.iter().any(|n| n == "[fonts] loaded NotoSansCJK-Regular.ttf: 13155 glyphs"), "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("broken.ttf: not a font")), "{notes:?}");
        assert!(!notes.iter().any(|n| n.contains("README")), "only .ttf files are looked at");
    }

    #[test]
    // Reads fonts/disk: not under Miri, whose isolation has no files.
    #[cfg_attr(miri, ignore)]
    fn a_syllable_is_shaped_into_its_cells() {
        let (disk, _) = Disk::new();
        let mut glyphs = Glyphs::new(2).unwrap();
        glyphs.set_files(Box::new(disk));
        // क्ष is one conjunct: drawn shaped it is not ka, a virama and ssa
        // side by side - fewer columns lit than the three drawn alone.
        let together = drawn(&mut glyphs, "क्ष", 2);
        let columns = |rows: &[String]| (0..rows[0].len()).filter(|&c| rows.iter().any(|r| r.as_bytes()[c] == b'#')).count();
        assert!(columns(&together) <= 20, "{}", together.join("\n"));
        assert!(lit(&together) > 30);
        // कि: the i sign before the ka - lit at the cluster's left edge.
        let ki = drawn(&mut glyphs, "कि", 2);
        assert!(ki.iter().any(|r| r.as_bytes()[..6].contains(&b'#')), "{}", ki.join("\n"));
    }

    fn shown(text: &str) -> (String, Vec<(usize, usize)>) {
        let chars: Vec<char> = text.chars().collect();
        let line = line(&chars);
        let s = line.items.iter().flat_map(|i| line.chars[i.start..i.end].iter()).collect();
        (s, line.items.iter().map(|i| (i.cell, i.cells)).collect())
    }

    #[test]
    fn a_line_in_the_order_it_is_shown() {
        // Plain text: as it is.
        assert_eq!(shown("ab").0, "ab");
        // Hebrew runs right to left; its brackets, reversed with it, are
        // mirrored, so they still open towards what they hold.
        assert_eq!(shown("ab אב(ג) cd").0, "ab (ג)בא cd");
        // Wide characters take two cells each.
        assert_eq!(shown("中a").1, vec![(0, 2), (2, 1)]);
        // A syllable is one item of its cells; a mark goes with its letter.
        assert_eq!(shown("क्षa").1, vec![(0, 2), (2, 1)]);
        assert_eq!(shown("e\u{301}x").1, vec![(0, 1), (1, 1)]);
        // Arabic: joined, right to left - beh beh shown final then
        // initial (the second on the left); lam-alef one item of two cells.
        assert_eq!(shown("بب").0, "\u{FE90}\u{FE91}");
        assert_eq!(shown("لا").1, vec![(0, 2)]);
    }

    #[test]
    fn cells_and_characters_found_both_ways() {
        let chars: Vec<char> = "a中b".chars().collect();
        let line = line(&chars);
        assert_eq!((line.cell_of(0), line.cell_of(1), line.cell_of(2), line.cell_of(3)), (0, 1, 3, 4));
        assert_eq!((line.at_cell(0), line.at_cell(1), line.at_cell(2), line.at_cell(3), line.at_cell(9)), (0, 1, 1, 2, 3));
        assert_eq!(line.cells, 4);
    }
}
