//! The toolkit (K118): what applications are built from - laid out in
//! rows and columns, a text field, a list with its scroll bar, buttons
//! and labels, a form that moves the keyboard's focus between them, and
//! a dialog (with a field, to ask for a line of text), a menu bar and a
//! tree. Every decision - where the cursor goes, which row a click
//! selects, where the scroll bar's thumb is, which widget Tab moves to -
//! is here, tested on the host; a program draws what they say on its
//! window and passes them its events.
//!
//! The keys come as `gui::text::Key`s (the same bytes the editor reads)
//! and the modifiers as the window is told them (`Event::KeyCode`); the
//! pointer in the window's coordinates.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Button, Press, Theme, GLYPH_WIDTH, TEXT_SCALE};

/// A cell of text: a character's width with the space after it, and the
/// font's height.
pub const CELL_WIDTH: u32 = (GLYPH_WIDTH + 1) * TEXT_SCALE;

// The elements added in toolkit 3.3 (widgets-1), each in a file of its
// own, all part of `gui::widgets` (and of its lock: toolkit_api.rs
// reads these files as this module).
mod combo;
pub use combo::*;
mod radio;
pub use radio::*;
mod tabs;
pub use tabs::*;
mod check;
pub use check::*;
mod textarea;
pub use textarea::*;
mod scroll;
pub use scroll::*;
mod split;
pub use split::*;
mod progress;
pub use progress::*;
mod slider;
pub use slider::*;
mod spin;
pub use spin::*;
mod toolbar;
pub use toolbar::*;
mod date;
pub use date::*;
mod colour;
pub use colour::*;

// ---- layout --------------------------------------------------------------

/// A part's size along a row or column: so many pixels, or a share of
/// what the fixed parts leave.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Fixed(u32),
    Fill(u32),
}

fn split(length: u32, sizes: &[Size], gap: u32) -> Vec<(u32, u32)> {
    let gaps = gap * (sizes.len() as u32).saturating_sub(1);
    let fixed: u32 = sizes.iter().map(|s| if let Size::Fixed(n) = s { *n } else { 0 }).sum();
    let shares: u32 = sizes.iter().map(|s| if let Size::Fill(n) = s { *n } else { 0 }).sum();
    let left = length.saturating_sub(fixed + gaps);
    let mut at = 0;
    let mut given = 0;
    let mut out = Vec::with_capacity(sizes.len());
    let last_fill = sizes.iter().rposition(|s| matches!(s, Size::Fill(_)));
    for (n, size) in sizes.iter().enumerate() {
        let part = match *size {
            Size::Fixed(pixels) => pixels,
            // The last share takes what rounding left over.
            Size::Fill(_) if Some(n) == last_fill => left - given,
            Size::Fill(share) => {
                let part = if shares == 0 { 0 } else { left * share / shares };
                given += part;
                part
            }
        };
        out.push((at, part));
        at += part + gap;
    }
    out
}

/// `area` cut into rows, top to bottom, `gap` apart.
pub fn column(area: Rect, sizes: &[Size], gap: u32) -> Vec<Rect> {
    split(area.height, sizes, gap).into_iter().map(|(at, h)| Rect::new(area.x, area.y + at as i32, area.width, h)).collect()
}

/// `area` cut into columns, left to right, `gap` apart.
pub fn row(area: Rect, sizes: &[Size], gap: u32) -> Vec<Rect> {
    split(area.width, sizes, gap).into_iter().map(|(at, w)| Rect::new(area.x + at as i32, area.y, w, area.height)).collect()
}

/// The margin round a column and the gap between its rows that let
/// `fills` rows of at least `least` pixels and `fixed` pixels more, in
/// `count` rows in all, fit `height` (ui-font-setting-1: the Settings
/// window on a short screen): the roomiest of a few steps that fits, or
/// the tightest when none does.
pub fn spacing_to_fit(height: u32, count: u32, fills: u32, fixed: u32, least: u32) -> (u32, u32) {
    const STEPS: [(u32, u32); 5] = [(16, 12), (12, 8), (8, 6), (8, 4), (4, 2)];
    let fits = |&(margin, gap): &(u32, u32)| {
        let used = (2 * margin).saturating_add(gap.saturating_mul(count.saturating_sub(1))).saturating_add(fixed).saturating_add(least.saturating_mul(fills));
        used <= height
    };
    STEPS.into_iter().find(fits).unwrap_or(STEPS[STEPS.len() - 1])
}

/// A rectangle `margin` in from each side of `area`.
pub fn inset(area: Rect, margin: u32) -> Rect {
    Rect::new(area.x + margin as i32, area.y + margin as i32, area.width.saturating_sub(2 * margin), area.height.saturating_sub(2 * margin))
}

// ---- text ----------------------------------------------------------------

/// `text` in a row of cells from (x, y): ASCII in the bitmap font,
/// anything else from the TrueType fonts if `glyphs` has them. At most
/// `cells` cells. The width drawn.
///
/// Text with more than one-cell characters in it (K117) - accents, a
/// Chinese character's two cells, an Indic syllable, Hebrew or Arabic -
/// is laid out first (`glyphs::line`): its clusters shaped across their
/// cells, in the order they are read.
#[allow(clippy::too_many_arguments)]
pub fn text_line(surface: &mut Surface, x: i32, y: i32, text: &str, cells: usize, colour: u32, glyphs: &mut Option<Glyphs>, format: &Format) -> u32 {
    if text.chars().all(|c| (c as u32) < 0x0300) {
        let mut at = x;
        for c in text.chars().take(cells) {
            if Glyphs::wanted(c) && !c.is_control() {
                if glyphs.is_none() {
                    *glyphs = Glyphs::new(TEXT_SCALE as usize);
                }
                if let Some(glyphs) = glyphs.as_mut() {
                    glyphs.draw(surface, format, c, at, y, CELL_WIDTH, text_height(), colour);
                }
            } else {
                let byte = if c.is_ascii_graphic() || c == ' ' { c as u8 } else { b'?' };
                surface.text(at, y, &[byte], TEXT_SCALE, colour);
            }
            at += CELL_WIDTH as i32;
        }
        return (at - x) as u32;
    }
    let chars: Vec<char> = text.chars().collect();
    let line = crate::glyphs::line(&chars);
    text_laid_out(surface, x, y, &line, cells, &|_| colour, glyphs, format)
}

/// A line laid out (`glyphs::line`) from (x, y), each cluster in
/// `colour(item)`: for text drawn with more than one colour, as the
/// editor draws a selection. At most `cells` cells; the width drawn.
#[allow(clippy::too_many_arguments)]
pub fn text_laid_out(surface: &mut Surface, x: i32, y: i32, line: &crate::glyphs::Line, cells: usize, colour: &impl Fn(&crate::glyphs::Item) -> u32, glyphs: &mut Option<Glyphs>, format: &Format) -> u32 {
    if glyphs.is_none() {
        *glyphs = Glyphs::new(TEXT_SCALE as usize);
    }
    let mut ascii = |surface: &mut Surface, at: i32, byte: u8, ink: u32| {
        surface.text(at, y, &[byte], TEXT_SCALE, ink);
    };
    match glyphs.as_mut() {
        Some(glyphs) => glyphs.draw_line(surface, format, line, (x, y), (CELL_WIDTH, text_height()), cells, colour, &mut ascii),
        // No TrueType fonts: the ASCII at least.
        None => {
            for item in &line.items {
                if item.cell < cells && item.end - item.start == 1 && line.chars[item.start].is_ascii() {
                    ascii(surface, x + (item.cell as u32 * CELL_WIDTH) as i32, crate::text::glyph(line.chars[item.start]), colour(item));
                }
            }
        }
    }
    (line.cells.min(cells) as u32) * CELL_WIDTH
}

// ---- a text field ----------------------------------------------------------

/// What a key did to a field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldOutcome {
    Nothing,
    /// The cursor moved, or the selection: draw it again.
    Moved,
    /// The text changed.
    Changed,
    /// Enter.
    Submitted,
}

/// One line of text to type in: a cursor, a selection (Shift with the
/// arrows), scrolled sideways to keep the cursor in sight.
#[derive(PartialEq, Eq)]
pub struct TextField {
    pub rect: Rect,
    text: Vec<char>,
    cursor: usize,
    anchor: Option<usize>,
    /// The first character shown.
    left: usize,
    /// The most characters it takes.
    pub max: usize,
    /// A password's (widgets-1): drawn as dots, never copied, cut nor
    /// said, wiped when cleared, replaced or dropped.
    password: bool,
    /// A password shown as its text (the "show" toggle; off at first).
    shown: bool,
}

/// A password field's first room, in characters: most are shorter, and it
/// grows by `make_room`.
const PASSWORD_ROOM: usize = 64;

