//! A drop-down (widgets-1): a box showing the chosen item, and a list
//! of the items that opens under it - in a popup of the display's when
//! the program's toolkit can ask one (`taaj::app`, libtaajui), else
//! drawn over the window at `list_rect`.
//!
//! Keys, closed: Up, Down, Page Up and Down, Home and End choose the
//! item before or after at once; a letter chooses the next item that
//! starts with it; Enter or space opens the list. Open: the same keys
//! move the lit row, Enter or space chooses it and closes the list,
//! Escape (`escape`) closes it with the choice as it was. A press on
//! the box opens or closes the list, one on a row chooses that row, one
//! anywhere else closes it.

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

use gfx::{Format, Rect, Surface};

use super::{edge_and_face, text_line, ControlOutcome, List, ListOutcome, CELL_WIDTH};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Metric, Theme};

/// The most rows the open list shows at once; more scroll.
pub const COMBO_ROWS: usize = 8;

/// The arrow's room at the box's right, in pixels.
const ARROW_ROOM: u32 = 24;

/// A drop-down: items, one chosen, and a list to choose from.
pub struct ComboBox {
    /// The box (closed), in the window's coordinates.
    pub rect: Rect,
    /// The list's logic: its items, its lit row (the choice while
    /// closed), its scrolling. Its rect is the open list's, inside the
    /// edge.
    list: List,
    /// The choice, as the program sees it (the list's lit row may move
    /// away from it while open).
    chosen: Option<usize>,
    /// The list is open. A `Cell`, so that whoever only draws the form
    /// can end it (`end`): `taaj::app` does when the display ended the
    /// list's popup.
    open: Cell<bool>,
    /// The left button was down at the last report: a press is its
    /// going down.
    buttons: u8,
}

impl ComboBox {
    /// A drop-down at `rect` with `items`, the first chosen (none when
    /// there are none).
    pub fn new(rect: Rect, items: &[&str]) -> ComboBox {
        let mut combo = ComboBox { rect, list: List::new(Rect::default()), chosen: None, open: Cell::new(false), buttons: 0 };
        combo.set_items(items.iter().map(|&item| String::from(item)).collect());
        combo
    }

