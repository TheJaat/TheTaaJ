//! A toolbar and a status bar (widgets-1).
//!
//! The toolbar: a row of buttons along the window's top, one stop of the
//! Tab order - Left and Right (Home, End) move between its buttons,
//! Enter or space presses the lit one, as every desktop's toolbar does.
//! A press on a button presses it. Buttons past the bar's right end are
//! neither drawn nor reached (the program makes the bar wide enough).
//!
//! The status bar: a line of text along the window's bottom, set by the
//! program, never focused.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use super::{text_line, ControlOutcome, CELL_WIDTH};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Metric, Theme};

/// The room round a button's label, each side; between buttons.
const PAD: u32 = 10;
const GAP: u32 = 4;

/// A toolbar.
pub struct Toolbar {
    pub rect: Rect,
    labels: Vec<String>,
    /// The button the keys are on.
    lit: usize,
    /// The button pressed and held, drawn pressed until let go.
    held: Option<usize>,
    buttons: u8,
}

impl Toolbar {
    /// A toolbar at `rect` with a button for each label.
    pub fn new(rect: Rect, labels: &[&str]) -> Toolbar {
        Toolbar { rect, labels: labels.iter().map(|&l| String::from(l)).collect(), lit: 0, held: None, buttons: 0 }
    }

    /// The bar's height for text of the theme's.
    pub fn height() -> u32 {
        text_height() + 16
    }

    /// A button added at the end: its index.
    pub fn push(&mut self, label: &str) -> usize {
        self.labels.push(String::from(label));
        self.labels.len() - 1
    }

    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// The button the keys are on (one shown, if any is).
    pub fn lit(&self) -> usize {
        self.lit.min(self.shown().saturating_sub(1))
    }

    /// How many buttons fit in the bar: the first ones, whole.
    pub fn shown(&self) -> usize {
        let right = self.rect.x + self.rect.width as i32;
        (0..self.labels.len()).take_while(|&i| self.button_rect(i).is_some_and(|b| b.x + b.width as i32 <= right)).count()
    }

    /// The width that shows every button.
    pub fn natural_width(&self) -> u32 {
        self.labels.iter().map(|l| l.chars().count() as u32 * CELL_WIDTH + 2 * PAD + GAP).sum::<u32>() + GAP
    }

    /// Where button `index` is.
    pub fn button_rect(&self, index: usize) -> Option<Rect> {
        let width = |label: &String| label.chars().count() as u32 * CELL_WIDTH + 2 * PAD;
        let label = self.labels.get(index)?;
        let x: u32 = self.labels[..index].iter().map(|l| width(l) + GAP).sum();
        Some(Rect::new(self.rect.x + (GAP + x) as i32, self.rect.y + 3, width(label), self.rect.height.saturating_sub(6)))
    }

    /// A key, to the toolbar with the focus.
    pub fn key(&mut self, key: Key) -> ControlOutcome {
        let count = self.shown();
        if count == 0 {
            return ControlOutcome::Nothing;
        }
        // Moved or resized smaller since: back on a button shown.
        self.lit = self.lit.min(count - 1);
        let to = match key {
            Key::Left => (self.lit + count - 1) % count,
            Key::Right => (self.lit + 1) % count,
            Key::Home => 0,
            Key::End => count - 1,
            Key::Enter | Key::Char(' ') => return ControlOutcome::Activated(self.lit.min(count - 1)),
            _ => return ControlOutcome::Nothing,
        };
        if to == self.lit {
            return ControlOutcome::Nothing;
        }
        self.lit = to;
        ControlOutcome::Redraw
    }

