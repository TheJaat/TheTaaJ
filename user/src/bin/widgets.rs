//! widgets - the toolkit's elements in one window (widgets-1), on the
//! stable interface only (`gui::toolkit::VERSION` 3.3): tabs over seven
//! pages - a drop-down with its list in a popup of the display's, a name
//! field and OK; radio buttons and a check box; a text area; a scroll
//! area of twelve buttons; a split pane with a password field on its
//! left; a slider, a spin box, two progress bars (one busy) and a
//! toolbar that sets the volume; a date picker on today and a colour
//! picker - tooltips, and a status bar along the
//! foot that says what was last done. What each does is written to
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
use gui::widgets::{column, inset, split_inside, CheckBox, ColourPicker, ComboBox, Control, DatePicker, Form, FormEvent, ProgressBar, RadioGroup, ScrollArea, Size, Slider, SpinBox, SplitPane, StatusBar, Toolbar, Tabs, TextArea, TextField, Widget};
use taaj::app::{App, AppEvent};
use taaj::{eprintln, Buffer};

taaj::program!(main);

/// Wide enough for the seven pages' tabs (600 pixels; at 480 the sixth
/// of six was cut off).
const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

// The form's widgets, by their place.
const COLOUR_LABEL: usize = 0;
const NAME_LABEL: usize = 1;
const NAME: usize = 2;
const OK: usize = 3;
const SIZE_LABEL: usize = 4;
const NOTES_LABEL: usize = 5;
const ITEMS_LABEL: usize = 6;
const PASSWORD_LABEL: usize = 7;
const PASSWORD: usize = 8;
const RIGHT_LABEL: usize = 9;
const VOLUME_LABEL: usize = 10;
const COPIES_LABEL: usize = 11;
const WORK_LABEL: usize = 12;
const DATE_LABEL: usize = 13;
const PICK_LABEL: usize = 14;

/// Ticks between the busy bar's frames: `FRAME_MS` in the clock's ticks
/// (100 a second), at least one - `next_until` takes ticks, not ms.
const FRAME_TICKS: u64 = gui::widgets::FRAME_MS.div_ceil(1000 / abi::TICKS_PER_SECOND);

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
/// The toolbar's buttons and the volume each sets.
const TOOLS: [&str; 3] = ["Mute", "Half", "Full"];
const TOOL_VOLUME: [i32; 3] = [0, 50, 100];

