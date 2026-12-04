//! settings - the user's settings in a window (K121), on the toolkit:
//! the pointer's speed, high contrast, the magnifier, the keyboard's
//! layout. Each button asks the window server (`Request::Setting`), as
//! the shell's `display accel`, `contrast`, `zoom` and `layout` do.
//! Tab and Enter work them from the keyboard.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::toolkit::Button;
use gui::widgets::{column, inset, row, Form, FormEvent, Size, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 440;
const HEIGHT: u32 = 300;

/// Each row: its name, and its buttons - their words, and the setting
/// each asks for (the display's message, and its value).
const ROWS: [(&str, &[(&str, u8, u8)]); 5] = [
    ("Pointer speed", &[("0", abi::display::ACCEL, 0), ("1", abi::display::ACCEL, 1), ("2", abi::display::ACCEL, 2), ("3", abi::display::ACCEL, 3)]),
    ("High contrast", &[("off", abi::display::CONTRAST, 0), ("on", abi::display::CONTRAST, 1)]),
    ("Magnifier", &[("1", abi::display::ZOOM, 1), ("2", abi::display::ZOOM, 2), ("3", abi::display::ZOOM, 3)]),
    ("Keyboard", &[("us", abi::display::LAYOUT, 0), ("dvorak", abi::display::LAYOUT, 1)]),
    ("Screen reader", &[("off", abi::display::READER, 0), ("on", abi::display::READER, 1)]),
];

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<128>::new();
        let _ = write!(line, "[settings] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

fn main() -> i64 {
    let mut app = match App::open(b"settings", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("settings: no window: {}", error.describe());
            return 1;
        }
    };
    let parts = column(inset(app.bounds(), 16), &[Size::Fill(1), Size::Fill(1), Size::Fill(1), Size::Fill(1), Size::Fill(1), Size::Fixed(24)], 12);
    let mut widgets = Vec::new();
    // Which (row, button) each widget is: labels are none.
    let mut what = Vec::new();
    for (n, (name, buttons)) in ROWS.iter().enumerate() {
        let mut sizes = Vec::from([Size::Fixed(170)]);
        sizes.extend(buttons.iter().map(|_| Size::Fill(1)));
        let places = row(parts[n], &sizes, 8);
        widgets.push(Widget::Label { rect: places[0], text: String::from(*name) });
        what.push(None);
        for (b, (word, _, _)) in buttons.iter().enumerate() {
            widgets.push(Widget::Button(Button::new(places[b + 1], word.as_bytes())));
            what.push(Some((n, b)));
        }
    }
    let status = widgets.len();
    widgets.push(Widget::Label { rect: parts[ROWS.len()], text: String::from("Tab, Enter: from the keyboard") });
    what.push(None);
    let mut form = Form::new(widgets);
    app.draw(&form);
    log!("window {} open, {}x{}", app.window.id(), WIDTH, HEIGHT);
    loop {
        let event = match app.next() {
            AppEvent::Key(key) => {
                let shift = app.shift;
                form.key(key, shift)
            }
            AppEvent::Pointer { x, y, buttons } => form.pointer(x, y, buttons),
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            // High contrast (K127): drawn again in the new colours.
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        };
        match event {
            FormEvent::Clicked(index) => {
                if let Some((n, b)) = what[index] {
                    let (name, buttons) = ROWS[n];
                    let (word, kind, value) = buttons[b];
                    app.window.setting(kind, value);
                    log!("asked: {name} {word}");
                    if let Some(Widget::Label { text, .. }) = form.widgets.get_mut(status) {
                        *text = alloc::format!("{name}: {word}");
                    }
                    app.say(&alloc::format!("{name}: {word}"));
                }
                app.draw(&form);
            }
            FormEvent::Nothing => {}
            _ => app.draw(&form),
        }
        app.read(&form);
    }
}
