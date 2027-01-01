//! The window server's bookkeeping: where each window is, which is on
//! top, which has the keys, and what the pointer is doing to them.
//!
//! No pixels here, and no channels: the server tells `Desktop` what the
//! pointer did, and gets back a `Response` - which parts of the screen
//! must be drawn again, which window the click is for, whether the focus
//! moved, whether a drag ended, whether a close box was clicked. So the
//! whole of a window manager's behaviour is tested on the host.
//!
//! A window on the screen is its *content* - the rectangle its program
//! draws - inside a *frame* the server draws: a border, and a title bar
//! above the content with the title and, if the window may be closed, a
//! close box.
//!
//! ```text
//!   frame ┌──────────────────────────────┐
//!         │ title                    [x] │  title bar (TITLE_HEIGHT)
//!         ├──────────────────────────────┤
//!         │                              │
//!         │          content             │  the program's pixels
//!         │                              │
//!         └──────────────────────────────┘  border (BORDER) all round
//! ```
//!
//! The windows are kept in stacking order, bottom first. Pressing a
//! button on a window raises it and gives it the focus. Then:
//!
//!   - on its title bar: the window follows the pointer until the button
//!     is let go (a drag);
//!   - on its close box: when the button is let go over the same box,
//!     the program is asked to close the window;
//!   - on its content: the press goes to the program, and so does
//!     everything the pointer does until every button is up (a grab -
//!     a drag that leaves the window still belongs to it);
//!   - on its grip, the content's bottom-right corner (K40): the button
//!     let go somewhere else asks the window's program for that size -
//!     the window becomes it when the program answers (`set_size`);
//!   - on its minimise box (K40): the window is put away - not drawn, not
//!     under the pointer - and the focus goes to the top window left;
//!   - on its maximise box (K119): the window fills the screen below the
//!     panel - moved there, its program asked for that size - and a
//!     second press puts it back where it was, as big as it was.
//!
//! Working with windows (K233, desktop-4):
//!
//!   - a window dragged by its title bar and let go with the pointer at
//!     the screen's left or right edge fills that half below the panel -
//!     at the edge's top or bottom quarter, that quarter of the screen;
//!     let go at the panel's foot, it is maximised. Its place and size
//!     before are kept as a maximised window's are: its maximise box
//!     puts it back;
//!   - four virtual desktops (`DESKS`): every window is on one, and only
//!     the current one's windows are drawn, under the pointer, on the
//!     task bar and in Alt+Tab's round. The display switches with
//!     Ctrl+Alt+Left/Right and moves the focused window along with
//!     Ctrl+Alt+Shift+Left/Right.
//!
//! The panel (K119, K125): the band at the top of the screen, which no
//! window covers - a window is kept below the task bar's foot, however
//! it is dragged or placed - so the system's own controls are always
//! there: the menu of programs to start (under the system's name), the
//! task bar, the clock. What the panel shows can't be imitated by a
//! window drawn over it.
//!
//! And the task bar (K40), in the band at the top of the screen: a
//! button for every window, in the order they opened. A press on one
//! brings a minimised window back (on top, with the focus), puts away
//! the window that has the focus and is on top, and raises and focuses
//! any other.

use gfx::Rect;

use crate::protocol::TITLE_MAX;

/// The most windows at once. Was 8: a ninth program found "no room for
/// another window" (the user's list of gaps, 2026-12-08); then 32; 128
/// since many-windows-1. Each costs the server a slot, a mapping of its
/// pixels, ~1.6 KiB (its held keys: 200 KiB for all) and a handle in the
/// display's one wait - with its own 12 and the choosers' 4, 144 of the
/// 256 a wait takes (abi::WAIT_HANDLES_MAX; display.rs checks the sum
/// when it is built).
pub const WINDOWS_MAX: usize = 128;
/// The frame's border, all round, in pixels.
pub const BORDER: u32 = 1;
/// The title bar's height.
pub const TITLE_HEIGHT: u32 = 22;

/// How far a window's shadow reaches past its frame, right and down
/// (K231). The display draws it; the desktop only knows its size, so
/// that every change to a frame damages its shadow too - a window moved
/// away leaves no shadow behind, a window raised casts it over the one
/// it now lies above. Not part of the frame: the shadow takes no clicks
/// and places nothing (cascading, snapping and maximising go by frames).
pub const SHADOW: u32 = 8;

/// A frame and its shadow: what changes on the screen when the frame
/// does (`Window::outer`, for a frame no longer the window's).
pub fn with_shadow(frame: Rect) -> Rect {
    Rect::new(frame.x, frame.y, frame.width + SHADOW, frame.height + SHADOW)
}
/// The close box: a square, this wide, near the title bar's right end.
pub const CLOSE_SIZE: u32 = 14;
/// How much of a title bar must stay on the screen, across: a window
/// may be dragged mostly out of sight, never out of reach.
pub const KEEP_VISIBLE: u32 = 48;
/// Where the first window a program opens is placed (its frame's
/// top-left corner), and how far down and right each next one goes.
pub const CASCADE: (i32, i32) = (200, 150);
pub const CASCADE_STEP: i32 = 32;

/// The task bar's buttons (K40): at most this wide, this far apart -
/// as tall as the panel (ui-polish-1).
pub const TASK_WIDTH: u32 = 180;
pub const TASK_GAP: u32 = 4;
/// The start button (ui-polish-1; K119's menu button): at the panel's
/// left end, TheTaaJ's mark and name.
pub const START_WIDTH: u32 = 136;
/// The narrowest a task bar button gets (many-windows-1): its icon and a
/// few letters of its title (ui-polish-1; 60 before the icons). With
/// more windows than buttons this wide fit, the bar's last place shows
/// "+N" - the windows that did not fit - instead.
pub const TASK_MIN: u32 = 88;
/// The panel's menu of programs to start (K119): its entries, under the
/// start button, each this big (ui-polish-1: an icon and a name).
pub const MENU_WIDTH: u32 = 300;
pub const MENU_ENTRY_HEIGHT: u32 = 32;
/// The menu's search line, above its entries (ui-polish-1), and the room
/// left under the last.
pub const MENU_SEARCH: u32 = 44;
pub const MENU_FOOT: u32 = 6;
/// Where the menu's left edge is: under the start button.
pub const MENU_X: i32 = 4;
/// The most entries the menu shows (fewer on a screen too low for them;
/// its search reaches the rest). Digits choose the first nine.
pub const MENU_MAX: usize = 24;
/// The list behind the task bar's "+N" (many-windows-2): each row this
/// wide and high (the menu's size before ui-polish-1).
pub const TASK_LIST_WIDTH: u32 = 200;
pub const TASK_LIST_ROW: u32 = 28;
/// The panel's clock (K119): at the band's right end, this wide.
pub const CLOCK_WIDTH: u32 = 104;
/// The panel's power indicator (K159), left of the clock, this wide:
/// a battery drawn (look::BATTERY_WIDTH, 24, after a margin of 2), a
/// gap of 6, the charge as the clock's text ("100%": 4 glyphs of 12 in
/// the pixel face, less in TrueType's), a gap of 6 and a small label
/// ("AC", "LOW": 3 of 6) - 104, and 2 to spare (power-watch-1).
pub const POWER_WIDTH: u32 = 106;
/// The panel's sticky keys indicator (K127, m8-small-1), left of the
/// power indicator (or the clock): while sticky keys is on, a letter at
/// the text scale for each group of modifiers latched (S, C, A, W - Shift,
/// Control, Alt, Super), a bar under it when locked - four glyphs of 16.
pub const LATCH_WIDTH: u32 = 64;
/// The letters it shows, in `input::access::LATCH_NAMES`' order.
pub const LATCH_LETTERS: [u8; 4] = *b"SCAW";

/// The charge at and below which the indicator says LOW on the battery:
/// power's own low level (abi::power::BATTERY_LOW, 10), where it tells
/// at once rather than at the next step of 5.
pub const POWER_LOW: u8 = 10;

/// What the power service told (K159's `power.watch`), as the panel's
/// indicator needs it: the batteries' charge, where the power comes
/// from, and whether they charge. Lids, the button, suspend and thermal
/// trips are not shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Power {
    /// All the batteries together, in percent; None until told - and
    /// on a machine with none it is never told, so a desktop PC's panel
    /// stays as it was.
    pub charge: Option<u8>,
    /// Running on the battery (true) or the mains (false); None until
    /// told.
    pub on_battery: Option<bool>,
    /// The batteries charge (power-watch-1, EVENT_CHARGING); None until
    /// told - an older power service never tells it.
    pub charging: Option<bool>,
    /// The low battery's warning was given (power-watch-1): it is given
    /// again only after the charge was above POWER_LOW, or the mains in.
    warned: bool,
}

/// One power event, as the indicator reads it - display turns
/// `abi::power`'s EVENT_SOURCE, EVENT_BATTERY and EVENT_CHARGING into
/// these (gui does not depend on `abi`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerEvent {
    /// The source: on the battery (true) or the mains.
    Source(bool),
    /// The charge, in percent (above 100 taken as 100).
    Charge(u32),
    /// Whether the batteries charge (power-watch-1).
    Charging(bool),
}

/// Where the power comes from, as the indicator shows it (power-watch-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Supply {
    /// Not told yet: the charge alone.
    Unknown,
    /// On the battery, discharging.
    Battery,
    /// On the mains, the batteries charging: a bolt in the battery.
    Charging,
    /// On the mains, not charging - full, or held below full by a charge
    /// limit (or a power service too old to say).
    Mains,
}

impl Power {
    /// The state after `event`; whether anything shown changed.
    pub fn apply(&mut self, event: PowerEvent) -> bool {
        let before = *self;
        match event {
            PowerEvent::Source(on_battery) => self.on_battery = Some(on_battery),
            PowerEvent::Charge(percent) => self.charge = Some(percent.min(100) as u8),
            PowerEvent::Charging(charging) => self.charging = Some(charging),
        }
        *self != before
    }

    /// Whether the indicator is shown: once a charge is known.
    pub fn shown(&self) -> bool {
        self.charge.is_some()
    }

    /// Where the power comes from. Charging counts only on the mains: a
    /// battery that says it charges while the source says battery is
    /// shown discharging - the source is what the user acts on.
    pub fn supply(&self) -> Supply {
        match (self.on_battery, self.charging) {
            (None, _) => Supply::Unknown,
            (Some(true), _) => Supply::Battery,
            (Some(false), Some(true)) => Supply::Charging,
            (Some(false), _) => Supply::Mains,
        }
    }

    /// Low: on the battery, at or below POWER_LOW.
    pub fn low(&self) -> bool {
        self.supply() == Supply::Battery && self.charge.is_some_and(|charge| charge <= POWER_LOW)
    }

    /// The indicator's text: the charge ("87%", up to 4 bytes, the
    /// length with it) and a small label after it - LOW on the battery
    /// at or below POWER_LOW, AC on the mains (charging or not: the
    /// battery drawn has the bolt), nothing otherwise - the battery drawn
    /// says the rest. None when not shown.
    pub fn text(&self) -> Option<([u8; 4], usize, &'static [u8])> {
        let charge = self.charge?;
        let mut digits = [0u8; 4];
        let mut n = 0;
        if charge >= 100 {
            digits[n] = b'1';
            n += 1;
        }
        if charge >= 10 {
            digits[n] = b'0' + (charge / 10 % 10);
            n += 1;
        }
        digits[n] = b'0' + charge % 10;
        digits[n + 1] = b'%';
        let label: &'static [u8] = match self.supply() {
            Supply::Battery if self.low() => b"LOW",
            Supply::Charging | Supply::Mains => b"AC",
            Supply::Battery | Supply::Unknown => b"",
        };
        Some((digits, n + 2, label))
    }

    /// How much of a battery `inner` pixels wide is filled: the charge's
    /// share, to the nearest pixel - so that only 100% (and 98, 99 of
    /// 18) looks full - but a pixel at least above 0%; 0 at 0% or before
    /// a charge is told.
    pub fn filled(&self, inner: u32) -> u32 {
        let charge = u32::from(self.charge.unwrap_or(0));
        ((charge * inner + 50) / 100).max(u32::from(charge > 0)).min(inner)
    }

    /// What power told forgotten, as when its watch closes - the charge,
    /// the source, charging - but the low battery's warning kept, so a
    /// power service started again does not warn of the same low
    /// battery twice.
    pub fn forget(&mut self) {
        *self = Power { warned: self.warned, ..Power::default() };
    }

    /// The indicator in words, for the log and the screen reader:
    /// "66%, on battery", "88%, charging", "100%, on mains", "42%".
    pub fn describe(&self) -> Option<alloc::string::String> {
        let charge = self.charge?;
        Some(match self.supply() {
            Supply::Unknown => alloc::format!("{charge}%"),
            Supply::Battery => alloc::format!("{charge}%, on battery"),
            Supply::Charging => alloc::format!("{charge}%, charging"),
            Supply::Mains => alloc::format!("{charge}%, on mains"),
        })
    }

    /// Whether the low battery's warning was given (and not re-armed):
    /// what a display started again takes back (`restore_warned`), so
    /// that it does not warn of the same low battery twice.
    pub fn warned(&self) -> bool {
        self.warned
    }

    /// The warning's state as a display before this one kept it.
    pub fn restore_warned(&mut self, warned: bool) {
        self.warned = warned;
    }

    /// The low battery's warning (power-watch-1), to show as a
    /// notification: once when the charge is first at or below POWER_LOW
    /// on the battery; again only after it has been above it, or the
    /// mains were in (then unplugged with the battery still low: warned
    /// again). Neither the charge nor the source known: nothing changes.
    pub fn warning(&mut self) -> Option<alloc::string::String> {
        if self.low() {
            if core::mem::replace(&mut self.warned, true) {
                return None;
            }
            return Some(alloc::format!("Battery low: {}% left. Plug in the charger.", self.charge.unwrap_or(0)));
        }
        let recovered = matches!(self.supply(), Supply::Charging | Supply::Mains) || self.charge.is_some_and(|charge| charge > POWER_LOW);
        if recovered {
            self.warned = false;
        }
        None
    }
}

/// The grip (K40): a square this wide in the content's bottom-right
/// corner, and the smallest content a window can be dragged to.
pub const GRIP: u32 = 12;
pub const MIN_WIDTH: u32 = 64;
pub const MIN_HEIGHT: u32 = 32;

/// Virtual desktops (K233): how many.
pub const DESKS: u8 = 4;

/// How translucent a window may be (K231), in steps of OPACITY_STEP from
/// opaque (255): 15 steps at most, so the least is 135 of 255 - a little
/// over half. Never less: a window the user can hardly see, laid over
/// another program's, could take the clicks and keys meant for that one
/// (what web pages call clickjacking). Steps, not every value, so that
/// four bits of `Kept` hold it exactly across a display's restart.
pub const OPACITY_STEP: u8 = 8;
pub const OPACITY_STEPS: u8 = 15;

/// The opacity a window gets when its program asks for `asked` (255
/// opaque): the nearest step, and never below the least.
pub fn opacity(asked: u8) -> u8 {
    255 - OPACITY_STEP * opacity_steps(asked)
}

/// How many steps below opaque `asked` is, rounded, at most OPACITY_STEPS.
fn opacity_steps(asked: u8) -> u8 {
    ((255 - asked).saturating_add(OPACITY_STEP / 2) / OPACITY_STEP).min(OPACITY_STEPS)
}
/// How near the screen's left or right edge (or the panel's foot) the
/// pointer must be, when a drag ends, to snap the window (K233).
pub const SNAP_EDGE: i32 = 8;

/// Where a window snaps to (K233): a half or a quarter of the room
/// below the panel, or all of it (Super+Up).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Snap {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Full,
}

impl Snap {
    /// Its number on the window manager's channel.
    pub fn index(self) -> u8 {
        self as u8
    }

    pub fn from_index(n: u8) -> Option<Snap> {
        Snap::ALL.get(usize::from(n)).copied()
    }

    /// Every place, in their numbers' order.
    pub const ALL: [Snap; 7] = [Snap::Left, Snap::Right, Snap::TopLeft, Snap::TopRight, Snap::BottomLeft, Snap::BottomRight, Snap::Full];
}

/// The left button: the one that raises, drags and closes.
pub const LEFT: u8 = 1;

/// A window's number. 0 is never one.
pub type Id = u32;

/// A window, as the server keeps it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window {
    pub id: Id,
    /// Where the program's pixels go on the screen, and their size.
    pub content: Rect,
    /// Whether it has a close box.
    pub closable: bool,
    /// Put away by its minimise box (K40): not drawn, not under the
    /// pointer; its task bar button brings it back.
    pub minimised: bool,
    /// Maximised (K119) or snapped (K233): its frame's corner and its
    /// content's size before, to go back to.
    pub maximised: Option<(i32, i32, u32, u32)>,
    /// The virtual desktop it is on (K233), and whether that is not the
    /// current one: then it is not drawn, as a minimised one.
    pub desk: u8,
    pub away: bool,
    /// Its program asked for every move of the pointer over its content
    /// (`Request::Motion`), not only those from a press to the release:
    /// a terminal whose program asked for xterm's mode 1003, a drawing
    /// program's hover. Off unless asked for, so that ordinary windows
    /// are not sent a message for every pixel the pointer crosses.
    pub motion: bool,
    /// How much of what is behind its content shows through (K231): 255
    /// none, as every window starts; less, as its program asked
    /// (`Request::Opacity`), one of `opacity`'s steps. Only the content:
    /// the title bar and border stay solid, so that whose window it is
    /// is always plain.
    pub opacity: u8,
    /// The window it is a dialog of (K233, k233-popup-1): kept just above
    /// it, put away and carried to another desk with it, and given no
    /// task bar button of its own.
    pub parent: Option<Id>,
    title: [u8; TITLE_MAX],
    title_length: usize,
}

/// The parts of a window the pointer can be on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Title,
    Close,
    Minimise,
    Maximise,
    Grip,
    Content,
    Border,
}

/// What a window server keeps of a window besides its channel and its
/// pixels, so that one started again puts it back as it was (K204): its
/// size, where its frame is, whether it may be closed and is put away,
/// and its title. `Window::kept` writes it, `Kept::read` reads it back:
/// little-endian, as every protocol here (K163).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Kept<'a> {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub closable: bool,
    pub minimised: bool,
    /// Asked for the pointer's every move (`Window::motion`): byte 13's
    /// second bit, beside `minimised` in its first - the layout as it
    /// was, a display that kept no motion reading 0 there.
    pub motion: bool,
    /// Its virtual desktop (K233): byte 13's third and fourth bits - a
    /// display that kept no desk reading 0 there, the first. One past
    /// DESKS is read as the first.
    pub desk: u8,
    /// Its opacity (K231): byte 13's top four bits, the steps below
    /// opaque - a display that kept none reading 0 there, opaque.
    pub opacity: u8,
    pub title: &'a [u8],
}

