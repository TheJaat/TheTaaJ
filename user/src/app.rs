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

use crate::app_wait::{self, Woke};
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
    /// A file dropped on the window (K233's drops, desktop-k232-1), once
    /// `App::take_drops` turned them on: the same one-file grant as
    /// `Chosen` (K279, small-power-1) - that file alone, a channel the
    /// program it was dragged from opened, able to write only if
    /// `writable` (the file service decides); its plain name, never a
    /// path. Only files of the kinds `take_drops` named: another is let
    /// go unseen.
    Dropped { name: String, writable: bool, file: crate::files::File },
}

/// The one file a choice or a drop grants (K279's `Chosen`, K233's
/// `Dropped`; small-power-1): the handle the event brought, as a file -
/// None if none came, or it is not a file (the handle is then closed).
fn granted(handle: Option<crate::Handle>) -> Option<crate::files::File> {
    handle.and_then(|handle| crate::files::File::from_handle(handle).ok())
}

/// What `App::next_or` found (app-wait-1).
pub enum Next {
    /// The window's next event.
    Event(AppEvent),
    /// The extra handle at this index of the list given is ready.
    Ready(usize),
    /// Tick `until` reached, nothing having come.
    Timeout,
    /// The wait itself failed - an extra handle that is not this
    /// program's, or not one to wait on. The window's events are still
    /// there: `next` waits on it alone.
    Failed(crate::Error),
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
    /// The accent colour, 0xRRGGBB, as last told (look-1,
    /// `Event::Accent`): `theme` is made with it.
    accent: u32,
    /// How text is drawn, as last told (K231, m8-small-1): put on the
    /// glyphs before each draw, as they may be made (by the widgets, or
    /// the program's own with the disk's fonts) after the display said.
    subpixel: gui::subpixel::Subpixel,
    /// Drops taken (K233, small-power-1: `take_drops`), and of which
    /// kinds (empty: any file); None, not taken.
    drops: Option<String>,
}

impl App {
    pub fn open(title: &[u8], width: u32, height: u32) -> Result<App, WindowError> {
        let window = Window::open(title, width, height)?;
        let format = window.format();
        Ok(App { window, theme: Theme::new(format), looks: Looks::default(), format, glyphs: None, keys: Keys::new(), shift: false, reader: false, read_last: None, pending: Vec::new(), subpixel: gui::subpixel::Subpixel::Grey, drops: None, accent: gui::accent::DEFAULT }.settled())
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

    /// As `choose_open`, showing only files of `kinds` (K279's extension
    /// rules, small-power-1: `png,jpg`, extensions without their dot).
    pub fn choose_open_of(&self, title: &str, kinds: &str) -> bool {
        self.window.choose_kinds(false, title, "", kinds)
    }

    /// As `choose_save`, for a file of `kinds`: the name the user gives
    /// gets the first kind's extension when it has none of them.
    pub fn choose_save_of(&self, title: &str, name: &str, kinds: &str) -> bool {
        self.window.choose_kinds(true, title, name, kinds)
    }

    /// Files may be dropped on the window (K233, small-power-1), each
    /// coming as `AppEvent::Dropped` - only of `kinds` (K279's extension
    /// rules, `gui::chooser::kinds_valid`; "" any file); None: no longer.
    /// False for kinds that are not valid (nothing changed).
    pub fn take_drops(&mut self, kinds: Option<&str>) -> bool {
        if kinds.is_some_and(|kinds| !gui::chooser::kinds_valid(kinds)) {
            return false;
        }
        self.drops = kinds.map(String::from);
        self.window.drops(kinds.is_some());
        true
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
        Ok(App { window, theme: Theme::new(format), looks: Looks::default(), format, glyphs: None, keys: Keys::new(), shift: false, reader: false, read_last: None, pending: Vec::new(), subpixel: gui::subpixel::Subpixel::Grey, drops: None, accent: gui::accent::DEFAULT }.settled())
    }

    /// The theme for what the program was told: its looks and the
    /// accent (high contrast wins over the accent).
    fn themed(&self) -> Theme {
        Theme::chosen_accented(self.format, self.looks.contrast, self.looks.light, self.accent)
    }

    /// The settings the display tells a window right after its opening
    /// (high contrast, the light theme, subpixel text) taken before the
    /// program draws (gui-fast-1): its first frame is already in them,
    /// not a frame in the dark theme first and then another. Only what
    /// is already there, or comes until about 0.3 ms have passed, is
    /// read (a busy CPU can make it longer), and every
    /// event it makes is kept for `next`, in order, the `Theme` ones too.
    fn settled(mut self) -> App {
        // The display sends them one by one after `Opened`, from another
        // CPU perhaps: looked for during a short moment (0.3 ms, a small
        // part of a frame), not only once, so that one still on its way
        // is not missed.
        let until = crate::monotonic_ns() + 300_000;
        // `next_or` hands out `pending` first, so the events go to a list
        // of their own, and `pending` (empty once it times out) after.
        let mut taken = Vec::new();
        // At most so many looks, should the clock never move.
        let mut looks = 0;
        while taken.len() < 16 && looks < 1000 {
            looks += 1;
            match self.next_or(&[], Some(crate::ticks())) {
                Next::Event(event) => taken.push(event),
                Next::Timeout if crate::monotonic_ns() < until => crate::yield_now(),
                Next::Ready(_) | Next::Timeout | Next::Failed(_) => break,
            }
        }
        taken.append(&mut self.pending);
        self.pending = taken;
        self
    }

    /// The glyphs as subpixel text was last told (K231, m8-small-1):
    /// made now if it is not grey and there are none yet, so the first
    /// draw is already the right way.
    fn subpixel_glyphs(&mut self) {
        if self.subpixel != gui::subpixel::Subpixel::Grey && self.glyphs.is_none() {
            self.glyphs = Glyphs::new(gui::toolkit::TEXT_SCALE as usize);
        }
        if let Some(glyphs) = self.glyphs.as_mut() {
            glyphs.set_render(self.subpixel.render(glyphs.render()));
        }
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
        self.subpixel_glyphs();
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        form.draw(&mut surface, &theme, &mut self.glyphs, &format);
        also(&mut surface, &theme, &mut self.glyphs, &format);
        self.window.damage(bounds);
    }

    /// The next thing that happens before tick `at`, or None at `at`
    /// (toolkit 1.2): for an application that shows the time (K236's
    /// clock).
    ///
    /// `next_or` with no extra handles (app-wait-2). Before, this waited
    /// for the channel to be ready and then called `next`, which waits
    /// until a message makes an event: a message that makes none (the
    /// screen reader turned on, a resize), arriving before `at`, held
    /// the program past `at` until the next key or click - a clock not
    /// ticking, a film not playing on. `next_or` takes such a message
    /// and goes on waiting, to the same `at`.
    ///
    /// None, too, if the wait itself fails (as before: the window's own
    /// channel, not to be); the window gone is `Some(AppEvent::Gone)`.
    pub fn next_until(&mut self, at: u64) -> Option<AppEvent> {
        match self.next_or(&[], Some(at)) {
            Next::Event(event) => Some(event),
            // No extra handles, so none is ever ready.
            Next::Ready(_) | Next::Timeout | Next::Failed(_) => None,
        }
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
            if let Some(event) = self.turn(event) {
                return event;
            }
        }
    }

