//! Cells drawn, kept (gui-fast-1): a terminal's character cell - its
//! paper, its glyph and the lines under it - drawn once in pixels for a
//! character, a look and two colours, then copied wherever the same cell
//! is drawn again, as terminals keep their glyphs (Alacritty's, foot's
//! atlases). A cell drawn from the bitmap font was a fill and a test and
//! a `put` for each of its pixels; a kept one is one row copy per pixel
//! row.
//!
//! Direct-mapped: each key has one slot, a new key takes the slot from
//! the one there. Every cell is the same size; another size (the
//! terminal zoomed, or a screen of another scale) empties the cache.

use gfx::{Image, Rect, Surface};

/// Slots: a terminal's few dozen characters in a handful of colours fit
/// with room; 512 cells of 16 x 18 pixels are 576 KiB.
pub const SLOTS: usize = 512;

/// A cell as drawn: its character, its look (`console::Attr`'s bits)
/// and its ink and paper, in the window's pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub c: char,
    pub attr: u32,
    pub ink: u32,
    pub paper: u32,
}

impl Key {
    fn slot(&self) -> usize {
        // FNV-1a over the four words: neighbouring characters and
        // colours land far apart.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for word in [self.c as u32, self.attr, self.ink, self.paper] {
            hash ^= u64::from(word);
            hash = hash.wrapping_mul(0x100_0000_01b3);
        }
        (hash ^ (hash >> 29)) as usize % SLOTS
    }
}

/// The kept cells: `width` x `height` pixels each, `SLOTS` of them, made
/// at the first cell kept.
pub struct Cells {
    width: u32,
    height: u32,
    keys: [Option<Key>; SLOTS],
    pixels: alloc::vec::Vec<u32>,
    /// Cells copied from the cache, and drawn and kept (for the tests).
    pub hits: u64,
    pub misses: u64,
}

impl Default for Cells {
    fn default() -> Self {
        Cells::new()
    }
}

impl Cells {
    pub const fn new() -> Cells {
        Cells { width: 0, height: 0, keys: [None; SLOTS], pixels: alloc::vec::Vec::new(), hits: 0, misses: 0 }
    }

    /// Cells are `width` x `height` from now on: if that is another
    /// size, everything kept is let go.
    pub fn size(&mut self, width: u32, height: u32) {
        if (self.width, self.height) != (width, height) {
            self.width = width;
            self.height = height;
            self.keys = [None; SLOTS];
            self.pixels = alloc::vec::Vec::new();
        }
    }

    /// Everything kept let go (the colours or the font changed under
    /// the same keys).
    pub fn clear(&mut self) {
        self.keys = [None; SLOTS];
    }

    fn cell_pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }

    /// The cell `key` copied to (x, y) of `surface`, if it is kept and
    /// all of it is on the surface: whether it was.
    pub fn draw(&mut self, surface: &mut Surface, key: &Key, x: i32, y: i32) -> bool {
        let slot = key.slot();
        if self.keys[slot] != Some(*key) || !inside(surface, x, y, self.width, self.height) {
            return false;
        }
        let n = self.cell_pixels();
        let Some(image) = Image::new(&self.pixels[slot * n..(slot + 1) * n], self.width, self.height, self.width as usize) else { return false };
        surface.copy(&image, image.bounds(), x, y);
        self.hits += 1;
        true
    }

    /// The cell drawn at (x, y) of `surface` kept as `key`'s - only if
    /// all of it is on the surface.
    pub fn keep(&mut self, surface: &Surface, key: &Key, x: i32, y: i32) {
        if self.width == 0 || self.height == 0 || !inside(surface, x, y, self.width, self.height) {
            return;
        }
        let n = self.cell_pixels();
        if self.pixels.is_empty() {
            self.pixels = alloc::vec![0; n * SLOTS];
        }
        let slot = key.slot();
        let cell = &mut self.pixels[slot * n..(slot + 1) * n];
        let Some(mut kept) = Surface::new(cell, self.width, self.height, self.width as usize) else { return };
        kept.copy(&surface.image(), Rect::new(x, y, self.width, self.height), 0, 0);
        self.keys[slot] = Some(*key);
        self.misses += 1;
    }
}