/// The room after a Vec's characters zeroed.
fn wipe_spare_of(chars: &mut Vec<char>) {
    for c in chars.spare_capacity_mut() {
        // Safety: a valid, aligned, exclusive place for a char.
        unsafe { core::ptr::write_volatile(c.as_mut_ptr(), '\0') };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Zeroes `chars` so that the compiler cannot leave the writes out (a
/// password's characters, before their memory is given back).
fn wipe_chars(chars: &mut [char]) {
    for c in chars.iter_mut() {
        // Safety: `c` is a valid, aligned, exclusive reference.
        unsafe { core::ptr::write_volatile(c, '\0') };
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// A password field's text handed out (toolkit 3.3, `TextField::secret`):
/// zeroed when dropped. Never printed - its `Debug` says only its length.
pub struct Secret {
    text: String,
}

impl Secret {
    /// Text made inside the toolkit (libtaajui's copy of a C string, a
    /// paste) that may be a password's, zeroed when it goes. Only
    /// libtaajui (the `c` feature) makes them: without it, it is left out
    /// (no dead code in user/'s builds).
    #[cfg(feature = "c")]
    pub(crate) fn wrap(text: String) -> Secret {
        Secret { text }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Its length in characters.
    pub fn len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

impl core::fmt::Debug for Secret {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Secret(<{} characters>)", self.len())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Safety: zero bytes keep the String valid UTF-8; each write is to
        // its own initialised byte.
        for byte in unsafe { self.text.as_bytes_mut() } {
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    }
}

/// Written by hand: a password's copy gets its own room the same way,
/// so that typing into it never frees an unwiped buffer.
impl Clone for TextField {
    fn clone(&self) -> TextField {
        let mut text = Vec::with_capacity(self.text.capacity());
        text.extend_from_slice(&self.text);
        TextField { rect: self.rect, text, cursor: self.cursor, anchor: self.anchor, left: self.left, max: self.max, password: self.password, shown: self.shown }
    }
}

/// A password's characters wiped before its field's memory goes.
impl Drop for TextField {
    fn drop(&mut self) {
        if self.password {
            self.wipe_all();
        }
    }
}

/// Written by hand: a password's text is never printed, only its length.
impl core::fmt::Debug for TextField {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut out = f.debug_struct("TextField");
        out.field("rect", &self.rect);
        if self.password {
            out.field("text", &core::format_args!("<{} characters>", self.text.len()));
        } else {
            out.field("text", &self.text());
        }
        out.field("cursor", &self.cursor).field("anchor", &self.anchor).field("left", &self.left).field("max", &self.max).field("password", &self.password).finish()
    }
}

impl TextField {
    pub fn new(rect: Rect, max: usize) -> TextField {
        TextField { rect, text: Vec::new(), cursor: 0, anchor: None, left: 0, max, password: false, shown: false }
    }

    /// A password field (toolkit 3.3), or a plain one again: its
    /// characters drawn as dots (unless `set_shown`), its selection never
    /// given to a copy or a cut (`selected_text` is None), the screen
    /// reader told only how many there are, `text` empty - the program
    /// reads it by `secret` - and its characters zeroed when cleared,
    /// replaced or dropped. When it needs more room its characters are
    /// moved by the field itself and the old room zeroed (`make_room`).
    pub fn set_password(&mut self, on: bool) {
        if on && !self.password {
            // A fresh room: the old one may hold what was deleted while
            // it was plain (wiped whole, as it is let go).
            let mut room = Vec::with_capacity(self.text.len().max(PASSWORD_ROOM));
            room.extend_from_slice(&self.text);
            wipe_chars(&mut self.text);
            wipe_spare_of(&mut self.text);
            self.text = room;
        }
        self.password = on;
    }

    /// Room for `extra` more characters; a password's grown by the field,
    /// the old room zeroed before it is let go (a Vec's own growth frees
    /// the old one as it is).
    fn make_room(&mut self, extra: usize) {
        if !self.password || self.text.capacity() - self.text.len() >= extra {
            return;
        }
        let wanted = (self.text.len() + extra).max(self.text.capacity().saturating_mul(2));
        let mut room = Vec::with_capacity(wanted);
        room.extend_from_slice(&self.text);
        wipe_chars(&mut self.text);
        wipe_spare_of(&mut self.text);
        self.text = room;
    }

    pub fn is_password(&self) -> bool {
        self.password
    }

    /// A password shown as its text, or as dots again (the "show"
    /// toggle, toolkit 3.3; dots at first). Still never copied nor said.
    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// What the screen reader says of it (toolkit 3.3): "TEXT, edit"; a
    /// password's "password field, 3 characters" - never the text.
    pub fn spoken(&self) -> String {
        // The toolkit's own words in the system's domain (K307, i18n-1;
        // put in widgets-1's field by mak-hand-1): an app from a package
        // gets them translated too.
        match (self.password, self.text.len()) {
            (false, _) => alloc::format!("{}{}", self.text(), intl::dtr(intl::SYSTEM, ", edit")),
            (true, 0) => String::from(intl::dtr(intl::SYSTEM, "password field, empty")),
            (true, 1) => String::from(intl::dtr(intl::SYSTEM, "password field, 1 character")),
            (true, n) => intl::fill(intl::dtr(intl::SYSTEM, "password field, {count} characters"), &[("count", &n)]),
        }
    }

    /// The text; a password field's is empty - read it by `secret`.
    pub fn text(&self) -> String {
        if self.password {
            return String::new();
        }
        self.text.iter().collect()
    }

    /// The text as a `Secret`, zeroed when dropped (toolkit 3.3): how a
    /// program reads a password field.
    pub fn secret(&self) -> Secret {
        let mut text = String::with_capacity(self.text.len() * 4);
        text.extend(self.text.iter());
        Secret { text }
    }

    /// Emptied (a password's characters zeroed).
    pub fn clear(&mut self) {
        self.set_text("");
    }

    /// Every character zeroed, and the room after them.
    fn wipe_all(&mut self) {
        wipe_chars(&mut self.text);
        self.wipe_spare();
    }

    /// A password's room after its characters zeroed: what a removal
    /// shifted out stays there otherwise.
    fn wipe_spare(&mut self) {
        if self.password {
            wipe_spare_of(&mut self.text);
        }
    }

    /// Replaces the text, the cursor at its end (a password's old text
    /// zeroed, in its own room).
    pub fn set_text(&mut self, text: &str) {
        if self.password {
            wipe_chars(&mut self.text);
            self.text.clear();
            let count = text.chars().take(self.max).count();
            self.make_room(count);
            self.text.extend(text.chars().take(self.max));
            self.wipe_spare();
            self.cursor = self.text.len();
            self.anchor = None;
            self.follow();
            return;
        }
        self.text = text.chars().take(self.max).collect();
        self.cursor = self.text.len();
        self.anchor = None;
        self.follow();
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selection, its start first.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        (anchor != self.cursor).then(|| (anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    /// How many characters show across.
    fn cells(&self) -> usize {
        (self.rect.width.saturating_sub(8) / CELL_WIDTH).max(1) as usize
    }

    fn follow(&mut self) {
        let cells = self.cells();
        if self.cursor < self.left {
            self.left = self.cursor;
        } else if self.cursor >= self.left + cells {
            self.left = self.cursor + 1 - cells;
        }
    }

    /// The selected text, if anything is selected (k275-capi-2: what a
    /// copy or cut hands the clipboard).
    pub fn selected_text(&self) -> Option<String> {
        if self.password {
            return None;
        }
        let (from, to) = self.selection()?;
        Some(self.text[from..to].iter().collect())
    }

    /// The selection taken out (a cut): whether there was one.
    pub fn delete_selection(&mut self) -> bool {
        let took = self.take_selection();
        self.follow();
        took
    }

    /// Text put in at the cursor, over the selection (a paste): one
    /// line, so a line end or a tab is a space and other control
    /// characters are dropped; what does not fit in `max` is left out.
    /// Whether the text changed. Linear in the text: the field is split
    /// at the cursor once, not shifted per character (a 64 KiB paste).
    pub fn insert(&mut self, text: &str) -> bool {
        let took = self.take_selection();
        let mut tail = self.text.split_off(self.cursor);
        let room = self.max.saturating_sub(self.text.len() + tail.len());
        let before = self.text.len();
        let typed = text.chars().filter(|&c| c != '\r').map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control());
        self.make_room(typed.clone().take(room).count() + tail.len());
        self.text.extend(typed.take(room));
        self.cursor = self.text.len();
        let added = self.cursor > before;
        self.text.extend_from_slice(&tail);
        // The tail's own copy, zeroed before its memory goes.
        if self.password {
            wipe_chars(&mut tail);
        }
        self.wipe_spare();
        self.follow();
        took || added
    }

    fn take_selection(&mut self) -> bool {
        match self.selection() {
            Some((from, to)) => {
                self.text.drain(from..to);
                self.wipe_spare();
                self.cursor = from;
                self.anchor = None;
                true
            }
            None => {
                self.anchor = None;
                false
            }
        }
    }

    /// One key; `shift` held stretches the selection with the moves.
    pub fn key(&mut self, key: Key, shift: bool) -> FieldOutcome {
        let moving = matches!(key, Key::Left | Key::Right | Key::Home | Key::End);
        if moving {
            if shift {
                self.anchor.get_or_insert(self.cursor);
            } else {
                self.anchor = None;
            }
        }
        let outcome = match key {
            Key::Char(c) if !c.is_control() => {
                let took = self.take_selection();
                if self.text.len() < self.max {
                    self.make_room(1);
                    self.text.insert(self.cursor, c);
                    self.cursor += 1;
                    FieldOutcome::Changed
                } else if took {
                    FieldOutcome::Changed
                } else {
                    FieldOutcome::Nothing
                }
            }
            Key::Backspace | Key::Delete => {
                if self.take_selection() {
                    FieldOutcome::Changed
                } else if key == Key::Backspace && self.cursor > 0 {
                    self.cursor -= 1;
                    self.text.remove(self.cursor);
                    FieldOutcome::Changed
                } else if key == Key::Delete && self.cursor < self.text.len() {
                    self.text.remove(self.cursor);
                    FieldOutcome::Changed
                } else {
                    FieldOutcome::Nothing
                }
            }
            Key::Left => {
                self.cursor = self.cursor.saturating_sub(1);
                FieldOutcome::Moved
            }
            Key::Right => {
                self.cursor = (self.cursor + 1).min(self.text.len());
                FieldOutcome::Moved
            }
            Key::Home => {
                self.cursor = 0;
                FieldOutcome::Moved
            }
            Key::End => {
                self.cursor = self.text.len();
                FieldOutcome::Moved
            }
            Key::Control(b'a') => {
                self.anchor = Some(0);
                self.cursor = self.text.len();
                FieldOutcome::Moved
            }
            Key::Enter => FieldOutcome::Submitted,
            _ => FieldOutcome::Nothing,
        };
        self.wipe_spare();
        self.follow();
        outcome
    }

    /// A click at x (the window's): the cursor to the nearest place.
    pub fn click(&mut self, x: i32) {
        let cell = ((x - self.rect.x - 4).max(0) as u32 + CELL_WIDTH / 2) / CELL_WIDTH;
        self.cursor = (self.left + cell as usize).min(self.text.len());
        self.anchor = None;
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        surface.fill(r, if focused { theme.focus } else { theme.button_edge });
        let inside = inset(r, 1);
        surface.fill(inside, theme.panel);
        let y = r.y + (r.height.saturating_sub(text_height()) / 2) as i32;
        let x = r.x + 4;
        let cells = self.cells();
        if let Some((from, to)) = self.selection() {
            let (from, to) = (from.max(self.left), to.min(self.left + cells));
            if from < to {
                let sx = x + ((from - self.left) as u32 * CELL_WIDTH) as i32;
                surface.fill(Rect::new(sx, y - 2, (to - from) as u32 * CELL_WIDTH, text_height() + 4), theme.button);
            }
        }
        if self.password && !self.shown {
            // A dot per character, in the text's colour: drawn, not a
            // glyph, so every font shows the same.
            let dot = (text_height() / 3).clamp(3, CELL_WIDTH.saturating_sub(2).max(3));
            let count = self.text.len().saturating_sub(self.left).min(cells);
            for n in 0..count {
                let dx = x + (n as u32 * CELL_WIDTH + (CELL_WIDTH - dot) / 2) as i32;
                let dy = y + ((text_height() - dot) / 2) as i32;
                surface.fill(Rect::new(dx, dy, dot, dot), theme.text);
            }
        } else if self.password {
            // Shown: drawn from a Secret, zeroed after.
            let mut shown = Secret { text: String::with_capacity(cells * 4) };
            shown.text.extend(self.text.iter().skip(self.left).take(cells));
            text_line(surface, x, y, shown.as_str(), cells, theme.text, glyphs, format);
        } else {
            let shown: String = self.text.iter().skip(self.left).take(cells).collect();
            text_line(surface, x, y, &shown, cells, theme.text, glyphs, format);
        }
        if focused {
            let cx = x + ((self.cursor - self.left) as u32 * CELL_WIDTH) as i32;
            surface.fill(Rect::new(cx - 1, y - 2, 2, text_height() + 4), theme.focus);
        }
    }
}

// ---- a list ------------------------------------------------------------------

/// What a key or the pointer did to a list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListOutcome {
    Nothing,
    /// Scrolled: draw it again.
    Scrolled,
    /// This row is now the selected one.
    Selected(usize),
    /// This row was chosen: Enter, or a click on the selected row.
    Activated(usize),
}

/// The scroll bar's width, at the list's right edge.
pub const SCROLL_BAR: u32 = 12;

/// Rows to choose from, one selected, scrolled to keep it in sight, with
/// a scroll bar when they do not all fit.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct List {
    pub rect: Rect,
    items: Vec<String>,
    selected: Option<usize>,
    top: usize,
    pub row_height: u32,
    /// The scroll bar's thumb, held by the pointer: where in it.
    dragging: Option<i32>,
    buttons: u8,
    /// Each row's text this far in, in pixels (a tree's depth); rows
    /// without one, none.
    indents: Vec<u32>,
    /// Room before each row's text for an icon its program draws there
    /// (K122, `icon_place`), in pixels.
    pub icon_room: u32,
}

impl List {
    pub fn new(rect: Rect) -> List {
        List { rect, items: Vec::new(), selected: None, top: 0, row_height: text_height() + 8, dragging: None, buttons: 0, indents: Vec::new(), icon_room: 0 }
    }

    /// New rows; the first selected, if there is one.
    pub fn set_items(&mut self, items: Vec<String>) {
        self.selected = if items.is_empty() { None } else { Some(0) };
        self.items = items;
        self.top = 0;
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    /// The rows' indents, in pixels, one per row (a tree's).
    pub fn set_indents(&mut self, indents: Vec<u32>) {
        self.indents = indents;
    }

    fn indent(&self, row: usize) -> u32 {
        self.indents.get(row).copied().unwrap_or(0)
    }

    /// Selects a row (and scrolls to it), as a key would.
    pub fn select_row(&mut self, row: usize) {
        self.select(row);
    }

    /// Where row `row` is drawn, if it shows.
    pub fn row_rect(&self, row: usize) -> Option<Rect> {
        if row < self.top || row >= self.top + self.visible() || row >= self.items.len() {
            return None;
        }
        let width = if self.scrolls() { self.rect.width - SCROLL_BAR } else { self.rect.width };
        Some(Rect::new(self.rect.x, self.rect.y + ((row - self.top) as u32 * self.row_height) as i32, width, self.row_height))
    }

    /// Where row `row`'s icon goes (K122): the top-left corner of the
    /// room before its text, if it shows - its program draws it there,
    /// `icon_room` wide and the row less 4 high, after the list.
    pub fn icon_place(&self, row: usize) -> Option<(i32, i32)> {
        let rect = self.row_rect(row)?;
        (self.icon_room > 0).then(|| (rect.x + 4 + self.indent(row) as i32, rect.y + 2))
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn top(&self) -> usize {
        self.top
    }

    /// Rows that show at once.
    pub fn visible(&self) -> usize {
        (self.rect.height / self.row_height).max(1) as usize
    }

    fn scrolls(&self) -> bool {
        self.items.len() > self.visible()
    }

    fn top_max(&self) -> usize {
        self.items.len().saturating_sub(self.visible())
    }

    /// The scroll bar's track and its thumb, if the rows do not all fit.
    pub fn scroll_bar(&self) -> Option<(Rect, Rect)> {
        if !self.scrolls() {
            return None;
        }
        let r = self.rect;
        let track = Rect::new(r.x + (r.width - SCROLL_BAR) as i32, r.y, SCROLL_BAR, r.height);
        let total = self.items.len() as u32;
        let length = (r.height * self.visible() as u32 / total).max(16).min(r.height);
        let room = r.height - length;
        let at = if self.top_max() == 0 { 0 } else { room * self.top as u32 / self.top_max() as u32 };
        Some((track, Rect::new(track.x, track.y + at as i32, SCROLL_BAR, length)))
    }

    fn select(&mut self, row: usize) -> ListOutcome {
        if self.items.is_empty() {
            return ListOutcome::Nothing;
        }
        let row = row.min(self.items.len() - 1);
        self.selected = Some(row);
        if row < self.top {
            self.top = row;
        } else if row >= self.top + self.visible() {
            self.top = row + 1 - self.visible();
        }
        ListOutcome::Selected(row)
    }

    pub fn key(&mut self, key: Key) -> ListOutcome {
        let at = self.selected.unwrap_or(0);
        let page = self.visible().saturating_sub(1).max(1);
        match key {
            Key::Up => self.select(at.saturating_sub(1)),
            Key::Down => self.select(at + 1),
            Key::PageUp => self.select(at.saturating_sub(page)),
            Key::PageDown => self.select(at + page),
            Key::Home => self.select(0),
            Key::End => self.select(usize::MAX),
            Key::Enter => self.selected.map_or(ListOutcome::Nothing, ListOutcome::Activated),
            _ => ListOutcome::Nothing,
        }
    }

    /// The wheel: `clicks` rows up (positive) or down.
    pub fn wheel(&mut self, clicks: i32) -> ListOutcome {
        let top = (self.top as i64 - i64::from(clicks) * 3).clamp(0, self.top_max() as i64) as usize;
        if top == self.top {
            return ListOutcome::Nothing;
        }
        self.top = top;
        ListOutcome::Scrolled
    }

    /// The pointer at (x, y) with `buttons`: a press on a row selects it -
    /// on the selected row, chooses it; on the scroll bar's track pages
    /// towards the press, on its thumb drags it.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ListOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if buttons & LEFT == 0 {
            self.dragging = None;
        }
        if let (Some(grip), Some((track, thumb))) = (self.dragging, self.scroll_bar()) {
            let room = track.height.saturating_sub(thumb.height).max(1);
            let at = (y - grip - track.y).clamp(0, room as i32) as u32;
            let top = (at as usize * self.top_max() + room as usize / 2) / room as usize;
            if top != self.top {
                self.top = top;
                return ListOutcome::Scrolled;
            }
            return ListOutcome::Nothing;
        }
        if !pressed || !self.rect.contains(x, y) {
            return ListOutcome::Nothing;
        }
        if let Some((track, thumb)) = self.scroll_bar().filter(|(track, _)| track.contains(x, y)) {
            if thumb.contains(x, y) {
                self.dragging = Some(y - thumb.y);
                return ListOutcome::Nothing;
            }
            let page = self.visible() as i64;
            let top = if y < thumb.y { self.top as i64 - page } else { self.top as i64 + page };
            self.top = top.clamp(0, self.top_max() as i64) as usize;
            let _ = track;
            return ListOutcome::Scrolled;
        }
        let row = self.top + ((y - self.rect.y) as u32 / self.row_height) as usize;
        if row >= self.items.len() {
            return ListOutcome::Nothing;
        }
        if self.selected == Some(row) {
            return ListOutcome::Activated(row);
        }
        self.select(row)
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        self.draw_at(surface, theme, focused, glyphs, format, 0, 0);
    }

    /// As `draw`, moved by (dx, dy): a drop-down's list drawn in its
    /// popup (widgets-1), whose (0, 0) is the list's top-left.
    #[allow(clippy::too_many_arguments)]
    fn draw_at(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format, dx: i32, dy: i32) {
        let r = Rect::new(self.rect.x + dx, self.rect.y + dy, self.rect.width, self.rect.height);
        surface.fill(r, theme.panel);
        let width = if self.scrolls() { r.width - SCROLL_BAR } else { r.width };
        let cells = (width.saturating_sub(12) / CELL_WIDTH) as usize;
        for (n, item) in self.items.iter().enumerate().skip(self.top).take(self.visible()) {
            let y = r.y + ((n - self.top) as u32 * self.row_height) as i32;
            let selected = self.selected == Some(n);
            let row = Rect::new(r.x, y, width, self.row_height);
            if selected {
                surface.fill(row, if focused { theme.title_focused } else { theme.selection_unfocused });
            }
            let colour = if selected { theme.title_text } else { theme.text };
            let before = self.indent(n) + if self.icon_room > 0 { self.icon_room + 4 } else { 0 };
            let cells = cells.saturating_sub((before / CELL_WIDTH) as usize);
            text_line(surface, r.x + 6 + before as i32, y + 4, item, cells, colour, glyphs, format);
        }
        if let Some((track, thumb)) = self.scroll_bar() {
            surface.fill(Rect::new(track.x + dx, track.y + dy, track.width, track.height), theme.border);
            surface.fill(inset(Rect::new(thumb.x + dx, thumb.y + dy, thumb.width, thumb.height), 1), theme.button_edge);
        }
    }
}

// ---- a form ------------------------------------------------------------------

/// A widget of a form.
pub enum Widget {
    /// Text, not focused, not pressed.
    Label { rect: Rect, text: String },
    Button(Button),
    Field(TextField),
    List(List),
}

impl Widget {
    pub fn rect(&self) -> Rect {
        match self {
            Widget::Label { rect, .. } => *rect,
            Widget::Button(button) => button.rect,
            Widget::Field(field) => field.rect,
            Widget::List(list) => list.rect,
        }
    }

    fn focusable(&self) -> bool {
        !matches!(self, Widget::Label { .. })
    }
}

/// What a form says happened, and to which widget (its index).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormEvent {
    Nothing,
    /// Something to draw again: the focus moved, a cursor, a press.
    Redraw,
    /// A button was clicked, or pressed by Enter or space.
    Clicked(usize),
    /// A field's text changed.
    Changed(usize),
    /// Enter in a field.
    Submitted(usize),
    /// A list's selection moved, or the list scrolled (`Redraw` then).
    Selected(usize, usize),
    /// A list's row chosen.
    Activated(usize, usize),
}

/// Widgets, and which has the keyboard's focus: Tab moves it forward,
/// Shift+Tab back; a press on a widget gives it the focus.
///
/// Since toolkit 3.3 (widgets-1) a form also holds **controls** - the
/// elements that came after `Widget` and cannot join it without a major
/// version: `Form::add` gives each an index of its own, `CONTROL_BASE` and
/// up, used wherever a widget's is (`focus`, `set_focus`, the events).
/// Their events are the form's own: `Selected(index, n)` (a drop-down's,
/// radio buttons' or tabs' choice), `Activated(index, n)` (a toolbar's
/// button), `Changed(index)` (a slider's or spin box's value).
pub struct Form {
    pub widgets: Vec<Widget>,
    focus: Option<usize>,
    /// The controls (widgets-1), in the order added: index CONTROL_BASE + n.
    controls: Vec<Placed>,
    /// (index, tabs, page): the widget or control at `index` shows only
    /// while the Tabs control `tabs` shows `page` (`set_page`).
    pages: Vec<(usize, usize, usize)>,
    /// Tooltips (`set_tooltip`): (index, text).
    tips: Vec<(usize, String)>,
    /// The buttons at the last pointer report: a control takes the focus
    /// when pressed, not when a drag passes over it.
    buttons: u8,
}

/// A control and its place in the Tab order.
struct Placed {
    control: Control,
    /// Tab visits it just before this widget; None (or a widget that is
    /// not there): after all of them.
    before: Option<usize>,
}

/// A control's index in its form: `CONTROL_BASE` + the order it was
/// added (widgets-1). Far above any form's widgets (a form has a few
/// dozen), so it never moves when widgets are pushed later.
pub const CONTROL_BASE: usize = 1 << 16;

/// The open list of a form's drop-down (`Form::popup`): the control's
/// index, the box it hangs from (the anchor of a popup), and where it
/// goes over the window (`ComboBox::list_rect`, the size of a popup).
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OpenList {
    pub control: usize,
    pub anchor: Rect,
    pub rect: Rect,
}

/// A tooltip of a form (`Form::tooltips`): the widget's or control's
/// index, its place (the popup's anchor: the tooltip goes under it) and
/// the text.
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tip<'a> {
    pub index: usize,
    pub anchor: Rect,
    pub text: &'a str,
}

impl Form {
    pub fn new(widgets: Vec<Widget>) -> Form {
        let focus = widgets.iter().position(Widget::focusable);
        Form { widgets, focus, controls: Vec::new(), pages: Vec::new(), tips: Vec::new(), buttons: 0 }
    }

    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    /// The widget with the focus, as the screen reader says it (K127):
    /// the label before it, if any - its row's name - then what it is
    /// ("+1, button"; a field's text, "edit"; a list's row, "3 of 7").
    /// A control (widgets-1) is said so too: the label before the widget
    /// it comes before in the Tab order (the last label, for one added at
    /// the end), then its own words ("red, combo box, 1 of 3").
    pub fn spoken(&self) -> Option<String> {
        let index = self.focus?;
        let mut said = String::new();
        let upto = match index.checked_sub(CONTROL_BASE) {
            Some(n) => self.controls.get(n)?.before.unwrap_or(self.widgets.len()).min(self.widgets.len()),
            None => index,
        };
        // Labels on a hidden page are not this one's name.
        let before = self.widgets[..upto].iter().enumerate().rev().find(|&(i, w)| !matches!(w, Widget::Button(_)) && (self.pages.is_empty() || self.shown(i)));
        if let Some((_, Widget::Label { text, .. })) = before {
            said.push_str(text);
            said.push_str(", ");
        }
        if let Some(n) = index.checked_sub(CONTROL_BASE) {
            said.push_str(&self.controls[n].control.spoken());
            return Some(said);
        }
        match &self.widgets[index] {
            // The toolkit's own words in the system's domain (K307): an
            // app from a package gets them translated too.
            Widget::Button(button) => {
                said.push_str(&String::from_utf8_lossy(button.label));
                said.push_str(intl::dtr(intl::SYSTEM, ", button"));
            }
            Widget::Field(field) => said.push_str(&field.spoken()),
            Widget::List(list) => match list.selected() {
                Some(row) => {
                    let (index, count) = (row + 1, list.items().len());
                    said.push_str(&list.items()[row]);
                    said.push_str(&intl::fill(intl::dtr(intl::SYSTEM, ", {index} of {count}"), &[("index", &index), ("count", &count)]));
                }
                None => said.push_str(&intl::fill(intl::dtr(intl::SYSTEM, "list, {count} items"), &[("count", &list.items().len())])),
            },
            Widget::Label { text, .. } => said.push_str(text),
        }
        Some(said)
    }

    /// Control `index` drawn again alone, on the panel's colour (toolkit
    /// 3.3): what moves by itself - a busy bar's frame - without the rest
    /// of the form. Its rect, to damage; None if there is no such control
    /// or its page is not shown.
    pub fn draw_control(&self, index: usize, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) -> Option<Rect> {
        let control = self.control(index)?;
        if !self.shown(index) {
            return None;
        }
        let rect = control.rect();
        surface.fill(rect, theme.panel);
        control.draw(surface, theme, self.focus == Some(index), glyphs, format);
        Some(rect)
    }

    /// The focus moved to `index` (if it takes it). A drop-down's list
    /// open elsewhere is closed: the keys go to the new focus.
    pub fn set_focus(&mut self, index: usize) {
        if self.focusable(index) {
            self.focus_to(index, false);
        }
    }

    /// The focus to `index` from wherever it was: an open list closed, a
    /// scroll area left empty, one entered at its first (`back`: last).
    fn focus_to(&mut self, index: usize, back: bool) {
        if self.focus == Some(index) {
            // Tab round to the same scroll area (the form's only stop):
            // in again at its first (last).
            if let Some(Control::Scroll(area)) = self.control_mut(index) {
                area.enter(back);
            }
            return;
        }
        self.end_list();
        // A spin box or colour picker left this way (the program's
        // set_focus, a page turned): what was typed taken all the same,
        // without an event.
        let _ = self.commit_spin();
        if let Some(Control::Scroll(area)) = self.focus.and_then(|focus| self.control_mut(focus)) {
            area.leave();
        }
        self.focus = Some(index);
        if let Some(Control::Scroll(area)) = self.control_mut(index) {
            area.enter(back);
        }
    }

    /// The focus leaving a spin box or a colour picker by Tab or a press:
    /// what was typed in it taken (`SpinBox::commit`,
    /// `ColourPicker::commit`) - `Changed(index)` if its value
    /// changed, else `Redraw`. (A press that also makes an event of its
    /// own - a slider pressed - says that one; the value is taken all the
    /// same.)
    fn commit_spin(&mut self) -> FormEvent {
        let Some(index) = self.focus else { return FormEvent::Redraw };
        let changed = match self.control_mut(index) {
            Some(Control::Spin(spin)) => spin.commit() == ControlOutcome::Changed,
            Some(Control::Colour(colour)) => colour.commit() == ControlOutcome::Changed,
            _ => false,
        };
        if changed {
            FormEvent::Changed(index)
        } else {
            FormEvent::Redraw
        }
    }

    /// No focus (a scroll area's inner form, until it has the outer's).
    fn clear_focus(&mut self) {
        self.end_list();
        // A spin box or colour picker left: what was typed taken (the
        // outer form hears of it by the value, not an event).
        let _ = self.commit_spin();
        self.focus = None;
    }

    /// The next focusable widget or control in the Tab order (`back`:
    /// before), not round: whether there was one. From no focus: the
    /// first (the last).
    fn step_focus(&mut self, back: bool) -> bool {
        let order = self.order();
        let from = self.focus.and_then(|focus| order.iter().position(|&i| i == focus));
        let next = match (from, back) {
            (None, false) => order.iter().copied().find(|&i| self.focusable(i)),
            (None, true) => order.iter().rev().copied().find(|&i| self.focusable(i)),
            (Some(at), false) => order[at + 1..].iter().copied().find(|&i| self.focusable(i)),
            (Some(at), true) => order[..at].iter().rev().copied().find(|&i| self.focusable(i)),
        };
        match next {
            Some(index) => {
                self.end_list();
                let _ = self.commit_spin();
                self.focus = Some(index);
                true
            }
            None => false,
        }
    }

    /// Whether anything in it takes the focus.
    fn takes_focus(&self) -> bool {
        self.order().into_iter().any(|i| self.focusable(i))
    }

    /// Every widget and control moved by (dx, dy): a scroll area's form
    /// scrolled.
    fn translate(&mut self, dx: i32, dy: i32) {
        for widget in &mut self.widgets {
            match widget {
                Widget::Label { rect, .. } => *rect = rect.offset(dx, dy),
                Widget::Button(button) => button.rect = button.rect.offset(dx, dy),
                Widget::Field(field) => field.rect = field.rect.offset(dx, dy),
                Widget::List(list) => list.rect = list.rect.offset(dx, dy),
            }
        }
        for placed in &mut self.controls {
            placed.control.translate(dx, dy);
        }
    }

    /// The next focusable widget or control, round to the first (`back`:
    /// before), in the Tab order.
    pub fn move_focus(&mut self, back: bool) {
        let order = self.order();
        let count = order.len();
        if count == 0 {
            return;
        }
        let from = self.focus.and_then(|focus| order.iter().position(|&i| i == focus)).unwrap_or(count - 1);
        for step in 1..=count {
            let index = order[if back { (from + count * 2 - step) % count } else { (from + step) % count }];
            if self.focusable(index) {
                self.focus_to(index, back);
                return;
            }
        }
    }

    /// Every widget and control, in the Tab order: the widgets in their
    /// order, each control just before the widget it was added before,
    /// the others after them all, as added. Made on Tab, not per frame.
    fn order(&self) -> Vec<usize> {
        let count = self.widgets.len();
        let mut order = Vec::with_capacity(count + self.controls.len());
        for widget in 0..=count {
            for (n, placed) in self.controls.iter().enumerate() {
                let at = placed.before.filter(|&before| before < count).unwrap_or(count);
                if at == widget {
                    order.push(CONTROL_BASE + n);
                }
            }
            if widget < count {
                order.push(widget);
            }
        }
        order
    }

    /// Whether widget or control `index` is there, shown, and takes the
    /// focus.
    fn focusable(&self, index: usize) -> bool {
        let takes = match index.checked_sub(CONTROL_BASE) {
            Some(n) => self.controls.get(n).is_some_and(|placed| placed.control.focusable()),
            None => self.widgets.get(index).is_some_and(Widget::focusable),
        };
        takes && self.shown(index)
    }

    /// Whether widget or control `index` shows: on no page, or on the
    /// page its tabs show (and those tabs shown themselves - tabs in
    /// tabs; a loop of pages, a program's mistake, ends hidden).
    fn shown(&self, index: usize) -> bool {
        let mut at = index;
        for _ in 0..8 {
            let Some(&(_, tabs, page)) = self.pages.iter().find(|&&(i, _, _)| i == at) else { return true };
            if self.control(tabs).and_then(Control::page) != Some(page) {
                return false;
            }
            at = tabs;
        }
        false
    }

    /// The place of widget or control `index`.
    fn rect_of(&self, index: usize) -> Option<Rect> {
        match index.checked_sub(CONTROL_BASE) {
            Some(n) => self.controls.get(n).map(|placed| placed.control.rect()),
            None => self.widgets.get(index).map(Widget::rect),
        }
    }

    pub fn field(&self, index: usize) -> Option<&TextField> {
        match self.widgets.get(index) {
            Some(Widget::Field(field)) => Some(field),
            _ => None,
        }
    }

    pub fn field_mut(&mut self, index: usize) -> Option<&mut TextField> {
        match self.widgets.get_mut(index) {
            Some(Widget::Field(field)) => Some(field),
            _ => None,
        }
    }

    pub fn list_mut(&mut self, index: usize) -> Option<&mut List> {
        match self.widgets.get_mut(index) {
            Some(Widget::List(list)) => Some(list),
            _ => None,
        }
    }

    pub fn list(&self, index: usize) -> Option<&List> {
        match self.widgets.get(index) {
            Some(Widget::List(list)) => Some(list),
            _ => None,
        }
    }

    /// A control added (widgets-1): its index, `CONTROL_BASE` and up. Tab
    /// visits it after the widgets (and the controls added before it).
    pub fn add(&mut self, control: Control) -> usize {
        self.controls.push(Placed { control, before: None });
        CONTROL_BASE + self.controls.len() - 1
    }

    /// A control added, Tab visiting it just before widget `widget` - its
    /// label's row, where it is drawn. Its index, as `add`'s. The screen
    /// reader says the last label before `widget` as its name.
    pub fn add_before(&mut self, control: Control, widget: usize) -> usize {
        self.controls.push(Placed { control, before: Some(widget) });
        CONTROL_BASE + self.controls.len() - 1
    }

    /// The control at `index` (`CONTROL_BASE` and up).
    pub fn control(&self, index: usize) -> Option<&Control> {
        self.controls.get(index.checked_sub(CONTROL_BASE)?).map(|placed| &placed.control)
    }

    pub fn control_mut(&mut self, index: usize) -> Option<&mut Control> {
        self.controls.get_mut(index.checked_sub(CONTROL_BASE)?).map(|placed| &mut placed.control)
    }

    /// Widget or control `index` is on page `page` of the Tabs control
    /// `tabs`: drawn, focused and pointed at only while that page shows.
    /// Again for the same index: moved to that page.
    /// `tabs` not a Tabs control: nothing is done.
    pub fn set_page(&mut self, index: usize, tabs: usize, page: usize) {
        if !self.control(tabs).is_some_and(|c| c.page().is_some()) {
            return;
        }
        self.pages.retain(|&(i, _, _)| i != index);
        self.pages.push((index, tabs, page));
        self.keep_focus_shown();
    }

    /// A tooltip for widget or control `index` ("" takes it away):
    /// shown after a moment with the pointer on it, or with the focus
    /// moved to it by the keys - `taaj::app` and libtaajui show it in a
    /// popup of the display's (`gui::tooltip` decides when), one line,
    /// cut to the display's 480 pixels.
    pub fn set_tooltip(&mut self, index: usize, text: &str) {
        self.tips.retain(|(i, _)| *i != index);
        if !text.is_empty() {
            self.tips.push((index, String::from(text)));
        }
    }

    /// The tooltips of the widgets and controls that show now.
    pub fn tooltips(&self) -> impl Iterator<Item = Tip<'_>> {
        self.tips.iter().filter(|(index, _)| self.shown(*index)).filter_map(|(index, text)| Some(Tip { index: *index, anchor: self.rect_of(*index)?, text }))
    }

    /// The open drop-down's list, if one is open: where it hangs from
    /// and where it goes over the window. `taaj::app` shows it as a
    /// popup of the display's, or - refused - draws it with
    /// `draw_popup` over the window.
    pub fn popup(&self) -> Option<OpenList> {
        let (n, combo) = self.controls.iter().enumerate().find_map(|(n, placed)| placed.control.combo().filter(|combo| combo.is_open()).map(|combo| (n, combo)))?;
        Some(OpenList { control: CONTROL_BASE + n, anchor: combo.rect, rect: combo.list_rect() })
    }

    /// The open drop-down's list drawn: at `at` (a popup's (0, 0)), or
    /// None: over the window, where `popup` says. `draw` never draws it,
    /// so that it is drawn once, where it shows; a program that draws a
    /// form itself calls this after `draw`.
    pub fn draw_popup(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format, at: Option<(i32, i32)>) {
        let Some(open) = self.popup() else { return };
        if let Some(combo) = self.control(open.control).and_then(Control::combo) {
            let (x, y) = at.unwrap_or((open.rect.x, open.rect.y));
            combo.draw_list(surface, theme, glyphs, format, x, y);
        }
    }

    /// Escape (widgets-1): an open drop-down's list closed - `Redraw`;
    /// else `Nothing`, and the program does with Escape what it did
    /// before (often: close). (`taaj::app` closes the list itself on
    /// Escape or when the display ends its popup, and tells the program
    /// `AppEvent::Theme`, draw again, rather than `Escape`.)
    pub fn escape(&mut self) -> FormEvent {
        if self.end_list() {
            return FormEvent::Redraw;
        }
        FormEvent::Nothing
    }

    /// The open drop-down's list closed, the choice as it was - through
    /// a shared borrow, for whoever only draws the form (`App::draw`
    /// when the display ended the list's popup, or Escape closed it).
    /// Whether one was open.
    pub fn end_list(&self) -> bool {
        let mut ended = false;
        for combo in self.controls.iter().filter_map(|placed| placed.control.combo()) {
            ended |= combo.end();
        }
        ended
    }

    /// The focus on a widget that is not shown (its page switched away)
    /// moved to the tabs that hid it, or the first that takes it.
    fn keep_focus_shown(&mut self) {
        let Some(focus) = self.focus else { return };
        if self.shown(focus) {
            return;
        }
        // A spin box or colour picker on the page put away: what was
        // typed taken, without an event (as `set_focus`).
        let _ = self.commit_spin();
        // The nearest tabs above it that show (tabs on a hidden page of
        // other tabs: those).
        let mut at = focus;
        if let Some(Control::Scroll(area)) = self.control_mut(focus) {
            area.leave();
        }
        for _ in 0..8 {
            let Some(tabs) = self.pages.iter().find(|&&(i, _, _)| i == at).map(|&(_, tabs, _)| tabs) else { break };
            if self.focusable(tabs) {
                self.focus = Some(tabs);
                return;
            }
            at = tabs;
        }
        self.focus = None;
        self.move_focus(false);
    }

    /// A key, to the widget with the focus - but Tab, which moves it.
    pub fn key(&mut self, key: Key, shift: bool) -> FormEvent {
        self.key_with(key, shift, false)
    }

    /// As `key`, knowing whether Ctrl is held (toolkit 3.3; `App::control`):
    /// Ctrl+Tab and Ctrl+Shift+Tab, Ctrl+Page Down and Ctrl+Page Up show
    /// the next and the last page of the tabs the focus is in (or the
    /// form's first tabs).
    pub fn key_with(&mut self, key: Key, shift: bool, control: bool) -> FormEvent {
        if control {
            let step = match key {
                Key::Tab => Some(!shift),
                Key::PageDown => Some(true),
                Key::PageUp => Some(false),
                _ => None,
            };
            // With no tabs to turn, the key is as without Ctrl: Ctrl+Tab
            // moves the focus, as libtaajui's does.
            if let Some(event) = step.and_then(|forward| self.turn_page(forward)) {
                return event;
            }
        }
        if key == Key::Tab {
            self.end_list();
            // A scroll area walks its own widgets first.
            if let Some(Control::Scroll(area)) = self.focus.and_then(|focus| self.control_mut(focus)) {
                if area.tab(shift) {
                    return FormEvent::Redraw;
                }
            }
            let left = self.commit_spin();
            self.move_focus(shift);
            return left;
        }
        let Some(index) = self.focus else { return FormEvent::Nothing };
        let event = if let Some(n) = index.checked_sub(CONTROL_BASE) {
            match self.controls.get_mut(n) {
                Some(placed) => control_event(index, placed.control.key(key, shift, control)),
                None => FormEvent::Nothing,
            }
        } else {
            match &mut self.widgets[index] {
                Widget::Button(_) if matches!(key, Key::Enter | Key::Char(' ')) => FormEvent::Clicked(index),
                Widget::Field(field) => match field.key(key, shift) {
                    FieldOutcome::Nothing => FormEvent::Nothing,
                    FieldOutcome::Moved => FormEvent::Redraw,
                    FieldOutcome::Changed => FormEvent::Changed(index),
                    FieldOutcome::Submitted => FormEvent::Submitted(index),
                },
                Widget::List(list) => list_event(index, list.key(key)),
                _ => FormEvent::Nothing,
            }
        };
        self.after(event)
    }

    /// After an event: a page switched may have hidden the focus's widget.
    fn after(&mut self, event: FormEvent) -> FormEvent {
        if event != FormEvent::Nothing {
            self.keep_focus_shown();
        }
        event
    }

    /// The next (or last) page of the tabs the focus is in - the tabs
    /// itself, or on one of its pages - else of the form's first tabs.
    /// None: there are none.
    fn turn_page(&mut self, forward: bool) -> Option<FormEvent> {
        // A spin box on the page going away: what was typed taken.
        let _ = self.commit_spin();
        let mut tabs = None;
        let mut at = self.focus;
        for _ in 0..8 {
            let Some(index) = at else { break };
            if self.control(index).is_some_and(|c| c.page().is_some()) {
                tabs = Some(index);
                break;
            }
            at = self.pages.iter().find(|&&(i, _, _)| i == index).map(|&(_, tabs, _)| tabs);
        }
        let tabs = tabs.or_else(|| (0..self.controls.len()).map(|n| CONTROL_BASE + n).find(|&i| self.control(i).is_some_and(|c| c.page().is_some()) && self.shown(i)));
        let tabs = tabs?;
        let outcome = match self.control_mut(tabs) {
            Some(control) => control.turn(forward),
            None => ControlOutcome::Nothing,
        };
        let event = control_event(tabs, outcome);
        Some(self.after(event))
    }

    /// The pointer, to the widget under it - and a press gives that one
    /// the focus. An open drop-down's list has it to itself: it lies over
    /// the rest, and a press outside it only closes it.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> FormEvent {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if let Some(open) = self.popup() {
            let outcome = match self.control_mut(open.control) {
                Some(control) => control.pointer(x, y, buttons),
                None => ControlOutcome::Nothing,
            };
            let event = control_event(open.control, outcome);
            return self.after(event);
        }
        let mut event = FormEvent::Nothing;
        for index in 0..self.widgets.len() {
            if !self.pages.is_empty() && !self.shown(index) {
                continue;
            }
            let over = self.widgets[index].rect().contains(x, y);
            let pressed = buttons & LEFT != 0 && over;
            let focus_moved = pressed && self.widgets[index].focusable() && self.focus != Some(index);
            if focus_moved {
                if let Some(Control::Scroll(area)) = self.focus.and_then(|focus| self.control_mut(focus)) {
                    area.leave();
                }
                event = self.commit_spin();
                self.focus = Some(index);
            }
            let this = match &mut self.widgets[index] {
                // Every button sees every report: a press held and let go
                // elsewhere is no click.
                Widget::Button(button) => match button.pointer(x, y, buttons) {
                    Press::Clicked => FormEvent::Clicked(index),
                    Press::Changed => FormEvent::Redraw,
                    Press::None => FormEvent::Nothing,
                },
                Widget::Field(field) if pressed => {
                    field.click(x);
                    FormEvent::Redraw
                }
                Widget::List(list) => list_event(index, list.pointer(x, y, buttons)),
                _ => FormEvent::Nothing,
            };
            // A spin box's value taken as the focus left it is not hidden
            // by a mere redraw of the pressed one.
            if this != FormEvent::Nothing && !(this == FormEvent::Redraw && matches!(event, FormEvent::Changed(_))) {
                event = this;
            }
        }
        // The controls, as the buttons: each sees every report (a slider's
        // thumb is dragged outside it).
        for n in 0..self.controls.len() {
            let index = CONTROL_BASE + n;
            if !self.shown(index) {
                continue;
            }
            let over = self.controls[n].control.rect().contains(x, y);
            if pressed && over && self.controls[n].control.focusable() && self.focus != Some(index) {
                // Into a scroll area by a press: its own press gives its
                // inner focus.
                if let Some(Control::Scroll(area)) = self.focus.and_then(|focus| self.control_mut(focus)) {
                    area.leave();
                }
                event = self.commit_spin();
                self.focus = Some(index);
            }
            let this = control_event(index, self.controls[n].control.pointer(x, y, buttons));
            // A spin box's value taken as the focus left it is not hidden
            // by a mere redraw of the pressed one.
            if this != FormEvent::Nothing && !(this == FormEvent::Redraw && matches!(event, FormEvent::Changed(_))) {
                event = this;
            }
        }
        self.after(event)
    }

    /// The wheel over (x, y) (toolkit 3.3): an open drop-down's list
    /// scrolls, a slider or spin box under the pointer steps.
    pub fn wheel(&mut self, x: i32, y: i32, clicks: i32) -> FormEvent {
        if let Some(open) = self.popup() {
            let outcome = self.control_mut(open.control).map_or(ControlOutcome::Nothing, |control| control.wheel(x, y, clicks));
            return control_event(open.control, outcome);
        }
        for n in 0..self.controls.len() {
            let index = CONTROL_BASE + n;
            if self.shown(index) && self.controls[n].control.rect().contains(x, y) {
                let outcome = self.controls[n].control.wheel(x, y, clicks);
                return control_event(index, outcome);
            }
        }
        FormEvent::Nothing
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        self.draw_as(surface, theme, glyphs, format, self.focus);
    }

    /// Drawn as if `focus` had the focus: a scroll area's form without
    /// its ring while the outer focus is elsewhere.
    fn draw_as(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format, focus: Option<usize>) {
        for (index, widget) in self.widgets.iter().enumerate() {
            if !self.pages.is_empty() && !self.shown(index) {
                continue;
            }
            let focused = focus == Some(index);
            match widget {
                Widget::Label { rect, text } => {
                    surface.fill(*rect, theme.panel);
                    let y = rect.y + (rect.height.saturating_sub(text_height()) / 2) as i32;
                    text_line(surface, rect.x, y, text, (rect.width / CELL_WIDTH) as usize, theme.text, glyphs, format);
                }
                Widget::Button(button) => {
                    button.draw_text(surface, theme, glyphs, format);
                    if focused {
                        // The focus: a line under the button's word.
                        let r = button.rect;
                        surface.fill(Rect::new(r.x + 6, r.y + r.height as i32 - 5, r.width.saturating_sub(12), 2), theme.focus);
                    }
                }
                Widget::Field(field) => field.draw(surface, theme, focused, glyphs, format),
                Widget::List(list) => list.draw(surface, theme, focused, glyphs, format),
            }
        }
        for (n, placed) in self.controls.iter().enumerate() {
            let index = CONTROL_BASE + n;
            if self.shown(index) {
                placed.control.draw(surface, theme, focus == Some(index), glyphs, format);
            }
        }
    }
}

fn list_event(index: usize, outcome: ListOutcome) -> FormEvent {
    match outcome {
        ListOutcome::Nothing => FormEvent::Nothing,
        ListOutcome::Scrolled => FormEvent::Redraw,
        ListOutcome::Selected(row) => FormEvent::Selected(index, row),
        ListOutcome::Activated(row) => FormEvent::Activated(index, row),
    }
}

/// A control's outcome as the form's event.
fn control_event(index: usize, outcome: ControlOutcome) -> FormEvent {
    match outcome {
        ControlOutcome::Nothing => FormEvent::Nothing,
        ControlOutcome::Redraw => FormEvent::Redraw,
        ControlOutcome::Selected(n) => FormEvent::Selected(index, n),
        ControlOutcome::Activated(n) => FormEvent::Activated(index, n),
        ControlOutcome::Changed => FormEvent::Changed(index),
        // A scroll area's widget: its index `inside` the area.
        ControlOutcome::Inner(event) => match event {
            FormEvent::Nothing => FormEvent::Nothing,
            FormEvent::Redraw => FormEvent::Redraw,
            FormEvent::Clicked(i) => FormEvent::Clicked(inside(index, i)),
            FormEvent::Changed(i) => FormEvent::Changed(inside(index, i)),
            FormEvent::Submitted(i) => FormEvent::Submitted(inside(index, i)),
            FormEvent::Selected(i, n) => FormEvent::Selected(inside(index, i), n),
            FormEvent::Activated(i, n) => FormEvent::Activated(inside(index, i), n),
        },
    }
}

// ---- the controls (widgets-1) ------------------------------------------------------

/// What a key or the pointer did to a control (toolkit 3.3). A form
/// turns it into its own event (`FormEvent`).
#[non_exhaustive]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ControlOutcome {
    Nothing,
    /// It looks different: draw it again.
    Redraw,
    /// Its choice is now this one: a drop-down's item, a radio button,
    /// a tab.
    Selected(usize),
    /// This one was pressed: a toolbar's button.
    Activated(usize),
    /// Its value changed: a slider's, a spin box's, a check box's, a
    /// text area's text.
    Changed,
    /// What a form inside it said (a scroll area's): the form's event,
    /// its indices the inner form's.
    Inner(FormEvent),
}

