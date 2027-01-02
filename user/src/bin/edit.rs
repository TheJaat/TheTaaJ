//! edit [FILE] - a text editor in a window.
//! edit +LINE[:COLUMN] FILE, edit FILE:LINE[:COLUMN] - opened at that
//! place (edit-3; clamped to the text), as vi and compilers write it.
//!
//! It reads FILE (or starts it empty, if there is none), shows it in a
//! window of 76 x 23 characters with a menu bar over them and a status
//! line under them, and takes keys while the window has the focus:
//!
//!   characters, Enter, Tab      typed in at the cursor
//!                               (Enter keeps the indentation; Tab over
//!                               lines selected, Shift+Tab: a stop in,
//!                               out - edit-4)
//!   Backspace, Delete           remove before / under the cursor
//!   arrows, Home, End           move
//!   Page Up, Page Down          move a page, the view with the cursor
//!   Shift with a move           selects (J49); Ctrl+A selects all
//!   Ctrl+Shift+C, X, V          copy, cut, paste
//!   Ctrl+Z, Ctrl+Y              undo, redo
//!   Ctrl+F, then Ctrl+N         find, find the next (asked in a dialog)
//!   Ctrl+L                      go to a line (asked in a dialog)
//!   Ctrl+R                      replace (edit-1): what, with what, then
//!                               each match - Replace, Stop, or All
//!                               (find and replace: lower case matches
//!                               any case, a capital exactly - edit-2)
//!   F10, or a click on a title  the menu bar: File, Edit, Search (K118)
//!   Ctrl+W                      wrap long lines, or cut them
//!   Escape                      drop the question, or the selection
//!   Ctrl+S                      save
//!   Ctrl+O                      open another file, in the file chooser
//!                               (twice, with unsaved changes)
//!   File, Save as...            save under a name picked in the chooser
//!   Ctrl+Q                      quit (twice, with unsaved changes)
//!   a click in the text         puts the cursor there; a drag selects
//!   the close box               as Ctrl+Q
//!
//! The editing is `gui::text`'s; this program reads and writes the
//! file, draws, and passes the window's events on. It is given two
//! services by the shell: "files", the channel that can change them,
//! and "windows".
//!
//! With no FILE (K279's rest, chooser-edit-1) it never uses "files": it
//! starts empty, and every file it opens or saves is one the user picked
//! in the file chooser (taaj::window's `choose`), which hands it that one
//! file and nothing else - a bug in the editor, or a file made to break
//! it, then reaches no other file. A file opened or saved through the
//! chooser is saved through it again, each time (the chooser gives a
//! file, never a path to write to later). `edit FILE` works as it always
//! has, through "files", FILE saved beside itself and renamed over it
//! (`fileserver::save`: a link followed, the mode and attributes kept).
//!
//! What it says for the record goes to the kernel's log (its standard
//! output is the terminal window, which a test does not read): the file
//! opened, every save, the view moving, quitting.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use fileserver::save;
use gui::chooser::Status;
use gui::protocol::{Event, TITLE_MAX};
use gui::glyphs::Glyphs;
use gui::text::{Damage, Editor, Keys, Outcome, Prompt, Replace, FILE_MAX};
use gui::widgets::{text_laid_out, text_line, BarOutcome, Dialog, MenuBar};
use gui::toolkit::{Looks, Theme};
use taaj::files::{File, FileError, Files, Kind};
use taaj::window::{Window, MESSAGE};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const COLUMNS: usize = 76;
/// 23 rows: the 24th's room is the menu bar's, so the window keeps its
/// size (the tests' clicks and the cascade of windows count on it).
const ROWS: usize = 23;
/// A character's cell: the font's 5x8 drawn twice the size, with a
/// column of space after it and four rows between lines.
const CELL_WIDTH: u32 = 12;
const CELL_HEIGHT: u32 = 20;
/// Space round the text.
const PAD: u32 = 6;
/// The menu bar along the top (K118): a row's height.
const BAR: u32 = CELL_HEIGHT;
const WIDTH: u32 = COLUMNS as u32 * CELL_WIDTH + 2 * PAD;
/// The bar, the text's rows and the status line.
const HEIGHT: u32 = BAR + (ROWS as u32 + 1) * CELL_HEIGHT + 2 * PAD;
/// The F10 key's code: it opens the menu bar.
const F10: u16 = 68;
/// The longest answer a dialog takes.
const ANSWER_MAX: usize = 200;

/// The menus: each entry's key beside it, and what it does.
const MENUS: &[(&str, &[&str])] = &[
    ("File", &["Open...     ctrl+o", "Save        ctrl+s", "Save as...", "Quit        ctrl+q"]),
    ("Edit", &["Undo        ctrl+z", "Redo        ctrl+y", "Cut   ctrl+shift+x", "Copy  ctrl+shift+c", "Select all  ctrl+a", "Wrap lines  ctrl+w"]),
    ("Search", &["Find        ctrl+f", "Find next   ctrl+n", "Go to line  ctrl+l", "Replace     ctrl+r"]),
];

/// What a menu's entry does: the key's byte it stands for - or the copy
/// and cut, which are the window server's keys (Ctrl+Shift+C, X).
enum Command {
    Byte(u8),
    Copy { cut: bool },
    /// Save as (K279's rest): always through the file chooser.
    SaveAs,
}

/// Ctrl+O's byte: open, through the file chooser. Not `gui::text`'s: the
/// editing knows nothing of files.
const OPEN: u8 = b'o' - b'a' + 1;

