//! A date picker (widgets-1, group 7): a month's calendar - the month
//! and year at the top between two arrows, the days under the weekdays'
//! names in weeks from Monday (ISO 8601) - with one day chosen. Dates
//! are shown as ISO's `2027-01-31` and month `2027-01`, the same in every
//! language until the system has locales. Keys: Left and Right a day,
//! Up and Down a week, Page Up and Page Down a month (Shift: a year),
//! Home and End the month's first and last day. A press on a day
//! chooses it, on an arrow turns the month. Years 1 to 9999, in the
//! Gregorian calendar throughout (ISO's proleptic one).

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::{inset, number_text, text_line, ControlOutcome, CELL_WIDTH};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Theme};

/// The first and last year shown: ISO's four digits.
const FIRST_YEAR: i32 = 1;
const LAST_YEAR: i32 = 9999;

/// The weekdays from Monday, as the grid's heads and as said.
const HEADS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// An arrow button's width at each end of the top row.
const ARROW: u32 = 24;

fn leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The days in `month` (1 to 12) of `year`.
fn days_in(year: i32, month: u8) -> u8 {
    match month {
        2 if leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a date (H. Hinnant's `days_from_civil`).
fn days_from(year: i32, month: u8, day: u8) -> i64 {
    let (m, d) = (i64::from(month), i64::from(day));
    let y = i64::from(year) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date `days` after 1970-01-01 (`civil_from_days`).
fn date_at(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    ((yoe + era * 400 + i64::from(month <= 2)) as i32, month, day)
}

/// The weekday of a date: 0 Monday to 6 Sunday (1970-01-01 was a
/// Thursday).
fn weekday(year: i32, month: u8, day: u8) -> usize {
    (days_from(year, month, day) + 3).rem_euclid(7) as usize
}

/// A date fitted: the year into 1 to 9999, the month into 1 to 12, the
/// day into the month.
fn fit(year: i32, month: i32, day: i32) -> (i32, u8, u8) {
    let year = year.clamp(FIRST_YEAR, LAST_YEAR);
    let month = month.clamp(1, 12) as u8;
    (year, month, day.clamp(1, i32::from(days_in(year, month))) as u8)
}

/// `year-month-day` (or `year-month` if `day` is 0) written into
/// `buffer`: no allocation (the top row is drawn each frame).
fn iso(buffer: &mut [u8; 10], year: i32, month: u8, day: u8) -> &str {
    let mut put = |at: usize, value: u32, digits: usize| {
        for n in 0..digits {
            buffer[at + digits - 1 - n] = b'0' + (value / 10u32.pow(n as u32) % 10) as u8;
        }
    };
    put(0, year as u32, 4);
    put(5, u32::from(month), 2);
    put(8, u32::from(day), 2);
    buffer[4] = b'-';
    buffer[7] = b'-';
    let length = if day == 0 { 7 } else { 10 };
    core::str::from_utf8(&buffer[..length]).unwrap_or("")
}

/// A date picker.
pub struct DatePicker {
    pub rect: Rect,
    year: i32,
    month: u8,
    day: u8,
    buttons: u8,
}

impl DatePicker {
    /// A date picker at `rect` on a date (fitted: `fit`).
    pub fn new(rect: Rect, year: i32, month: i32, day: i32) -> DatePicker {
        let (year, month, day) = fit(year, month, day);
        DatePicker { rect, year, month, day, buttons: 0 }
    }

    /// The top row's height, the weekdays' row's, and a week's.
    fn rows() -> (u32, u32, u32) {
        (text_height() + 12, text_height() + 6, text_height() + 8)
    }

    /// The size the calendar wants: seven days of two characters with
    /// room, the top row, the weekdays and six weeks.
    pub fn size() -> (u32, u32) {
        let (top, heads, week) = DatePicker::rows();
        (7 * (2 * CELL_WIDTH + 12), top + heads + 6 * week)
    }

    /// The date chosen: year, month (1 to 12), day.
    pub fn date(&self) -> (i32, u8, u8) {
        (self.year, self.month, self.day)
    }

    /// Chooses a date (fitted) as the program asks: no outcome.
    pub fn set_date(&mut self, year: i32, month: i32, day: i32) {
        (self.year, self.month, self.day) = fit(year, month, day);
    }

    fn change(&mut self, (year, month, day): (i32, u8, u8)) -> ControlOutcome {
        let (year, month, day) = fit(year, i32::from(month), i32::from(day));
        if (year, month, day) == self.date() {
            return ControlOutcome::Nothing;
        }
        (self.year, self.month, self.day) = (year, month, day);
        ControlOutcome::Changed
    }

    /// `days` days on (or back), kept within the years shown.
    fn by_days(&mut self, days: i64) -> ControlOutcome {
        let first = days_from(FIRST_YEAR, 1, 1);
        let last = days_from(LAST_YEAR, 12, 31);
        self.change(date_at((days_from(self.year, self.month, self.day) + days).clamp(first, last)))
    }

    /// `months` months on (or back), the day kept if the month has it,
    /// else its last.
    fn by_months(&mut self, months: i32) -> ControlOutcome {
        let index = (self.year * 12 + i32::from(self.month) - 1 + months).clamp(FIRST_YEAR * 12, LAST_YEAR * 12 + 11);
        self.change(fit(index.div_euclid(12), index.rem_euclid(12) + 1, i32::from(self.day)))
    }

    /// A key, to the picker with the focus.
    pub fn key(&mut self, key: Key, shift: bool) -> ControlOutcome {
        match key {
            Key::Left => self.by_days(-1),
            Key::Right => self.by_days(1),
            Key::Up => self.by_days(-7),
            Key::Down => self.by_days(7),
            Key::PageUp => self.by_months(if shift { -12 } else { -1 }),
            Key::PageDown => self.by_months(if shift { 12 } else { 1 }),
            Key::Home => self.change((self.year, self.month, 1)),
            Key::End => self.change((self.year, self.month, days_in(self.year, self.month))),
            _ => ControlOutcome::Nothing,
        }
    }

    /// The arrows' places: the month before, the month after.
    pub fn arrow_rects(&self) -> (Rect, Rect) {
        let r = self.rect;
        let (top, _, _) = DatePicker::rows();
        let width = ARROW.min(r.width / 2);
        let height = top.min(r.height).saturating_sub(4);
        (Rect::new(r.x + 2, r.y + 2, width, height), Rect::new(r.x + r.width as i32 - width as i32 - 2, r.y + 2, width, height))
    }

    /// The grid's cell for a place of the month's grid (0 to 41: six weeks
    /// of seven days, Monday first).
    fn cell_rect(&self, place: usize) -> Rect {
        let r = self.rect;
        let (top, heads, week) = DatePicker::rows();
        let width = r.width / 7;
        let left = r.x + (r.width - 7 * width) as i32 / 2;
        Rect::new(left + (place % 7) as i32 * width as i32, r.y + (top + heads) as i32 + (place / 7) as i32 * week as i32, width, week)
    }

    /// The grid's place of the month's first day.
    fn first_place(&self) -> usize {
        weekday(self.year, self.month, 1)
    }

    /// The day of the month at a point, if one is drawn there.
    pub fn day_at(&self, x: i32, y: i32) -> Option<u8> {
        let first = self.first_place();
        let days = usize::from(days_in(self.year, self.month));
        (first..first + days).find(|&place| self.cell_rect(place).contains(x, y)).map(|place| (place - first + 1) as u8)
    }

    /// The pointer: a press on a day chooses it, on an arrow turns the
    /// month.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        // A form tells every control of every press: only its own count
        // (its weeks may reach past a rect smaller than `size`).
        if !pressed || !self.rect.contains(x, y) {
            return ControlOutcome::Nothing;
        }
        let (before, after) = self.arrow_rects();
        let outcome = if before.contains(x, y) {
            self.by_months(-1)
        } else if after.contains(x, y) {
            self.by_months(1)
        } else if let Some(day) = self.day_at(x, y) {
            self.change((self.year, self.month, day))
        } else {
            return ControlOutcome::Nothing;
        };
        // A press that changed nothing (the day chosen, the last month)
        // still takes the focus: drawn again.
        match outcome {
            ControlOutcome::Nothing => ControlOutcome::Redraw,
            outcome => outcome,
        }
    }

    /// The top row (the arrows on a button's face, the month between),
    /// the weekdays, the days; the chosen day in the selection's colour
    /// (the accent's with the focus) - and, with the focus, ringed in the
    /// accent's focus shade.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        // Drawn in a region of its rect: in one smaller than `size` the
        // weeks are cut at its edge, never drawn over what is beside it.
        let (mut inside, at) = surface.region(self.rect);
        let here = DatePicker { rect: Rect::new(self.rect.x - at.x, self.rect.y - at.y, self.rect.width, self.rect.height), ..*self };
        here.draw_here(&mut inside, theme, focused, glyphs, format);
    }

    /// `draw`, on a surface whose (0, 0) is where its rect's place is.
    fn draw_here(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        surface.fill(r, theme.panel);
        let line = text_height();
        let (top, heads, _) = DatePicker::rows();
        let (before, after) = self.arrow_rects();
        for (arrow, pointing_left) in [(before, true), (after, false)] {
            let face = super::edge_and_face(surface, arrow, theme, false);
            surface.fill(face, theme.button);
            // A small triangle, 4 wide, 7 high.
            let cx = arrow.x + (arrow.width / 2) as i32 - 2;
            let cy = arrow.y + (arrow.height / 2) as i32;
            for column in 0..4i32 {
                let half = if pointing_left { column } else { 3 - column };
                surface.fill(Rect::new(cx + column, cy - half, 1, (2 * half + 1) as u32), theme.button_text);
            }
        }
        let mut buffer = [0u8; 10];
        let month = iso(&mut buffer, self.year, self.month, 0);
        let width = month.len() as u32 * CELL_WIDTH;
        let ty = r.y + (top.saturating_sub(line) / 2) as i32;
        text_line(surface, r.x + (r.width.saturating_sub(width) / 2) as i32, ty, month, month.len(), theme.text, glyphs, format);
        for (index, head) in HEADS.iter().enumerate() {
            let cell = self.cell_rect(index);
            let x = cell.x + (cell.width.saturating_sub(2 * CELL_WIDTH) / 2) as i32;
            text_line(surface, x, r.y + top as i32 + (heads.saturating_sub(line) / 2) as i32, head, 2, theme.text, glyphs, format);
        }
        surface.fill(Rect::new(r.x, r.y + (top + heads) as i32 - 2, r.width, 1), theme.border);
        let first = self.first_place();
        for day in 1..=days_in(self.year, self.month) {
            let cell = self.cell_rect(first + usize::from(day) - 1);
            let chosen = day == self.day;
            if chosen {
                if focused {
                    surface.fill(cell, theme.focus);
                    surface.fill(inset(cell, 2), theme.panel);
                    surface.fill(inset(cell, 3), theme.title_focused);
                } else {
                    surface.fill(inset(cell, 1), theme.selection_unfocused);
                }
            }
            let mut digits = [0u8; 24];
            let text = number_text(&mut digits, i64::from(day), b"");
            let x = cell.x + (cell.width.saturating_sub(text.len() as u32 * CELL_WIDTH) / 2) as i32;
            let y = cell.y + (cell.height.saturating_sub(line) / 2) as i32;
            text_line(surface, x, y, text, 2, if chosen { theme.title_text } else { theme.text }, glyphs, format);
        }
    }

    /// What the screen reader says: "2027-01-31, Sunday, date picker".
    pub fn spoken(&self) -> String {
        let mut buffer = [0u8; 10];
        let date = iso(&mut buffer, self.year, self.month, self.day);
        alloc::format!("{date}, {}, date picker", WEEKDAYS[weekday(self.year, self.month, self.day)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn picker(year: i32, month: i32, day: i32) -> DatePicker {
        let (width, height) = DatePicker::size();
        DatePicker::new(Rect::new(0, 0, width, height), year, month, day)
    }

    #[test]
    fn the_calendar_s_sums() {
        assert_eq!(days_from(1970, 1, 1), 0);
        assert_eq!(date_at(0), (1970, 1, 1));
        for (date, day) in [((2000, 2, 29), 1), ((2027, 1, 1), 4), ((1, 1, 1), 0), ((9999, 12, 31), 4), ((1900, 3, 1), 3), ((2024, 12, 31), 1)] {
            let (y, m, d) = date;
            assert_eq!(weekday(y, m, d), day, "{y}-{m}-{d}");
            assert_eq!(date_at(days_from(y, m, d)), date);
        }
        assert_eq!(days_in(2000, 2), 29);
        assert_eq!(days_in(1900, 2), 28);
        assert_eq!(days_in(2024, 2), 29);
        assert_eq!(days_in(2027, 4), 30);
        assert_eq!(fit(0, 13, 40), (1, 12, 31));
        assert_eq!(fit(10_000, 2, 30), (9999, 2, 28));
        assert_eq!(fit(2027, -3, 0), (2027, 1, 1));
        let mut buffer = [0u8; 10];
        assert_eq!(iso(&mut buffer, 7, 3, 0), "0007-03");
        assert_eq!(iso(&mut buffer, 2027, 12, 5), "2027-12-05");
    }

    #[test]
    fn the_keys_move_by_days_weeks_months_and_years() {
        let mut p = picker(2027, 1, 31);
        assert_eq!(p.spoken(), "2027-01-31, Sunday, date picker");
        assert_eq!(p.key(Key::Right, false), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 2, 1), "over the month's end");
        assert_eq!(p.key(Key::Left, false), ControlOutcome::Changed);
        assert_eq!(p.key(Key::PageDown, false), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 2, 28), "the 31st kept as February's last");
        assert_eq!(p.key(Key::Up, false), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 2, 21));
        assert_eq!(p.key(Key::Down, false), ControlOutcome::Changed);
        assert_eq!(p.key(Key::Home, false), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 2, 1));
        assert_eq!(p.key(Key::Home, false), ControlOutcome::Nothing);
        assert_eq!(p.key(Key::End, false), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 2, 28));
        assert_eq!(p.key(Key::PageUp, true), ControlOutcome::Changed);
        assert_eq!(p.date(), (2026, 2, 28));
        assert_eq!(p.key(Key::PageDown, true), ControlOutcome::Changed);
        assert_eq!(p.key(Key::PageUp, false), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 1, 28));
        assert_eq!(p.key(Key::Enter, false), ControlOutcome::Nothing);
        assert_eq!(p.key(Key::Char('x'), false), ControlOutcome::Nothing);
        // The ends: nothing past 0001-01-01 or 9999-12-31.
        let mut first = picker(1, 1, 1);
        assert_eq!(first.key(Key::Left, false), ControlOutcome::Nothing);
        assert_eq!(first.key(Key::PageUp, true), ControlOutcome::Nothing);
        assert_eq!(first.key(Key::Up, false), ControlOutcome::Nothing);
        let mut last = picker(9999, 12, 31);
        assert_eq!(last.key(Key::Right, false), ControlOutcome::Nothing);
        assert_eq!(last.key(Key::PageDown, false), ControlOutcome::Nothing);
        assert_eq!(last.key(Key::Down, false), ControlOutcome::Nothing);
        last.set_date(2024, 2, 30);
        assert_eq!(last.date(), (2024, 2, 29), "fitted");
    }

    #[test]
    fn a_press_chooses_a_day_or_turns_the_month() {
        let mut p = picker(2027, 1, 1);
        // January 2027 starts on a Friday: place 4.
        let fifth = p.cell_rect(4 + 4);
        assert_eq!(p.day_at(fifth.x + 2, fifth.y + 2), Some(5));
        assert_eq!(p.day_at(p.cell_rect(0).x + 2, p.cell_rect(0).y + 2), None, "before the 1st: no day");
        assert_eq!(p.pointer(fifth.x + 2, fifth.y + 2, LEFT), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 1, 5));
        assert_eq!(p.pointer(fifth.x + 2, fifth.y + 2, LEFT), ControlOutcome::Nothing, "held, no new press");
        p.pointer(fifth.x + 2, fifth.y + 2, 0);
        assert_eq!(p.pointer(fifth.x + 2, fifth.y + 2, LEFT), ControlOutcome::Redraw, "the day chosen again");
        p.pointer(0, 0, 0);
        let (before, after) = p.arrow_rects();
        assert_eq!(p.pointer(after.x + 1, after.y + 1, LEFT), ControlOutcome::Changed);
        assert_eq!(p.date(), (2027, 2, 5));
        p.pointer(0, 0, 0);
        assert_eq!(p.pointer(before.x + 1, before.y + 1, LEFT), ControlOutcome::Changed);
        p.pointer(0, 0, 0);
        assert_eq!(p.pointer(p.rect.x + 80, p.rect.y + 2, LEFT), ControlOutcome::Nothing, "the month's title");
        assert_eq!(p.date(), (2027, 1, 5));
    }

    #[test]
    fn a_rect_smaller_than_its_size_is_never_drawn_or_pressed_past() {
        let format = Format::XRGB8888;
        let (w, h) = DatePicker::size();
        // Two weeks' room: the rest cut off.
        let mut p = DatePicker::new(Rect::new(0, 0, w, h / 2), 2027, 1, 1);
        let mut pixels = alloc::vec![0u32; (w * h) as usize];
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        p.draw(&mut surface, &Theme::new(format), true, &mut None, &format);
        assert!(pixels[(w * (h / 2)) as usize..].iter().all(|&px| px == 0), "nothing drawn under its rect");
        let cut = p.cell_rect(4 + 27);
        assert_eq!(p.pointer(cut.x + 2, cut.y + 2, LEFT), ControlOutcome::Nothing, "the 28th, cut off: no press");
        assert_eq!(p.date(), (2027, 1, 1));
    }

    #[test]
    fn drawn_in_the_theme() {
        let format = Format::XRGB8888;
        let mut p = picker(2027, 1, 13);
        p.rect = p.rect.offset(4, 4);
        let (w, h) = (p.rect.width + 8, p.rect.height + 8);
        for (theme, focused) in [(Theme::new(format), true), (Theme::new(format), false), (Theme::high_contrast(format), true), (Theme::light(format), false)] {
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            p.draw(&mut surface, &theme, focused, &mut None, &format);
            let at = |x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            // The 13th: Wednesday of the grid's third week, place 16.
            let cell = p.cell_rect(16);
            if focused {
                assert_eq!(at(cell.x, cell.y), theme.role(Role::Focus), "the ring");
                assert_eq!(at(cell.x + 2, cell.y + 2), theme.role(Role::Window), "a gap inside it");
                assert_eq!(at(cell.x + 3, cell.y + 3), theme.role(Role::Selection));
            } else {
                assert_eq!(at(cell.x + 1, cell.y + 1), theme.role(Role::SelectionUnfocused));
            }
            let other = p.cell_rect(17);
            assert_eq!(at(other.x + 1, other.y + 1), theme.role(Role::Window), "another day on the window");
            let (before, _) = p.arrow_rects();
            assert_eq!(at(before.x, before.y), theme.role(Role::Edge));
            assert_eq!(at(before.x + 2, before.y + 2), theme.role(Role::Button));
            // Text in the chosen cell, in the selection's text colour; the
            // month's title and the other days in the text's.
            let inside = |r: Rect, colour: u32| (r.y..r.y + r.height as i32).any(|y| (r.x..r.x + r.width as i32).any(|x| at(x, y) == colour));
            assert!(inside(cell, theme.role(Role::SelectionText)));
            assert!(inside(other, theme.role(Role::Text)));
            assert!(inside(Rect::new(p.rect.x + 30, p.rect.y, p.rect.width - 60, 20), theme.role(Role::Text)));
        }
    }
}