impl<'a> Kept<'a> {
    /// None if `data` is not what `Window::kept` writes.
    pub fn read(data: &'a [u8]) -> Option<Kept<'a>> {
        if data.len() < 14 || data.len() > 14 + TITLE_MAX {
            return None;
        }
        Some(Kept {
            width: u32::from(u16::from_le_bytes([data[0], data[1]])),
            height: u32::from(u16::from_le_bytes([data[2], data[3]])),
            x: i32::from_le_bytes([data[4], data[5], data[6], data[7]]),
            y: i32::from_le_bytes([data[8], data[9], data[10], data[11]]),
            closable: data[12] != 0,
            minimised: data[13] & 1 != 0,
            motion: data[13] & 2 != 0,
            desk: Some((data[13] >> 2) & 3).filter(|&desk| desk < DESKS).unwrap_or(0),
            opacity: 255 - OPACITY_STEP * (data[13] >> 4).min(OPACITY_STEPS),
            title: &data[14..],
        })
    }
}

/// What a window server keeps of its own state in its hold (K204's
/// rest, desktop-19), so that one started again after a crash is as the
/// user left it: high contrast, the light theme, the screen reader, the
/// magnifier's zoom, the pointer's acceleration, and the desk shown.
/// Without it a crash turned high contrast and the screen reader off -
/// a user who needs them lost them without a word. (Reduce motion is
/// kept in settingsd already: K231.)
///
/// Five bytes: SESSION_VERSION, the switches (bit 0 contrast, 1 light,
/// 2 reader), zoom (1 to ZOOM_MAX), acceleration (0 to ACCEL_MAX), the
/// desk shown (below DESKS). Anything else - another version, a bit or
/// a value out of range, another length - reads as None, and a display
/// starts as it always has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Session {
    pub contrast: bool,
    pub light: bool,
    pub reader: bool,
    pub zoom: u8,
    pub acceleration: u8,
    pub desk: u8,
}

/// The layout `Session::write` writes; a display that reads another
/// starts afresh.
pub const SESSION_VERSION: u8 = 1;
/// The magnifier's largest zoom (`display zoom`).
pub const ZOOM_MAX: u8 = 3;
/// The pointer's highest acceleration (abi::display::ACCEL_MAX: the
/// display checks they agree).
pub const ACCEL_MAX: u8 = 3;

impl Default for Session {
    /// A display's start: everything off, zoom 1, acceleration 1 (the
    /// pointer's default level), the first desk.
    fn default() -> Session {
        Session { contrast: false, light: false, reader: false, zoom: 1, acceleration: 1, desk: 0 }
    }
}

impl Session {
    pub fn write(&self) -> [u8; 5] {
        let switches = u8::from(self.contrast) | u8::from(self.light) << 1 | u8::from(self.reader) << 2;
        [SESSION_VERSION, switches, self.zoom, self.acceleration, self.desk]
    }

    /// None if `data` is not what `write` writes.
    pub fn read(data: &[u8]) -> Option<Session> {
        let &[SESSION_VERSION, switches, zoom, acceleration, desk] = data else { return None };
        if switches > 7 || !(1..=ZOOM_MAX).contains(&zoom) || acceleration > ACCEL_MAX || desk >= DESKS {
            return None;
        }
        Some(Session { contrast: switches & 1 != 0, light: switches & 2 != 0, reader: switches & 4 != 0, zoom, acceleration, desk })
    }
}

impl Window {
    /// What a window server keeps of this window (`Kept`).
    pub fn kept(&self) -> alloc::vec::Vec<u8> {
        let frame = self.frame();
        let mut data = alloc::vec::Vec::with_capacity(14 + TITLE_MAX);
        data.extend_from_slice(&(self.content.width as u16).to_le_bytes());
        data.extend_from_slice(&(self.content.height as u16).to_le_bytes());
        data.extend_from_slice(&frame.x.to_le_bytes());
        data.extend_from_slice(&frame.y.to_le_bytes());
        data.push(u8::from(self.closable));
        data.push(u8::from(self.minimised) | u8::from(self.motion) << 1 | (self.desk & 3) << 2 | opacity_steps(self.opacity) << 4);
        data.extend_from_slice(self.title());
        data
    }
    pub fn title(&self) -> &[u8] {
        &self.title[..self.title_length]
    }

    /// Everything the window covers: content, title bar and border.
    pub fn frame(&self) -> Rect {
        let b = BORDER as i32;
        Rect::new(
            self.content.x - b,
            self.content.y - b - TITLE_HEIGHT as i32,
            self.content.width + 2 * BORDER,
            self.content.height + TITLE_HEIGHT + 2 * BORDER,
        )
    }

    /// The frame and its shadow (K231): what to draw again when the
    /// frame appears, moves, goes or changes place in the stack.
    pub fn outer(&self) -> Rect {
        with_shadow(self.frame())
    }

    /// Not drawn and not under the pointer: minimised (K40), or on
    /// another virtual desktop (K233).
    pub fn hidden(&self) -> bool {
        self.minimised || self.away
    }

    /// The title bar: as wide as the content, above it.
    pub fn title_bar(&self) -> Rect {
        Rect::new(self.content.x, self.content.y - TITLE_HEIGHT as i32, self.content.width, TITLE_HEIGHT)
    }

    /// The close box, if it has one: centred in the title bar's height,
    /// as far from the right end as from the top.
    pub fn close_box(&self) -> Option<Rect> {
        let bar = self.title_bar();
        let inset = (TITLE_HEIGHT - CLOSE_SIZE) / 2;
        // A window too narrow for the box and a gap has none.
        (self.closable && bar.width >= CLOSE_SIZE + 2 * inset).then(|| {
            Rect::new(bar.x + (bar.width - CLOSE_SIZE - inset) as i32, bar.y + inset as i32, CLOSE_SIZE, CLOSE_SIZE)
        })
    }

    /// The maximise box (K119): as the close box, left of it - or where
    /// the close box would be, on a window with none. None on a window
    /// too narrow for it beside the title.
    pub fn maximise_box(&self) -> Option<Rect> {
        let right = match self.close_box() {
            Some(close) => close.x,
            None => self.title_bar().x + self.title_bar().width as i32,
        };
        self.box_left_of(right)
    }

    /// The minimise box (K40): left of the maximise box.
    pub fn minimise_box(&self) -> Option<Rect> {
        self.box_left_of(self.maximise_box()?.x)
    }

    /// A box of the title bar, its right side a gap left of `right`;
    /// None if it would leave too little of the bar for the title.
    fn box_left_of(&self, right: i32) -> Option<Rect> {
        let bar = self.title_bar();
        let inset = (TITLE_HEIGHT - CLOSE_SIZE) / 2;
        let x = right - inset as i32 - CLOSE_SIZE as i32;
        (x >= bar.x + (4 * CLOSE_SIZE) as i32).then(|| Rect::new(x, bar.y + inset as i32, CLOSE_SIZE, CLOSE_SIZE))
    }

    /// The grip (K40): the content's bottom-right corner - drawn over
    /// what the program drew. None on a window too small for it.
    pub fn grip(&self) -> Option<Rect> {
        let c = self.content;
        (c.width >= 2 * GRIP && c.height >= 2 * GRIP)
            .then(|| Rect::new(c.x + (c.width - GRIP) as i32, c.y + (c.height - GRIP) as i32, GRIP, GRIP))
    }

    /// Which part of the window (x, y) is on, if any - none of a
    /// minimised one.
    pub fn part(&self, x: i32, y: i32) -> Option<Part> {
        if self.hidden() {
            None
        } else if self.minimise_box().is_some_and(|minimise| minimise.contains(x, y)) {
            Some(Part::Minimise)
        } else if self.maximise_box().is_some_and(|maximise| maximise.contains(x, y)) {
            Some(Part::Maximise)
        } else if self.grip().is_some_and(|grip| grip.contains(x, y)) {
            Some(Part::Grip)
        } else if self.close_box().is_some_and(|close| close.contains(x, y)) {
            Some(Part::Close)
        } else if self.title_bar().contains(x, y) {
            Some(Part::Title)
        } else if self.content.contains(x, y) {
            Some(Part::Content)
        } else if self.frame().contains(x, y) {
            Some(Part::Border)
        } else {
            None
        }
    }

    fn set_title(&mut self, title: &[u8]) {
        let length = title.len().min(TITLE_MAX);
        self.title[..length].copy_from_slice(&title[..length]);
        self.title_length = length;
    }
}

/// Up to four rectangles of the screen to draw again. One inside
/// another adds nothing. A fifth joins the two - of the five - whose
/// union wastes the fewest pixels (gpu-2): drawing a little too much is
/// right, drawing too little is not, but joining all five into one
/// could redraw the whole screen for an arrow at one corner and a clock
/// at the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Damage {
    rects: [Rect; 4],
    count: usize,
}

/// A rectangle's pixels, as u64 (no overflow for any u32 sizes).
fn area(r: &Rect) -> u64 {
    u64::from(r.width) * u64::from(r.height)
}

/// Whether `inner` lies wholly inside `outer`.
fn covers(outer: &Rect, inner: &Rect) -> bool {
    let end = |r: &Rect| (i64::from(r.x) + i64::from(r.width), i64::from(r.y) + i64::from(r.height));
    let ((or, ob), (ir, ib)) = (end(outer), end(inner));
    inner.x >= outer.x && inner.y >= outer.y && ir <= or && ib <= ob
}

impl Damage {
    /// Each of `rects` added (many-windows-2: an `Option<Rect>` too).
    pub fn extend(&mut self, rects: impl IntoIterator<Item = Rect>) {
        for rect in rects {
            self.add(rect);
        }
    }

    pub fn add(&mut self, rect: Rect) {
        if rect.is_empty() || self.rects().iter().any(|had| covers(had, &rect)) {
            return;
        }
        let mut kept = 0;
        for i in 0..self.count {
            if !covers(&rect, &self.rects[i]) {
                self.rects[kept] = self.rects[i];
                kept += 1;
            }
        }
        self.count = kept;
        // Overlapping so much that the union costs no more than the two
        // apart (a dragged window's old and new frames): joined, not
        // composed twice.
        if let Some(i) = self.rects().iter().position(|had| area(&had.union(&rect)) <= area(had) + area(&rect)) {
            let joined = self.rects[i].union(&rect);
            self.rects.copy_within(i + 1..self.count, i);
            self.count -= 1;
            return self.add(joined);
        }
        if self.count == self.rects.len() {
            let mut all = [Rect::default(); 5];
            all[..4].copy_from_slice(&self.rects);
            all[4] = rect;
            let waste = |a: &Rect, b: &Rect| area(&a.union(b)).saturating_sub(area(a) + area(b));
            let mut best = (0, 1, u64::MAX);
            for i in 0..all.len() {
                for j in i + 1..all.len() {
                    let w = waste(&all[i], &all[j]);
                    if w < best.2 {
                        best = (i, j, w);
                    }
                }
            }
            let (i, j, _) = best;
            let joined = all[i].union(&all[j]);
            self.count = 0;
            for (n, r) in all.iter().enumerate() {
                if n != i && n != j {
                    self.rects[self.count] = *r;
                    self.count += 1;
                }
            }
            // The joined pair may now cover some of the others.
            return self.add(joined);
        }
        self.rects[self.count] = rect;
        self.count += 1;
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects[..self.count]
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// What the server must do after a pointer report.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Response {
    /// Parts of the screen to draw again.
    pub damage: Damage,
    /// The report is for this window's program: where, in its content's
    /// coordinates, and the buttons.
    pub deliver: Option<(Id, i32, i32, u8)>,
    /// The pointer moved, no button held, over the content of a window
    /// that asked for every move (`Window::motion`): where, in its
    /// content's coordinates. Apart from `deliver` so that the server may
    /// send only the last of a frame's moves.
    pub hover: Option<(Id, i32, i32)>,
    /// The focus moved: from (None if no window had it), to.
    pub focus: Option<(Option<Id>, Id)>,
    /// The focus left this window for none (K233: a desktop switched to
    /// has no window): its program is told it lost the keys.
    pub blurred: Option<Id>,
    /// A drag ended: the window, and its frame's top-left corner now.
    pub moved: Option<(Id, i32, i32)>,
    /// This window's close box was clicked.
    pub close: Option<Id>,
    /// This window was minimised, or brought back (K40).
    pub minimised: Option<Id>,
    pub restored: Option<Id>,
    /// Its grip was dragged (K40): ask its program for this content size.
    pub resize: Option<(Id, u32, u32)>,
    /// Its maximise box was pressed (K119): `toggle_maximise` says how.
    pub maximise: Option<Id>,
    /// The panel's menu was opened or closed (K119), and which entry was
    /// chosen, if one was.
    pub menu: Option<bool>,
    /// The list behind "+N" was opened or closed (many-windows-2).
    pub task_list: Option<bool>,
    pub launch: Option<usize>,
}

/// A drag of a window's grip (K40): which, where the pointer went down,
/// and the content's size then.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Resizing {
    id: Id,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

/// A drag of a window by its title bar: which, and where the pointer
/// is in its frame (kept the same as it moves).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Drag {
    id: Id,
    dx: i32,
    dy: i32,
}

/// Why a window could not be opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// WINDOWS_MAX are open.
    Full,
    /// Its frame would be bigger than the screen.
    TooBig,
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::Full => "no room for another window",
            Refusal::TooBig => "bigger than the screen",
        }
    }
}

/// The task bar laid out (many-windows-1): `ids[..shown]` have buttons,
/// in the bar's order; `ids[shown..count]` do not, by number.
#[derive(Clone, Copy)]
struct TaskLayout {
    ids: [Id; WINDOWS_MAX],
    count: usize,
    shown: usize,
    bar: Rect,
    width: u32,
    gap: u32,
}

impl TaskLayout {
    /// The bar's `n`th place.
    fn button(&self, n: usize) -> Rect {
        Rect::new(self.bar.x + (n as u32 * (self.width + self.gap)) as i32, self.bar.y, self.width, self.bar.height)
    }
}

/// The screen's windows.
pub struct Desktop {
    screen: Rect,
    /// windows[..count], bottom first.
    windows: [Option<Window>; WINDOWS_MAX],
    count: usize,
    focus: Option<Id>,
    next_id: Id,
    /// How many windows have been placed by cascade: the next goes one
    /// step further.
    cascaded: i32,
    buttons: u8,
    drag: Option<Drag>,
    grab: Option<Id>,
    /// The close box the left button went down on.
    closing: Option<Id>,
    /// The grip the left button went down on (K40).
    resizing: Option<Resizing>,
    /// The panel's menu (K119): how many entries it has, and whether it
    /// is open.
    menu_entries: usize,
    menu_open: bool,
    /// The list behind "+N" (many-windows-2): whether it is open, and
    /// its chosen row (the server's keys move it; the manager's copy
    /// keeps 0).
    task_list: bool,
    task_pick: usize,
    /// The current virtual desktop (K233).
    desk: u8,
    /// Whether the panel has room for the power indicator (K159): the
    /// task bar a POWER_WIDTH and a gap shorter.
    power_shown: bool,
    /// Whether it has room for the sticky keys indicator (K127,
    /// m8-small-1): the task bar a LATCH_WIDTH and a gap shorter more.
    latches_shown: bool,
}

impl Desktop {
    pub fn new(width: u32, height: u32) -> Desktop {
        Desktop {
            screen: Rect::new(0, 0, width, height),
            windows: [None; WINDOWS_MAX],
            count: 0,
            focus: None,
            next_id: 1,
            cascaded: 0,
            buttons: 0,
            drag: None,
            grab: None,
            closing: None,
            resizing: None,
            menu_entries: 0,
            menu_open: false,
            task_list: false,
            task_pick: 0,
            desk: 0,
            power_shown: false,
            latches_shown: false,
        }
    }

    /// Opens a window with content `width` x `height`. Its frame's
    /// top-left corner at `at`, or - None - where the cascade puts it.
    /// It goes on top and gets the focus; the Response says what to
    /// draw and that the focus moved.
    pub fn open(&mut self, title: &[u8], width: u32, height: u32, closable: bool, at: Option<(i32, i32)>) -> Result<(Id, Response), Refusal> {
        if self.count == WINDOWS_MAX {
            return Err(Refusal::Full);
        }
        let (frame_width, frame_height) = (width + 2 * BORDER, height + TITLE_HEIGHT + 2 * BORDER);
        if width == 0 || height == 0 || frame_width > self.screen.width || frame_height > self.screen.height.saturating_sub(self.panel_foot()) {
            return Err(Refusal::TooBig);
        }
        let top = self.panel_foot();
        let (x, y) = at.map(|(x, y)| (x, y.max(top as i32))).unwrap_or_else(|| {
            let step = (self.cascaded % 8) * CASCADE_STEP;
            self.cascaded += 1;
            // Pushed back in if the step would take it off the screen.
            let x = (CASCADE.0 + step).min((self.screen.width - frame_width) as i32);
            let y = (CASCADE.1 + step).min((self.screen.height - frame_height) as i32);
            (x, y)
        });
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        // The list behind "+N" closes (many-windows-2): what it shows
        // changes.
        let dropped = self.drop_task_list();
        let mut response = self.insert(id, title, width, height, closable, x, y);
        response.damage.extend(dropped);
        Ok((id, response))
    }

    /// Opens a window whose number is `id`, given by whoever numbers the
    /// windows - the window server - for the window manager's copy of the
    /// screen (K?-window-manager): the same numbers on both sides. Placed
    /// as `open` places one. None if that number is in use.
    pub fn open_as(&mut self, id: Id, title: &[u8], width: u32, height: u32, closable: bool, at: Option<(i32, i32)>) -> Result<Response, Refusal> {
        if id == 0 || self.index(id).is_some() {
            return Err(Refusal::Full);
        }
        let next = self.next_id;
        self.next_id = id;
        let opened = self.open(title, width, height, closable, at);
        // The numbers this side would give next stay past every one in use.
        self.next_id = next.max(id.checked_add(1).unwrap_or(1));
        opened.map(|(_, response)| response)
    }