fn command(menu: usize, entry: usize) -> Option<Command> {
    let control = |c: u8| Some(Command::Byte(c - b'a' + 1));
    match (menu, entry) {
        (0, 0) => Some(Command::Byte(OPEN)),
        (0, 1) => control(b's'),
        (0, 2) => Some(Command::SaveAs),
        (0, 3) => control(b'q'),
        (1, 0) => control(b'z'),
        (1, 1) => control(b'y'),
        (1, 2) => Some(Command::Copy { cut: true }),
        (1, 3) => Some(Command::Copy { cut: false }),
        (1, 4) => control(b'a'),
        (1, 5) => control(b'w'),
        (2, 0) => control(b'f'),
        (2, 1) => control(b'n'),
        (2, 2) => control(b'l'),
        (2, 3) => control(b'r'),
        _ => None,
    }
}
const LEFT: u8 = 1;
/// The Escape key's code (the PC's set 1, as every keyboard's is sent).
const ESCAPE: u16 = 1;

/// A line for the log.
macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[edit] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

struct Edit {
    /// What `theme` was made from (K127, K231).
    looks: Looks,
    /// The accent colour as last told (look-1): the selection and the
    /// caret in it.
    accent: u32,
    window: Window,
    theme: Theme,
    /// The TrueType fonts, for characters beyond ASCII (K43), with the
    /// disk's (K117: `taaj::fonts`), read the first time a character
    /// needs one.
    glyphs: Option<Glyphs>,
    editor: Editor,
    /// The file service and the file's whole path: `edit FILE`'s. None
    /// with no FILE, or once a file came from the chooser - from then on
    /// it is saved through the chooser (K279's rest).
    files: Option<Files>,
    path: Option<String>,
    /// The file's name: as given, or as picked in the chooser (a plain
    /// name), or "untitled.txt" for a new text not saved yet.
    name: String,
    /// The chooser's window is open for us: to save (true) or to open.
    asked: Option<bool>,
    /// Ctrl+O pressed once with unsaved changes: a second drops them.
    open_warned: bool,
    focused: bool,
    /// The screen reader is on (K127): each key's effect is said.
    reader: bool,
    buttons: u8,
    /// The menu bar (K118), and the question asked in a dialog (K121):
    /// while either is open, the keys are theirs.
    bar: MenuBar,
    dialog: Option<Dialog>,
    /// The keys' bytes as keys, for the bar and the dialog.
    keys: Keys,
    shift: bool,
    /// Everything to draw again: a menu or a dialog closed over the text.
    whole: bool,
    /// What each row of the view shows as drawn (gui-fast-1, `print`):
    /// 0 for not known. When the editor says every row changed - the
    /// view moved - the rows' pixels are moved as far as the text did
    /// and only the rows that differ drawn, as the terminal's scroll
    /// does (term-scroll-1).
    shown: [u64; ROWS],
    /// The status line as last drawn (gui-fast-1): drawn again only when
    /// it changes, so that an event that changed nothing - a key's code,
    /// told before its bytes, or its release - sends no damage. None:
    /// to be drawn.
    status: Option<String>,
}

impl Edit {
    /// The rectangle of row `row` of the text in the window (ROWS is
    /// the status line).
    fn row_rect(row: usize) -> Rect {
        Rect::new(PAD as i32, (BAR + PAD + row as u32 * CELL_HEIGHT) as i32, COLUMNS as u32 * CELL_WIDTH, CELL_HEIGHT)
    }

    /// Draws row `row` of the view, and the cursor if it is on it.
    fn draw_row(&mut self, row: usize) -> Rect {
        let rect = Self::row_rect(row);
        let theme = self.theme;
        // The row's characters, laid out by the toolkit (K121, K117):
        // ASCII in the bitmap font, the rest from DejaVu (K43) or the
        // disk's fonts, clusters shaped across their cells, right to left
        // where the text is; control characters as '?'.
        let visible: Vec<char> = self.editor.visible(row).to_vec();
        let line = gui::glyphs::line(&visible);
        let (_, cursor_row) = self.editor.screen_cursor();
        // The selection, as characters of the row; past them, the line's
        // end (its cell after the text).
        let selected = self.editor.selected(row);
        let in_selection = |n: usize| selected.is_some_and(|(first, last)| (first..last).contains(&n));
        let format = self.window.format();
        // Drawn through the row's own part of the window, so that a glyph
        // taller than the row is cut at its edge, not left on the next
        // row (bug 9 of K117's entry). Coordinates from here are the row's.
        let mut whole = self.window.surface();
        let (mut surface, _) = whole.region(rect);
        let rect = Rect::new(0, 0, rect.width, rect.height);
        let y = rect.y + 2;
        let x_of = |cell: usize| rect.x + (cell as u32 * CELL_WIDTH) as i32;
        surface.fill(rect, theme.panel);
        // The selection (J49): amber, as the title of the window with
        // the keys, its characters drawn out of it.
        for item in &line.items {
            if in_selection(item.start) {
                surface.fill(Rect::new(x_of(item.cell), rect.y, item.cells as u32 * CELL_WIDTH, CELL_HEIGHT), theme.title_focused);
            }
        }
        if in_selection(visible.len()) && line.cells < COLUMNS {
            surface.fill(Rect::new(x_of(line.cells), rect.y, CELL_WIDTH, CELL_HEIGHT), theme.title_focused);
        }
        // The cursor, where the character after it is shown; past the
        // row's text, in the cell after it.
        let cursor = match self.editor.shown_at(row) {
            Some((on, start, end)) if cursor_row == row && self.editor.cursor().0 == on => {
                let n = self.editor.cursor().1.clamp(start, end) - start;
                let item = line.item_of(n).copied();
                Some((line.cell_of(n), item.map_or(1, |i| i.cells), item.map(|i| i.start)))
            }
            _ => None,
        };
        let block = cursor.filter(|_| self.focused);
        if let Some((cell, cells, _)) = block {
            // A block, with the cluster under it drawn out of it.
            surface.fill(Rect::new(x_of(cell), rect.y, cells as u32 * CELL_WIDTH - 2, CELL_HEIGHT), theme.text);
        }
        let under_cursor = block.and_then(|(_, _, start)| start);
        let colour = |item: &gui::glyphs::Item| {
            if Some(item.start) == under_cursor {
                theme.panel
            } else if in_selection(item.start) {
                theme.title_text
            } else {
                theme.text
            }
        };
        text_laid_out(&mut surface, rect.x, y, &line, COLUMNS, &colour, &mut self.glyphs, &format);
        if let Some((cell, cells, _)) = cursor.filter(|_| !self.focused) {
            // Without the keys, only a line under where it is.
            surface.fill(Rect::new(x_of(cell), rect.y + CELL_HEIGHT as i32 - 3, cells as u32 * CELL_WIDTH - 2, 2), theme.text);
        }
        Self::row_rect(row)
    }

