//! A scroll area (widgets-1, toolkit 3.3): a form of its own - any
//! widgets and controls - shown through a window of the outer form,
//! taller than the room it has. What libtaajui's `taaj_ui_scroll_*` is
//! for a C program.
//!
//! The inner form is laid out as if its top-left corner were the
//! area's (`rect`'s), down to `height`; the area shows the part at
//! `scroll()`, cut at its edge, a scroll bar at its right. It is one
//! stop of the outer form's Tab order that Tab walks through: Tab and
//! Shift+Tab move the focus among its widgets, and leave it after the
//! last (before the first). The widget with the focus is kept in view.
//! Its keys go to that widget; Page Up and Down, when the widget does
//! not take them, scroll a view's height; the wheel over it scrolls.
//!
//! Its widgets' events come out of the outer form with the index
//! `inside(area, widget)` - a button's click is
//! `FormEvent::Clicked(inside(area, SAVE))`. The area is one of the
//! outer form's first 127 controls; areas in areas are not supported. A
//! drop-down inside is chosen by its keys (Up, Down, a letter); its list
//! does not open - the outer form shows only its own.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::{Form, FormEvent, ControlOutcome, CONTROL_BASE};
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::Theme;

/// The first index of a scroll area's widgets in the outer form:
/// `inside` gives them.
pub const INSIDE_BASE: usize = 1 << 24;

/// The index, in the outer form, of widget or control `index` of the
/// scroll area `area` (a control's index, `CONTROL_BASE` and up): what
/// the outer form's events say when it does something.
pub const fn inside(area: usize, index: usize) -> usize {
    // A form's first 127 controls, and widgets of the inner form: the
    // product fits a 32-bit usize.
    debug_assert!(area >= CONTROL_BASE && area - CONTROL_BASE < 127 && index < INSIDE_BASE);
    (area - CONTROL_BASE + 1) * INSIDE_BASE + index
}

/// The scroll area and the widget, of an index `inside` gave.
pub const fn split_inside(index: usize) -> Option<(usize, usize)> {
    if index < INSIDE_BASE {
        return None;
    }
    Some((index / INSIDE_BASE - 1 + CONTROL_BASE, index % INSIDE_BASE))
}

/// Pixels the wheel scrolls a click.
const WHEEL_STEP: u32 = 48;

/// A scroll area.
pub struct ScrollArea {
    rect: Rect,
    /// The inner form, its places relative to `rect`'s corner and moved
    /// up by `scroll`: so that it is drawn through a region of the
    /// surface whose (0, 0) is that corner, and pointed at in the same.
    form: Form,
    /// The inner form's height, laid out.
    height: u32,
    scroll: u32,
}

impl ScrollArea {
    /// `form`, laid out from (0, 0) - the area's top-left corner - down
    /// to `height`, shown in `rect`. Its focus is taken away: it gets one
    /// when the area gets the outer form's.
    pub fn new(rect: Rect, mut form: Form, height: u32) -> ScrollArea {
        form.clear_focus();
        ScrollArea { rect, form, height, scroll: 0 }
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Moved or resized: the inner form with it.
    pub fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
        self.scroll_to(self.scroll);
    }

    /// The inner form - its widgets' places as laid out, less `scroll`.
    pub fn form(&self) -> &Form {
        &self.form
    }

    /// The inner form, to change: a widget's text, a list's items. Its
    /// widgets' places are as laid out, less `scroll`; to move them, set
    /// `scroll_to(0)` first.
    pub fn form_mut(&mut self) -> &mut Form {
        &mut self.form
    }

    /// How far down the inner form is shown, in pixels.
    pub fn scroll(&self) -> u32 {
        self.scroll
    }

    /// The part shown: its width without the bar.
    fn view(&self) -> Rect {
        let bar = super::SCROLL_BAR;
        Rect::new(self.rect.x, self.rect.y, self.rect.width.saturating_sub(bar), self.rect.height)
    }

    fn most(&self) -> u32 {
        self.height.saturating_sub(self.rect.height)
    }