    /// A number for a window this desktop does not hold (k233-popup-1: a
    /// popup, which the display keeps apart) - from the same count as its
    /// windows', so that no window ever gets it too.
    pub fn reserve_id(&mut self) -> Id {
        loop {
            let id = self.next_id;
            self.next_id = self.next_id.checked_add(1).unwrap_or(1);
            if id != 0 && self.index(id).is_none() {
                return id;
            }
        }
    }

    /// Moves a window's frame to (x, y), kept where its title bar can be
    /// reached: what the window manager decided (K?-window-manager).
    pub fn place(&mut self, id: Id, x: i32, y: i32) -> Response {
        let mut response = Response::default();
        self.move_window(id, x, y, &mut response);
        response
    }

    /// Puts a window on top: what the window manager decided.
    pub fn bring_to_top(&mut self, id: Id) -> Response {
        let mut response = Response::default();
        self.raise(id, &mut response);
        response
    }

    /// Gives a window the focus: what the window manager decided.
    pub fn focus_on(&mut self, id: Id) -> Response {
        let mut response = Response::default();
        if self.index(id).is_some() {
            // Which windows have buttons may change (many-windows-2).
            response.damage.extend(self.drop_task_list());
            self.give_focus(id, &mut response);
        }
        response
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(&mut self, id: Id, title: &[u8], width: u32, height: u32, closable: bool, x: i32, y: i32) -> Response {
        let b = BORDER as i32;
        let mut window = Window {
            id,
            content: Rect::new(x + b, y + b + TITLE_HEIGHT as i32, width, height),
            closable,
            minimised: false,
            maximised: None,
            desk: self.desk,
            away: false,
            motion: false,
            opacity: 255,
            parent: None,
            title: [0; TITLE_MAX],
            title_length: 0,
        };
        window.set_title(title);
        self.windows[self.count] = Some(window);
        self.count += 1;
        let mut response = Response::default();
        response.damage.add(window.outer());
        response.damage.add(self.task_bar());
        self.give_focus(id, &mut response);
        response
    }

    /// Closes a window: what was under it must be drawn, and if it had
    /// the focus, the window now on top gets it.
    pub fn close(&mut self, id: Id) -> Response {
        let mut response = Response::default();
        let Some(index) = self.index(id) else { return response };
        // The list behind "+N" closes (many-windows-2): it may have shown
        // this window.
        response.damage.extend(self.drop_task_list());
        let window = self.windows[index].expect("inside the count");
        self.windows.copy_within(index + 1..self.count, index);
        self.count -= 1;
        self.windows[self.count] = None;
        response.damage.add(window.outer());
        if self.drag.is_some_and(|drag| drag.id == id) {
            self.drag = None;
        }
        if self.grab == Some(id) {
            self.grab = None;
        }
        if self.closing == Some(id) {
            self.closing = None;
        }
        if self.resizing.is_some_and(|resizing| resizing.id == id) {
            self.resizing = None;
        }
        if self.focus == Some(id) {
            self.focus = None;
            if let Some(top) = self.top_shown() {
                self.give_focus(top, &mut response);
            }
        }
        // Its task bar button is gone.
        response.damage.add(self.task_bar());
        response
    }

    /// The top window that is shown: not minimised, on this desktop.
    fn top_shown(&self) -> Option<Id> {
        self.stack().rev().find(|window| !window.hidden()).map(|window| window.id)
    }

    /// The panel's foot (K125): no window goes above it - the band's
    /// controls (the menu, the task bar, the clock) stay in sight. The
    /// task bar's bottom edge; a window's frame may lie in the band
    /// below it (the terminal's does, on most screens).
    pub fn panel_foot(&self) -> u32 {
        let bar = self.task_bar();
        (bar.y + bar.height as i32) as u32
    }

    /// The menu's button (K119): the system's name, at the band's left
    /// end - as far as the task bar.
    pub fn menu_button(&self) -> Rect {
        let bar = self.task_bar();
        Rect::new(0, bar.y, START_WIDTH.min(self.screen.width), bar.height)
    }

    /// How many entries the menu has: the server's list (K119), at most
    /// MENU_MAX.
    pub fn set_menu_entries(&mut self, count: usize) {
        self.menu_entries = count.min(MENU_MAX);
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    /// How many of the menu's entries it shows: all it has, MENU_MAX at
    /// most, and only as many as fit under the panel.
    pub fn menu_rows(&self) -> usize {
        self.menu_entries.min(self.menu_room())
    }

    /// How many rows the menu has room for under the panel, MENU_MAX at
    /// most, however many entries it has (desktop-basics-1): the power
    /// group goes in the last of them (`apps::with_power`).
    pub fn menu_room(&self) -> usize {
        let room = self.screen.height.saturating_sub(self.panel_foot() + MENU_SEARCH + MENU_FOOT) / MENU_ENTRY_HEIGHT;
        (room as usize).min(MENU_MAX)
    }

    /// The menu's width: MENU_WIDTH, or the screen's on a narrow one.
    fn menu_width(&self) -> u32 {
        MENU_WIDTH.min(self.screen.width.saturating_sub(2 * MENU_X as u32))
    }

    /// The menu's entries, when it is open: under its button and its
    /// search line, over every window, one under the other.
    pub fn menu(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        let top = (self.panel_foot() + MENU_SEARCH) as i32;
        let count = if self.menu_open { self.menu_rows() } else { 0 };
        let width = self.menu_width();
        (0..count).map(move |n| (n, Rect::new(MENU_X, top + (n as u32 * MENU_ENTRY_HEIGHT) as i32, width, MENU_ENTRY_HEIGHT)))
    }

    /// The desk (ui-polish-1): the screen under the panel, where the
    /// desktop's icons are.
    pub fn desk_area(&self) -> Rect {
        let foot = self.panel_foot();
        Rect::new(0, foot as i32, self.screen.width, self.screen.height.saturating_sub(foot))
    }

    /// The menu's search line (ui-polish-1): above its entries.
    pub fn menu_search(&self) -> Rect {
        Rect::new(MENU_X, self.panel_foot() as i32, self.menu_width(), MENU_SEARCH)
    }

    /// Everything the open menu covers: its search line, its entries and
    /// the room under them.
    pub fn menu_area(&self) -> Rect {
        Rect::new(MENU_X, self.panel_foot() as i32, self.menu_width(), MENU_SEARCH + self.menu_rows() as u32 * MENU_ENTRY_HEIGHT + MENU_FOOT)
    }

    /// Opens or closes the menu (K119): what the window manager decided,
    /// or a key (Ctrl+Escape, K127). Where it is to be drawn again.
    pub fn set_menu(&mut self, open: bool) -> Response {
        let mut response = Response::default();
        let open = open && self.menu_entries > 0;
        if open != self.menu_open {
            self.menu_open = open;
            response.damage.add(self.menu_area());
            response.damage.add(self.menu_button());
            response.menu = Some(open);
        }
        response
    }

    /// The maximise box pressed (K119): a window that is not maximised
    /// fills the screen below the panel - its frame moved to the panel's
    /// foot at the left edge, its program asked for that size; one that
    /// is goes back. `moved` and `resize` in the response say both;
    /// `set_size` takes the size when the program answers.
    pub fn toggle_maximise(&mut self, id: Id) -> Response {
        let mut response = Response::default();
        let top = self.panel_foot() as i32;
        let (room_width, room_height) = (
            self.screen.width - 2 * BORDER,
            self.screen.height.saturating_sub(self.panel_foot() + TITLE_HEIGHT + 2 * BORDER),
        );
        let Some(index) = self.index(id) else { return response };
        let window = self.windows[index].as_mut().expect("inside the count");
        let frame = window.frame();
        let (x, y, width, height) = match window.maximised.take() {
            Some(before) => before,
            None => {
                window.maximised = Some((frame.x, frame.y, window.content.width, window.content.height));
                (0, top, room_width, room_height)
            }
        };
        self.move_window(id, x, y, &mut response);
        if let Some(window) = self.window(id) {
            let frame = window.frame();
            response.moved = Some((id, frame.x, frame.y));
            if (window.content.width, window.content.height) != (width, height) {
                response.resize = Some((id, width, height));
            }
        }
        response
    }

    /// The window after the focused one, by number, round to the first
    /// (Alt+Tab, K127) - minimised ones too: it is brought back.
    pub fn next_window(&self) -> Option<Id> {
        // This desktop's (K233): the others' are a desktop switch away.
        let mut ids: alloc::vec::Vec<Id> = self.stack().filter(|window| !window.away).map(|window| window.id).collect();
        ids.sort_unstable();
        let after = self.focus.and_then(|focus| ids.iter().position(|&id| id == focus)).map_or(0, |at| at + 1);
        ids.get(after % ids.len().max(1)).copied()
    }

    /// The task bar (K40): the panel's height (ui-polish-1), right of the
    /// start button.
    pub fn task_bar(&self) -> Rect {
        let band = crate::terminal::band_end(self.screen.height);
        let x = START_WIDTH + TASK_GAP;
        let power = if self.power_shown { POWER_WIDTH + TASK_GAP } else { 0 };
        let latches = if self.latches_shown { LATCH_WIDTH + TASK_GAP } else { 0 };
        Rect::new(x as i32, 0, self.screen.width.saturating_sub(x + TASK_GAP + CLOCK_WIDTH + power + latches), band)
    }

    /// The clock (K119): at the band's right end, right of the task bar
    /// (and of the power indicator, when there is one).
    pub fn clock(&self) -> Rect {
        let bar = self.task_bar();
        let power = if self.power_shown { POWER_WIDTH + TASK_GAP } else { 0 };
        let latches = if self.latches_shown { LATCH_WIDTH + TASK_GAP } else { 0 };
        Rect::new(bar.x + (bar.width + TASK_GAP + latches + power) as i32, bar.y, CLOCK_WIDTH, bar.height)
    }

    /// The power indicator (K159): between the task bar and the clock,
    /// once `set_power_shown` gave it room; None otherwise.
    pub fn power(&self) -> Option<Rect> {
        let bar = self.task_bar();
        let latches = if self.latches_shown { LATCH_WIDTH + TASK_GAP } else { 0 };
        self.power_shown.then(|| Rect::new(bar.x + (bar.width + TASK_GAP + latches) as i32, bar.y, POWER_WIDTH, bar.height))
    }

    /// The sticky keys indicator (K127, m8-small-1): right of the task
    /// bar, left of the power indicator and the clock, once
    /// `set_latches_shown` gave it room; None otherwise.
    pub fn latches(&self) -> Option<Rect> {
        let bar = self.task_bar();
        self.latches_shown.then(|| Rect::new(bar.x + (bar.width + TASK_GAP) as i32, bar.y, LATCH_WIDTH, bar.height))
    }

    /// Gives the sticky keys indicator room in the panel, or takes it
    /// away: whether that changed (then the task bar, its buttons, the
    /// power indicator and the clock have moved).
    pub fn set_latches_shown(&mut self, shown: bool) -> bool {
        let changed = self.latches_shown != shown;
        self.latches_shown = shown;
        changed
    }

    /// Gives the power indicator room in the panel, or takes it away:
    /// whether that changed (then the task bar, its buttons and the clock
    /// have moved, and the band is to be drawn again).
    pub fn set_power_shown(&mut self, shown: bool) -> bool {
        let changed = self.power_shown != shown;
        self.power_shown = shown;
        changed
    }

    /// The task bar's buttons: this desktop's windows', in the order they
    /// opened (their numbers), as wide as TASK_WIDTH or as fit - and, when
    /// even TASK_MIN-wide buttons would not all fit (many-windows-1), only
    /// as many as do, the focused window's always among them.
    pub fn tasks(&self) -> impl Iterator<Item = (Id, Rect)> + '_ {
        let layout = self.task_layout();
        (0..layout.shown).map(move |n| (layout.ids[n], layout.button(n)))
    }

    /// The task bar's last place when not every window has a button
    /// (many-windows-1): its rect, and how many windows have no button.
    /// A press on it opens the list of them (many-windows-2).
    pub fn task_overflow(&self) -> Option<(Rect, usize)> {
        let layout = self.task_layout();
        let hidden = layout.count - layout.shown;
        (hidden > 0).then(|| (layout.button(layout.shown), hidden))
    }

    /// The windows with no button in the task bar (many-windows-1), by
    /// number: none while every window has one.
    pub fn task_hidden(&self) -> impl Iterator<Item = Id> + '_ {
        let layout = self.task_layout();
        (layout.shown..layout.count).map(move |n| layout.ids[n])
    }

    /// Whether the list behind "+N" is open (many-windows-2): opened by a
    /// press on "+N", and only while some window has no button.
    pub fn task_list_open(&self) -> bool {
        self.task_list && self.task_overflow().is_some()
    }

    /// How many rows each of the list's columns has, how many columns,
    /// and its top-left corner. The rows under the panel that fit, one
    /// under the other; past them another column, to the left, as many as
    /// the screen's width takes - no scrolling, so that the manager's copy
    /// and the server's agree on where every row is without being told.
    /// Rows past even that are reached by Alt+Tab.
    fn task_list_shape(&self) -> (usize, usize, i32, i32) {
        let Some((button, hidden)) = self.task_overflow().filter(|_| self.task_list) else { return (0, 0, 0, 0) };
        let top = self.panel_foot();
        let rows = ((self.screen.height.saturating_sub(top) / TASK_LIST_ROW) as usize).clamp(1, hidden);
        let most = ((self.screen.width / TASK_LIST_WIDTH) as usize).max(1);
        let columns = hidden.div_ceil(rows).min(most);
        // Its right edge at "+N"'s, kept on the screen.
        let right = (button.x + button.width as i32).max((columns as u32 * TASK_LIST_WIDTH) as i32);
        let left = (right - (columns as u32 * TASK_LIST_WIDTH) as i32).max(0);
        (rows, columns, left, top as i32)
    }

