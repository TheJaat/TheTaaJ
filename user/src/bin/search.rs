//! search [TEXT] - finds files by name, and the settings, in a window
//! (K233's search launcher, its second part). The panel menu's search
//! finds programs; this finds what the display must never look for
//! itself, because it never waits on the disk while it draws: the files.
//!
//! At its start it lists the disk once, breadth first from / (near
//! files first), at most `REACH` entries and directories down
//! (`gui::launcher::walk`); /dev, /proc and /mnt are listed but not gone
//! into. Typing narrows what was found, ranked as the menu ranks
//! (`gui::launcher::ranked`: a start, a word, inside, letters in order),
//! each file by its own name. The settings come first: "contrast on"
//! finds "high contrast on".
//!
//! Up and Down (Page Up, Page Down) choose; Enter, or a click on the
//! chosen row, does it:
//! - a setting is asked of the window server, as the settings window and
//!   the shell's `display` do (`Request::Setting`), and search stays
//!   open;
//! - a file opens in the program for it (`gui::launcher::opener`): a
//!   directory in fileman, a picture in view, a sound in player, a page
//!   in browse, anything else in edit - started through init
//!   (`taaj::start`), and search closes.
//!
//! Escape or the close box ends it. Ctrl+R lists the disk again.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::launcher::{file_name, opener, ranked, walk, REACH};
use gui::text::Key;
use gui::widgets::{column, inset, Form, FormEvent, List, Size, TextField, Widget};
use taaj::app::{App, AppEvent};
use taaj::files::{Files, Kind};
use taaj::start::{start, Given};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 560;
const HEIGHT: u32 = 380;

const FIELD: usize = 0;
const LIST: usize = 1;
const INFO: usize = 2;

/// At most this many rows shown: more would only be scrolled past.
const SHOWN_MAX: usize = 200;

/// Each setting as a person would ask for it, and what it asks of the
/// window server (the display's message, and its value) - the settings
/// window's rows (settings.rs, another lane's) and the shell's `display`
/// commands, as words.
const SETTINGS: [(&str, u8, u8); 57] = [
    ("pointer speed 0", abi::display::ACCEL, 0),
    ("pointer speed 1", abi::display::ACCEL, 1),
    ("pointer speed 2", abi::display::ACCEL, 2),
    ("pointer speed 3", abi::display::ACCEL, 3),
    ("high contrast off", abi::display::CONTRAST, 0),
    ("high contrast on", abi::display::CONTRAST, 1),
    ("magnifier 1", abi::display::ZOOM, 1),
    ("magnifier 2", abi::display::ZOOM, 2),
    ("magnifier 3", abi::display::ZOOM, 3),
    ("keyboard us", abi::display::LAYOUT, 0),
    ("keyboard dvorak", abi::display::LAYOUT, 1),
    // desktop-5's layouts, missing here until desktop-18 (their places
    // in input::Layout::ALL).
    ("keyboard de", abi::display::LAYOUT, 2),
    ("keyboard fr", abi::display::LAYOUT, 3),
    // layouts-1's (K234), the same way.
    ("keyboard uk", abi::display::LAYOUT, 4),
    ("keyboard es", abi::display::LAYOUT, 5),
    ("keyboard it", abi::display::LAYOUT, 6),
    // layouts-2's (K234), the same way.
    ("keyboard colemak", abi::display::LAYOUT, 7),
    ("keyboard se", abi::display::LAYOUT, 8),
    ("keyboard fi", abi::display::LAYOUT, 9),
    ("keyboard pt", abi::display::LAYOUT, 10),
    ("keyboard ch", abi::display::LAYOUT, 11),
    ("keyboard ru", abi::display::LAYOUT, 12),
    // k234-scripts-1's (K234), the same way.
    ("keyboard gr", abi::display::LAYOUT, 13),
    ("keyboard ua", abi::display::LAYOUT, 14),
    // k234-ime-2's (K234).
    ("keyboard bg", abi::display::LAYOUT, 15),
    ("keyboard rs", abi::display::LAYOUT, 16),
    ("screen reader off", abi::display::READER, 0),
    ("screen reader on", abi::display::READER, 1),
    ("theme dark", abi::display::THEME, 0),
    ("theme light", abi::display::THEME, 1),
    // The accent colour (look-1): the palette's place, which the display
    // turns into the colour (`gui::accent::PALETTE`).
    ("accent amber", abi::display::ACCENT, 0),
    ("accent blue", abi::display::ACCENT, 1),
    ("accent teal", abi::display::ACCENT, 2),
    ("accent green", abi::display::ACCENT, 3),
    ("accent purple", abi::display::ACCENT, 4),
    ("accent pink", abi::display::ACCENT, 5),
    ("accent red", abi::display::ACCENT, 6),
    ("accent graphite", abi::display::ACCENT, 7),
    // Subpixel text (K231, m8-small-1).
    ("text grey", abi::display::SUBPIXEL, 0),
    ("text rgb", abi::display::SUBPIXEL, 1),
    ("text bgr", abi::display::SUBPIXEL, 2),
    ("monitors 1", abi::display::MONITORS, 1),
    ("monitors 2", abi::display::MONITORS, 2),
    ("monitors 3", abi::display::MONITORS, 3),
    // The windows' animations (K231) off, or on again.
    ("reduce motion on", abi::display::REDUCE_MOTION, 1),
    ("reduce motion off", abi::display::REDUCE_MOTION, 0),
    // Sticky keys and slow keys (K127, access-keys-1); slow keys on is
    // X's default delay, 300 ms (30 ticks).
    ("sticky keys on", abi::display::STICKY_KEYS, 1),
    ("sticky keys off", abi::display::STICKY_KEYS, 0),
    ("slow keys on", abi::display::SLOW_KEYS, input::access::SLOW_DEFAULT as u8),
    ("slow keys off", abi::display::SLOW_KEYS, 0),
    // Bounce keys and mouse keys (K127, bounce-mouse-keys-1); bounce keys on is
    // X's default delay, 300 ms.
    ("bounce keys on", abi::display::BOUNCE_KEYS, input::access::BOUNCE_DEFAULT as u8),
    ("bounce keys off", abi::display::BOUNCE_KEYS, 0),
    ("mouse keys on", abi::display::MOUSE_KEYS, 1),
    ("mouse keys off", abi::display::MOUSE_KEYS, 0),
    // Mouse keys' speed (K127, m8-small-1): slower and faster than X's,
    // and X's again.
    ("mouse keys slowest", abi::display::MOUSE_KEYS_SPEED, 0),
    ("mouse keys normal speed", abi::display::MOUSE_KEYS_SPEED, 2),
    ("mouse keys fastest", abi::display::MOUSE_KEYS_SPEED, 4),
];

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[search] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// A row: a setting (its place in SETTINGS) or a file (its place in the
/// list of the disk).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Found {
    Setting(usize),
    /// "wallpaper none": the desktop's picture taken away (K231) - not a
    /// `Request::Setting`, so not in SETTINGS.
    NoWallpaper,
    File(usize),
}

