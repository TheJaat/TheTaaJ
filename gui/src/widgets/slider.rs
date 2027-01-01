//! A slider (widgets-1): a value between a least and a most, in steps,
//! set by dragging a knob along a track - across, or up and down. Keys:
//! Left and Down a step less, Right and Up a step more, Page Down and
//! Page Up a tenth of the range (at least a step), Home the least, End
//! the most. A press on the track moves the knob there and drags it.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::ControlOutcome;
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::Theme;

/// The knob's size along the track, and the track's thickness.
const KNOB: u32 = 12;
const TRACK: u32 = 4;

/// A slider.
pub struct Slider {
    pub rect: Rect,
    min: i32,
    max: i32,
    step: i32,
    value: i32,
    vertical: bool,
    /// The knob is held: moves drag it.
    dragging: bool,
    buttons: u8,
}

impl Slider {
    /// A slider at `rect` from `min` to `max` in `step`s (a `max` under
    /// `min` is taken as `min`; a step under 1 as 1); at `min`.
    pub fn new(rect: Rect, min: i32, max: i32, step: i32, vertical: bool) -> Slider {
        Slider { rect, min, max: max.max(min), step: step.max(1), value: min, vertical, dragging: false, buttons: 0 }
    }

    pub fn value(&self) -> i32 {
        self.value
    }

    pub fn range(&self) -> (i32, i32, i32) {
        (self.min, self.max, self.step)
    }

    /// Up and down (else across).
    pub fn is_vertical(&self) -> bool {
        self.vertical
    }

    /// `value` put within the range and on a step (from `min`, the
    /// nearest; the last step may be short, so `max` is always
    /// reachable).
    fn fit(&self, value: i32) -> i32 {
        if value >= self.max {
            return self.max;
        }
        if value <= self.min {
            return self.min;
        }
        let steps = ((i64::from(value) - i64::from(self.min)) + i64::from(self.step) / 2) / i64::from(self.step);
        (i64::from(self.min) + steps * i64::from(self.step)).min(i64::from(self.max)) as i32
    }

    /// Sets the value, fitted, as the program asks (no outcome).
    pub fn set_value(&mut self, value: i32) {
        self.value = self.fit(value);
    }

    fn change(&mut self, value: i32) -> ControlOutcome {
        let value = self.fit(value);
        if value == self.value {
            return ControlOutcome::Nothing;
        }
        self.value = value;
        ControlOutcome::Changed
    }

    /// A key, to the slider with the focus.
    pub fn key(&mut self, key: Key) -> ControlOutcome {
        let page = (((i64::from(self.max) - i64::from(self.min)) / 10).max(i64::from(self.step))).min(i64::from(i32::MAX)) as i32;
        let v = self.value;
        match key {
            Key::Left | Key::Down => self.change(v.saturating_sub(self.step)),
            Key::Right | Key::Up => self.change(v.saturating_add(self.step)),
            Key::PageDown => self.change(v.saturating_sub(page)),
            Key::PageUp => self.change(v.saturating_add(page)),
            Key::Home => self.change(self.min),
            Key::End => self.change(self.max),
            _ => ControlOutcome::Nothing,
        }
    }

    /// The track's length the knob's centre travels, in pixels, and its
    /// start.
    fn travel(&self) -> (i32, u32) {
        let r = self.rect;
        let (start, length) = if self.vertical { (r.y, r.height) } else { (r.x, r.width) };
        (start + (KNOB / 2) as i32, length.saturating_sub(KNOB).max(1))
    }

    /// The knob's centre along the track, for the value.
    fn place(&self) -> i32 {
        let (start, travel) = self.travel();
        let span = i64::from(self.max) - i64::from(self.min);
        let part = if span == 0 { 0 } else { (i64::from(self.value) - i64::from(self.min)) * i64::from(travel) / span };
        // Up the track is more, as a volume's.
        if self.vertical {
            start + travel as i32 - part as i32
        } else {
            start + part as i32
        }
    }

    /// The value at a point along the track.
    fn value_at(&self, x: i32, y: i32) -> i32 {
        let (start, travel) = self.travel();
        let at = i64::from(if self.vertical { y } else { x } - start).clamp(0, i64::from(travel));
        let at = if self.vertical { i64::from(travel) - at } else { at };
        let span = i64::from(self.max) - i64::from(self.min);
        (i64::from(self.min) + (at * span + i64::from(travel) / 2) / i64::from(travel)) as i32
    }

