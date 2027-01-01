//! A window's shadow drawn from pieces worked out once (look-1,
//! docs/design/look.md §2): `compose::shadow_alpha` is the one shape,
//! but asking it for every pixel of every frame is a distance and a
//! division a pixel. Its shape only depends on where a pixel is from the
//! frame's corners, so for each darkness the display keeps:
//!
//! - the three corner pieces - the right band's top rows (`SHADOW` x
//!   `SHADOW_OFFSET`), its bottom rows below the core (`SHADOW` x
//!   (`SHADOW` - `SHADOW_OFFSET`)), the bottom band's first columns
//!   (`SHADOW_OFFSET` x `SHADOW`);
//! - the fade across the right band beside the core (one alpha a
//!   column, the same on every row) and down the bottom band under it
//!   (one alpha a row, the same in every column).
//!
//! A shadow is then the corner pieces looked up, the right band's
//! middle a lookup a pixel, and the bottom band's middle - the long
//! part, as wide as the window - eight rows each darkened by one alpha,
//! four or eight pixels at a time (`Surface::darken`). Bit for bit what
//! `shade` with `shadow_alpha` draws (the tests compare every pixel).

use crate::compose::{shadow_alpha, SHADOW_OFFSET};
use crate::desktop::SHADOW;
use gfx::{Format, Rect, Surface};

const S: usize = SHADOW as usize;
const O: usize = SHADOW_OFFSET as usize;

/// How many darknesses are kept: two (focused, not) for each of the
/// three strengths a theme may choose.
pub const KEPT: usize = 6;

/// One darkness's pieces, about 100 bytes.
#[derive(Clone, Copy)]
struct Tile {
    darkest: u8,
    /// The right band's rows above the core: [row][column].
    top: [[u8; S]; O],
    /// The right band's rows below the core.
    corner: [[u8; S]; S - O],
    /// The bottom band's columns left of the core: [row][column].
    left: [[u8; O]; S],
    /// Across the right band beside the core, a column each.
    across: [u8; S],
    /// Down the bottom band under the core, a row each.
    down: [u8; S],
}

impl Tile {
    /// Worked out from `shadow_alpha` on a frame big enough that no
    /// piece reaches another: the shape is the same for any frame wider
    /// and taller than `SHADOW_OFFSET`.
    fn new(darkest: u8) -> Tile {
        let frame = Rect::new(0, 0, 64, 64);
        let (right, bottom) = (64, 64);
        let alpha = |x: i32, y: i32| shadow_alpha(frame, darkest, x, y);
        let mut tile = Tile { darkest, top: [[0; S]; O], corner: [[0; S]; S - O], left: [[0; O]; S], across: [0; S], down: [0; S] };
        for (j, row) in tile.top.iter_mut().enumerate() {
            for (i, a) in row.iter_mut().enumerate() {
                *a = alpha(right + i as i32, j as i32);
            }
        }
        for (j, row) in tile.corner.iter_mut().enumerate() {
            for (i, a) in row.iter_mut().enumerate() {
                *a = alpha(right + i as i32, bottom + (O + j) as i32);
            }
        }
        for (j, row) in tile.left.iter_mut().enumerate() {
            for (i, a) in row.iter_mut().enumerate() {
                *a = alpha(i as i32, bottom + j as i32);
            }
        }
        for i in 0..S {
            tile.across[i] = alpha(right + i as i32, O as i32);
            tile.down[i] = alpha(O as i32, bottom + i as i32);
        }
        tile
    }
}

/// The pieces of each darkness drawn so far, at most `KEPT` (a few
/// hundred bytes in all: nothing to give back under memory pressure).
pub struct Tiles {
    kept: [Option<Tile>; KEPT],
    /// Where the next new darkness goes once all are taken.
    next: usize,
}

impl Default for Tiles {
    fn default() -> Tiles {
        Tiles::new()
    }
}

impl Tiles {
    pub const fn new() -> Tiles {
        Tiles { kept: [None; KEPT], next: 0 }
    }

    /// `darkest`'s pieces: kept, or worked out now and kept (in place
    /// of the oldest if all `KEPT` are taken).
    fn tile(&mut self, darkest: u8) -> Tile {
        if let Some(tile) = self.kept.iter().flatten().find(|tile| tile.darkest == darkest) {
            return *tile;
        }
        let tile = Tile::new(darkest);
        let place = self.kept.iter().position(Option::is_none).unwrap_or_else(|| {
            let place = self.next;
            self.next = (self.next + 1) % KEPT;
            place
        });
        self.kept[place] = Some(tile);
        tile
    }

    /// How many darknesses are kept now.
    pub fn count(&self) -> usize {
        self.kept.iter().flatten().count()
    }

