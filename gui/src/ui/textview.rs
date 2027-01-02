//! Lines of text to edit (taaj_ui_text_*, k275-capi-1): the toolkit has
//! a one-line `TextField` and the editor's whole `text::Editor` (files,
//! find, prompts, its own keys); a C program's window wants the plain
//! middle - a box of lines, a cursor, the keys every text box has - so
//! it is here, small, and tested on the host.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Theme};
use crate::widgets::{inset, text_line, CELL_WIDTH};

/// The most characters a text view holds, line ends counted (libtaajui's
/// TAAJ_UI_TEXT_MAX).
pub const TEXT_MAX: usize = 65536;

/// One line's height: the font's, and a pixel above and below.
pub const ROW_HEIGHT: u32 = 18;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TextView {
    lines: Vec<Vec<char>>,
    /// The cursor: its line and the character before which it stands.
    row: usize,
    column: usize,
    /// The first line and column shown.
    top: usize,
    left: usize,
    /// Characters in all, the line ends counted: at most TEXT_MAX.
    chars: usize,
    rect: Rect,
    /// Where the selection started (k275-capi-2): Shift with a move, or
    /// Ctrl+A; from here to the cursor is selected.
    anchor: Option<(usize, usize)>,
}

impl Default for TextView {
    fn default() -> TextView {
        TextView::new()
    }
}

impl TextView {
    pub fn new() -> TextView {
        TextView { lines: vec![Vec::new()], row: 0, column: 0, top: 0, left: 0, chars: 0, rect: Rect::default(), anchor: None }
    }

    /// The text replaced, cut to TEXT_MAX characters; the cursor at its
    /// start. "\r" is dropped (a file from another system).
    pub fn set_text(&mut self, text: &str) {
        self.lines = vec![Vec::new()];
        self.chars = 0;
        for c in text.chars() {
            if self.chars >= TEXT_MAX {
                break;
            }
            match c {
                '\r' => continue,
                '\n' => self.lines.push(Vec::new()),
                c => {
                    if let Some(line) = self.lines.last_mut() {
                        line.push(c);
                    }
                }
            }
            self.chars += 1;
        }
        self.row = 0;
        self.column = 0;
        self.top = 0;
        self.left = 0;
        self.anchor = None;
    }

