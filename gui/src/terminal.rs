//! Where the terminal goes on the screen, and how big its cells are
//! (K115).
//!
//! Two programs need the same answer: the terminal (`term`), which
//! draws the cells and asks for a window of the size they make, and the
//! window server (`display`), which puts that window in its place - the
//! whole screen below the band, with a margin all round - and draws the
//! band. Each works it out from the screen's size alone, here, so they
//! cannot disagree.

use crate::desktop::{BORDER, TITLE_HEIGHT};

/// The terminal's place and cells on a screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    /// Pixels per font pixel: 2 on screens 800 wide or more.
    pub scale: usize,
    /// A cell, in pixels: a glyph and the space after and below it.
    pub cell_width: usize,
    pub cell_height: usize,
    /// Space between the window's edge and the cells, all round.
    pub pad: usize,
    /// Whole cells that fit.
    pub columns: usize,
    pub rows: usize,
    /// What the terminal draws: the cells and the pad round them.
    pub content_width: u32,
    pub content_height: u32,
    /// The window's frame's top-left corner, on the screen.
    pub frame_x: i32,
    pub frame_y: i32,
}

/// Where the band at the top of the screen ends: the desktop's, with
/// the system's name in it.
pub fn band_end(screen_height: u32) -> u32 {
    screen_height / 12
}

/// The terminal's place on a `width` x `height` screen, for a font of
/// `glyph_width` x `glyph_height` and at most `max_columns` x `max_rows`
/// cells. None if not even one cell fits.
pub fn place(width: u32, height: u32, glyph_width: usize, glyph_height: usize, max_columns: usize, max_rows: usize) -> Option<Place> {
    let scale = if width >= 800 { 2 } else { 1 };
    let (cell_width, cell_height) = ((glyph_width + 1) * scale, (glyph_height + 2) * scale);
    let margin = 8 * scale as u32;
    let pad = 3 * scale;
    let frame_top = band_end(height) + margin;
    let room_x = (width.checked_sub(2 * margin + 2 * BORDER)? as usize).checked_sub(2 * pad)?;
    let room_y = (height.checked_sub(frame_top + margin + TITLE_HEIGHT + 2 * BORDER)? as usize).checked_sub(2 * pad)?;
    let (columns, rows) = (room_x / cell_width, room_y / cell_height);
    if columns == 0 || rows == 0 {
        return None;
    }
    let (columns, rows) = (columns.min(max_columns), rows.min(max_rows));
    let (content_width, content_height) = ((columns * cell_width + 2 * pad) as u32, (rows * cell_height + 2 * pad) as u32);
    let frame_x = ((width - (content_width + 2 * BORDER)) / 2) as i32;
    Some(Place { scale, cell_width, cell_height, pad, columns, rows, content_width, content_height, frame_x, frame_y: frame_top as i32 })
}

/// An extra terminal's window (K?-more-terminals): `columns` x `rows`
/// cells at `scale`, the cells as the first terminal's at that scale.
/// It is an ordinary window, put where the window server puts windows,
/// so the frame's place is left 0; and it knows nothing of the screen,
/// so a size that does not fit is the caller's to avoid.
pub fn window(columns: usize, rows: usize, glyph_width: usize, glyph_height: usize, scale: usize) -> Place {
    let (cell_width, cell_height) = ((glyph_width + 1) * scale, (glyph_height + 2) * scale);
    let pad = 3 * scale;
    let (content_width, content_height) = ((columns * cell_width + 2 * pad) as u32, (rows * cell_height + 2 * pad) as u32);
    Place { scale, cell_width, cell_height, pad, columns, rows, content_width, content_height, frame_x: 0, frame_y: 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extra_terminal_has_the_first_ones_cells() {
        let first = place_on(1024, 768).unwrap();
        let extra = window(64, 20, 5, 8, first.scale);
        assert_eq!((extra.cell_width, extra.cell_height, extra.pad), (first.cell_width, first.cell_height, first.pad));
        assert_eq!((extra.columns, extra.rows), (64, 20));
        assert_eq!((extra.content_width, extra.content_height), (64 * 12 + 12, 20 * 20 + 12));
    }

    /// The console crate's font, and its grid's limits.
    fn place_on(width: u32, height: u32) -> Option<Place> {
        place(width, height, 5, 8, 160, 60)
    }

    #[test]
    fn the_terminal_on_qemus_screens_is_where_it_always_was() {
        // The numbers the display worked out itself before K115, as its
        // boot logs say ("console 81x31", "window 1 "terminal" opened,
        // 984x632 at (19, 80)"): the gui tests click and drag the
        // terminal by them. 1024x768 is the PC's screen in the tests;
        // 1280x800 is the other one the logs show.
        let place = place_on(1024, 768).unwrap();
        assert_eq!((place.scale, place.cell_width, place.cell_height, place.pad), (2, 12, 20, 6));
        assert_eq!((place.columns, place.rows), (81, 31));
        assert_eq!((place.content_width, place.content_height), (984, 632));
        assert_eq!((place.frame_x, place.frame_y), (19, 80));
        let place = place_on(1280, 800).unwrap();
        assert_eq!((place.columns, place.rows), (102, 33));
        assert_eq!((place.content_width, place.content_height), (1236, 672));
        assert_eq!((place.frame_x, place.frame_y), (21, 82));
    }

    #[test]
    fn a_small_screen_has_small_cells() {
        let place = place_on(640, 480).unwrap();
        assert_eq!(place.scale, 1);
        assert_eq!((place.cell_width, place.cell_height), (6, 10));
        // The frame fits on the screen, below the band.
        assert!(place.frame_x >= 0 && place.frame_x as u32 + place.content_width + 2 * BORDER <= 640);
        assert!(place.frame_y as u32 >= band_end(480));
        assert!(place.frame_y as u32 + TITLE_HEIGHT + place.content_height + 2 * BORDER <= 480);
    }

    #[test]
    fn the_grid_limits_cap_the_cells() {
        let place = place_on(2048, 2048).unwrap();
        assert_eq!((place.columns, place.rows), (160, 60));
    }

    #[test]
    fn a_screen_too_small_for_one_cell_has_no_terminal() {
        assert_eq!(place_on(20, 20), None);
        assert_eq!(place_on(1, 1), None);
        assert_eq!(place_on(0, 0), None);
    }
}