    /// What row `row` shows, as a number that changes when anything
    /// `draw_row` draws it from does (FNV-1a): its characters, the
    /// selection in it, the cursor in it and, on the cursor's row,
    /// whether the window has the keys. Never 0. (The theme, the glyphs' way and what lies over the
    /// text change only with `whole`, which draws every row.)
    fn print(&self, row: usize) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut add = |v: u64| {
            hash ^= v;
            hash = hash.wrapping_mul(0x100_0000_01b3);
        };
        let visible = self.editor.visible(row);
        for &c in visible {
            add(c as u64);
        }
        add(0x1_0000_0000 | visible.len() as u64);
        match self.editor.selected(row) {
            Some((first, last)) => {
                add(first as u64);
                add(last as u64 | 0x2_0000_0000);
            }
            None => add(u64::MAX),
        }
        let (_, cursor_row) = self.editor.screen_cursor();
        match self.editor.shown_at(row) {
            Some((on, start, end)) if cursor_row == row && self.editor.cursor().0 == on => {
                add((self.editor.cursor().1.clamp(start, end) - start) as u64 | 0x3_0000_0000);
                // Only the cursor's row shows whether the window has the keys.
                add(u64::from(self.focused) | 0x4_0000_0000);
            }
            _ => add(u64::MAX - 1),
        }
        hash | 1
    }

    /// The text's rows moved by `by` (up if positive) where that leaves
    /// more of them showing what they must than not moving would: their
    /// pixels and `shown` moved. Returns whether they were.
    fn scroll_rows(&mut self, prints: &[u64; ROWS]) -> bool {
        let matching = |by: isize| (0..ROWS).filter(|&row| row as isize + by >= 0 && ((row as isize + by) as usize) < ROWS && prints[row] == self.shown[(row as isize + by) as usize]).count();
        let stay = matching(0);
        let best = (1..ROWS as isize).flat_map(|by| [by, -by]).map(|by| (matching(by), by)).max_by_key(|&(count, by)| (count, -by.abs()));
        let Some((_, by)) = best.filter(|&(count, _)| count > stay) else { return false };
        let area = Self::row_rect(0).union(&Self::row_rect(ROWS - 1));
        let pixels = by.unsigned_abs() as u32 * CELL_HEIGHT;
        let mut surface = self.window.surface();
        let mut shown = [0u64; ROWS];
        if by > 0 {
            surface.move_up(area, pixels);
            shown[..ROWS - by as usize].copy_from_slice(&self.shown[by as usize..]);
        } else {
            surface.move_down(area, pixels);
            shown[(-by) as usize..].copy_from_slice(&self.shown[..ROWS - (-by) as usize]);
        }
        self.shown = shown;
        true
    }

    /// The cell `column` of view row `row`, as the editor counts it - in
    /// the order the text is read: where a click there goes. The same
    /// cell but for right-to-left text, which is shown the other way.
    fn logical_cell(&self, column: usize, row: usize) -> usize {
        let visible = self.editor.visible(row);
        if visible.iter().all(|&c| (c as u32) < 0x0300) {
            return column;
        }
        let line = gui::glyphs::line(visible);
        if column >= line.cells {
            return column;
        }
        let n = line.at_cell(column);
        line.items.iter().filter(|item| item.start < n).map(|item| item.cells).sum()
    }

    /// The status line: the file, where the cursor is, whether there
    /// are unsaved changes, and the last message.
    fn draw_status(&mut self) -> Rect {
        let rect = Self::row_rect(ROWS);
        let (row, column) = self.editor.cursor();
        let mut status = String::new();
        let _ = write!(status, " {}  line {}/{}, column {}", self.name, row + 1, self.editor.line_count(), column + 1);
        if self.editor.modified() {
            let _ = write!(status, "  [modified]");
        }
        if self.editor.wrapping() {
            let _ = write!(status, "  [wrap]");
        }
        if !self.editor.message().is_empty() {
            let _ = write!(status, "  {}", self.editor.message());
        }
        if self.status.as_deref() == Some(status.as_str()) {
            return Rect::default();
        }
        let theme = self.theme;
        let format = self.window.format();
        let mut surface = self.window.surface();
        surface.fill(rect, theme.button);
        text_line(&mut surface, rect.x, rect.y + 2, &status, COLUMNS, theme.button_text, &mut self.glyphs, &format);
        self.status = Some(status);
        rect
    }

    /// Draws what changed, and tells the server where. With a menu or
    /// a dialog open - or one just closed - all of it: they lie over
    /// the text.
    fn redraw(&mut self) {
        let over = self.bar.open_menu().is_some() || self.dialog.is_some();
        let whole = core::mem::take(&mut self.whole) || over;
        if whole {
            self.status = None;
        }
        let mut damage = self.draw_status();
        let taken = self.editor.take_damage();
        let rows = match taken {
            _ if whole => 0..ROWS,
            Damage::None => 0..0,
            Damage::Rows { first, last } => first..last + 1,
            Damage::All => 0..ROWS,
        };
        if taken == Damage::All && !whole {
            // The view moved (gui-fast-1): the rows' pixels moved with
            // the text, then only the rows that differ drawn.
            let prints: [u64; ROWS] = core::array::from_fn(|row| self.print(row));
            if self.scroll_rows(&prints) {
                damage = damage.union(&Self::row_rect(0).union(&Self::row_rect(ROWS - 1)));
            }
            for row in 0..ROWS {
                if prints[row] != self.shown[row] {
                    damage = damage.union(&self.draw_row(row));
                    self.shown[row] = prints[row];
                }
            }
        } else {
            for row in rows {
                damage = damage.union(&self.draw_row(row));
                if row < ROWS {
                    self.shown[row] = self.print(row);
                }
            }
        }
        if whole {
            let theme = self.theme;
            let format = self.window.format();
            let mut surface = self.window.surface();
            // The edges round the text, which no row covers: all four. A
            // menu or a dialog that lay over them is gone from them too
            // (bug 10 of K117's entry: the File menu's chosen entry was
            // left in the left edge after Esc).
            surface.fill(Rect::new(0, BAR as i32, WIDTH, PAD), theme.panel);
            surface.fill(Rect::new(0, BAR as i32, PAD, HEIGHT - BAR), theme.panel);
            surface.fill(Rect::new((WIDTH - PAD) as i32, BAR as i32, PAD, HEIGHT - BAR), theme.panel);
            surface.fill(Rect::new(0, (HEIGHT - PAD) as i32, WIDTH, PAD), theme.panel);
            self.bar.draw(&mut surface, &theme, &mut self.glyphs, &format);
            if let Some(dialog) = &self.dialog {
                dialog.draw(&mut surface, &theme, &mut self.glyphs, &format);
            }
            damage = Rect::new(0, 0, WIDTH, HEIGHT);
        }
        // Nothing changed (gui-fast-1): no damage sent.
        if !damage.is_empty() {
            self.window.damage(damage);
        }
    }

    /// The editor asks a question (Ctrl+F, Ctrl+L): in a dialog with a
    /// field (K121), not in the status line.
    fn ask_if_asked(&mut self) {
        let Some(prompt) = self.editor.asking() else { return };
        if self.dialog.is_some() {
            return;
        }
        let area = Rect::new(0, BAR as i32, WIDTH, HEIGHT - BAR);
        let (message, kind) = match prompt {
            Prompt::Find => ("Find:", "find"),
            Prompt::GoTo => ("Go to line:", "go to a line"),
            Prompt::Replace => ("Replace:", "replace"),
            Prompt::ReplaceWith => ("With:", "replace with"),
            Prompt::Confirm => {
                // The match is selected in the text: buttons, no field.
                self.dialog = Some(Dialog::new(area, 480, "Replace this one?", &["Replace", "Stop", "All"]));
                log!("asked in a dialog: replace this one");
                return;
            }
        };
        self.dialog = Some(Dialog::asking(area, 480, message, "", ANSWER_MAX, &["OK", "Cancel"]));
        log!("asked in a dialog: {kind}");
    }

    /// The dialog's answer: button 0 (OK, or Enter in its field) gives
    /// the editor the text; the other drops the question.
    fn answered(&mut self, button: usize) {
        let Some(dialog) = self.dialog.take() else { return };
        if self.editor.asking() == Some(Prompt::Confirm) {
            // Replace, Stop, All. Escape answers button 1, so Stop is
            // second: Escape must never replace everything.
            let choice = match button {
                0 => Replace::This,
                2 => Replace::All,
                _ => Replace::Stop,
            };
            log!("replace: {choice:?}");
            self.editor.confirm(choice);
            if choice == Replace::All {
                log!("{}", self.editor.message());
            }
            self.whole = true;
            // The next match, if there is one.
            self.ask_if_asked();
            return;
        }
        match (button, dialog.answer()) {
            (0, Some(text)) => {
                log!("the dialog answered: {text}");
                self.editor.answer(&text);
            }
            _ => {
                log!("the dialog was cancelled");
                self.editor.cancel();
            }
        }
        self.whole = true;
        // An answer may bring the next question (replace: what, with
        // what, this one?): asked now. Left to the next key, as it was,
        // that key was lost - "LINE" typed, "INE" taken (edit64-test,
        // night-b8).
        self.ask_if_asked();
    }

    /// A key's byte: to the menu bar or the dialog when one is open,
    /// else to the editor. Some(code) when the program ends.
    fn byte(&mut self, byte: u8) -> Option<i64> {
        if self.bar.open_menu().is_none() && self.dialog.is_none() {
            // Started afresh for the bar or dialog's keys: Escape's byte,
            // alone, would leave it in the middle of a sequence.
            self.keys = Keys::new();
            return self.feed(byte);
        }
        let key = self.keys.feed(byte)?;
        if let Some(dialog) = self.dialog.as_mut() {
            if let Some(button) = dialog.key(key, self.shift) {
                self.answered(button);
            }
            return None;
        }
        match self.bar.key(key) {
            BarOutcome::Chosen { menu, entry } => return self.chosen(menu, entry),
            BarOutcome::Redraw if self.bar.open_menu().is_none() => self.whole = true,
            _ => {}
        }
        None
    }

    /// A byte for the editor, and what it says to do.
    fn feed(&mut self, byte: u8) -> Option<i64> {
        if byte == OPEN {
            self.open();
            return None;
        }
        // Any other key: a later Ctrl+O warns again.
        self.open_warned = false;
        match self.editor.feed(byte) {
            Outcome::Nothing => {}
            Outcome::Save => self.save(),
            Outcome::Warned => log!("unsaved changes: ctrl+q again to drop them"),
            Outcome::Quit => {
                log!("quit");
                return Some(0);
            }
        }
        self.ask_if_asked();
        None
    }

    /// A menu's entry, chosen: as its key.
    fn chosen(&mut self, menu: usize, entry: usize) -> Option<i64> {
        self.whole = true;
        log!("menu: {} {}", MENUS[menu].0, MENUS[menu].1[entry].split("  ").next().unwrap_or(""));
        match command(menu, entry)? {
            Command::Byte(byte) => self.feed(byte),
            Command::Copy { cut } => {
                self.copy(cut);
                None
            }
            Command::SaveAs => {
                self.ask(true);
                None
            }
        }
    }

    /// Ctrl+S: to FILE, for `edit FILE`; else through the chooser.
    fn save(&mut self) {
        let (Some(files), Some(path)) = (&self.files, &self.path) else { return self.ask(true) };
        let text = self.editor.text();
        // Beside it first, then renamed over it in one step: a crash at
        // any point leaves the old text or the new one under FILE, never
        // neither nor half (the rename commits the held writes with it,
        // and TaajFS's rename replaces a file in one commit). Before chooser-edit-1, the file was written over in
        // place. And beside the file FILE *is* - a symbolic link
        // followed, so the link stays - with the old file's mode and
        // attributes put on the new one before the rename: the same three
        // calls as paint's save (fileserver::save, chooser-1's bug 7),
        // one copy of the logic. A failed step removes the .saving file.
        let mut beside = files;
        let done = save::place(&mut beside, &self.name).and_then(|place| match files.write(&place.saving, text.as_bytes()) {
            Ok(size) => save::put_in_place(&mut beside, &place).map(|()| size),
            Err(error) => {
                save::give_up(&mut beside, &place);
                Err(error)
            }
        });
        match done {
            Ok(size) => {
                self.editor.saved();
                self.editor.set_message(&format!("saved, {size} bytes"));
                log!("saved {}: {} bytes, {} lines", path, size, self.editor.line_count());
            }
            Err(error) => {
                self.editor.set_message(&format!("not saved: {}", error.describe()));
                log!("{} not saved: {}", path, error.describe());
            }
        }
    }

    /// Ctrl+O: another file, picked in the chooser - with unsaved
    /// changes, only when pressed a second time (as Ctrl+Q).
    fn open(&mut self) {
        if self.editor.modified() && !self.open_warned {
            self.open_warned = true;
            self.editor.set_message("unsaved changes: ctrl+o again to drop them");
            log!("unsaved changes: ctrl+o again to drop them");
            return;
        }
        self.open_warned = false;
        self.ask(false);
    }

    /// Asks the file chooser (K279) for a file to open, or where to save
    /// - one request at a time: its window is open meanwhile.
    fn ask(&mut self, save: bool) {
        if self.asked.is_some() {
            self.editor.set_message("the file chooser is open");
            return;
        }
        let asked = if save { self.window.choose(true, "Save the text", plain(&self.name)) } else { self.window.choose(false, "Open a text", "") };
        if asked {
            self.asked = Some(save);
            log!("asked for a file to {}", if save { "save" } else { "open" });
        } else {
            self.editor.set_message("the file chooser cannot be asked");
            log!("the file chooser cannot be asked");
        }
    }

    /// The chooser's answer (`Event::Chosen`): the file picked, open to
    /// write for a save, to read for an open - only that one file.
    fn file_chosen(&mut self, status: Status, name: &str) {
        let file = self.window.chosen().and_then(|handle| File::from_handle(handle).ok());
        let Some(save) = self.asked.take() else {
            // Nothing asked: a save's file given up all the same.
            if file.is_some() {
                self.window.done(false);
            }
            return;
        };
        let file = match (status, file) {
            (Status::Picked, Some(file)) => file,
            (status, file) => {
                // Picked, but no file came with it: a save given up.
                if save && file.is_some() {
                    self.window.done(false);
                }
                let said = match status {
                    Status::Cancelled => "cancelled",
                    Status::Refused => "refused",
                    _ => "failed",
                };
                self.editor.set_message(&format!("the file chooser: {said}"));
                log!("the chooser: {said}");
                return;
            }
        };
        if save {
            let text = self.editor.text();
            let written = file.write_at(0, text.as_bytes());
            drop(file);
            // Only now does the chooser put it in place, or remove it.
            self.window.done(written.is_ok());
            match written {
                Ok(_) => {
                    self.editor.saved();
                    self.editor.set_message(&format!("saved, {} bytes", text.len()));
                    log!("saved {name} through the chooser: {} bytes, {} lines", text.len(), self.editor.line_count());
                    self.chosen_name(name);
                }
                Err(error) => {
                    self.editor.set_message(&format!("not saved: {}", error.describe()));
                    log!("{name} not saved: {}", error.describe());
                }
            }
            return;
        }
        let read = read_file(&file);
        drop(file);
        let mut editor = Editor::new(ROWS, COLUMNS);
        match read.and_then(|bytes| editor.load(&bytes).map(|()| bytes.len()).map_err(|_| "it is not text (not UTF-8)")) {
            Ok(size) => {
                log!("opened {name} through the chooser: {} lines, {size} bytes", editor.line_count());
                self.editor = editor;
                self.chosen_name(name);
                self.whole = true;
            }
            Err(why) => {
                self.editor.set_message(&format!("not opened: {why}"));
                log!("{name} not opened: {why}");
            }
        }
    }

    /// The text is now the file picked as `name`: saved through the
    /// chooser from now on, and the title says so.
    fn chosen_name(&mut self, name: &str) {
        self.name = String::from(name);
        self.files = None;
        self.path = None;
        self.window.set_title(title(name).as_bytes());
    }

    /// A pointer event: a press of the left button in the text puts
    /// the cursor there; moved with the button held, it selects (J49).
    fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Option<i64> {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        let held = buttons & LEFT != 0 && self.buttons & LEFT != 0;
        self.buttons = buttons;
        // The dialog's, while it is open; the bar's, on it or with a
        // menu open.
        if let Some(dialog) = self.dialog.as_mut() {
            if let Some(button) = dialog.pointer(x, y, buttons) {
                self.answered(button);
            }
            return None;
        }
        if self.bar.open_menu().is_some() || (pressed && y < BAR as i32) {
            match self.bar.pointer(x, y, buttons) {
                BarOutcome::Chosen { menu, entry } => return self.chosen(menu, entry),
                BarOutcome::Redraw => self.whole = true,
                BarOutcome::Nothing => {}
            }
            return None;
        }
        let text = Rect::new(PAD as i32, (BAR + PAD) as i32, COLUMNS as u32 * CELL_WIDTH, ROWS as u32 * CELL_HEIGHT);
        // The cell under the pointer; a drag past the text's edges is
        // taken to its nearest cell.
        let column = ((x - text.x).max(0) as u32 / CELL_WIDTH).min(COLUMNS as u32 - 1) as usize;
        let row = ((y - text.y).max(0) as u32 / CELL_HEIGHT).min(ROWS as u32 - 1) as usize;
        let column = self.logical_cell(column, row);
        if pressed && text.contains(x, y) {
            self.editor.click(column, row);
        } else if held {
            self.editor.drag(column, row);
        }
        None
    }

    /// Copy or cut (Ctrl+Shift+C, X): the selection, to the clipboard.
    fn copy(&mut self, cut: bool) {
        let text = if cut { self.editor.cut() } else { self.editor.selected_text() };
        match text {
            Some(text) => match self.window.copy(text.as_bytes()) {
                Ok(()) => log!("{} {} bytes", if cut { "cut" } else { "copied" }, text.len()),
                Err(error) => log!("could not copy: {error:?}"),
            },
            None => log!("{}: nothing is selected", if cut { "cut" } else { "copy" }),
        }
    }
}

