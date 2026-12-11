//! greet - the example application of docs/app-guide.md (K275): a field
//! for a name, a button, and a greeting under them. Built from the
//! guide, step by step, on the toolkit's stable interface only
//! (`gui::toolkit::VERSION` 1): `taaj::app`, `gui::widgets`,
//! `gui::toolkit::Button`, `gui::text::Key`.
//!
//! Type a name, then Enter (or Tab to the button and Enter, or click it):
//! the greeting changes, is said by the screen reader if it is on, and
//! is written to the log. Escape or the close box ends it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::toolkit::Button;
use gui::widgets::{column, inset, Form, FormEvent, Size, TextField, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

// Step 1: the program's entry - `main`, run by taaj's start-up code.
taaj::program!(main);

// Step 2: the window's size, in pixels of what the program draws.
const WIDTH: u32 = 360;
const HEIGHT: u32 = 180;

/// The longest name the field takes, in characters.
const NAME_MAX: usize = 24;

// Step 3: the widgets, by their place in the form.
const NAME: usize = 0;
const GREET: usize = 1;
const GREETING: usize = 2;

/// A line in the kernel's log, "[greet] ...": what the boot test reads.
macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<128>::new();
        let _ = write!(line, "[greet] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// What the program says to `name`: the work of the application, kept
/// apart from its window so that it could be tested on the host.
fn greeting(name: &str) -> String {
    match name.trim() {
        "" => String::from("Hello, whoever you are!"),
        name => alloc::format!("Hello, {name}!"),
    }
}

fn main() -> i64 {
    // Step 4: the window, opened on the window server.
    let mut app = match App::open(b"greet", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("greet: no window: {}", error.describe());
            return 1;
        }
    };
    // Step 5: the layout - three rows, a margin round them.
    let rows = column(inset(app.bounds(), 16), &[Size::Fixed(28), Size::Fixed(32), Size::Fill(1)], 12);
    let mut widgets = Vec::new();
    widgets.push(Widget::Field(TextField::new(rows[NAME], NAME_MAX)));
    widgets.push(Widget::Button(Button::new(rows[GREET], b"Greet")));
    widgets.push(Widget::Label { rect: rows[GREETING], text: String::from("Type a name, then Enter.") });
    let mut form = Form::new(widgets);
    form.set_focus(NAME);
    app.draw(&form);
    log!("window {} open, {}x{}", app.window.id(), WIDTH, HEIGHT);
    // Step 6: the events, one at a time, each turned into what the form
    // says happened - and that into what the application does.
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
            // The colours changed (high contrast): all drawn again.
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        };
        match event {
            // Enter in the field, or the button: greet.
            FormEvent::Submitted(NAME) | FormEvent::Clicked(GREET) => {
                let name = form.field(NAME).map(|field| field.text()).unwrap_or_default();
                let said = greeting(&name);
                log!("{said}");
                app.say(&said);
                if let Some(Widget::Label { text, .. }) = form.widgets.get_mut(GREETING) {
                    *text = said;
                }
                app.draw(&form);
            }
            FormEvent::Nothing => {}
            _ => app.draw(&form),
        }
    }
}
