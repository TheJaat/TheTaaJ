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
    /// What the cells' text is drawn with (K272): the bitmap font at
    /// first; another face when zoomed (`zoomed`).
    pub face: Face,
    /// The text's baseline, in pixels below a cell's top.
    pub baseline: usize,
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
    Some(Place { scale, cell_width, cell_height, pad, columns, rows, content_width, content_height, frame_x, frame_y: frame_top as i32, face: Face::Bitmap, baseline: glyph_height.saturating_sub(1) * scale })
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
    Place { scale, cell_width, cell_height, pad, columns, rows, content_width, content_height, frame_x: 0, frame_y: 0, face: Face::Bitmap, baseline: glyph_height.saturating_sub(1) * scale }
}

/// What the terminal draws its text with (K272).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    /// TheTaaJ's 5x8 bitmap font, each of its pixels `Place::scale`
    /// pixels square: sharp at whole scales, and what the boot tests
    /// read the screen by - so the default.
    Bitmap,
    /// DejaVu Sans Mono (`ttf::embedded::MONO`), ASCII too, at this many
    /// pixels per em: any size, which the bitmap font cannot be.
    Vector(u32),
}

/// The sizes Ctrl+plus and Ctrl+minus step through (K272), in pixels per
/// em: a step about a tenth of the size, as other terminals' zoom - from
/// 10, the smallest at which DejaVu Sans Mono's letters are still told
/// apart without hinting (TheTaaJ's rasteriser has none), to 48, at
/// which an 80-column line still fits a 1920-wide screen.
pub const ZOOM_SIZES: [u32; 13] = [10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 48];

/// The bitmap font's size at `scale`, as a TrueType size: its capitals
/// are 7 font pixels tall and DejaVu's 0.729 em (as `glyphs::Glyphs`).
fn bitmap_em(scale: usize) -> u32 {
    (scale as u32 * 96 + 5) / 10
}

/// The face a zoom step makes of `face` (`step` +1 bigger, -1 smaller,
/// 0 back to the bitmap font): the next size of ZOOM_SIZES past the
/// face's own - the bitmap font's counted as `bitmap_em(scale)`. At
/// either end it stays.
pub fn zoom(face: Face, scale: usize, step: i32) -> Face {
    let now = match face {
        Face::Bitmap => bitmap_em(scale),
        Face::Vector(size) => size,
    };
    let next = match step {
        0 => return Face::Bitmap,
        s if s > 0 => ZOOM_SIZES.iter().copied().find(|&size| size > now),
        _ => ZOOM_SIZES.iter().rev().copied().find(|&size| size < now),
    };
    next.map_or(face, Face::Vector)
}

/// A cell of DejaVu Sans Mono at `size` pixels per em (K272): its
/// advance wide, its ascender to its descender high and a pixel more (a
/// line's gap, so that rows do not touch) - and the baseline, below the
/// cell's top. From the font's own numbers, so nothing is guessed.
pub fn mono_cell(size: u32) -> (usize, usize, usize) {
    let Some(font) = ttf::Font::parse(ttf::embedded::MONO) else { return (size as usize * 6 / 10, size as usize * 12 / 10, size as usize) };
    let em = u32::from(font.units_per_em).max(1);
    let advance = font.glyph('M').map_or(em * 6 / 10, |g| u32::from(font.advance(g)));
    let ascent = u32::try_from(font.ascender).unwrap_or(em);
    let descent = u32::try_from(-i32::from(font.descender)).unwrap_or(0);
    let scaled = |units: u32| ((units * size + em / 2) / em) as usize;
    (scaled(advance).max(1), (scaled(ascent) + scaled(descent) + 1).max(2), scaled(ascent))
}

/// `place` with cells `cell_width` x `cell_height` (K272: zoomed): the
/// window and its pad as they were, as many whole cells as now fit in
/// it - at least one, at most `max_columns` x `max_rows`. The window is
/// not resized: the first terminal's place is the display's to choose.
pub fn refit(place: &Place, cell_width: usize, cell_height: usize, max_columns: usize, max_rows: usize) -> Place {
    let room = |content: u32, cell: usize, most: usize| ((content as usize).saturating_sub(2 * place.pad) / cell.max(1)).clamp(1, most);
    Place {
        cell_width,
        cell_height,
        columns: room(place.content_width, cell_width, max_columns),
        rows: room(place.content_height, cell_height, max_rows),
        ..*place
    }
}

/// `place` drawn in `face` (K272): `refit` with that face's cells - the
/// bitmap font's at the place's scale, for a font of `glyph_width` x
/// `glyph_height`, or DejaVu Sans Mono's at its size (`mono_cell`).
pub fn zoomed(place: &Place, face: Face, (glyph_width, glyph_height): (usize, usize), max_columns: usize, max_rows: usize) -> Place {
    let (width, height, baseline) = match face {
        Face::Bitmap => ((glyph_width + 1) * place.scale, (glyph_height + 2) * place.scale, glyph_height.saturating_sub(1) * place.scale),
        Face::Vector(size) => mono_cell(size),
    };
    Place { face, baseline, ..refit(place, width, height, max_columns, max_rows) }
}

