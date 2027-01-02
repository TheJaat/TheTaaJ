//! What every application with a window does (K121): open it, turn its
//! events into keys and pointer reports, know whether Shift is held,
//! draw a `gui::widgets::Form` on it. Each application says what its
//! window shows and does with them.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};
use image::{Limits, Picture};
use gui::glyphs::Glyphs;
use gui::protocol::{Event, PopupAsk, CONTROL, SHIFT};
use gui::text::{Key, Keys};
use gui::toolkit::{Looks, Theme};
use gui::tooltip::Tooltips;
use gui::widgets::{Form, FormEvent, OpenList};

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
    /// Ctrl held, as last told (toolkit 3.3): for `Form::key_with` -
    /// Ctrl+Tab and Ctrl+Page Up/Down turn a form's tabs.
    pub control: bool,
    /// The screen reader is on (K127): what the application shows as it
    /// changes may be said, through `say`.
    pub reader: bool,
    /// What the screen reader was last given of the form (`read`).
    read_last: Option<String>,
    pending: Vec<AppEvent>,
    /// The accent colour, 0xRRGGBB, as last told (look-1,
    /// `Event::Accent`): `theme` is made with it.
    accent: u32,
    /// Reduce motion, as last told (widgets-1, `Event::ReduceMotion`).
    reduce_motion: bool,
    /// How text is drawn, as last told (K231, m8-small-1): put on the
    /// glyphs before each draw, as they may be made (by the widgets, or
    /// the program's own with the disk's fonts) after the display said.
    subpixel: gui::subpixel::Subpixel,
    /// Drops taken (K233, small-power-1: `take_drops`), and of which
    /// kinds (empty: any file); None, not taken.
    drops: Option<String>,
    /// A form's drop-down list and tooltips, in popups of the display's
    /// (widgets-1).
    popups: Popups,
    /// The program draws at the monitor's scale (`scales`, pdf-1).
    scaling: bool,
}

/// What `App` keeps of a form's popups (widgets-1): the open drop-down's
/// list and the tooltip, each a popup window of the display's (K233).
#[derive(Default)]
struct Popups {
    /// The list's popup and the list it shows (its place and size: a
    /// popup cannot be moved or resized, so another is another popup).
    list: Option<(Window, OpenList)>,
    /// The list the display refused a popup for (the window without the
    /// focus, too wide): drawn over the window instead, and not asked
    /// again while it stays so.
    refused: Option<OpenList>,
    /// The form had an open list at the last draw: Escape closes it.
    list_open: bool,
    /// Escape or the display ended the list: the form is told at the
    /// next draw (`Form::end_list`).
    end_list: bool,
    /// The tooltip's popup.
    tip: Option<Window>,
    /// When tooltips show (gui::tooltip).
    tips: Tooltips,
    /// The display was asked for the pointer's every move (the form has
    /// tooltips).
    motion: bool,
    /// Tab came since the last draw: a focus moved is the keys' (its
    /// tooltip shows), not a press's or the program's.
    tabbed: bool,
    /// The left button at the last pointer report: a press is its going
    /// down.
    buttons: u8,
    /// `App::show_tip`, set by the first form drawn (widgets-1): reached
    /// from `next` only through this, so a program that draws no form
    /// links neither the tooltip's drawing nor the text it pulls in -
    /// about 420 KB that filled the boot tests' disks.
    show_tip: Option<fn(&mut App)>,
}

impl Popups {
    /// Whether `next` must wait on more than the window.
    fn busy(&self) -> bool {
        self.list.is_some() || self.tip.is_some() || self.tips.due().is_some()
    }
}

/// Milliseconds of the monotonic clock: the tooltips' time.
fn now_ms() -> u64 {
    crate::monotonic_ns() / 1_000_000
}