    /// `frame`'s shadow, at most `darkest` dark, drawn on `surface` with
    /// the screen's (0, 0) at (`dx`, `dy`) - as `shade` with
    /// `shadow_alpha` over `compose::shadow_bands` draws it, cut to the
    /// surface. A frame not wider and taller than `SHADOW_OFFSET` has
    /// pieces that meet: drawn the slow way.
    pub fn draw(&mut self, surface: &mut Surface, format: &Format, frame: Rect, darkest: u8, dx: i32, dy: i32) {
        let f = frame.offset(dx, dy);
        if darkest == 0 {
            return;
        }
        if f.width as usize <= O || f.height as usize <= O {
            for band in crate::compose::shadow_bands(f) {
                surface.shade(band, 0, format, |x, y| shadow_alpha(f, darkest, x, y));
            }
            return;
        }
        let tile = self.tile(darkest);
        let (right, bottom) = (f.x + f.width as i32, f.y + f.height as i32);
        let (s, o) = (S as u32, O as u32);
        // The right band: its rows above the core, beside it (to the
        // core's foot, `SHADOW_OFFSET` below the frame's), below it.
        surface.shade(Rect::new(right, f.y, s, o), 0, format, |x, y| tile.top[(y - f.y) as usize][(x - right) as usize]);
        surface.shade(Rect::new(right, f.y + O as i32, s, f.height), 0, format, |x, _| tile.across[(x - right) as usize]);
        surface.shade(Rect::new(right, bottom + O as i32, s, s - o), 0, format, |x, y| tile.corner[(y - bottom) as usize - O][(x - right) as usize]);
        // The bottom band: its first columns, then the rest of each row
        // one alpha.
        surface.shade(Rect::new(f.x, bottom, o, s), 0, format, |x, y| tile.left[(y - bottom) as usize][(x - f.x) as usize]);
        for (j, &alpha) in tile.down.iter().enumerate() {
            surface.darken(Rect::new(f.x + O as i32, bottom + j as i32, f.width - o, 1), format, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::{shadow_bands, shadow_darkest};
    use alloc::vec;
    use alloc::vec::Vec;

    /// What `shade` with `shadow_alpha` draws, and what `Tiles::draw`
    /// draws, on the same scattered picture.
    fn both(width: u32, height: u32, frame: Rect, darkest: u8, format: &Format, tiles: &mut Tiles, dx: i32, dy: i32) -> (Vec<u32>, Vec<u32>) {
        let picture: Vec<u32> = (0..width * height).map(|n| n.wrapping_mul(0x9E37_79B9) & 0x00FF_FFFF).collect();
        let (mut slow, mut fast) = (picture.clone(), picture);
        let f = frame.offset(dx, dy);
        let mut surface = Surface::new(&mut slow, width, height, width as usize).unwrap();
        for band in shadow_bands(f) {
            surface.shade(band, 0, format, |x, y| shadow_alpha(f, darkest, x, y));
        }
        tiles.draw(&mut Surface::new(&mut fast, width, height, width as usize).unwrap(), format, frame, darkest, dx, dy);
        (slow, fast)
    }

    #[test]
    fn the_pieces_draw_the_shadow_as_its_shape_says() {
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        let mut tiles = Tiles::new();
        for format in [Format::XRGB8888, rgb565] {
            for darkest in [shadow_darkest(true), shadow_darkest(false), 48, 144, 255, 1] {
                // Every small size (the slow way and the first sizes of the
                // fast one), and some big ones; on the surface, cut by each
                // of its edges, and wholly off it.
                for (w, h) in (1..14).flat_map(|w| (1..14).map(move |h| (w, h))).chain([(60, 20), (20, 60), (90, 70)]) {
                    for (x, y) in [(5, 6), (-4, -3), (70 - w as i32, 50 - h as i32), (40, 30), (-30, 10), (300, 300)] {
                        let frame = Rect::new(x, y, w, h);
                        let (slow, fast) = both(80, 60, frame, darkest, &format, &mut tiles, 0, 0);
                        assert_eq!(slow, fast, "{frame:?}, darkest {darkest}");
                    }
                }
                // Moved, as a part of the screen is drawn (`dx`, `dy`).
                let (slow, fast) = both(80, 60, Rect::new(100, 90, 40, 30), darkest, &format, &mut tiles, -90, -70);
                assert_eq!(slow, fast);
            }
        }
    }

    #[test]
    fn at_most_kept_darknesses_are_kept() {
        let mut tiles = Tiles::default();
        let mut pixels = vec![0u32; 40 * 40];
        let mut surface = Surface::new(&mut pixels, 40, 40, 40).unwrap();
        for darkest in 1..=10u8 {
            tiles.draw(&mut surface, &Format::XRGB8888, Rect::new(2, 2, 20, 20), darkest, 0, 0);
            assert_eq!(tiles.count(), usize::from(darkest).min(KEPT));
        }
        // The same again: found, nothing added; and none at all.
        tiles.draw(&mut surface, &Format::XRGB8888, Rect::new(2, 2, 20, 20), 10, 0, 0);
        tiles.draw(&mut surface, &Format::XRGB8888, Rect::new(2, 2, 20, 20), 0, 0, 0);
        assert_eq!(tiles.count(), KEPT);
        // A darkness pushed out is made again, drawing the same.
        let (slow, fast) = both(40, 40, Rect::new(2, 2, 20, 20), 1, &Format::XRGB8888, &mut tiles, 0, 0);
        assert_eq!(slow, fast);
    }
}