    /// The open list's rows (many-windows-2): each window with no button,
    /// by number, and where its row is - down the first column, then the
    /// next. Nothing while it is closed.
    pub fn task_list(&self) -> impl Iterator<Item = (Id, Rect)> + '_ {
        let (rows, columns, left, top) = self.task_list_shape();
        self.task_hidden().take(rows * columns).enumerate().map(move |(n, id)| {
            let (column, row) = (n / rows, n % rows);
            (id, Rect::new(left + (column as u32 * TASK_LIST_WIDTH) as i32, top + (row as u32 * TASK_LIST_ROW) as i32, TASK_LIST_WIDTH, TASK_LIST_ROW))
        })
    }

    /// Everything the open list covers (empty while it is closed).
    pub fn task_list_area(&self) -> Rect {
        let (rows, columns, left, top) = self.task_list_shape();
        Rect::new(left, top, columns as u32 * TASK_LIST_WIDTH, rows as u32 * TASK_LIST_ROW)
    }

    /// Opens or closes the list behind "+N" (many-windows-2): what the
    /// window manager decided. Opened, its first row is the chosen one.
    /// Where it is to be drawn again.
    pub fn set_task_list(&mut self, open: bool) -> Response {
        let mut response = Response::default();
        let open = open && self.task_overflow().is_some();
        if open != self.task_list_open() {
            response.damage.add(self.task_list_area());
            self.task_list = open;
            self.task_pick = 0;
            response.damage.add(self.task_list_area());
            if let Some((button, _)) = self.task_overflow() {
                response.damage.add(button);
            }
            response.task_list = Some(open);
        }
        self.task_list = open;
        response
    }

    /// The list closed because what it shows changed (a window opened or
    /// closed, the desktop switched, the focus moved from outside):
    /// where it was, to draw again. Done the same in the manager's copy
    /// and the server's, so neither is told.
    fn drop_task_list(&mut self) -> Option<Rect> {
        let area = self.task_list_open().then(|| self.task_list_area());
        self.task_list = false;
        self.task_pick = 0;
        area
    }

    /// The list's chosen row's window (the server's keys, many-windows-2):
    /// the row kept inside the list as it is now.
    pub fn task_list_chosen(&self) -> Option<Id> {
        let count = self.task_list().count();
        self.task_list().nth(self.task_pick.min(count.checked_sub(1)?)).map(|(id, _)| id)
    }

    /// Moves the chosen row by `by` (Up -1, Down 1; Left and Right a
    /// column's rows), round. True if the list is open, to draw again.
    pub fn task_list_step(&mut self, by: isize) -> bool {
        let count = self.task_list().count();
        if count == 0 {
            return false;
        }
        let at = self.task_pick.min(count - 1) as isize;
        self.task_pick = (at + by).rem_euclid(count as isize) as usize;
        true
    }

    /// The list's rows per column: Left and Right step by it.
    pub fn task_list_rows(&self) -> usize {
        self.task_list_shape().0
    }

    /// A window chosen from the open list (many-windows-2) - a press on
    /// its row, or Enter on it at the server: the list closed, and the
    /// window brought forward as its button would - back if put away,
    /// else raised, with the focus. Nothing if the list is closed or
    /// does not show it (it changed under the choice).
    pub fn task_list_pick(&mut self, id: Id) -> Response {
        if !self.task_list().any(|(shown, _)| shown == id) {
            return Response::default();
        }
        let closed = self.set_task_list(false);
        let mut response = self.bring_forward(id);
        response.damage.extend(closed.damage.rects().iter().copied());
        response.task_list = closed.task_list;
        response
    }

    /// Back if it was put away, else on top with the focus - never put
    /// away, as a press on its button would a focused window on top.
    fn bring_forward(&mut self, id: Id) -> Response {
        if self.window(id).is_some_and(|window| window.minimised) {
            return self.restore(id);
        }
        let mut response = Response::default();
        self.raise(id, &mut response);
        self.give_focus(id, &mut response);
        response
    }

    /// Where the task bar's buttons go: this desktop's windows by number,
    /// the ones with buttons first.
    fn task_layout(&self) -> TaskLayout {
        let bar = self.task_bar();
        // This desktop's windows (K233).
        let mut ids = [0 as Id; WINDOWS_MAX];
        let mut count = 0;
        // Not dialogs (k233-popup-1): they come with their parent.
        for window in self.stack().filter(|window| !window.away && window.parent.is_none()) {
            ids[count] = window.id;
            count += 1;
        }
        ids[..count].sort_unstable();
        let n = count as u32;
        // The gaps narrow as the buttons grow many: 32 windows' gaps of
        // TASK_GAP would take most of the bar (248 of a 1024 screen's
        // ~600 pixels), leaving buttons a few pixels wide.
        let gap = if n == 0 { TASK_GAP } else { TASK_GAP.min(bar.width / (4 * n)) };
        let width = if n == 0 { 0 } else { TASK_WIDTH.min(bar.width.saturating_sub(gap * (n - 1)) / n) };
        if width >= TASK_MIN || n == 0 {
            return TaskLayout { ids, count, shown: count, bar, width, gap };
        }
        // Too many (many-windows-1): places TASK_MIN wide or more, the
        // last for "+N". At least that one, on a bar too narrow even for
        // two.
        let gap = TASK_GAP;
        let places = ((bar.width + gap) / (TASK_MIN + gap)).max(1);
        let width = bar.width.saturating_sub(gap * (places - 1)) / places;
        let shown = places as usize - 1;
        // The focused window keeps a button - in the last place before
        // "+N", if it is not among the first; the one it replaces goes
        // to the hidden ones, which stay in number order.
        if let Some(at) = self.focus.and_then(|focus| ids[..count].iter().position(|&id| id == focus)) {
            if shown > 0 && at >= shown {
                ids[shown - 1..=at].rotate_right(1);
            }
        }
        if shown < count {
            ids[shown..count].sort_unstable();
        }
        TaskLayout { ids, count, shown, bar, width, gap }
    }

    /// A window's content is now `width` x `height` (K40): its program
    /// answered a resize. Its corner stays where it is; what it covered
    /// and covers is drawn again.
    pub fn set_size(&mut self, id: Id, width: u32, height: u32) -> Response {
        let mut response = Response::default();
        let Some(index) = self.index(id) else { return response };
        let window = self.windows[index].as_mut().expect("inside the count");
        if (window.content.width, window.content.height) == (width, height) || width == 0 || height == 0 {
            return response;
        }
        response.damage.add(window.outer());
        window.content = Rect::new(window.content.x, window.content.y, width, height);
        response.damage.add(window.outer());
        response
    }

    /// Puts a window away (K40): not drawn, not under the pointer; the
    /// focus, if it had it, to the top window left - or kept, if there is
    /// none (the keys go on to it; nothing else could take them).
    pub fn minimise(&mut self, id: Id) -> Response {
        let mut response = Response::default();
        // A dialog goes with the window it belongs to (k233-popup-1): it
        // has no task bar button to come back by on its own.
        let id = self.top_of(id);
        let Some(index) = self.index(id) else { return response };
        let window = self.windows[index].as_mut().expect("inside the count");
        if window.minimised {
            return response;
        }
        window.minimised = true;
        let frame = window.frame();
        response.damage.add(with_shadow(frame));
        response.damage.add(self.task_bar());
        response.minimised = Some(id);
        // Its dialogs with it (k233-popup-1).
        let dialogs = self.dialogs_of(id);
        for &dialog in &dialogs {
            if let Some(window) = self.index(dialog).and_then(|at| self.windows[at].as_mut()) {
                window.minimised = true;
                response.damage.add(window.outer());
            }
        }
        if self.drag.is_some_and(|drag| drag.id == id) {
            self.drag = None;
        }
        if self.focus.is_some_and(|focus| focus == id || dialogs.contains(&focus)) {
            if let Some(top) = self.top_shown() {
                self.give_focus(top, &mut response);
            }
        }
        response
    }

    /// Brings a minimised window back (K40): on top, with the focus.
    pub fn restore(&mut self, id: Id) -> Response {
        let mut response = Response::default();
        // A dialog's family comes back whole (k233-popup-1's review): the
        // window it belongs to and all its dialogs, this one on top with
        // the focus.
        let top = self.top_of(id);
        let Some(index) = self.index(top) else { return response };
        let window = self.windows[index].as_mut().expect("inside the count");
        if !window.minimised {
            return response;
        }
        window.minimised = false;
        response.damage.add(window.outer());
        response.damage.add(self.task_bar());
        response.restored = Some(top);
        for dialog in self.dialogs_of(top) {
            if let Some(window) = self.index(dialog).and_then(|at| self.windows[at].as_mut()) {
                window.minimised = false;
                response.damage.add(window.outer());
            }
        }
        self.raise(id, &mut response);
        self.give_focus(id, &mut response);
        response
    }

    /// A new title: the title bar to draw again, if the window exists.
    pub fn set_title(&mut self, id: Id, title: &[u8]) -> Option<Rect> {
        let index = self.index(id)?;
        let window = self.windows[index].as_mut().expect("inside the count");
        window.set_title(title);
        // (Its task bar button too - the caller's to draw, K40.)
        Some(window.title_bar())
    }

    pub fn window(&self, id: Id) -> Option<&Window> {
        self.index(id).and_then(|index| self.windows[index].as_ref())
    }

    /// How many windows the cascade has placed: where the next goes.
    pub fn cascaded(&self) -> u32 {
        self.cascaded as u32
    }

    /// Carries on a cascade another `Desktop` began: a window manager
    /// started again places the next window where the one before it would
    /// have (K40's bug 1: it began again at the first place).
    pub fn set_cascaded(&mut self, cascaded: u32) {
        self.cascaded = (cascaded % 8) as i32;
    }

    /// The windows, bottom first - the order to draw them in.
    pub fn stack(&self) -> impl DoubleEndedIterator<Item = &Window> {
        self.windows[..self.count].iter().flatten()
    }

    pub fn focus(&self) -> Option<Id> {
        self.focus
    }

    pub fn screen(&self) -> Rect {
        self.screen
    }

    /// The desktop's new size (K232: a monitor turned on or off). A
    /// window left wholly outside it is brought back to its edge; the
    /// rest stay where they are.
    pub fn set_screen(&mut self, width: u32, height: u32) {
        self.screen = Rect::new(0, 0, width, height);
        for window in self.windows.iter_mut().flatten() {
            let frame = window.frame();
            if frame.x >= width as i32 {
                window.content.x -= frame.x - (width as i32 - frame.width as i32).max(0);
            }
            if frame.y >= height as i32 {
                window.content.y -= frame.y - (height as i32 - frame.height as i32).max(0);
            }
        }
    }

    /// Whether window `id` is sent every move of the pointer over it
    /// (`Window::motion`), as its program asked.
    /// Sets a window's opacity (K231) to the step nearest `asked`
    /// (`opacity`); whether it changed - what is behind it to be drawn
    /// again.
    pub fn set_opacity(&mut self, id: Id, asked: u8) -> bool {
        let opacity = opacity(asked);
        match self.index(id).and_then(|index| self.windows[index].as_mut()) {
            Some(window) if window.opacity != opacity => {
                window.opacity = opacity;
                true
            }
            _ => false,
        }
    }

    pub fn set_motion(&mut self, id: Id, on: bool) {
        if let Some(index) = self.index(id) {
            if let Some(window) = self.windows[index].as_mut() {
                window.motion = on;
            }
        }
    }

    /// The top window under (x, y), and which part of it.
    pub fn at(&self, x: i32, y: i32) -> Option<(Id, Part)> {
        self.stack().rev().find_map(|window| window.part(x, y).map(|part| (window.id, part)))
    }

    /// The pointer's shape at (x, y) (look-2): Move while a window is
    /// dragged by its title bar, Resize while one is resized or over a
    /// grip, else the arrow. The display asks once a batch.
    pub fn cursor(&self, x: i32, y: i32) -> crate::cursor::Shape {
        use crate::cursor::Shape;
        if self.drag.is_some() {
            Shape::Move
        } else if self.resizing.is_some() || (!self.menu_open && matches!(self.at(x, y), Some((_, Part::Grip)))) {
            Shape::Resize
        } else {
            Shape::Arrow
        }
    }

    /// The pointer is at (x, y), with `buttons` held.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Response {
        let mut response = Response::default();
        let pressed = buttons & !self.buttons;
        let released = self.buttons & !buttons;
        self.buttons = buttons;

        if let Some(drag) = self.drag {
            if buttons & LEFT != 0 {
                self.move_window(drag.id, x - drag.dx, y - drag.dy, &mut response);
            } else {
                self.drag = None;
                // Let go at an edge (K233): snapped, or maximised at the
                // panel's foot - as its maximise box would.
                // In the panel itself: a window's title bar can come no
                // higher than its foot, so only a pointer that went on
                // up asks this - not one let go at a title bar's top.
                let at_top = y < self.panel_foot() as i32;
                if let Some(snap) = self.snap_at(x, y) {
                    return self.snap(drag.id, snap);
                }
                if at_top && self.window(drag.id).is_some_and(|window| window.maximised.is_none()) {
                    response.maximise = Some(drag.id);
                }
                if let Some(window) = self.window(drag.id) {
                    let frame = window.frame();
                    response.moved = Some((drag.id, frame.x, frame.y));
                }
            }
            return response;
        }
        if let Some(id) = self.grab {
            if let Some(window) = self.window(id) {
                response.deliver = Some((id, x - window.content.x, y - window.content.y, buttons));
            }
            if buttons == 0 {
                self.grab = None;
            }
            return response;
        }
        if let Some(resizing) = self.resizing {
            if released & LEFT != 0 {
                self.resizing = None;
                let screen = self.screen;
                let grow = |from: u32, by: i32, least: u32, most: u32| (from as i64 + by as i64).clamp(least as i64, most.max(least) as i64) as u32;
                let width = grow(resizing.width, x - resizing.x, MIN_WIDTH, screen.width - 2 * BORDER);
                let room = screen.height.saturating_sub(self.panel_foot() + TITLE_HEIGHT + 2 * BORDER);
                let height = grow(resizing.height, y - resizing.y, MIN_HEIGHT, room);
                if (width, height) != (resizing.width, resizing.height) && self.index(resizing.id).is_some() {
                    response.resize = Some((resizing.id, width, height));
                }
            }
            return response;
        }
        if let Some(id) = self.closing {
            if released & LEFT != 0 {
                self.closing = None;
                if self.at(x, y) == Some((id, Part::Close)) {
                    response.close = Some(id);
                }
            }
            return response;
        }
        if pressed == 0 {
            // No button held: a move, sent to the window under the
            // pointer if it asked for every move - not while the menu is
            // open over the windows, and not over its frame. (A button
            // held without a press here began outside any window: its
            // moves are nobody's, as before.)
            if buttons == 0 && !self.menu_open && !self.task_list_open() {
                if let Some((id, Part::Content)) = self.at(x, y) {
                    if let Some(window) = self.window(id).filter(|window| window.motion) {
                        response.hover = Some((id, x - window.content.x, y - window.content.y));
                    }
                }
            }
            return response;
        }
        // The list behind "+N" (many-windows-2): open, any press closes it
        // - on a row, having brought that window forward. "+N" too: it
        // opened it.
        if self.task_list_open() {
            let chosen = self.task_list().find(|(_, row)| row.contains(x, y)).map(|(id, _)| id);
            return match chosen.filter(|_| pressed & LEFT != 0) {
                Some(id) => self.task_list_pick(id),
                None => self.set_task_list(false),
            };
        }
        // The menu (K119): open, any press closes it - on an entry,
        // having chosen it - but one on the rest of the menu (its search
        // line, its foot: ui-polish-1), which does nothing. Its button
        // opens it.
        if self.menu_open {
            let chosen = self.menu().find(|(_, entry)| entry.contains(x, y)).map(|(n, _)| n);
            if chosen.is_none() && self.menu_area().contains(x, y) {
                return response;
            }
            response = self.set_menu(false);
            response.launch = chosen.filter(|_| pressed & LEFT != 0);
            return response;
        }
        if pressed & LEFT != 0 && self.menu_button().contains(x, y) && self.at(x, y).is_none() {
            return self.set_menu(true);
        }
        // The task bar (K40), in the band, which no window covers (K125).
        if pressed & LEFT != 0 && self.at(x, y).is_none() {
            // "+N" (many-windows-1): opens the list of the windows with
            // no button (many-windows-2).
            if self.task_overflow().is_some_and(|(button, _)| button.contains(x, y)) {
                return self.set_task_list(true);
            }
            let task = self.tasks().find(|(_, button)| button.contains(x, y)).map(|(id, _)| id);
            if let Some(id) = task {
                let window = *self.window(id).expect("a task is a window");
                if window.minimised {
                    return self.restore(id);
                }
                if self.focus == Some(id) && self.top_shown() == Some(id) {
                    return self.minimise(id);
                }
                self.raise(id, &mut response);
                self.give_focus(id, &mut response);
                return response;
            }
        }
        let Some((id, part)) = self.at(x, y) else { return response };
        if part == Part::Minimise && pressed & LEFT != 0 {
            return self.minimise(id);
        }
        if part == Part::Maximise && pressed & LEFT != 0 {
            self.raise(id, &mut response);
            self.give_focus(id, &mut response);
            response.maximise = Some(id);
            return response;
        }
        self.raise(id, &mut response);
        self.give_focus(id, &mut response);
        let frame = self.window(id).expect("just found").frame();
        match part {
            Part::Grip if pressed & LEFT != 0 => {
                let content = self.window(id).expect("just found").content;
                self.resizing = Some(Resizing { id, x, y, width: content.width, height: content.height });
            }
            Part::Title if pressed & LEFT != 0 => self.drag = Some(Drag { id, dx: x - frame.x, dy: y - frame.y }),
            Part::Close if pressed & LEFT != 0 => self.closing = Some(id),
            Part::Content => {
                let content = self.window(id).expect("just found").content;
                response.deliver = Some((id, x - content.x, y - content.y, buttons));
                self.grab = Some(id);
            }
            _ => {}
        }
        response
    }

    /// Which snap, if any, the pointer at (x, y) asks for when a drag
    /// ends there (K233): at the left or right edge, a half - a quarter
    /// in the edge's top or bottom quarter of the room below the panel.
    pub fn snap_at(&self, x: i32, y: i32) -> Option<Snap> {
        let right = self.screen.x + self.screen.width as i32;
        // A pointer is kept on the screen; one reported off it is not a
        // user's at an edge.
        if x < self.screen.x || x >= right || y < self.screen.y || y >= self.screen.y + self.screen.height as i32 {
            return None;
        }
        let left = x <= self.screen.x + SNAP_EDGE;
        if !left && x < right - SNAP_EDGE {
            return None;
        }
        let top = self.panel_foot() as i32;
        let room = (self.screen.height as i32 - top).max(1);
        let quarter = room / 4;
        Some(match (left, y < top + quarter, y >= top + room - quarter) {
            (true, true, _) => Snap::TopLeft,
            (true, _, true) => Snap::BottomLeft,
            (true, _, _) => Snap::Left,
            (false, true, _) => Snap::TopRight,
            (false, _, true) => Snap::BottomRight,
            (false, _, _) => Snap::Right,
        })
    }

    /// The frame's corner and the content's size a window snapped to
    /// `snap` gets (K233).
    pub fn snap_place(&self, snap: Snap) -> (i32, i32, u32, u32) {
        let top = self.panel_foot();
        let room_height = self.screen.height.saturating_sub(top);
        let half_width = self.screen.width / 2;
        if snap == Snap::Full {
            let content_width = self.screen.width.saturating_sub(2 * BORDER).max(MIN_WIDTH);
            let content_height = room_height.saturating_sub(TITLE_HEIGHT + 2 * BORDER).max(MIN_HEIGHT);
            return (self.screen.x, top as i32, content_width, content_height);
        }
        let (column, height, row) = match snap {
            Snap::Full => unreachable!("above"),
            Snap::Left => (0, room_height, 0),
            Snap::Right => (1, room_height, 0),
            Snap::TopLeft => (0, room_height / 2, 0),
            Snap::TopRight => (1, room_height / 2, 0),
            Snap::BottomLeft => (0, room_height / 2, 1),
            Snap::BottomRight => (1, room_height / 2, 1),
        };
        let x = self.screen.x + (column * half_width) as i32;
        let y = (top + row * (room_height / 2)) as i32;
        // The right half takes the odd pixel of an odd width.
        let width = if column == 1 { self.screen.width - half_width } else { half_width };
        let content_width = width.saturating_sub(2 * BORDER).max(MIN_WIDTH);
        let content_height = height.saturating_sub(TITLE_HEIGHT + 2 * BORDER).max(MIN_HEIGHT);
        (x, y, content_width, content_height)
    }

    /// Whether a window with this frame fills a part of the screen
    /// (look-1): its whole room below the panel, a half or a quarter, as
    /// snapping or the maximise box puts it. The display's own copy of a
    /// window is placed and sized by the window manager's decisions, not
    /// told that it is maximised: this is how it knows - its corners
    /// square (`look::frame_radius`), its going there or back animated.
    pub fn fills(&self, frame: Rect) -> bool {
        let frame_of = |(x, y, width, height): (i32, i32, u32, u32)| Rect::new(x, y, width + 2 * BORDER, height + TITLE_HEIGHT + 2 * BORDER);
        // The maximise box's place: the room from the screen's left edge
        // (`toggle_maximise`), as Full's from the screen's own x.
        let (_, top, width, height) = self.snap_place(Snap::Full);
        frame_of((0, top, width, height)) == frame || Snap::ALL.iter().any(|&snap| frame_of(self.snap_place(snap)) == frame)
    }

    /// Snaps a window (K233): moved to the half or quarter, its program
    /// asked for its size (`resize`, as the maximise box does). Its
    /// place and size before are kept, once: snapping a snapped window
    /// again keeps the first, and its maximise box goes back to them.
    pub fn snap(&mut self, id: Id, snap: Snap) -> Response {
        let mut response = Response::default();
        let (x, y, width, height) = self.snap_place(snap);
        let Some(index) = self.index(id) else { return response };
        let window = self.windows[index].as_mut().expect("inside the count");
        let frame = window.frame();
        if window.maximised.is_none() {
            window.maximised = Some((frame.x, frame.y, window.content.width, window.content.height));
        }
        self.move_window(id, x, y, &mut response);
        if let Some(window) = self.window(id) {
            let frame = window.frame();
            response.moved = Some((id, frame.x, frame.y));
            if (window.content.width, window.content.height) != (width, height) {
                response.resize = Some((id, width, height));
            }
        }
        response
    }

    /// The current virtual desktop (K233).
    pub fn desk(&self) -> u8 {
        self.desk
    }

    /// Switches to virtual desktop `to` (K233; past the last, nothing):
    /// the screen below the panel and the task bar drawn again, the
    /// focus to the top window there - or to none, its program told.
    pub fn switch_desk(&mut self, to: u8) -> Response {
        let mut response = Response::default();
        if to >= DESKS || to == self.desk {
            return response;
        }
        self.desk = to;
        // Nor the list behind "+N" (many-windows-2).
        response.damage.extend(self.drop_task_list());
        // A drag or a grab does not cross desktops.
        self.drag = None;
        self.grab = None;
        self.resizing = None;
        self.closing = None;
        for window in self.windows[..self.count].iter_mut().flatten() {
            window.away = window.desk != to;
        }
        let top = self.panel_foot();
        response.damage.add(Rect::new(self.screen.x, top as i32, self.screen.width, self.screen.height.saturating_sub(top)));
        response.damage.add(self.task_bar());
        match self.top_shown() {
            Some(id) => self.give_focus(id, &mut response),
            None => {
                response.blurred = self.focus.take();
            }
        }
        response
    }

    /// Moves a window to virtual desktop `to` (K233): gone from this
    /// one's screen and task bar if `to` is another; the focus, if it
    /// had it, to the top window left.
    pub fn send_to_desk(&mut self, id: Id, to: u8) -> Response {
        let mut response = Response::default();
        let current = self.desk;
        // A dialog goes with its whole family (k233-popup-1's review).
        let id = self.top_of(id);
        let Some(index) = self.index(id) else { return response };
        // The list behind "+N" closes (many-windows-2): this desktop's
        // windows change.
        response.damage.extend(self.drop_task_list());
        let window = self.windows[index].as_mut().expect("inside the count");
        if to >= DESKS || window.desk == to {
            return response;
        }
        window.desk = to;
        window.away = to != current;
        let frame = window.frame();
        response.damage.add(with_shadow(frame));
        response.damage.add(self.task_bar());
        // Its dialogs with it (k233-popup-1).
        let dialogs = self.dialogs_of(id);
        for &dialog in &dialogs {
            if let Some(window) = self.index(dialog).and_then(|at| self.windows[at].as_mut()) {
                window.desk = to;
                window.away = to != current;
                response.damage.add(window.outer());
            }
        }
        if self.drag.is_some_and(|drag| drag.id == id) {
            self.drag = None;
        }
        if self.focus.is_some_and(|focus| focus == id || dialogs.contains(&focus)) && to != current {
            match self.top_shown() {
                Some(top) => self.give_focus(top, &mut response),
                None => response.blurred = self.focus.take(),
            }
        }
        response
    }

    fn index(&self, id: Id) -> Option<usize> {
        self.windows[..self.count].iter().position(|window| window.is_some_and(|w| w.id == id))
    }

    /// Puts a window on top: all of it is drawn again (what covered it
    /// is now under it).
    fn raise(&mut self, id: Id, response: &mut Response) {
        // A family together (k233-popup-1): the window its dialogs
        // belong to, its other dialogs in their order, then this one and
        // its own dialogs above them - so a dialog is never under its
        // parent, and the manager's copy, told to raise whatever ended on
        // top, comes to the same order.
        let top = self.top_of(id);
        self.raise_one(top, response);
        for dialog in self.dialogs_of(top) {
            if dialog != id && !self.descends(dialog, id) {
                self.raise_one(dialog, response);
            }
        }
        if id != top {
            self.raise_one(id, response);
        }
        for dialog in self.dialogs_of(id) {
            self.raise_one(dialog, response);
        }
    }

    /// The dialogs of `id`, and theirs, bottom first (k233-popup-1).
    fn dialogs_of(&self, id: Id) -> alloc::vec::Vec<Id> {
        self.stack().filter(|window| window.id != id && self.descends(window.id, id)).map(|window| window.id).collect()
    }

    /// Whether `id` is a dialog of `ancestor`, or of one of its dialogs.
    fn descends(&self, id: Id, ancestor: Id) -> bool {
        let mut at = id;
        for _ in 0..=crate::popup::DEPTH_MAX {
            match self.window(at).and_then(|window| window.parent) {
                Some(parent) if parent == ancestor => return true,
                Some(parent) => at = parent,
                None => return false,
            }
        }
        false
    }

    /// The window `id` is a dialog of, at the bottom of its parents -
    /// itself if it is none's (k233-popup-1).
    pub fn top_of(&self, id: Id) -> Id {
        let mut at = id;
        for _ in 0..=crate::popup::DEPTH_MAX {
            match self.window(at).and_then(|window| window.parent) {
                Some(parent) => at = parent,
                None => break,
            }
        }
        at
    }

    /// Makes `id` a dialog of `parent` (k233-popup-1) - its place in the
    /// stack as it was: `bring_to_top(id)` brings the family up. False - nothing changed - if either is not a window, it would be
    /// its own, or the dialogs would nest past `popup::DEPTH_MAX`.
    pub fn set_parent(&mut self, id: Id, parent: Id) -> bool {
        if id == parent || self.index(parent).is_none() || self.descends(parent, id) {
            return false;
        }
        let mut depth = 1;
        let mut at = parent;
        while let Some(up) = self.window(at).and_then(|window| window.parent) {
            depth += 1;
            at = up;
            if depth > crate::popup::DEPTH_MAX {
                return false;
            }
        }
        let Some(index) = self.index(id) else { return false };
        if let Some(window) = self.windows[index].as_mut() {
            window.parent = Some(parent);
        }
        true
    }

    /// Whether window `id` may take a new dialog (k233-popup-1's review):
    /// shown on this desk - not minimised, not away - so the dialog is
    /// never born apart from its family.
    pub fn may_take_dialog(&self, id: Id) -> bool {
        self.window(id).is_some_and(|window| !window.hidden())
    }

    /// Puts one window on top.
    fn raise_one(&mut self, id: Id, response: &mut Response) {
        let Some(index) = self.index(id) else { return };
        if index + 1 == self.count {
            return;
        }
        let window = self.windows[index];
        self.windows.copy_within(index + 1..self.count, index);
        self.windows[self.count - 1] = window;
        if let Some(window) = window {
            response.damage.add(window.outer());
        }
    }

    /// Gives a window the focus: both frames change colour - the title
    /// bar, and the edge round the content - and both shadows their
    /// darkness (look-1: `compose::shadow_darkest`). Each window's frame
    /// and shadow drawn again (`with_shadow`; its content is copied, not
    /// asked of the program): `Damage` would join the edges' thin strips
    /// into that anyway, and a focus change mostly comes with a raise,
    /// which draws the window whole.
    fn give_focus(&mut self, id: Id, response: &mut Response) {
        if self.focus == Some(id) {
            return;
        }
        let from = self.focus;
        if let Some(old) = from.and_then(|old| self.window(old)).filter(|window| !window.hidden()) {
            response.damage.add(with_shadow(old.frame()));
        }
        if let Some(new) = self.window(id).filter(|window| !window.hidden()) {
            response.damage.add(with_shadow(new.frame()));
        }
        // The task bar shows which window has the focus (K40).
        response.damage.add(self.task_bar());
        self.focus = Some(id);
        response.focus = Some((from, id));
    }

    /// Moves a window's frame to (x, y) - kept where its title bar can
    /// still be reached - drawing where it was and where it is.
    fn move_window(&mut self, id: Id, x: i32, y: i32, response: &mut Response) {
        let screen = self.screen;
        let top = self.panel_foot();
        let Some(index) = self.index(id) else { return };
        let window = self.windows[index].as_mut().expect("inside the count");
        let frame = window.frame();
        let keep = KEEP_VISIBLE.min(frame.width) as i32;
        let x = x.clamp(keep - frame.width as i32, screen.width as i32 - keep);
        // Below the panel (K125): the system's controls stay in sight.
        let y = y.clamp(top as i32, screen.height as i32 - (TITLE_HEIGHT + BORDER) as i32);
        let (dx, dy) = (x - frame.x, y - frame.y);
        if (dx, dy) == (0, 0) {
            return;
        }
        window.content = window.content.offset(dx, dy);
        response.damage.add(with_shadow(frame));
        response.damage.add(window.outer());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop() -> Desktop {
        Desktop::new(1024, 768)
    }

    /// The 1024x768 screen of the gui test (K40): the terminal (1) and
    /// counter (2).
    fn terminal_and_counter() -> (Desktop, Id, Id) {
        let mut d = desktop();
        let (terminal, _) = d.open(b"terminal", 984, 632, false, Some((19, 80))).unwrap();
        let (counter, _) = d.open(b"counter", 240, 110, true, None).unwrap();
        (d, terminal, counter)
    }

    /// k233-popup-1: a dialog of counter's - opened on top, then kept
    /// just above counter however counter comes forward; no task bar
    /// button of its own; put away, brought back and carried to another
    /// desk with it.
    #[test]
    fn a_dialog_stays_above_its_parent_and_goes_where_it_goes() {
        let (mut d, terminal, counter) = terminal_and_counter();
        let (dialog, _) = d.open(b"dialog", 100, 50, true, Some((300, 300))).unwrap();
        assert!(d.set_parent(dialog, counter));
        assert_eq!(d.window(dialog).unwrap().parent, Some(counter));
        let order = |d: &Desktop| d.stack().map(|w| w.id).collect::<alloc::vec::Vec<_>>();
        assert_eq!(order(&d), [terminal, counter, dialog]);
        // The terminal clicked: on top; then counter's button: counter
        // and its dialog over it.
        d.focus_on(terminal);
        d.bring_to_top(terminal);
        assert_eq!(order(&d), [counter, dialog, terminal]);
        d.bring_to_top(counter);
        assert_eq!(order(&d), [terminal, counter, dialog]);
        // Two buttons, none the dialog's.
        assert_eq!(d.tasks().map(|(id, _)| id).collect::<alloc::vec::Vec<_>>(), [terminal, counter]);
        // Put away with counter - asked of the dialog too, it is counter
        // that goes (it has no button to come back by).
        d.focus_on(dialog);
        let put = d.minimise(dialog);
        assert_eq!(put.minimised, Some(counter));
        assert!(d.window(counter).unwrap().minimised && d.window(dialog).unwrap().minimised);
        assert_eq!(d.focus(), Some(terminal), "the focus left the dialog put away");
        assert_eq!(put.focus, Some((Some(dialog), terminal)));
        let back = d.restore(counter);
        assert!(!d.window(dialog).unwrap().minimised);
        assert_eq!(back.restored, Some(counter));
        assert_eq!(order(&d), [terminal, counter, dialog]);
        // To desk 2 with counter.
        d.focus_on(dialog);
        let sent = d.send_to_desk(counter, 1);
        assert_eq!((d.window(dialog).unwrap().desk, d.window(dialog).unwrap().away), (1, true));
        assert_eq!(sent.focus, Some((Some(dialog), terminal)));
        // Two dialogs: the lower one brought forward goes over its
        // sister, the family over the terminal.
        d.send_to_desk(counter, 0);
        let (second, _) = d.open(b"second", 100, 50, true, Some((320, 320))).unwrap();
        assert!(d.set_parent(second, counter));
        d.bring_to_top(terminal);
        assert_eq!(order(&d), [counter, dialog, second, terminal]);
        d.bring_to_top(dialog);
        assert_eq!(order(&d), [terminal, counter, second, dialog]);
        // Closed: counter's going leaves the dialog a window as any
        // other (the display ends it).
        d.close(counter);
        assert!(d.window(dialog).is_some());
    }

    /// k233-popup-1's review: asked of a dialog, restore and the move to
    /// another desk take its whole family (Alt+Tab lands on the dialog).
    #[test]
    fn a_dialog_restored_or_sent_away_takes_its_family() {
        let (mut d, terminal, counter) = terminal_and_counter();
        let (dialog, _) = d.open(b"dialog", 100, 50, true, Some((300, 300))).unwrap();
        assert!(d.set_parent(dialog, counter));
        let order = |d: &Desktop| d.stack().map(|w| w.id).collect::<alloc::vec::Vec<_>>();
        d.minimise(counter);
        let back = d.restore(dialog);
        assert_eq!(back.restored, Some(counter));
        assert!(!d.window(counter).unwrap().minimised && !d.window(dialog).unwrap().minimised);
        assert_eq!(order(&d), [terminal, counter, dialog]);
        assert_eq!(d.focus(), Some(dialog));
        d.send_to_desk(dialog, 1);
        for id in [counter, dialog] {
            let window = d.window(id).unwrap();
            assert_eq!((window.desk, window.away), (1, true), "window {id}");
        }
        assert_eq!(d.focus(), Some(terminal));
    }

    /// k233-popup-1's review: a dialog is never born to a window put
    /// away or on another desk.
    #[test]
    fn only_a_shown_window_takes_a_new_dialog() {
        let (mut d, terminal, counter) = terminal_and_counter();
        assert!(d.may_take_dialog(counter) && d.may_take_dialog(terminal));
        assert!(!d.may_take_dialog(99));
        d.minimise(counter);
        assert!(!d.may_take_dialog(counter));
        d.restore(counter);
        assert!(d.may_take_dialog(counter));
        d.send_to_desk(counter, 2);
        assert!(!d.may_take_dialog(counter));
    }

    #[test]
    fn a_dialog_cannot_be_its_own_or_nest_too_deep() {
        let (mut d, terminal, counter) = terminal_and_counter();
        assert!(!d.set_parent(counter, counter));
        assert!(!d.set_parent(counter, 99));
        assert!(!d.set_parent(99, counter));
        assert!(d.set_parent(counter, terminal));
        assert!(!d.set_parent(terminal, counter), "round");
        assert_eq!(d.top_of(counter), terminal);
        let mut parent = counter;
        for n in 2..=crate::popup::DEPTH_MAX {
            let (dialog, _) = d.open(b"d", 50, 50, true, None).unwrap();
            assert!(d.set_parent(dialog, parent), "depth {n}");
            parent = dialog;
        }
        let (deep, _) = d.open(b"d", 50, 50, true, None).unwrap();
        assert!(!d.set_parent(deep, parent), "past DEPTH_MAX");
        assert_eq!(d.top_of(parent), terminal);
    }

    /// K159: the power indicator - its text from what the power service
    /// tells, and its place: between the task bar and the clock, the
    /// clock where it was, the task bar shorter; and gone again.
    #[test]
    fn the_power_indicator_shows_the_charge_and_source_left_of_the_clock() {
        let text = |p: &Power| p.text().map(|(digits, n, label)| (String::from_utf8(digits[..n].to_vec()).unwrap(), label));
        let mut p = Power::default();
        assert!(!p.shown() && p.text().is_none(), "shown before a charge was told");
        // The source alone (power tells it first): still nothing to show.
        assert!(p.apply(PowerEvent::Source(false)));
        assert!(!p.shown());
        assert!(p.apply(PowerEvent::Charge(87)));
        assert_eq!(text(&p), Some((String::from("87%"), &b"AC"[..])));
        assert!(!p.apply(PowerEvent::Charge(87)), "the same charge again is no change");
        assert!(p.apply(PowerEvent::Source(true)));
        assert_eq!(text(&p), Some((String::from("87%"), &b""[..])), "on the battery: the battery drawn says it");
        // At power's low level on the battery: LOW; on the mains: AC.
        p.apply(PowerEvent::Charge(u32::from(POWER_LOW)));
        assert_eq!(text(&p), Some((String::from("10%"), &b"LOW"[..])));
        p.apply(PowerEvent::Charge(5));
        assert_eq!(text(&p), Some((String::from("5%"), &b"LOW"[..])));
        p.apply(PowerEvent::Source(false));
        assert_eq!(text(&p), Some((String::from("5%"), &b"AC"[..])));
        p.apply(PowerEvent::Charge(11));
        p.apply(PowerEvent::Source(true));
        assert_eq!(text(&p), Some((String::from("11%"), &b""[..])));
        // Full, and past full (a battery that says 101): 100%.
        p.apply(PowerEvent::Charge(100));
        assert_eq!(text(&p).unwrap().0, "100%");
        p.apply(PowerEvent::Charge(250));
        assert_eq!(text(&p).unwrap().0, "100%");
        p.apply(PowerEvent::Charge(0));
        assert_eq!(text(&p).unwrap().0, "0%");
        // A charge before any source: no label.
        let mut q = Power::default();
        q.apply(PowerEvent::Charge(42));
        assert_eq!(text(&q), Some((String::from("42%"), &b""[..])));

        // The place: the clock stays at the band's right end.
        let mut d = Desktop::new(1024, 768);
        let (bar, clock) = (d.task_bar(), d.clock());
        assert!(d.set_power_shown(true));
        assert!(!d.set_power_shown(true), "shown twice is no change");
        let power = d.power().expect("no room for the indicator");
        assert_eq!(d.clock(), clock, "the clock moved");
        assert_eq!(d.task_bar().width, bar.width - POWER_WIDTH - TASK_GAP, "the task bar did not make room");
        assert_eq!(power, Rect::new(bar.x + (bar.width - POWER_WIDTH) as i32, bar.y, POWER_WIDTH, bar.height));
        // Between the two, a gap each side, no overlap.
        let bar = d.task_bar();
        assert_eq!(power.x, bar.x + (bar.width + TASK_GAP) as i32);
        assert_eq!(d.clock().x, power.x + (POWER_WIDTH + TASK_GAP) as i32);
        assert!(d.set_power_shown(false));
        assert_eq!((d.task_bar(), d.clock(), d.power()), (Rect::new(140, 0, 776, 40), clock, None), "not as before once hidden");
    }

    /// power-watch-1: charging, on the mains, on the battery - from the
    /// source and EVENT_CHARGING together; how much of the battery drawn
    /// is filled; the words said and logged.
    #[test]
    fn the_power_indicator_tells_charging_from_the_mains_and_the_battery() {
        let mut p = Power::default();
        assert_eq!(p.supply(), Supply::Unknown);
        assert!(p.apply(PowerEvent::Charging(true)));
        assert_eq!(p.supply(), Supply::Unknown, "charging, but no source told");
        p.apply(PowerEvent::Source(false));
        assert_eq!(p.supply(), Supply::Charging);
        assert!(!p.apply(PowerEvent::Charging(true)), "told again: no change");
        assert!(p.apply(PowerEvent::Charging(false)));
        assert_eq!(p.supply(), Supply::Mains, "full, or held at a limit");
        p.apply(PowerEvent::Charging(true));
        p.apply(PowerEvent::Source(true));
        assert_eq!(p.supply(), Supply::Battery, "the source wins over a stale charging");
        let mut q = Power::default();
        q.apply(PowerEvent::Source(false));
        q.apply(PowerEvent::Charge(60));
        assert_eq!(q.supply(), Supply::Mains, "a power service that never tells charging: on mains");
        assert_eq!(q.text().unwrap().2, b"AC");
        q.apply(PowerEvent::Charging(true));
        assert_eq!(q.text().unwrap().2, b"AC", "charging is the bolt, the label stays AC");
        assert_eq!(q.describe().as_deref(), Some("60%, charging"));
        q.apply(PowerEvent::Charging(false));
        assert_eq!(q.describe().as_deref(), Some("60%, on mains"));
        q.apply(PowerEvent::Source(true));
        assert_eq!(q.describe().as_deref(), Some("60%, on battery"));
        assert_eq!(Power::default().describe(), None);
        let mut r = Power::default();
        r.apply(PowerEvent::Charge(42));
        assert_eq!(r.describe().as_deref(), Some("42%"));

        // The fill, of an inside 18 pixels wide.
        let at = |charge: u32| {
            let mut p = Power::default();
            p.apply(PowerEvent::Charge(charge));
            p.filled(18)
        };
        assert_eq!(Power::default().filled(18), 0, "no charge told: empty");
        assert_eq!((at(0), at(1), at(5), at(50), at(94), at(95), at(97), at(98), at(100), at(250)), (0, 1, 1, 9, 17, 17, 17, 18, 18, 18));
    }

    /// power-watch-1: the low battery warned of once - at POWER_LOW on
    /// the battery, not above it, not on the mains; again only after it
    /// was above, or plugged in.
    #[test]
    fn the_low_battery_is_warned_of_once() {
        let mut p = Power::default();
        p.apply(PowerEvent::Charge(9));
        assert_eq!(p.warning(), None, "no source told: not known to be on the battery");
        p.apply(PowerEvent::Source(false));
        assert_eq!(p.warning(), None, "on the mains: no warning");
        p.apply(PowerEvent::Source(true));
        assert_eq!(p.warning().as_deref(), Some("Battery low: 9% left. Plug in the charger."));
        assert_eq!(p.warning(), None, "once");
        p.apply(PowerEvent::Charge(5));
        assert_eq!(p.warning(), None, "lower still: still once");
        assert!(p.low());
        // Plugged in, then out again while low: warned again.
        p.apply(PowerEvent::Source(false));
        assert!(!p.low());
        assert_eq!(p.warning(), None);
        p.apply(PowerEvent::Source(true));
        assert_eq!(p.warning().as_deref(), Some("Battery low: 5% left. Plug in the charger."));
        // Above the level (charged elsewhere, a new battery), then down.
        p.apply(PowerEvent::Charge(11));
        assert!(!p.low());
        assert_eq!(p.warning(), None);
        p.apply(PowerEvent::Charge(u32::from(POWER_LOW)));
        assert!(p.low(), "at the level is low");
        assert!(p.warning().is_some(), "after being above: warned again");
        // A display started again with the warning kept: not warned
        // twice; with none kept: warned.
        let mut kept = Power::default();
        kept.restore_warned(p.warned());
        kept.apply(PowerEvent::Source(true));
        kept.apply(PowerEvent::Charge(9));
        assert_eq!(kept.warning(), None, "warned again after a restart");
        let mut fresh = Power::default();
        fresh.restore_warned(false);
        fresh.apply(PowerEvent::Source(true));
        fresh.apply(PowerEvent::Charge(9));
        assert!(fresh.warning().is_some());
        // Forgotten (power's watch closed) and told again: the warning
        // is kept, not given twice for the same low battery.
        p.forget();
        assert_eq!((p.charge, p.on_battery, p.charging), (None, None, None));
        p.apply(PowerEvent::Source(true));
        p.apply(PowerEvent::Charge(9));
        assert_eq!(p.warning(), None, "power started again: not warned twice");
        // A first charge already low, on the battery: warned at once.
        let mut q = Power::default();
        q.apply(PowerEvent::Source(true));
        q.apply(PowerEvent::Charge(3));
        assert!(q.warning().is_some());
        // Just above: never.
        let mut r = Power::default();
        r.apply(PowerEvent::Source(true));
        r.apply(PowerEvent::Charge(u32::from(POWER_LOW) + 1));
        assert_eq!(r.warning(), None);
    }

    #[test]
    fn the_sticky_keys_indicator_has_room_beside_the_power_indicator() {
        // m8-small-1: task bar, latches, power, clock - a gap between
        // each, the clock where it always is, nothing overlapping; and
        // all as before once it is taken away.
        let mut d = Desktop::new(1024, 768);
        let (bar, clock) = (d.task_bar(), d.clock());
        assert_eq!(d.latches(), None);
        assert!(d.set_latches_shown(true));
        assert!(!d.set_latches_shown(true), "shown twice is no change");
        let latches = d.latches().expect("no room for the indicator");
        assert_eq!(d.clock(), clock, "the clock moved");
        assert_eq!(d.task_bar().width, bar.width - LATCH_WIDTH - TASK_GAP);
        assert_eq!(latches, Rect::new(bar.x + (bar.width - LATCH_WIDTH) as i32, bar.y, LATCH_WIDTH, bar.height));
        assert!(d.set_power_shown(true));
        let (bar, latches, power) = (d.task_bar(), d.latches().unwrap(), d.power().unwrap());
        assert_eq!(bar.width, 776 - LATCH_WIDTH - POWER_WIDTH - 2 * TASK_GAP);
        assert_eq!(latches.x, bar.x + (bar.width + TASK_GAP) as i32);
        assert_eq!(power.x, latches.x + (LATCH_WIDTH + TASK_GAP) as i32);
        assert_eq!(d.clock().x, power.x + (POWER_WIDTH + TASK_GAP) as i32);
        assert_eq!(d.clock(), clock);
        assert!(d.set_latches_shown(false));
        assert_eq!(d.latches(), None);
        assert_eq!(d.power().unwrap().x, d.task_bar().x + (d.task_bar().width + TASK_GAP) as i32, "the power indicator back by the task bar");
        assert!(d.set_power_shown(false));
        assert_eq!((d.task_bar(), d.clock()), (Rect::new(140, 0, 776, 40), clock));
    }

    #[test]
    fn the_task_bar_has_a_button_for_every_window_in_their_order() {
        let (d, terminal, counter) = terminal_and_counter();
        // The panel (ui-polish-1): 40 rows, the start button at its left
        // end, the bar its height right of it - to the clock's left
        // (K119), which ends at the screen's edge.
        assert_eq!(d.task_bar(), Rect::new(140, 0, 776, 40));
        assert_eq!(d.clock(), Rect::new(920, 0, CLOCK_WIDTH, 40));
        assert_eq!(d.power(), None, "a power indicator without a battery");
        assert_eq!(d.menu_button(), Rect::new(0, 0, START_WIDTH, 40));
        assert_eq!(d.panel_foot(), 40);
        let tasks: Vec<(Id, Rect)> = d.tasks().collect();
        assert_eq!(tasks, vec![(terminal, Rect::new(140, 0, 180, 40)), (counter, Rect::new(324, 0, 180, 40))]);
    }

    #[test]
    fn a_window_left_outside_a_smaller_desktop_comes_back_to_its_edge() {
        // Two 1024-wide monitors, a window on the second; the second
        // turned off.
        let mut d = Desktop::new(2048, 768);
        let (id, _) = d.open(b"counter", 240, 110, true, Some((1500, 300))).unwrap();
        let (near, _) = d.open(b"near", 240, 110, true, Some((900, 300))).unwrap();
        d.set_screen(1024, 768);
        assert_eq!(d.screen(), Rect::new(0, 0, 1024, 768));
        let frame = d.window(id).unwrap().frame();
        assert_eq!((frame.x + frame.width as i32, frame.y), (1024, 300), "against the right edge, as high as it was");
        // One half on the first stays where it was.
        assert_eq!(d.window(near).unwrap().frame().x, 900);
    }

    #[test]
    fn moves_with_no_button_go_only_to_windows_that_asked() {
        let mut d = desktop();
        let (plain, _) = d.open(b"plain", 200, 100, true, Some((100, 100))).unwrap();
        let (hover, _) = d.open(b"hover", 200, 100, true, Some((500, 100))).unwrap();
        let content = d.window(hover).unwrap().content;
        // Nobody asked: a move over either is nobody's, as before.
        assert_eq!(d.pointer(content.x + 10, content.y + 20, 0).hover, None);
        d.set_motion(hover, true);
        // Over its content: sent, in the content's coordinates.
        let r = d.pointer(content.x + 10, content.y + 20, 0);
        assert_eq!(r.hover, Some((hover, 10, 20)));
        assert_eq!(r.deliver, None);
        assert!(r.damage.is_empty(), "a hover draws nothing");
        // Over its title bar, over the other window, over the desktop: no.
        let bar = d.window(hover).unwrap().title_bar();
        assert_eq!(d.pointer(bar.x + 5, bar.y + 5, 0).hover, None);
        let other = d.window(plain).unwrap().content;
        assert_eq!(d.pointer(other.x + 5, other.y + 5, 0).hover, None);
        assert_eq!(d.pointer(900, 600, 0).hover, None);
        // A press and the moves to its release are the grab's, as ever,
        // through `deliver` - whoever asked for motion.
        let down = d.pointer(content.x + 1, content.y + 1, LEFT);
        assert_eq!((down.deliver, down.hover), (Some((hover, 1, 1, LEFT)), None));
        let drag = d.pointer(content.x + 3, content.y + 1, LEFT);
        assert_eq!((drag.deliver, drag.hover), (Some((hover, 3, 1, LEFT)), None));
        let up = d.pointer(content.x + 3, content.y + 1, 0);
        assert_eq!((up.deliver, up.hover), (Some((hover, 3, 1, 0)), None));
        // Then moves again as hovers.
        assert_eq!(d.pointer(content.x + 4, content.y + 2, 0).hover, Some((hover, 4, 2)));
        // A button held from a press outside every window: nobody's.
        d.pointer(900, 600, LEFT);
        assert_eq!(d.pointer(content.x + 4, content.y + 2, LEFT).hover, None);
        d.pointer(content.x + 4, content.y + 2, 0);
        // The menu open over the windows: no hovers beneath it.
        d.set_menu_entries(3);
        d.set_menu(true);
        assert!(d.menu_open());
        assert_eq!(d.pointer(content.x + 5, content.y + 2, 0).hover, None);
        d.set_menu(false);
        // Turned off: nothing.
        d.set_motion(hover, false);
        assert_eq!(d.pointer(content.x + 6, content.y + 2, 0).hover, None);
    }

    #[test]
    fn the_menu_shows_the_rows_its_screen_holds_under_its_search_line() {
        // 1024x768: 768 - 40 (panel) - 44 (search) - 6 = 678, 21 rows of
        // 32 - fewer than MENU_MAX.
        let mut d = Desktop::new(1024, 768);
        d.set_menu_entries(MENU_MAX);
        assert_eq!(d.menu_rows(), 21);
        // 1920x1080: room for 31, MENU_MAX shown.
        let mut big = Desktop::new(1920, 1080);
        big.set_menu_entries(MENU_MAX + 5);
        assert_eq!(big.menu_rows(), MENU_MAX);
        // 320x240: the panel a twelfth, 20; 240 - 20 - 44 - 6 = 170, five
        // whole rows - not six, as it would be without the search line.
        let mut small = Desktop::new(320, 240);
        small.set_menu_entries(MENU_MAX);
        assert_eq!(small.menu_rows(), 5);
        assert!(small.menu_area().y as u32 + small.menu_area().height <= 240);
        // The room, whatever the entries (desktop-basics-1): where the
        // power group goes.
        small.set_menu_entries(2);
        assert_eq!((small.menu_rows(), small.menu_room()), (2, 5));
        assert_eq!(Desktop::new(1024, 768).menu_room(), 21);
        assert_eq!(big.menu_room(), MENU_MAX);
        assert_eq!(Desktop::new(320, 60).menu_room(), 0);
    }

    #[test]
    fn opacity_comes_in_steps_and_never_below_the_least() {
        assert_eq!(opacity(255), 255);
        assert_eq!(opacity(252), 255, "rounded to the nearest step");
        assert_eq!(opacity(251), 247);
        assert_eq!(opacity(200), 199);
        assert_eq!(opacity(135), 135);
        assert_eq!(opacity(0), 255 - OPACITY_STEP * OPACITY_STEPS, "never all but gone");
        for asked in 0..=255u8 {
            let got = opacity(asked);
            assert!(got >= 135 && (255 - got) % OPACITY_STEP == 0);
            assert_eq!(opacity(got), got);
        }
    }

    #[test]
    fn a_kept_session_reads_back_and_nothing_else_does() {
        // desktop-19: every value there and back.
        for contrast in [false, true] {
            for light in [false, true] {
                for reader in [false, true] {
                    for zoom in 1..=ZOOM_MAX {
                        for acceleration in 0..=ACCEL_MAX {
                            for desk in 0..DESKS {
                                let session = Session { contrast, light, reader, zoom, acceleration, desk };
                                assert_eq!(Session::read(&session.write()), Some(session));
                            }
                        }
                    }
                }
            }
        }
        // Anything else is None: a display then starts as it always did.
        let good = Session { contrast: true, light: false, reader: true, zoom: 2, acceleration: 3, desk: 1 }.write();
        for (at, bad) in [(0, 2), (0, 0), (1, 8), (2, 0), (2, ZOOM_MAX + 1), (3, ACCEL_MAX + 1), (4, DESKS)] {
            let mut data = good;
            data[at] = bad;
            assert_eq!(Session::read(&data), None, "byte {at} = {bad}");
        }
        assert_eq!(Session::read(&good[..4]), None);
        assert_eq!(Session::read(&[&good[..], &[0]].concat()), None);
        assert_eq!(Session::read(&[]), None);
        assert_eq!(Session::default().zoom, 1);
    }

    #[test]
    fn a_kept_window_reads_back_as_it_was() {
        let mut d = desktop();
        let (id, _) = d.open(b"counter", 240, 120, true, Some((-30, 400))).unwrap();
        d.minimise(id);
        let data = d.window(id).unwrap().kept();
        let kept = Kept::read(&data).unwrap();
        assert_eq!(kept, Kept { width: 240, height: 120, x: -30, y: 400, closable: true, minimised: true, motion: false, desk: 0, opacity: 255, title: b"counter" });
        // Asking for every move is kept too, beside minimised.
        d.set_motion(id, true);
        let data = d.window(id).unwrap().kept();
        assert_eq!(Kept::read(&data).map(|kept| (kept.minimised, kept.motion)), Some((true, true)));
        d.set_motion(id, false);
        // Its virtual desktop too (K233), beside them, the others kept.
        d.send_to_desk(id, 3);
        let moved = d.window(id).unwrap().kept();
        assert_eq!(Kept::read(&moved).map(|kept| (kept.minimised, kept.motion, kept.desk)), Some((true, false, 3)));
        // What a display before desks wrote reads as the first desk.
        let mut old = moved.clone();
        old[13] &= 3;
        assert_eq!(Kept::read(&old).map(|kept| kept.desk), Some(0));
        // Its opacity (K231) in the top four bits, exactly, the rest kept.
        assert!(d.set_opacity(id, 200));
        assert!(!d.set_opacity(id, 199), "the same step: nothing to draw");
        let clear = d.window(id).unwrap().kept();
        assert_eq!(Kept::read(&clear).map(|kept| (kept.minimised, kept.desk, kept.opacity)), Some((true, 3, d.window(id).unwrap().opacity)));
        assert!(d.set_opacity(id, 255));
        let data = d.window(id).unwrap().kept();
        // Put back where it was, on another desktop, under its number.
        let mut again = desktop();
        again.open_as(id, kept.title, kept.width, kept.height, kept.closable, Some((kept.x, kept.y))).unwrap();
        let frame = again.window(id).unwrap().frame();
        assert_eq!((frame.x, frame.y), (-30, 400));
        // Too short, or a title too long: not a kept window.
        assert_eq!(Kept::read(&data[..13]), None);
        assert_eq!(Kept::read(&[0; 14 + TITLE_MAX + 1]), None);
    }

    #[test]
    fn many_windows_share_the_task_bar() {
        // As many as get TASK_MIN-wide buttons: all of them, the gaps
        // narrowed, not the buttons to nothing (1024-pixel screen, a
        // 597-pixel bar: eight at 67 and gaps of 8).
        let mut d = desktop();
        for n in 0..8 {
            d.open(b"w", 50, 50, true, Some((10 * n as i32, 100))).unwrap();
        }
        let tasks: Vec<Rect> = d.tasks().map(|(_, rect)| rect).collect();
        assert_eq!(tasks.len(), 8);
        let bar = d.task_bar();
        assert!(tasks.iter().all(|rect| rect.width >= TASK_MIN && rect.width < TASK_WIDTH && rect.x + rect.width as i32 <= bar.x + bar.width as i32), "{tasks:?}");
        assert!(tasks.windows(2).all(|pair| pair[0].x + pair[0].width as i32 <= pair[1].x));
        assert_eq!(d.task_overflow(), None);
        assert_eq!(d.task_hidden().count(), 0);
    }

    #[test]
    fn windows_beyond_the_bar_go_behind_plus_n() {
        // Every window there may be: seven buttons, then "+121".
        let mut d = desktop();
        let mut ids = Vec::new();
        for n in 0..WINDOWS_MAX {
            ids.push(d.open(b"w", 50, 50, true, Some((n as i32 % 500, 100))).unwrap().0);
        }
        let bar = d.task_bar();
        let tasks: Vec<(Id, Rect)> = d.tasks().collect();
        let (button, hidden) = d.task_overflow().expect("too many for the bar");
        assert_eq!(tasks.len() + hidden, WINDOWS_MAX);
        assert_eq!(tasks.len(), 7);
        let rects: Vec<Rect> = tasks.iter().map(|&(_, rect)| rect).chain([button]).collect();
        assert!(rects.iter().all(|rect| rect.width >= TASK_MIN && rect.x >= bar.x && rect.x + rect.width as i32 <= bar.x + bar.width as i32), "{rects:?}");
        assert!(rects.windows(2).all(|pair| pair[0].x + pair[0].width as i32 <= pair[1].x));
        // The first six by number, then the focused one - the last
        // opened; the rest by number behind "+N".
        let focus = d.focus().unwrap();
        assert_eq!(focus, *ids.last().unwrap());
        let shown: Vec<Id> = tasks.iter().map(|&(id, _)| id).collect();
        assert_eq!(&shown[..6], &ids[..6]);
        assert_eq!(shown[6], focus);
        let behind: Vec<Id> = d.task_hidden().collect();
        assert_eq!(behind, ids[6..WINDOWS_MAX - 1]);
        // And one more is refused.
        assert_eq!(d.open(b"none", 50, 50, true, None).err(), Some(Refusal::Full));
    }

    /// Twelve windows on the test screen: seven buttons (the twelfth
    /// focused, in the last place before "+N"), "+5".
    fn twelve() -> (Desktop, Vec<Id>) {
        let mut d = desktop();
        let mut ids = Vec::new();
        for _ in 0..12 {
            ids.push(d.open(b"w", 50, 50, true, Some((300, 300))).unwrap().0);
        }
        (d, ids)
    }

    fn press(d: &mut Desktop, rect: Rect) -> Response {
        let r = d.pointer(rect.x + 5, rect.y + 5, LEFT);
        d.pointer(rect.x + 5, rect.y + 5, 0);
        r
    }

    #[test]
    fn plus_n_opens_the_list_of_the_windows_with_no_button() {
        let (mut d, ids) = twelve();
        assert_eq!(d.task_hidden().collect::<Vec<_>>(), ids[6..11]);
        assert!(!d.task_list_open());
        assert_eq!(d.task_list().count(), 0);
        assert!(d.task_list_area().is_empty());
        let (button, _) = d.task_overflow().unwrap();
        let r = press(&mut d, button);
        assert_eq!(r.task_list, Some(true));
        assert!(d.task_list_open());
        // Its rows: the hidden windows by number, one under the other
        // under the panel, its right edge at "+N"'s - all of it drawn.
        let rows: Vec<(Id, Rect)> = d.task_list().collect();
        assert_eq!(rows.iter().map(|&(id, _)| id).collect::<Vec<_>>(), ids[6..11]);
        let area = d.task_list_area();
        assert_eq!(area.x + area.width as i32, button.x + button.width as i32);
        assert_eq!(area.y, d.panel_foot() as i32);
        assert!(rows.iter().all(|(_, row)| row.width == TASK_LIST_WIDTH && row.x == area.x));
        assert!(rows.windows(2).all(|pair| pair[1].1.y == pair[0].1.y + TASK_LIST_ROW as i32));
        assert!(r.damage.rects().iter().any(|rect| covers(rect, &area)));
        assert_eq!(d.task_list_chosen(), Some(ids[6]));
        // A row pressed: that window forward, with the focus and a
        // button now; the list closed, and what it covered drawn again.
        let r = press(&mut d, rows[2].1);
        assert_eq!(r.task_list, Some(false));
        assert_eq!(r.focus.map(|(_, to)| to), Some(ids[8]));
        assert_eq!(d.focus(), Some(ids[8]));
        assert!(d.tasks().any(|(id, _)| id == ids[8]));
        assert!(!d.task_list_open());
        assert!(r.damage.rects().iter().any(|rect| covers(rect, &area)));
    }

    #[test]
    fn a_press_outside_the_list_or_on_plus_n_only_closes_it() {
        let (mut d, ids) = twelve();
        let (button, _) = d.task_overflow().unwrap();
        press(&mut d, button);
        // Outside: closed, and the press goes nowhere else - the
        // focus stays.
        let r = press(&mut d, Rect::new(305, 305, 1, 1));
        assert_eq!(r.task_list, Some(false));
        assert_eq!(r.focus, None);
        assert_eq!(d.focus(), Some(ids[11]));
        // "+N" again while open: closed, not opened again.
        press(&mut d, button);
        assert!(d.task_list_open());
        let r = press(&mut d, button);
        assert_eq!(r.task_list, Some(false));
        assert!(!d.task_list_open());
        // Opened again: the first row chosen again.
        press(&mut d, button);
        d.task_list_step(3);
        d.set_task_list(false);
        d.set_task_list(true);
        assert_eq!(d.task_list_chosen(), Some(ids[6]));
    }

    #[test]
    fn the_keys_choose_a_row_round_and_enter_brings_it_forward() {
        let (mut d, ids) = twelve();
        assert!(!d.task_list_step(1), "closed: nothing to move");
        d.set_task_list(true);
        assert!(d.task_list_step(1));
        assert_eq!(d.task_list_chosen(), Some(ids[7]));
        d.task_list_step(-2);
        assert_eq!(d.task_list_chosen(), Some(ids[10]), "round from the first to the last");
        d.task_list_step(1);
        assert_eq!(d.task_list_chosen(), Some(ids[6]), "and back");
        // Enter at the server: the manager is told the window, not the
        // row - a row that moved under it picks nothing wrong.
        let r = d.task_list_pick(ids[10]);
        assert_eq!(r.task_list, Some(false));
        assert_eq!(d.focus(), Some(ids[10]));
        // A window the list does not show (the focused one, or with the
        // list closed): nothing.
        let r = d.task_list_pick(ids[9]);
        assert_eq!((r.task_list, r.focus), (None, None));
        d.set_task_list(true);
        let focused = d.focus().unwrap();
        let r = d.task_list_pick(focused);
        assert_eq!((r.task_list, r.focus), (None, None));
        assert!(d.task_list_open());
    }

    #[test]
    fn the_list_closes_when_its_windows_change() {
        // A window closed - one it shows, or another; one opened; the
        // desktop switched; the focus moved from outside: closed each
        // time, in both copies alike, what it covered drawn again.
        let (mut d, ids) = twelve();
        let open = |d: &mut Desktop| {
            d.set_task_list(true);
            assert!(d.task_list_open());
            d.task_list_area()
        };
        let area = open(&mut d);
        let r = d.close(ids[7]);
        assert!(!d.task_list_open());
        assert!(r.damage.rects().iter().any(|rect| covers(rect, &area)));
        let area = open(&mut d);
        let r = d.open(b"w", 50, 50, true, Some((300, 300))).unwrap().1;
        assert!(!d.task_list_open());
        assert!(r.damage.rects().iter().any(|rect| covers(rect, &area)));
        open(&mut d);
        d.focus_on(ids[0]);
        assert!(!d.task_list_open());
        open(&mut d);
        d.send_to_desk(ids[1], 1);
        assert!(!d.task_list_open());
        open(&mut d);
        d.switch_desk(1);
        assert!(!d.task_list_open());
        // Not opened again by itself: back on the first desktop, with
        // windows enough to overflow, it stays closed.
        d.switch_desk(0);
        assert!(d.task_overflow().is_some());
        assert!(!d.task_list_open());
        // Closing windows till all fit: "+N" gone, nothing to open.
        while d.task_overflow().is_some() {
            let id = d.task_hidden().next().unwrap();
            d.close(id);
        }
        assert_eq!(d.set_task_list(true).task_list, None);
        assert!(!d.task_list_open());
    }

    #[test]
    fn a_minimised_window_in_the_list_comes_back() {
        let (mut d, _) = twelve();
        let hidden: Vec<Id> = d.task_hidden().collect();
        d.minimise(hidden[0]);
        let (button, _) = d.task_overflow().unwrap();
        press(&mut d, button);
        let (id, row) = d.task_list().next().unwrap();
        assert_eq!(id, hidden[0]);
        let r = press(&mut d, row);
        assert_eq!(r.restored, Some(hidden[0]));
        assert!(!d.window(hidden[0]).unwrap().minimised);
    }

    #[test]
    fn a_long_list_takes_columns_to_the_left_and_stays_on_the_screen() {
        // 128 windows on the test screen: 121 behind "+N" - more than a
        // column holds. Columns of the rows that fit, leftward from
        // "+N", never off the screen's left edge; rows past what the
        // screen holds are left out (Alt+Tab reaches them).
        let mut d = desktop();
        for _ in 0..WINDOWS_MAX {
            d.open(b"w", 50, 50, true, Some((300, 300))).unwrap();
        }
        let (button, hidden) = d.task_overflow().unwrap();
        press(&mut d, button);
        let rows = d.task_list_rows();
        let area = d.task_list_area();
        let screen = d.screen();
        assert!(rows >= 1 && area.x >= 0 && area.x + area.width as i32 <= screen.width as i32 && area.y + area.height as i32 <= screen.height as i32, "{area:?} on {screen:?}");
        let shown: Vec<(Id, Rect)> = d.task_list().collect();
        assert_eq!(shown.len(), hidden.min(rows * (area.width / TASK_LIST_WIDTH) as usize));
        assert!(shown.iter().all(|(_, row)| covers(&area, row)));
        // No two rows in one place.
        for (n, (_, a)) in shown.iter().enumerate() {
            assert!(shown[n + 1..].iter().all(|(_, b)| a.clip(b).is_empty()));
        }
        // Right steps a column: the row beside.
        d.task_list_step(rows as isize);
        assert!(shown.len() > rows, "the test screen takes more than one column");
        assert_eq!(d.task_list_chosen(), Some(shown[rows].0));
    }

    #[test]
    fn a_narrow_screen_overflows_sooner_and_stays_inside_its_bar() {
        // 500 pixels: a 252-pixel bar - two places, the focused window's
        // button and "+2".
        let mut d = Desktop::new(500, 300);
        for _ in 0..3 {
            d.open(b"w", 50, 50, true, Some((10, 60))).unwrap();
        }
        let bar = d.task_bar();
        assert_eq!(bar.width, 252);
        let tasks: Vec<(Id, Rect)> = d.tasks().collect();
        let (button, hidden) = d.task_overflow().unwrap();
        assert_eq!((tasks.len(), hidden), (1, 2));
        assert_eq!(tasks[0].0, d.focus().unwrap());
        assert!(button.x + button.width as i32 <= bar.x + bar.width as i32, "{button:?} in {bar:?}");
        assert!(tasks[0].1.x + tasks[0].1.width as i32 <= button.x);
        // 320: a 72-pixel bar, room for one place only - "+3" alone,
        // inside it (the focused window, too, is behind it: Alt+Tab and
        // "+N" still reach every one).
        let mut d = Desktop::new(320, 240);
        for _ in 0..3 {
            d.open(b"w", 50, 50, true, Some((10, 60))).unwrap();
        }
        let bar = d.task_bar();
        assert_eq!(d.tasks().count(), 0);
        let (button, hidden) = d.task_overflow().unwrap();
        assert_eq!(hidden, 3);
        assert_eq!(button, Rect::new(bar.x, bar.y, bar.width, bar.height));
    }

    #[test]
    fn the_minimise_box_puts_a_window_away_and_its_button_brings_it_back() {
        let (mut d, terminal, counter) = terminal_and_counter();
        // counter's frame at (200, 150): its close box at (423, 155), its
        // maximise box left of it at (405, 155) (K119), its minimise box
        // left of that at (387, 155).
        assert_eq!(d.window(counter).unwrap().maximise_box(), Some(Rect::new(405, 155, 14, 14)));
        assert_eq!(d.window(counter).unwrap().minimise_box(), Some(Rect::new(387, 155, 14, 14)));
        let r = d.pointer(394, 162, LEFT);
        d.pointer(394, 162, 0);
        assert_eq!(r.minimised, Some(counter));
        assert!(d.window(counter).unwrap().minimised);
        // The focus went to the terminal, the top window left.
        assert_eq!(r.focus, Some((Some(counter), terminal)));
        // Not under the pointer any more: the terminal is.
        assert_eq!(d.at(300, 200).map(|(id, _)| id), Some(terminal));
        // Its task bar button: back, on top, with the focus.
        let r = d.pointer(414, 20, LEFT);
        d.pointer(414, 20, 0);
        assert_eq!(r.restored, Some(counter));
        assert!(!d.window(counter).unwrap().minimised);
        assert_eq!(d.focus(), Some(counter));
        assert_eq!(d.stack().last().unwrap().id, counter);
    }

    #[test]
    fn a_task_button_raises_focuses_or_puts_away() {
        let (mut d, terminal, counter) = terminal_and_counter();
        // The terminal's button: raised and focused.
        let r = d.pointer(230, 20, LEFT);
        d.pointer(230, 20, 0);
        assert_eq!(r.focus, Some((Some(counter), terminal)));
        assert_eq!(d.stack().last().unwrap().id, terminal);
        // Again, now that it is on top with the focus: put away.
        let r = d.pointer(230, 20, LEFT);
        d.pointer(230, 20, 0);
        assert_eq!(r.minimised, Some(terminal));
        assert_eq!(d.focus(), Some(counter));
    }

    #[test]
    fn the_last_window_put_away_keeps_the_focus() {
        let mut d = desktop();
        let (only, _) = d.open(b"only", 200, 100, true, Some((100, 100))).unwrap();
        let r = d.minimise(only);
        assert_eq!(r.focus, None);
        assert_eq!(d.focus(), Some(only));
        // Putting away twice, or bringing back one that is not away: nothing.
        assert_eq!(d.minimise(only), Response::default());
        d.restore(only);
        assert_eq!(d.restore(only), Response::default());
    }

    #[test]
    fn a_closed_window_gives_the_focus_to_the_top_one_shown() {
        let (mut d, terminal, counter) = terminal_and_counter();
        let (third, _) = d.open(b"third", 100, 100, true, Some((600, 400))).unwrap();
        d.minimise(counter);
        // counter is above the terminal, but away: the terminal gets it.
        let r = d.close(third);
        assert_eq!(r.focus, Some((None, terminal)));
    }

    #[test]
    fn the_grip_asks_for_a_size_and_set_size_gives_it() {
        let (mut d, terminal, counter) = terminal_and_counter();
        // counter's content: 240x110 at (201, 173); its grip the last 12.
        assert_eq!(d.window(counter).unwrap().grip(), Some(Rect::new(429, 271, 12, 12)));
        assert_eq!(d.at(435, 277), Some((counter, Part::Grip)));
        // Over the grip, the resizing cursor (look-2).
        assert_eq!(d.cursor(435, 277), crate::cursor::Shape::Resize);
        // Pressed, dragged 60 right and 40 down, let go: that size asked.
        let r = d.pointer(435, 277, LEFT);
        assert_eq!(r.deliver, None);
        assert_eq!(d.pointer(495, 317, LEFT).resize, None);
        assert_eq!(d.cursor(495, 317), crate::cursor::Shape::Resize, "while resized, wherever the pointer");
        let r = d.pointer(495, 317, 0);
        assert_eq!(r.resize, Some((counter, 300, 150)));
        assert_eq!(d.cursor(495, 317), crate::cursor::Shape::Arrow);
        // Nothing changed until the program answers.
        assert_eq!(d.window(counter).unwrap().content.width, 240);
        let r = d.set_size(counter, 300, 150);
        let window = d.window(counter).unwrap();
        assert_eq!((window.content.x, window.content.y, window.content.width, window.content.height), (201, 173, 300, 150));
        assert!(!r.damage.is_empty());
        // The same size again: nothing to draw.
        assert_eq!(d.set_size(counter, 300, 150), Response::default());
        // Not smaller than the least, not bigger than the screen.
        d.pointer(495, 317, LEFT);
        assert_eq!(d.pointer(0, 0, 0).resize, Some((counter, MIN_WIDTH, MIN_HEIGHT)));
        d.pointer(495, 317, LEFT);
        // (Below the panel, K125: 40 rows of the 768 are its.)
        assert_eq!(d.pointer(5000, 5000, 0).resize, Some((counter, 1024 - 2, 768 - 40 - TITLE_HEIGHT - 2)));
        // Let go where it went down: nothing asked.
        d.pointer(495, 317, LEFT);
        assert_eq!(d.pointer(495, 317, 0).resize, None);
        // A window closed while its grip is held: nothing asked.
        let window = *d.window(terminal).unwrap();
        let grip = window.grip().unwrap();
        d.pointer(grip.x + 2, grip.y + 2, LEFT);
        d.close(terminal);
        assert_eq!(d.pointer(grip.x - 100, grip.y - 100, 0).resize, None);
    }

    #[test]
    fn open_as_uses_the_number_given_and_numbers_on_past_it() {
        let mut desktop = desktop();
        desktop.open_as(5, b"five", 100, 80, true, None).unwrap();
        assert!(desktop.window(5).is_some());
        assert_eq!(desktop.focus(), Some(5));
        // In use: refused.
        assert!(desktop.open_as(5, b"again", 100, 80, true, None).is_err());
        // The next number this side gives is past it.
        let (id, _) = desktop.open(b"next", 100, 80, true, None).unwrap();
        assert_eq!(id, 6);
    }

    #[test]
    fn open_as_places_as_open_does() {
        let (mut a, mut b) = (desktop(), desktop());
        let (id, _) = a.open(b"a", 240, 110, true, None).unwrap();
        b.open_as(id, b"a", 240, 110, true, None).unwrap();
        assert_eq!(a.window(id).unwrap().frame(), b.window(id).unwrap().frame());
    }

    #[test]
    fn place_bring_to_top_and_focus_on_do_what_the_pointer_would() {
        let mut desktop = desktop();
        let (first, _) = desktop.open(b"first", 200, 100, true, Some((10, 10))).unwrap();
        let (second, _) = desktop.open(b"second", 200, 100, true, Some((300, 300))).unwrap();
        let moved = desktop.place(first, 50, 60);
        assert_eq!(desktop.window(first).unwrap().frame().x, 50);
        assert!(!moved.damage.is_empty());
        // Not on the screen at all: kept where its title bar can be reached.
        desktop.place(first, 5000, 5000);
        let frame = desktop.window(first).unwrap().frame();
        assert!(frame.x < 1024 && frame.y < 768);
        let raised = desktop.bring_to_top(first);
        assert_eq!(desktop.stack().last().unwrap().id, first);
        assert!(!raised.damage.is_empty());
        let focused = desktop.focus_on(first);
        assert_eq!(focused.focus, Some((Some(second), first)));
        // Again: nothing changes.
        assert_eq!(desktop.focus_on(first).focus, None);
        // No such window: nothing.
        assert_eq!(desktop.focus_on(99), Response::default());
    }

    /// A press and a release of the left button at (x, y).
    fn click(desktop: &mut Desktop, x: i32, y: i32) -> (Response, Response) {
        (desktop.pointer(x, y, LEFT), desktop.pointer(x, y, 0))
    }

    #[test]
    fn a_window_is_its_content_in_a_frame() {
        let mut d = desktop();
        let (id, response) = d.open(b"counter", 200, 100, true, Some((100, 50))).unwrap();
        let w = *d.window(id).unwrap();
        assert_eq!(w.frame(), Rect::new(100, 50, 202, 124));
        assert_eq!(w.content, Rect::new(101, 73, 200, 100));
        assert_eq!(w.title_bar(), Rect::new(101, 51, 200, 22));
        assert_eq!(w.close_box(), Some(Rect::new(101 + 200 - 14 - 4, 55, 14, 14)));
        assert_eq!(w.title(), b"counter");
        // Opening draws it - its shadow too, 8 more right and down
        // (K231) - and gives it the focus.
        assert_eq!(w.outer(), Rect::new(100, 50, 210, 132));
        assert_eq!(response.damage.rects()[0], w.outer());
        assert_eq!(response.focus, Some((None, id)));
        assert_eq!(d.focus(), Some(id));
        // The parts.
        assert_eq!(w.part(105, 60), Some(Part::Title));
        assert_eq!(w.part(290, 60), Some(Part::Close));
        assert_eq!(w.part(150, 100), Some(Part::Content));
        assert_eq!(w.part(100, 100), Some(Part::Border));
        assert_eq!(w.part(99, 100), None);
        // One that cannot be closed has no close box: its maximise box
        // (K119) is where that would be, its minimise box (K40) left of
        // that, and left of both is title.
        let (other, _) = d.open(b"terminal", 200, 100, false, Some((500, 50))).unwrap();
        let t = d.window(other).unwrap();
        assert_eq!(t.close_box(), None);
        assert_eq!(t.part(690, 60), Some(Part::Maximise));
        assert_eq!(t.part(670, 60), Some(Part::Minimise));
        assert_eq!(t.part(650, 60), Some(Part::Title));
        // Too narrow for a box: none.
        let (narrow, _) = d.open(b"", 10, 10, true, Some((0, 300))).unwrap();
        assert_eq!(d.window(narrow).unwrap().close_box(), None);
    }

    #[test]
    fn windows_cascade_and_stay_on_the_screen() {
        let mut d = desktop();
        let (a, _) = d.open(b"a", 100, 50, true, None).unwrap();
        let (b, _) = d.open(b"b", 100, 50, true, None).unwrap();
        assert_eq!((d.window(a).unwrap().frame().x, d.window(a).unwrap().frame().y), CASCADE);
        assert_eq!(d.window(b).unwrap().frame().x, CASCADE.0 + CASCADE_STEP);
        // A big one is pushed back so it fits - below the panel (K125):
        // 728 of the 768 rows are below the task bar's foot.
        let (big, _) = d.open(b"big", 1000, 690, true, None).unwrap();
        assert_eq!(d.window(big).unwrap().frame(), Rect::new(1024 - 1002, 768 - 714, 1002, 714));
        assert_eq!(d.open(b"taller", 1000, 705, true, None).err(), Some(Refusal::TooBig));
        // Bigger than the screen, or nothing at all: refused.
        assert_eq!(d.open(b"huge", 1023, 100, true, None).err(), Some(Refusal::TooBig));
        assert_eq!(d.open(b"none", 0, 100, true, None).err(), Some(Refusal::TooBig));
    }

    #[test]
    fn there_is_room_for_so_many_windows() {
        let mut d = desktop();
        for n in 0..WINDOWS_MAX {
            assert!(d.open(b"w", 10, 10, true, None).is_ok(), "window {n}");
        }
        assert_eq!(d.open(b"one more", 10, 10, true, None).err(), Some(Refusal::Full));
        // Closing one makes room again.
        let top = d.stack().last().unwrap().id;
        d.close(top);
        assert!(d.open(b"again", 10, 10, true, None).is_ok());
    }

    #[test]
    fn a_click_raises_focuses_and_goes_to_the_program() {
        let mut d = desktop();
        let (back, _) = d.open(b"back", 300, 200, true, Some((100, 100))).unwrap();
        let (front, _) = d.open(b"front", 300, 200, true, Some((200, 150))).unwrap();
        assert_eq!(d.focus(), Some(front));
        // Where they overlap, the front one is hit.
        assert_eq!(d.at(250, 250), Some((front, Part::Content)));
        // A click on the part of `back` that shows.
        let (down, up) = click(&mut d, 120, 200);
        let content = d.window(back).unwrap().content;
        assert_eq!(down.deliver, Some((back, 120 - content.x, 200 - content.y, LEFT)));
        assert_eq!(down.focus, Some((Some(front), back)));
        assert_eq!(d.stack().last().unwrap().id, back);
        // All of it drawn again (it is on top now), and the other's
        // frame and shadow (look-1: its edge and shadow are lighter now).
        let covered = |rect: Rect| down.damage.rects().iter().any(|had| had.clip(&rect) == rect);
        assert!(covered(d.window(back).unwrap().outer()));
        assert!(covered(with_shadow(d.window(front).unwrap().frame())));
        // The release goes to it too.
        assert_eq!(up.deliver, Some((back, 120 - content.x, 200 - content.y, 0)));
        assert_eq!(up.focus, None);
        // Now `back` is hit where they overlap.
        assert_eq!(d.at(250, 250), Some((back, Part::Content)));
        // A click on the desktop: nothing, and the focus stays.
        let (down, _) = click(&mut d, 900, 700);
        assert_eq!(down, Response::default());
        assert_eq!(d.focus(), Some(back));
        // Moving with no button held tells no one.
        assert_eq!(d.pointer(150, 250, 0), Response::default());
    }

    #[test]
    fn a_held_button_keeps_going_to_the_window_it_went_down_in() {
        let mut d = desktop();
        let (id, _) = d.open(b"w", 100, 100, true, Some((100, 100))).unwrap();
        let (other, _) = d.open(b"other", 100, 100, true, Some((400, 100))).unwrap();
        let content = d.window(id).unwrap().content;
        d.pointer(content.x + 5, content.y + 5, LEFT);
        // Out of the window and over the other one: still this one's,
        // and the other does not get the focus.
        let r = d.pointer(450, 150, LEFT);
        assert_eq!(r.deliver, Some((id, 450 - content.x, 150 - content.y, LEFT)));
        assert_eq!(d.focus(), Some(id));
        // A second button, then both let go: all to it.
        assert_eq!(d.pointer(450, 150, LEFT | 2).deliver.map(|d| d.3), Some(LEFT | 2));
        assert_eq!(d.pointer(450, 150, 0).deliver.map(|d| d.0), Some(id));
        // The grab is over: the next press goes to the window under it.
        assert_eq!(d.pointer(450, 150, LEFT).deliver.map(|d| d.0), Some(other));
    }

    #[test]
    fn a_title_bar_drags_its_window() {
        let mut d = desktop();
        let (id, _) = d.open(b"w", 200, 100, true, Some((100, 100))).unwrap();
        let before = d.window(id).unwrap().frame();
        // Down on the title, 10 right and 5 down from the frame's corner.
        let down = d.pointer(110, 105, LEFT);
        assert_eq!(down.deliver, None);
        let r = d.pointer(310, 205, LEFT);
        let after = d.window(id).unwrap().frame();
        assert_eq!((after.x, after.y), (300, 200));
        // Both where it was and where it is are drawn, each with its
        // shadow (K231).
        assert_eq!(r.damage.rects(), &[with_shadow(before), with_shadow(after)]);
        assert_eq!(r.moved, None);
        // Let go: the drag ends, and says where.
        let up = d.pointer(310, 205, 0);
        assert_eq!(up.moved, Some((id, 300, 200)));
        assert!(up.damage.is_empty());
        // The program heard nothing of it.
        assert_eq!(up.deliver, None);
        // Not moving does not draw.
        d.pointer(310, 205, LEFT);
        assert!(d.pointer(310, 205, LEFT).damage.is_empty());
        d.pointer(310, 205, 0);
    }

    #[test]
    fn a_dragged_window_keeps_its_title_bar_within_reach() {
        let mut d = desktop();
        let (id, _) = d.open(b"w", 200, 100, true, Some((100, 100))).unwrap();
        d.pointer(105, 105, LEFT);
        d.pointer(-5000, -5000, LEFT);
        let frame = d.window(id).unwrap().frame();
        // Not over the panel (K125): its foot, the task bar's, at 40.
        assert_eq!((frame.x, frame.y), (KEEP_VISIBLE as i32 - 202, 40));
        d.pointer(5000, 5000, LEFT);
        let frame = d.window(id).unwrap().frame();
        assert_eq!((frame.x, frame.y), (1024 - KEEP_VISIBLE as i32, 768 - 23));
        d.pointer(5000, 5000, 0);
        // Its title bar can still be grabbed, and the window brought back.
        assert_eq!(d.at(1024 - 40, 768 - 10).map(|a| a.0), Some(id));
    }

    #[test]
    fn the_close_box_asks_only_when_let_go_over_it() {
        let mut d = desktop();
        let (id, _) = d.open(b"w", 200, 100, true, Some((100, 100))).unwrap();
        let close = d.window(id).unwrap().close_box().unwrap();
        let (cx, cy) = (close.x + 3, close.y + 3);
        let (down, up) = click(&mut d, cx, cy);
        assert_eq!(down.close, None);
        assert_eq!(up.close, Some(id));
        // The server has not closed it: the program decides.
        assert!(d.window(id).is_some());
        // Down on the box, moved off, let go: changed one's mind.
        d.pointer(cx, cy, LEFT);
        assert_eq!(d.pointer(cx - 50, cy, 0).close, None);
        // Down elsewhere, let go on the box: not a click on it.
        d.pointer(cx - 50, cy, LEFT); // starts a drag, in fact
        assert_eq!(d.pointer(cx, cy, 0).close, None);
    }

    #[test]
    fn closing_gives_the_focus_to_the_window_on_top() {
        let mut d = desktop();
        let (a, _) = d.open(b"a", 100, 100, true, Some((0, 100))).unwrap();
        let (b, _) = d.open(b"b", 100, 100, true, Some((300, 100))).unwrap();
        let (c, _) = d.open(b"c", 100, 100, true, Some((600, 100))).unwrap();
        // Closing one that has no focus moves nothing.
        let r = d.close(a);
        assert_eq!(r.focus, None);
        // Where it was, and the task bar (K40), its button gone.
        assert_eq!(r.damage.rects(), &[Rect::new(0, 100, 102 + SHADOW, 124 + SHADOW), d.task_bar()]);
        // Closing the focused one: the one now on top gets it.
        let r = d.close(c);
        assert_eq!(r.focus, Some((None, b)));
        assert_eq!(d.focus(), Some(b));
        // The last: no one has the focus.
        let r = d.close(b);
        assert_eq!((r.focus, d.focus()), (None, None));
        // A window that is not there: nothing.
        assert_eq!(d.close(99), Response::default());
    }

    #[test]
    fn closing_a_window_ends_whatever_the_pointer_was_doing_to_it() {
        let mut d = desktop();
        let (id, _) = d.open(b"w", 200, 100, true, Some((100, 100))).unwrap();
        d.pointer(110, 105, LEFT); // dragging it
        assert_eq!(d.cursor(110, 105), crate::cursor::Shape::Move);
        d.close(id);
        assert_eq!(d.cursor(110, 105), crate::cursor::Shape::Arrow);
        // The drag is over: moving does nothing, and does not panic.
        assert_eq!(d.pointer(300, 300, LEFT), Response::default());
        d.pointer(300, 300, 0);
        // And a grab.
        let (id, _) = d.open(b"w", 200, 100, true, Some((100, 100))).unwrap();
        d.pointer(150, 150, LEFT);
        d.close(id);
        assert_eq!(d.pointer(160, 160, LEFT).deliver, None);
    }

    #[test]
    fn a_new_title_is_kept_and_its_bar_drawn() {
        let mut d = desktop();
        let (id, _) = d.open(b"counter", 200, 100, true, Some((100, 100))).unwrap();
        assert_eq!(d.set_title(id, b"counter: 3"), Some(d.window(id).unwrap().title_bar()));
        assert_eq!(d.window(id).unwrap().title(), b"counter: 3");
        // Too long: cut to the longest.
        d.set_title(id, &[b'x'; TITLE_MAX + 5]);
        assert_eq!(d.window(id).unwrap().title().len(), TITLE_MAX);
        assert_eq!(d.set_title(99, b"nobody"), None);
    }

    #[test]
    fn damage_beyond_four_rectangles_joins_the_cheapest_pair() {
        let mut damage = Damage::default();
        damage.add(Rect::default()); // empty: nothing
        assert!(damage.is_empty());
        for n in 0..4 {
            damage.add(Rect::new(n * 10, 0, 5, 5));
        }
        assert_eq!(damage.rects().len(), 4);
        // A fifth far away: the first two squares (5 pixels apart) are
        // joined - not all five into one 101x101 rectangle.
        damage.add(Rect::new(100, 100, 1, 1));
        assert_eq!(damage.rects(), &[Rect::new(20, 0, 5, 5), Rect::new(30, 0, 5, 5), Rect::new(100, 100, 1, 1), Rect::new(0, 0, 15, 5)]);
        // Inside one already there: nothing. Covering some: they go.
        damage.add(Rect::new(1, 1, 2, 2));
        assert_eq!(damage.rects().len(), 4);
        damage.add(Rect::new(0, 0, 40, 5));
        assert_eq!(damage.rects(), &[Rect::new(100, 100, 1, 1), Rect::new(0, 0, 40, 5)]);
        // The arrow at one corner of a 1024x768 screen, the clock at the
        // other, three windows' changes: never the whole screen.
        let mut damage = Damage::default();
        for r in [Rect::new(0, 0, 16, 16), Rect::new(964, 748, 60, 20), Rect::new(300, 300, 40, 10), Rect::new(310, 312, 40, 10), Rect::new(600, 100, 8, 16)] {
            damage.add(r);
        }
        let drawn: u64 = damage.rects().iter().map(area).sum();
        assert!(drawn < 3000, "{drawn} pixels drawn for 2464 changed");
    }

    #[test]
    fn a_window_let_go_at_an_edge_snaps_there() {
        let (mut d, _terminal, counter) = terminal_and_counter();
        let top = d.panel_foot() as i32;
        let room = 768 - top as u32;
        // Where the pointer asks for which.
        assert_eq!(d.snap_at(500, 400), None);
        assert_eq!(d.snap_at(5000, 400), None); // off the screen
        assert_eq!(d.snap_at(0, 400), Some(Snap::Left));
        assert_eq!(d.snap_at(1023, 400), Some(Snap::Right));
        assert_eq!(d.snap_at(3, top + 5), Some(Snap::TopLeft));
        assert_eq!(d.snap_at(1020, 767), Some(Snap::BottomRight));
        assert_eq!(d.snap_place(Snap::Left), (0, top, 512 - 2, room - TITLE_HEIGHT - 2));
        assert_eq!(d.snap_place(Snap::BottomRight), (512, top + (room / 2) as i32, 512 - 2, room / 2 - TITLE_HEIGHT - 2));
        // Counter's title bar dragged to the left edge and let go.
        let before = *d.window(counter).unwrap();
        let frame = before.frame();
        let (x, y) = (frame.x + 30, frame.y + 10);
        d.pointer(x, y, LEFT);
        d.pointer(0, 400, LEFT);
        let r = d.pointer(0, 400, 0);
        assert_eq!(r.moved, Some((counter, 0, top)));
        assert_eq!(r.resize, Some((counter, 510, room - TITLE_HEIGHT - 2)));
        // Its program answers with that size: it fills the left half
        // (look-1), where before it did not.
        assert!(!d.fills(d.window(counter).unwrap().frame()));
        d.set_size(counter, 510, room - TITLE_HEIGHT - 2);
        assert!(d.fills(d.window(counter).unwrap().frame()));
        for snap in Snap::ALL {
            let (x, y, width, height) = d.snap_place(snap);
            assert!(d.fills(Rect::new(x, y, width + 2 * BORDER, height + TITLE_HEIGHT + 2 * BORDER)), "{snap:?}");
            assert!(!d.fills(Rect::new(x + 1, y, width + 2 * BORDER, height + TITLE_HEIGHT + 2 * BORDER)), "{snap:?} moved");
            assert_eq!(Snap::from_index(snap.index()), Some(snap));
        }
        // Where it was when the drag began is not kept - where it was
        // dragged to, the moment before it snapped, is: its maximise
        // box puts it back there, at its old size.
        let kept = d.window(counter).unwrap().maximised.unwrap();
        assert_eq!((kept.2, kept.3), (before.content.width, before.content.height));
        let back = d.toggle_maximise(counter);
        assert_eq!(back.resize, Some((counter, before.content.width, before.content.height)));
        assert!(d.window(counter).unwrap().maximised.is_none());
    }

    #[test]
    fn a_window_let_go_in_the_panel_is_maximised() {
        let (mut d, _terminal, counter) = terminal_and_counter();
        let frame = d.window(counter).unwrap().frame();
        d.pointer(frame.x + 30, frame.y + 10, LEFT);
        d.pointer(400, 2, LEFT);
        let r = d.pointer(400, 2, 0);
        assert_eq!(r.maximise, Some(counter));
        // Let go lower, on the screen: an ordinary move.
        let (mut d, _terminal, counter) = terminal_and_counter();
        let frame = d.window(counter).unwrap().frame();
        d.pointer(frame.x + 30, frame.y + 10, LEFT);
        let r = d.pointer(frame.x + 60, frame.y + 40, 0);
        assert_eq!((r.maximise, r.resize), (None, None));
    }

    #[test]
    fn virtual_desktops_show_only_their_own_windows() {
        let (mut d, terminal, counter) = terminal_and_counter();
        assert_eq!(d.desk(), 0);
        // Counter, focused, sent to desktop 1: gone from this one's
        // screen, task bar and Alt+Tab; the focus to the terminal.
        let r = d.send_to_desk(counter, 1);
        assert_eq!(r.focus, Some((Some(counter), terminal)));
        let c = *d.window(counter).unwrap();
        assert!(c.away && c.hidden() && !c.minimised);
        assert_eq!(d.at(c.content.x + 5, c.content.y + 5).map(|(id, _)| id), Some(terminal));
        assert_eq!(d.tasks().map(|(id, _)| id).collect::<alloc::vec::Vec<_>>(), [terminal]);
        assert_eq!(d.next_window(), Some(terminal));
        // Desktop 1: counter there, with the focus; the terminal away.
        let r = d.switch_desk(1);
        assert_eq!(r.focus, Some((Some(terminal), counter)));
        assert!(d.window(terminal).unwrap().away && !d.window(counter).unwrap().away);
        assert_eq!(d.tasks().map(|(id, _)| id).collect::<alloc::vec::Vec<_>>(), [counter]);
        // Desktop 2, empty: the focus to none, its program told.
        let r = d.switch_desk(2);
        assert_eq!((r.focus, r.blurred, d.focus()), (None, Some(counter), None));
        assert_eq!(d.tasks().count(), 0);
        assert_eq!(d.next_window(), None);
        // A window opened here is on desktop 2.
        let (third, _) = d.open(b"calc", 200, 100, true, None).unwrap();
        assert_eq!((d.window(third).unwrap().desk, d.focus()), (2, Some(third)));
        // Past the last, or the same: nothing.
        assert_eq!(d.switch_desk(DESKS), Response::default());
        assert_eq!(d.switch_desk(2), Response::default());
        assert_eq!(d.send_to_desk(third, DESKS), Response::default());
        // Back to 0: only the terminal shown.
        d.switch_desk(0);
        assert_eq!(d.tasks().map(|(id, _)| id).collect::<alloc::vec::Vec<_>>(), [terminal]);
        assert_eq!(d.focus(), Some(terminal));
    }
}