/// What a link is (K274).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    /// An address: `http://`, `https://`, `ftp://` or `file://` and on.
    Url,
    /// An absolute path: '/' at the start of a word, and on.
    Path,
}

/// Characters an address or a path is made of: RFC 3986's (letters,
/// digits, `-._~:/?#[]@!$&'()*+,;=%`) less the quote, which is more often
/// around a link than in it.
fn in_link(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&()*+,;=%".contains(c)
}

/// The link at `column` of `line` (K274), if there is one: its first
/// cell and the one past its end, and what it is. An address or a path
/// runs until a character neither has; the punctuation a sentence puts
/// after one (`.,;:!?`, and a closing bracket with no opening one in
/// it) is not part of it. A path must be more than a '/'.
pub fn link_at(line: &[char], column: usize) -> Option<(usize, usize, Link)> {
    if column >= line.len() || !in_link(line[column]) {
        return None;
    }
    let mut start = column;
    while start > 0 && in_link(line[start - 1]) {
        start -= 1;
    }
    let mut end = column + 1;
    while end < line.len() && in_link(line[end]) {
        end += 1;
    }
    let word: alloc::string::String = line[start..end].iter().collect();
    // An address may come after other text in the run ("see:https://..."):
    // it starts at its scheme.
    let (offset, kind) = match ["https://", "http://", "ftp://", "file://"].iter().filter_map(|scheme| word.find(scheme)).min() {
        Some(at) => (at, Link::Url),
        None if word.starts_with('/') => (0, Link::Path),
        None => return None,
    };
    let start = start + word[..offset].chars().count();
    while end > start + 1 {
        let last = line[end - 1];
        let unopened = |open: char, close: char| last == close && !line[start..end - 1].contains(&open);
        if ".,;:!?".contains(last) || unopened('(', ')') || unopened('[', ']') {
            end -= 1;
        } else {
            break;
        }
    }
    let shortest = if kind == Link::Url { "http://".len() } else { 2 };
    (column >= start && column < end && end - start >= shortest).then_some((start, end, kind))
}

/// Where the parts of a terminal's window go (K271), in its pixels: the
/// tabs' bar - a row of cells across the top, there only when there is
/// more than one tab - and the panes of the tab shown, side by side,
/// each as wide as the others (the last takes what is left over). A
/// pane has the window's pad round its cells, so two panes' cells are
/// two pads apart: the line between them is drawn in that gap.
pub fn layout(place: &Place, tabs: usize, panes: usize) -> (Option<gfx::Rect>, alloc::vec::Vec<gfx::Rect>) {
    let (width, height) = (place.content_width, place.content_height);
    let bar = (tabs > 1).then(|| gfx::Rect::new(0, 0, width, (place.cell_height + place.pad) as u32));
    let top = bar.map_or(0, |bar| bar.height);
    let panes = panes.max(1) as u32;
    let each = width / panes;
    let rects = (0..panes)
        .map(|n| {
            let x = n * each;
            let w = if n + 1 == panes { width - x } else { each };
            gfx::Rect::new(x as i32, top as i32, w, height.saturating_sub(top))
        })
        .collect();
    (bar, rects)
}

/// `place`'s cells in a pane of `width` x `height` pixels (K271): its
/// pad round them, as many as fit, at least one.
pub fn pane(place: &Place, width: u32, height: u32, max_columns: usize, max_rows: usize) -> Place {
    refit(&Place { content_width: width, content_height: height, ..*place }, place.cell_width, place.cell_height, max_columns, max_rows)
}