    /// The lines joined by "\n".
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (n, line) in self.lines.iter().enumerate() {
            if n > 0 {
                text.push('\n');
            }
            text.extend(line.iter());
        }
        text
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    /// The selection, (row, column) of its start then its end; None if
    /// nothing is selected (no anchor, or the anchor at the cursor).
    pub fn selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.anchor?;
        let cursor = (self.row, self.column.min(self.line_len(self.row)));
        let anchor = (anchor.0.min(self.lines.len() - 1), anchor.1.min(self.line_len(anchor.0.min(self.lines.len() - 1))));
        (anchor != cursor).then(|| (anchor.min(cursor), anchor.max(cursor)))
    }

    /// The selected text, its lines joined by "\n" (a copy or a cut).
    pub fn selected_text(&self) -> Option<String> {
        let ((r0, c0), (r1, c1)) = self.selection()?;
        let mut text = String::new();
        for (row, line) in self.lines.iter().enumerate().take(r1 + 1).skip(r0) {
            let from = if row == r0 { c0 } else { 0 };
            let to = if row == r1 { c1 } else { line.len() };
            if row > r0 {
                text.push('\n');
            }
            text.extend(line[from.min(to)..to].iter());
        }
        Some(text)
    }

    /// The selection taken out, the cursor where it began: whether there
    /// was one.
    pub fn delete_selection(&mut self) -> bool {
        let Some(((r0, c0), (r1, c1))) = self.selection() else {
            self.anchor = None;
            return false;
        };
        // What goes: the rest of the first line, the lines between, the
        // start of the last, and a line end per line joined.
        let between: usize = (r0 + 1..r1).map(|row| self.line_len(row)).sum();
        let removed = if r0 == r1 { c1 - c0 } else { (self.line_len(r0) - c0) + between + c1 + (r1 - r0) };
        let tail = self.lines[r1].split_off(c1);
        self.lines[r0].truncate(c0);
        self.lines[r0].extend(tail);
        self.lines.drain(r0 + 1..=r1);
        self.chars -= removed;
        self.row = r0;
        self.column = c0;
        self.anchor = None;
        self.follow();
        true
    }

    /// Text put in at the cursor, over the selection (a paste): "\n"
    /// starts a line, "\r" is dropped, a tab is a space and other control
    /// characters are left out; nothing past TEXT_MAX characters in all.
    /// Whether the text changed. Linear in the text: the line is split at
    /// the cursor once, and the paste's lines built whole.
    pub fn insert(&mut self, text: &str) -> bool {
        let took = self.delete_selection();
        let at = self.column.min(self.line_len(self.row));
        let tail = self.lines[self.row].split_off(at);
        let mut added = false;
        let mut row = self.row;
        let mut new_lines: Vec<Vec<char>> = Vec::new();
        for c in text.chars() {
            if self.chars >= TEXT_MAX {
                break;
            }
            let c = if c == '\t' { ' ' } else { c };
            if c == '\n' {
                new_lines.push(Vec::new());
                row += 1;
            } else if c.is_control() {
                continue;
            } else {
                match new_lines.last_mut() {
                    Some(line) => line.push(c),
                    None => self.lines[self.row].push(c),
                }
            }
            self.chars += 1;
            added = true;
        }
        let column = match new_lines.last() {
            Some(line) => line.len(),
            None => self.lines[self.row].len(),
        };
        match new_lines.last_mut() {
            Some(line) => line.extend(tail),
            None => self.lines[self.row].extend(tail),
        }
        let after = self.row + 1;
        self.lines.splice(after..after, new_lines);
        self.row = row;
        self.column = column;
        self.follow();
        took || added
    }

    pub fn top(&self) -> usize {
        self.top
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Line `row`'s text ("" past the end).
    pub fn line(&self, row: usize) -> String {
        self.lines.get(row).map_or_else(String::new, |line| line.iter().collect())
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
        self.follow();
    }

    fn rows_shown(&self) -> usize {
        (self.rect.height.saturating_sub(8) / ROW_HEIGHT).max(1) as usize
    }

    fn columns_shown(&self) -> usize {
        (self.rect.width.saturating_sub(10) / CELL_WIDTH).max(1) as usize
    }

    fn line_len(&self, row: usize) -> usize {
        self.lines.get(row).map_or(0, Vec::len)
    }

    /// The view moved to keep the cursor in it.
    fn follow(&mut self) {
        let (rows, columns) = (self.rows_shown(), self.columns_shown());
        if self.row < self.top {
            self.top = self.row;
        } else if self.row >= self.top + rows {
            self.top = self.row + 1 - rows;
        }
        if self.column < self.left {
            self.left = self.column;
        } else if self.column >= self.left + columns {
            self.left = self.column + 1 - columns;
        }
    }

    /// One key: whether it was taken, and whether the text changed.
    /// `shift` held stretches the selection with the moves (k275-capi-2);
    /// Ctrl+A selects everything; typing, Enter, Backspace and Delete
    /// take a selection out first (Backspace and Delete only that).
    pub fn key(&mut self, key: Key, shift: bool) -> (bool, bool) {
        let moving = matches!(key, Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End);
        if moving {
            if shift {
                self.anchor.get_or_insert((self.row, self.column.min(self.line_len(self.row))));
            } else {
                self.anchor = None;
            }
        }
        if key == Key::Control(b'a') {
            self.anchor = Some((0, 0));
            self.row = self.lines.len() - 1;
            self.column = self.line_len(self.row);
            self.follow();
            return (true, false);
        }
        let typing = matches!(key, Key::Enter) || matches!(key, Key::Char(c) if !c.is_control());
        if matches!(key, Key::Backspace | Key::Delete) && self.delete_selection() {
            return (true, true);
        }
        let took = typing && self.delete_selection();
        let (taken, changed) = self.key_plain(key);
        (taken, changed || took)
    }

    fn key_plain(&mut self, key: Key) -> (bool, bool) {
        let last = self.lines.len() - 1;
        let page = self.rows_shown().saturating_sub(1).max(1);
        let (taken, changed) = match key {
            Key::Char(c) if !c.is_control() => {
                if self.chars < TEXT_MAX {
                    if let Some(line) = self.lines.get_mut(self.row) {
                        let at = self.column.min(line.len());
                        line.insert(at, c);
                        self.column = at + 1;
                        self.chars += 1;
                    }
                    (true, true)
                } else {
                    (true, false)
                }
            }
            Key::Enter => {
                if self.chars < TEXT_MAX && self.row < self.lines.len() {
                    let at = self.column.min(self.line_len(self.row));
                    let rest = self.lines[self.row].split_off(at);
                    self.lines.insert(self.row + 1, rest);
                    self.row += 1;
                    self.column = 0;
                    self.chars += 1;
                    (true, true)
                } else {
                    (true, false)
                }
            }
            Key::Backspace => {
                if self.column > 0 {
                    let at = self.column.min(self.line_len(self.row));
                    if at > 0 {
                        self.lines[self.row].remove(at - 1);
                        self.column = at - 1;
                        self.chars -= 1;
                    }
                    (true, true)
                } else if self.row > 0 {
                    let line = self.lines.remove(self.row);
                    self.row -= 1;
                    self.column = self.line_len(self.row);
                    self.lines[self.row].extend(line);
                    self.chars -= 1;
                    (true, true)
                } else {
                    (true, false)
                }
            }
            Key::Delete => {
                let length = self.line_len(self.row);
                if self.column < length {
                    self.lines[self.row].remove(self.column);
                    self.chars -= 1;
                    (true, true)
                } else if self.row < last {
                    let next = self.lines.remove(self.row + 1);
                    self.lines[self.row].extend(next);
                    self.chars -= 1;
                    (true, true)
                } else {
                    (true, false)
                }
            }
            Key::Left => {
                if self.column > 0 {
                    self.column -= 1;
                } else if self.row > 0 {
                    self.row -= 1;
                    self.column = self.line_len(self.row);
                }
                (true, false)
            }
            Key::Right => {
                if self.column < self.line_len(self.row) {
                    self.column += 1;
                } else if self.row < last {
                    self.row += 1;
                    self.column = 0;
                }
                (true, false)
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                self.row = match key {
                    Key::Up => self.row.saturating_sub(1),
                    Key::Down => (self.row + 1).min(last),
                    Key::PageUp => self.row.saturating_sub(page),
                    _ => (self.row + page).min(last),
                };
                self.column = self.column.min(self.line_len(self.row));
                (true, false)
            }
            Key::Home => {
                self.column = 0;
                (true, false)
            }
            Key::End => {
                self.column = self.line_len(self.row);
                (true, false)
            }
            _ => (false, false),
        };
        self.follow();
        (taken, changed)
    }

    /// The wheel: `clicks` times three lines up (positive) or down; the
    /// cursor stays where it is.
    pub fn wheel(&mut self, clicks: i32) {
        let most = self.lines.len().saturating_sub(self.rows_shown()) as i64;
        self.top = (self.top as i64 - i64::from(clicks) * 3).clamp(0, most) as usize;
    }

    /// A press at (x, y), in the view's space: the cursor to the nearest
    /// place.
    pub fn click(&mut self, x: i32, y: i32) {
        let row = self.top + (y.saturating_sub(self.rect.y + 4).max(0) as u32 / ROW_HEIGHT) as usize;
        self.row = row.min(self.lines.len() - 1);
        let cell = (x.saturating_sub(self.rect.x + 4).max(0) as u32 + CELL_WIDTH / 2) / CELL_WIDTH;
        self.column = (self.left + cell as usize).min(self.line_len(self.row));
        self.anchor = None;
        self.follow();
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        if r.width < 4 || r.height < 4 {
            return;
        }
        surface.fill(r, if focused { theme.focus } else { theme.button_edge });
        surface.fill(inset(r, 1), theme.panel);
        // The lines are drawn cut at the box's inside.
        let inside = inset(r, 2);
        let (mut area, at) = surface.region(inside);
        let (x, y0) = (r.x + 4 - at.x, r.y + 4 - at.y);
        let columns = self.columns_shown();
        let offset = (ROW_HEIGHT - text_height()) as i32 / 2;
        let selection = self.selection();
        for (n, line) in self.lines.iter().enumerate().skip(self.top).take(self.rows_shown()) {
            let y = y0 + ((n - self.top) as u32 * ROW_HEIGHT) as i32 + offset;
            // The selection's part of this line, as TextField draws its
            // own (the button's colour behind the text); a line end
            // selected shows as one cell more.
            if let Some(((r0, c0), (r1, c1))) = selection {
                if n >= r0 && n <= r1 {
                    let from = if n == r0 { c0 } else { 0 };
                    let to = if n == r1 { c1 } else { line.len() + 1 };
                    let (from, to) = (from.max(self.left), to.min(self.left + columns));
                    if from < to {
                        let sx = x + ((from - self.left) as u32 * CELL_WIDTH) as i32;
                        area.fill(Rect::new(sx, y0 + ((n - self.top) as u32 * ROW_HEIGHT) as i32, (to - from) as u32 * CELL_WIDTH, ROW_HEIGHT), theme.button);
                    }
                }
            }
            let shown: String = line.iter().skip(self.left).take(columns).collect();
            text_line(&mut area, x, y, &shown, columns, theme.text, glyphs, format);
        }
        if focused && self.row >= self.top && self.row < self.top + self.rows_shown() && self.column >= self.left {
            let cx = x + ((self.column - self.left) as u32 * CELL_WIDTH) as i32;
            let cy = y0 + ((self.row - self.top) as u32 * ROW_HEIGHT) as i32;
            area.fill(Rect::new(cx - 1, cy, 2, ROW_HEIGHT), theme.focus);
        }
    }
}

