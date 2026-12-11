//! What every application with a window does (K121): open it, turn its
//! events into keys and pointer reports, know whether Shift is held,
//! draw a `gui::widgets::Form` on it. Each application says what its
//! window shows and does with them.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};
use image::{Limits, Picture};
use gui::glyphs::Glyphs;
use gui::protocol::{Event, SHIFT};
use gui::text::{Key, Keys};
use gui::toolkit::{Looks, Theme};
use gui::widgets::Form;

use crate::window::{Window, WindowError, MESSAGE};

/// The Escape key's code (the PC's set 1, as every keyboard's is sent).
const ESCAPE: u16 = 1;

/// What happened to an application's window.
pub enum AppEvent {
    Key(Key),
    /// The Escape key - its byte alone means nothing (it starts the
    /// arrows' sequences).
    Escape,
    Pointer { x: i32, y: i32, buttons: u8 },
    Wheel { x: i32, y: i32, clicks: i8 },
    Focus(bool),
    /// The close box: the application decides.
    Close,
    /// Pasted text.
    Paste(Vec<u8>),
    /// The window server asked for a copy (Ctrl+Shift+C).
    Copy,
    /// The window server is gone.
    Gone,
    /// High contrast (K127) or the light theme (K231) turned on or off:
    /// `theme` is already the new one - the application draws
    /// everything again. Also when the display asks for everything
    /// drawn again (`Event::Redraw`: it was started again after a crash,
    /// desktop-19), the theme then unchanged.
    Theme,
    /// The file chooser's answer to `App::choose_open`/`choose_save`
    /// (K279): how it ended, the name picked, and the file - open to read
    /// for an open, to write (empty) for a save. After a save is written,
    /// `App::saved` says so; until then the file chosen is not touched.
    Chosen { status: gui::chooser::Status, name: String, file: Option<crate::files::File> },
}

/// An application's window, its colours and fonts, and its keys.
pub struct App {
    pub window: Window,
    pub theme: Theme,
    /// What `theme` was made from (K231).
    pub looks: Looks,
    pub format: Format,
    pub glyphs: Option<Glyphs>,
    keys: Keys,
    /// Shift held, as last told.
    pub shift: bool,
    /// The screen reader is on (K127): what the application shows as it
    /// changes may be said, through `say`.
    pub reader: bool,
    /// What the screen reader was last given of the form (`read`).
    read_last: Option<String>,
    pending: Vec<AppEvent>,
}

impl App {
    pub fn open(title: &[u8], width: u32, height: u32) -> Result<App, WindowError> {
        let window = Window::open(title, width, height)?;
        let format = window.format();
        Ok(App { window, theme: Theme::new(format), looks: Looks::default(), format, glyphs: None, keys: Keys::new(), shift: false, reader: false, read_last: None, pending: Vec::new() })
    }

    /// Asks the user for a file to open (K279), under `title`: the
    /// answer comes as `AppEvent::Chosen`. Where the chooser starts is
    /// its own choice. False if the request is not one to send.
    pub fn choose_open(&self, title: &str) -> bool {
        self.window.choose(false, title, "")
    }

    /// Asks the user where to save (K279), `name` suggested - a plain
    /// name, never a path. The answer: `AppEvent::Chosen` with a file open
    /// to write; written, then `saved(true)` - or `saved(false)` to give
    /// it up, which leaves the file chosen as it was.
    pub fn choose_save(&self, title: &str, name: &str) -> bool {
        self.window.choose(true, title, name)
    }

    /// A save's file written (`kept`), or given up.
    pub fn saved(&self, kept: bool) {
        self.window.done(kept);
    }

    /// As `open`, on `server` - a channel the program was given for
    /// opening windows, not the registry's "windows": the file chooser
    /// opens its window on its choice's channel (K279), so the display
    /// knows the window is the chooser's.
    pub fn open_on(server: crate::Handle, title: &[u8], width: u32, height: u32) -> Result<App, WindowError> {
        let window = Window::open_on(server, title, width, height, crate::window::OPEN_WAIT)?;
        let format = window.format();
        Ok(App { window, theme: Theme::new(format), looks: Looks::default(), format, glyphs: None, keys: Keys::new(), shift: false, reader: false, read_last: None, pending: Vec::new() })
    }