    /// The pointer: a press on the slider moves the knob there and holds
    /// it; moves drag it until the button goes up.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if pressed && self.rect.contains(x, y) {
            self.dragging = true;
            return match self.change(self.value_at(x, y)) {
                ControlOutcome::Nothing => ControlOutcome::Redraw,
                outcome => outcome,
            };
        }
        if buttons & LEFT == 0 {
            self.dragging = false;
            return ControlOutcome::Nothing;
        }
        if self.dragging {
            return self.change(self.value_at(x, y));
        }
        ControlOutcome::Nothing
    }

    /// The track in the edge colour, the part up to the knob in the
    /// accent's shade, the knob on a button's face - its edge the
    /// accent's, 2 pixels, with the focus.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        // No text: the signature is every element's.
        let _ = (glyphs, format);
        let r = self.rect;
        surface.fill(r, theme.panel);
        let at = self.place();
        if self.vertical {
            let x = r.x + (r.width.saturating_sub(TRACK) / 2) as i32;
            surface.fill(Rect::new(x, r.y, TRACK, r.height), theme.button_edge);
            let bottom = r.y + r.height as i32;
            surface.fill(Rect::new(x, at, TRACK, (bottom - at).max(0) as u32), theme.focus);
            let knob = Rect::new(r.x + (r.width.saturating_sub(2 * KNOB) / 2) as i32, at - (KNOB / 2) as i32, (2 * KNOB).min(r.width), KNOB);
            knob_at(surface, knob, theme, focused);
        } else {
            let y = r.y + (r.height.saturating_sub(TRACK) / 2) as i32;
            surface.fill(Rect::new(r.x, y, r.width, TRACK), theme.button_edge);
            surface.fill(Rect::new(r.x, y, (at - r.x).max(0) as u32, TRACK), theme.focus);
            let knob = Rect::new(at - (KNOB / 2) as i32, r.y + (r.height.saturating_sub(2 * KNOB) / 2) as i32, KNOB, (2 * KNOB).min(r.height));
            knob_at(surface, knob, theme, focused);
        }
    }

    /// What the screen reader says: "40, slider, 0 to 100".
    pub fn spoken(&self) -> String {
        alloc::format!("{}, slider, {} to {}", self.value, self.min, self.max)
    }
}