    /// The box moved or resized (libtaajui's layout): the list with it.
    pub fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
        self.place_list();
    }

    /// New items; the first chosen, the list closed.
    pub fn set_items(&mut self, items: Vec<String>) {
        self.list.set_items(items);
        self.chosen = self.list.selected();
        self.open.set(false);
        self.place_list();
    }

    pub fn items(&self) -> &[String] {
        self.list.items()
    }

    /// The chosen item's index.
    pub fn selected(&self) -> Option<usize> {
        self.chosen
    }

    /// Chooses item `index` (past the end: the last), as the program
    /// asks - no outcome, as a list's `select_row`.
    pub fn select(&mut self, index: usize) {
        if self.list.items().is_empty() {
            return;
        }
        self.list.select_row(index);
        self.chosen = self.list.selected();
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// Opens the list, its lit row the choice. Nothing to open when
    /// there are no items.
    pub fn open(&mut self) -> bool {
        if self.open.get() || self.list.items().is_empty() {
            return false;
        }
        self.place_list();
        if let Some(chosen) = self.chosen {
            self.list.select_row(chosen);
        }
        self.open.set(true);
        true
    }

    /// Closes the list, the choice as it was. Whether it was open.
    pub fn close(&mut self) -> bool {
        let was = self.end();
        if let Some(chosen) = self.chosen {
            self.list.select_row(chosen);
        }
        was
    }

    /// As `close`, through a shared borrow: the list's lit row is put
    /// back on the choice when it next opens. Whether it was open.
    pub fn end(&self) -> bool {
        self.open.replace(false)
    }

    /// Escape: the open list closed (true), or nothing to do (false).
    pub fn escape(&mut self) -> bool {
        self.close()
    }

    /// Where the open list is - the whole of it, its 1-pixel edge
    /// included - when drawn over the window: under the box, as wide,
    /// COMBO_ROWS rows at most. A popup of the display's is this size,
    /// anchored on `rect`; its pointer is given to `pointer` as if it
    /// were here.
    pub fn list_rect(&self) -> Rect {
        let rows = self.list.items().len().clamp(1, COMBO_ROWS) as u32;
        Rect::new(self.rect.x, self.rect.y + self.rect.height as i32, self.rect.width.max(CELL_WIDTH * 4), rows * self.list.row_height + 2)
    }

    /// The list's logic placed inside `list_rect`'s edge (after the box
    /// moved or the items changed).
    fn place_list(&mut self) {
        let outer = self.list_rect();
        self.list.rect = Rect::new(outer.x + 1, outer.y + 1, outer.width - 2, outer.height - 2);
    }

    /// The row a letter leads to: the next item after `from` starting
    /// with it (any case), round to the first.
    fn typed(&self, c: char, from: Option<usize>) -> Option<usize> {
        let items = self.list.items();
        let count = items.len();
        let start = from.map_or(0, |at| at + 1);
        (0..count).map(|step| (start + step) % count).find(|&i| items[i].chars().next().is_some_and(|first| first.to_lowercase().eq(c.to_lowercase())))
    }

    /// A key, to the drop-down with the focus.
    pub fn key(&mut self, key: Key) -> ControlOutcome {
        if self.list.items().is_empty() {
            return ControlOutcome::Nothing;
        }
        if self.open.get() {
            return match key {
                Key::Enter | Key::Char(' ') => {
                    let lit = self.list.selected();
                    self.open.set(false);
                    self.choose(lit)
                }
                Key::Char(c) if !c.is_control() => match self.typed(c, self.list.selected()) {
                    Some(row) => {
                        self.list.select_row(row);
                        ControlOutcome::Redraw
                    }
                    None => ControlOutcome::Nothing,
                },
                _ => match self.list.key(key) {
                    ListOutcome::Nothing => ControlOutcome::Nothing,
                    _ => ControlOutcome::Redraw,
                },
            };
        }
        match key {
            Key::Enter | Key::Char(' ') => {
                self.open();
                ControlOutcome::Redraw
            }
            Key::Char(c) if !c.is_control() => {
                let row = self.typed(c, self.chosen);
                self.choose(row)
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End => {
                // The list shows COMBO_ROWS when open: a page is that.
                let page = COMBO_ROWS - 1;
                let at = self.chosen.unwrap_or(0);
                let last = self.list.items().len() - 1;
                let row = match key {
                    Key::Up => at.saturating_sub(1),
                    Key::Down => (at + 1).min(last),
                    Key::PageUp => at.saturating_sub(page),
                    Key::PageDown => (at + page).min(last),
                    Key::Home => 0,
                    _ => last,
                };
                self.choose(Some(row))
            }
            _ => ControlOutcome::Nothing,
        }
    }

    /// `row` chosen: Selected if the choice changed, else Redraw (the
    /// list closed) - or Nothing for no row.
    fn choose(&mut self, row: Option<usize>) -> ControlOutcome {
        let Some(row) = row else { return if self.open.get() { ControlOutcome::Nothing } else { ControlOutcome::Redraw } };
        self.list.select_row(row);
        let changed = self.chosen != Some(row);
        self.chosen = Some(row);
        if changed {
            ControlOutcome::Selected(row)
        } else {
            ControlOutcome::Redraw
        }
    }

    /// The pointer at (x, y) with `buttons`.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if self.open.get() {
            // The list's own logic first: its scroll bar's thumb held, a
            // row pressed.
            let inside = self.list.rect.contains(x, y);
            let outcome = self.list.pointer(x, y, buttons);
            return match outcome {
                ListOutcome::Selected(row) | ListOutcome::Activated(row) => {
                    self.open.set(false);
                    self.choose(Some(row))
                }
                ListOutcome::Scrolled => ControlOutcome::Redraw,
                ListOutcome::Nothing if pressed && !inside && !self.list_rect().contains(x, y) => {
                    // On the box or anywhere else: closed as it was.
                    self.close();
                    ControlOutcome::Redraw
                }
                ListOutcome::Nothing => ControlOutcome::Nothing,
            };
        }
        if pressed && self.rect.contains(x, y) && self.open() {
            // The list takes this press's release as a report with no
            // button, not as a press.
            self.list.pointer(x, y, buttons);
            return ControlOutcome::Redraw;
        }
        ControlOutcome::Nothing
    }

    /// The wheel over the open list scrolls it.
    pub fn wheel(&mut self, clicks: i32) -> ControlOutcome {
        if !self.open.get() {
            return ControlOutcome::Nothing;
        }
        match self.list.wheel(clicks) {
            ListOutcome::Nothing => ControlOutcome::Nothing,
            _ => ControlOutcome::Redraw,
        }
    }

    /// The box: the choice, an arrow at its right; its edge the accent's
    /// when it has the focus.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        let face = edge_and_face(surface, r, theme, focused);
        surface.fill(face, theme.button);
        let line = theme.metric(Metric::TextHeight);
        let y = r.y + (r.height.saturating_sub(line) / 2) as i32;
        if let Some(chosen) = self.chosen.and_then(|i| self.list.items().get(i)) {
            let cells = (face.width.saturating_sub(ARROW_ROOM + 6) / CELL_WIDTH) as usize;
            text_line(surface, face.x + 5, y, chosen, cells, theme.button_text, glyphs, format);
        }
        // The arrow: a triangle pointing down (up while open), 5 rows.
        let cx = face.x + face.width as i32 - (ARROW_ROOM / 2) as i32;
        let cy = r.y + (r.height / 2) as i32 - 2;
        for row in 0..5i32 {
            let half = if self.open.get() { row } else { 4 - row };
            surface.fill(Rect::new(cx - half, cy + row, (half * 2 + 1) as u32, 1), theme.button_text);
        }
    }

    /// The open list, its top-left at (x, y) - `list_rect`'s place over
    /// the window, or (0, 0) of its popup: an edge in the border colour (the ring in the accent is the box's), the lit
    /// row in the selection's colours. Nothing when closed.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_list(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format, x: i32, y: i32) {
        if !self.open.get() {
            return;
        }
        let outer = self.list_rect();
        let (dx, dy) = (x - outer.x, y - outer.y);
        surface.fill(Rect::new(x, y, outer.width, outer.height), theme.border);
        self.list.draw_at(surface, theme, true, glyphs, format, dx, dy);
    }

    /// What the screen reader says of it: the choice, "combo box", its
    /// place; open, the lit row and its place.
    pub fn spoken(&self) -> String {
        let count = self.list.items().len();
        let (row, open) = if self.open.get() { (self.list.selected(), ", expanded") } else { (self.chosen, "") };
        match row.and_then(|i| self.list.items().get(i).map(|item| (i, item))) {
            Some((i, item)) => alloc::format!("{item}, combo box{open}, {} of {count}", i + 1),
            None => String::from("combo box, empty"),
        }
    }

    /// The box's text's height: a row of the theme's.
    pub fn height() -> u32 {
        text_height() + 12
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn colours() -> Theme {
        Theme::new(Format::XRGB8888)
    }

    fn combo() -> ComboBox {
        ComboBox::new(Rect::new(10, 10, 160, 28), &["red", "green", "blue", "Black"])
    }

    fn pixel(pixels: &[u32], width: u32, x: i32, y: i32) -> u32 {
        pixels[(y as u32 * width + x as u32) as usize]
    }

    #[test]
    fn keys_choose_at_once_while_closed_and_move_the_lit_row_while_open() {
        let mut c = combo();
        assert_eq!(c.selected(), Some(0));
        assert_eq!(c.key(Key::Down), ControlOutcome::Selected(1));
        assert_eq!(c.key(Key::End), ControlOutcome::Selected(3));
        assert_eq!(c.key(Key::Down), ControlOutcome::Redraw, "at the last: the same");
        assert_eq!(c.key(Key::Home), ControlOutcome::Selected(0));
        assert_eq!(c.key(Key::Up), ControlOutcome::Redraw);
        assert_eq!(c.key(Key::PageDown), ControlOutcome::Selected(3));
        assert_eq!(c.key(Key::PageUp), ControlOutcome::Selected(0));
        // Enter opens; the lit row moves, the choice does not.
        assert_eq!(c.key(Key::Enter), ControlOutcome::Redraw);
        assert!(c.is_open());
        assert_eq!(c.key(Key::Down), ControlOutcome::Redraw);
        assert_eq!(c.key(Key::Down), ControlOutcome::Redraw);
        assert_eq!(c.selected(), Some(0));
        assert_eq!(c.spoken(), "blue, combo box, expanded, 3 of 4");
        // Escape: closed, as it was.
        assert!(c.escape());
        assert!(!c.escape(), "twice: nothing");
        c.open();
        c.key(Key::Down);
        assert!(c.end(), "ended through a shared borrow");
        assert!(!c.is_open());
        c.open();
        assert_eq!(c.list.selected(), Some(0), "lit on the choice again");
        c.close();
        assert_eq!(c.selected(), Some(0));
        assert_eq!(c.spoken(), "red, combo box, 1 of 4");
        // Space opens; Enter chooses the lit row.
        assert_eq!(c.key(Key::Char(' ')), ControlOutcome::Redraw);
        c.key(Key::Down);
        assert_eq!(c.key(Key::Enter), ControlOutcome::Selected(1));
        assert!(!c.is_open());
        // Open and Enter at once: the same choice, closed again.
        c.key(Key::Enter);
        assert_eq!(c.key(Key::Enter), ControlOutcome::Redraw);
        assert!(!c.is_open());
        assert_eq!(c.key(Key::Left), ControlOutcome::Nothing);
        c.key(Key::Enter);
        assert_eq!(c.key(Key::Left), ControlOutcome::Nothing, "open: not a list's key");
    }

    #[test]
    fn a_letter_goes_to_the_next_item_starting_with_it() {
        let mut c = combo();
        assert_eq!(c.key(Key::Char('b')), ControlOutcome::Selected(2), "blue");
        assert_eq!(c.key(Key::Char('B')), ControlOutcome::Selected(3), "Black: any case, the next");
        assert_eq!(c.key(Key::Char('b')), ControlOutcome::Selected(2), "round again");
        assert_eq!(c.key(Key::Char('z')), ControlOutcome::Redraw, "none: nothing chosen, the box as it is");
        assert_eq!(c.selected(), Some(2));
        c.key(Key::Enter);
        assert_eq!(c.key(Key::Char('g')), ControlOutcome::Redraw);
        assert_eq!(c.key(Key::Char('z')), ControlOutcome::Nothing);
        assert_eq!(c.key(Key::Enter), ControlOutcome::Selected(1));
    }

    #[test]
    fn the_pointer_opens_chooses_and_closes() {
        let mut c = combo();
        let list = c.list_rect();
        assert_eq!(list, Rect::new(10, 38, 160, 4 * (text_height() + 8) + 2));
        // A press on the box opens; its release does nothing more.
        assert_eq!(c.pointer(20, 20, LEFT), ControlOutcome::Redraw);
        assert_eq!(c.pointer(20, 20, 0), ControlOutcome::Nothing);
        assert!(c.is_open());
        // A press on the third row chooses it.
        let row = c.list.row_rect(2).unwrap();
        assert_eq!(c.pointer(row.x + 5, row.y + 3, LEFT), ControlOutcome::Selected(2));
        c.pointer(row.x + 5, row.y + 3, 0);
        assert!(!c.is_open());
        // Open, then a press outside: closed, nothing chosen; on the box:
        // the same.
        c.pointer(20, 20, LEFT);
        c.pointer(20, 20, 0);
        assert_eq!(c.pointer(300, 300, LEFT), ControlOutcome::Redraw);
        c.pointer(300, 300, 0);
        assert!(!c.is_open());
        c.pointer(20, 20, LEFT);
        c.pointer(20, 20, 0);
        assert_eq!(c.pointer(20, 20, LEFT), ControlOutcome::Redraw);
        assert!(!c.is_open());
        assert_eq!(c.selected(), Some(2));
        // Held down (no new press) elsewhere: nothing.
        assert_eq!(c.pointer(300, 300, LEFT), ControlOutcome::Nothing);
        assert_eq!(c.wheel(1), ControlOutcome::Nothing, "closed: no wheel");
    }

    #[test]
    fn a_long_list_shows_eight_rows_and_scrolls() {
        let names: Vec<String> = (0..20).map(|n| alloc::format!("item {n}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut c = ComboBox::new(Rect::new(0, 0, 200, 28), &refs);
        assert_eq!(c.list_rect().height, COMBO_ROWS as u32 * (text_height() + 8) + 2);
        c.open();
        assert_eq!(c.key(Key::End), ControlOutcome::Redraw);
        assert_eq!(c.key(Key::Enter), ControlOutcome::Selected(19));
        c.open();
        assert_eq!(c.list.top(), 12, "the choice in sight when it opens");
        assert_eq!(c.wheel(1), ControlOutcome::Redraw);
        assert_eq!(c.list.top(), 9);
        assert_eq!(c.key(Key::Home), ControlOutcome::Redraw);
        c.close();
        assert_eq!(c.key(Key::PageUp), ControlOutcome::Selected(12));
        assert_eq!(c.key(Key::PageDown), ControlOutcome::Selected(19));
    }

    #[test]
    fn an_empty_drop_down_does_nothing() {
        let mut c = ComboBox::new(Rect::new(0, 0, 100, 28), &[]);
        assert_eq!(c.selected(), None);
        assert!(!c.open());
        assert_eq!(c.key(Key::Enter), ControlOutcome::Nothing);
        assert_eq!(c.key(Key::Down), ControlOutcome::Nothing);
        assert_eq!(c.pointer(5, 5, LEFT), ControlOutcome::Nothing);
        c.select(3);
        assert_eq!(c.selected(), None);
        assert_eq!(c.spoken(), "combo box, empty");
        // Items given later: the first chosen; select past the end: the last.
        c.set_items(alloc::vec![String::from("a"), String::from("b")]);
        assert_eq!(c.selected(), Some(0));
        c.select(9);
        assert_eq!(c.selected(), Some(1));
        assert_eq!(c.items().len(), 2);
    }

    #[test]
    fn it_is_drawn_in_the_theme_s_colours_the_ring_and_the_list_in_the_accent() {
        for theme in [colours(), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), colours().accented(Format::XRGB8888, 0x2B6CB0)] {
            let (w, h) = (200u32, 200u32);
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            let mut c = combo();
            c.draw(&mut surface, &theme, false, &mut None, &Format::XRGB8888);
            assert_eq!(pixel(&pixels, w, 10, 10), theme.role(Role::Edge), "its edge, unfocused");
            assert_eq!(pixel(&pixels, w, 12, 12), theme.role(Role::Button), "its face");
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            c.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            assert_eq!(pixel(&pixels, w, 10, 10), theme.role(Role::Focus), "the ring in the accent");
            assert_eq!(pixel(&pixels, w, 11, 11), theme.role(Role::Focus), "two pixels wide");
            // The arrow's tip, in the button's text colour.
            let cx = 10 + 2 + (160 - 4) - 12;
            assert_eq!(pixel(&pixels, w, cx, 10 + 14 - 2 + 4), theme.role(Role::ButtonText));
            // Open: the list under it, its edge the accent's, the lit row
            // the selection's.
            c.key(Key::Enter);
            c.key(Key::Down);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            let outer = c.list_rect();
            c.draw_list(&mut surface, &theme, &mut None, &Format::XRGB8888, outer.x, outer.y);
            assert_eq!(pixel(&pixels, w, outer.x, outer.y), theme.role(Role::Border));
            assert_ne!(theme.role(Role::Border), theme.role(Role::Selection), "the edge apart from the lit row");
            let lit = c.list.row_rect(1).unwrap();
            assert_eq!(pixel(&pixels, w, lit.x + lit.width as i32 - 2, lit.y + 1), theme.role(Role::Selection));
            let other = c.list.row_rect(2).unwrap();
            assert_eq!(pixel(&pixels, w, other.x + other.width as i32 - 2, other.y + 1), theme.role(Role::Window));
            // At another place (the popup's (0, 0)): the same pixels there.
            let (pw, ph) = (outer.width, outer.height);
            let mut popup = alloc::vec![0u32; (pw * ph) as usize];
            let mut surface = Surface::new(&mut popup, pw, ph, pw as usize).unwrap();
            c.draw_list(&mut surface, &theme, &mut None, &Format::XRGB8888, 0, 0);
            for y in 0..ph as i32 {
                for x in 0..pw as i32 {
                    assert_eq!(pixel(&popup, pw, x, y), pixel(&pixels, w, outer.x + x, outer.y + y), "({x}, {y})");
                }
            }
            // Closed: no list drawn.
            c.close();
            let mut surface = Surface::new(&mut popup, pw, ph, pw as usize).unwrap();
            surface.fill(Rect::new(0, 0, pw, ph), 7);
            c.draw_list(&mut surface, &theme, &mut None, &Format::XRGB8888, 0, 0);
            assert!(popup.iter().all(|&p| p == 7));
        }
        assert!(ComboBox::height() >= text_height());
    }
}
