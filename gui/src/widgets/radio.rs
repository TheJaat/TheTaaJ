//! Radio buttons (widgets-1): a group of options, one chosen - one stop
//! of the Tab order, the arrows moving the choice within it (Up and
//! Left back, Down and Right on, round at the ends; Home and End), as
//! every desktop's radio group does. A press on an option chooses it.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use super::{text_line, ControlOutcome, CELL_WIDTH};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{Metric, Theme};

/// The round mark's side, in pixels.
const MARK: u32 = 16;

/// A group of radio buttons.
pub struct RadioGroup {
    /// The group's place; the options are laid out inside it.
    pub rect: Rect,
    options: Vec<String>,
    chosen: Option<usize>,
    /// One under another (true), or side by side.
    vertical: bool,
    /// The left button at the last report.
    buttons: u8,
}

impl RadioGroup {
    /// `options` in `rect`, one under another or side by side; the first
    /// chosen.
    pub fn new(rect: Rect, options: &[&str], vertical: bool) -> RadioGroup {
        let options: Vec<String> = options.iter().map(|&o| String::from(o)).collect();
        let chosen = (!options.is_empty()).then_some(0);
        RadioGroup { rect, options, chosen, vertical, buttons: 0 }
    }

    pub fn options(&self) -> &[String] {
        &self.options
    }

    /// An option added at the end; the first is chosen when it comes.
    pub fn push(&mut self, option: &str) -> usize {
        self.options.push(String::from(option));
        self.chosen.get_or_insert(0);
        self.options.len() - 1
    }

    /// One under another (or side by side).
    pub fn is_vertical(&self) -> bool {
        self.vertical
    }

    pub fn selected(&self) -> Option<usize> {
        self.chosen
    }

    /// Chooses option `index` (past the end: the last), as the program
    /// asks - no outcome.
    pub fn select(&mut self, index: usize) {
        if !self.options.is_empty() {
            self.chosen = Some(index.min(self.options.len() - 1));
        }
    }

    /// Where option `index` is: its mark and its text. One under
    /// another, a list's row each; side by side, as wide as its text.
    pub fn option_rect(&self, index: usize) -> Option<Rect> {
        if index >= self.options.len() {
            return None;
        }
        let row = crate::toolkit::text_height() + 8;
        if self.vertical {
            return Some(Rect::new(self.rect.x, self.rect.y + (index as u32 * row) as i32, self.rect.width, row));
        }
        let width = |option: &String| MARK + 8 + option.chars().count() as u32 * CELL_WIDTH + 16;
        let x: u32 = self.options[..index].iter().map(width).sum();
        // Cut at the group's end: options past it are not drawn or
        // pressed.
        let place = Rect::new(self.rect.x + x as i32, self.rect.y, width(&self.options[index]), self.rect.height.max(row));
        let cut = place.clip(&self.rect);
        (!cut.is_empty()).then_some(cut)
    }

    fn choose(&mut self, index: usize) -> ControlOutcome {
        if self.chosen == Some(index) {
            return ControlOutcome::Nothing;
        }
        self.chosen = Some(index);
        ControlOutcome::Selected(index)
    }

    /// A key, to the group with the focus.
    pub fn key(&mut self, key: Key) -> ControlOutcome {
        let count = self.options.len();
        if count == 0 {
            return ControlOutcome::Nothing;
        }
        let at = self.chosen.unwrap_or(0);
        match key {
            Key::Up | Key::Left => self.choose((at + count - 1) % count),
            Key::Down | Key::Right => self.choose((at + 1) % count),
            Key::Home => self.choose(0),
            Key::End => self.choose(count - 1),
            _ => ControlOutcome::Nothing,
        }
    }