    /// Shows the inner form from `y` down (kept inside it): whether it
    /// moved.
    pub fn scroll_to(&mut self, y: u32) -> bool {
        let y = y.min(self.most());
        if y == self.scroll {
            return false;
        }
        self.form.translate(0, self.scroll as i32 - y as i32);
        self.scroll = y;
        true
    }

    /// The inner focus in view: scrolled up or down to it.
    fn follow(&mut self) {
        let Some(r) = self.form.focus().and_then(|focus| self.form.rect_of(focus)) else { return };
        let shown = self.rect.height as i32;
        // With a margin, so that a button's edge is not on the area's.
        const MARGIN: i32 = 4;
        if r.y < MARGIN {
            self.scroll_to((self.scroll as i32 + r.y - MARGIN).max(0) as u32);
        } else if r.y + r.height as i32 + MARGIN > shown {
            let down = (r.y + r.height as i32 + MARGIN - shown).min(r.y);
            self.scroll_to(self.scroll + down as u32);
        }
    }

    /// The outer form's Tab came to it: the focus on its first widget
    /// (`back`: its last). Whether it has one to take it.
    pub(super) fn enter(&mut self, back: bool) -> bool {
        self.form.clear_focus();
        let took = self.form.step_focus(back);
        self.follow();
        took
    }

    /// The outer form's focus left: none inside.
    pub(super) fn leave(&mut self) {
        self.form.end_list();
        self.form.clear_focus();
    }

    /// Tab inside: whether the focus moved to another of its widgets
    /// (else it leaves the area).
    pub(super) fn tab(&mut self, back: bool) -> bool {
        let moved = self.form.step_focus(back);
        self.follow();
        moved
    }

    /// Whether any of its widgets takes the focus.
    pub(super) fn focusable(&self) -> bool {
        self.form.takes_focus()
    }

    pub(super) fn key(&mut self, key: Key, shift: bool, control: bool) -> ControlOutcome {
        let event = self.form.key_with(key, shift, control);
        // A drop-down inside chooses by its keys; its list, which the
        // outer form would not show, does not stay open.
        self.form.end_list();
        if event == FormEvent::Nothing {
            let page = self.rect.height.saturating_sub(crate::toolkit::text_height() + 8).max(1);
            let moved = match key {
                Key::PageDown => self.scroll_to(self.scroll.saturating_add(page)),
                Key::PageUp => self.scroll_to(self.scroll.saturating_sub(page)),
                _ => false,
            };
            return if moved { ControlOutcome::Redraw } else { ControlOutcome::Nothing };
        }
        self.follow();
        ControlOutcome::Inner(event)
    }