/// The name suggested to the chooser: the last part of `name`, which is
/// a path for `edit FILE` (the chooser takes plain names only).
fn plain(name: &str) -> &str {
    name.rsplit('/').next().filter(|part| !part.is_empty()).unwrap_or("untitled.txt")
}

/// The window's title: "edit NAME", as much of it as fits - cut at a
/// character's start, so what is left is still text.
fn title(name: &str) -> String {
    let mut title = String::from("edit ");
    for c in name.chars() {
        if title.len() + c.len_utf8() > TITLE_MAX {
            break;
        }
        title.push(c);
    }
    title
}

/// A file the chooser handed over, read whole - at most FILE_MAX.
fn read_file(file: &File) -> Result<Vec<u8>, &'static str> {
    let size = file.size().map_err(FileError::describe)?;
    if size > FILE_MAX as u64 {
        return Err("it is too big for the editor");
    }
    let mut bytes = alloc::vec![0u8; size as usize];
    let mut at = 0;
    while at < bytes.len() {
        match file.read_at(at as u64, &mut bytes[at..]) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(error) => return Err(error.describe()),
        }
    }
    bytes.truncate(at);
    Ok(bytes)
}

/// The file, read whole; None, with the reason said, if it cannot be
/// edited. A file that is not there is a new one: empty.
fn read(files: &Files, name: &str) -> Result<Option<Vec<u8>>, &'static str> {
    match files.stat(name) {
        Ok((Kind::Directory, _)) => Err("it is a directory"),
        Ok((_, size)) if size > FILE_MAX as u64 => Err("it is too big for the editor"),
        Ok(_) => {
            let mut bytes = Vec::new();
            files.read(name, |piece| bytes.extend_from_slice(piece)).map_err(FileError::describe)?;
            Ok(Some(bytes))
        }
        Err(FileError::Refused(taaj::files::Status::NotFound)) => Ok(None),
        Err(error) => Err(error.describe()),
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut editor = Editor::new(ROWS, COLUMNS);
    // `edit` (K279's rest), `edit FILE`, `edit +LINE[:COLUMN] FILE`
    // (edit-3, as vi), or `edit FILE:LINE[:COLUMN]`, as compilers and
    // grep write a place. night-b8's merge: edit-3's place and
    // chooser-edit-1's no-FILE in one match (terminal-shell.md's F).
    let (name, files, path) = match arguments.as_slice() {
        // No file (K279's rest): an empty text, and no file service at
        // all - files only through the chooser.
        [] => {
            editor.set_message("a new text: ctrl+s saves it, ctrl+o opens one, in the file chooser");
            log!("a new text, no file: files through the chooser only");
            (String::from("untitled.txt"), None, None)
        }
        [name] | [_, name] => {
            let mut place = None;
            if let [given, _] = arguments.as_slice() {
                match gui::text::place_argument(given) {
                    Some(given) => place = Some(given),
                    None => {
                        eprintln!("edit: {given}: not +LINE or +LINE:COLUMN");
                        return 1;
                    }
                }
            }
            let Some(files) = taaj::file_service() else {
                eprintln!("edit: there is no file service for it");
                return 1;
            };
            // FILE:LINE - unless a file has that whole name, or the name
            // before the place is not a file either (then it is a new
            // file so named).
            let is_file = |name: &str| matches!(files.stat(name), Ok((kind, _)) if kind != Kind::Directory);
            let mut name = name.as_str();
            if place.is_none() && !is_file(name) {
                if let Some((base, line, column)) = gui::text::split_place(name) {
                    if is_file(base) {
                        (name, place) = (base, Some((line, column)));
                    }
                }
            }
            let path = files.resolve(name);
            if let Err(code) = open_given(&files, name, &path, place, &mut editor) {
                return code;
            }
            (String::from(name), Some(files), Some(path))
        }
        _ => {
            eprintln!("usage: edit [[+LINE[:COLUMN]] FILE]");
            return 1;
        }
    };
    let window = match Window::open(title(&name).as_bytes(), WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("edit: no window: {}", error.describe());
            return 1;
        }
    };
    let theme = Theme::new(window.format());
    let bounds = Rect::new(0, 0, WIDTH, HEIGHT);
    let bar = MenuBar::new(Rect::new(0, 0, WIDTH, BAR), bounds, MENUS);
    // The disk's fonts (K117) need the file service: with none, the
    // built-in ones, and the scripts only the disk has drawn as boxes.
    let glyphs = match &files {
        Some(files) => taaj::fonts::toolkit_glyphs(files, "edit"),
        None => Glyphs::new(gui::toolkit::TEXT_SCALE as usize),
    };
    let mut edit = Edit {
        looks: Looks::default(),
        accent: gui::accent::DEFAULT,
        window,
        theme,
        glyphs,
        editor,
        files,
        path,
        name,
        asked: None,
        open_warned: false,
        focused: true,
        reader: false,
        buttons: 0,
        bar,
        dialog: None,
        keys: Keys::new(),
        shift: false,
        whole: true,
        shown: [0; ROWS],
        status: None,
    };
    run(&mut edit, bounds, theme)
}