    /// The next thing that happens, or one of `extra` ready, or tick
    /// `until` reached (app-wait-1): for a program that waits on the
    /// window and on something else together - an answer it asked a
    /// service for (the settings' kept volume), a timer's channel.
    /// `until` None waits as long as it takes.
    ///
    /// A window message that makes no event (the screen reader turned
    /// on, half of a key's escape sequence, a resize) is taken here and
    /// the wait goes on, to the same deadline: it neither returns with
    /// nothing nor holds the program past `until` or past an extra
    /// handle becoming ready. Events already read come first, before any
    /// wait. An extra handle ready is only said: the program takes what
    /// is on it (until then it stays ready, and is said again). Extra
    /// handles are looked at before the window's, so a busy window does
    /// not starve them.
    ///
    /// `extra` holds at most `abi::WAIT_HANDLES_MAX - 1` handles: the
    /// window's channel takes one of the kernel's places.
    pub fn next_or(&mut self, extra: &[crate::Handle], until: Option<u64>) -> Next {
        assert!(extra.len() <= app_wait::extra_max(abi::WAIT_HANDLES_MAX as usize), "App::next_or: more handles than one wait takes");
        // Made once per call, not per message: a wait that goes on reuses it.
        let handles = app_wait::handles(extra, self.window.handle());
        loop {
            if !self.pending.is_empty() {
                return Next::Event(self.pending.remove(0));
            }
            let ready = match until {
                Some(at) => crate::object_wait_until(&handles, at),
                None => crate::object_wait(&handles).map(Some),
            };
            let ready = match ready {
                Ok(ready) => ready,
                Err(error) => return Next::Failed(error),
            };
            match app_wait::woke(ready, extra.len()) {
                Woke::Timeout => return Next::Timeout,
                Woke::Extra(index) => return Next::Ready(index),
                Woke::Window => {
                    // One message only: the channel was ready, so this
                    // does not wait; another is waited for above.
                    let mut buffer = [0u8; MESSAGE];
                    match self.window.event_once(&mut buffer) {
                        Ok(Some(event)) => {
                            if let Some(event) = self.turn(event) {
                                return Next::Event(event);
                            }
                        }
                        // A message this library cannot read: skipped.
                        Ok(None) => {}
                        Err(_) => return Next::Event(AppEvent::Gone),
                    }
                }
            }
        }
    }

