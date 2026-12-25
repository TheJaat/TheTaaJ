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

use super::TEXT_MAX;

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
}

impl Default for TextView {
    fn default() -> TextView {
        TextView::new()
    }
}

impl TextView {
    pub fn new() -> TextView {
        TextView { lines: vec![Vec::new()], row: 0, column: 0, top: 0, left: 0, chars: 0, rect: Rect::default() }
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

    pub fn top(&self) -> usize {
        self.top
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
    pub fn key(&mut self, key: Key) -> (bool, bool) {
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
        self.follow();
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        if r.width < 4 || r.height < 4 {
            return;
        }
        surface.fill(r, if focused { theme.title_focused } else { theme.button_edge });
        surface.fill(inset(r, 1), theme.panel);
        // The lines are drawn cut at the box's inside.
        let inside = inset(r, 2);
        let (mut area, at) = surface.region(inside);
        let (x, y0) = (r.x + 4 - at.x, r.y + 4 - at.y);
        let columns = self.columns_shown();
        let offset = (ROW_HEIGHT - text_height()) as i32 / 2;
        for (n, line) in self.lines.iter().enumerate().skip(self.top).take(self.rows_shown()) {
            let y = y0 + ((n - self.top) as u32 * ROW_HEIGHT) as i32 + offset;
            let shown: String = line.iter().skip(self.left).take(columns).collect();
            text_line(&mut area, x, y, &shown, columns, theme.text, glyphs, format);
        }
        if focused && self.row >= self.top && self.row < self.top + self.rows_shown() && self.column >= self.left {
            let cx = x + ((self.column - self.left) as u32 * CELL_WIDTH) as i32;
            let cy = y0 + ((self.row - self.top) as u32 * ROW_HEIGHT) as i32;
            area.fill(Rect::new(cx - 1, cy, 2, ROW_HEIGHT), theme.title_focused);
        }
    }
}