    /// The pointer, in the outer form's space: to the inner form in its
    /// own when over the part shown (elsewhere, far away - a button
    /// pressed in it and let go outside is no click).
    pub(super) fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let view = self.view();
        let (ix, iy) = if view.contains(x, y) { (x - self.rect.x, y - self.rect.y) } else { (i32::MIN / 2, i32::MIN / 2) };
        let event = self.form.pointer(ix, iy, buttons);
        self.form.end_list();
        match event {
            FormEvent::Nothing => ControlOutcome::Nothing,
            event => ControlOutcome::Inner(event),
        }
    }

    /// The wheel: to a widget under it that takes it (a list), else the
    /// area scrolls.
    pub(super) fn wheel(&mut self, x: i32, y: i32, clicks: i32) -> ControlOutcome {
        let event = self.form.wheel(x - self.rect.x, y - self.rect.y, clicks);
        if event != FormEvent::Nothing {
            return ControlOutcome::Inner(event);
        }
        let step = WHEEL_STEP.saturating_mul(clicks.unsigned_abs());
        let moved = if clicks > 0 { self.scroll_to(self.scroll.saturating_sub(step)) } else { self.scroll_to(self.scroll.saturating_add(step)) };
        if moved {
            ControlOutcome::Redraw
        } else {
            ControlOutcome::Nothing
        }
    }

    /// The part shown - cut at the area's edge - and the bar: its track
    /// in the window's colour, its thumb in the edge colour (the accent's
    /// focus shade while the area has the focus).
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let view = self.view();
        {
            let (mut inside, at) = surface.region(view);
            inside.fill(inside.bounds(), theme.panel);
            // The inner form's (0, 0) is the view's corner; cut at the
            // surface's edge there (the area partly off the window), the
            // region's corner is not it, and what is drawn would shift:
            // drawn only whole, as a window's areas are.
            if at.x == view.x && at.y == view.y {
                self.form.draw_as(&mut inside, theme, glyphs, format, self.form.focus().filter(|_| focused));
            }
        }
        let bar = Rect::new(view.x + view.width as i32, self.rect.y, self.rect.width - view.width, self.rect.height);
        if bar.width == 0 {
            return;
        }
        surface.fill(bar, theme.panel);
        let shown = self.rect.height.min(self.height.max(1));
        let length = ((u64::from(self.rect.height) * u64::from(shown) / u64::from(self.height.max(1))) as u32).max(8).min(self.rect.height);
        let room = self.rect.height - length;
        let at = if self.most() == 0 { 0 } else { (u64::from(room) * u64::from(self.scroll) / u64::from(self.most())) as u32 };
        surface.fill(Rect::new(bar.x + 1, bar.y + at as i32, bar.width.saturating_sub(2), length), if focused { theme.focus } else { theme.button_edge });
    }

    /// What the screen reader says: the inner focus's words, else
    /// "scroll area".
    pub fn spoken(&self) -> String {
        self.form.spoken().unwrap_or_else(|| String::from("scroll area"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::LEFT;
    use crate::toolkit::Button;
    use crate::widgets::{Control, TextField, Widget};
    use alloc::vec::Vec;

    const NAMES: [&[u8]; 6] = [b"B0", b"B1", b"B2", b"B3", b"B4", b"B5"];

    /// A field, a scroll area of six buttons 40 apart (240 tall) shown
    /// 100 tall, a button.
    fn form() -> (Form, usize) {
        let buttons: Vec<Widget> = (0..6).map(|i| Widget::Button(Button::new(Rect::new(4, i * 40 + 4, 80, 32), NAMES[i as usize]))).collect();
        let area = ScrollArea::new(Rect::new(0, 40, 200, 100), Form::new(buttons), 240);
        let mut outer = Form::new(alloc::vec![
            Widget::Field(TextField::new(Rect::new(0, 0, 100, 24), 10)),
            Widget::Button(Button::new(Rect::new(0, 160, 60, 28), b"OK")),
        ]);
        let at = outer.add_before(Control::Scroll(area), 1);
        (outer, at)
    }

    fn area(form: &Form, at: usize) -> &ScrollArea {
        match form.control(at) {
            Some(Control::Scroll(area)) => area,
            _ => unreachable!(),
        }
    }

    #[test]
    fn tab_walks_through_a_scroll_area_and_keeps_the_focus_in_view() {
        let (mut form, at) = form();
        assert_eq!(area(&form, at).form().focus(), None, "no inner focus until it has the outer");
        form.key(Key::Tab, false);
        assert_eq!(form.focus(), Some(at));
        assert_eq!(area(&form, at).form().focus(), Some(0));
        assert_eq!(form.spoken().as_deref(), Some("B0, button"));
        for i in 1..6 {
            form.key(Key::Tab, false);
            assert_eq!((form.focus(), area(&form, at).form().focus()), (Some(at), Some(i)));
        }
        // B5 at 204..236 of 240: its foot and the margin at the view's
        // foot - scrolled to the end, 140.
        assert_eq!(area(&form, at).scroll(), 140);
        form.key(Key::Tab, false);
        assert_eq!(form.focus(), Some(1), "out after the last");
        assert_eq!(area(&form, at).form().focus(), None, "and empty");
        form.key(Key::Tab, true);
        assert_eq!(area(&form, at).form().focus(), Some(5), "back in at the last");
        form.key(Key::Tab, true);
        assert_eq!(area(&form, at).form().focus(), Some(4));
        // Enter on it: the outer form says which, inside the area.
        assert_eq!(form.key(Key::Enter, false), FormEvent::Clicked(inside(at, 4)));
        assert_eq!(split_inside(inside(at, 4)), Some((at, 4)));
        assert_eq!(split_inside(4), None);
        // Up to the first: scrolled back to the top.
        for _ in 0..4 {
            form.key(Key::Tab, true);
        }
        assert_eq!(area(&form, at).scroll(), 0);
        form.key(Key::Tab, true);
        assert_eq!(form.focus(), Some(0), "out before the first");
        // Set there by the program: entered at its first.
        form.set_focus(at);
        assert_eq!(area(&form, at).form().focus(), Some(0));
        form.set_focus(0);
        assert_eq!(area(&form, at).form().focus(), None);
    }

    #[test]
    fn a_scroll_area_scrolls_by_page_and_wheel_and_is_pressed_through() {
        let (mut form, at) = form();
        form.set_focus(at);
        // A button takes no Page Down: the area scrolls.
        assert_eq!(form.key(Key::PageDown, false), FormEvent::Redraw);
        let page = area(&form, at).scroll();
        assert!(page > 0 && page <= 100);
        form.key(Key::PageDown, false);
        assert_eq!(area(&form, at).scroll(), 140, "no further than the end");
        assert_eq!(form.key(Key::PageDown, false), FormEvent::Nothing);
        assert_eq!(form.key(Key::PageUp, false), FormEvent::Redraw);
        // The wheel over it.
        assert_eq!(form.wheel(50, 60, 10), FormEvent::Redraw);
        assert_eq!(area(&form, at).scroll(), 0);
        assert_eq!(form.wheel(50, 60, 1), FormEvent::Nothing, "at the top");
        assert_eq!(form.wheel(50, 60, -1), FormEvent::Redraw);
        assert_eq!(area(&form, at).scroll(), 48);
        form.wheel(50, 60, 1);
        // A press and release on B1 (44..76 of the area, 84..116 of the
        // window): a click of it.
        form.set_focus(0);
        assert_eq!(form.pointer(20, 90, LEFT), FormEvent::Redraw);
        assert_eq!(form.focus(), Some(at));
        assert_eq!(form.pointer(20, 90, 0), FormEvent::Clicked(inside(at, 1)));
        assert_eq!(area(&form, at).form().focus(), Some(1));
        // A press below the part shown, where B3 lies hidden (164..196
        // of the window) under OK (160..188): OK's, not B3's.
        form.pointer(20, 165, LEFT);
        assert_eq!(form.pointer(20, 165, 0), FormEvent::Clicked(1));
        assert_eq!(form.focus(), Some(1));
        assert_eq!(area(&form, at).form().focus(), None, "left: no inner focus");
    }

    #[test]
    fn a_scroll_area_is_cut_at_its_edge_with_a_bar() {
        let theme = Theme::new(Format::XRGB8888);
        let (mut form, at) = form();
        let (w, h) = (220u32, 200u32);
        let mut pixels = alloc::vec![0u32; (w * h) as usize];
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        form.set_focus(at);
        form.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
        // Inside: B0's face; under the area (y 140..160, no widget):
        // untouched - B2 (124..156) is cut at the area's foot.
        assert_eq!(pixels[(50 * w + 8) as usize], theme.button);
        assert_eq!(pixels[(150 * w + 8) as usize], 0);
        // The bar: its track in the panel's colour, its thumb in the
        // focus shade (the area has the focus), at the top.
        let bar_x = 200 - super::super::SCROLL_BAR + 2;
        assert_eq!(pixels[(42 * w + bar_x) as usize], theme.focus);
        assert_eq!(pixels[(138 * w + bar_x) as usize], theme.panel);
        // Scrolled to the end: the thumb at the foot; unfocused, the edge
        // colour.
        if let Some(Control::Scroll(area)) = form.control_mut(at) {
            area.scroll_to(1000);
        }
        form.set_focus(0);
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        form.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
        assert_eq!(pixels[(138 * w + bar_x) as usize], theme.button_edge);
        assert_eq!(area(&form, at).spoken(), "scroll area");
        // Moved: the inner form with it.
        if let Some(Control::Scroll(area)) = form.control_mut(at) {
            area.set_rect(Rect::new(0, 50, 200, 100));
            assert_eq!(area.rect(), Rect::new(0, 50, 200, 100));
            assert_eq!(area.scroll(), 140);
        }
    }
}