/// An element added to a form with `Form::add` (toolkit 3.3): more come
/// in later minor versions, so a `match` on it has a `_` arm.
#[non_exhaustive]
pub enum Control {
    Combo(ComboBox),
    /// Radio buttons: one stop of the Tab order, the arrows choose.
    Radio(RadioGroup),
    /// A tab bar: its pages are the form's widgets and controls put on
    /// them (`Form::set_page`).
    Tabs(Tabs),
    /// A check box.
    Check(CheckBox),
    /// Lines of text to edit.
    Text(TextArea),
    /// A form of its own, scrolled in a window of this one.
    Scroll(ScrollArea),
    /// A divider between two sides the program lays out.
    Split(SplitPane),
    /// How much of a piece of work is done, or that it goes on: read,
    /// never focused.
    Progress(ProgressBar),
    /// A value set by dragging a knob, or the arrows.
    Slider(Slider),
    /// A whole number typed, or stepped by its buttons and the arrows.
    Spin(SpinBox),
    /// A row of buttons, one stop of the Tab order: `Activated(button)`.
    Toolbar(Toolbar),
    /// A line of text the program sets: read, never focused.
    Status(StatusBar),
    /// A month's calendar with a day chosen: `Changed` when it moves.
    Date(DatePicker),
    /// The accent palette's swatches and a `#rrggbb` field: `Changed`.
    Colour(ColourPicker),
}