    /// The whole window, in its own coordinates.
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.window.width(), self.window.height())
    }

    /// Asks for the user's attention (K126; toolkit 1.2): the window's
    /// task bar button is marked until it has the focus - a timer done,
    /// a download finished.
    pub fn attention(&self) {
        self.window.attention();
    }

    /// A notification (K126; toolkit 1.2): `text` shown by the window
    /// server for a while at the screen's top right.
    pub fn notify(&self, text: &str) {
        let _ = crate::window::notify(text);
    }

    /// Draws `form`, then whatever `also` draws over it - a `Grid`, a
    /// large label - and shows the window (toolkit 1.2).
    pub fn draw_with(&mut self, form: &Form, also: impl FnOnce(&mut Surface, &Theme, &mut Option<Glyphs>, &Format)) {
        let bounds = self.bounds();
        let theme = self.theme;
        let format = self.format;
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        form.draw(&mut surface, &theme, &mut self.glyphs, &format);
        also(&mut surface, &theme, &mut self.glyphs, &format);
        self.window.damage(bounds);
    }

    /// The next thing that happens before tick `at`, or None at `at`
    /// (toolkit 1.2): for an application that shows the time (K236's
    /// clock).
    pub fn next_until(&mut self, at: u64) -> Option<AppEvent> {
        if self.pending.is_empty() && !self.window.event_by(at) {
            return None;
        }
        Some(self.next())
    }

    /// The next thing that happened. A key's bytes may make several keys;
    /// they come one by one.
    pub fn next(&mut self) -> AppEvent {
        loop {
            if !self.pending.is_empty() {
                return self.pending.remove(0);
            }
            let mut buffer = [0u8; MESSAGE];
            let event = match self.window.event(&mut buffer) {
                Ok(event) => event,
                Err(_) => return AppEvent::Gone,
            };
            match event {
                Event::Key(bytes) => {
                    let bytes: Vec<u8> = bytes.to_vec();
                    for byte in bytes {
                        if let Some(key) = self.keys.feed(byte) {
                            self.pending.push(AppEvent::Key(key));
                        }
                    }
                }
                Event::KeyCode { code, down, modifiers } => {
                    self.shift = modifiers & SHIFT != 0;
                    if code == ESCAPE && down {
                        return AppEvent::Escape;
                    }
                }
                Event::Pointer { x, y, buttons } => return AppEvent::Pointer { x, y, buttons },
                Event::Wheel { x, y, clicks } => return AppEvent::Wheel { x, y, clicks },
                Event::Focus(focused) => return AppEvent::Focus(focused),
                Event::Close => return AppEvent::Close,
                Event::Copy | Event::Cut => return AppEvent::Copy,
                Event::Paste(length) => {
                    let mut text = alloc::vec![0u8; length.min(gui::protocol::CLIPBOARD_MAX) as usize];
                    let n = self.window.pasted(length, &mut text).len();
                    text.truncate(n);
                    return AppEvent::Paste(text);
                }
                // Told what it already has (a display started again tells
                // each window it took back every setting): nothing to draw.
                Event::Contrast(on) if on == self.looks.contrast => {}
                Event::Light(on) if on == self.looks.light => {}
                Event::Redraw => {
                    let _ = crate::debug_write(b"[app] asked to draw again\n");
                    return AppEvent::Theme;
                }
                Event::Contrast(on) => {
                    self.looks.contrast = on;
                    self.theme = Theme::of(self.format, self.looks);
                    // For the record, in the kernel's log (its standard
                    // output is a terminal a test does not read).
                    let _ = crate::debug_write(if on { b"[app] high contrast on\n" } else { b"[app] high contrast off\n" });
                    return AppEvent::Theme;
                }
                Event::Light(on) => {
                    self.looks.light = on;
                    self.theme = Theme::of(self.format, self.looks);
                    let _ = crate::debug_write(if on { b"[app] light theme on\n" } else { b"[app] light theme off\n" });
                    return AppEvent::Theme;
                }
                Event::Reader(on) => {
                    self.reader = on;
                    self.read_last = None;
                }
                Event::Chosen { status, name } => {
                    let file = self.window.chosen().and_then(|handle| crate::files::File::from_handle(handle).ok());
                    // Picked, but the file not there to use: failed.
                    let status = if status == gui::chooser::Status::Picked && file.is_none() { gui::chooser::Status::Failed } else { status };
                    return AppEvent::Chosen { status, name: String::from(name), file };
                }
                Event::Opened { .. } | Event::Refused(_) | Event::Resize { .. } | Event::Launch(_) | Event::Speak(_) | Event::SpeakAfter(_) | Event::InputMethod(_) => {}
            }
        }
    }

    /// The screen reader (K127): the widget with the focus said, when
    /// that has changed since it was last said - another widget, a
    /// list's row moved, a field's text. Called after each event.
    pub fn read(&mut self, form: &Form) {
        if !self.reader {
            return;
        }
        let spoken = form.spoken();
        if spoken != self.read_last {
            if let Some(text) = &spoken {
                self.window.say(text.as_bytes());
            }
            self.read_last = spoken;
        }
    }

    /// Says `text` if the screen reader is on (K127): what a click did.
    pub fn say(&mut self, text: &str) {
        if self.reader {
            self.window.say(text.as_bytes());
        }
    }

    /// The window filled with the panel's colour, the form drawn on it,
    /// and all of it shown.
    pub fn draw(&mut self, form: &Form) {
        let bounds = self.bounds();
        let theme = self.theme;
        let format = self.format;
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        form.draw(&mut surface, &theme, &mut self.glyphs, &format);
        self.window.damage(bounds);
    }
}

/// A picture drawn with its top-left corner at (x, y): each pixel mixed
/// by its alpha over `under`, the colour already there (K122).
pub fn draw_picture(surface: &mut Surface, format: &Format, x: i32, y: i32, picture: &Picture, under: u32) {
    for py in 0..picture.height {
        for px in 0..picture.width {
            let [r, g, b, a] = picture.pixels[(py * picture.width + px) as usize];
            if a != 0 {
                surface.put(x + px as i32, y + py as i32, format.mix(under, format.pixel(r, g, b), a));
            }
        }
    }
}

/// An icon (K122): a small PNG built into the program, decoded once.
/// None, said, if it is not one - a program draws without it.
pub fn icon(name: &str, bytes: &[u8]) -> Option<Picture> {
    let limits = Limits { side: 64, pixels: 64 * 64 };
    match image::decode(bytes, limits) {
        Ok(picture) => Some(picture),
        Err(error) => {
            crate::eprintln!("icon {name}: {}", error.describe());
            None
        }
    }
}