/// The word at `column` of `line` (K273: a double click): its first cell
/// and the one past its end. A word is letters and digits and what a
/// path, a name or an address holds (`-_.~/:@%+#=`), so that a double
/// click takes a path whole; None on anything else.
pub fn word_at(line: &[char], column: usize) -> Option<(usize, usize)> {
    let in_word = |c: char| c.is_alphanumeric() || "-_.~/:@%+#=".contains(c);
    if column >= line.len() || !in_word(line[column]) {
        return None;
    }
    let mut start = column;
    while start > 0 && in_word(line[start - 1]) {
        start -= 1;
    }
    let mut end = column + 1;
    while end < line.len() && in_word(line[end]) {
        end += 1;
    }
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_tab_has_no_bar_and_panes_share_the_width() {
        let place = place_on(1024, 768).unwrap();
        let (bar, panes) = layout(&place, 1, 1);
        assert_eq!(bar, None);
        assert_eq!(panes, [gfx::Rect::new(0, 0, 984, 632)]);
        let (bar, panes) = layout(&place, 2, 2);
        assert_eq!(bar, Some(gfx::Rect::new(0, 0, 984, 26)));
        assert_eq!(panes, [gfx::Rect::new(0, 26, 492, 606), gfx::Rect::new(492, 26, 492, 606)]);
        let (_, three) = layout(&place, 1, 3);
        assert_eq!(three.iter().map(|r| r.width).sum::<u32>(), 984, "nothing lost to rounding");
        // A pane's cells: as many as fit in it with its pad.
        let half = pane(&place, 492, 606, 320, 120);
        assert_eq!((half.columns, half.rows), ((492 - 12) / 12, (606 - 12) / 20));
        assert_eq!(pane(&place, 1, 1, 320, 120).columns, 1);
    }

    #[test]
    fn a_double_click_takes_a_word_or_a_path() {
        let line: Vec<char> = "ls -l /bin/ls; echo a_b".chars().collect();
        assert_eq!(word_at(&line, 0), Some((0, 2)));
        assert_eq!(word_at(&line, 4), Some((3, 5)));
        assert_eq!(word_at(&line, 8), Some((6, 13)), "a path whole");
        assert_eq!(word_at(&line, 13), None, "the semicolon");
        assert_eq!(word_at(&line, 2), None, "a blank");
        assert_eq!(word_at(&line, 22), Some((20, 23)));
        assert_eq!(word_at(&line, 99), None);
    }

    #[test]
    fn zoom_steps_through_the_sizes_and_stops_at_the_ends() {
        // The bitmap font at scale 2 is 19 pixels per em: one step up is
        // 20, one down 18.
        assert_eq!(zoom(Face::Bitmap, 2, 1), Face::Vector(20));
        assert_eq!(zoom(Face::Bitmap, 2, -1), Face::Vector(18));
        assert_eq!(zoom(Face::Vector(20), 2, 1), Face::Vector(22));
        assert_eq!(zoom(Face::Vector(48), 2, 1), Face::Vector(48));
        assert_eq!(zoom(Face::Vector(10), 2, -1), Face::Vector(10));
        assert_eq!(zoom(Face::Vector(30), 1, 0), Face::Bitmap);
        // Up then down is where it was, between the ends.
        for &size in &ZOOM_SIZES[1..ZOOM_SIZES.len() - 1] {
            assert_eq!(zoom(zoom(Face::Vector(size), 1, 1), 1, -1), Face::Vector(size));
        }
    }

    #[test]
    fn a_mono_cell_is_dejavus_advance_and_line() {
        // DejaVu Sans Mono: 1233 units across, 1901 up and 483 down, of
        // 2048 to an em.
        let (width, height, baseline) = mono_cell(20);
        assert_eq!((width, baseline), (12, 19));
        assert_eq!(height, 19 + 5 + 1);
        for size in ZOOM_SIZES {
            let (w, h, b) = mono_cell(size);
            assert!(w >= 6 && h > b && b > 0, "{size}: {w}x{h}, baseline {b}");
        }
    }

    #[test]
    fn a_zoomed_place_keeps_its_window() {
        let place = place_on(1024, 768).unwrap();
        let (w, h, _) = mono_cell(28);
        let refitted = refit(&place, w, h, 160, 60);
        assert_eq!((refitted.content_width, refitted.content_height, refitted.pad), (place.content_width, place.content_height, place.pad));
        assert_eq!(refitted.columns, (984 - 12) / w);
        assert_eq!(refitted.rows, (632 - 12) / h);
        // `zoomed` picks the face's cells; back to the bitmap font is where
        // it started.
        let vector = zoomed(&place, Face::Vector(28), (5, 8), 160, 60);
        assert_eq!((vector.cell_width, vector.cell_height, vector.face), (w, h, Face::Vector(28)));
        assert_eq!(zoomed(&vector, Face::Bitmap, (5, 8), 160, 60), place);
        // Never no cell, never more than the grid holds.
        assert_eq!((refit(&place, 5000, 5000, 160, 60).columns, refit(&place, 5000, 5000, 160, 60).rows), (1, 1));
        assert_eq!(refit(&place, 1, 1, 160, 60).columns, 160);
    }

    fn link(text: &str, column: usize) -> Option<(String, Link)> {
        let line: Vec<char> = text.chars().collect();
        link_at(&line, column).map(|(start, end, kind)| (line[start..end].iter().collect(), kind))
    }

    #[test]
    fn links_are_found_where_they_are_clicked() {
        let text = "see https://example.org/a?b=1. or /bin/ls, (file:///etc/x) /";
        assert_eq!(link(text, 10), Some(("https://example.org/a?b=1".into(), Link::Url)));
        assert_eq!(link(text, 4), link(text, 28));
        assert_eq!(link(text, 37), Some(("/bin/ls".into(), Link::Path)));
        assert_eq!(link(text, 46), Some(("file:///etc/x".into(), Link::Url)));
        // Not a link: a plain word, a blank, a lone '/', past the end.
        assert_eq!(link(text, 0), None);
        assert_eq!(link(text, 3), None);
        assert_eq!(link(text, text.len() - 1), None);
        assert_eq!(link(text, 500), None);
        // The comma after the path is not the path's; a bracket opened in
        // it is.
        assert_eq!(link("a /x/(1)", 3), Some(("/x/(1)".into(), Link::Path)));
        assert_eq!(link("prefix:http://h", 0), None);
        assert_eq!(link("prefix:http://h", 9), Some(("http://h".into(), Link::Url)));
    }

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
