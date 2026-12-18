//! settings - the user's settings in a window (K121), on the toolkit:
//! the pointer's speed, high contrast, the theme (dark or light), the
//! magnifier, the keyboard's layout. Each button asks the window server
//! (`Request::Setting`), as the shell's `display accel`, `contrast`, `zoom` and `layout` do.
//! Tab and Enter work them from the keyboard.
//!
//! "About this system" (K227) shows what `sysinfo` says: the release and
//! the build, the machine, its firmware, the CPU, memory and uptime -
//! read from the kernel (`taaj::machine`) with the system's handle, to
//! look. "Back" returns to the settings.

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

/// 520 since layouts-2: "colemak" beside "us" and "dvorak" in the
/// Keyboard row - in 440 pixels the row's three buttons were 74 pixels
/// each, too narrow for its 7 characters of 12 pixels (84).
const WIDTH: u32 = 520;
/// Eight rows of settings, the About button and the status line, each
/// row as tall as when there were five (32 pixels: theme-1, then
/// settings-layouts-1 and layouts-2 each 40 taller for a row and its gap).
const HEIGHT: u32 = 464;

/// Each row: its name, and its buttons - their words, and the setting
/// each asks for (the display's message, and its value).
///
/// "Theme" (K231, theme-1; asked for by Track F, the desktop's): the light
/// theme, which desktop-4 made and told every window of, chosen here
/// rather than only from the shell. High contrast, when on, still wins.
///
/// "More layouts" (K234, settings-layouts-1): desktop-5's German and
/// French and layouts-1's UK, Spanish and Italian, their places in
/// `input::Layout::ALL` (2 to 6). A row of their own: seven buttons
/// beside a label in 440 pixels would be too narrow for "dvorak". A
/// display without layouts-1 refuses 4 to 6 and keeps its layout.
///
/// layouts-2 (K234): Colemak in the Keyboard row (7), and a row
/// "Others" with Swiss German, Swedish, Finnish, Portuguese and Russian
/// (11, 8, 9, 10, 12 - their places in `Layout::ALL`, ordered here as
/// the buttons read).
const ROWS: [(&str, &[(&str, u8, u8)]); 8] = [
    ("Pointer speed", &[("0", abi::display::ACCEL, 0), ("1", abi::display::ACCEL, 1), ("2", abi::display::ACCEL, 2), ("3", abi::display::ACCEL, 3)]),
    ("High contrast", &[("off", abi::display::CONTRAST, 0), ("on", abi::display::CONTRAST, 1)]),
    ("Theme", &[("dark", abi::display::THEME, 0), ("light", abi::display::THEME, 1)]),
    ("Magnifier", &[("1", abi::display::ZOOM, 1), ("2", abi::display::ZOOM, 2), ("3", abi::display::ZOOM, 3)]),
    ("Keyboard", &[("us", abi::display::LAYOUT, 0), ("dvorak", abi::display::LAYOUT, 1), ("colemak", abi::display::LAYOUT, 7)]),
    (
        "More layouts",
        &[("de", abi::display::LAYOUT, 2), ("fr", abi::display::LAYOUT, 3), ("uk", abi::display::LAYOUT, 4), ("es", abi::display::LAYOUT, 5), ("it", abi::display::LAYOUT, 6)],
    ),
    (
        "Others",
        &[("ch", abi::display::LAYOUT, 11), ("se", abi::display::LAYOUT, 8), ("fi", abi::display::LAYOUT, 9), ("pt", abi::display::LAYOUT, 10), ("ru", abi::display::LAYOUT, 12)],
    ),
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

/// What a widget of the form is.
#[derive(Clone, Copy)]
enum Part {
    /// A label: nothing to do.
    Text,
    /// Button `b` of row `n`.
    Setting(usize, usize),
    /// "About this system", and "Back" from it.
    About,
    Back,
}

/// The settings: a row each, "About this system", and the status line
/// (the last widget).
fn settings(bounds: gfx::Rect) -> (Form, Vec<Part>) {
    let mut sizes = Vec::from([Size::Fill(1); ROWS.len() + 1]);
    sizes.push(Size::Fixed(24));
    let parts = column(inset(bounds, 16), &sizes, 12);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    for (n, (name, buttons)) in ROWS.iter().enumerate() {
        let mut sizes = Vec::from([Size::Fixed(170)]);
        sizes.extend(buttons.iter().map(|_| Size::Fill(1)));
        let places = row(parts[n], &sizes, 8);
        widgets.push(Widget::Label { rect: places[0], text: String::from(*name) });
        what.push(Part::Text);
        for (b, (word, _, _)) in buttons.iter().enumerate() {
            widgets.push(Widget::Button(Button::new(places[b + 1], word.as_bytes())));
            what.push(Part::Setting(n, b));
        }
    }
    let places = row(parts[ROWS.len()], &[Size::Fixed(170), Size::Fill(1)], 8);
    widgets.push(Widget::Label { rect: places[0], text: String::from("This system") });
    what.push(Part::Text);
    widgets.push(Widget::Button(Button::new(places[1], b"About this system")));
    what.push(Part::About);
    widgets.push(Widget::Label { rect: parts[ROWS.len() + 1], text: String::from("Tab, Enter: from the keyboard") });
    what.push(Part::Text);
    (Form::new(widgets), what)
}

/// The About page: what `sysinfo` says, a line each, and "Back".
fn about(bounds: gfx::Rect) -> (Form, Vec<Part>) {
    let lines = about_lines();
    let mut sizes = Vec::from([Size::Fixed(18)]).repeat(lines.len());
    sizes.push(Size::Fill(1));
    sizes.push(Size::Fixed(28));
    let parts = column(inset(bounds, 16), &sizes, 4);
    let mut widgets = Vec::new();
    let mut what = Vec::new();
    for (n, line) in lines.into_iter().enumerate() {
        widgets.push(Widget::Label { rect: parts[n], text: line });
        what.push(Part::Text);
    }
    let back = row(parts[parts.len() - 1], &[Size::Fill(1), Size::Fixed(100)], 8);
    widgets.push(Widget::Button(Button::new(back[1], b"Back")));
    what.push(Part::Back);
    (Form::new(widgets), what)
}

/// The lines of the About page.
fn about_lines() -> Vec<String> {
    let build = taaj::build!();
    let mut lines = Vec::from([
        alloc::format!("TheTaaJ {}, built {}", taaj::machine::RELEASE, build.date),
        alloc::format!("TheTaaJ {}, TheKernel {}", build.commit, build.kernel_commit),
    ]);
    let Some(system) = taaj::services().and_then(|services| services.lookup("system").ok()) else {
        lines.push(String::from("(not given the system's handle: no more to say)"));
        return lines;
    };
    match taaj::machine::Machine::read(system) {
        Ok(machine) => {
            lines.push(alloc::format!("Machine: {}", machine.product()));
            lines.push(alloc::format!("Firmware: {}", machine.firmware()));
            lines.push(alloc::format!("CPU: {}", machine.cpu()));
            lines.push(machine.cores());
            lines.push(alloc::format!("Booted by {} ({})", machine.loader(), machine.get("arch")));
        }
        Err(error) => lines.push(alloc::format!("The kernel did not say: {:?}", error)),
    }
    if let Ok(info) = taaj::system_info(system) {
        const MIB: u64 = 1024 * 1024;
        let page = taaj::page_size();
        lines.push(alloc::format!("Memory: {} MiB, {} MiB free", info.frames_total * page / MIB, info.frames_free * page / MIB));
        lines.push(alloc::format!("Up {}", taaj::machine::duration(info.ticks / info.ticks_per_second.max(1))));
    }
    lines
}

fn main() -> i64 {
    let mut app = match App::open(b"settings", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("settings: no window: {:?}", error);
            return 1;
        }
    };
    let (mut form, mut what) = settings(app.bounds());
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
            // High contrast (K127) or the light theme (K231) - asked
            // for here or anywhere: drawn again in the new colours.
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        };
        match event {
            FormEvent::Clicked(index) => {
                match what[index] {
                    Part::Setting(n, b) => {
                        let (name, buttons) = ROWS[n];
                        let (word, kind, value) = buttons[b];
                        app.window.setting(kind, value);
                        log!("asked: {name} {word}");
                        if let Some(Widget::Label { text, .. }) = form.widgets.last_mut() {
                            *text = alloc::format!("{name}: {word}");
                        }
                        app.say(&alloc::format!("{name}: {word}"));
                    }
                    Part::About => {
                        (form, what) = about(app.bounds());
                        log!("about: {} lines", what.len() - 1);
                        app.say("About this system");
                    }
                    Part::Back => {
                        (form, what) = settings(app.bounds());
                        log!("back to the settings");
                    }
                    Part::Text => {}
                }
                app.draw(&form);
            }
            FormEvent::Nothing => {}
            _ => app.draw(&form),
        }
        app.read(&form);
    }
}
