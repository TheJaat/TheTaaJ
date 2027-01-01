//! Lines of text to edit (widgets-1, toolkit 3.3): the box libtaajui's
//! `taaj_ui_text_*` has had since k275-capi-1 (`gui::ui::textview`),
//! now a control of a Rust form too - the same keys, drawing and
//! limits in both toolkits. Arrows, Page Up and Down, Home and End move
//! (with Shift they select); Ctrl+A selects all; typing, Enter,
//! Backspace and Delete edit (a selection is taken out first). Tab is the
//! form's: it moves the focus, as in every other box.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::ControlOutcome;
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::Theme;
use crate::textview::TextView;

/// The most characters a text area holds, line ends counted.
pub const TEXT_AREA_MAX: usize = crate::textview::TEXT_MAX;

/// A box of lines to edit.
pub struct TextArea {
    view: TextView,
    /// The left button at the last report.
    buttons: u8,
}

impl TextArea {
    /// An empty box at `rect`.
    pub fn new(rect: Rect) -> TextArea {
        let mut view = TextView::new();
        view.set_rect(rect);
        TextArea { view, buttons: 0 }
    }

    pub fn rect(&self) -> Rect {
        self.view.rect()
    }

    /// Moved or resized; the cursor kept in view.
    pub fn set_rect(&mut self, rect: Rect) {
        self.view.set_rect(rect);
    }

    /// The lines joined by "\n".
    pub fn text(&self) -> String {
        self.view.text()
    }

    /// The text replaced (cut to `TEXT_AREA_MAX`; "\r" dropped), the
    /// cursor at its start.
    pub fn set_text(&mut self, text: &str) {
        self.view.set_text(text);
    }

    /// Text put in at the cursor, over the selection - a paste. Whether
    /// the text changed.
    pub fn insert(&mut self, text: &str) -> bool {
        self.view.insert(text)
    }

    /// The selection's text, to copy or cut.
    pub fn selected_text(&self) -> Option<String> {
        self.view.selected_text()
    }

    /// The selection taken out (a cut): whether there was one.
    pub fn delete_selection(&mut self) -> bool {
        self.view.delete_selection()
    }

    /// The cursor: its line and column, from 0.
    pub fn cursor(&self) -> (usize, usize) {
        self.view.cursor()
    }

    /// A key, to the box with the focus: `Changed` when the text
    /// changed, `Redraw` when the cursor or the selection moved.
    pub fn key(&mut self, key: Key, shift: bool) -> ControlOutcome {
        match self.view.key(key, shift) {
            (_, true) => ControlOutcome::Changed,
            (true, false) => ControlOutcome::Redraw,
            (false, false) => ControlOutcome::Nothing,
        }
    }

    /// A press in it puts the cursor at the nearest place.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if pressed && self.rect().contains(x, y) {
            self.view.click(x, y);
            return ControlOutcome::Redraw;
        }
        ControlOutcome::Nothing
    }

    /// The wheel: three lines a click; the cursor stays.
    pub fn wheel(&mut self, clicks: i32) -> ControlOutcome {
        let top = self.view.top();
        self.view.wheel(clicks);
        if self.view.top() == top {
            return ControlOutcome::Nothing;
        }
        ControlOutcome::Redraw
    }

    /// The box - its edge in the accent's focus shade with the focus -
    /// the lines shown, the selection and the cursor.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        self.view.draw(surface, theme, focused, glyphs, format);
    }

    /// What the screen reader says: the cursor's line, "text", which
    /// line of how many.
    pub fn spoken(&self) -> String {
        let (row, _) = self.view.cursor();
        let line = self.view.line(row);
        let line = if line.is_empty() { "blank" } else { line.as_str() };
        alloc::format!("{}, text, line {} of {}", line, row + 1, self.view.line_count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_area_edits_lines_and_says_where() {
        let mut area = TextArea::new(Rect::new(10, 10, 200, 100));
        assert_eq!(area.spoken(), "blank, text, line 1 of 1");
        for c in "one".chars() {
            assert_eq!(area.key(Key::Char(c), false), ControlOutcome::Changed);
        }
        assert_eq!(area.key(Key::Enter, false), ControlOutcome::Changed);
        area.key(Key::Char('2'), false);
        assert_eq!(area.text(), "one\n2");
        assert_eq!(area.spoken(), "2, text, line 2 of 2");
        assert_eq!(area.key(Key::Up, false), ControlOutcome::Redraw);
        assert_eq!(area.cursor(), (0, 1));
        assert_eq!(area.key(Key::Tab, false), ControlOutcome::Nothing, "Tab is the form's");
        // Shift selects; the selection is copied, cut, pasted over.
        area.key(Key::Home, false);
        area.key(Key::End, true);
        assert_eq!(area.selected_text().as_deref(), Some("one"));
        assert!(area.insert("1"));
        assert_eq!(area.text(), "1\n2");
        area.key(Key::End, false);
        area.key(Key::Home, true);
        assert!(area.delete_selection());
        assert!(!area.delete_selection());
        assert_eq!(area.text(), "\n2");
        area.set_text("a\r\nb");
        assert_eq!(area.text(), "a\nb");
        assert_eq!(area.cursor(), (0, 0));
        // A press puts the cursor there; outside, nothing.
        assert_eq!(area.pointer(10 + 4 + 1, 10 + 4 + 18 + 2, LEFT), ControlOutcome::Redraw);
        assert_eq!(area.cursor(), (1, 0));
        assert_eq!(area.pointer(10 + 4 + 1, 10 + 4 + 18 + 2, 0), ControlOutcome::Nothing);
        assert_eq!(area.pointer(500, 500, LEFT), ControlOutcome::Nothing);
        // The wheel: only a long text scrolls.
        assert_eq!(area.wheel(-1), ControlOutcome::Nothing);
        area.set_text(&"x\n".repeat(40));
        assert_eq!(area.wheel(-1), ControlOutcome::Redraw);
        area.set_rect(Rect::new(0, 0, 100, 50));
        assert_eq!(area.rect(), Rect::new(0, 0, 100, 50));
    }

    #[test]
    fn a_text_area_is_drawn_with_a_ring_when_focused() {
        for theme in [Theme::new(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888)] {
            let mut area = TextArea::new(Rect::new(0, 0, 100, 60));
            area.set_text("hi");
            for focused in [false, true] {
                let mut pixels = alloc::vec![0u32; 100 * 60];
                let mut surface = Surface::new(&mut pixels, 100, 60, 100).unwrap();
                area.draw(&mut surface, &theme, focused, &mut None, &Format::XRGB8888);
                assert_eq!(pixels[0], if focused { theme.focus } else { theme.button_edge });
                assert_eq!(pixels[100 * 30 + 90], theme.panel);
            }
        }
    }
}