impl Control {
    /// The drop-down, if it is one.
    fn combo(&self) -> Option<&ComboBox> {
        match self {
            Control::Combo(combo) => Some(combo),
            _ => None,
        }
    }

    pub fn rect(&self) -> Rect {
        match self {
            Control::Combo(combo) => combo.rect,
            Control::Radio(radio) => radio.rect,
            Control::Tabs(tabs) => tabs.rect,
            Control::Check(check) => check.rect,
            Control::Text(text) => text.rect(),
            Control::Scroll(area) => area.rect(),
            // Its divider: what the pointer presses and the focus shows -
            // the sides are the form's widgets.
            Control::Split(split) => split.divider(),
            Control::Progress(bar) => bar.rect,
            Control::Slider(slider) => slider.rect,
            Control::Spin(spin) => spin.rect,
            Control::Toolbar(bar) => bar.rect,
            Control::Status(bar) => bar.rect,
            Control::Date(date) => date.rect,
            Control::Colour(colour) => colour.rect,
        }
    }

    /// Moved by (dx, dy): a scroll area's form scrolled.
    fn translate(&mut self, dx: i32, dy: i32) {
        match self {
            Control::Combo(combo) => combo.set_rect(combo.rect.offset(dx, dy)),
            Control::Radio(radio) => radio.rect = radio.rect.offset(dx, dy),
            Control::Tabs(tabs) => tabs.rect = tabs.rect.offset(dx, dy),
            Control::Check(check) => check.rect = check.rect.offset(dx, dy),
            Control::Text(text) => text.set_rect(text.rect().offset(dx, dy)),
            Control::Scroll(area) => area.set_rect(area.rect().offset(dx, dy)),
            Control::Split(split) => split.set_rect(split.rect.offset(dx, dy)),
            Control::Progress(bar) => bar.rect = bar.rect.offset(dx, dy),
            Control::Slider(slider) => slider.rect = slider.rect.offset(dx, dy),
            Control::Spin(spin) => spin.set_rect(spin.rect.offset(dx, dy)),
            Control::Toolbar(bar) => bar.rect = bar.rect.offset(dx, dy),
            Control::Status(bar) => bar.rect = bar.rect.offset(dx, dy),
            Control::Date(date) => date.rect = date.rect.offset(dx, dy),
            Control::Colour(colour) => colour.set_rect(colour.rect.offset(dx, dy)),
        }
    }

    fn focusable(&self) -> bool {
        match self {
            Control::Combo(_) | Control::Radio(_) | Control::Tabs(_) | Control::Check(_) | Control::Text(_) | Control::Split(_) | Control::Slider(_) | Control::Spin(_) | Control::Date(_) | Control::Colour(_) => true,
            Control::Toolbar(bar) => bar.shown() > 0,
            Control::Progress(_) | Control::Status(_) => false,
            Control::Scroll(area) => area.focusable(),
        }
    }

    /// The page shown, if it is tabs.
    fn page(&self) -> Option<usize> {
        match self {
            Control::Tabs(tabs) => Some(tabs.selected().unwrap_or(usize::MAX)),
            _ => None,
        }
    }

    /// The next or last page, if it is tabs.
    fn turn(&mut self, forward: bool) -> ControlOutcome {
        match self {
            Control::Tabs(tabs) => tabs.turn(forward),
            _ => ControlOutcome::Nothing,
        }
    }

    fn key(&mut self, key: Key, shift: bool, control: bool) -> ControlOutcome {
        match self {
            Control::Combo(combo) => combo.key(key),
            Control::Radio(radio) => radio.key(key),
            Control::Tabs(tabs) => tabs.key(key),
            Control::Check(check) => check.key(key),
            Control::Text(text) => text.key(key, shift),
            Control::Scroll(area) => area.key(key, shift, control),
            Control::Split(split) => split.key(key, shift),
            Control::Progress(_) => ControlOutcome::Nothing,
            Control::Slider(slider) => slider.key(key),
            Control::Spin(spin) => spin.key(key, shift),
            Control::Toolbar(bar) => bar.key(key),
            Control::Status(_) => ControlOutcome::Nothing,
            Control::Date(date) => date.key(key, shift),
            Control::Colour(colour) => colour.key(key, shift),
        }
    }

    fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        match self {
            Control::Combo(combo) => combo.pointer(x, y, buttons),
            Control::Radio(radio) => radio.pointer(x, y, buttons),
            Control::Tabs(tabs) => tabs.pointer(x, y, buttons),
            Control::Check(check) => check.pointer(x, y, buttons),
            Control::Text(text) => text.pointer(x, y, buttons),
            Control::Scroll(area) => area.pointer(x, y, buttons),
            Control::Split(split) => split.pointer(x, y, buttons),
            Control::Progress(_) => ControlOutcome::Nothing,
            Control::Slider(slider) => slider.pointer(x, y, buttons),
            Control::Spin(spin) => spin.pointer(x, y, buttons),
            Control::Toolbar(bar) => bar.pointer(x, y, buttons),
            Control::Status(_) => ControlOutcome::Nothing,
            Control::Date(date) => date.pointer(x, y, buttons),
            Control::Colour(colour) => colour.pointer(x, y, buttons),
        }
    }

    fn wheel(&mut self, x: i32, y: i32, clicks: i32) -> ControlOutcome {
        match self {
            Control::Combo(combo) => combo.wheel(clicks),
            Control::Text(text) => text.wheel(clicks),
            Control::Scroll(area) => area.wheel(x, y, clicks),
            // A slider and a spin box under the pointer step: up more.
            Control::Slider(slider) => slider.key(if clicks > 0 { Key::Up } else { Key::Down }),
            Control::Spin(spin) => spin.key(if clicks > 0 { Key::Up } else { Key::Down }, false),
            // A calendar under the pointer turns its month: up the one
            // before, as a page scrolled up shows what came before.
            Control::Date(date) => date.key(if clicks > 0 { Key::PageUp } else { Key::PageDown }, false),
            Control::Colour(_) | Control::Radio(_) | Control::Tabs(_) | Control::Check(_) | Control::Split(_) | Control::Progress(_) | Control::Toolbar(_) | Control::Status(_) => ControlOutcome::Nothing,
        }
    }

    fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        match self {
            Control::Combo(combo) => combo.draw(surface, theme, focused, glyphs, format),
            Control::Radio(radio) => radio.draw(surface, theme, focused, glyphs, format),
            Control::Tabs(tabs) => tabs.draw(surface, theme, focused, glyphs, format),
            Control::Check(check) => check.draw(surface, theme, focused, glyphs, format),
            Control::Text(text) => text.draw(surface, theme, focused, glyphs, format),
            Control::Scroll(area) => area.draw(surface, theme, focused, glyphs, format),
            Control::Split(split) => split.draw(surface, theme, focused, glyphs, format),
            Control::Progress(bar) => bar.draw(surface, theme, glyphs, format),
            Control::Slider(slider) => slider.draw(surface, theme, focused, glyphs, format),
            Control::Spin(spin) => spin.draw(surface, theme, focused, glyphs, format),
            Control::Toolbar(bar) => bar.draw(surface, theme, focused, glyphs, format),
            Control::Status(bar) => bar.draw(surface, theme, glyphs, format),
            Control::Date(date) => date.draw(surface, theme, focused, glyphs, format),
            Control::Colour(colour) => colour.draw(surface, theme, focused, glyphs, format),
        }
    }

    /// What the screen reader says of it.
    pub fn spoken(&self) -> String {
        match self {
            Control::Combo(combo) => combo.spoken(),
            Control::Radio(radio) => radio.spoken(),
            Control::Tabs(tabs) => tabs.spoken(),
            Control::Check(check) => check.spoken(),
            Control::Text(text) => text.spoken(),
            Control::Scroll(area) => area.spoken(),
            Control::Split(split) => split.spoken(),
            Control::Progress(bar) => bar.spoken(),
            Control::Slider(slider) => slider.spoken(),
            Control::Spin(spin) => spin.spoken(),
            Control::Toolbar(bar) => bar.spoken(),
            Control::Status(bar) => bar.spoken(),
            Control::Date(date) => date.spoken(),
            Control::Colour(colour) => colour.spoken(),
        }
    }
}

/// `number` and then `suffix` written into `buffer` as text: no allocation
/// (a progress bar's per cent is drawn each frame). Cut if it does not
/// fit (24 bytes hold any i64 and a short suffix).
fn number_text<'a>(buffer: &'a mut [u8], number: i64, suffix: &[u8]) -> &'a str {
    let mut digits = [0u8; 20];
    let mut n = number.unsigned_abs();
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let minus: &[u8] = if number < 0 { b"-" } else { b"" };
    let mut length = 0;
    for &byte in minus.iter().chain(&digits[at..]).chain(suffix) {
        if length == buffer.len() {
            break;
        }
        buffer[length] = byte;
        length += 1;
    }
    // Only ASCII was written (a suffix is the caller's ASCII).
    core::str::from_utf8(&buffer[..length]).unwrap_or("")
}

/// A control's edge - 2 pixels in the accent's `focus` shade when it has
/// the focus, else 1 in the edge colour - filled over `r`; the face
/// inside it returned, for the control to fill.
fn edge_and_face(surface: &mut Surface, r: Rect, theme: &Theme, focused: bool) -> Rect {
    surface.fill(r, if focused { theme.focus } else { theme.button_edge });
    let width = if focused { 2 } else { 1 };
    Rect::new(r.x + width, r.y + width, r.width.saturating_sub(width as u32 * 2), r.height.saturating_sub(width as u32 * 2))
}

// ---- a menu --------------------------------------------------------------------

/// A menu (K118): entries in a box that opens at a place - under a
/// button, where the pointer was - over the window; Up and Down move,
/// Enter or a click chooses, Escape (or a press outside) closes it.
pub struct Menu {
    pub list: List,
}

impl Menu {
    /// `entries` in a box whose top-left corner is (x, y), as wide as
    /// `width`, kept inside `area`.
    pub fn new(area: Rect, x: i32, y: i32, width: u32, entries: &[&str]) -> Menu {
        let mut list = List::new(Rect::default());
        let height = list.row_height * entries.len() as u32;
        let x = x.min(area.x + area.width as i32 - width as i32).max(area.x);
        let y = y.min(area.y + area.height as i32 - height as i32).max(area.y);
        list.rect = Rect::new(x, y, width, height);
        list.set_items(entries.iter().map(|&e| String::from(e)).collect());
        Menu { list }
    }

    /// A key: Some(Some(n)) when entry n is chosen, Some(None) when the
    /// menu is closed (Escape), None while it stays open.
    pub fn key(&mut self, key: Key) -> Option<Option<usize>> {
        match key {
            Key::Char('\u{1b}') => Some(None),
            _ => match self.list.key(key) {
                ListOutcome::Activated(n) => Some(Some(n)),
                _ => None,
            },
        }
    }

    /// The pointer: a press on an entry chooses it, outside closes.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Option<Option<usize>> {
        if buttons & LEFT == 0 {
            return None;
        }
        if !self.list.rect.contains(x, y) {
            return Some(None);
        }
        let row = self.list.top() + ((y - self.list.rect.y) as u32 / self.list.row_height) as usize;
        (row < self.list.items().len()).then_some(Some(row))
    }

    /// What the screen reader says (toolkit 3.3): the lit entry, "menu
    /// item", its place.
    pub fn spoken(&self) -> String {
        let count = self.list.items().len();
        match self.list.selected() {
            Some(row) => alloc::format!("{}, menu item, {} of {}", self.list.items()[row], row + 1, count),
            None => String::from("menu"),
        }
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        let edge = Rect::new(self.list.rect.x - 1, self.list.rect.y - 1, self.list.rect.width + 2, self.list.rect.height + 2);
        surface.fill(edge, theme.focus);
        self.list.draw(surface, theme, true, glyphs, format);
    }
}

// ---- a dialog ------------------------------------------------------------------

/// A question in a box over a window: a message, and buttons in a row -
/// Enter chooses the one with the focus, Escape the last (the "no").
pub struct Dialog {
    pub rect: Rect,
    pub message: String,
    pub form: Form,
    /// The first button's widget: after the message, and the field if
    /// it asks for one.
    first_button: usize,
}

