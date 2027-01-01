//! Tabs (widgets-1): a bar of titles, one page shown - the pages are the
//! program's (in a form, `Form::set_page` puts widgets on them). With the
//! focus, Left and Right (Home, End) show the page before or after; from
//! anywhere in the form, Ctrl+Tab and Ctrl+Page Down the next, Ctrl+Shift+
//! Tab and Ctrl+Page Up the one before (`Form::key_with`). A press on a
//! title shows its page.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use super::{text_line, ControlOutcome, CELL_WIDTH};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Metric, Theme};

/// The room round a title, each side.
const PAD: u32 = 12;

/// A bar of tabs.
pub struct Tabs {
    /// The bar (the pages go under it: `page_rect`).
    pub rect: Rect,
    titles: Vec<String>,
    shown: Option<usize>,
    buttons: u8,
}

impl Tabs {
    /// A bar at `rect` with `titles`; the first page shown.
    pub fn new(rect: Rect, titles: &[&str]) -> Tabs {
        let titles: Vec<String> = titles.iter().map(|&t| String::from(t)).collect();
        let shown = (!titles.is_empty()).then_some(0);
        Tabs { rect, titles, shown, buttons: 0 }
    }

    /// The bar's height for text of the theme's.
    pub fn height() -> u32 {
        text_height() + 14
    }

    pub fn titles(&self) -> &[String] {
        &self.titles
    }

    /// A page added at the end: its index. The first is shown when it
    /// comes.
    pub fn push(&mut self, title: &str) -> usize {
        self.titles.push(String::from(title));
        self.shown.get_or_insert(0);
        self.titles.len() - 1
    }

    /// Page `index` taken away; the one shown kept if it stays, else the
    /// one now in its place (or the last).
    pub fn remove(&mut self, index: usize) {
        if index >= self.titles.len() {
            return;
        }
        self.titles.remove(index);
        self.shown = match self.shown {
            _ if self.titles.is_empty() => None,
            Some(shown) if shown > index => Some(shown - 1),
            Some(shown) => Some(shown.min(self.titles.len() - 1)),
            None => Some(0),
        };
    }

    /// The page shown.
    pub fn selected(&self) -> Option<usize> {
        self.shown
    }

    /// Shows page `index` (past the end: the last), as the program asks.
    pub fn select(&mut self, index: usize) {
        if !self.titles.is_empty() {
            self.shown = Some(index.min(self.titles.len() - 1));
        }
    }

    /// Where title `index` is on the bar.
    pub fn tab_rect(&self, index: usize) -> Option<Rect> {
        let width = |title: &String| title.chars().count() as u32 * CELL_WIDTH + 2 * PAD;
        let title = self.titles.get(index)?;
        let x: u32 = self.titles[..index].iter().map(width).sum();
        // Cut at the bar's end: titles past it are not drawn or pressed.
        let place = Rect::new(self.rect.x + x as i32, self.rect.y, width(title), self.rect.height);
        let cut = place.clip(&self.rect);
        (!cut.is_empty()).then_some(cut)
    }

    /// The pages' room in `area` (a window's, a box's): under the bar.
    pub fn page_rect(&self, area: Rect) -> Rect {
        let top = self.rect.y + self.rect.height as i32;
        let bottom = area.y + area.height as i32;
        Rect::new(area.x, top, area.width, (bottom - top).max(0) as u32)
    }

    fn show(&mut self, index: usize) -> ControlOutcome {
        if self.shown == Some(index) {
            return ControlOutcome::Nothing;
        }
        self.shown = Some(index);
        ControlOutcome::Selected(index)
    }

    /// The next page (`forward`) or the one before, round at the ends:
    /// Ctrl+Tab's and Ctrl+Page Up's.
    pub fn turn(&mut self, forward: bool) -> ControlOutcome {
        let count = self.titles.len();
        if count == 0 {
            return ControlOutcome::Nothing;
        }
        let at = self.shown.unwrap_or(0);
        self.show(if forward { (at + 1) % count } else { (at + count - 1) % count })
    }

    /// A key, to the bar with the focus.
    pub fn key(&mut self, key: Key) -> ControlOutcome {
        let count = self.titles.len();
        if count == 0 {
            return ControlOutcome::Nothing;
        }
        match key {
            Key::Left => self.turn(false),
            Key::Right => self.turn(true),
            Key::Home => self.show(0),
            Key::End => self.show(count - 1),
            _ => ControlOutcome::Nothing,
        }
    }

