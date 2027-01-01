//! A split pane (widgets-1, toolkit 3.3): a room cut in two by a divider
//! the user moves - side by side, or one over the other. The divider is
//! the control: a stop of the Tab order; the arrows move it a step (Shift:
//! a big step), Home and End to the ends it may reach; dragged with the
//! pointer. The program lays out the two sides in `first()` and
//! `second()`, again at each `Changed`. libtaajui's `taaj_ui_split_*`
//! holds two widgets and lays them out itself.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::ControlOutcome;
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::Theme;

/// The divider's thickness, in pixels.
pub const DIVIDER: u32 = 6;

/// Pixels an arrow moves the divider; with Shift, `STEP * 8`.
const STEP: u32 = 8;

/// A split pane.
#[derive(Clone, Debug)]
pub struct SplitPane {
    /// The whole room: both sides and the divider.
    pub rect: Rect,
    /// Side by side (a divider up and down) - else one over the other.
    side_by_side: bool,
    /// The first side's size along the split, in pixels.
    /// (`rect` is public, as every element's; move it with `set_rect`,
    /// which keeps the divider inside.)
    at: u32,
    /// The least each side keeps.
    least: u32,
    /// The divider is being dragged: the pointer's offset into it.
    drag: Option<i32>,
    buttons: u8,
}

impl SplitPane {
    /// `rect` cut in two, the first side `at` pixels (kept so that each
    /// side has at least `least`).
    pub fn new(rect: Rect, side_by_side: bool, at: u32, least: u32) -> SplitPane {
        let mut split = SplitPane { rect, side_by_side, at, least, drag: None, buttons: 0 };
        split.set_position(at);
        split
    }

    /// The room along the split.
    fn length(&self) -> u32 {
        if self.side_by_side {
            self.rect.width
        } else {
            self.rect.height
        }
    }

    /// The most the first side may be.
    fn most(&self) -> u32 {
        self.length().saturating_sub(DIVIDER + self.least)
    }

    pub fn is_side_by_side(&self) -> bool {
        self.side_by_side
    }

    /// The first side's size.
    pub fn position(&self) -> u32 {
        self.at
    }

    /// The first side's size set (kept between the ends): whether it
    /// moved. No outcome: the program's own.
    pub fn set_position(&mut self, at: u32) -> bool {
        let at = at.min(self.most()).max(self.least.min(self.most()));
        let moved = at != self.at;
        self.at = at;
        moved
    }