// Its own tests, without libtaajui (the `c` feature): since widgets-1 the
// Rust toolkit's TextArea is built on it too, so it is counted there.
#[cfg(test)]
mod tests {
    use super::*;

    fn view(text: &str) -> TextView {
        let mut view = TextView::default();
        view.set_rect(Rect::new(0, 0, 10 + 5 * CELL_WIDTH, 8 + 3 * ROW_HEIGHT));
        view.set_text(text);
        view
    }

    #[test]
    fn keys_move_edit_and_join_lines() {
        let mut v = view("ab\r\ncd\nef");
        assert_eq!((v.line_count(), v.line(1), v.line(9)), (3, String::from("cd"), String::new()));
        assert_eq!(v.key(Key::End, false), (true, false));
        assert_eq!(v.cursor(), (0, 2));
        assert_eq!(v.key(Key::Right, false), (true, false), "past the end: the next line");
        assert_eq!(v.cursor(), (1, 0));
        assert_eq!(v.key(Key::Left, false), (true, false));
        assert_eq!(v.cursor(), (0, 2));
        v.key(Key::Left, false);
        assert_eq!(v.cursor(), (0, 1));
        v.key(Key::Home, false);
        assert_eq!(v.key(Key::Left, false), (true, false), "at the very start: nowhere");
        assert_eq!(v.key(Key::Backspace, false), (true, false));
        v.key(Key::Down, false);
        v.key(Key::Down, false);
        v.key(Key::Down, false);
        assert_eq!(v.cursor(), (2, 0));
        v.key(Key::End, false);
        assert_eq!(v.key(Key::Right, false), (true, false), "at the very end: nowhere");
        assert_eq!(v.key(Key::Delete, false), (true, false));
        v.key(Key::Up, false);
        v.key(Key::End, false);
        assert_eq!(v.key(Key::Delete, false), (true, true), "a line end: the next line joined");
        assert_eq!(v.text(), "ab\ncdef");
        v.key(Key::Home, false);
        assert_eq!(v.key(Key::Backspace, false), (true, true), "at a line's start: joined to the one before");
        assert_eq!(v.text(), "abcdef");
        assert_eq!(v.key(Key::Delete, false), (true, true));
        assert_eq!(v.key(Key::Backspace, false), (true, true));
        assert_eq!(v.text(), "adef");
        assert_eq!(v.key(Key::Enter, false), (true, true));
        assert_eq!(v.key(Key::Char('x'), false), (true, true));
        assert_eq!(v.text(), "a\nxdef");
        assert_eq!(v.key(Key::Tab, false), (false, false), "Tab is the form's");
        for _ in 0..6 {
            v.key(Key::Enter, false);
        }
        v.key(Key::PageUp, false);
        assert_eq!(v.cursor().0, 5, "a page: the rows shown less one");
        v.key(Key::PageDown, false);
        assert_eq!(v.cursor().0, 7);
    }