impl App {
    pub fn open(title: &[u8], width: u32, height: u32) -> Result<App, WindowError> {
        let window = Window::open(title, width, height)?;
        let format = window.format();
        Ok(App { window, theme: Theme::new(format), looks: Looks::default(), format, glyphs: None, keys: Keys::new(), shift: false, control: false, reader: false, read_last: None, pending: Vec::new(), subpixel: gui::subpixel::Subpixel::Grey, drops: None, accent: gui::accent::DEFAULT, reduce_motion: false, popups: Popups::default(), scaling: false }.settled())
    }

    /// The application draws at the monitor's scale (pdf-1; toolkit 1.x,
    /// opt-in): from now on a new scale is said back to the display at
    /// once (`Window::scaled`), the window's pixels are made again at the
    /// size the display then gives (`Window::resize`), and each comes as
    /// `AppEvent::Theme` - everything drawn again. `bounds` and the
    /// surface are then in the monitor's pixels, `window.scale()` times
    /// the window's own: the application draws its content that much
    /// bigger (pdfview renders its page at it, so text is sharp).
    /// Programs that never call it are drawn at scale 1, as before.
    pub fn scales(&mut self) {
        self.scaling = true;
        self.window.scales();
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
        Ok(App { window, theme: Theme::new(format), looks: Looks::default(), format, glyphs: None, keys: Keys::new(), shift: false, control: false, reader: false, read_last: None, pending: Vec::new(), subpixel: gui::subpixel::Subpixel::Grey, drops: None, accent: gui::accent::DEFAULT, reduce_motion: false, popups: Popups::default(), scaling: false }.settled())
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
        let inline = self.before_form(form);
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        form.draw(&mut surface, &theme, &mut self.glyphs, &format);
        also(&mut surface, &theme, &mut self.glyphs, &format);
        if inline {
            form.draw_popup(&mut surface, &theme, &mut self.glyphs, &format, None);
        }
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
            // A drop-down's list or a tooltip open, or a tooltip waiting
            // for its moment (widgets-1): their channels and the
            // tooltip's time are waited on with the window's.
            if self.popups.busy() {
                match self.next_or(&[], None) {
                    Next::Event(event) => return event,
                    Next::Failed(_) => return AppEvent::Gone,
                    Next::Ready(_) | Next::Timeout => continue,
                }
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
        // Made once per call, not per message: a wait that goes on reuses
        // it. The popups' channels (widgets-1) go after the window's, so
        // the extra handles' indices are as the program gave them - and
        // only if there is room: with the kernel's every place taken by
        // the program's handles, a popup's keys wait for the window's
        // next message.
        let mut handles = app_wait::handles(extra, self.window.handle());
        let base = handles.len();
        let room = abi::WAIT_HANDLES_MAX as usize - base;
        loop {
            if !self.pending.is_empty() {
                return Next::Event(self.pending.remove(0));
            }
            handles.truncate(base);
            let mut list_at = None;
            let mut tip_at = None;
            if let Some((popup, _)) = &self.popups.list {
                if handles.len() - base < room {
                    list_at = Some(handles.len());
                    handles.push(popup.handle());
                }
            }
            if let Some(popup) = &self.popups.tip {
                if handles.len() - base < room {
                    tip_at = Some(handles.len());
                    handles.push(popup.handle());
                }
            }
            // A tooltip waiting: the wait ends when it is due (in ticks,
            // rounded up), or at `until`, whichever is first.
            let tip_due = self.popups.tips.due();
            let tip_tick = tip_due.map(|due| crate::ticks() + due.saturating_sub(now_ms()).div_ceil(1000 / abi::TICKS_PER_SECOND));
            let deadline = match (until, tip_tick) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let ready = match deadline {
                Some(at) => crate::object_wait_until(&handles, at),
                None => crate::object_wait(&handles).map(Some),
            };
            let ready = match ready {
                Ok(ready) => ready,
                Err(error) => return Next::Failed(error),
            };
            match ready {
                None => {
                    if tip_due.is_some_and(|due| now_ms() >= due) {
                        match self.popups.show_tip {
                            Some(show) => show(self),
                            None => self.popups.tips.dismiss(),
                        }
                        continue;
                    }
                    if until.is_some_and(|at| crate::ticks() >= at) {
                        return Next::Timeout;
                    }
                }
                Some(index) if Some(index) == list_at => {
                    if let Some(event) = self.list_message() {
                        return Next::Event(event);
                    }
                }
                Some(index) if Some(index) == tip_at => self.tip_message(),
                Some(index) => match app_wait::woke(Some(index), extra.len()) {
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
                },
            }
        }
    }

    /// One message of the drop-down list's popup (widgets-1): its keys
    /// are the window's (the display sends a window's keys to its open
    /// menu); its pointer is given as if on the list over the window,
    /// where the form looks for it (`ComboBox::list_rect`); its end - a
    /// press outside, the window moved or without the focus - ends the
    /// list (`AppEvent::Theme`: draw again).
    fn list_message(&mut self) -> Option<AppEvent> {
        let mut buffer = [0u8; MESSAGE];
        let (result, at) = match &self.popups.list {
            Some((popup, open)) => (popup.event_once(&mut buffer), open.rect),
            None => return None,
        };
        match result {
            Ok(Some(event @ (Event::Key(_) | Event::KeyCode { .. }))) => self.turn(event),
            Ok(Some(Event::Pointer { x, y, buttons })) => Some(AppEvent::Pointer { x: at.x + x, y: at.y + y, buttons }),
            Ok(Some(Event::Wheel { x, y, clicks })) => Some(AppEvent::Wheel { x: at.x + x, y: at.y + y, clicks }),
            Ok(Some(Event::PopupDone(_))) | Err(_) => self.end_list(b"[app] list ended by the display\n"),
            Ok(_) => None,
        }
    }

    /// The open list ended by the App itself: its popup closed, the form
    /// told at the next draw, the program told to draw.
    fn end_list(&mut self, why: &[u8]) -> Option<AppEvent> {
        self.popups.list = None;
        self.popups.refused = None;
        if !core::mem::take(&mut self.popups.list_open) {
            return None;
        }
        let _ = crate::debug_write(why);
        self.popups.end_list = true;
        Some(AppEvent::Theme)
    }

    /// One message of the tooltip's popup: its end (any press, the
    /// window changed) sends the tooltip away; nothing else matters.
    fn tip_message(&mut self) {
        let mut buffer = [0u8; MESSAGE];
        let Some(popup) = &self.popups.tip else { return };
        if matches!(popup.event_once(&mut buffer), Ok(Some(Event::PopupDone(_))) | Err(_)) {
            self.popups.tip = None;
            self.popups.tips.dismiss();
        }
    }

    /// What one window event is to the application: Some event, or None
    /// when it makes none - Shift's state, the screen reader, a theme
    /// already had, a key's byte that ends no key yet (the keys it ends
    /// go to `pending`).
    fn turn(&mut self, event: Event<'_>) -> Option<AppEvent> {
        match event {
            Event::Key(bytes) => {
                if self.popups.tips.key() {
                    self.popups.tip = None;
                }
                let bytes: Vec<u8> = bytes.to_vec();
                for byte in bytes {
                    if let Some(key) = self.keys.feed(byte) {
                        self.popups.tabbed |= key == Key::Tab;
                        self.pending.push(AppEvent::Key(key));
                    }
                }
            }
            Event::KeyCode { code, down, modifiers } => {
                self.shift = modifiers & SHIFT != 0;
                self.control = modifiers & CONTROL != 0;
                if code == ESCAPE && down {
                    // An open drop-down's list or a shown tooltip takes
                    // Escape (widgets-1): the program's own Escape (often
                    // "close") is not run for it.
                    if self.popups.list_open {
                        return self.end_list(b"[app] list closed by Escape\n");
                    }
                    if self.popups.tips.escape() {
                        self.popups.tip = None;
                        return None;
                    }
                    return Some(AppEvent::Escape);
                }
            }
            Event::Pointer { x, y, buttons } => {
                let pressed = buttons & gui::desktop::LEFT != 0 && self.popups.buttons & gui::desktop::LEFT == 0;
                self.popups.buttons = buttons;
                if self.popups.tips.pointer(x, y, pressed, now_ms()) {
                    self.popups.tip = None;
                }
                return Some(AppEvent::Pointer { x, y, buttons });
            }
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
            Event::ReduceMotion(on) if on == self.reduce_motion => {}
            // Reduce motion (widgets-1): what moves by itself stands still
            // - drawn again, for a busy progress bar to show so.
            Event::ReduceMotion(on) => {
                self.reduce_motion = on;
                let _ = crate::debug_write(if on { b"[app] reduce motion on\n" } else { b"[app] reduce motion off\n" });
                return Some(AppEvent::Theme);
            }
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
            Event::Scale(scale) if self.scaling => {
                let was = self.window.scale();
                self.window.scaled(scale);
                // The same scale: drawn again as it is; another: the
                // Resize to the size at it follows, drawn then.
                if scale == was {
                    return Some(AppEvent::Theme);
                }
            }
            Event::Resize { width, height } if self.scaling => match self.window.resize(width, height) {
                Ok(()) => return Some(AppEvent::Theme),
                Err(error) => {
                    let _ = crate::debug_write(alloc::format!("[app] not drawn at {width}x{height}: {}\n", error.describe()).as_bytes());
                }
            },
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
        let inline = self.before_form(form);
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        form.draw(&mut surface, &theme, &mut self.glyphs, &format);
        if inline {
            form.draw_popup(&mut surface, &theme, &mut self.glyphs, &format, None);
        }
        self.window.damage(bounds);
    }

    /// Control `index` of `form` drawn again alone, and only its place
    /// shown (toolkit 3.3): a busy bar's frame, 20 times a second, without
    /// drawing the window. With a drop-down's list open over the form, all
    /// of it (`draw`): the list may lie over the control.
    pub fn draw_control(&mut self, form: &Form, index: usize) {
        if form.popup().is_some() {
            self.draw(form);
            return;
        }
        let theme = self.theme;
        let format = self.format;
        let mut surface = self.window.surface();
        if let Some(rect) = form.draw_control(index, &mut surface, &theme, &mut self.glyphs, &format) {
            self.window.damage(rect);
        }
    }

    /// Whether what moves by itself - a busy progress bar's band, an
    /// animation of the program's - should stand still (toolkit 3.3,
    /// widgets-1): the user asked for reduce motion, or high contrast is
    /// on (a moving band is hard to follow there). `ProgressBar::set_still`
    /// takes it.
    pub fn still(&self) -> bool {
        self.reduce_motion || self.looks.contrast
    }

    /// A key, the pointer, the wheel or Escape given to `form` (toolkit
    /// 3.3), as the guide's loop does by hand - with Shift and Ctrl as
    /// held: what the form says happened. Any other event: `Redraw` for
    /// `Theme`, else `Nothing`.
    pub fn handle(&mut self, form: &mut Form, event: &AppEvent) -> FormEvent {
        match *event {
            AppEvent::Key(key) => form.key_with(key, self.shift, self.control),
            AppEvent::Pointer { x, y, buttons } => form.pointer(x, y, buttons),
            AppEvent::Wheel { x, y, clicks } => form.wheel(x, y, i32::from(clicks)),
            AppEvent::Escape => form.escape(),
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        }
    }

    /// Before `form` is drawn (widgets-1): a list Escape or the display
    /// ended is ended in the form; the open drop-down's list shown in a
    /// popup of the display's - or, refused, said to be drawn over the
    /// window (true); the tooltips taken as the form has them now.
    fn before_form(&mut self, form: &Form) -> bool {
        self.popups.show_tip = Some(App::show_tip);
        if core::mem::take(&mut self.popups.end_list) {
            form.end_list();
        }
        let now = now_ms();
        let tips = &mut self.popups.tips;
        tips.set(form.tooltips().map(|tip| (tip.index as u64, tip.anchor, tip.text)));
        tips.focus(form.focus().map(|focus| focus as u64), core::mem::take(&mut self.popups.tabbed), now);
        if tips.any() != self.popups.motion {
            self.popups.motion = tips.any();
            self.window.motion(self.popups.motion);
        }
        if !tips.shown() {
            self.popups.tip = None;
        }
        let open = form.popup();
        let was_open = core::mem::replace(&mut self.popups.list_open, open.is_some());
        let Some(open) = open else {
            if was_open {
                let _ = crate::debug_write(b"[app] list closed\n");
            }
            self.popups.list = None;
            self.popups.refused = None;
            return false;
        };
        if self.popups.list.as_ref().is_some_and(|(_, shown)| *shown != open) {
            self.popups.list = None;
        }
        if self.popups.list.is_none() && self.popups.refused != Some(open) {
            let ask = PopupAsk { kind: gui::popup::Kind::Menu, edge: gui::popup::Edge::Below, x: open.anchor.x, y: open.anchor.y, anchor_width: open.anchor.width, anchor_height: open.anchor.height, width: open.rect.width, height: open.rect.height, title: b"list" };
            match self.window.popup(&ask) {
                Ok(popup) => {
                    let _ = crate::debug_write(b"[app] list shown in a popup\n");
                    self.popups.list = Some((popup, open));
                }
                Err(_) => {
                    let _ = crate::debug_write(b"[app] list drawn over the window: the display gave no popup\n");
                    self.popups.refused = Some(open);
                }
            }
        }
        let (theme, format) = (self.theme, self.format);
        match self.popups.list.as_mut() {
            Some((popup, _)) => {
                let mut surface = popup.surface();
                form.draw_popup(&mut surface, &theme, &mut self.glyphs, &format, Some((0, 0)));
                popup.damage(Rect::new(0, 0, open.rect.width, open.rect.height));
                false
            }
            None => true,
        }
    }

    /// The tooltip due now shown in a popup under its widget (refused:
    /// not shown).
    fn show_tip(&mut self) {
        // Not over an open list: a second popup of the window would end
        // the list's (the display keeps one per window: "replaced").
        if self.popups.list_open {
            self.popups.tips.dismiss();
            return;
        }
        let Some((anchor, text)) = self.popups.tips.take_due(now_ms()) else { return };
        let cell = self.theme.metric(gui::toolkit::Metric::CellWidth);
        let line = self.theme.metric(gui::toolkit::Metric::TextHeight);
        let (width, height) = Tooltips::size(text, cell, line);
        let ask = PopupAsk { kind: gui::popup::Kind::Tooltip, edge: gui::popup::Edge::Below, x: anchor.x, y: anchor.y, anchor_width: anchor.width, anchor_height: anchor.height, width, height, title: b"tooltip" };
        let Ok(mut popup) = self.window.popup(&ask) else {
            self.popups.tips.dismiss();
            return;
        };
        let theme = self.theme;
        let format = self.format;
        let mut surface = popup.surface();
        let all = Rect::new(0, 0, width, height);
        surface.fill(all, theme.border);
        surface.fill(Rect::new(1, 1, width - 2, height - 2), theme.button);
        let margin = gui::tooltip::MARGIN as i32;
        gui::widgets::text_line(&mut surface, margin, margin, text, gui::tooltip::CELLS_MAX, theme.button_text, &mut self.glyphs, &format);
        popup.damage(all);
        let _ = crate::debug_write(b"[app] tooltip shown\n");
        self.popups.tip = Some(popup);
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