    /// Moved or resized: the divider kept inside.
    pub fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
        self.set_position(self.at);
    }

    /// The first side: left, or top.
    pub fn first(&self) -> Rect {
        let r = self.rect;
        if self.side_by_side {
            Rect::new(r.x, r.y, self.at, r.height)
        } else {
            Rect::new(r.x, r.y, r.width, self.at)
        }
    }

    /// The divider.
    pub fn divider(&self) -> Rect {
        let r = self.rect;
        if self.side_by_side {
            Rect::new(r.x + self.at as i32, r.y, DIVIDER.min(r.width), r.height)
        } else {
            Rect::new(r.x, r.y + self.at as i32, r.width, DIVIDER.min(r.height))
        }
    }

    /// The second side: right, or bottom.
    pub fn second(&self) -> Rect {
        let r = self.rect;
        let from = self.at + DIVIDER;
        if self.side_by_side {
            Rect::new(r.x + from as i32, r.y, r.width.saturating_sub(from), r.height)
        } else {
            Rect::new(r.x, r.y + from as i32, r.width, r.height.saturating_sub(from))
        }
    }

    fn moved(&mut self, at: u32) -> ControlOutcome {
        if self.set_position(at) {
            ControlOutcome::Changed
        } else {
            ControlOutcome::Nothing
        }
    }

    /// A key, to the divider with the focus: `Changed` when it moved.
    pub fn key(&mut self, key: Key, shift: bool) -> ControlOutcome {
        let step = if shift { STEP * 8 } else { STEP };
        let (back, on) = if self.side_by_side { (Key::Left, Key::Right) } else { (Key::Up, Key::Down) };
        match key {
            k if k == back => self.moved(self.at.saturating_sub(step)),
            k if k == on => self.moved(self.at.saturating_add(step)),
            Key::Home => self.moved(0),
            Key::End => self.moved(u32::MAX),
            _ => ControlOutcome::Nothing,
        }
    }

    /// The pointer: a press on the divider takes it; moved while held,
    /// it follows; let go, it stays.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        let along = if self.side_by_side { x - self.rect.x } else { y - self.rect.y };
        if pressed && self.divider().contains(x, y) {
            self.drag = Some(along - self.at as i32);
            return ControlOutcome::Redraw;
        }
        if buttons & LEFT == 0 {
            return if self.drag.take().is_some() { ControlOutcome::Redraw } else { ControlOutcome::Nothing };
        }
        match self.drag {
            Some(offset) => self.moved((along - offset).max(0) as u32),
            None => ControlOutcome::Nothing,
        }
    }

    /// The divider: a bar in the edge colour, a grip of three dots in
    /// the panel's; with the focus (or dragged), the accent's focus
    /// shade.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        // No text: the signature is every element's.
        let _ = (glyphs, format);
        let d = self.divider();
        let lit = focused || self.drag.is_some();
        surface.fill(d, if lit { theme.focus } else { theme.button_edge });
        let (cx, cy) = (d.x + d.width as i32 / 2, d.y + d.height as i32 / 2);
        for n in -1..=1 {
            let (gx, gy) = if self.side_by_side { (cx - 1, cy + n * 6 - 1) } else { (cx + n * 6 - 1, cy - 1) };
            surface.fill(Rect::new(gx, gy, 2, 2), theme.panel);
        }
    }

    /// What the screen reader says: "split", the first side's share of
    /// the room the two sides have, rounded.
    pub fn spoken(&self) -> String {
        let room = u64::from(self.length().saturating_sub(DIVIDER).max(1));
        let percent = (u64::from(self.at) * 100 + room / 2) / room;
        alloc::format!("{}, split, {} percent", if self.side_by_side { "left and right" } else { "top and bottom" }, percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_keeps_its_sides_and_moves_by_keys() {
        let mut split = SplitPane::new(Rect::new(10, 20, 300, 100), true, 100, 40);
        assert_eq!(split.first(), Rect::new(10, 20, 100, 100));
        assert_eq!(split.divider(), Rect::new(110, 20, DIVIDER, 100));
        assert_eq!(split.second(), Rect::new(116, 20, 194, 100));
        assert_eq!(split.spoken(), "left and right, split, 34 percent", "100 of 294");
        assert_eq!(split.key(Key::Right, false), ControlOutcome::Changed);
        assert_eq!(split.position(), 108);
        assert_eq!(split.key(Key::Left, true), ControlOutcome::Changed);
        assert_eq!(split.position(), 44);
        assert_eq!(split.key(Key::Home, false), ControlOutcome::Changed);
        assert_eq!(split.position(), 40, "the first side keeps its least");
        assert_eq!(split.key(Key::Home, false), ControlOutcome::Nothing);
        assert_eq!(split.key(Key::Up, false), ControlOutcome::Nothing, "not this split's way");
        assert_eq!(split.key(Key::End, false), ControlOutcome::Changed);
        assert_eq!(split.position(), 300 - DIVIDER - 40, "the second keeps its least");
        // Smaller: the divider kept inside; too small for both leasts:
        // the first side gets what there is.
        split.set_rect(Rect::new(10, 20, 200, 100));
        assert_eq!(split.position(), 200 - DIVIDER - 40);
        split.set_rect(Rect::new(0, 0, 50, 10));
        assert_eq!(split.position(), 4);
        assert!(split.is_side_by_side());
        let mut over = SplitPane::new(Rect::new(0, 0, 100, 200), false, 80, 10);
        assert_eq!(over.key(Key::Down, false), ControlOutcome::Changed);
        assert_eq!(over.second(), Rect::new(0, 94, 100, 106));
        assert_eq!(over.spoken(), "top and bottom, split, 45 percent", "88 of 194");
    }

    #[test]
    fn a_divider_is_dragged() {
        let mut split = SplitPane::new(Rect::new(0, 0, 300, 100), true, 100, 20);
        assert_eq!(split.pointer(50, 50, LEFT), ControlOutcome::Nothing, "a press beside it");
        split.pointer(50, 50, 0);
        assert_eq!(split.pointer(102, 50, LEFT), ControlOutcome::Redraw, "taken 2 pixels in");
        assert_eq!(split.pointer(152, 60, LEFT), ControlOutcome::Changed);
        assert_eq!(split.position(), 150);
        assert_eq!(split.pointer(500, 60, LEFT), ControlOutcome::Changed);
        assert_eq!(split.position(), 300 - DIVIDER - 20);
        assert_eq!(split.pointer(500, 60, 0), ControlOutcome::Redraw, "let go");
        assert_eq!(split.pointer(10, 60, LEFT), ControlOutcome::Nothing, "no longer held");
    }

    #[test]
    fn a_divider_is_drawn_in_the_theme_s_roles() {
        for theme in [Theme::new(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888)] {
            for focused in [false, true] {
                let split = SplitPane::new(Rect::new(0, 0, 100, 40), true, 40, 10);
                let mut pixels = alloc::vec![0u32; 100 * 40];
                let mut surface = Surface::new(&mut pixels, 100, 40, 100).unwrap();
                split.draw(&mut surface, &theme, focused, &mut None, &Format::XRGB8888);
                let want = if focused { theme.focus } else { theme.button_edge };
                assert_eq!(pixels[40], want, "the divider's top");
                assert_eq!(pixels[20 * 100 + 42], theme.panel, "the grip's middle dot");
                assert_eq!(pixels[20 * 100 + 10], 0, "the sides are the program's");
            }
        }
    }

    #[test]
    fn a_split_in_a_form_is_a_stop_and_leaves_its_sides_to_their_widgets() {
        use crate::toolkit::Button;
        use crate::widgets::{Control, Form, FormEvent, Widget, CONTROL_BASE};
        let split = SplitPane::new(Rect::new(0, 0, 306, 100), true, 150, 16);
        let mut form = Form::new(alloc::vec![
            Widget::Button(Button::new(split.first(), b"Left")),
            Widget::Button(Button::new(split.second(), b"Right")),
        ]);
        let at = form.add_before(Control::Split(split), 1);
        assert_eq!(at, CONTROL_BASE);
        assert_eq!(form.key(Key::Tab, false), FormEvent::Redraw);
        assert_eq!(form.focus(), Some(at), "Left, then the divider");
        assert_eq!(form.spoken().as_deref(), Some("left and right, split, 50 percent"));
        assert_eq!(form.key(Key::Right, false), FormEvent::Changed(at));
        // A press on a side's button: the button's, not the divider's.
        form.pointer(200, 50, LEFT);
        assert_eq!(form.pointer(200, 50, 0), FormEvent::Clicked(1));
        assert_eq!(form.focus(), Some(1));
    }
}