/// The words for taking the wallpaper away (`view`'s `w` gives one).
const NO_WALLPAPER: &str = "wallpaper none";

struct Search {
    app: App,
    form: Form,
    files: Files,
    /// The disk: every path found, and whether it is a directory.
    disk: Vec<(String, bool)>,
    /// Each one's own name, what it is found by.
    names: Vec<String>,
    /// Whether the whole disk was listed (not cut short by REACH).
    whole: bool,
    found: Vec<Found>,
}

impl Search {
    /// The disk listed again.
    fn list_disk(&mut self) {
        let files = &self.files;
        let (disk, whole) = walk("/", REACH, |dir, each| files.list(dir, |name, kind, _| each(name, kind == Kind::Directory)).is_ok());
        self.names = disk.iter().map(|(path, _)| String::from(file_name(path))).collect();
        self.disk = disk;
        self.whole = whole;
        log!("{} files and directories listed{}", self.disk.len(), if whole { "" } else { " - stopped short (REACH)" });
    }

    fn query(&self) -> String {
        self.form.field(FIELD).map(|field| field.text().to_ascii_lowercase()).unwrap_or_default()
    }

    /// What the typed text finds: the settings, then the files.
    fn narrow(&mut self) {
        let query = self.query();
        self.found.clear();
        if !query.is_empty() {
            let mut labels: Vec<&str> = SETTINGS.iter().map(|(label, ..)| *label).collect();
            labels.push(NO_WALLPAPER);
            self.found.extend(ranked(&labels, query.as_bytes()).into_iter().map(|n| if n == SETTINGS.len() { Found::NoWallpaper } else { Found::Setting(n) }));
            self.found.extend(ranked(&self.names, query.as_bytes()).into_iter().map(Found::File));
        }
        let total = self.found.len();
        self.found.truncate(SHOWN_MAX);
        let items: Vec<String> = self.found.iter().map(|found| self.label(*found)).collect();
        if let Some(list) = self.form.list_mut(LIST) {
            list.set_items(items);
            if total > 0 {
                list.select_row(0);
            }
        }
        let info = match (query.is_empty(), total) {
            (true, _) => alloc::format!("Type to find files and settings ({} files{})", self.disk.len(), if self.whole { "" } else { ", the nearest" }),
            (false, 0) => String::from("Nothing found"),
            (false, n) if n > SHOWN_MAX => alloc::format!("{n} found, the first {SHOWN_MAX} shown"),
            (false, n) => alloc::format!("{n} found"),
        };
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(INFO) {
            *text = info;
        }
        if !query.is_empty() {
            let first = self.found.first().map(|found| self.label(*found)).unwrap_or_else(|| String::from("nothing"));
            log!("\"{query}\": {total} found, first {first}");
            let said = if total == 0 { alloc::format!("nothing found for {query}") } else { alloc::format!("{total} found, {first}") };
            self.app.say(&said);
        }
    }