/// `edit FILE`'s file, read into `editor` - or a new one; the exit code
/// if it cannot be edited. At `place` if one was given (edit-3); a new
/// file is not moved.
fn open_given(files: &Files, name: &str, path: &str, place: Option<(usize, Option<usize>)>, editor: &mut Editor) -> Result<(), i64> {
    match read(files, name) {
        Ok(Some(bytes)) => {
            if editor.load(&bytes).is_err() {
                eprintln!("edit: {name}: it is not text (not UTF-8)");
                return Err(1);
            }
            log!("opened {}: {} lines, {} bytes", path, editor.line_count(), bytes.len());
            if let Some((line, column)) = place {
                let (line, column) = editor.go_to_place(line, column);
                editor.take_action();
                log!("opened at line {line}, column {column}");
            }
        }
        Ok(None) => {
            editor.set_message("a new file");
            log!("new file {}", path);
        }
        Err(why) => {
            eprintln!("edit: {name}: {why}");
            return Err(1);
        }
    }
    Ok(())
}

/// The window's life: its events until it quits.
fn run(edit: &mut Edit, bounds: Rect, theme: Theme) -> i64 {
    edit.window.surface().fill(bounds, theme.panel);
    edit.redraw();
    log!("window {} open, {}x{}: {} x {} characters", edit.window.id(), WIDTH, HEIGHT, COLUMNS, ROWS);

    let mut top = edit.editor.top();
    let mut selected = None;
    // What lies over the text, as last drawn: the open menu and its
    // selected entry, and whether a dialog is up - said when it changes,
    // after it is drawn, so a test's picture is taken of it, not before.
    let mut over: (Option<usize>, Option<usize>, bool) = (None, None, false);
    // Dialogs drawn so far: each one's line says which it is.
    let mut dialogs = 0;
    let mut buffer = [0u8; MESSAGE];
    loop {
        let event = match edit.window.event(&mut buffer) {
            Ok(event) => event,
            Err(_) => {
                log!("the window server is gone");
                return 2;
            }
        };
        // Where the cursor was, for what the screen reader says after.
        let before = edit.editor.spot();
        match event {
            Event::Key(bytes) => {
                let bytes: Vec<u8> = bytes.to_vec();
                for byte in bytes {
                    if let Some(code) = edit.byte(byte) {
                        return code;
                    }
                }
            }
            Event::Pointer { x, y, buttons } => {
                if let Some(code) = edit.pointer(x, y, buttons) {
                    return code;
                }
            }
            Event::Focus(focused) => {
                edit.focused = focused;
                edit.editor.touch_cursor();
            }
            Event::Close => {
                if edit.editor.close() {
                    log!("closed by its close box");
                    return 0;
                }
                log!("the close box: unsaved changes, asked again");
            }
            // Paste (K120): the text put in at once, over the selection -
            // one change, one Ctrl+Z (J49); the control bytes but line
            // ends and tabs left out (a pasted Ctrl+Q must not quit, nor
            // Ctrl+S save).
            Event::Paste(length) => {
                // On the heap: as big as the clipboard, it would fill the
                // stack.
                let mut text = alloc::vec![0u8; length.min(gui::protocol::CLIPBOARD_MAX) as usize];
                let text = edit.window.pasted(length, &mut text);
                edit.editor.paste(&String::from_utf8_lossy(text));
                log!("pasted {} bytes", text.len());
            }
            Event::Copy => edit.copy(false),
            Event::Cut => edit.copy(true),
            // The keys themselves (K42): the modifiers, for Shift's
            // selecting (J49), and Escape - whose byte alone means
            // nothing to the editor (it starts the arrows' sequences).
            Event::KeyCode { code, down, modifiers } => {
                edit.editor.set_modifiers(modifiers);
                edit.shift = modifiers & gui::protocol::SHIFT != 0;
                if code == ESCAPE && down {
                    if edit.dialog.is_some() {
                        edit.answered(1);
                    } else if edit.bar.open_menu().is_some() {
                        edit.bar.close();
                        edit.whole = true;
                    } else {
                        edit.editor.cancel();
                    }
                } else if code == F10 && down && edit.dialog.is_none() {
                    // F10: the bar's first menu, or the bar closed.
                    if edit.bar.open_menu().is_some() {
                        edit.bar.close();
                    } else {
                        edit.bar.open(0);
                        log!("the menu bar opened");
                    }
                    edit.whole = true;
                }
            }
            // Resizing (K40): not yet - its text area is 76x24 cells,
            // laid out once (`gui::text`). Not answered: the window keeps
            // its size.
            Event::Resize { .. } => log!("resizing is not done here yet: the window keeps its size"),
            // High contrast (K127): everything drawn again in it - the
            // window's edges too, which no row covers.
            Event::Contrast(on) | Event::Light(on) => {
                let format = edit.window.format();
                if matches!(event, Event::Contrast(_)) {
                    edit.looks.contrast = on;
                } else {
                    edit.looks.light = on;
                }
                edit.theme = Theme::chosen_accented(format, edit.looks.contrast, edit.looks.light, edit.accent);
                edit.window.surface().fill(Rect::new(0, 0, WIDTH, HEIGHT), edit.theme.panel);
                edit.whole = true;
                log!("{} {}", if matches!(event, Event::Contrast(_)) { "high contrast" } else { "light theme" }, if on { "on" } else { "off" });
            }
            // The accent colour (look-1): drawn again in it, as for a
            // change of theme.
            Event::Accent(rgb) => {
                let format = edit.window.format();
                edit.accent = rgb;
                edit.theme = Theme::chosen_accented(format, edit.looks.contrast, edit.looks.light, rgb);
                edit.window.surface().fill(Rect::new(0, 0, WIDTH, HEIGHT), edit.theme.panel);
                edit.whole = true;
                log!("accent {}", core::str::from_utf8(&gui::accent::value(rgb)).unwrap_or("?"));
            }
            // Subpixel text (K231, m8-small-1): the glyphs drawn the new
            // way, the text drawn again.
            Event::Subpixel(way) => {
                if let Some(glyphs) = edit.glyphs.as_mut() {
                    glyphs.set_render(way.render(glyphs.render()));
                }
                edit.whole = true;
                log!("subpixel text {}", way.value());
            }
            Event::Reader(on) => edit.reader = on,
            // A display started again (desktop-19): everything drawn
            // again, as for a change of colours, the colours kept.
            Event::Redraw => {
                edit.window.surface().fill(Rect::new(0, 0, WIDTH, HEIGHT), edit.theme.panel);
                edit.whole = true;
                log!("asked to draw again");
            }
            // The file chooser's answer (K279's rest).
            Event::Chosen { status, name } => {
                let name = String::from(name);
                edit.file_chosen(status, &name);
            }
            Event::Opened { .. } | Event::Refused(_) | Event::Wheel { .. } | Event::Launch(_) | Event::Speak(_) | Event::SpeakAfter(_) | Event::InputMethod(_) | Event::Shown { .. } | Event::Buffered(_) | Event::Scale(_) | Event::Dropped { .. } | Event::Fullscreen(_) | Event::PopupDone(_) | Event::Placed { .. } | Event::ReduceMotion(_) => {}
        }
        // The screen reader (K127): the line moved to, the character
        // typed or moved over. Not while a dialog or a menu has the keys.
        if edit.reader && edit.dialog.is_none() && edit.bar.open_menu().is_none() {
            if let Some(said) = edit.editor.spoken(before) {
                edit.window.say(said.as_bytes());
            }
        }
        if edit.editor.top() != top {
            top = edit.editor.top();
            log!("view from line {}", top + 1);
        }
        // For the record (J49): what a key did, where the cursor is then,
        // and what is selected - a test reads them.
        if let Some(action) = edit.editor.take_action() {
            let (row, column) = edit.editor.cursor();
            log!("{action}: cursor at line {}, column {}, {} lines", row + 1, column + 1, edit.editor.line_count());
        }
        let selection = edit.editor.selection();
        if selection != selected {
            selected = selection;
            match selection {
                Some(((r0, c0), (r1, c1))) => log!("selected from line {}, column {} to line {}, column {}", r0 + 1, c0 + 1, r1 + 1, c1 + 1),
                None => log!("nothing selected"),
            }
        }
        edit.redraw();
        let now = (edit.bar.open_menu(), edit.bar.open_entry(), edit.dialog.is_some());
        if now != over {
            over = now;
            match now {
                (_, _, true) => {
                    dialogs += 1;
                    log!("drawn: dialog {dialogs}");
                }
                (Some(menu), entry, false) => {
                    let name = entry.and_then(|e| MENUS[menu].1.get(e)).map_or("", |e| e.split("  ").next().unwrap_or(""));
                    log!("drawn: the {} menu with {name} selected", MENUS[menu].0);
                }
                (None, _, false) => log!("drawn: no menu or dialog"),
            }
        }
    }
}