    /// What one window event is to the application: Some event, or None
    /// when it makes none - Shift's state, the screen reader, a theme
    /// already had, a key's byte that ends no key yet (the keys it ends
    /// go to `pending`).
    fn turn(&mut self, event: Event<'_>) -> Option<AppEvent> {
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
                    return Some(AppEvent::Escape);
                }
            }
            Event::Pointer { x, y, buttons } => return Some(AppEvent::Pointer { x, y, buttons }),
            Event::Wheel { x, y, clicks } => return Some(AppEvent::Wheel { x, y, clicks }),
            Event::Focus(focused) => return Some(AppEvent::Focus(focused)),
            Event::Close => return Some(AppEvent::Close),
            Event::Copy | Event::Cut => return Some(AppEvent::Copy),
            Event::Paste(length) => {
                let mut text = alloc::vec![0u8; length.min(gui::protocol::CLIPBOARD_MAX) as usize];
                let n = self.window.pasted(length, &mut text).len();
                text.truncate(n);
                return Some(AppEvent::Paste(text));
            }
            // Told what it already has (a display started again tells
            // each window it took back every setting): nothing to draw.
            Event::Contrast(on) if on == self.looks.contrast => {}
            Event::Light(on) if on == self.looks.light => {}
            Event::Accent(rgb) if rgb == self.accent => {}
            Event::Redraw => {
                let _ = crate::debug_write(b"[app] asked to draw again\n");
                return Some(AppEvent::Theme);
            }
            Event::Contrast(on) => {
                self.looks.contrast = on;
                self.theme = self.themed();
                // For the record, in the kernel's log (its standard
                // output is a terminal a test does not read).
                let _ = crate::debug_write(if on { b"[app] high contrast on\n" } else { b"[app] high contrast off\n" });
                return Some(AppEvent::Theme);
            }
            Event::Light(on) => {
                self.looks.light = on;
                self.theme = self.themed();
                let _ = crate::debug_write(if on { b"[app] light theme on\n" } else { b"[app] light theme off\n" });
                return Some(AppEvent::Theme);
            }
            Event::Accent(rgb) => {
                self.accent = rgb;
                self.theme = self.themed();
                let _ = crate::debug_write(alloc::format!("[app] accent {}\n", core::str::from_utf8(&gui::accent::value(rgb)).unwrap_or("?")).as_bytes());
                return Some(AppEvent::Theme);
            }
            Event::Reader(on) => {
                self.reader = on;
                self.read_last = None;
            }
            // Subpixel text (K231, m8-small-1): the glyphs drawn again
            // the new way - nothing to draw if already so.
            Event::Subpixel(way) if way == self.subpixel => {}
            Event::Subpixel(way) => {
                self.subpixel = way;
                let _ = crate::debug_write(alloc::format!("[app] subpixel text {}\n", way.value()).as_bytes());
                return Some(AppEvent::Theme);
            }
            Event::Chosen { status, name } => {
                let file = granted(self.window.chosen());
                // Picked, but the file not there to use: failed.
                let status = if status == gui::chooser::Status::Picked && file.is_none() { gui::chooser::Status::Failed } else { status };
                return Some(AppEvent::Chosen { status, name: String::from(name), file });
            }
            // A drop (K233): the file granted as a choice's is - only
            // while drops are taken, and only of their kinds.
            Event::Dropped { writable, name } => {
                let handle = self.window.dropped();
                match self.drops.as_deref() {
                    Some(kinds) if gui::chooser::of_kind(name, kinds) => {
                        if let Some(file) = granted(handle) {
                            return Some(AppEvent::Dropped { name: String::from(name), writable, file });
                        }
                    }
                    _ => {
                        if let Some(handle) = handle {
                            let _ = crate::close(handle);
                        }
                        let _ = crate::debug_write(alloc::format!("[app] a dropped file not taken: {name}\n").as_bytes());
                    }
                }
            }
            // A frame's answer (window-frames-1): the window's pacer has it
            // already; the toolkit's applications draw on events, not frames.
            Event::Opened { .. } | Event::Refused(_) | Event::Resize { .. } | Event::Launch(_) | Event::Speak(_) | Event::SpeakAfter(_) | Event::InputMethod(_) | Event::Shown { .. } | Event::Buffered(_) | Event::Scale(_) | Event::Fullscreen(_) | Event::PopupDone(_) | Event::Placed { .. } => {}
        }
        None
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
        self.subpixel_glyphs();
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