impl Dialog {
    /// `message` and `buttons`, in a box `width` wide in the middle of
    /// `area`.
    pub fn new(area: Rect, width: u32, message: &str, buttons: &[&'static str]) -> Dialog {
        Dialog::build(area, width, message, None, buttons)
    }

    /// A question with a line to type the answer in (K121): `text` in
    /// it to begin with, at most `max` characters. The field has the
    /// focus; Enter in it chooses the first button.
    pub fn asking(area: Rect, width: u32, message: &str, text: &str, max: usize, buttons: &[&'static str]) -> Dialog {
        Dialog::build(area, width, message, Some((text, max)), buttons)
    }

    fn build(area: Rect, width: u32, message: &str, field: Option<(&str, usize)>, buttons: &[&'static str]) -> Dialog {
        let row_height = text_height() + 8;
        let field_room = if field.is_some() { row_height + 8 } else { 0 };
        let height = 3 * text_height() + 64 + field_room;
        let rect = Rect::new(area.x + (area.width.saturating_sub(width) / 2) as i32, area.y + (area.height.saturating_sub(height) / 2) as i32, width, height);
        let inside = inset(rect, 12);
        let parts = match field {
            Some(_) => column(inside, &[Size::Fill(1), Size::Fixed(row_height), Size::Fixed(32)], 8),
            None => column(inside, &[Size::Fill(1), Size::Fixed(32)], 8),
        };
        let sizes: Vec<Size> = buttons.iter().map(|_| Size::Fixed(96)).collect();
        let mut widths = Vec::from([Size::Fill(1)]);
        widths.extend(sizes);
        let places = row(parts[parts.len() - 1], &widths, 8);
        let mut widgets = Vec::from([Widget::Label { rect: parts[0], text: String::from(message) }]);
        if let Some((text, max)) = field {
            let mut line = TextField::new(parts[1], max);
            line.set_text(text);
            widgets.push(Widget::Field(line));
        }
        let first_button = widgets.len();
        for (label, place) in buttons.iter().zip(&places[1..]) {
            widgets.push(Widget::Button(Button::new(*place, label.as_bytes())));
        }
        Dialog { rect, message: String::from(message), form: Form::new(widgets), first_button }
    }

    /// The answer typed, if it asks for one.
    pub fn answer(&self) -> Option<String> {
        self.form.field(1).filter(|_| self.first_button == 2).map(TextField::text)
    }

    /// A key: Some(n) when button n is chosen - Escape is the last;
    /// Enter in the field, the first.
    pub fn key(&mut self, key: Key, shift: bool) -> Option<usize> {
        if let Key::Char('\u{1b}') = key {
            return Some(self.cancel());
        }
        match self.form.key(key, shift) {
            FormEvent::Clicked(index) => Some(index - self.first_button),
            FormEvent::Submitted(_) => Some(0),
            _ => None,
        }
    }

    /// Escape: the last button's answer.
    pub fn cancel(&self) -> usize {
        self.form.widgets.len() - 1 - self.first_button
    }

    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Option<usize> {
        match self.form.pointer(x, y, buttons) {
            FormEvent::Clicked(index) => Some(index - self.first_button),
            _ => None,
        }
    }

    /// What the screen reader says (toolkit 3.3): "dialog", then the
    /// focus's words - the message (its label) and the button.
    pub fn spoken(&self) -> String {
        match self.form.spoken() {
            Some(said) => alloc::format!("dialog, {said}"),
            None => alloc::format!("dialog, {}", self.message),
        }
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.focus);
        surface.fill(inset(self.rect, 2), theme.panel);
        self.form.draw(surface, theme, glyphs, format);
    }
}

// ---- a menu bar ----------------------------------------------------------------

/// What a key or the pointer did to a menu bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BarOutcome {
    Nothing,
    /// A menu opened, closed, or moved: draw the bar and what was under
    /// the menu again.
    Redraw,
    /// Entry `entry` of menu `menu` was chosen; the menu is closed.
    Chosen { menu: usize, entry: usize },
}

/// A menu bar (K118): the menus' titles in a row along the top of a
/// window. A press on a title, or the key its program opens it with
/// (`open`, F10 by custom), opens its menu under it; Left and Right move
/// to the menu beside it, Up, Down and Enter choose in it, Escape (or a
/// press elsewhere) closes it.
pub struct MenuBar {
    pub rect: Rect,
    menus: Vec<(String, Vec<String>)>,
    /// The open menu: which, and its list.
    open: Option<(usize, Menu)>,
    /// Where the menus may go: the window.
    area: Rect,
}

impl MenuBar {
    /// `menus`, each a title and its entries, along `rect` (the bar,
    /// a row high), their menus kept inside `area`.
    pub fn new(rect: Rect, area: Rect, menus: &[(&str, &[&str])]) -> MenuBar {
        let menus = menus.iter().map(|(title, entries)| (String::from(*title), entries.iter().map(|&e| String::from(e)).collect())).collect();
        MenuBar { rect, menus, open: None, area }
    }

    /// The bar's height, for a program laying out its window.
    pub fn height() -> u32 {
        text_height() + 4
    }

    /// A menu added at the end (toolkit 3.3; libtaajui builds its bars
    /// so): its index.
    pub fn add_menu(&mut self, title: &str) -> usize {
        self.menus.push((String::from(title), Vec::new()));
        self.menus.len() - 1
    }

    /// An entry added at the end of menu `menu`: its index in the menu;
    /// None if there is no such menu.
    pub fn add_entry(&mut self, menu: usize, entry: &str) -> Option<usize> {
        let (_, entries) = self.menus.get_mut(menu)?;
        entries.push(String::from(entry));
        Some(entries.len() - 1)
    }

    /// The menus' titles, in order.
    pub fn titles(&self) -> impl Iterator<Item = &str> {
        self.menus.iter().map(|(title, _)| title.as_str())
    }

    /// Where the menus may go: the window resized.
    pub fn set_area(&mut self, area: Rect) {
        self.area = area;
    }

    /// What the screen reader says (toolkit 3.3): the open menu's title,
    /// "menu", and its lit entry; closed, "menu bar".
    pub fn spoken(&self) -> String {
        match &self.open {
            Some((index, menu)) => alloc::format!("{}, menu, {}", self.menus[*index].0, menu.spoken()),
            None => String::from("menu bar"),
        }
    }

    /// Where menu `index`'s title is: its characters and a cell each
    /// side.
    pub fn title_rect(&self, index: usize) -> Rect {
        let mut x = self.rect.x;
        for (n, (title, _)) in self.menus.iter().enumerate() {
            let width = (title.chars().count() as u32 + 2) * CELL_WIDTH;
            if n == index {
                return Rect::new(x, self.rect.y, width, self.rect.height);
            }
            x += width as i32;
        }
        Rect::new(x, self.rect.y, 0, self.rect.height)
    }

    /// The open menu's index, if one is.
    pub fn open_menu(&self) -> Option<usize> {
        self.open.as_ref().map(|(index, _)| *index)
    }

    /// The open menu's selected entry, if a menu is open.
    pub fn open_entry(&self) -> Option<usize> {
        self.open.as_ref().and_then(|(_, menu)| menu.list.selected())
    }

    /// The open menu's box, if one is: what to draw again when it closes.
    pub fn menu_rect(&self) -> Option<Rect> {
        self.open.as_ref().map(|(_, menu)| {
            let r = menu.list.rect;
            Rect::new(r.x - 1, r.y - 1, r.width + 2, r.height + 2)
        })
    }

    /// Opens menu `index` under its title (closing another).
    pub fn open(&mut self, index: usize) {
        let Some((_, entries)) = self.menus.get(index) else { return };
        let title = self.title_rect(index);
        let cells = entries.iter().map(|e| e.chars().count()).max().unwrap_or(0) as u32 + 2;
        let names: Vec<&str> = entries.iter().map(String::as_str).collect();
        let menu = Menu::new(self.area, title.x, title.y + title.height as i32 + 1, cells * CELL_WIDTH + 12, &names);
        self.open = Some((index, menu));
    }

    pub fn close(&mut self) {
        self.open = None;
    }

    /// A key, while a menu is open (a closed bar takes none).
    pub fn key(&mut self, key: Key) -> BarOutcome {
        let Some((index, menu)) = self.open.as_mut() else { return BarOutcome::Nothing };
        let index = *index;
        let count = self.menus.len();
        match key {
            Key::Left => self.open((index + count - 1) % count),
            Key::Right => self.open((index + 1) % count),
            _ => {
                return match menu.key(key) {
                    Some(Some(entry)) => {
                        self.open = None;
                        BarOutcome::Chosen { menu: index, entry }
                    }
                    Some(None) => {
                        self.open = None;
                        BarOutcome::Redraw
                    }
                    None => BarOutcome::Redraw,
                };
            }
        }
        BarOutcome::Redraw
    }

    /// The pointer: a press on a title opens its menu (or closes it, if
    /// it is the open one); with a menu open, a press in it chooses and
    /// one elsewhere closes it.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> BarOutcome {
        if buttons & LEFT == 0 {
            return BarOutcome::Nothing;
        }
        if self.rect.contains(x, y) {
            let title = (0..self.menus.len()).find(|&n| self.title_rect(n).contains(x, y));
            return match title {
                Some(n) if self.open_menu() == Some(n) => {
                    self.open = None;
                    BarOutcome::Redraw
                }
                Some(n) => {
                    self.open(n);
                    BarOutcome::Redraw
                }
                None if self.open.take().is_some() => BarOutcome::Redraw,
                None => BarOutcome::Nothing,
            };
        }
        let Some((index, menu)) = self.open.as_mut() else { return BarOutcome::Nothing };
        let index = *index;
        match menu.pointer(x, y, buttons) {
            Some(Some(entry)) => {
                self.open = None;
                BarOutcome::Chosen { menu: index, entry }
            }
            Some(None) => {
                self.open = None;
                BarOutcome::Redraw
            }
            None => BarOutcome::Nothing,
        }
    }

    /// The bar, and the open menu over what is under it.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.button);
        let y = self.rect.y + (self.rect.height.saturating_sub(text_height()) / 2) as i32;
        for (n, (title, _)) in self.menus.iter().enumerate() {
            let place = self.title_rect(n);
            let open = self.open_menu() == Some(n);
            if open {
                surface.fill(place, theme.title_focused);
            }
            let colour = if open { theme.title_text } else { theme.button_text };
            text_line(surface, place.x + CELL_WIDTH as i32, y, title, title.chars().count(), colour, glyphs, format);
        }
        if let Some((_, menu)) = &self.open {
            menu.draw(surface, theme, glyphs, format);
        }
    }
}

// ---- a tree ----------------------------------------------------------------------

/// A row of a tree: its text, how deep it is, and its children's
/// state.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Node {
    pub label: String,
    pub depth: u8,
    /// It may have children (a directory): it shows a + or a -.
    pub parent: bool,
    /// Its children show.
    pub expanded: bool,
    /// Its children have been given (`set_children`): until they are,
    /// opening it asks for them.
    pub loaded: bool,
}

/// What a key or the pointer did to a tree. Nodes are counted in the
/// tree's order (`nodes`), shown or not.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TreeOutcome {
    Nothing,
    /// Opened, closed, scrolled: draw it again.
    Redraw,
    Selected(usize),
    /// Enter, or a click on the selected row.
    Activated(usize),
    /// A node opened whose children are not yet known: its program
    /// gives them (`set_children`).
    Wanted(usize),
}

/// How far in a level of the tree is drawn.
pub const TREE_INDENT: u32 = 16;

/// A tree (K118): nodes under nodes, shown as a list whose rows are
/// indented by their depth, a parent's marked + (closed) or - (open).
/// Right opens the selected node (or goes to its first child), Left
/// closes it (or goes to its parent); a click on the marker opens or
/// closes. Children may come late: a program lists a directory when it
/// is opened.
pub struct Tree {
    pub list: List,
    nodes: Vec<Node>,
    /// The shown rows' nodes.
    shown: Vec<usize>,
}

impl Tree {
    pub fn new(rect: Rect) -> Tree {
        Tree { list: List::new(rect), nodes: Vec::new(), shown: Vec::new() }
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The top level's nodes: (label, parent).
    pub fn set_roots(&mut self, roots: &[(&str, bool)]) {
        self.nodes = roots.iter().map(|&(label, parent)| Node { label: String::from(label), depth: 0, parent, expanded: false, loaded: !parent }).collect();
        self.reshow(None);
        self.list.select_row(0);
    }

    /// Node `node`'s children (label, parent), in place of any it had;
    /// it is opened.
    pub fn set_children(&mut self, node: usize, children: &[(&str, bool)]) {
        let Some(depth) = self.nodes.get(node).map(|n| n.depth) else { return };
        let end = self.subtree_end(node);
        let new: Vec<Node> = children.iter().map(|&(label, parent)| Node { label: String::from(label), depth: depth.saturating_add(1), parent, expanded: false, loaded: !parent }).collect();
        self.nodes.splice(node + 1..end, new);
        let at = &mut self.nodes[node];
        at.loaded = true;
        at.expanded = true;
        at.parent = true;
        self.reshow(Some(node));
    }

    /// The node after `node`'s descendants.
    fn subtree_end(&self, node: usize) -> usize {
        let depth = self.nodes[node].depth;
        (node + 1..self.nodes.len()).find(|&n| self.nodes[n].depth <= depth).unwrap_or(self.nodes.len())
    }

    /// The selected node, if any.
    pub fn selected(&self) -> Option<usize> {
        self.list.selected().and_then(|row| self.shown.get(row).copied())
    }

    /// A node's path from the top: its ancestors' labels and its own.
    pub fn path(&self, node: usize) -> Vec<&str> {
        let mut path = Vec::new();
        let mut depth = u8::MAX;
        for n in (0..=node.min(self.nodes.len().saturating_sub(1))).rev() {
            if self.nodes[n].depth < depth {
                depth = self.nodes[n].depth;
                path.push(self.nodes[n].label.as_str());
            }
        }
        path.reverse();
        path
    }

    /// The rows again, after a node opened or closed; `keep` (a node)
    /// stays selected.
    fn reshow(&mut self, keep: Option<usize>) {
        let keep = keep.or_else(|| self.selected());
        self.shown.clear();
        let mut hidden_below: Option<u8> = None;
        for (n, node) in self.nodes.iter().enumerate() {
            if let Some(depth) = hidden_below {
                if node.depth > depth {
                    continue;
                }
                hidden_below = None;
            }
            self.shown.push(n);
            if node.parent && !node.expanded {
                hidden_below = Some(node.depth);
            }
        }
        let items = self
            .shown
            .iter()
            .map(|&n| {
                let node = &self.nodes[n];
                let marker = if !node.parent { "  " } else if node.expanded { "- " } else { "+ " };
                let mut text = String::from(marker);
                text.push_str(&node.label);
                text
            })
            .collect();
        let indents = self.shown.iter().map(|&n| u32::from(self.nodes[n].depth) * TREE_INDENT).collect();
        let top = self.list.top();
        self.list.set_items(items);
        self.list.set_indents(indents);
        // Back where it was, then the kept node in sight.
        self.list.top = top.min(self.list.top_max());
        if let Some(row) = keep.and_then(|k| self.shown.iter().position(|&n| n == k)) {
            self.list.select_row(row);
        }
    }

    /// Opens node `node`: its children show, or are asked for.
    pub fn expand(&mut self, node: usize) -> TreeOutcome {
        let Some(at) = self.nodes.get_mut(node) else { return TreeOutcome::Nothing };
        if !at.parent || at.expanded {
            return TreeOutcome::Nothing;
        }
        if !at.loaded {
            return TreeOutcome::Wanted(node);
        }
        at.expanded = true;
        self.reshow(Some(node));
        TreeOutcome::Redraw
    }

    /// Closes node `node`: its children hide.
    pub fn collapse(&mut self, node: usize) -> TreeOutcome {
        let Some(at) = self.nodes.get_mut(node) else { return TreeOutcome::Nothing };
        if !at.expanded {
            return TreeOutcome::Nothing;
        }
        at.expanded = false;
        self.reshow(Some(node));
        TreeOutcome::Redraw
    }

    fn parent_of(&self, node: usize) -> Option<usize> {
        let depth = self.nodes[node].depth;
        (0..node).rev().find(|&n| self.nodes[n].depth < depth)
    }

    fn select_node(&mut self, node: usize) -> TreeOutcome {
        match self.shown.iter().position(|&n| n == node) {
            Some(row) => {
                self.list.select_row(row);
                TreeOutcome::Selected(node)
            }
            None => TreeOutcome::Nothing,
        }
    }

    pub fn key(&mut self, key: Key) -> TreeOutcome {
        let Some(node) = self.selected() else { return TreeOutcome::Nothing };
        match key {
            Key::Right => {
                let at = &self.nodes[node];
                if at.parent && at.expanded {
                    // Open already: to its first child.
                    match self.nodes.get(node + 1).filter(|n| n.depth > at.depth) {
                        Some(_) => self.select_node(node + 1),
                        None => TreeOutcome::Nothing,
                    }
                } else {
                    self.expand(node)
                }
            }
            Key::Left => {
                if self.nodes[node].expanded {
                    self.collapse(node)
                } else {
                    match self.parent_of(node) {
                        Some(parent) => self.select_node(parent),
                        None => TreeOutcome::Nothing,
                    }
                }
            }
            _ => {
                let outcome = self.list.key(key);
                self.from_list(outcome)
            }
        }
    }

    pub fn wheel(&mut self, clicks: i32) -> TreeOutcome {
        let outcome = self.list.wheel(clicks);
        self.from_list(outcome)
    }

    /// The pointer: a press on a parent's marker opens or closes it;
    /// elsewhere, as a list's.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> TreeOutcome {
        let pressed = buttons & LEFT != 0 && self.list.buttons & LEFT == 0;
        if pressed && self.list.rect.contains(x, y) && self.list.scroll_bar().is_none_or(|(track, _)| !track.contains(x, y)) {
            let row = self.list.top() + ((y - self.list.rect.y) as u32 / self.list.row_height) as usize;
            if let Some(&node) = self.shown.get(row) {
                let marker = self.list.rect.x + 6 + (u32::from(self.nodes[node].depth) * TREE_INDENT) as i32;
                if self.nodes[node].parent && (marker..marker + 2 * CELL_WIDTH as i32).contains(&x) {
                    self.list.buttons = buttons;
                    self.list.select_row(row);
                    return if self.nodes[node].expanded { self.collapse(node) } else { self.expand(node) };
                }
            }
        }
        let outcome = self.list.pointer(x, y, buttons);
        self.from_list(outcome)
    }

    fn from_list(&self, outcome: ListOutcome) -> TreeOutcome {
        match outcome {
            ListOutcome::Nothing => TreeOutcome::Nothing,
            ListOutcome::Scrolled => TreeOutcome::Redraw,
            ListOutcome::Selected(row) => TreeOutcome::Selected(self.shown[row]),
            ListOutcome::Activated(row) => TreeOutcome::Activated(self.shown[row]),
        }
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        self.list.draw(surface, theme, focused, glyphs, format);
    }
}

/// A grid of cells (toolkit 1.2, desktop-9): `columns` x `rows` of text,
/// each cell the same size, one of them selected - a calendar's days, a
/// palette, a board. Not one of a `Form`'s widgets (a new `Widget`
/// would change the stable enum): the program draws it beside its form
/// (`App::draw_with`) and gives it the keys and clicks the form does
/// not take. A cell may be empty (nothing to select) or marked (drawn
/// framed: today, the current one).
pub struct Grid {
    pub rect: Rect,
    columns: usize,
    rows: usize,
    cells: Vec<String>,
    selected: Option<usize>,
    marked: Option<usize>,
}

/// What a key or a click did to a `Grid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridOutcome {
    Nothing,
    /// The selection moved to this cell: draw it again.
    Selected(usize),
    /// Enter, or a click on the selected cell.
    Activated(usize),
    /// An arrow off its edge: the program may turn a page (the calendar
    /// goes to the next month), -1 for before, 1 for after.
    Beyond(i8),
}

impl Grid {
    pub fn new(rect: Rect, columns: usize, rows: usize) -> Grid {
        let mut cells = Vec::new();
        cells.resize(columns * rows, String::new());
        Grid { rect, columns: columns.max(1), rows: rows.max(1), cells, selected: None, marked: None }
    }