    /// The pointer: a button pressed where the press went down and is let
    /// go (as `toolkit::Button`), the keys moved to it.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        let released = buttons & LEFT == 0 && self.buttons & LEFT != 0;
        self.buttons = buttons;
        let under = (0..self.shown()).find(|&i| self.button_rect(i).is_some_and(|r| r.contains(x, y)));
        if pressed {
            self.held = under;
            if let Some(index) = under {
                self.lit = index;
                return ControlOutcome::Redraw;
            }
            return ControlOutcome::Nothing;
        }
        if released {
            let held = self.held.take();
            return match held {
                Some(index) if under == Some(index) => ControlOutcome::Activated(index),
                Some(_) => ControlOutcome::Redraw,
                None => ControlOutcome::Nothing,
            };
        }
        ControlOutcome::Nothing
    }

    /// The bar in the band's colours: each button flat, on a button's
    /// face when held; the lit one, with the focus, ringed in the accent's
    /// shade, 2 pixels. A line in the border colour under the bar.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        surface.fill(r, theme.panel);
        surface.fill(Rect::new(r.x, r.y + r.height as i32 - 1, r.width, 1), theme.border);
        let line = theme.metric(Metric::TextHeight);
        let shown = self.shown();
        let lit = self.lit();
        for (index, label) in self.labels.iter().enumerate().take(shown) {
            let Some(b) = self.button_rect(index) else { continue };
            let held = self.held == Some(index);
            if focused && index == lit {
                let face = super::edge_and_face(surface, b, theme, true);
                surface.fill(face, if held { theme.button_pressed } else { theme.panel });
            } else if held {
                surface.fill(b, theme.button_pressed);
            }
            let ty = b.y + (b.height.saturating_sub(line) / 2) as i32;
            // On a pressed face, the text colour the theme pairs with it.
            let colour = if held { theme.button_text } else { theme.text };
            text_line(surface, b.x + PAD as i32, ty, label, label.chars().count(), colour, glyphs, format);
        }
    }

    /// What the screen reader says: the lit button, "toolbar button", its
    /// place.
    pub fn spoken(&self) -> String {
        let shown = self.shown();
        if shown == 0 {
            return String::from("toolbar, empty");
        }
        let lit = self.lit.min(shown - 1);
        alloc::format!("{}, toolbar button, {} of {}", self.labels[lit], lit + 1, shown)
    }
}

/// A status bar.
pub struct StatusBar {
    pub rect: Rect,
    text: String,
}

impl StatusBar {
    pub fn new(rect: Rect) -> StatusBar {
        StatusBar { rect, text: String::new() }
    }

    /// The bar's height for text of the theme's.
    pub fn height() -> u32 {
        text_height() + 8
    }