/// A knob: a button's face inside its edge.
fn knob_at(surface: &mut Surface, knob: Rect, theme: &Theme, focused: bool) {
    let face = super::edge_and_face(surface, knob, theme, focused);
    surface.fill(face, theme.button);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    #[test]
    fn keys_step_within_the_range() {
        let mut s = Slider::new(Rect::new(0, 0, 112, 24), 0, 100, 5, false);
        assert_eq!(s.value(), 0);
        assert_eq!(s.spoken(), "0, slider, 0 to 100");
        assert_eq!(s.key(Key::Left), ControlOutcome::Nothing, "at the least");
        assert_eq!(s.key(Key::Right), ControlOutcome::Changed);
        assert_eq!(s.value(), 5);
        assert_eq!(s.key(Key::Up), ControlOutcome::Changed);
        assert_eq!(s.value(), 10);
        assert_eq!(s.key(Key::PageUp), ControlOutcome::Changed);
        assert_eq!(s.value(), 20, "a tenth of the range");
        assert_eq!(s.key(Key::Down), ControlOutcome::Changed);
        assert_eq!(s.key(Key::PageDown), ControlOutcome::Changed);
        assert_eq!(s.value(), 5);
        assert_eq!(s.key(Key::End), ControlOutcome::Changed);
        assert_eq!(s.value(), 100);
        assert_eq!(s.key(Key::Right), ControlOutcome::Nothing, "at the most");
        assert_eq!(s.key(Key::Home), ControlOutcome::Changed);
        assert_eq!(s.key(Key::Enter), ControlOutcome::Nothing);
        s.set_value(42);
        assert_eq!(s.value(), 40, "on a step");
        s.set_value(43);
        assert_eq!(s.value(), 45, "the nearest");
        s.set_value(-9);
        assert_eq!(s.value(), 0);
        s.set_value(1000);
        assert_eq!(s.value(), 100);
        // A range that is not a whole number of steps: the most is kept.
        let mut odd = Slider::new(Rect::new(0, 0, 100, 20), 0, 10, 4, false);
        odd.key(Key::End);
        assert_eq!(odd.value(), 10);
        odd.set_value(9);
        assert_eq!(odd.value(), 8, "as near 8 as the most: the step");
        odd.set_value(10);
        assert_eq!(odd.value(), 10);
        // Nonsense given: fitted.
        let mut flat = Slider::new(Rect::new(0, 0, 100, 20), 5, -5, 0, false);
        assert_eq!(flat.range(), (5, 5, 1));
        assert_eq!(flat.key(Key::End), ControlOutcome::Nothing);
        // The whole of i32: no overflow.
        let mut wide = Slider::new(Rect::new(0, 0, 100, 20), i32::MIN, i32::MAX, 1, false);
        assert_eq!(wide.key(Key::PageUp), ControlOutcome::Changed);
        assert_eq!(wide.key(Key::End), ControlOutcome::Changed);
        assert_eq!(wide.key(Key::PageUp), ControlOutcome::Nothing);
        wide.pointer(50, 10, LEFT);
        assert!(wide.value().abs() < i32::MAX / 40, "the middle: {}", wide.value());
    }

    #[test]
    fn the_pointer_drags_the_knob() {
        // 112 wide: the knob's centre travels 100 pixels, from x 6.
        let mut s = Slider::new(Rect::new(0, 0, 112, 24), 0, 100, 1, false);
        assert_eq!(s.pointer(56, 10, LEFT), ControlOutcome::Changed);
        assert_eq!(s.value(), 50);
        assert_eq!(s.pointer(56, 10, LEFT), ControlOutcome::Nothing, "held still");
        assert_eq!(s.pointer(86, 90, LEFT), ControlOutcome::Changed, "dragged, off the slider too");
        assert_eq!(s.value(), 80);
        assert_eq!(s.pointer(500, 10, LEFT), ControlOutcome::Changed);
        assert_eq!(s.value(), 100);
        assert_eq!(s.pointer(500, 10, 0), ControlOutcome::Nothing);
        assert_eq!(s.pointer(6, 10, 0), ControlOutcome::Nothing, "let go: moves do nothing");
        assert_eq!(s.pointer(300, 10, LEFT), ControlOutcome::Nothing, "a press off it");
        assert_eq!(s.pointer(6, 10, LEFT), ControlOutcome::Nothing, "held from off it: no drag");
        s.pointer(0, 0, 0);
        assert_eq!(s.pointer(106, 10, LEFT), ControlOutcome::Redraw, "on the value it has");
        // Up and down: up is more.
        let mut v = Slider::new(Rect::new(0, 0, 24, 112), 0, 100, 1, true);
        assert_eq!(v.pointer(10, 6, LEFT), ControlOutcome::Changed);
        assert_eq!(v.value(), 100);
        assert_eq!(v.pointer(10, 86, LEFT), ControlOutcome::Changed);
        assert_eq!(v.value(), 20);
        assert_eq!(v.spoken(), "20, slider, 0 to 100");
    }

    #[test]
    fn the_part_up_to_the_knob_is_in_the_accent() {
        for theme in [Theme::new(Format::XRGB8888), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), Theme::new(Format::XRGB8888).accented(Format::XRGB8888, 0x2B6CB0)] {
            let (w, h) = (112u32, 112u32);
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let at = |pixels: &[u32], x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            let mut s = Slider::new(Rect::new(0, 0, w, 24), 0, 100, 1, false);
            s.set_value(50);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            s.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            assert_eq!(at(&pixels, 10, 11), theme.role(Role::Accent), "done part");
            assert_eq!(at(&pixels, 100, 11), theme.role(Role::Edge), "the rest of the track");
            assert_eq!(at(&pixels, 50, 0), theme.role(Role::Focus), "the knob's ring, focused");
            assert_eq!(at(&pixels, 56, 6), theme.role(Role::Button), "its face");
            assert_eq!(at(&pixels, 100, 2), theme.role(Role::Window));
            s.draw(&mut Surface::new(&mut pixels, w, h, w as usize).unwrap(), &theme, false, &mut None, &Format::XRGB8888);
            assert_eq!(at(&pixels, 50, 0), theme.role(Role::Edge), "unfocused");
            // Up and down: the part below the knob.
            let mut v = Slider::new(Rect::new(0, 0, 24, h), 0, 100, 1, true);
            v.set_value(25);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            surface.fill(Rect::new(0, 0, w, h), 0);
            v.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            assert_eq!(at(&pixels, 11, 108), theme.role(Role::Accent));
            assert_eq!(at(&pixels, 11, 10), theme.role(Role::Edge));
        }
    }
}
