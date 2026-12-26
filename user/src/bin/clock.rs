//! clock (K236): the time of day (UTC: the time zone is libc's, J103), a
//! stopwatch and a countdown timer, on the toolkit. `clock` shows the
//! time and the stopwatch; `clock timer SECONDS` starts a timer, and
//! when it is done the window asks for the user's attention (K126), a
//! notification says so, and so does the screen reader (K127). The time
//! is drawn large (`Label::draw_large`, toolkit 1.2). Space starts and stops whichever is
//! shown, R resets, T switches between the stopwatch and the timer;
//! its buttons do the same. The arithmetic is `gui::clock` (host-tested).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::clock::{civil, duration, Stopwatch, Timer, WEEKDAYS};
use gui::text::Key;
use gui::toolkit::{Button, Label};
use gui::widgets::{column, inset, row, Form, FormEvent, Size, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 300;
const HEIGHT: u32 = 230;
/// The time's size: three times the usual text.
const LARGE: u32 = 3;
/// How often the window is drawn again while something runs: ten times
/// a second (the tenths shown); once a second otherwise.
const FAST: u64 = 10;
const SLOW: u64 = 100;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[clock] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Stopwatch,
    Timer,
}

struct Clock {
    app: App,
    form: Form,
    watch: Stopwatch,
    timer: Timer,
    shown: Shown,
}

impl Clock {
    fn set(&mut self, n: usize, value: String) {
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(n) {
            *text = value;
        }
    }

    fn show(&mut self) {
        let now = taaj::monotonic_ns();
        let (date, h, m, s) = civil(taaj::realtime_ns());
        // The time is drawn large over its label's place; the label
        // keeps the text for the screen reader.
        let time = alloc::format!("{h:02}:{m:02}:{s:02}");
        self.set(0, alloc::format!("{time} UTC"));
        self.set(1, alloc::format!("{} {} {} {}", WEEKDAYS[date.weekday()], date.day, gui::clock::MONTHS[date.month as usize - 1], date.year));
        let line = match self.shown {
            Shown::Stopwatch => alloc::format!("stopwatch {}{}", duration(self.watch.elapsed(now)), if self.watch.running() { "" } else { " (stopped)" }),
            Shown::Timer => alloc::format!("timer {} left{}", duration(self.timer.left(now)), if self.timer.running() { "" } else { " (paused)" }),
        };
        self.set(2, line);
        let place = self.form.widgets[0].rect();
        self.app.draw_with(&self.form, |surface, theme, _, _| Label { rect: place }.draw_large(surface, time.as_bytes(), LARGE, theme));
    }

    fn toggle(&mut self) {
        let now = taaj::monotonic_ns();
        match self.shown {
            Shown::Stopwatch => {
                self.watch.toggle(now);
                log!("stopwatch {} at {}", if self.watch.running() { "started" } else { "stopped" }, duration(self.watch.elapsed(now)));
            }
            Shown::Timer => {
                self.timer.toggle(now);
                log!("timer {} with {} left", if self.timer.running() { "started" } else { "paused" }, duration(self.timer.left(now)));
            }
        }
        self.show();
    }

    fn reset(&mut self) {
        match self.shown {
            Shown::Stopwatch => self.watch.reset(),
            Shown::Timer => self.timer = Timer::new(self.timer.length),
        }
        log!("reset");
        self.show();
    }

    fn switch(&mut self) {
        self.shown = if self.shown == Shown::Stopwatch { Shown::Timer } else { Shown::Stopwatch };
        self.show();
    }

    fn running(&self) -> bool {
        self.watch.running() || self.timer.running()
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let timer_seconds = match arguments.as_slice() {
        [word, seconds] if word == "timer" => match seconds.parse::<u64>() {
            Ok(s) if s > 0 => Some(s),
            _ => {
                eprintln!("usage: clock [timer SECONDS]");
                return 1;
            }
        },
        [] => None,
        _ => {
            eprintln!("usage: clock [timer SECONDS]");
            return 1;
        }
    };
    let app = match App::open(b"clock", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("clock: no window: {}", error.describe());
            return 1;
        }
    };
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(48), Size::Fixed(24), Size::Fixed(24), Size::Fill(1)], 8);
    let buttons = row(parts[3], &[Size::Fill(1); 3], 8);
    let widgets = Vec::from([
        Widget::Label { rect: parts[0], text: String::new() },
        Widget::Label { rect: parts[1], text: String::new() },
        Widget::Label { rect: parts[2], text: String::new() },
        Widget::Button(Button::new(buttons[0], b"start/stop")),
        Widget::Button(Button::new(buttons[1], b"reset")),
        Widget::Button(Button::new(buttons[2], b"timer")),
    ]);
    let mut clock = Clock { app, form: Form::new(widgets), watch: Stopwatch::default(), timer: Timer::new(timer_seconds.unwrap_or(60) * 1_000_000_000), shown: Shown::Stopwatch };
    if timer_seconds.is_some() {
        clock.shown = Shown::Timer;
        clock.timer.toggle(taaj::monotonic_ns());
        log!("timer of {} s started", timer_seconds.unwrap_or(0));
    }
    clock.show();
    log!("window {} open, {}x{}", clock.app.window.id(), WIDTH, HEIGHT);
    loop {
        let every = if clock.running() { FAST } else { SLOW };
        let event = clock.app.next_until(taaj::ticks() + every);
        let now = taaj::monotonic_ns();
        if clock.timer.done(now) {
            log!("the timer of {} s is done", clock.timer.length / 1_000_000_000);
            clock.app.attention();
            clock.app.notify("clock: the timer is done");
            clock.app.say("the timer is done");
        }
        let Some(event) = event else {
            clock.show();
            continue;
        };
        match event {
            AppEvent::Key(Key::Char(' ')) => clock.toggle(),
            AppEvent::Key(Key::Char('r')) => clock.reset(),
            AppEvent::Key(Key::Char('t')) => clock.switch(),
            AppEvent::Key(key) => {
                let shift = clock.app.shift;
                match clock.form.key(key, shift) {
                    FormEvent::Clicked(3) => clock.toggle(),
                    FormEvent::Clicked(4) => clock.reset(),
                    FormEvent::Clicked(5) => clock.switch(),
                    _ => {
                        clock.show();
                        clock.app.read(&clock.form);
                    }
                }
            }
            AppEvent::Pointer { x, y, buttons } => match clock.form.pointer(x, y, buttons) {
                FormEvent::Clicked(3) => clock.toggle(),
                FormEvent::Clicked(4) => clock.reset(),
                FormEvent::Clicked(5) => clock.switch(),
                FormEvent::Nothing => {}
                _ => clock.show(),
            },
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => clock.show(),
            AppEvent::Copy | AppEvent::Paste(_) | AppEvent::Wheel { .. } | AppEvent::Focus(_) | AppEvent::Chosen { .. } | AppEvent::Dropped { .. } => {}
        }
    }
}