    /// New text (the old string's room reused).
    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// A line in the border colour above, the text in the text colour.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        surface.fill(r, theme.panel);
        surface.fill(Rect::new(r.x, r.y, r.width, 1), theme.border);
        let line = theme.metric(Metric::TextHeight);
        let ty = r.y + 1 + (r.height.saturating_sub(line + 1) / 2) as i32;
        let cells = (r.width.saturating_sub(16) / CELL_WIDTH) as usize;
        text_line(surface, r.x + 8, ty, &self.text, cells, theme.text, glyphs, format);
    }

    /// What the screen reader says: "status: TEXT".
    pub fn spoken(&self) -> String {
        alloc::format!("status: {}", self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn bar() -> Toolbar {
        Toolbar::new(Rect::new(0, 0, 300, Toolbar::height()), &["New", "Open", "Save"])
    }

    #[test]
    fn arrows_move_and_enter_presses() {
        let mut t = bar();
        assert_eq!(t.spoken(), "New, toolbar button, 1 of 3");
        assert_eq!(t.key(Key::Enter), ControlOutcome::Activated(0));
        assert_eq!(t.key(Key::Right), ControlOutcome::Redraw);
        assert_eq!(t.key(Key::Char(' ')), ControlOutcome::Activated(1));
        assert_eq!(t.key(Key::End), ControlOutcome::Redraw);
        assert_eq!(t.key(Key::End), ControlOutcome::Nothing);
        assert_eq!(t.key(Key::Right), ControlOutcome::Redraw, "round");
        assert_eq!(t.lit(), 0);
        assert_eq!(t.key(Key::Left), ControlOutcome::Redraw);
        assert_eq!(t.lit(), 2);
        assert_eq!(t.key(Key::Home), ControlOutcome::Redraw);
        assert_eq!(t.key(Key::Down), ControlOutcome::Nothing);
        let mut empty = Toolbar::new(Rect::new(0, 0, 10, 10), &[]);
        assert_eq!(empty.key(Key::Enter), ControlOutcome::Nothing);
        assert_eq!(empty.spoken(), "toolbar, empty");
        assert_eq!(empty.push("Cut"), 0);
        assert_eq!(empty.labels().len(), 1);
    }

    #[test]
    fn buttons_past_the_end_are_neither_drawn_nor_reached() {
        let mut t = bar();
        assert_eq!(t.shown(), 3);
        assert_eq!(t.natural_width(), t.button_rect(2).map(|b| (b.x + b.width as i32) as u32 + GAP).unwrap());
        t.key(Key::End);
        t.rect.width = t.button_rect(1).map(|b| (b.x + b.width as i32) as u32).unwrap();
        assert_eq!(t.shown(), 2);
        assert_eq!(t.spoken(), "Open, toolbar button, 2 of 2", "the keys back on one shown");
        assert_eq!(t.key(Key::Right), ControlOutcome::Redraw);
        assert_eq!(t.lit(), 0, "round the two shown");
        let save = t.button_rect(2).unwrap();
        t.pointer(save.x + 1, save.y + 1, LEFT);
        assert_eq!(t.pointer(save.x + 1, save.y + 1, 0), ControlOutcome::Nothing, "not pressed");
        t.rect.width = 5;
        assert_eq!(t.shown(), 0);
        assert_eq!(t.key(Key::Enter), ControlOutcome::Nothing);
    }

    #[test]
    fn in_a_form_the_toolbar_is_one_stop_and_the_status_bar_none() {
        use crate::widgets::{Control, Form, FormEvent, Widget};
        let mut form = Form::new(alloc::vec![Widget::Field(crate::widgets::TextField::new(Rect::new(0, 40, 100, 24), 8))]);
        let tools = form.add(Control::Toolbar(bar()));
        let status = form.add(Control::Status(StatusBar::new(Rect::new(0, 80, 300, StatusBar::height()))));
        assert_eq!(form.focus(), Some(0));
        assert_eq!(form.key(Key::Tab, false), FormEvent::Redraw);
        assert_eq!(form.focus(), Some(tools));
        assert_eq!(form.spoken().as_deref(), Some("New, toolbar button, 1 of 3"));
        assert_eq!(form.key(Key::Right, false), FormEvent::Redraw);
        assert_eq!(form.key(Key::Enter, false), FormEvent::Activated(tools, 1));
        assert_eq!(form.key(Key::Tab, false), FormEvent::Redraw);
        assert_eq!(form.focus(), Some(0), "the status bar is no stop");
        let save = match form.control(tools) {
            Some(Control::Toolbar(t)) => t.button_rect(2).unwrap(),
            _ => unreachable!(),
        };
        form.pointer(save.x + 1, save.y + 1, LEFT);
        assert_eq!(form.pointer(save.x + 1, save.y + 1, 0), FormEvent::Activated(tools, 2));
        assert_eq!(form.focus(), Some(tools), "a press gives it the focus");
        if let Some(Control::Status(bar)) = form.control_mut(status) {
            bar.set_text("Saved");
        }
        assert_eq!(form.control(status).map(|c| c.spoken()).as_deref(), Some("status: Saved"));
    }

    #[test]
    fn a_click_presses_where_it_is_let_go() {
        let mut t = bar();
        let open = t.button_rect(1).unwrap();
        assert_eq!(open.x as u32, GAP + 3 * CELL_WIDTH + 2 * PAD + GAP);
        assert_eq!(t.pointer(open.x + 2, open.y + 2, LEFT), ControlOutcome::Redraw);
        assert_eq!(t.lit(), 1);
        assert_eq!(t.pointer(open.x + 2, open.y + 2, 0), ControlOutcome::Activated(1));
        t.pointer(open.x + 2, open.y + 2, LEFT);
        assert_eq!(t.pointer(299, 2, 0), ControlOutcome::Redraw, "let go elsewhere: not pressed");
        assert_eq!(t.pointer(299, 2, LEFT), ControlOutcome::Nothing);
        assert_eq!(t.pointer(299, 2, 0), ControlOutcome::Nothing);
        assert_eq!(t.pointer(299, 2, 0), ControlOutcome::Nothing);
    }

    #[test]
    fn drawn_in_the_theme() {
        for theme in [Theme::new(Format::XRGB8888), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), Theme::new(Format::XRGB8888).accented(Format::XRGB8888, 0x2B6CB0)] {
            let (w, h) = (300u32, Toolbar::height() + StatusBar::height());
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let mut t = bar();
            t.key(Key::Right);
            let mut status = StatusBar::new(Rect::new(0, Toolbar::height() as i32, w, StatusBar::height()));
            status.set_text("Saved");
            assert_eq!(status.text(), "Saved");
            assert_eq!(status.spoken(), "status: Saved");
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            t.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            status.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
            let at = |x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            let lit = t.button_rect(1).unwrap();
            assert_eq!(at(lit.x, lit.y), theme.role(Role::Focus), "the lit button's ring");
            let other = t.button_rect(0).unwrap();
            assert_eq!(at(other.x, other.y), theme.role(Role::Window), "flat");
            assert_eq!(at(0, Toolbar::height() as i32 - 1), theme.role(Role::Border));
            assert_eq!(at(0, Toolbar::height() as i32), theme.role(Role::Border), "the status bar's line");
            let text = (0..w as i32).flat_map(|x| (Toolbar::height() as i32..h as i32).map(move |y| (x, y))).filter(|&(x, y)| at(x, y) == theme.role(Role::Text)).count();
            assert!(text > 10, "its text");
            // Unfocused: no ring; held: a pressed face.
            t.pointer(other.x + 1, other.y + 1, LEFT);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            t.draw(&mut surface, &theme, false, &mut None, &Format::XRGB8888);
            let at = |x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            assert_eq!(at(lit.x, lit.y), theme.role(Role::Window));
            assert_eq!(at(other.x, other.y), theme.button_pressed);
        }
    }
}