    #[test]
    fn a_selection_is_copied_cut_and_typed_over() {
        let mut v = view("one\ntwo\nthree");
        assert_eq!(v.selection(), None);
        assert_eq!(v.selected_text(), None);
        assert!(!v.delete_selection());
        v.key(Key::Right, true);
        v.key(Key::Down, true);
        assert_eq!(v.selected_text().as_deref(), Some("one\nt"));
        assert_eq!(v.key(Key::Char('Z'), false), (true, true), "typed over");
        assert_eq!(v.text(), "Zwo\nthree");
        v.key(Key::Control(b'a'), false);
        assert_eq!(v.selected_text().as_deref(), Some("Zwo\nthree"));
        assert_eq!(v.key(Key::Backspace, false), (true, true), "the selection only");
        assert_eq!(v.text(), "");
        assert!(v.insert("a\tb\u{7}\nc\r\nd"));
        assert_eq!(v.text(), "a b\nc\nd");
        assert_eq!(v.cursor(), (2, 1));
        v.key(Key::Home, false);
        v.key(Key::Up, true);
        assert!(v.insert("xy"), "a paste over the selection");
        assert_eq!(v.text(), "a b\nxyd");
        assert!(!v.insert(""));
    }

    #[test]
    fn it_holds_at_most_text_max() {
        let mut v = view(&"x".repeat(TEXT_MAX + 5));
        assert_eq!(v.text().len(), TEXT_MAX);
        assert_eq!(v.key(Key::Char('y'), false), (true, false));
        assert_eq!(v.key(Key::Enter, false), (true, false));
        assert!(!v.insert("zz"));
    }

