//! widgets - the toolkit's elements in one window (widgets-1), on the
//! stable interface only (`gui::toolkit::VERSION` 3.3): tabs over four
//! pages - a drop-down with its list in a popup of the display's, a name
//! field and OK; radio buttons and a check box; a text area; a scroll
//! area of twelve buttons - and tooltips. What each does is written to
//! the log ("[widgets] ..."), which the GUI boot tests read.
//!
//! `widgets` opens it. Tab moves between the elements; each answers its
//! keys (the app guide's "UI elements" says which). Escape closes an open
//! list or a tooltip, else the window.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;

use gui::toolkit::Button;
use gui::widgets::{column, inset, split_inside, CheckBox, ComboBox, Control, Form, FormEvent, RadioGroup, ScrollArea, Size, Tabs, TextArea, TextField, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 480;
const HEIGHT: u32 = 360;

// The form's widgets, by their place.
const COLOUR_LABEL: usize = 0;
const NAME_LABEL: usize = 1;
const NAME: usize = 2;
const OK: usize = 3;
const SIZE_LABEL: usize = 4;
const NOTES_LABEL: usize = 5;
const ITEMS_LABEL: usize = 6;

/// A line in the kernel's log, "[widgets] ...".
macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<160>::new();
        let _ = write!(line, "[widgets] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

const COLOURS: [&str; 6] = ["red", "orange", "yellow", "green", "blue", "violet"];
const PAGES: [&str; 4] = ["Choose", "Adjust", "Notes", "List"];
const ITEMS: [&[u8]; 12] = [b"Item 1", b"Item 2", b"Item 3", b"Item 4", b"Item 5", b"Item 6", b"Item 7", b"Item 8", b"Item 9", b"Item 10", b"Item 11", b"Item 12"];
const SIZES: [&str; 3] = ["Small", "Medium", "Large"];

fn main() -> i64 {
    let mut app = match App::open(b"widgets", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("widgets: no window: {}", error.describe());
            return 1;
        }
    };
    // The tab bar, then each page's rows under it.
    let rows = column(inset(app.bounds(), 16), &[Size::Fixed(Tabs::height()), Size::Fixed(20), Size::Fixed(28), Size::Fixed(20), Size::Fixed(28), Size::Fixed(32), Size::Fill(1)], 8);
    let mut widgets = Vec::new();
    widgets.push(Widget::Label { rect: rows[1], text: String::from("Colour") });
    widgets.push(Widget::Label { rect: rows[3], text: String::from("Name") });
    widgets.push(Widget::Field(TextField::new(rows[4], 24)));
    widgets.push(Widget::Button(Button::new(Rect::new(rows[5].x, rows[5].y, 80, rows[5].height), b"OK")));
    widgets.push(Widget::Label { rect: rows[1], text: String::from("Size") });
    widgets.push(Widget::Label { rect: rows[1], text: String::from("Notes") });
    widgets.push(Widget::Label { rect: rows[1], text: String::from("Items") });
    let mut form = Form::new(widgets);
    let tabs = form.add_before(Control::Tabs(Tabs::new(rows[0], &PAGES)), COLOUR_LABEL);
    let colour = form.add_before(Control::Combo(ComboBox::new(Rect::new(rows[2].x, rows[2].y, 180, rows[2].height), &COLOURS)), NAME_LABEL);
    let sizes = Rect::new(rows[2].x, rows[2].y, 200, (rows[4].y + rows[4].height as i32 - rows[2].y) as u32);
    let size = form.add(Control::Radio(RadioGroup::new(sizes, &SIZES, true)));
    let bold = form.add(Control::Check(CheckBox::new(Rect::new(rows[5].x, rows[5].y, 200, rows[5].height), "Bold", false)));
    // The notes: from the third row to the foot.
    let foot = app.bounds().height as i32 - 16;
    let notes = form.add(Control::Text(TextArea::new(Rect::new(rows[2].x, rows[2].y, rows[2].width, (foot - rows[2].y) as u32))));
    // Twelve buttons, 40 apart, in a scroll area as tall as the notes.
    let inner: Vec<Widget> = (0..ITEMS.len()).map(|i| Widget::Button(Button::new(Rect::new(4, 4 + 40 * i as i32, 120, 32), ITEMS[i]))).collect();
    let list = form.add(Control::Scroll(ScrollArea::new(Rect::new(rows[2].x, rows[2].y, 220, (foot - rows[2].y) as u32), Form::new(inner), 40 * ITEMS.len() as u32 + 8)));
    // The pages: what shows under each title.
    for index in [COLOUR_LABEL, NAME_LABEL, NAME, OK, colour] {
        form.set_page(index, tabs, 0);
    }
    for index in [SIZE_LABEL, size, bold] {
        form.set_page(index, tabs, 1);
    }
    for index in [NOTES_LABEL, notes] {
        form.set_page(index, tabs, 2);
    }
    for index in [ITEMS_LABEL, list] {
        form.set_page(index, tabs, 3);
    }
    form.set_tooltip(size, "How big it is drawn");
    form.set_tooltip(NAME, "Your name, any length");
    form.set_tooltip(OK, "Says what was chosen");
    form.set_focus(colour);
    app.draw(&form);
    log!("window {} open, {}x{}", app.window.id(), WIDTH, HEIGHT);
    // What the screen reader says of the focus, logged when it changes:
    // the boot test reads the spoken names, roles and states.
    let mut said = form.spoken();
    if let Some(text) = &said {
        log!("says: {}", text);
    }
    loop {
        let event = app.next();
        let outcome = match event {
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            ref event => app.handle(&mut form, event),
        };
        match outcome {
            FormEvent::Selected(index, item) if index == colour => {
                log!("colour: {}", COLOURS[item]);
                app.draw(&form);
            }
            FormEvent::Selected(index, page) if index == tabs => {
                log!("page: {}", PAGES[page]);
                app.draw(&form);
            }
            FormEvent::Selected(index, item) if index == size => {
                log!("size: {}", SIZES[item]);
                app.draw(&form);
            }
            FormEvent::Changed(index) if index == bold => {
                let on = matches!(form.control(bold), Some(Control::Check(check)) if check.is_checked());
                log!("bold: {}", if on { "on" } else { "off" });
                app.draw(&form);
            }
            FormEvent::Changed(index) if index == notes => {
                if let Some(Control::Text(text)) = form.control(notes) {
                    log!("notes: {}", text.text().replace('\n', "|"));
                }
                app.draw(&form);
            }
            FormEvent::Clicked(index) if split_inside(index).is_some_and(|(area, _)| area == list) => {
                let item = split_inside(index).map_or(0, |(_, item)| item);
                log!("item: {}", item + 1);
                app.draw(&form);
            }
            FormEvent::Clicked(OK) | FormEvent::Submitted(NAME) => {
                let chosen = match form.control(colour) {
                    Some(Control::Combo(combo)) => combo.selected().map_or("none", |i| COLOURS[i]),
                    _ => "none",
                };
                let name = form.field(NAME).map(|field| field.text()).unwrap_or_default();
                log!("ok: {} for {}", chosen, if name.is_empty() { "nobody" } else { name.as_str() });
                app.draw(&form);
            }
            FormEvent::Nothing => {}
            _ => app.draw(&form),
        }
        app.read(&form);
        let spoken = form.spoken();
        if spoken != said {
            if let Some(text) = &spoken {
                log!("says: {}", text);
            }
            said = spoken;
        }
    }
}