    fn label(&self, found: Found) -> String {
        match found {
            Found::Setting(n) => alloc::format!("setting: {}", SETTINGS[n].0),
            Found::NoWallpaper => alloc::format!("setting: {NO_WALLPAPER}"),
            Found::File(n) => {
                let (path, dir) = &self.disk[n];
                if *dir { alloc::format!("{path}/") } else { path.clone() }
            }
        }
    }

    /// Enter, or the chosen row clicked: true if search is to end.
    fn act(&mut self, row: usize) -> bool {
        let Some(&found) = self.found.get(row) else { return false };
        match found {
            Found::Setting(n) => {
                let (label, kind, value) = SETTINGS[n];
                self.app.window.setting(kind, value);
                log!("setting: {label}");
                self.app.say(label);
                false
            }
            Found::NoWallpaper => {
                let done = self.app.window.wallpaper(None);
                log!("setting: {NO_WALLPAPER}{}", if done.is_ok() { "" } else { " - not sent" });
                self.app.say(NO_WALLPAPER);
                false
            }
            Found::File(n) => {
                let (path, dir) = self.disk[n].clone();
                let program = opener(&path, dir);
                match start(program, &[path.as_str()], Given::default()) {
                    Ok(process) => {
                        let _ = taaj::close(process);
                        log!("opened {path} with {program}");
                        true
                    }
                    Err(why) => {
                        log!("could not open {path} with {program}: {why}");
                        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(INFO) {
                            *text = alloc::format!("{program} did not start: {why}");
                        }
                        false
                    }
                }
            }
        }
    }

    fn show(&mut self) {
        self.app.draw_with(&self.form, |_, _, _, _| {});
    }
}

/// The search window's opacity (K231), of 255: the display's step of 247
/// nearest it.
const SEE_THROUGH: u8 = 247;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("search: there are no files for it");
        return 1;
    };
    let mut app = match App::open(b"search", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("search: no window: {}", error.describe());
            return 1;
        }
    };
    app.glyphs = taaj::fonts::toolkit_glyphs(&files, "search");
    // A little of the desk shows through (K231): the search is a
    // passing look, over whatever is open - but only a little, its list
    // read over any picture behind it.
    app.window.opacity(SEE_THROUGH);
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(28), Size::Fill(1), Size::Fixed(20)], 8);
    let widgets = Vec::from([
        Widget::Field(TextField::new(parts[0], 60)),
        Widget::List(List::new(parts[1])),
        Widget::Label { rect: parts[2], text: String::new() },
    ]);
    let mut form = Form::new(widgets);
    form.set_focus(FIELD);
    let mut search = Search { app, form, files, disk: Vec::new(), names: Vec::new(), whole: true, found: Vec::new() };
    search.list_disk();
    // `search TEXT`: started already typed (from the shell, or a test).
    let typed = arguments.join(" ");
    if let Some(field) = search.form.field_mut(FIELD) {
        field.set_text(&typed);
    }
    log!("window {} open, {}x{}", search.app.window.id(), WIDTH, HEIGHT);
    search.narrow();
    search.show();
    loop {
        match search.app.next() {
            // The list's keys while the field keeps the focus: typing
            // never stops narrowing.
            AppEvent::Key(key @ (Key::Up | Key::Down | Key::PageUp | Key::PageDown)) => {
                if let Some(list) = search.form.list_mut(LIST) {
                    list.key(key);
                }
                search.show();
            }
            AppEvent::Key(Key::Enter) => {
                let row = search.form.list(LIST).and_then(List::selected);
                if row.is_some_and(|row| search.act(row)) {
                    return 0;
                }
                search.show();
            }
            // Ctrl+R: the disk again (files made since search started).
            AppEvent::Key(Key::Control(b'r')) => {
                search.list_disk();
                search.narrow();
                search.show();
            }
            AppEvent::Key(key) => {
                let shift = search.app.shift;
                if let FormEvent::Changed(FIELD) = search.form.key(key, shift) {
                    search.narrow();
                }
                search.show();
            }
            AppEvent::Paste(bytes) => {
                if let (Some(field), Ok(text)) = (search.form.field_mut(FIELD), core::str::from_utf8(&bytes)) {
                    let mut now = field.text();
                    now.push_str(text.lines().next().unwrap_or(""));
                    field.set_text(&now);
                }
                search.narrow();
                search.show();
            }
            AppEvent::Pointer { x, y, buttons } => {
                if let FormEvent::Activated(LIST, row) = search.form.pointer(x, y, buttons) {
                    if search.act(row) {
                        return 0;
                    }
                }
                search.show();
            }
            AppEvent::Wheel { clicks, .. } => {
                if let Some(list) = search.form.list_mut(LIST) {
                    list.wheel(i32::from(clicks));
                }
                search.show();
            }
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => search.show(),
            AppEvent::Copy | AppEvent::Focus(_) | AppEvent::Chosen { .. } | AppEvent::Dropped { .. } => {}
        }
    }
}