    pub fn columns(&self) -> usize {
        self.columns
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Cell `index`'s text (row by row, from the top left).
    pub fn set(&mut self, index: usize, text: &str) {
        if let Some(cell) = self.cells.get_mut(index) {
            cell.clear();
            cell.push_str(text);
        }
    }

    pub fn cell(&self, index: usize) -> &str {
        self.cells.get(index).map_or("", String::as_str)
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Selects `index`, if that cell has text; None selects nothing.
    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index.filter(|&n| !self.cell(n).is_empty());
    }

    pub fn mark(&mut self, index: Option<usize>) {
        self.marked = index;
    }

    /// Cell `index`'s rectangle.
    pub fn cell_rect(&self, index: usize) -> Rect {
        let (w, h) = (self.rect.width / self.columns as u32, self.rect.height / self.rows as u32);
        let (column, row) = ((index % self.columns) as u32, (index / self.columns) as u32);
        Rect::new(self.rect.x + (column * w) as i32, self.rect.y + (row * h) as i32, w, h)
    }

    /// The arrows move the selection over the cells with text, Home and
    /// End to the first and last; Enter activates. Off the edge: Beyond.
    pub fn key(&mut self, key: Key) -> GridOutcome {
        let filled = |n: usize| !self.cell(n).is_empty();
        let first = (0..self.cells.len()).find(|&n| filled(n));
        let last = (0..self.cells.len()).rev().find(|&n| filled(n));
        let Some(at) = self.selected.or(first) else { return GridOutcome::Nothing };
        let step: isize = match key {
            Key::Enter => return GridOutcome::Activated(at),
            Key::Left => -1,
            Key::Right => 1,
            Key::Up => -(self.columns as isize),
            Key::Down => self.columns as isize,
            Key::Home => return self.moved(first),
            Key::End => return self.moved(last),
            _ => return GridOutcome::Nothing,
        };
        if self.selected.is_none() {
            return self.moved(Some(at));
        }
        let to = at as isize + step;
        if to < 0 || to as usize >= self.cells.len() || !filled(to as usize) {
            return GridOutcome::Beyond(if step < 0 { -1 } else { 1 });
        }
        self.moved(Some(to as usize))
    }

    fn moved(&mut self, to: Option<usize>) -> GridOutcome {
        match to {
            Some(n) => {
                self.selected = Some(n);
                GridOutcome::Selected(n)
            }
            None => GridOutcome::Nothing,
        }
    }

    /// A press of the left button (bit 0 of `buttons`) on a cell with
    /// text selects it; on the selected one, activates it.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> GridOutcome {
        if buttons & 1 == 0 || !self.rect.contains(x, y) {
            return GridOutcome::Nothing;
        }
        let Some(n) = (0..self.cells.len()).find(|&n| self.cell_rect(n).contains(x, y)) else { return GridOutcome::Nothing };
        if self.cell(n).is_empty() {
            return GridOutcome::Nothing;
        }
        if self.selected == Some(n) {
            return GridOutcome::Activated(n);
        }
        self.moved(Some(n))
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.panel);
        for (n, text) in self.cells.iter().enumerate() {
            let r = self.cell_rect(n);
            let selected = self.selected == Some(n);
            if selected {
                surface.fill(inset(r, 1), if focused { theme.title_focused } else { theme.selection_unfocused });
            }
            if self.marked == Some(n) {
                for edge in [Rect::new(r.x, r.y, r.width, 1), Rect::new(r.x, r.y + r.height as i32 - 1, r.width, 1), Rect::new(r.x, r.y, 1, r.height), Rect::new(r.x + r.width as i32 - 1, r.y, 1, r.height)] {
                    surface.fill(edge, theme.button_edge);
                }
            }
            let cells = (r.width.saturating_sub(4) / CELL_WIDTH) as usize;
            let width = text.chars().count().min(cells) as u32 * CELL_WIDTH;
            let x = r.x + (r.width.saturating_sub(width) / 2) as i32;
            let y = r.y + (r.height.saturating_sub(text_height()) / 2) as i32;
            text_line(surface, x, y, text, cells, if selected { theme.title_text } else { theme.text }, glyphs, format);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_s_spacing_tightens_to_fit_its_rows_and_never_more_than_it_must() {
        // The Settings window: 13 rows of buttons (at least 24 high) and
        // its 24-pixel status line, 14 rows in all.
        let fit = |height| spacing_to_fit(height, 14, 13, 24, 24);
        assert_eq!(fit(643), (16, 12), "room: as before");
        assert_eq!(fit(536), (16, 12), "800x600: rows of 24");
        assert_eq!(fit(480), (12, 8));
        assert_eq!(fit(416), (8, 4), "640x480");
        // desktop-basics-1's Desktop row: 14 and the status line.
        let fit15 = |height| spacing_to_fit(height, 15, 14, 24, 24);
        assert_eq!(fit15(688), (16, 12), "1024x768: as roomy as before");
        assert_eq!(fit15(536), (12, 8), "800x600");
        assert_eq!(fit15(416), (4, 2), "640x480: the tightest, still fits");
        for (rows_of, height) in [(13, 643), (13, 536), (13, 416), (14, 688), (14, 536), (14, 416)] {
            let (margin, gap) = spacing_to_fit(height, rows_of + 1, rows_of, 24, 24);
            let sizes: Vec<Size> = [Size::Fill(1)].repeat(rows_of as usize).into_iter().chain([Size::Fixed(24)]).collect();
            let rows = column(inset(Rect::new(0, 0, 520, height), margin), &sizes, gap);
            assert!(rows[..rows_of as usize].iter().all(|r| r.height >= 24), "{height}: {rows:?}");
            let last = rows[rows_of as usize];
            assert!(last.y as u32 + last.height <= height, "{height}: inside");
        }
        // Too short for any: the tightest.
        assert_eq!(fit(100), (4, 2));
        // Huge counts and sizes: no overflow, the tightest; a huge
        // height: the roomiest.
        assert_eq!(spacing_to_fit(1000, u32::MAX, u32::MAX, u32::MAX, u32::MAX), (4, 2));
        assert_eq!(spacing_to_fit(1000, 3, u32::MAX, 0, 2), (4, 2));
        assert_eq!(spacing_to_fit(1000, 3, 1 << 16, 0, 1 << 16), (4, 2), "a product past u32 is not small");
        assert_eq!(spacing_to_fit(1000, (1 << 30) + 1, 0, 0, 0), (4, 2), "nor a gap times rows");
        assert_eq!(spacing_to_fit(u32::MAX, 14, 13, 24, 24), (16, 12));
        assert_eq!(spacing_to_fit(u32::MAX - 1, u32::MAX, 0, 0, 0), (4, 2));
        // Exactly at a step's edge.
        let need = 2 * 16 + 12 * 13 + 24 + 24 * 13;
        assert_eq!(fit(need), (16, 12));
        assert_eq!(fit(need - 1), (12, 8));
    }
    use alloc::vec;

    fn theme() -> Theme {
        Theme::new(Format::XRGB8888)
    }

    #[test]
    fn the_focused_widget_is_said_with_its_row() {
        let r = Rect::new(0, 0, 10, 10);
        let mut form = Form::new(vec![
            Widget::Label { rect: r, text: "High contrast".into() },
            Widget::Button(Button::new(r, b"off")),
            Widget::Button(Button::new(r, b"on")),
            Widget::Field(TextField::new(r, 20)),
        ]);
        assert_eq!(form.spoken().as_deref(), Some("High contrast, off, button"));
        form.move_focus(false);
        assert_eq!(form.spoken().as_deref(), Some("High contrast, on, button"), "the row's name before each of its buttons");
        form.move_focus(false);
        if let Some(field) = form.field_mut(3) {
            field.set_text("abc");
        }
        assert_eq!(form.spoken().as_deref(), Some("High contrast, abc, edit"));
        let mut list = List::new(r);
        list.set_items(vec!["one".into(), "two".into()]);
        list.select_row(1);
        let form = Form::new(vec![Widget::List(list)]);
        assert_eq!(form.spoken().as_deref(), Some("two, 2 of 2"), "no label before it: none said");
        assert_eq!(Form::new(vec![Widget::Label { rect: r, text: "x".into() }]).spoken(), None, "nothing focusable");
    }

    /// A form with a label, a drop-down added before the field (so named
    /// by the label), the field and a button (widgets-1).
    fn with_combo() -> (Form, usize) {
        let mut form = Form::new(vec![
            Widget::Label { rect: Rect::new(0, 0, 80, 20), text: "Colour".into() },
            Widget::Field(TextField::new(Rect::new(0, 30, 100, 24), 20)),
            Widget::Button(Button::new(Rect::new(0, 200, 60, 28), b"OK")),
        ]);
        let combo = form.add_before(Control::Combo(ComboBox::new(Rect::new(0, 60, 120, 28), &["red", "green", "blue"])), 1);
        (form, combo)
    }

    #[test]
    fn a_control_has_an_index_of_its_own_and_its_place_in_the_tab_order() {
        let (mut form, combo) = with_combo();
        assert_eq!(combo, CONTROL_BASE);
        assert_eq!(form.focus(), Some(1), "the first widget that takes it, as before");
        form.move_focus(false);
        assert_eq!(form.focus(), Some(2));
        form.move_focus(false);
        assert_eq!(form.focus(), Some(combo), "round, to just before the field it was added before");
        assert_eq!(form.spoken().as_deref(), Some("Colour, red, combo box, 1 of 3"));
        form.move_focus(false);
        assert_eq!(form.focus(), Some(1));
        form.move_focus(true);
        assert_eq!(form.focus(), Some(combo));
        // One added at the end, after the button.
        let last = form.add(Control::Combo(ComboBox::new(Rect::new(0, 240, 120, 28), &["a"])));
        assert_eq!(last, CONTROL_BASE + 1);
        form.set_focus(2);
        form.move_focus(false);
        assert_eq!(form.focus(), Some(last));
        assert_eq!(form.spoken().as_deref(), Some("a, combo box, 1 of 1"), "no label just before the end: the field and button come between");
        form.set_focus(combo);
        assert_eq!(form.focus(), Some(combo));
        form.set_focus(CONTROL_BASE + 7);
        assert_eq!(form.focus(), Some(combo), "no such control: unchanged");
        assert!(form.control(CONTROL_BASE + 7).is_none());
        assert!(form.control(0).is_none(), "a widget's index is no control's");
        assert!(matches!(form.control(combo), Some(Control::Combo(_))));
        assert_eq!(form.control(combo).map(Control::rect), Some(Rect::new(0, 60, 120, 28)));
        assert_eq!(form.control(combo).map(Control::spoken).as_deref(), Some("red, combo box, 1 of 3"));
        // Its events are the form's own.
        assert_eq!(form.key(Key::Down, false), FormEvent::Selected(combo, 1));
        assert_eq!(form.key(Key::Enter, false), FormEvent::Redraw);
        assert_eq!(form.popup(), Some(OpenList { control: combo, anchor: Rect::new(0, 60, 120, 28), rect: Rect::new(0, 88, 120, 3 * (text_height() + 8) + 2) }));
        assert_eq!(form.key(Key::Down, false), FormEvent::Redraw);
        assert_eq!(form.key(Key::Enter, false), FormEvent::Selected(combo, 2));
        assert_eq!(form.popup(), None);
    }

    #[test]
    fn an_open_list_has_the_pointer_to_itself_and_escape_or_tab_closes_it() {
        let (mut form, combo) = with_combo();
        // A press on the drop-down focuses and opens it.
        assert_eq!(form.pointer(10, 70, LEFT), FormEvent::Redraw);
        form.pointer(10, 70, 0);
        assert_eq!(form.focus(), Some(combo));
        let open = form.popup().expect("open");
        // The OK button lies under the list's second row: a press there is
        // the list's - the row chosen - and no click of the button.
        let row_y = open.rect.y + 1 + (text_height() + 8) as i32 + 3;
        form.widgets[2] = Widget::Button(Button::new(Rect::new(0, row_y - 5, 60, 28), b"OK"));
        assert!(open.rect.contains(10, row_y));
        assert_eq!(form.pointer(10, row_y, LEFT), FormEvent::Selected(combo, 1));
        assert_eq!(form.pointer(10, row_y, 0), FormEvent::Nothing, "no click of the button under it");
        assert_eq!(form.focus(), Some(combo), "the focus stayed");
        // Open again, a press on the field outside it: it only closes
        // the list, and the field does not take the focus.
        form.key(Key::Enter, false);
        assert_eq!(form.pointer(10, 35, LEFT), FormEvent::Redraw);
        form.pointer(10, 35, 0);
        assert!(form.popup().is_none());
        assert_eq!(form.focus(), Some(combo));
        // Escape closes it; with nothing open, Escape is the program's.
        form.key(Key::Enter, false);
        assert_eq!(form.escape(), FormEvent::Redraw);
        assert_eq!(form.escape(), FormEvent::Nothing);
        // Tab closes it and moves on.
        form.key(Key::Enter, false);
        assert_eq!(form.key(Key::Tab, false), FormEvent::Redraw);
        assert!(form.popup().is_none());
        assert_eq!(form.focus(), Some(1));
        // Ended through a shared borrow (taaj::app's, at a draw).
        form.set_focus(combo);
        form.key(Key::Enter, false);
        assert!(form.end_list());
        assert!(!form.end_list());
        // The wheel: closed, nothing; open, three rows have nothing to
        // scroll; a long list scrolls.
        form.end_list();
        assert_eq!(form.wheel(5, 70, 1), FormEvent::Nothing);
        form.key(Key::Enter, false);
        assert_eq!(form.wheel(5, 70, 1), FormEvent::Nothing, "three rows: nothing to scroll");
        let many: Vec<String> = (0..20).map(|n| alloc::format!("item {n}")).collect();
        let mut long = Form::new(Vec::new());
        let index = long.add(Control::Combo(ComboBox::new(Rect::new(0, 0, 120, 28), &many.iter().map(String::as_str).collect::<Vec<_>>())));
        long.set_focus(index);
        long.key(Key::Enter, false);
        assert!(long.popup().is_some());
        assert_eq!(long.wheel(5, 100, -1), FormEvent::Redraw, "scrolled down");
        // The program moving the focus closes it.
        long.add(Control::Combo(ComboBox::new(Rect::new(0, 300, 120, 28), &["x"])));
        long.set_focus(index + 1);
        assert!(long.popup().is_none(), "set_focus elsewhere closes the list");
        // set_page with no Tabs control: nothing hidden.
        form.set_page(1, combo, 0);
        assert_eq!(form.tooltips().count(), 0);
        form.set_focus(1);
        assert_eq!(form.focus(), Some(1), "not hidden by a set_page to no tabs");
    }

    #[test]
    fn the_list_is_drawn_only_where_it_is_asked() {
        let (mut form, combo) = with_combo();
        let theme = theme();
        let (w, h) = (200u32, 260u32);
        let mut pixels = vec![0u32; (w * h) as usize];
        form.set_focus(combo);
        form.key(Key::Enter, false);
        let open = form.popup().unwrap();
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        form.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
        let at = |pixels: &[u32], x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
        assert_ne!(at(&pixels, open.rect.x, open.rect.y + open.rect.height as i32 - 1), theme.border, "draw leaves the list out");
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        form.draw_popup(&mut surface, &theme, &mut None, &Format::XRGB8888, None);
        assert_eq!(at(&pixels, open.rect.x, open.rect.y + open.rect.height as i32 - 1), theme.border, "over the window, where popup says");
        assert_eq!(at(&pixels, 0, 60), theme.focus, "the drop-down's ring: it has the focus");
    }

    #[test]
    fn tabs_show_their_pages_and_ctrl_turns_them() {
        // Tabs over two pages: a field on the first, radio buttons on the
        // second; a button on no page, below.
        let mut form = Form::new(vec![
            Widget::Field(TextField::new(Rect::new(0, 40, 100, 24), 20)),
            Widget::Button(Button::new(Rect::new(0, 200, 60, 28), b"OK")),
        ]);
        let tabs = form.add_before(Control::Tabs(Tabs::new(Rect::new(0, 0, 300, Tabs::height()), &["Text", "Size"])), 0);
        let radio = form.add_before(Control::Radio(RadioGroup::new(Rect::new(0, 40, 200, 80), &["Small", "Large"], true)), 1);
        form.set_page(0, tabs, 0);
        form.set_page(radio, tabs, 1);
        form.set_tooltip(radio, "How big");
        assert_eq!(form.focus(), Some(0));
        // The Tab order: tabs, the field (page 0), the button; the radio
        // buttons hidden.
        form.move_focus(false);
        assert_eq!(form.focus(), Some(1));
        form.move_focus(false);
        assert_eq!(form.focus(), Some(tabs));
        assert_eq!(form.spoken().as_deref(), Some("Text, tab, selected, 1 of 2"));
        form.move_focus(false);
        assert_eq!(form.focus(), Some(0));
        assert_eq!(form.tooltips().count(), 0, "the radio buttons' tooltip hidden with them");
        // Ctrl+Tab from the field: page 1; the field hidden, the focus goes
        // to the tabs.
        assert_eq!(form.key_with(Key::Tab, false, true), FormEvent::Selected(tabs, 1));
        assert_eq!(form.focus(), Some(tabs));
        assert_eq!(form.tooltips().count(), 1);
        form.move_focus(false);
        assert_eq!(form.focus(), Some(radio), "now on the Tab order");
        assert_eq!(form.key(Key::Down, false), FormEvent::Selected(radio, 1));
        assert_eq!(form.spoken().as_deref(), Some("Large, radio button, checked, 2 of 2"));
        // Ctrl+Page Up from the radio buttons (on a page): back to page 0.
        assert_eq!(form.key_with(Key::PageUp, false, true), FormEvent::Selected(tabs, 0));
        assert_eq!(form.focus(), Some(tabs));
        // Ctrl+Shift+Tab: round to the last; Ctrl+Page Down: round again.
        assert_eq!(form.key_with(Key::Tab, true, true), FormEvent::Selected(tabs, 1));
        assert_eq!(form.key_with(Key::PageDown, false, true), FormEvent::Selected(tabs, 0));
        // From the button, on no page: the form's first tabs.
        form.set_focus(1);
        assert_eq!(form.key_with(Key::PageDown, false, true), FormEvent::Selected(tabs, 1));
        assert_eq!(form.focus(), Some(1), "the button shows still");
        // Ctrl with another key, and Ctrl+Tab with no tabs: as before.
        let mut plain = Form::new(vec![Widget::Field(TextField::new(Rect::new(0, 0, 100, 24), 20))]);
        assert_eq!(plain.key_with(Key::Tab, false, true), FormEvent::Redraw, "as Tab, with no tabs");
        assert_eq!(plain.key_with(Key::PageDown, false, true), FormEvent::Nothing, "as Page Down, to the field");
        assert_eq!(plain.key_with(Key::Char('a'), false, true), FormEvent::Changed(0));
        // A press on a title shows its page; hidden widgets take no press.
        form.set_focus(tabs);
        let first = match form.control(tabs) {
            Some(Control::Tabs(t)) => t.tab_rect(0).unwrap(),
            _ => unreachable!(),
        };
        assert_eq!(form.pointer(first.x + 2, first.y + 5, LEFT), FormEvent::Selected(tabs, 0));
        form.pointer(0, 0, 0);
        assert_eq!(form.pointer(5, 70, LEFT), FormEvent::Nothing, "the radio buttons, hidden, are not pressed");
        form.pointer(0, 0, 0);
        // Drawn: only the shown page's.
        let theme = theme();
        let (w, h) = (300u32, 240u32);
        let mut pixels = vec![0u32; (w * h) as usize];
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        form.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
        assert_eq!(pixels[(40 * w) as usize], theme.button_edge, "the field's edge on page 0");
        let mut pixels = vec![0u32; (w * h) as usize];
        form.key_with(Key::Tab, false, true);
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        form.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
        assert_eq!(pixels[(40 * w) as usize], theme.panel, "page 1 drawn: the radio buttons' panel, not the field's edge");
    }

    #[test]
    fn tabs_in_tabs_give_the_focus_to_the_outer_ones() {
        // Outer tabs; inner tabs on its page 0; a field on the inner page
        // 0; a label on the outer page 1, a label and radio buttons after.
        let mut form = Form::new(vec![
            Widget::Field(TextField::new(Rect::new(0, 80, 100, 24), 20)),
            Widget::Label { rect: Rect::new(0, 40, 100, 20), text: String::from("Hidden") },
        ]);
        let outer = form.add(Control::Tabs(Tabs::new(Rect::new(0, 0, 300, Tabs::height()), &["A", "B"])));
        let inner = form.add(Control::Tabs(Tabs::new(Rect::new(0, 40, 300, Tabs::height()), &["C", "D"])));
        let radio = form.add(Control::Radio(RadioGroup::new(Rect::new(0, 120, 200, 60), &["x", "y"], true)));
        form.set_page(inner, outer, 0);
        form.set_page(0, inner, 0);
        form.set_page(1, outer, 1);
        form.set_focus(0);
        assert_eq!(form.turn_page(true), Some(FormEvent::Selected(inner, 1)), "the inner tabs, the field's own");
        assert_eq!(form.focus(), Some(inner));
        form.control_mut(inner).map(|c| c.turn(false));
        form.set_focus(0);
        form.control_mut(outer).map(|c| c.turn(true));
        form.set_page(1, outer, 1);
        assert_eq!(form.focus(), Some(outer), "past the hidden inner tabs, to the outer");
        // The label on the page shown names the radio buttons; hidden, not.
        form.set_focus(radio);
        assert_eq!(form.spoken().as_deref(), Some("Hidden, x, radio button, checked, 1 of 2"));
        form.control_mut(outer).map(|c| c.turn(true));
        assert_eq!(form.spoken().as_deref(), Some("x, radio button, checked, 1 of 2"));
    }

    #[test]
    fn tooltips_are_listed_for_what_shows() {
        let (mut form, combo) = with_combo();
        assert_eq!(form.tooltips().count(), 0);
        form.set_tooltip(1, "Your name");
        form.set_tooltip(combo, "A colour");
        form.set_tooltip(combo, "The colour");
        let tips: Vec<Tip> = form.tooltips().collect();
        assert_eq!(tips, vec![Tip { index: 1, anchor: Rect::new(0, 30, 100, 24), text: "Your name" }, Tip { index: combo, anchor: Rect::new(0, 60, 120, 28), text: "The colour" }]);
        form.set_tooltip(1, "");
        assert_eq!(form.tooltips().count(), 1);
        form.set_tooltip(99, "no such widget");
        assert_eq!(form.tooltips().count(), 1, "nothing there: nothing listed");
    }

    #[test]
    fn rows_and_columns_share_what_is_left() {
        let area = Rect::new(10, 20, 300, 100);
        let parts = row(area, &[Size::Fixed(50), Size::Fill(1), Size::Fill(2)], 10);
        // 300 - 50 - 20 of gaps = 230: 76 and 154 (the last takes the rest).
        assert_eq!(parts, vec![Rect::new(10, 20, 50, 100), Rect::new(70, 20, 76, 100), Rect::new(156, 20, 154, 100)]);
        let parts = column(area, &[Size::Fixed(30), Size::Fill(1)], 0);
        assert_eq!(parts, vec![Rect::new(10, 20, 300, 30), Rect::new(10, 50, 300, 70)]);
        // Too small: the shares get nothing, nothing overflows.
        assert_eq!(column(Rect::new(0, 0, 10, 10), &[Size::Fixed(30), Size::Fill(1)], 4)[1].height, 0);
        assert_eq!(row(Rect::new(0, 0, 100, 10), &[Size::Fixed(40), Size::Fixed(40)], 0)[1].x, 40);
        assert_eq!(inset(Rect::new(0, 0, 10, 10), 6), Rect::new(6, 6, 0, 0));
    }

    #[test]
    fn a_field_types_selects_and_scrolls() {
        // 8 cells: (8 * 12 + 8) wide.
        let mut f = TextField::new(Rect::new(0, 0, 104, 24), 20);
        for c in "hello".chars() {
            assert_eq!(f.key(Key::Char(c), false), FieldOutcome::Changed);
        }
        assert_eq!((f.text().as_str(), f.cursor()), ("hello", 5));
        f.key(Key::Home, false);
        f.key(Key::Right, true);
        f.key(Key::Right, true);
        assert_eq!(f.selection(), Some((0, 2)));
        f.key(Key::Char('J'), false);
        assert_eq!(f.text(), "Jllo", "typed over the selection");
        assert_eq!(f.key(Key::Backspace, false), FieldOutcome::Changed);
        assert_eq!(f.key(Key::Delete, false), FieldOutcome::Changed);
        assert_eq!(f.text(), "lo");
        f.key(Key::End, false);
        assert_eq!(f.key(Key::Delete, false), FieldOutcome::Nothing);
        assert_eq!(f.key(Key::Enter, false), FieldOutcome::Submitted);
        assert_eq!(f.key(Key::Up, false), FieldOutcome::Nothing);
        // Past what shows: it scrolls; past `max`: refused.
        f.set_text("abcdefghijklmnopqrstuvwxyz");
        assert_eq!(f.text().len(), 20);
        assert_eq!(f.key(Key::Char('!'), false), FieldOutcome::Nothing);
        assert_eq!(f.left, 13, "the cursor after the 20th, in the last of 8 cells");
        // Select all and delete; a click puts the cursor.
        f.key(Key::Control(b'a'), false);
        f.key(Key::Backspace, false);
        assert_eq!(f.text(), "");
        assert_eq!(f.key(Key::Backspace, false), FieldOutcome::Nothing);
        f.set_text("abc");
        f.click(4 + 12 + 8);
        assert_eq!(f.cursor(), 2, "the right half of b: nearest is between b and c");
        f.click(4 + 12 + 4);
        assert_eq!(f.cursor(), 1, "its left half: between a and b");
        f.click(-50);
        assert_eq!(f.cursor(), 0);
        // A key with the selection that is not a move drops it.
        f.key(Key::End, true);
        f.key(Key::Left, false);
        assert_eq!(f.selection(), None);
    }

    fn list_of(n: usize) -> List {
        // 5 rows show: 120 high, 24 a row.
        let mut list = List::new(Rect::new(0, 0, 200, 120));
        list.set_items((0..n).map(|i| alloc::format!("item {i}")).collect());
        list
    }

    #[test]
    fn a_list_selects_scrolls_and_activates() {
        let mut l = list_of(20);
        assert_eq!(l.visible(), 5);
        assert_eq!(l.selected(), Some(0));
        assert_eq!(l.key(Key::Down), ListOutcome::Selected(1));
        assert_eq!(l.key(Key::PageDown), ListOutcome::Selected(5));
        assert_eq!(l.top(), 1, "scrolled to keep it in sight");
        assert_eq!(l.key(Key::End), ListOutcome::Selected(19));
        assert_eq!(l.top(), 15);
        assert_eq!(l.key(Key::Home), ListOutcome::Selected(0));
        assert_eq!(l.key(Key::PageUp), ListOutcome::Selected(0));
        assert_eq!(l.key(Key::Enter), ListOutcome::Activated(0));
        assert_eq!(l.key(Key::Char('x')), ListOutcome::Nothing);
        // The wheel scrolls without selecting.
        assert_eq!(l.wheel(-1), ListOutcome::Scrolled);
        assert_eq!(l.top(), 3);
        assert_eq!(l.wheel(10), ListOutcome::Scrolled);
        assert_eq!(l.wheel(1), ListOutcome::Nothing, "already at the top");
        // A click selects; a click on the selected row chooses it.
        assert_eq!(l.pointer(50, 30, LEFT), ListOutcome::Selected(1));
        l.pointer(50, 30, 0);
        assert_eq!(l.pointer(50, 30, LEFT), ListOutcome::Activated(1));
        l.pointer(50, 30, 0);
        // Empty: nothing to select or choose.
        let mut empty = list_of(0);
        assert_eq!(empty.key(Key::Down), ListOutcome::Nothing);
        assert_eq!(empty.key(Key::Enter), ListOutcome::Nothing);
        assert_eq!(empty.pointer(50, 10, LEFT), ListOutcome::Nothing);
        assert!(empty.scroll_bar().is_none());
    }

    #[test]
    fn the_scroll_bar_pages_and_its_thumb_drags() {
        let mut l = list_of(20);
        let (track, thumb) = l.scroll_bar().unwrap();
        assert_eq!(track, Rect::new(188, 0, 12, 120));
        assert_eq!((thumb.y, thumb.height), (0, 30), "5 of 20 rows: a quarter");
        // Below the thumb: a page down.
        assert_eq!(l.pointer(194, 100, LEFT), ListOutcome::Scrolled);
        l.pointer(194, 100, 0);
        assert_eq!(l.top(), 5);
        // The thumb dragged to the bottom: the last page.
        let (_, thumb) = l.scroll_bar().unwrap();
        assert_eq!(l.pointer(194, thumb.y + 2, LEFT), ListOutcome::Nothing);
        assert_eq!(l.pointer(194, 200, LEFT), ListOutcome::Scrolled);
        assert_eq!(l.top(), 15);
        l.pointer(194, 200, 0);
        // Above it: a page up. Every row fits: no bar.
        assert_eq!(l.pointer(194, 2, LEFT), ListOutcome::Scrolled);
        assert_eq!(l.top(), 10);
        assert!(list_of(5).scroll_bar().is_none());
    }

    fn form() -> Form {
        let mut list = List::new(Rect::new(0, 100, 200, 120));
        list.set_items(vec![String::from("a"), String::from("b")]);
        Form::new(vec![
            Widget::Label { rect: Rect::new(0, 0, 200, 20), text: String::from("Name") },
            Widget::Field(TextField::new(Rect::new(0, 30, 200, 24), 10)),
            Widget::Button(Button::new(Rect::new(0, 60, 96, 32), b"OK")),
            Widget::List(list),
        ])
    }

    #[test]
    fn tab_moves_the_focus_past_labels_and_keys_go_where_it_is() {
        let mut f = form();
        assert_eq!(f.focus(), Some(1), "the first that takes the keys");
        assert_eq!(f.key(Key::Char('x'), false), FormEvent::Changed(1));
        assert_eq!(f.field(1).unwrap().text(), "x");
        assert_eq!(f.key(Key::Enter, false), FormEvent::Submitted(1));
        f.key(Key::Tab, false);
        assert_eq!(f.focus(), Some(2));
        assert_eq!(f.key(Key::Char(' '), false), FormEvent::Clicked(2));
        f.key(Key::Tab, false);
        assert_eq!(f.key(Key::Down, false), FormEvent::Selected(3, 1));
        assert_eq!(f.key(Key::Enter, false), FormEvent::Activated(3, 1));
        f.key(Key::Tab, false);
        assert_eq!(f.focus(), Some(1), "round past the label");
        f.key(Key::Tab, true);
        assert_eq!(f.focus(), Some(3), "Shift+Tab: back");
        f.set_focus(0);
        assert_eq!(f.focus(), Some(3), "a label never has it");
        assert_eq!(f.key(Key::Left, false), FormEvent::Nothing);
        assert!(f.list_mut(3).is_some() && f.field_mut(1).is_some() && f.list(3).is_some());
        assert!(f.field(0).is_none() && f.list(1).is_none() && f.field_mut(2).is_none() && f.list_mut(0).is_none());
    }

    #[test]
    fn the_pointer_focuses_and_clicks() {
        let mut f = form();
        assert_eq!(f.pointer(10, 70, LEFT), FormEvent::Redraw);
        assert_eq!(f.focus(), Some(2));
        assert_eq!(f.pointer(10, 70, 0), FormEvent::Clicked(2));
        // Pressed, and let go off it: no click.
        f.pointer(10, 70, LEFT);
        assert_eq!(f.pointer(150, 5, 0), FormEvent::Redraw);
        // A press in the field, on a list row.
        assert_eq!(f.pointer(30, 40, LEFT), FormEvent::Redraw);
        f.pointer(30, 40, 0);
        assert_eq!(f.focus(), Some(1));
        assert_eq!(f.pointer(30, 130, LEFT), FormEvent::Selected(3, 1));
        assert_eq!(f.pointer(150, 5, 0), FormEvent::Nothing);
    }

    #[test]
    fn a_dialog_answers_with_its_buttons() {
        let mut d = Dialog::new(Rect::new(0, 0, 600, 400), 360, "Delete notes?", &["Delete", "Keep"]);
        assert_eq!(d.rect.width, 360);
        assert_eq!(d.key(Key::Enter, false), Some(0), "the first button has the focus");
        d.key(Key::Tab, false);
        assert_eq!(d.key(Key::Enter, false), Some(1));
        assert_eq!(d.key(Key::Char('\u{1b}'), false), Some(1), "Escape: the last");
        assert_eq!(d.cancel(), 1);
        assert_eq!(d.key(Key::Left, false), None);
        let keep = match &d.form.widgets[2] {
            Widget::Button(button) => button.rect,
            _ => unreachable!(),
        };
        d.pointer(keep.x + 5, keep.y + 5, LEFT);
        assert_eq!(d.pointer(keep.x + 5, keep.y + 5, 0), Some(1));
    }

    #[test]
    fn widgets_draw_where_they_are() {
        let t = theme();
        let mut pixels = vec![0u32; 640 * 480];
        let mut surface = Surface::new(&mut pixels, 640, 480, 640).unwrap();
        let mut glyphs = None;
        let format = Format::XRGB8888;
        let mut f = form();
        f.field_mut(1).unwrap().set_text("Grüße");
        f.field_mut(1).unwrap().key(Key::Home, true);
        f.field_mut(1).unwrap().key(Key::End, true);
        let mut big = List::new(Rect::new(300, 0, 200, 120));
        big.set_items((0..30).map(|i| alloc::format!("{i}")).collect());
        f.widgets.push(Widget::List(big));
        f.draw(&mut surface, &t, &mut glyphs, &format);
        assert!(glyphs.is_some(), "ü and ß took the TrueType fonts");
        assert_eq!(surface.get(0, 30), Some(t.title_focused), "the focused field's edge");
        assert_eq!(surface.get(5, 101), Some(t.title_unfocused), "the selected row of a list without the focus");
        assert_eq!(surface.get(488, 1), Some(t.border), "the scroll bar's track");
        assert_eq!(surface.get(0, 61), Some(t.button_edge), "the button's edge");
        let d = Dialog::new(Rect::new(0, 0, 640, 480), 360, "Sure?", &["Yes", "No"]);
        d.draw(&mut surface, &t, &mut glyphs, &format);
        assert_eq!(surface.get(d.rect.x, d.rect.y), Some(t.title_focused));
        // Text: control characters as '?', no more cells than given.
        assert_eq!(text_line(&mut surface, 0, 0, "a\u{7}bcd", 3, 1, &mut glyphs, &format), 3 * CELL_WIDTH);
    }

    #[test]
    fn a_menu_opens_where_asked_inside_the_window_and_chooses() {
        let area = Rect::new(0, 0, 400, 300);
        let mut m = Menu::new(area, 350, 280, 120, &["Open", "Remove", "Rename"]);
        // Pushed back inside: 120 wide, 3 x 24 high.
        assert_eq!(m.list.rect, Rect::new(280, 228, 120, 72));
        assert_eq!(m.key(Key::Down), None);
        assert_eq!(m.key(Key::Enter), Some(Some(1)));
        assert_eq!(m.key(Key::Char('\u{1b}')), Some(None));
        assert_eq!(m.pointer(290, 280, LEFT), Some(Some(2)), "the third entry");
        assert_eq!(m.pointer(10, 10, LEFT), Some(None), "outside: closed");
        assert_eq!(m.pointer(290, 280, 0), None, "no button: nothing");
        let mut pixels = alloc::vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        m.draw(&mut surface, &theme(), &mut None, &Format::XRGB8888);
        assert_eq!(surface.get(279, 227), Some(theme().title_focused));
        let short = Menu::new(area, 0, 0, 100, &["a"]);
        let mut short = short;
        assert_eq!(short.pointer(50, 23, LEFT), Some(Some(0)));
        short.list.rect.height = 100;
        assert_eq!(short.pointer(50, 90, LEFT), None, "below the last entry");
    }

    // ---- K118: the menu bar, the tree; K121: a dialog that asks --------

    fn bar() -> MenuBar {
        let area = Rect::new(0, 0, 400, 300);
        MenuBar::new(Rect::new(0, 0, 400, MenuBar::height()), area, &[("File", &["Save", "Quit"]), ("Edit", &["Undo", "Redo", "Copy"]), ("Search", &["Find"])])
    }

    #[test]
    fn a_menu_bar_opens_moves_and_chooses() {
        let mut bar = bar();
        // Titles side by side: "File" is 6 cells, "Edit" after it.
        assert_eq!(bar.title_rect(0), Rect::new(0, 0, 6 * CELL_WIDTH, MenuBar::height()));
        assert_eq!(bar.title_rect(1).x, (6 * CELL_WIDTH) as i32);
        assert_eq!(bar.key(Key::Down), BarOutcome::Nothing, "closed: no keys");
        bar.open(0);
        assert_eq!(bar.open_menu(), Some(0));
        let menu = bar.menu_rect().unwrap();
        assert_eq!(menu.y, MenuBar::height() as i32, "under the bar");
        // Right to Edit, Left round to Search, Right back to File.
        assert_eq!(bar.key(Key::Right), BarOutcome::Redraw);
        assert_eq!(bar.open_menu(), Some(1));
        bar.key(Key::Left);
        bar.key(Key::Left);
        assert_eq!(bar.open_menu(), Some(2));
        bar.key(Key::Right);
        assert_eq!(bar.key(Key::Down), BarOutcome::Redraw);
        assert_eq!(bar.key(Key::Enter), BarOutcome::Chosen { menu: 0, entry: 1 });
        assert_eq!(bar.open_menu(), None);
        bar.open(1);
        assert_eq!(bar.key(Key::Char('\u{1b}')), BarOutcome::Redraw);
        assert_eq!(bar.open_menu(), None);
        bar.open(9);
        assert_eq!(bar.open_menu(), None, "no such menu");
    }

    #[test]
    fn a_menu_bar_follows_the_pointer() {
        let mut bar = bar();
        let edit = bar.title_rect(1);
        assert_eq!(bar.pointer(edit.x + 4, 4, LEFT), BarOutcome::Redraw);
        assert_eq!(bar.open_menu(), Some(1));
        // Its third entry: a row is the list's row height.
        let menu = bar.menu_rect().unwrap();
        let row = text_height() + 8;
        assert_eq!(bar.pointer(menu.x + 8, menu.y + 1 + 2 * row as i32 + 4, LEFT), BarOutcome::Chosen { menu: 1, entry: 2 });
        // The same title twice: opened, closed; a press elsewhere closes.
        bar.pointer(edit.x + 4, 4, LEFT);
        assert_eq!(bar.pointer(edit.x + 4, 4, LEFT), BarOutcome::Redraw);
        assert_eq!(bar.open_menu(), None);
        bar.pointer(4, 4, LEFT);
        assert_eq!(bar.pointer(390, 290, LEFT), BarOutcome::Redraw);
        assert_eq!(bar.open_menu(), None);
        assert_eq!(bar.pointer(390, 290, LEFT), BarOutcome::Nothing);
        assert_eq!(bar.pointer(390, 4, LEFT), BarOutcome::Nothing, "the bar past the titles");
        assert_eq!(bar.pointer(4, 4, 0), BarOutcome::Nothing, "no button");
        // Drawn: the bar's colour, the open title amber.
        let theme = theme();
        let mut pixels = vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        bar.open(0);
        bar.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
        assert_eq!(pixels[2 * 400 + 2], theme.title_focused);
        assert_eq!(pixels[2 * 400 + 398], theme.button);
    }

    fn tree() -> Tree {
        let mut tree = Tree::new(Rect::new(0, 0, 200, 10 * (text_height() + 8)));
        tree.set_roots(&[("bin", true), ("home", true), ("readme", false)]);
        tree
    }

    fn rows(tree: &Tree) -> Vec<&str> {
        tree.list.items().iter().map(String::as_str).collect()
    }

    #[test]
    fn a_tree_opens_and_closes_its_nodes() {
        let mut tree = tree();
        assert_eq!(rows(&tree), ["+ bin", "+ home", "  readme"]);
        assert_eq!(tree.selected(), Some(0));
        // Children not yet known: asked for; given, the node is open.
        assert_eq!(tree.key(Key::Right), TreeOutcome::Wanted(0));
        tree.set_children(0, &[("ls", false), ("sub", true)]);
        assert_eq!(rows(&tree), ["- bin", "  ls", "+ sub", "+ home", "  readme"]);
        assert_eq!(tree.nodes()[1].depth, 1);
        assert_eq!(tree.list.icon_place(1), None, "no icon room");
        tree.list.icon_room = 16;
        assert_eq!(tree.list.icon_place(1), Some((4 + TREE_INDENT as i32, (text_height() + 8) as i32 + 2)));
        // Right again: to its first child; Left: back to the parent;
        // Left on the open parent: closed.
        assert_eq!(tree.key(Key::Right), TreeOutcome::Selected(1));
        assert_eq!(tree.key(Key::Left), TreeOutcome::Selected(0));
        assert_eq!(tree.key(Key::Left), TreeOutcome::Redraw);
        assert_eq!(rows(&tree), ["+ bin", "+ home", "  readme"]);
        // Opened again: its children are known now.
        assert_eq!(tree.key(Key::Right), TreeOutcome::Redraw);
        assert_eq!(rows(&tree).len(), 5);
        // A grandchild, and the path to it.
        tree.key(Key::Down);
        assert_eq!(tree.key(Key::Down), TreeOutcome::Selected(2));
        assert_eq!(tree.key(Key::Right), TreeOutcome::Wanted(2));
        tree.set_children(2, &[("deep", false)]);
        assert_eq!(rows(&tree), ["- bin", "  ls", "- sub", "  deep", "+ home", "  readme"]);
        assert_eq!(tree.path(3), ["bin", "sub", "deep"]);
        assert_eq!(tree.path(5), ["readme"]);
        // Closing bin hides sub and deep; the selection stays on bin.
        tree.list.select_row(0);
        tree.key(Key::Left);
        assert_eq!(rows(&tree), ["+ bin", "+ home", "  readme"]);
        assert_eq!(tree.key(Key::End), TreeOutcome::Selected(5), "the node, counted in the tree's order");
        assert_eq!(tree.key(Key::Enter), TreeOutcome::Activated(5));
        assert_eq!(tree.key(Key::Right), TreeOutcome::Nothing, "a leaf");
        assert_eq!(tree.key(Key::Left), TreeOutcome::Nothing, "at the top");
        // New children replace the old.
        tree.set_children(0, &[("only", false)]);
        assert_eq!(rows(&tree), ["- bin", "  only", "+ home", "  readme"]);
    }

    #[test]
    fn a_click_on_a_marker_opens_or_closes() {
        let mut tree = tree();
        let row = (text_height() + 8) as i32;
        // The marker of "home" (row 1), 6 pixels in.
        assert_eq!(tree.pointer(8, row + 4, LEFT), TreeOutcome::Wanted(1));
        tree.pointer(8, row + 4, 0);
        tree.set_children(1, &[("user", true)]);
        assert_eq!(rows(&tree), ["+ bin", "- home", "+ user", "  readme"], "the depth is the indent, not the text");
        assert_eq!(tree.pointer(8, row + 4, LEFT), TreeOutcome::Redraw, "closed");
        tree.pointer(8, row + 4, 0);
        assert_eq!(rows(&tree), ["+ bin", "+ home", "  readme"]);
        // A click on its text selects, as a list's; again, chooses.
        assert_eq!(tree.pointer(100, 2 * row + 4, LEFT), TreeOutcome::Selected(2 + 1));
        tree.pointer(100, 2 * row + 4, 0);
        assert_eq!(tree.pointer(100, 2 * row + 4, LEFT), TreeOutcome::Activated(3));
        // Drawn indented: the child's text further in than its parent's.
        tree.pointer(100, 2 * row + 4, 0);
        tree.list.select_row(1);
        tree.key(Key::Right);
        let theme = theme();
        let mut pixels = vec![0u32; 200 * 10 * row as usize];
        let mut surface = Surface::new(&mut pixels, 200, 10 * row as u32, 200).unwrap();
        tree.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
        let first_ink = |r: i32| (0..200).find(|&x| (0..row).any(|y| pixels[((r * row + y) * 200 + x) as usize] == theme.text));
        assert!(first_ink(2).unwrap() >= first_ink(0).unwrap() + TREE_INDENT as i32, "the child is indented");
    }

    #[test]
    fn a_dialog_asks_for_a_line() {
        let area = Rect::new(0, 0, 600, 400);
        let mut dialog = Dialog::asking(area, 400, "Find:", "ab", 40, &["Find", "Cancel"]);
        assert_eq!(dialog.answer(), Some(String::from("ab")));
        assert_eq!(dialog.form.focus(), Some(1), "the field has the keys");
        assert_eq!(dialog.key(Key::Char('c'), false), None);
        assert_eq!(dialog.answer(), Some(String::from("abc")));
        assert_eq!(dialog.key(Key::Enter, false), Some(0), "Enter in the field: the first button");
        assert_eq!(dialog.key(Key::Char('\u{1b}'), false), Some(1));
        assert_eq!(dialog.cancel(), 1);
        // Tab to the buttons; Enter on Cancel.
        dialog.key(Key::Tab, false);
        dialog.key(Key::Tab, false);
        assert_eq!(dialog.key(Key::Enter, false), Some(1));
        // The buttons by the pointer.
        let cancel = dialog.form.widgets[3].rect();
        dialog.pointer(cancel.x + 4, cancel.y + 4, LEFT);
        assert_eq!(dialog.pointer(cancel.x + 4, cancel.y + 4, 0), Some(1));
        // A plain dialog has no answer, and its buttons count from 0.
        let mut plain = Dialog::new(area, 300, "Remove it?", &["Yes", "No"]);
        assert_eq!(plain.answer(), None);
        assert_eq!(plain.key(Key::Char('\u{1b}'), false), Some(1));
        assert_eq!(plain.key(Key::Enter, false), Some(0));
        // Drawn: the field's box inside the dialog's.
        assert!(dialog.rect.contains(dialog.form.widgets[1].rect().x, dialog.form.widgets[1].rect().y));
    }


    #[test]
    fn a_line_beyond_ascii_is_laid_out_in_its_cells() {
        let format = Format::XRGB8888;
        let ink = |pixels: &[u32], from: u32, to: u32| (from..to).any(|x| (0..text_height()).any(|y| pixels[(y * 400 + x) as usize] != 0));
        // Plain: a cell each; "é" is drawn by the TrueType fonts.
        let mut pixels = vec![0u32; 400 * 40];
        let mut surface = Surface::new(&mut pixels, 400, 40, 400).unwrap();
        let mut glyphs = None;
        assert_eq!(text_line(&mut surface, 0, 0, "aé\u{1}b", 10, 0xFFFFFF, &mut glyphs, &format), 4 * CELL_WIDTH);
        assert!(glyphs.is_some(), "made for the é");
        assert!(ink(&pixels, CELL_WIDTH, 2 * CELL_WIDTH));
        // Laid out: a Chinese character takes two cells, and only as many
        // cells as asked for are drawn.
        let mut pixels = vec![0u32; 400 * 40];
        let mut surface = Surface::new(&mut pixels, 400, 40, 400).unwrap();
        assert_eq!(text_line(&mut surface, 0, 0, "a\u{301}中b", 3, 0xFFFFFF, &mut glyphs, &format), 3 * CELL_WIDTH);
        assert!(ink(&pixels, 0, CELL_WIDTH));
        assert!(!ink(&pixels, 3 * CELL_WIDTH, 4 * CELL_WIDTH), "the b is past the cells asked for");
    }
    #[test]
    fn a_grid_moves_over_its_filled_cells_and_says_when_an_arrow_goes_off_it() {
        // A week of three days in a 7 x 2 grid: Friday to Sunday, then a week.
        let mut grid = Grid::new(Rect::new(0, 0, 70, 20), 7, 2);
        for (n, day) in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"].iter().enumerate() {
            grid.set(4 + n, day);
        }
        assert_eq!(grid.key(Key::Right), GridOutcome::Selected(4), "the first filled cell, at first");
        assert_eq!(grid.key(Key::Left), GridOutcome::Beyond(-1), "an empty cell is not selected");
        assert_eq!(grid.key(Key::Down), GridOutcome::Selected(11));
        assert_eq!(grid.key(Key::Down), GridOutcome::Beyond(1));
        assert_eq!(grid.key(Key::End), GridOutcome::Selected(13));
        assert_eq!(grid.key(Key::Enter), GridOutcome::Activated(13));
        assert_eq!(grid.cell(13), "10");
        // Clicks: the cell under it (each 10 x 10), then again to activate.
        assert_eq!(grid.pointer(55, 5, 1), GridOutcome::Selected(5));
        assert_eq!(grid.pointer(55, 5, 1), GridOutcome::Activated(5));
        assert_eq!(grid.pointer(5, 5, 1), GridOutcome::Nothing, "empty");
        assert_eq!(grid.pointer(15, 15, 0), GridOutcome::Nothing, "no button");
        grid.select(Some(0));
        assert_eq!(grid.selected(), None, "an empty cell is never selected");
    }

