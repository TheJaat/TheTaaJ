//! The toolkit (K118): what applications are built from - laid out in
//! rows and columns, a text field, a list with its scroll bar, buttons
//! and labels, a form that moves the keyboard's focus between them, and
//! a dialog. Every decision - where the cursor goes, which row a click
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

/// A rectangle `margin` in from each side of `area`.
pub fn inset(area: Rect, margin: u32) -> Rect {
    Rect::new(area.x + margin as i32, area.y + margin as i32, area.width.saturating_sub(2 * margin), area.height.saturating_sub(2 * margin))
}

// ---- text ----------------------------------------------------------------

/// `text` in a row of cells from (x, y): ASCII in the bitmap font,
/// anything else from the TrueType fonts if `glyphs` has them. At most
/// `cells` characters. The width drawn.
#[allow(clippy::too_many_arguments)]
pub fn text_line(surface: &mut Surface, x: i32, y: i32, text: &str, cells: usize, colour: u32, glyphs: &mut Option<Glyphs>, format: &Format) -> u32 {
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
    (at - x) as u32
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
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TextField {
    pub rect: Rect,
    text: Vec<char>,
    cursor: usize,
    anchor: Option<usize>,
    /// The first character shown.
    left: usize,
    /// The most characters it takes.
    pub max: usize,
}

impl TextField {
    pub fn new(rect: Rect, max: usize) -> TextField {
        TextField { rect, text: Vec::new(), cursor: 0, anchor: None, left: 0, max }
    }

    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// Replaces the text, the cursor at its end.
    pub fn set_text(&mut self, text: &str) {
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

    fn take_selection(&mut self) -> bool {
        match self.selection() {
            Some((from, to)) => {
                self.text.drain(from..to);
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
        surface.fill(r, if focused { theme.title_focused } else { theme.button_edge });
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
        let shown: String = self.text.iter().skip(self.left).take(cells).collect();
        text_line(surface, x, y, &shown, cells, theme.text, glyphs, format);
        if focused {
            let cx = x + ((self.cursor - self.left) as u32 * CELL_WIDTH) as i32;
            surface.fill(Rect::new(cx - 1, y - 2, 2, text_height() + 4), theme.title_focused);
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
}

impl List {
    pub fn new(rect: Rect) -> List {
        List { rect, items: Vec::new(), selected: None, top: 0, row_height: text_height() + 8, dragging: None, buttons: 0 }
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
        let r = self.rect;
        surface.fill(r, theme.panel);
        let width = if self.scrolls() { r.width - SCROLL_BAR } else { r.width };
        let cells = (width.saturating_sub(12) / CELL_WIDTH) as usize;
        for (n, item) in self.items.iter().enumerate().skip(self.top).take(self.visible()) {
            let y = r.y + ((n - self.top) as u32 * self.row_height) as i32;
            let selected = self.selected == Some(n);
            let row = Rect::new(r.x, y, width, self.row_height);
            if selected {
                surface.fill(row, if focused { theme.title_focused } else { theme.title_unfocused });
            }
            let colour = if selected { theme.title_text } else { theme.text };
            text_line(surface, r.x + 6, y + 4, item, cells, colour, glyphs, format);
        }
        if let Some((track, thumb)) = self.scroll_bar() {
            surface.fill(track, theme.border);
            surface.fill(inset(thumb, 1), theme.button_edge);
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
pub struct Form {
    pub widgets: Vec<Widget>,
    focus: Option<usize>,
}

impl Form {
    pub fn new(widgets: Vec<Widget>) -> Form {
        let focus = widgets.iter().position(Widget::focusable);
        Form { widgets, focus }
    }

    pub fn focus(&self) -> Option<usize> {
        self.focus
    }

    pub fn set_focus(&mut self, index: usize) {
        if self.widgets.get(index).is_some_and(Widget::focusable) {
            self.focus = Some(index);
        }
    }

    /// The next focusable widget, round to the first (`back`: before).
    pub fn move_focus(&mut self, back: bool) {
        let count = self.widgets.len();
        let from = self.focus.unwrap_or(count - 1);
        for step in 1..=count {
            let index = if back { (from + count * 2 - step) % count } else { (from + step) % count };
            if self.widgets[index].focusable() {
                self.focus = Some(index);
                return;
            }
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

    /// A key, to the widget with the focus - but Tab, which moves it.
    pub fn key(&mut self, key: Key, shift: bool) -> FormEvent {
        if key == Key::Tab {
            self.move_focus(shift);
            return FormEvent::Redraw;
        }
        let Some(index) = self.focus else { return FormEvent::Nothing };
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
    }

    /// The pointer, to the widget under it - and a press gives that one
    /// the focus.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> FormEvent {
        let mut event = FormEvent::Nothing;
        for index in 0..self.widgets.len() {
            let over = self.widgets[index].rect().contains(x, y);
            let pressed = buttons & LEFT != 0 && over;
            let focus_moved = pressed && self.widgets[index].focusable() && self.focus != Some(index);
            if focus_moved {
                self.focus = Some(index);
                event = FormEvent::Redraw;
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
            if this != FormEvent::Nothing {
                event = this;
            }
        }
        event
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        for (index, widget) in self.widgets.iter().enumerate() {
            let focused = self.focus == Some(index);
            match widget {
                Widget::Label { rect, text } => {
                    surface.fill(*rect, theme.panel);
                    let y = rect.y + (rect.height.saturating_sub(text_height()) / 2) as i32;
                    text_line(surface, rect.x, y, text, (rect.width / CELL_WIDTH) as usize, theme.text, glyphs, format);
                }
                Widget::Button(button) => {
                    button.draw(surface, theme);
                    if focused {
                        // The focus: a line under the button's word.
                        let r = button.rect;
                        surface.fill(Rect::new(r.x + 6, r.y + r.height as i32 - 5, r.width.saturating_sub(12), 2), theme.title_focused);
                    }
                }
                Widget::Field(field) => field.draw(surface, theme, focused, glyphs, format),
                Widget::List(list) => list.draw(surface, theme, focused, glyphs, format),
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

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        let edge = Rect::new(self.list.rect.x - 1, self.list.rect.y - 1, self.list.rect.width + 2, self.list.rect.height + 2);
        surface.fill(edge, theme.title_focused);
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
}

impl Dialog {
    /// `message` and `buttons`, in a box `width` wide in the middle of
    /// `area`.
    pub fn new(area: Rect, width: u32, message: &str, buttons: &[&'static str]) -> Dialog {
        let height = 3 * text_height() + 64;
        let rect = Rect::new(area.x + (area.width.saturating_sub(width) / 2) as i32, area.y + (area.height.saturating_sub(height) / 2) as i32, width, height);
        let inside = inset(rect, 12);
        let parts = column(inside, &[Size::Fill(1), Size::Fixed(32)], 8);
        let sizes: Vec<Size> = buttons.iter().map(|_| Size::Fixed(96)).collect();
        let mut widths = Vec::from([Size::Fill(1)]);
        widths.extend(sizes);
        let places = row(parts[1], &widths, 8);
        let mut widgets = Vec::from([Widget::Label { rect: parts[0], text: String::from(message) }]);
        for (label, place) in buttons.iter().zip(&places[1..]) {
            widgets.push(Widget::Button(Button::new(*place, label.as_bytes())));
        }
        Dialog { rect, message: String::from(message), form: Form::new(widgets) }
    }

    /// A key: Some(n) when button n is chosen - Escape is the last.
    pub fn key(&mut self, key: Key, shift: bool) -> Option<usize> {
        if let Key::Char('\u{1b}') = key {
            return Some(self.form.widgets.len() - 2);
        }
        match self.form.key(key, shift) {
            FormEvent::Clicked(index) => Some(index - 1),
            _ => None,
        }
    }

    /// Escape: the last button's answer.
    pub fn cancel(&self) -> usize {
        self.form.widgets.len() - 2
    }

    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Option<usize> {
        match self.form.pointer(x, y, buttons) {
            FormEvent::Clicked(index) => Some(index - 1),
            _ => None,
        }
    }

    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.title_focused);
        surface.fill(inset(self.rect, 2), theme.panel);
        self.form.draw(surface, theme, glyphs, format);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn theme() -> Theme {
        Theme::new(Format::XRGB8888)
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
}
