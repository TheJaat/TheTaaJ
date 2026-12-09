//! calendar (K236): a month in weeks, Monday first, today marked.
//! `calendar` shows this month (UTC); `calendar YEAR MONTH` that one.
//! Left and Right (or Page Up and Page Down) go a month back or on, Up
//! and Down a year, Home back to this month; the buttons do the same.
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
use gui::widgets::{column, inset, row, Form, FormEvent, Size, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 340;
const HEIGHT: u32 = 300;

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
    month: Date,
    today: Date,
}

impl Calendar {
    fn show(&mut self) {
        let Date { year, month, .. } = self.month;
        let mut lines = Vec::new();
        lines.push(alloc::format!("{} {}", MONTHS[month as usize - 1], year));
        lines.push(String::from(" Mo Tu We Th Fr Sa Su"));
        for week in month_grid(year, month) {
            let mut line = String::new();
            for day in week {
                let today = self.today == Date { year, month, day };
                match day {
                    0 => line.push_str("   "),
                    _ if today => {
                        let _ = write!(line, "[{day:>2}");
                    }
                    _ => {
                        let _ = write!(line, " {day:>2}");
                    }
                }
            }
            lines.push(line);
        }
        for (n, text) in lines.into_iter().enumerate() {
            if let Some(Widget::Label { text: there, .. }) = self.form.widgets.get_mut(n) {
                *there = text;
            }
        }
        self.app.draw(&self.form);
        let first = Date { year, month, day: 1 };
        log!("{} {}: {} days, starts on {}", MONTHS[month as usize - 1], year, Date::month_length(year, month), WEEKDAYS[first.weekday()]);
        let said = alloc::format!("{} {}", MONTHS[month as usize - 1], year);
        self.app.say(&said);
    }

    fn go(&mut self, months: i64) {
        self.month = if months == 0 { Date { day: 1, ..self.today } } else { self.month.months_on(months) };
        self.show();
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
    let parts = column(inset(app.bounds(), 12), &[Size::Fill(1), Size::Fixed(28)], 8);
    let lines = column(parts[0], &[Size::Fill(1); 8], 2);
    let buttons = row(parts[1], &[Size::Fill(1); 3], 8);
    let mut widgets: Vec<Widget> = lines.iter().map(|&rect| Widget::Label { rect, text: String::new() }).collect();
    widgets.push(Widget::Button(Button::new(buttons[0], b"<")));
    widgets.push(Widget::Button(Button::new(buttons[1], b"today")));
    widgets.push(Widget::Button(Button::new(buttons[2], b">")));
    let mut calendar = Calendar { app, form: Form::new(widgets), month, today };
    log!("window {} open, {}x{}; today is {}-{:02}-{:02}", calendar.app.window.id(), WIDTH, HEIGHT, today.year, today.month, today.day);
    calendar.show();
    loop {
        match calendar.app.next() {
            AppEvent::Key(Key::Left | Key::PageUp) => calendar.go(-1),
            AppEvent::Key(Key::Right | Key::PageDown) => calendar.go(1),
            AppEvent::Key(Key::Up) => calendar.go(-12),
            AppEvent::Key(Key::Down) => calendar.go(12),
            AppEvent::Key(Key::Home) => calendar.go(0),
            AppEvent::Key(key) => {
                let shift = calendar.app.shift;
                match calendar.form.key(key, shift) {
                    FormEvent::Clicked(8) => calendar.go(-1),
                    FormEvent::Clicked(9) => calendar.go(0),
                    FormEvent::Clicked(10) => calendar.go(1),
                    _ => calendar.app.draw(&calendar.form),
                }
            }
            AppEvent::Pointer { x, y, buttons } => match calendar.form.pointer(x, y, buttons) {
                FormEvent::Clicked(8) => calendar.go(-1),
                FormEvent::Clicked(9) => calendar.go(0),
                FormEvent::Clicked(10) => calendar.go(1),
                FormEvent::Nothing => {}
                _ => calendar.app.draw(&calendar.form),
            },
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => calendar.show(),
            AppEvent::Copy | AppEvent::Paste(_) | AppEvent::Wheel { .. } | AppEvent::Focus(_) => {}
        }
    }
}