    #[test]
    fn a_grid_draws_its_selected_cell_and_the_edge_of_its_marked_one() {
        let format = Format::XRGB8888;
        let t = theme();
        let (w, h) = (4 * CELL_WIDTH, text_height() + 8);
        let mut grid = Grid::new(Rect::new(0, 0, 3 * w, h), 3, 1);
        assert_eq!((grid.columns(), grid.rows()), (3, 1));
        grid.set(0, "1");
        grid.set(1, "2");
        grid.select(Some(0));
        grid.mark(Some(1));
        assert_eq!(grid.key(Key::Home), GridOutcome::Selected(0));
        assert_eq!(grid.key(Key::Tab), GridOutcome::Nothing, "not a key of its own");
        for focused in [true, false] {
            let mut pixels = vec![0u32; (3 * w * h) as usize];
            let mut surface = Surface::new(&mut pixels, 3 * w, h, 3 * w as usize).unwrap();
            grid.draw(&mut surface, &t, focused, &mut None, &format);
            let at = |x: u32, y: u32| surface.get(x as i32, y as i32).unwrap();
            assert_eq!(at(1, 1), if focused { t.title_focused } else { t.title_unfocused }, "the selected cell, inside its edge");
            assert_eq!(at(0, 0), t.panel, "the edge itself left");
            // The marked cell: its four edges, and the panel inside them.
            for (x, y) in [(w, 0), (2 * w - 1, 0), (w, h - 1), (2 * w - 1, h - 1)] {
                assert_eq!(at(x, y), t.button_edge);
            }
            assert_eq!(at(w + 1, 1), t.panel);
            // Text in the first two cells, centred; none in the third.
            let has = |from: u32, colour: u32| (0..h).any(|y| (from..from + w).any(|x| at(x, y) == colour));
            assert!(has(0, t.title_text) && has(w, t.text) && !has(2 * w, t.text));
        }
    }