    /// The pointer: a press on an option chooses it.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if !pressed {
            return ControlOutcome::Nothing;
        }
        match (0..self.options.len()).find(|&i| self.option_rect(i).is_some_and(|r| r.contains(x, y))) {
            // Pressed on the one chosen: drawn again, for the focus.
            Some(index) => match self.choose(index) {
                ControlOutcome::Nothing => ControlOutcome::Redraw,
                outcome => outcome,
            },
            None => ControlOutcome::Nothing,
        }
    }

    /// Each option: a round mark - its edge the accent's for the chosen
    /// one when the group has the focus, a dot in the accent's shade in
    /// the chosen one - and its text. The chosen option's text is
    /// underlined with the focus, so the ring shows even in one colour.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.panel);
        let line = theme.metric(Metric::TextHeight);
        for (index, option) in self.options.iter().enumerate() {
            let Some(r) = self.option_rect(index) else { continue };
            let chosen = self.chosen == Some(index);
            // The ring shows on the chosen one, or the first when none is.
            let ringed = focused && (chosen || (self.chosen.is_none() && index == 0));
            let my = r.y + (r.height.saturating_sub(MARK) / 2) as i32;
            let mark = Rect::new(r.x + 2, my, MARK, MARK);
            disc(surface, mark, if ringed { theme.focus } else { theme.button_edge });
            disc(surface, Rect::new(mark.x + 2, mark.y + 2, MARK - 4, MARK - 4), theme.panel);
            if chosen {
                disc(surface, Rect::new(mark.x + 4, mark.y + 4, MARK - 8, MARK - 8), theme.focus);
            }
            let tx = mark.x + MARK as i32 + 8;
            let ty = r.y + (r.height.saturating_sub(line) / 2) as i32;
            let room = (r.x + r.width as i32 - tx).max(0) as u32;
            let drawn = text_line(surface, tx, ty, option, (room / CELL_WIDTH) as usize, theme.text, glyphs, format);
            if ringed {
                surface.fill(Rect::new(tx, ty + line as i32 + 1, drawn, 2), theme.focus);
            }
        }
    }

    /// What the screen reader says: the chosen option, "radio button", "checked",
    /// its place.
    pub fn spoken(&self) -> String {
        match self.chosen {
            Some(i) => alloc::format!("{}, radio button, checked, {} of {}", self.options[i], i + 1, self.options.len()),
            None => String::from("radio buttons, none"),
        }
    }
}

