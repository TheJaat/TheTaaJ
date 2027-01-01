//! calendar (K236): a month in weeks, Monday first, today marked, on
//! the toolkit's `Grid` (1.1). `calendar` shows this month (UTC);
//! `calendar YEAR MONTH` that one. The arrows move over the days - off
//! the month's first or last, to the month before or after; Enter (or a
//! click on the selected day) chooses one. Page Up and Page Down go a
//! month back or on, Home back to this month; the buttons do the same.
//! The dates are `gui::clock` (host-tested).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::clock::{civil, month_grid, Date, MONTHS, WEEKDAYS};
use gui::text::Key;
use gui::toolkit::Button;
use gui::widgets::{column, inset, row, Form, FormEvent, Grid, GridOutcome, Size, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 340;
const HEIGHT: u32 = 300;
/// The form's widgets: the month's name, the weekdays, three buttons.
const BACK: usize = 2;
const TODAY: usize = 3;
const ON: usize = 4;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[calendar] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

struct Calendar {
    app: App,
    form: Form,
    days: Grid,
    month: Date,
    today: Date,
}

impl Calendar {
    /// The month's days into the grid; `select` a day of it, if any
    /// (0 for none, u32::MAX for its last).
    fn fill(&mut self, select: u32) {
        let Date { year, month, .. } = self.month;
        let length = Date::month_length(year, month);
        let select = select.min(length);
        let (mut chosen, mut marked) = (None, None);
        for (n, &day) in month_grid(year, month).iter().flatten().enumerate() {
            let mut text = String::new();
            if day > 0 {
                let _ = write!(text, "{day}");
            }
            self.days.set(n, &text);
            if day > 0 && day == select {
                chosen = Some(n);
            }
            if day > 0 && self.today == (Date { year, month, day }) {
                marked = Some(n);
            }
        }
        self.days.select(chosen);
        self.days.mark(marked);
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(0) {
            *text = alloc::format!("{} {}", MONTHS[month as usize - 1], year);
        }
        let first = Date { year, month, day: 1 };
        log!("{} {}: {} days, starts on {}", MONTHS[month as usize - 1], year, length, WEEKDAYS[first.weekday()]);
        let said = alloc::format!("{} {}", MONTHS[month as usize - 1], year);
        self.app.say(&said);
    }

    fn show(&mut self) {
        let days = &self.days;
        self.app.draw_with(&self.form, |surface, theme, glyphs, format| days.draw(surface, theme, true, glyphs, format));
    }

    /// A month back or on (0: this month, today selected).
    fn go(&mut self, months: i64, select: u32) {
        if months == 0 {
            self.month = Date { day: 1, ..self.today };
            self.fill(self.today.day);
        } else {
            self.month = self.month.months_on(months);
            self.fill(select);
        }
        self.show();
    }

    fn grid(&mut self, outcome: GridOutcome) {
        match outcome {
            GridOutcome::Selected(_) => self.show(),
            GridOutcome::Activated(n) => {
                let Date { year, month, .. } = self.month;
                let day: u32 = self.days.cell(n).parse().unwrap_or(0);
                let date = Date { year, month, day };
                log!("{year}-{month:02}-{day:02} chosen, a {}", WEEKDAYS[date.weekday()]);
                let said = alloc::format!("{} {} {} {}", WEEKDAYS[date.weekday()], day, MONTHS[month as usize - 1], year);
                self.app.say(&said);
            }
            GridOutcome::Beyond(-1) => self.go(-1, u32::MAX),
            GridOutcome::Beyond(_) => self.go(1, 1),
            GridOutcome::Nothing => {}
        }
    }
}

fn main() -> i64 {
    let (today, ..) = civil(taaj::realtime_ns());
    let arguments = taaj::arguments();
    let month = match arguments.as_slice() {
        [] => Date { day: 1, ..today },
        [year, month] => match (year.parse::<i64>(), month.parse::<u32>()) {
            (Ok(year), Ok(month @ 1..=12)) => Date { year, month, day: 1 },
            _ => {
                eprintln!("usage: calendar [YEAR MONTH]");
                return 1;
            }
        },
        _ => {
            eprintln!("usage: calendar [YEAR MONTH]");
            return 1;
        }
    };
    let app = match App::open(b"calendar", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("calendar: no window: {}", error.describe());
            return 1;
        }
    };
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(20), Size::Fixed(20), Size::Fill(1), Size::Fixed(28)], 6);
    let buttons = row(parts[3], &[Size::Fill(1); 3], 8);
    let widgets = Vec::from([
        Widget::Label { rect: parts[0], text: String::new() },
        Widget::Label { rect: parts[1], text: String::from(" Mo  Tu  We  Th  Fr  Sa  Su") },
        Widget::Button(Button::new(buttons[0], b"<")),
        Widget::Button(Button::new(buttons[1], b"today")),
        Widget::Button(Button::new(buttons[2], b">")),
    ]);
    let mut calendar = Calendar { app, form: Form::new(widgets), days: Grid::new(parts[2], 7, 6), month, today };
    log!("window {} open, {}x{}; today is {}-{:02}-{:02}", calendar.app.window.id(), WIDTH, HEIGHT, today.year, today.month, today.day);
    calendar.fill(if (month.year, month.month) == (today.year, today.month) { today.day } else { 0 });
    calendar.show();
    loop {
        match calendar.app.next() {
            AppEvent::Key(Key::PageUp) => calendar.go(-1, 0),
            AppEvent::Key(Key::PageDown) => calendar.go(1, 0),
            AppEvent::Key(Key::Home) => calendar.go(0, 0),
            AppEvent::Key(key @ (Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter | Key::End)) => {
                let outcome = calendar.days.key(key);
                calendar.grid(outcome);
            }
            AppEvent::Key(key) => {
                let shift = calendar.app.shift;
                match calendar.form.key(key, shift) {
                    FormEvent::Clicked(BACK) => calendar.go(-1, 0),
                    FormEvent::Clicked(TODAY) => calendar.go(0, 0),
                    FormEvent::Clicked(ON) => calendar.go(1, 0),
                    _ => calendar.show(),
                }
            }
            AppEvent::Pointer { x, y, buttons } => match calendar.form.pointer(x, y, buttons) {
                FormEvent::Clicked(BACK) => calendar.go(-1, 0),
                FormEvent::Clicked(TODAY) => calendar.go(0, 0),
                FormEvent::Clicked(ON) => calendar.go(1, 0),
                FormEvent::Nothing => {
                    let outcome = calendar.days.pointer(x, y, buttons);
                    calendar.grid(outcome);
                }
                _ => calendar.show(),
            },
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => calendar.show(),
            AppEvent::Copy | AppEvent::Paste(_) | AppEvent::Wheel { .. } | AppEvent::Focus(_) | AppEvent::Chosen { .. } | AppEvent::Dropped { .. } => {}
        }
    }
}