    #[test]
    fn a_password_field_is_drawn_as_dots_never_told_and_wiped() {
        let theme = Theme::new(Format::XRGB8888);
        let mut secret = TextField::new(Rect::new(0, 0, 120, 28), 8);
        secret.set_password(true);
        assert!(secret.is_password() && !secret.is_shown());
        assert_eq!(secret.spoken(), "password field, empty");
        for c in "q7".chars() {
            secret.key(Key::Char(c), false);
        }
        assert_eq!(secret.spoken(), "password field, 2 characters");
        secret.key(Key::Char('z'), false);
        assert_eq!(secret.spoken(), "password field, 3 characters", "never the text");
        assert_eq!(secret.text(), "", "not handed out as a String");
        let read = secret.secret();
        assert_eq!((read.as_str(), read.len(), read.is_empty()), ("q7z", 3, false));
        assert_eq!(alloc::format!("{read:?}"), "Secret(<3 characters>)");
        drop(read);
        // Copy and cut refused: no selection is handed out.
        secret.key(Key::Control(b'a'), false);
        assert_eq!(secret.selected_text(), None);
        let shown = alloc::format!("{secret:?}");
        assert!(!shown.contains("q7z") && shown.contains("<3 characters>"), "{shown}");
        // Its room taken at once: typing never moves it (no copy left
        // behind in memory given back).
        let room = secret.text.as_ptr();
        assert!(secret.text.capacity() >= 8);
        secret.key(Key::End, false);
        for c in "abcdefgh".chars() {
            secret.key(Key::Char(c), false);
        }
        assert_eq!(secret.text.as_ptr(), room);
        // What a removal shifted out, and what a replace or clear leaves
        // after the text, is zeroed.
        secret.key(Key::Home, false);
        secret.key(Key::Delete, false);
        let spare = |field: &TextField| -> alloc::vec::Vec<char> {
            let (len, cap) = (field.text.len(), field.text.capacity());
            // Safety: reads the Vec's own allocation, all chars written.
            (len..cap).map(|n| unsafe { *field.text.as_ptr().add(n) }).collect()
        };
        assert!(spare(&secret).iter().all(|&c| c == '\0'), "{:?}", spare(&secret));
        secret.set_text("ab");
        assert!(spare(&secret).iter().all(|&c| c == '\0'));
        secret.insert("X");
        assert!(spare(&secret).iter().all(|&c| c == '\0'));
        secret.clear();
        assert!(spare(&secret).iter().all(|&c| c == '\0'));
        assert_eq!(secret.secret().as_str(), "");
        // A clone has a room as big; a field grown past its first room
        // (the field moves it, zeroing the old) keeps all of it, nothing
        // left after.
        let copy = secret.clone();
        assert_eq!(copy.text.capacity(), secret.text.capacity());
        drop(copy);
        let mut long = TextField::new(Rect::new(0, 0, 120, 28), 8);
        long.set_password(true);
        long.max = 300;
        for _ in 0..200 {
            long.key(Key::Char('k'), false);
        }
        long.insert("pasted");
        assert_eq!(long.secret().len(), 206);
        assert!(long.text.capacity() > PASSWORD_ROOM);
        assert!(spare(&long).iter().all(|&c| c == '\0'));
        // Plain, then a password: a fresh room.
        let mut was_plain = TextField::new(Rect::new(0, 0, 120, 28), 8);
        was_plain.set_text("abcdef");
        was_plain.key(Key::Backspace, false);
        was_plain.set_password(true);
        assert_eq!(was_plain.secret().as_str(), "abcde");
        assert!(spare(&was_plain).iter().all(|&c| c == '\0'));
        // Drawn as dots: a square per character in the text's colour,
        // nothing else of it.
        secret.set_text("abc");
        let draw = |field: &TextField| {
            let mut pixels = alloc::vec![0u32; 120 * 28];
            let mut surface = Surface::new(&mut pixels, 120, 28, 120).unwrap();
            field.draw(&mut surface, &theme, false, &mut None, &Format::XRGB8888);
            pixels
        };
        let dot = (text_height() / 3).clamp(3, CELL_WIDTH.saturating_sub(2).max(3));
        let dots = draw(&secret).iter().filter(|&&p| p == theme.text).count();
        assert_eq!(dots as u32, 3 * dot * dot);
        // Shown: as the plain text is.
        secret.set_shown(true);
        let mut plain = TextField::new(Rect::new(0, 0, 120, 28), 8);
        plain.set_text("abc");
        assert_eq!(draw(&secret), draw(&plain));
        assert_eq!(secret.selected_text(), None, "shown, still never copied");
        assert_eq!(secret.spoken(), "password field, 3 characters");
        secret.set_password(false);
        assert_eq!(secret.spoken(), "abc, edit");
        assert_eq!(secret.text(), "abc");
    }
}