/// A filled circle inside `r` (its width the diameter), row by row.
pub(crate) fn disc(surface: &mut Surface, r: Rect, colour: u32) {
    let d = r.width as i64;
    if d == 0 {
        return;
    }
    // Twice the coordinates, so the centre of an even circle is whole.
    for row in 0..d {
        let dy = 2 * row + 1 - d;
        // The next pixel out from the middle has its centre at 2 * half + 1
        // (an even width: no middle pixel) or 2 * half + 2 (odd: past the
        // middle one), in twice the coordinates.
        let odd = d % 2;
        let mut half = 0;
        while (2 * half + 1 + odd) * (2 * half + 1 + odd) + dy * dy <= d * d {
            half += 1;
        }
        // half: pixels each side of the middle that lie inside.
        let span = (2 * half) as u32 + (d as u32 % 2);
        let x = r.x + ((d as u32 - span) / 2) as i32;
        surface.fill(Rect::new(x, r.y + row as i32, span, 1), colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::{text_height, Role};

    fn sizes() -> RadioGroup {
        RadioGroup::new(Rect::new(10, 10, 200, 90), &["Small", "Medium", "Large"], true)
    }

    #[test]
    fn the_arrows_move_the_choice_round_and_a_press_chooses() {
        let mut r = sizes();
        assert_eq!(r.selected(), Some(0));
        assert_eq!(r.spoken(), "Small, radio button, checked, 1 of 3");
        assert_eq!(r.key(Key::Down), ControlOutcome::Selected(1));
        assert_eq!(r.key(Key::Right), ControlOutcome::Selected(2));
        assert_eq!(r.key(Key::Down), ControlOutcome::Selected(0), "round");
        assert_eq!(r.key(Key::Up), ControlOutcome::Selected(2), "round back");
        assert_eq!(r.key(Key::Left), ControlOutcome::Selected(1));
        assert_eq!(r.key(Key::Home), ControlOutcome::Selected(0));
        assert_eq!(r.key(Key::Home), ControlOutcome::Nothing);
        assert_eq!(r.key(Key::End), ControlOutcome::Selected(2));
        assert_eq!(r.key(Key::Enter), ControlOutcome::Nothing);
        let second = r.option_rect(1).unwrap();
        assert_eq!(second, Rect::new(10, 10 + (text_height() + 8) as i32, 200, text_height() + 8));
        assert_eq!(r.pointer(second.x + 30, second.y + 5, LEFT), ControlOutcome::Selected(1));
        assert_eq!(r.pointer(second.x + 30, second.y + 5, LEFT), ControlOutcome::Nothing, "held: no new press");
        r.pointer(0, 0, 0);
        assert_eq!(r.pointer(second.x + 30, second.y + 5, LEFT), ControlOutcome::Redraw, "the chosen one again");
        r.pointer(0, 0, 0);
        assert_eq!(r.pointer(500, 500, LEFT), ControlOutcome::Nothing);
        assert_eq!(r.option_rect(3), None);
        r.select(9);
        assert_eq!(r.selected(), Some(2));
    }

    #[test]
    fn side_by_side_each_is_as_wide_as_its_text() {
        let r = RadioGroup::new(Rect::new(0, 0, 400, 24), &["On", "Off"], false);
        let first = r.option_rect(0).unwrap();
        let second = r.option_rect(1).unwrap();
        assert_eq!(first.width, MARK + 8 + 2 * CELL_WIDTH + 16);
        assert_eq!(second.x, first.width as i32);
        let mut empty = RadioGroup::new(Rect::new(0, 0, 100, 24), &[], false);
        assert_eq!(empty.selected(), None);
        assert_eq!(empty.key(Key::Down), ControlOutcome::Nothing);
        assert_eq!(empty.spoken(), "radio buttons, none");
        empty.select(1);
        assert_eq!(empty.selected(), None);
        assert_eq!(empty.push("A"), 0);
        assert_eq!(empty.selected(), Some(0));
        assert_eq!(empty.push("B"), 1);
        assert_eq!(empty.selected(), Some(0));
        assert_eq!(empty.options().len(), 2);
    }

    #[test]
    fn the_chosen_dot_and_the_ring_are_the_accent_s() {
        for theme in [Theme::new(Format::XRGB8888), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), Theme::new(Format::XRGB8888).accented(Format::XRGB8888, 0x2B6CB0)] {
            let (w, h) = (220u32, 110u32);
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let at = |pixels: &[u32], x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            let mut r = sizes();
            r.key(Key::Down);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            r.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            let chosen = r.option_rect(1).unwrap();
            let my = chosen.y + (chosen.height as i32 - MARK as i32) / 2;
            let centre = (chosen.x + 2 + MARK as i32 / 2, my + MARK as i32 / 2);
            assert_eq!(at(&pixels, centre.0, centre.1), theme.role(Role::Accent), "the dot");
            assert_eq!(at(&pixels, centre.0, my), theme.role(Role::Focus), "the ring's top, focused");
            let other = r.option_rect(0).unwrap();
            let oy = other.y + (other.height as i32 - MARK as i32) / 2;
            assert_eq!(at(&pixels, other.x + 2 + MARK as i32 / 2, oy + MARK as i32 / 2), theme.role(Role::Window), "no dot");
            assert_eq!(at(&pixels, other.x + 2 + MARK as i32 / 2, oy), theme.role(Role::Edge));
            assert_eq!(at(&pixels, other.x + 2, oy), theme.role(Role::Window), "round: the square's corner is not drawn");
            // The underline of the chosen text.
            let tx = chosen.x + 2 + MARK as i32 + 8;
            let ty = chosen.y + (chosen.height as i32 - text_height() as i32) / 2 + text_height() as i32 + 1;
            assert_eq!(at(&pixels, tx, ty), theme.role(Role::Focus));
            // Unfocused: the ring in the edge colour, no underline.
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            r.draw(&mut surface, &theme, false, &mut None, &Format::XRGB8888);
            assert_eq!(at(&pixels, centre.0, my), theme.role(Role::Edge));
            assert_eq!(at(&pixels, tx, ty), theme.role(Role::Window));
            assert_eq!(at(&pixels, centre.0, centre.1), theme.role(Role::Accent), "still chosen");
        }
    }

    #[test]
    fn a_disc_is_round_and_symmetric() {
        for d in [1u32, 2, 5, 8, 16] {
            let mut pixels = alloc::vec![0u32; (d * d) as usize];
            let mut surface = Surface::new(&mut pixels, d, d, d as usize).unwrap();
            disc(&mut surface, Rect::new(0, 0, d, d), 1);
            for y in 0..d {
                for x in 0..d {
                    let p = pixels[(y * d + x) as usize];
                    assert_eq!(p, pixels[(y * d + (d - 1 - x)) as usize], "{d}: left-right");
                    assert_eq!(p, pixels[((d - 1 - y) * d + x) as usize], "{d}: top-bottom");
                }
            }
            assert_eq!(pixels[((d / 2) * d + d / 2) as usize], 1, "{d}: the middle");
        }
        let mut pixels = alloc::vec![0u32; 256];
        let mut surface = Surface::new(&mut pixels, 16, 16, 16).unwrap();
        disc(&mut surface, Rect::new(0, 0, 16, 16), 1);
        disc(&mut surface, Rect::new(0, 0, 0, 0), 2);
        assert_eq!(pixels[0], 0, "the corner is outside; an empty rect draws nothing");
    }
}