/// The `width` x `height` cell at (x, y) is all on `surface`.
fn inside(surface: &Surface, x: i32, y: i32, width: u32, height: u32) -> bool {
    let cell = Rect::new(x, y, width, height);
    width > 0 && height > 0 && cell.clip(&surface.bounds()) == cell
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: char, ink: u32) -> Key {
        Key { c, attr: 0, ink, paper: 0x10 }
    }

    /// A cell drawn the slow way: its paper, then a mark that depends on
    /// the key.
    fn drawn(surface: &mut Surface, key: &Key, x: i32, y: i32) {
        surface.fill(Rect::new(x, y, 4, 5), key.paper);
        surface.put(x + (key.c as i32 % 4), y + 2, key.ink);
    }

    #[test]
    fn a_kept_cell_is_copied_as_it_was_drawn() {
        let mut pixels = alloc::vec![7u32; 40 * 20];
        let mut surface = Surface::new(&mut pixels, 40, 20, 40).unwrap();
        let mut cells = Cells::new();
        cells.size(4, 5);
        let a = key('a', 0xFF);
        assert!(!cells.draw(&mut surface, &a, 0, 0));
        drawn(&mut surface, &a, 0, 0);
        cells.keep(&surface, &a, 0, 0);
        // Elsewhere, copied: the same pixels as drawn there.
        let mut want = alloc::vec![7u32; 40 * 20];
        let mut expected = Surface::new(&mut want, 40, 20, 40).unwrap();
        drawn(&mut expected, &a, 0, 0);
        drawn(&mut expected, &a, 12, 10);
        assert!(cells.draw(&mut surface, &a, 12, 10));
        assert_eq!(pixels, want);
    }

    #[test]
    fn another_key_or_size_is_not_taken_for_it() {
        let mut pixels = alloc::vec![0u32; 40 * 20];
        let mut surface = Surface::new(&mut pixels, 40, 20, 40).unwrap();
        let mut cells = Cells::new();
        cells.size(4, 5);
        let a = key('a', 0xFF);
        drawn(&mut surface, &a, 0, 0);
        cells.keep(&surface, &a, 0, 0);
        assert!(!cells.draw(&mut surface, &key('a', 0xFE), 8, 0));
        assert!(!cells.draw(&mut surface, &Key { attr: 1, ..a }, 8, 0));
        assert!(!cells.draw(&mut surface, &Key { paper: 1, ..a }, 8, 0));
        // Partly off the surface: neither copied nor kept.
        assert!(!cells.draw(&mut surface, &a, 38, 0));
        cells.size(4, 6);
        assert!(!cells.draw(&mut surface, &a, 8, 0));
    }

    #[test]
    fn a_slot_taken_by_another_key_forgets_the_first() {
        let mut pixels = alloc::vec![0u32; 40 * 20];
        let mut surface = Surface::new(&mut pixels, 40, 20, 40).unwrap();
        let mut cells = Cells::new();
        cells.size(4, 5);
        let a = key('a', 1);
        // A key with the same slot.
        let other = (2..100_000u32).map(|ink| key('a', ink)).find(|k| k.slot() == a.slot()).unwrap();
        drawn(&mut surface, &a, 0, 0);
        cells.keep(&surface, &a, 0, 0);
        drawn(&mut surface, &other, 0, 0);
        cells.keep(&surface, &other, 0, 0);
        assert!(!cells.draw(&mut surface, &a, 8, 0));
        assert!(cells.draw(&mut surface, &other, 8, 0));
        cells.clear();
        assert!(!cells.draw(&mut surface, &other, 8, 0));
    }
}
