//! @NAME@ - made by `taaj-sdk new`: a window with a line of text and a
//! button. Enter or a click counts; Escape or the close box ends it.
//! Built on the SDK's stable interface only (the `taaj_sdk` crate).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use taaj_sdk::app::{App, AppEvent};
use taaj_sdk::toolkit::Button;
use taaj_sdk::widgets::{column, inset, Form, FormEvent, Size, Widget};

// The program's entry: `main`, run by the runtime's start-up code.
taaj_sdk::program!(main);

/// A line in TheTaaJ's log, "[@NAME@] ...": what `taaj-sdk run` shows.
fn log(text: &str) {
    let _ = taaj_sdk::rt::debug_write(format!("[@NAME@] {text}\n").as_bytes());
}

// The widgets, by their place in the form.
const TEXT: usize = 0;
const BUTTON: usize = 1;

fn main() -> i64 {
    let mut app = match App::open(b"@NAME@", 320, 140) {
        Ok(app) => app,
        Err(error) => {
            taaj_sdk::eprintln!("@NAME@: no window: {}", error.describe());
            return 1;
        }
    };
    let rows = column(inset(app.bounds(), 16), &[Size::Fill(1), Size::Fixed(32)], 12);
    let mut widgets = Vec::new();
    widgets.push(Widget::Label { rect: rows[TEXT], text: String::from("Hello from @NAME@!") });
    widgets.push(Widget::Button(Button::new(rows[BUTTON], b"Count")));
    let mut form = Form::new(widgets);
    form.set_focus(BUTTON);
    app.draw(&form);
    log(&format!("window {} open", app.window.id()));
    let mut count = 0u32;
    loop {
        let event = match app.next() {
            AppEvent::Key(key) => {
                let shift = app.shift;
                form.key(key, shift)
            }
            AppEvent::Pointer { x, y, buttons } => form.pointer(x, y, buttons),
            AppEvent::Close | AppEvent::Escape => {
                log("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        };
        match event {
            FormEvent::Clicked(BUTTON) => {
                count += 1;
                let said = format!("Pressed {count} times.");
                log(&said);
                app.say(&said);
                if let Some(Widget::Label { text, .. }) = form.widgets.get_mut(TEXT) {
                    *text = said;
                }
                app.draw(&form);
            }
            FormEvent::Nothing => {}
            _ => app.draw(&form),
        }
    }
}
