//! A spin box (widgets-1): a whole number between a least and a most, in
//! steps - typed in its field, or moved with its two buttons or the
//! keys: Up a step more, Down a step less, Page Up and Page Down ten
//! steps. Typing takes only digits and a leading minus; what is typed
//! is checked when it is done (Enter, an arrow, the focus leaving:
//! `commit`) - outside the range it is brought to the nearest end, not a
//! number it goes back to the value as it was.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::{number_text, ControlOutcome, FieldOutcome, TextField};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::Theme;

/// The buttons' width at the right.
const BUTTONS: u32 = 18;

/// A spin box.
pub struct SpinBox {
    pub rect: Rect,
    field: TextField,
    min: i32,
    max: i32,
    step: i32,
    value: i32,
    /// The field's text is not yet the value's.
    typed: bool,
    buttons: u8,
}

impl SpinBox {
    /// A spin box at `rect` from `min` to `max` in `step`s (as a
    /// slider's: nonsense fitted); at `min`, or 0 if that is within.
    pub fn new(rect: Rect, min: i32, max: i32, step: i32) -> SpinBox {
        let max = max.max(min);
        let field = TextField::new(Rect::new(rect.x, rect.y, rect.width.saturating_sub(BUTTONS), rect.height), 11);
        let mut spin = SpinBox { rect, field, min, max, step: step.max(1), value: min, typed: false, buttons: 0 };
        spin.show(if (min..=max).contains(&0) { 0 } else { min });
        spin
    }

    /// Moved or resized (libtaajui's layout).
    pub fn set_rect(&mut self, rect: Rect) {
        // Only the field's place: its text, cursor and selection stay (a
        // layout at every draw must not move the cursor to the end).
        self.rect = rect;
        self.field.rect = Rect::new(rect.x, rect.y, rect.width.saturating_sub(BUTTONS), rect.height);
    }

    pub fn value(&self) -> i32 {
        self.value
    }

    pub fn range(&self) -> (i32, i32, i32) {
        (self.min, self.max, self.step)
    }

    /// What the field shows now (typed, perhaps not yet checked).
    pub fn field_text(&self) -> String {
        self.field.text()
    }

    /// The value set and shown.
    fn show(&mut self, value: i32) {
        self.value = value.clamp(self.min, self.max);
        let mut buffer = [0u8; 12];
        self.field.set_text(number_text(&mut buffer, i64::from(self.value), b""));
        self.typed = false;
    }

    /// Sets the value (kept in the range) as the program asks: no
    /// outcome; what was typed is dropped.
    pub fn set_value(&mut self, value: i32) {
        self.show(value);
    }

    fn change(&mut self, value: i32) -> ControlOutcome {
        let was = self.value;
        let typed = self.typed;
        self.show(value);
        if self.value != was {
            ControlOutcome::Changed
        } else if typed {
            // The field shows the value again: redrawn.
            ControlOutcome::Redraw
        } else {
            ControlOutcome::Nothing
        }
    }

    /// What was typed checked and taken: a number within the range as it
    /// is, one outside at the nearest end, anything else dropped (the
    /// value as it was shown again). `Changed` if the value changed.
    pub fn commit(&mut self) -> ControlOutcome {
        if !self.typed {
            return ControlOutcome::Nothing;
        }
        let text = self.field.text();
        let value = match text.parse::<i64>() {
            // At most 11 characters: every run of digits fits an i64.
            Ok(number) => number.clamp(i64::from(self.min), i64::from(self.max)) as i32,
            Err(_) => self.value,
        };
        self.change(value)
    }

    /// `steps` steps more (or fewer), from what was typed if it was.
    fn by(&mut self, steps: i64) -> ControlOutcome {
        let committed = self.commit();
        let value = (i64::from(self.value) + steps * i64::from(self.step)).clamp(i64::from(self.min), i64::from(self.max));
        match self.change(value as i32) {
            ControlOutcome::Nothing => committed,
            outcome => outcome,
        }
    }