const PAGES: [&str; 7] = ["Choose", "Adjust", "Notes", "List", "Panes", "Values", "Pick"];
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
    // The panes: a split from the third row to the foot, a password field
    // on its left, a label on its right - laid out again as it moves.
    // Above the status bar, which runs along the window's foot.
    let foot = app.bounds().height as i32 - StatusBar::height() as i32 - 8;
    let room = Rect::new(rows[2].x, rows[2].y, rows[2].width, (foot - rows[2].y) as u32);
    let pane = SplitPane::new(room, true, room.width / 2, 80);
    let mut password = TextField::new(Rect::default(), 32);
    password.set_password(true);
    widgets.push(Widget::Label { rect: Rect::default(), text: String::from("Password") });
    widgets.push(Widget::Field(password));
    widgets.push(Widget::Label { rect: Rect::default(), text: String::from("The other side") });
    lay_out_panes(&mut widgets, &pane);
    // The values: a label over each of a slider, a spin box and the two
    // bars (the work done follows the volume; the other is busy).
    widgets.push(Widget::Label { rect: rows[1], text: String::from("Volume") });
    widgets.push(Widget::Label { rect: rows[3], text: String::from("Copies") });
    widgets.push(Widget::Label { rect: Rect::new(rows[5].x, rows[5].y, rows[5].width, 20), text: String::from("Work") });
    // The pickers side by side, each under its label.
    let (date_width, _) = DatePicker::size();
    let pick_x = rows[1].x + date_width as i32 + 24;
    widgets.push(Widget::Label { rect: Rect::new(rows[1].x, rows[1].y, date_width, 20), text: String::from("Date") });
    widgets.push(Widget::Label { rect: Rect::new(pick_x, rows[1].y, 200, 20), text: String::from("Colour") });
    let mut form = Form::new(widgets);
    let tabs = form.add_before(Control::Tabs(Tabs::new(rows[0], &PAGES)), COLOUR_LABEL);
    let colour = form.add_before(Control::Combo(ComboBox::new(Rect::new(rows[2].x, rows[2].y, 180, rows[2].height), &COLOURS)), NAME_LABEL);
    let sizes = Rect::new(rows[2].x, rows[2].y, 200, (rows[4].y + rows[4].height as i32 - rows[2].y) as u32);
    let size = form.add(Control::Radio(RadioGroup::new(sizes, &SIZES, true)));
    let bold = form.add(Control::Check(CheckBox::new(Rect::new(rows[5].x, rows[5].y, 200, rows[5].height), "Bold", false)));
    // The notes: from the third row to the foot.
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
    let split = form.add_before(Control::Split(pane), RIGHT_LABEL);
    for index in [PASSWORD_LABEL, PASSWORD, RIGHT_LABEL, split] {
        form.set_page(index, tabs, 4);
    }
    let volume = form.add_before(Control::Slider(Slider::new(Rect::new(rows[2].x, rows[2].y, 240, rows[2].height), 0, 100, 5, false)), COPIES_LABEL);
    let copies = form.add_before(Control::Spin(SpinBox::new(Rect::new(rows[4].x, rows[4].y, 120, rows[4].height), 1, 99, 1)), WORK_LABEL);
    // Under its label: the work done (a line of text high, its per cent
    // shown), then the busy bar.
    let done = form.add(Control::Progress(ProgressBar::new(Rect::new(rows[5].x, rows[5].y + 24, 240, 28))));
    let mut busy_bar = ProgressBar::new(Rect::new(rows[5].x, rows[5].y + 60, 240, 12));
    busy_bar.set_busy(true);
    let busy = form.add(Control::Progress(busy_bar));
    // A toolbar under the bars: the volume at a press.
    let tools = form.add(Control::Toolbar(Toolbar::new(Rect::new(rows[5].x, rows[5].y + 84, 240, Toolbar::height()), &TOOLS)));
    for index in [VOLUME_LABEL, COPIES_LABEL, WORK_LABEL, volume, copies, done, busy, tools] {
        form.set_page(index, tabs, 5);
    }
    // Today (the clock's, in UTC), and the accent's amber.
    let (year, month, day) = today();
    let (date_w, date_h) = DatePicker::size();
    let date = form.add_before(Control::Date(DatePicker::new(Rect::new(rows[2].x, rows[2].y, date_w, date_h), year, month, day)), PICK_LABEL);
    let (pick_w, pick_h) = ColourPicker::size();
    let picked = form.add(Control::Colour(ColourPicker::new(Rect::new(pick_x, rows[2].y, pick_w, pick_h), gui::accent::DEFAULT)));
    for index in [DATE_LABEL, PICK_LABEL, date, picked] {
        form.set_page(index, tabs, 6);
    }
    // On every page, never focused.
    let bounds = app.bounds();
    let status = form.add(Control::Status(StatusBar::new(Rect::new(0, (bounds.height - StatusBar::height()) as i32, bounds.width, StatusBar::height()))));
    if let Some(Control::Status(bar)) = form.control_mut(status) {
        bar.set_text("Ready");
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
    let mut still = None;
    let mut framed = false;
    loop {
        // The busy bar stands still under reduce motion and in high
        // contrast; said once each time that changes.
        if still != Some(app.still()) {
            still = Some(app.still());
            if let Some(Control::Progress(bar)) = form.control_mut(busy) {
                bar.set_still(app.still());
            }
            log!("busy bar: {}", if app.still() { "still" } else { "moving" });
        }
        // While the Values page shows a moving bar: a frame every
        // FRAME_MS, the bar alone drawn again.
        let moving = matches!(form.control(tabs), Some(Control::Tabs(t)) if t.selected() == Some(5)) && !app.still();
        let event = if moving {
            match app.next_until(taaj::ticks() + FRAME_TICKS) {
                Some(event) => event,
                None => {
                    let moved = match form.control_mut(busy) {
                        Some(Control::Progress(bar)) => bar.frame(),
                        _ => false,
                    };
                    if moved {
                        app.draw_control(&form, busy);
                        if !framed {
                            framed = true;
                            log!("busy bar: a frame drawn");
                        }
                    }
                    continue;
                }
            }
        } else {
            app.next()
        };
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
            FormEvent::Changed(index) if index == split => {
                if let Some(Control::Split(pane)) = form.control(split) {
                    let pane = pane.clone();
                    log!("split: {}", pane.position());
                    lay_out_panes(&mut form.widgets, &pane);
                }
                app.draw(&form);
            }
            FormEvent::Activated(index, button) if index == tools => {
                let value = TOOL_VOLUME[button.min(TOOL_VOLUME.len() - 1)];
                log!("toolbar: {}", TOOLS[button.min(TOOLS.len() - 1)]);
                if let Some(Control::Slider(slider)) = form.control_mut(volume) {
                    slider.set_value(value);
                }
                set_volume(&mut form, done, status, value);
                say_status(&mut app, &form, status);
                app.draw(&form);
            }
            FormEvent::Changed(index) if index == volume => {
                let value = match form.control(volume) {
                    Some(Control::Slider(slider)) => slider.value(),
                    _ => 0,
                };
                set_volume(&mut form, done, status, value);
                app.draw(&form);
            }
            FormEvent::Changed(index) if index == date => {
                if let Some(Control::Date(picker)) = form.control(date) {
                    let (y, m, d) = picker.date();
                    log!("date: {:04}-{:02}-{:02}", y, m, d);
                }
                app.draw(&form);
            }
            FormEvent::Changed(index) if index == picked => {
                if let Some(Control::Colour(picker)) = form.control(picked) {
                    log!("picked colour: #{:06x}", picker.colour());
                }
                app.draw(&form);
            }
            FormEvent::Changed(index) if index == copies => {
                if let Some(Control::Spin(spin)) = form.control(copies) {
                    log!("copies: {}", spin.value());
                }
                app.draw(&form);
            }
            FormEvent::Submitted(PASSWORD) => {
                // Never the text itself: only how long it is.
                // Read as a Secret, zeroed when dropped.
                let length = form.field(PASSWORD).map_or(0, |field| field.secret().len());
                log!("password: {} characters", length);
                if let Some(field) = form.field_mut(PASSWORD) {
                    field.clear();
                }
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

/// The panes' widgets where the split leaves its sides: the password's
/// label and field on the left, the other label on the right.
fn lay_out_panes(widgets: &mut [Widget], pane: &SplitPane) {
    let (left, right) = (inset(pane.first(), 4), inset(pane.second(), 4));
    if let Widget::Label { rect, .. } = &mut widgets[PASSWORD_LABEL] {
        *rect = Rect::new(left.x, left.y, left.width, 20);
    }
    if let Widget::Field(field) = &mut widgets[PASSWORD] {
        field.rect = Rect::new(left.x, left.y + 28, left.width, 28);
    }
    if let Widget::Label { rect, .. } = &mut widgets[RIGHT_LABEL] {
        *rect = Rect::new(right.x, right.y, right.width, 20);
    }
}

/// The volume logged, the work bar following it and the status bar saying
/// it.
fn set_volume(form: &mut Form, done: usize, status: usize, value: i32) {
    log!("volume: {}", value);
    if let Some(Control::Progress(bar)) = form.control_mut(done) {
        bar.set(value as u32, 100);
    }
    if let Some(Control::Status(bar)) = form.control_mut(status) {
        bar.set_text(&alloc::format!("Volume {value}"));
    }
}

/// The status bar's text told to the screen reader (it is never focused,
/// so the reader hears it only this way).
fn say_status(app: &mut App, form: &Form, status: usize) {
    if let Some(Control::Status(bar)) = form.control(status) {
        app.say(bar.text());
    }
}

/// Today's date in UTC, from the clock (1970-01-01 if it has none):
/// H. Hinnant's `civil_from_days`.
fn today() -> (i32, i32, i32) {
    let days = (taaj::realtime_ns() / 1_000_000_000 / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    ((yoe + era * 400 + i64::from(month <= 2)) as i32, month as i32, day as i32)
}