    #[test]
    fn the_wheel_and_a_click_move_the_view_and_cursor() {
        let mut v = view("0\n1\n2\n3\n4\n5\n6\n7\nlong line here");
        v.wheel(-1);
        assert_eq!(v.top(), 3);
        v.wheel(-9);
        assert_eq!(v.top(), 6, "no further than the last page");
        v.wheel(9);
        assert_eq!(v.top(), 0);
        v.key(Key::Control(b'a'), false);
        assert_eq!(v.cursor(), (8, 14));
        assert!(v.top() > 0 && v.rect() == Rect::new(0, 0, 10 + 5 * CELL_WIDTH, 8 + 3 * ROW_HEIGHT));
        v.click(4 + 2 * CELL_WIDTH as i32, 4 + ROW_HEIGHT as i32);
        assert_eq!(v.selection(), None);
        assert_eq!(v.cursor().0, v.top() + 1);
        v.key(Key::Home, false);
        v.click(-50, -50);
        assert_eq!(v.cursor(), (v.top(), 0));
    }

    #[test]
    fn it_is_drawn_in_the_theme_s_roles_with_its_selection() {
        for theme in [Theme::new(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888)] {
            let mut v = view("ab\ncd");
            let (w, h) = (v.rect().width, v.rect().height);
            let mut pixels = vec![0u32; (w * h) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            v.draw(&mut surface, &theme, false, &mut None, &Format::XRGB8888);
            assert_eq!(pixels[0], theme.button_edge);
            v.key(Key::Right, true);
            v.key(Key::Down, true);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            v.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            assert_eq!(pixels[0], theme.focus);
            assert!(pixels.contains(&theme.button), "the selection");
            // Too small to draw: nothing.
            let mut tiny = TextView::new();
            tiny.set_rect(Rect::new(0, 0, 3, 3));
            let mut none = vec![7u32; 9];
            let mut surface = Surface::new(&mut none, 3, 3, 3).unwrap();
            tiny.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            assert!(none.iter().all(|&p| p == 7));
        }
    }
}