    /// A key, to the spin box with the focus.
    pub fn key(&mut self, key: Key, shift: bool) -> ControlOutcome {
        match key {
            Key::Up => self.by(1),
            Key::Down => self.by(-1),
            Key::PageUp => self.by(10),
            Key::PageDown => self.by(-10),
            Key::Enter => self.commit(),
            // Only what makes a number: digits, a minus first.
            Key::Char(c) if !(c.is_ascii_digit() || (c == '-' && self.field.cursor() == 0 && self.min < 0)) => ControlOutcome::Nothing,
            key => match self.field.key(key, shift) {
                FieldOutcome::Changed => {
                    self.typed = true;
                    ControlOutcome::Redraw
                }
                FieldOutcome::Moved => ControlOutcome::Redraw,
                _ => ControlOutcome::Nothing,
            },
        }
    }

    /// The up button's and the down button's places.
    pub fn button_rects(&self) -> (Rect, Rect) {
        let r = self.rect;
        let x = r.x + r.width.saturating_sub(BUTTONS) as i32;
        let half = r.height / 2;
        (Rect::new(x, r.y, BUTTONS.min(r.width), half), Rect::new(x, r.y + half as i32, BUTTONS.min(r.width), r.height - half))
    }

    /// The pointer: a press on a button steps, on the field places the
    /// cursor.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if !pressed {
            return ControlOutcome::Nothing;
        }
        let (up, down) = self.button_rects();
        if up.contains(x, y) {
            self.by(1)
        } else if down.contains(x, y) {
            self.by(-1)
        } else if self.field.rect.contains(x, y) {
            self.field.click(x);
            ControlOutcome::Redraw
        } else {
            ControlOutcome::Nothing
        }
    }

    /// The field as a text field is drawn (its ring the accent's with the
    /// focus), and the two buttons on a button's face with an arrow each.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        self.field.draw(surface, theme, focused, glyphs, format);
        let (up, down) = self.button_rects();
        for (r, pointing_up) in [(up, true), (down, false)] {
            let face = super::edge_and_face(surface, r, theme, false);
            surface.fill(face, theme.button);
            // A small triangle, 7 wide, 4 high.
            let cx = r.x + (r.width / 2) as i32;
            let cy = r.y + (r.height / 2) as i32 - 2;
            for row in 0..4i32 {
                let half = if pointing_up { row } else { 3 - row };
                surface.fill(Rect::new(cx - half, cy + row, (2 * half + 1) as u32, 1), theme.button_text);
            }
        }
    }

    /// What the screen reader says: "12, spin box, 0 to 99".
    pub fn spoken(&self) -> String {
        alloc::format!("{}, spin box, {} to {}", self.value, self.min, self.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn spin() -> SpinBox {
        SpinBox::new(Rect::new(0, 0, 100, 28), -10, 99, 3)
    }

    fn typed(s: &mut SpinBox, text: &str) {
        for c in text.chars() {
            s.key(Key::Char(c), false);
        }
    }

    #[test]
    fn steps_and_limits() {
        let mut s = spin();
        assert_eq!(s.value(), 0, "0 is within");
        assert_eq!(s.field_text(), "0");
        assert_eq!(s.spoken(), "0, spin box, -10 to 99");
        assert_eq!(s.key(Key::Up, false), ControlOutcome::Changed);
        assert_eq!(s.value(), 3);
        assert_eq!(s.key(Key::PageUp, false), ControlOutcome::Changed);
        assert_eq!(s.value(), 33);
        assert_eq!(s.key(Key::PageUp, false), ControlOutcome::Changed);
        assert_eq!(s.key(Key::PageUp, false), ControlOutcome::Changed);
        assert_eq!(s.value(), 93);
        assert_eq!(s.key(Key::PageUp, false), ControlOutcome::Changed);
        assert_eq!(s.value(), 99, "at the most");
        assert_eq!(s.key(Key::Up, false), ControlOutcome::Nothing);
        assert_eq!(s.field_text(), "99");
        s.set_value(-100);
        assert_eq!(s.value(), -10);
        assert_eq!(s.field_text(), "-10");
        assert_eq!(s.key(Key::Down, false), ControlOutcome::Nothing);
        assert_eq!(SpinBox::new(Rect::new(0, 0, 60, 20), 5, 9, 1).value(), 5, "0 not within: the least");
        assert_eq!(SpinBox::new(Rect::new(0, 0, 60, 20), 5, 1, 0).range(), (5, 5, 1));
    }

    #[test]
    fn typing_is_checked_when_it_is_done() {
        let mut s = spin();
        s.key(Key::Backspace, false);
        typed(&mut s, "4x2");
        assert_eq!(s.field_text(), "42", "only digits");
        assert_eq!(s.value(), 0, "not yet");
        assert_eq!(s.key(Key::Enter, false), ControlOutcome::Changed);
        assert_eq!(s.value(), 42);
        assert_eq!(s.key(Key::Enter, false), ControlOutcome::Nothing);
        // Too big: the most.
        typed(&mut s, "7");
        assert_eq!(s.field_text(), "427");
        assert_eq!(s.commit(), ControlOutcome::Changed);
        assert_eq!(s.value(), 99);
        assert_eq!(s.field_text(), "99");
        // A minus only first, and only when the range has negatives.
        s.key(Key::Home, false);
        typed(&mut s, "-");
        s.key(Key::End, false);
        typed(&mut s, "-");
        assert_eq!(s.field_text(), "-99");
        assert_eq!(s.commit(), ControlOutcome::Changed);
        assert_eq!(s.value(), -10);
        let mut plus = SpinBox::new(Rect::new(0, 0, 60, 20), 0, 9, 1);
        plus.key(Key::Home, false);
        typed(&mut plus, "-");
        assert_eq!(plus.field_text(), "0");
        // Not a number: back to the value.
        s.key(Key::Backspace, false);
        s.key(Key::Backspace, false);
        assert_eq!(s.field_text(), "-");
        assert_eq!(s.commit(), ControlOutcome::Redraw, "shown again, unchanged");
        assert_eq!(s.field_text(), "-10");
        // Far too long: the end it points to.
        typed(&mut s, "99999999999999999999");
        assert_eq!(s.field_text(), "-1099999999", "the field's eleven characters");
        s.set_value(5);
        s.key(Key::Backspace, false);
        typed(&mut s, "1");
        assert_eq!(s.key(Key::Up, false), ControlOutcome::Changed, "typed, then a step from it");
        assert_eq!(s.value(), 4);
        s.key(Key::Left, false);
        assert_eq!(s.key(Key::Left, false), ControlOutcome::Redraw, "the cursor moved");
        assert_eq!(s.key(Key::Tab, false), ControlOutcome::Nothing);
    }

    #[test]
    fn the_buttons_step() {
        let mut s = spin();
        let (up, down) = s.button_rects();
        assert_eq!(up, Rect::new(82, 0, 18, 14));
        assert_eq!(down, Rect::new(82, 14, 18, 14));
        assert_eq!(s.pointer(90, 5, LEFT), ControlOutcome::Changed);
        assert_eq!(s.pointer(90, 5, LEFT), ControlOutcome::Nothing, "held");
        s.pointer(90, 5, 0);
        assert_eq!(s.value(), 3);
        assert_eq!(s.pointer(90, 20, LEFT), ControlOutcome::Changed);
        s.pointer(0, 0, 0);
        assert_eq!(s.value(), 0);
        assert_eq!(s.pointer(10, 10, LEFT), ControlOutcome::Redraw, "the field");
        s.pointer(0, 0, 0);
        assert_eq!(s.pointer(500, 10, LEFT), ControlOutcome::Nothing);
        s.set_rect(Rect::new(10, 10, 80, 28));
        assert_eq!(s.button_rects().0.x, 72);
        assert_eq!(s.field_text(), "0");
    }

    #[test]
    fn drawn_in_the_theme() {
        for theme in [Theme::new(Format::XRGB8888), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), Theme::new(Format::XRGB8888).accented(Format::XRGB8888, 0x2B6CB0)] {
            let (w, h) = (100u32, 28u32);
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let s = spin();
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            s.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            let at = |x: u32, y: u32| pixels[(y * w + x) as usize];
            assert_eq!(at(0, 0), theme.role(Role::Focus), "the field's ring");
            assert_eq!(at(84, 2), theme.role(Role::Button));
            assert_eq!(at(91, 5), theme.role(Role::ButtonText), "the up arrow's tip");
            assert_eq!(at(82, 0), theme.role(Role::Edge));
        }
    }
}
