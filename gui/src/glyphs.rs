//! Characters beyond ASCII in a grid of cells (K43, K117): the terminal
//! and the editor draw ASCII in TheTaaJ's own 5x8 font, as before, and
//! every other character with a TrueType glyph (`ttf`), sized and placed
//! to sit among them - its capitals as tall as the bitmap font's, on the
//! same baseline, in the middle of its cell. DejaVu Sans Mono draws first;
//! what it has not, DejaVu Sans (Hebrew, more symbols). A character no
//! font has is a box, as fonts show a missing glyph.

use alloc::vec;
use gfx::{Format, Rect, Surface};
use ttf::{Font, Fonts};

/// Glyphs kept, drawn once each: a screen of text uses a few hundred.
const KEEP: usize = 512;

/// The fonts, and the size they are drawn at for cells of a scale.
pub struct Glyphs {
    fonts: Fonts<'static>,
    /// Pixels per em: the bitmap font's capitals are 7 font pixels tall,
    /// DejaVu's 0.729 em - so 9.6 pixels per em for each font pixel.
    size: u32,
    /// The bitmap font's baseline, below a cell's top: under its seventh
    /// row, where ',' and 'g' go on into the eighth.
    baseline: i32,
}

impl Glyphs {
    /// For cells whose font pixels are `scale` x `scale`. None if the
    /// fonts TheTaaJ carries cannot be read (they always can: a test says).
    pub fn new(scale: usize) -> Option<Glyphs> {
        let fonts = vec![Font::parse(ttf::embedded::MONO)?, Font::parse(ttf::embedded::SANS)?];
        let scale = scale.max(1) as u32;
        Some(Glyphs { fonts: Fonts::new(fonts, KEEP), size: (scale * 96 + 5) / 10, baseline: 7 * scale as i32 })
    }

    /// Pixels per em the glyphs are drawn at.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Whether `c` is drawn here, not by the bitmap font: everything but
    /// printable ASCII (and the space, which is nothing).
    pub fn wanted(c: char) -> bool {
        !(c == ' ' || c.is_ascii_graphic())
    }

    /// `c` in `colour`, in the cell whose top-left corner is (x, y) and
    /// `width` x `height` big - over what is there (the cell's paper,
    /// drawn first by the caller).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, surface: &mut Surface, format: &Format, c: char, x: i32, y: i32, width: u32, height: u32, colour: u32) {
        let baseline = y + self.baseline;
        match self.fonts.glyph(c, self.size) {
            Some(glyph) => {
                let left = x + (width as i32 - glyph.advance as i32) / 2 + glyph.left;
                surface.coverage(left, baseline - glyph.top, glyph.width, &glyph.coverage, colour, format);
            }
            None => {
                // No font has it: an empty box, a cell's width less a
                // pixel each side, from the capitals' top to the baseline.
                let top = y + (height as i32 - 1).min(self.baseline) - self.baseline;
                let boxed = Rect::new(x + 1, top.max(y), width.saturating_sub(2), (baseline - top.max(y)).max(1) as u32);
                surface.fill(Rect::new(boxed.x, boxed.y, boxed.width, 1), colour);
                surface.fill(Rect::new(boxed.x, boxed.y + boxed.height as i32 - 1, boxed.width, 1), colour);
                surface.fill(Rect::new(boxed.x, boxed.y, 1, boxed.height), colour);
                surface.fill(Rect::new(boxed.x + boxed.width as i32 - 1, boxed.y, 1, boxed.height), colour);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// A 12x20 cell (scale 2) with `c` drawn white on black: which pixels
    /// it lit, as rows of '#' and '.'.
    fn cell(c: char) -> Vec<String> {
        let mut glyphs = Glyphs::new(2).unwrap();
        let mut pixels = vec![0u32; 12 * 20];
        let mut surface = Surface::new(&mut pixels, 12, 20, 12).unwrap();
        glyphs.draw(&mut surface, &Format::XRGB8888, c, 0, 0, 12, 20, 0xFFFFFF);
        pixels.chunks(12).map(|row| row.iter().map(|&p| if p & 0xFF > 128 { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn only_what_is_not_printable_ascii_is_drawn_here() {
        assert!(!Glyphs::wanted('a') && !Glyphs::wanted(' ') && !Glyphs::wanted('~'));
        assert_eq!(Glyphs::new(2).unwrap().size(), 19, "9.6 a font pixel");
        assert_eq!(Glyphs::new(0).unwrap().size(), 10, "at least scale 1");
        assert!(Glyphs::wanted('é') && Glyphs::wanted('Ж') && Glyphs::wanted('中'));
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
        // Chinese: in neither - a box, its corners lit.
        let rows = cell('中');
        assert_eq!(&rows[0][1..3], "##");
        assert_eq!(rows[13].as_bytes()[10], b'#');
        assert!(!rows[16].contains('#'), "nothing below the baseline");
    }
}
