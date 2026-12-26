//! calc - a calculator in a window (K121), on the toolkit (K118).
//!
//! The sum as typed above, its value under it; buttons for the digits
//! and operators, or the keys: digits, + - * / % ( ) and the point, Enter
//! or = to work it out (`gui::calc`), Backspace, Escape to clear, Ctrl+
//! Shift+C to copy the value. Tab moves between the buttons, Enter or
//! space presses the one with the focus.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::calc::{evaluate, format};
use gui::text::Key;
use gui::toolkit::Button;
use gui::widgets::{column, inset, row, Form, FormEvent, Size, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 300;
const HEIGHT: u32 = 360;

/// The buttons, row by row: what each types (or does).
const KEYS: [[&str; 4]; 5] = [["7", "8", "9", "/"], ["4", "5", "6", "*"], ["1", "2", "3", "-"], ["0", ".", "=", "+"], ["(", ")", "C", "%"]];

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[calc] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

struct Calc {
    app: App,
    form: Form,
    sum: String,
    value: String,
}

impl Calc {
    fn new(app: App) -> Calc {
        let parts = column(inset(app.bounds(), 12), &[Size::Fixed(24), Size::Fixed(24), Size::Fill(1)], 8);
        let mut widgets = Vec::from([Widget::Label { rect: parts[0], text: String::new() }, Widget::Label { rect: parts[1], text: String::from("0") }]);
        let rows = column(parts[2], &[Size::Fill(1); 5], 8);
        for (keys, area) in KEYS.iter().zip(rows) {
            for (key, place) in keys.iter().zip(row(area, &[Size::Fill(1); 4], 8)) {
                widgets.push(Widget::Button(Button::new(place, key.as_bytes())));
            }
        }
        Calc { app, form: Form::new(widgets), sum: String::new(), value: String::from("0") }
    }

    fn show(&mut self) {
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(0) {
            text.clone_from(&self.sum);
        }
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(1) {
            *text = alloc::format!("= {}", self.value);
        }
        self.app.draw(&self.form);
    }

    /// What a button or a key does.
    fn press(&mut self, what: &str) {
        match what {
            "=" => {
                match evaluate(&self.sum) {
                    Ok(value) => self.value = format(value),
                    Err(error) => self.value = String::from(error.describe()),
                }
                log!("{} = {}", self.sum, self.value);
                // The screen reader (K127): the answer.
                let said = alloc::format!("equals {}", self.value);
                self.app.say(&said);
            }
            "C" => {
                self.sum.clear();
                self.value = String::from("0");
                self.app.say("clear");
            }
            "back" => {
                self.sum.pop();
                self.app.say("deleted");
            }
            typed if self.sum.len() < 40 => {
                self.sum.push_str(typed);
                self.app.say(typed);
            }
            _ => {}
        }
        self.show();
    }
}

fn main() -> i64 {
    let app = match App::open(b"calc", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("calc: no window: {}", error.describe());
            return 1;
        }
    };
    let mut calc = Calc::new(app);
    calc.show();
    log!("window {} open, {}x{}", calc.app.window.id(), WIDTH, HEIGHT);
    loop {
        match calc.app.next() {
            AppEvent::Key(Key::Char(c)) if "0123456789.+-*/%()x".contains(c) => {
                let mut typed = [0u8; 4];
                calc.press(c.encode_utf8(&mut typed));
            }
            AppEvent::Key(Key::Char('=') | Key::Enter) => calc.press("="),
            AppEvent::Key(Key::Backspace) => calc.press("back"),
            AppEvent::Escape => calc.press("C"),
            AppEvent::Key(key) => {
                let shift = calc.app.shift;
                if let FormEvent::Clicked(index) = calc.form.key(key, shift) {
                    calc.press(KEYS[(index - 2) / 4][(index - 2) % 4]);
                } else {
                    calc.show();
                    // Tab: the key now with the focus, said (K127).
                    calc.app.read(&calc.form);
                }
            }
            AppEvent::Pointer { x, y, buttons } => match calc.form.pointer(x, y, buttons) {
                FormEvent::Clicked(index) => calc.press(KEYS[(index - 2) / 4][(index - 2) % 4]),
                FormEvent::Nothing => {}
                _ => calc.show(),
            },
            AppEvent::Copy => {
                let _ = calc.app.window.copy(calc.value.as_bytes());
                log!("copied {}", calc.value);
            }
            AppEvent::Paste(text) => {
                for c in String::from_utf8_lossy(&text).chars().filter(|c| "0123456789.+-*/%()x ".contains(*c)) {
                    let mut typed = [0u8; 4];
                    calc.sum.push_str(c.encode_utf8(&mut typed));
                }
                calc.show();
            }
            AppEvent::Close => {
                log!("closed by its close box");
                return 0;
            }
            AppEvent::Gone => return 2,
            // High contrast (K127): drawn again in the new colours.
            AppEvent::Theme => calc.show(),
            AppEvent::Wheel { .. } | AppEvent::Focus(_) | AppEvent::Chosen { .. } | AppEvent::Dropped { .. } => {}
        }
    }
}
