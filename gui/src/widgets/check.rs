//! A check box (widgets-1, toolkit 3.3): a square mark and its text, on
//! or off. Space toggles it (Enter is left to the form: it submits); a
//! press on the mark or the text toggles it. libtaajui's check box
//! (`taaj_ui_check_*`) draws the same, with this.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::{text_line, ControlOutcome, CELL_WIDTH};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{Metric, Theme};

/// The mark's side, in pixels.
const MARK: u32 = 16;

/// A check box.
pub struct CheckBox {
    /// Its place: the mark at the left, the text after it.
    pub rect: Rect,
    label: String,
    checked: bool,
    /// The left button at the last report.
    buttons: u8,
}

impl CheckBox {
    pub fn new(rect: Rect, label: &str, checked: bool) -> CheckBox {
        CheckBox { rect, label: String::from(label), checked, buttons: 0 }
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn is_checked(&self) -> bool {
        self.checked
    }

    /// On or off, as the program asks - no outcome.
    pub fn set_checked(&mut self, checked: bool) {
        self.checked = checked;
    }

    /// Space toggles: `Changed`.
    pub fn key(&mut self, key: Key) -> ControlOutcome {
        match key {
            Key::Char(' ') => {
                self.checked = !self.checked;
                ControlOutcome::Changed
            }
            _ => ControlOutcome::Nothing,
        }
    }

    /// A press on it toggles: `Changed`.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if pressed && self.rect.contains(x, y) {
            self.checked = !self.checked;
            return ControlOutcome::Changed;
        }
        ControlOutcome::Nothing
    }

    /// The mark's place: at the left, in the middle of the height.
    pub fn mark_rect(&self) -> Rect {
        Rect::new(self.rect.x + 2, self.rect.y + (self.rect.height.saturating_sub(MARK) / 2) as i32, MARK, MARK)
    }

    /// The mark - its edge in the accent's focus shade with the focus
    /// (else the edge colour), filled with the accent's shade and a
    /// tick in the panel's colour when on - and its text, underlined in
    /// the focus shade with the focus, so the ring shows in one colour
    /// too.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.panel);
        let mark = self.mark_rect();
        let edge = if focused { 2 } else { 1 };
        surface.fill(mark, if focused { theme.focus } else { theme.button_edge });
        let inside = Rect::new(mark.x + edge, mark.y + edge, MARK - 2 * edge as u32, MARK - 2 * edge as u32);
        surface.fill(inside, if self.checked { theme.focus } else { theme.panel });
        if self.checked {
            // A tick: a short stroke down-right, a long one up-right.
            for i in 0..4 {
                surface.fill(Rect::new(mark.x + 3 + i, mark.y + 7 + i, 2, 2), theme.panel);
            }
            for i in 0..7 {
                surface.fill(Rect::new(mark.x + 6 + i, mark.y + 10 - i, 2, 2), theme.panel);
            }
        }
        let line = theme.metric(Metric::TextHeight);
        let tx = mark.x + MARK as i32 + 8;
        let ty = self.rect.y + (self.rect.height.saturating_sub(line) / 2) as i32;
        let room = (self.rect.x + self.rect.width as i32 - tx).max(0) as u32;
        let drawn = text_line(surface, tx, ty, &self.label, (room / CELL_WIDTH) as usize, theme.text, glyphs, format);
        if focused {
            surface.fill(Rect::new(tx, ty + line as i32 + 1, drawn, 2), theme.focus);
        }
    }

    /// What the screen reader says: its text, "check box", on or off.
    pub fn spoken(&self) -> String {
        alloc::format!("{}, check box, {}", self.label, if self.checked { "checked" } else { "not checked" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn at(pixels: &[u32], x: i32, y: i32) -> u32 {
        pixels[(y * 200 + x) as usize]
    }

    #[test]
    fn a_check_box_toggles_by_space_and_press_and_says_so() {
        let mut check = CheckBox::new(Rect::new(10, 10, 150, 28), "Loud", false);
        assert_eq!(check.spoken(), "Loud, check box, not checked");
        assert_eq!(check.key(Key::Enter), ControlOutcome::Nothing, "Enter is the form's");
        assert_eq!(check.key(Key::Char(' ')), ControlOutcome::Changed);
        assert!(check.is_checked());
        assert_eq!(check.spoken(), "Loud, check box, checked");
        // A press toggles; held, moved or let go, nothing more; outside,
        // nothing.
        assert_eq!(check.pointer(100, 20, LEFT), ControlOutcome::Changed);
        assert_eq!(check.pointer(101, 20, LEFT), ControlOutcome::Nothing);
        assert_eq!(check.pointer(101, 20, 0), ControlOutcome::Nothing);
        assert!(!check.is_checked());
        assert_eq!(check.pointer(300, 20, LEFT), ControlOutcome::Nothing);
        check.set_checked(true);
        assert_eq!(check.label(), "Loud");
        assert!(check.is_checked());
    }

    #[test]
    fn a_check_box_is_drawn_in_the_theme_s_roles() {
        for theme in [Theme::new(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888)] {
            for (checked, focused) in [(false, false), (true, false), (true, true), (false, true)] {
                let check = CheckBox::new(Rect::new(10, 10, 150, 28), "Loud", checked);
                let mut pixels = alloc::vec![0u32; 200 * 50];
                let mut surface = Surface::new(&mut pixels, 200, 50, 200).unwrap();
                check.draw(&mut surface, &theme, focused, &mut None, &Format::XRGB8888);
                let mark = check.mark_rect();
                let edge = if focused { Role::Accent } else { Role::Edge };
                assert_eq!(at(&pixels, mark.x, mark.y), theme.role(edge));
                // Inside the mark, away from the tick: on, the accent.
                let inside = at(&pixels, mark.x + 12, mark.y + 3);
                assert_eq!(inside, if checked { theme.focus } else { theme.panel });
                // The tick in the panel's colour when on, on the accent.
                if checked {
                    assert_eq!(at(&pixels, mark.x + 4, mark.y + 8), theme.panel);
                }
                assert_eq!(at(&pixels, 5, 5), 0, "nothing outside");
                assert_eq!(at(&pixels, 159, 11), theme.panel);
            }
        }
    }
}