    /// The pointer: a press on a title shows its page.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        if !pressed {
            return ControlOutcome::Nothing;
        }
        match (0..self.titles.len()).find(|&i| self.tab_rect(i).is_some_and(|r| r.contains(x, y))) {
            Some(index) => match self.show(index) {
                ControlOutcome::Nothing => ControlOutcome::Redraw,
                outcome => outcome,
            },
            None => ControlOutcome::Nothing,
        }
    }

    /// The bar: each title on a button's face, the shown one on the
    /// window's colour, open to its page, with a mark along its top in the
    /// accent's shade - and, with the focus, a ring round it in the same.
    /// A line in the border's colour under the rest.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        surface.fill(r, theme.panel);
        let line = theme.metric(Metric::TextHeight);
        surface.fill(Rect::new(r.x, r.y + r.height as i32 - 1, r.width, 1), theme.border);
        for (index, title) in self.titles.iter().enumerate() {
            let Some(t) = self.tab_rect(index) else { continue };
            let shown = self.shown == Some(index);
            let ty = t.y + (t.height.saturating_sub(line) / 2) as i32 + 1;
            if shown {
                let edge = if focused { theme.focus } else { theme.border };
                surface.fill(Rect::new(t.x, t.y, t.width, t.height), edge);
                let inner = if focused { 2 } else { 1 };
                surface.fill(Rect::new(t.x + inner, t.y + inner, t.width.saturating_sub(2 * inner as u32), t.height.saturating_sub(inner as u32)), theme.panel);
                surface.fill(Rect::new(t.x + inner, t.y + inner, t.width.saturating_sub(2 * inner as u32), 3), theme.focus);
                text_line(surface, t.x + PAD as i32, ty, title, (t.width / CELL_WIDTH) as usize, theme.text, glyphs, format);
            } else {
                let face = Rect::new(t.x + 1, t.y + 4, t.width.saturating_sub(2), t.height.saturating_sub(5));
                surface.fill(face, theme.button);
                text_line(surface, t.x + PAD as i32, ty + 2, title, (t.width / CELL_WIDTH) as usize, theme.button_text, glyphs, format);
            }
        }
    }

    /// What the screen reader says: the shown page's title, "tab", "selected", its
    /// place.
    pub fn spoken(&self) -> String {
        match self.shown {
            Some(i) => alloc::format!("{}, tab, selected, {} of {}", self.titles[i], i + 1, self.titles.len()),
            None => String::from("tabs, none"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn tabs() -> Tabs {
        Tabs::new(Rect::new(0, 0, 400, Tabs::height()), &["General", "Sound", "About"])
    }

    #[test]
    fn keys_and_presses_show_pages() {
        let mut t = tabs();
        assert_eq!(t.selected(), Some(0));
        assert_eq!(t.spoken(), "General, tab, selected, 1 of 3");
        assert_eq!(t.key(Key::Right), ControlOutcome::Selected(1));
        assert_eq!(t.key(Key::End), ControlOutcome::Selected(2));
        assert_eq!(t.key(Key::Right), ControlOutcome::Selected(0), "round");
        assert_eq!(t.key(Key::Left), ControlOutcome::Selected(2));
        assert_eq!(t.key(Key::Home), ControlOutcome::Selected(0));
        assert_eq!(t.key(Key::Down), ControlOutcome::Nothing);
        assert_eq!(t.turn(false), ControlOutcome::Selected(2));
        assert_eq!(t.turn(true), ControlOutcome::Selected(0));
        let sound = t.tab_rect(1).unwrap();
        assert_eq!(sound.x as u32, 7 * CELL_WIDTH + 2 * PAD);
        assert_eq!(t.pointer(sound.x + 3, 5, LEFT), ControlOutcome::Selected(1));
        t.pointer(0, 0, 0);
        assert_eq!(t.pointer(sound.x + 3, 5, LEFT), ControlOutcome::Redraw);
        t.pointer(0, 0, 0);
        assert_eq!(t.pointer(399, 5, LEFT), ControlOutcome::Nothing, "past the titles");
        assert_eq!(t.page_rect(Rect::new(0, 0, 400, 300)), Rect::new(0, Tabs::height() as i32, 400, 300 - Tabs::height()));
        assert_eq!(t.page_rect(Rect::new(0, 0, 400, 10)).height, 0);
        t.select(8);
        assert_eq!(t.selected(), Some(2));
        let mut none = Tabs::new(Rect::new(0, 0, 10, 10), &[]);
        assert_eq!(none.turn(true), ControlOutcome::Nothing);
        assert_eq!(none.key(Key::Right), ControlOutcome::Nothing);
        assert_eq!(none.spoken(), "tabs, none");
        none.select(0);
        assert_eq!(none.push("One"), 0);
        // Pages taken away: the shown one kept, or the one in its place.
        let mut t = tabs();
        t.select(2);
        t.remove(0);
        assert_eq!((t.titles().len(), t.selected()), (2, Some(1)), "About, moved down one");
        t.remove(1);
        assert_eq!(t.selected(), Some(0), "the shown one gone: the last");
        t.remove(5);
        t.remove(0);
        assert_eq!(t.selected(), None);
        assert_eq!(none.selected(), Some(0));
        assert_eq!(none.titles().len(), 1);
    }

    #[test]
    fn the_shown_tab_is_marked_in_the_accent() {
        for theme in [Theme::new(Format::XRGB8888), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), Theme::new(Format::XRGB8888).accented(Format::XRGB8888, 0x2B6CB0)] {
            let t = tabs();
            let (w, h) = (400u32, Tabs::height());
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let at = |pixels: &[u32], x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            t.draw(&mut surface, &theme, true, &mut None, &Format::XRGB8888);
            let shown = t.tab_rect(0).unwrap();
            assert_eq!(at(&pixels, shown.x, shown.y + 5), theme.role(Role::Focus), "the ring");
            assert_eq!(at(&pixels, shown.x + 5, shown.y + 2), theme.role(Role::Accent), "the mark");
            assert_eq!(at(&pixels, shown.x + 5, shown.y + 8), theme.role(Role::Window), "open to its page");
            let other = t.tab_rect(1).unwrap();
            assert_eq!(at(&pixels, other.x + 3, other.y + 8), theme.role(Role::Button));
            assert_eq!(at(&pixels, 399, h as i32 - 1), theme.role(Role::Border), "the line under the rest");
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            t.draw(&mut surface, &theme, false, &mut None, &Format::XRGB8888);
            assert_eq!(at(&pixels, shown.x, shown.y + 5), theme.role(Role::Border), "unfocused: no ring");
            assert_eq!(at(&pixels, shown.x + 5, shown.y + 2), theme.role(Role::Accent), "the mark stays");
        }
    }
}
