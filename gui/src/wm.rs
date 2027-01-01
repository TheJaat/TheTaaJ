//! Between the window server and the window manager (K?-window-manager).
//!
//! The window server (`display`) owns the screen: it draws the windows,
//! numbers them, talks to their programs and makes characters of the
//! keys. The window manager (`wm`) decides what the pointer does to them
//! - which window a press raises and focuses, where a dragged window
//! goes, which close box was clicked, whose content a press belongs to -
//! and where a new window opens. Each keeps a `Desktop`: the manager's
//! decides, the server's is a copy of what was decided, which it draws.
//!
//! Two channels, one each way. The server tells the manager
//! (`Report`): a window opened, closed, or given the focus by the server
//! itself (a new window has it at once); and where the pointer is. The
//! manager tells the server (`Decision`): place, raise, focus a window;
//! deliver a pointer report to its program; ask its program to close it;
//! a drag ended.
//!
//! A manager that starts says `Decision::Hello`, and the server tells it
//! the screen's size (`Report::Reset`), then every window it has, bottom
//! first, where it is (`Report::Existing`), and which has the focus: a manager started again
//! after a crash finds the screen as it was. A server that starts says
//! `Report::Reset` too: the windows the manager knew are gone.
//!
//! Each message is one byte for its kind, then little-endian numbers:
//! pure logic, tested on the host.

use alloc::vec::Vec;

use crate::desktop::{Desktop, Id};

/// The longest message either way.
pub const MESSAGE_MAX: usize = 32;

const OPENED: u8 = 1;
const CLOSED: u8 = 2;
const FOCUSED: u8 = 3;
const POINTER: u8 = 4;
const RESET: u8 = 5;
const CRASH: u8 = 6;
const EXISTING: u8 = 7;
const SIZED: u8 = 8;
const SHORTCUT: u8 = 9;
const MOTION: u8 = 10;
const MENU_ENTRIES: u8 = 11;
const TRANSIENT: u8 = 12;

const HELLO: u8 = 1;
const PLACE: u8 = 2;
const RAISE: u8 = 3;
const FOCUS: u8 = 4;
const DELIVER: u8 = 5;
const CLOSE: u8 = 6;
const MOVED: u8 = 7;
const MINIMISE: u8 = 8;
const RESTORE: u8 = 9;
const RESIZE: u8 = 10;
const MENU: u8 = 11;
const LAUNCH: u8 = 12;
const KEY_MODE: u8 = 13;
const DESK: u8 = 14;
const SEND_TO_DESK: u8 = 15;
const HOVER: u8 = 16;
const TASK_LIST: u8 = 17;

/// From the window server to the window manager.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Report {
    /// A window opened: its number, its content's size, whether it may be
    /// closed, and where its frame is to go - None: where the manager
    /// puts windows. On top, with the focus.
    Opened { id: Id, width: u32, height: u32, closable: bool, at: Option<(i32, i32)> },
    /// A window that is already on the screen, where it is - told to a
    /// new manager, bottom first: it is taken as it is, and nothing is
    /// decided about it (as `Opened` was at first, the focus moved to
    /// each in turn - bug 1).
    Existing { id: Id, width: u32, height: u32, closable: bool, x: i32, y: i32, minimised: bool, desk: u8 },
    /// A window's program answered a resize (K40): its content is now
    /// this size - the one asked, or near it.
    Sized { id: Id, width: u32, height: u32 },
    /// A window is gone: its program closed it, or ended.
    Closed { id: Id },
    /// The server gave this window the focus (when telling a new manager
    /// which window has it).
    Focused { id: Id },
    /// The pointer is at (x, y) on the screen, with these buttons held.
    Pointer { x: i32, y: i32, buttons: u8 },
    /// No windows, on a screen this big: the server has just started,
    /// or is about to tell a new manager the windows it has - and how
    /// many windows the cascade has placed, so that the next goes where
    /// it would have (K40's bug 1), and how many entries the panel's
    /// menu has (K119), and which virtual desktop is shown (K233).
    Reset { width: u32, height: u32, cascaded: u32, menu: u8, desk: u8 },
    /// A key the server keeps for the system (K127): everything the
    /// pointer does to the windows has a key too.
    Shortcut(Shortcut),
    /// A test: the manager crashes (the shell's `display crash wm`), to
    /// show that the screen stays and a new manager finds it as it was.
    Crash,
    /// A window's program asked for every move of the pointer over its
    /// content, or no longer (`Window::motion`) - told to a new manager
    /// after the window's `Existing`.
    Motion { id: Id, on: bool },
    /// The panel's menu has this many entries now (K275, k275-menu-1):
    /// the display reads them from /system as the menu opens, and a
    /// package put in use since adds one. Only the count changes - the
    /// windows stay as they are, which a `Reset` would throw away.
    MenuEntries { count: u8 },
    /// A window is a dialog of another (K233, k233-popup-1): kept just
    /// above it, put away and carried to other desks with it - told after
    /// its `Opened`, and to a new manager after the `Existing` of both.
    Transient { id: Id, parent: Id },
}

/// The keys the server keeps for the system (K127), and what they ask.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shortcut {
    /// Alt+Tab: the next window by number gets the focus, on top -
    /// brought back if it was put away.
    Cycle,
    /// The window with the focus maximised, or put back (Alt+F10).
    Maximise,
    /// ... put away (Alt+F9).
    Minimise,
    /// ... its program asked to close it (Alt+F4).
    Close,
    /// The panel's menu opened, or closed (Ctrl+Escape).
    Menu,
    /// The menu's entry `n` chosen (a digit, 1 for the first, while it is
    /// open).
    Choose(u8),
    /// The menu closed, or the list behind "+N" (Escape, or any key
    /// not the list's, while it is open).
    Dismiss,
    /// The window chosen in the list behind "+N" (Enter on its row,
    /// many-windows-2): by its number, not its row, so that a list that
    /// changed meanwhile picks nothing wrong.
    Pick(Id),
    /// The window with the focus moved by keys (Alt+F7), or resized
    /// (Alt+F8): the arrows then move it or change its size, a step at a
    /// time; Enter ends it there, Escape puts it back as it was.
    KeyMove,
    KeyResize,
    /// An arrow while moving or resizing by keys: (-1, 0) is left.
    Step(i8, i8),
    /// Enter (true: done) or Escape (false: put back).
    EndKeys(bool),
    /// The next or the previous virtual desktop, round (K233):
    /// Ctrl+Alt+Right (1) or Left (-1).
    Desk(i8),
    /// ... with the window that has the focus carried along:
    /// Ctrl+Alt+Shift+Right or Left.
    CarryToDesk(i8),
    /// The window with the focus snapped (K233): Super+Left or Right, a
    /// half; Super+Up, all the room below the panel.
    Snap(crate::desktop::Snap),
    /// Super+Down: a snapped or maximised window put back where it was;
    /// any other, put away.
    Unsnap,
}

/// How far an arrow moves a window, or changes its size (K127).
pub const KEY_STEP: i32 = 16;

/// Moving or resizing a window by keys: which, how, and where it was.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct KeyMode {
    id: Id,
    resizing: bool,
    /// Its frame's corner and content's size when it began.
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    /// The size asked for so far, while resizing.
    to: (u32, u32),
}

/// From the window manager to the window server.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    /// The manager has just started: tell it the windows.
    Hello,
    /// This window's frame goes to (x, y).
    Place { id: Id, x: i32, y: i32 },
    /// This window goes on top.
    Raise { id: Id },
    /// This window gets the focus: the keys go to it.
    Focus { id: Id },
    /// A pointer report for this window's program, in its content's
    /// coordinates.
    Deliver { id: Id, x: i32, y: i32, buttons: u8 },
    /// Its close box was clicked: ask its program to close it.
    Close { id: Id },
    /// A drag by its title bar ended, its frame at (x, y).
    Moved { id: Id, x: i32, y: i32 },
    /// This window is put away (K40): its minimise box, or its task bar
    /// button.
    Minimise { id: Id },
    /// This window is brought back (K40): its task bar button.
    Restore { id: Id },
    /// Its grip was dragged (K40): ask its program for this content size.
    Resize { id: Id, width: u32, height: u32 },
    /// The panel's menu opens, or closes (K119).
    Menu { open: bool },
    /// The menu's entry `entry` was chosen: start that program (K119).
    Launch { entry: u8 },
    /// Moving or resizing by keys began, or ended (K127): while it is
    /// on, the server gives the manager the arrows, Enter and Escape.
    KeyMode { on: bool },
    /// Virtual desktop `desk` is shown (K233).
    Desk { desk: u8 },
    /// This window goes to virtual desktop `desk` (K233).
    SendToDesk { id: Id, desk: u8 },
    /// A move with no button held, for a window that asked for every
    /// move (`Window::motion`), in its content's coordinates: apart from
    /// `Deliver`, so that the server sends only a frame's last.
    Hover { id: Id, x: i32, y: i32 },
    /// The list of the windows with no task bar button opens, or closes
    /// (many-windows-2): "+N" pressed, a row chosen, a press elsewhere.
    TaskList { open: bool },
}

/// The window manager's mind: its `Desktop`, and what each report from
/// the server makes it decide. Pure logic - `wm` is this, and two
/// channels.
pub struct Manager {
    desktop: Desktop,
    keys: Option<KeyMode>,
}

impl Manager {
    /// A manager that knows no screen yet: it waits for `Reset`.
    pub fn new() -> Manager {
        Manager { desktop: Desktop::new(0, 0), keys: None }
    }

    /// Its copy of the screen.
    pub fn desktop(&self) -> &Desktop {
        &self.desktop
    }

    /// What a report from the server makes the manager decide.
    pub fn report(&mut self, report: Report) -> Vec<Decision> {
        let mut decisions = Vec::new();
        match report {
            Report::Reset { width, height, cascaded, menu, desk } => {
                self.desktop = Desktop::new(width, height);
                self.desktop.set_cascaded(cascaded);
                self.desktop.set_menu_entries(usize::from(menu));
                self.desktop.switch_desk(desk);
            }
            Report::Shortcut(shortcut) => self.shortcut(shortcut, &mut decisions),
            // The program's to do (it panics); nothing to decide.
            Report::Crash => {}
            Report::Motion { id, on } => self.desktop.set_motion(id, on),
            Report::Transient { id, parent } => {
                // Just opened, on top: its parent comes up under it, as on
                // the server's copy. Told to a new manager (after
                // `Existing`) the family is together already and nothing
                // moves.
                let on_top = self.desktop.stack().last().is_some_and(|window| window.id == id);
                if self.desktop.set_parent(id, parent) && on_top {
                    self.desktop.bring_to_top(id);
                }
            }
            // The rows a click or a digit can choose (K275). None left
            // with the menu open: closed, as the server's copy then is.
            Report::MenuEntries { count } => {
                self.desktop.set_menu_entries(usize::from(count));
                if count == 0 && self.desktop.set_menu(false).menu.is_some() {
                    decisions.push(Decision::Menu { open: false });
                }
            }
            Report::Opened { id, width, height, closable, at } => {
                // On top, with the focus - the server shows it so at once;
                // where it goes is the manager's to say.
                if self.desktop.open_as(id, b"", width, height, closable, at).is_ok() {
                    if let Some(window) = self.desktop.window(id) {
                        let frame = window.frame();
                        decisions.push(Decision::Place { id, x: frame.x, y: frame.y });
                    }
                    decisions.push(Decision::Focus { id });
                }
            }
            Report::Existing { id, width, height, closable, x, y, minimised, desk } => {
                let _ = self.desktop.open_as(id, b"", width, height, closable, Some((x, y)));
                if minimised {
                    self.desktop.minimise(id);
                }
                self.desktop.send_to_desk(id, desk);
            }
            Report::Sized { id, width, height } => {
                self.desktop.set_size(id, width, height);
            }
            Report::Closed { id } => {
                let response = self.desktop.close(id);
                if let Some((_, to)) = response.focus {
                    decisions.push(Decision::Focus { id: to });
                }
            }
            Report::Focused { id } => {
                self.desktop.focus_on(id);
            }
            Report::Pointer { x, y, buttons } => {
                let before = self.layout();
                let response = self.desktop.pointer(x, y, buttons);
                self.follow(&before, response, &mut decisions);
            }
        }
        decisions
    }

    /// What a response of the manager's `Desktop` decides, `before` the
    /// layout it changed: a press of the pointer, or a window chosen
    /// from the list behind "+N" (many-windows-2).
    fn follow(&mut self, before: &[(Id, i32, i32)], response: crate::desktop::Response, decisions: &mut Vec<Decision>) {
        let after = self.layout();
        // The list behind "+N" opened or closed (many-windows-2): first,
        // so that the server draws what it covered as the window it
        // chose comes forward.
        if let Some(open) = response.task_list {
            decisions.push(Decision::TaskList { open });
        }
        // Put away, or brought back (K40): first, so that the
        // raise and the focus below find it as it is now.
        if let Some(id) = response.minimised {
            decisions.push(Decision::Minimise { id });
        }
        if let Some(id) = response.restored {
            decisions.push(Decision::Restore { id });
        }
        // Raised: the top is another window.
        if let (Some(&(top, ..)), Some(&(was, ..))) = (after.last(), before.last()) {
            if top != was {
                decisions.push(Decision::Raise { id: top });
            }
        }
        // Moved: a frame somewhere else.
        for &(id, x, y) in &after {
            if before.iter().any(|&(old, ox, oy)| old == id && (ox, oy) != (x, y)) {
                decisions.push(Decision::Place { id, x, y });
            }
        }
        if let Some((_, to)) = response.focus {
            decisions.push(Decision::Focus { id: to });
        }
        if let Some((id, x, y, buttons)) = response.deliver {
            decisions.push(Decision::Deliver { id, x, y, buttons });
        }
        if let Some((id, x, y)) = response.hover {
            decisions.push(Decision::Hover { id, x, y });
        }
        if let Some((id, x, y)) = response.moved {
            decisions.push(Decision::Moved { id, x, y });
        }
        if let Some(id) = response.close {
            decisions.push(Decision::Close { id });
        }
        if let Some((id, width, height)) = response.resize {
            decisions.push(Decision::Resize { id, width, height });
        }
        if let Some(id) = response.maximise {
            self.maximise(id, decisions);
        }
        if let Some(open) = response.menu {
            decisions.push(Decision::Menu { open });
        }
        if let Some(entry) = response.launch {
            decisions.push(Decision::Launch { entry: entry as u8 });
        }
    }

    /// Maximised, or put back (K119): moved, and its program asked for
    /// the size.
    fn maximise(&mut self, id: Id, decisions: &mut Vec<Decision>) {
        let response = self.desktop.toggle_maximise(id);
        if let Some((id, x, y)) = response.moved {
            decisions.push(Decision::Place { id, x, y });
        }
        if let Some((id, width, height)) = response.resize {
            decisions.push(Decision::Resize { id, width, height });
        }
    }

    /// A key the server keeps (K127): what the pointer would have done.
    fn shortcut(&mut self, shortcut: Shortcut, decisions: &mut Vec<Decision>) {
        let focus = self.desktop.focus();
        match shortcut {
            Shortcut::Cycle => {
                let Some(id) = self.desktop.next_window() else { return };
                if self.desktop.window(id).is_some_and(|window| window.minimised) {
                    self.desktop.restore(id);
                    decisions.push(Decision::Restore { id });
                } else {
                    self.desktop.bring_to_top(id);
                    self.desktop.focus_on(id);
                }
                decisions.push(Decision::Raise { id });
                decisions.push(Decision::Focus { id });
            }
            Shortcut::Maximise => {
                if let Some(id) = focus {
                    self.maximise(id, decisions);
                }
            }
            Shortcut::Minimise => {
                if let Some(id) = focus {
                    let response = self.desktop.minimise(id);
                    if response.minimised.is_some() {
                        decisions.push(Decision::Minimise { id });
                    }
                    if let Some((_, to)) = response.focus {
                        decisions.push(Decision::Focus { id: to });
                    }
                }
            }
            Shortcut::Close => {
                if let Some(id) = focus.filter(|&id| self.desktop.window(id).is_some_and(|window| window.closable)) {
                    decisions.push(Decision::Close { id });
                }
            }
            Shortcut::Menu => {
                // The list behind "+N" gives way to the menu (many-windows-2).
                if self.desktop.set_task_list(false).task_list.is_some() {
                    decisions.push(Decision::TaskList { open: false });
                }
                let open = !self.desktop.menu_open();
                if let Some(open) = self.desktop.set_menu(open).menu {
                    decisions.push(Decision::Menu { open });
                }
            }
            Shortcut::Choose(n) => {
                if self.desktop.menu_open() && self.desktop.menu().any(|(entry, _)| entry == usize::from(n)) {
                    self.desktop.set_menu(false);
                    decisions.push(Decision::Menu { open: false });
                    decisions.push(Decision::Launch { entry: n });
                }
            }
            Shortcut::Dismiss => {
                let menu = self.desktop.set_menu(false).menu.is_some();
                if menu {
                    decisions.push(Decision::Menu { open: false });
                }
                // The list closed in the answer even when it is closed
                // here already (many-windows-2's review): the server's
                // copy may be open while this one is not - each closes
                // its own when the windows change, and the server tells
                // of a closed window after closing it - and then nothing
                // here would ever close the server's. Harmless when both
                // agree: the server changes nothing, and says nothing.
                // Not for the menu's Escape: the server's list is closed
                // whenever its menu is open (the menu closes the list).
                if self.desktop.set_task_list(false).task_list.is_some() || !menu {
                    decisions.push(Decision::TaskList { open: false });
                }
            }
            Shortcut::Pick(id) => {
                let before = self.layout();
                let response = self.desktop.task_list_pick(id);
                // As Dismiss: a Pick of a window this copy's list does not
                // show (closed here, or changed) still closes the server's.
                if response.task_list.is_none() {
                    self.desktop.set_task_list(false);
                    decisions.push(Decision::TaskList { open: false });
                }
                self.follow(&before, response, decisions);
            }
            Shortcut::KeyMove | Shortcut::KeyResize => {
                let Some(window) = focus.and_then(|id| self.desktop.window(id)).filter(|w| !w.minimised).copied() else { return };
                if self.keys.is_some() {
                    return;
                }
                let frame = window.frame();
                let size = (window.content.width, window.content.height);
                self.keys = Some(KeyMode { id: window.id, resizing: shortcut == Shortcut::KeyResize, x: frame.x, y: frame.y, width: size.0, height: size.1, to: size });
                decisions.push(Decision::KeyMode { on: true });
            }
            Shortcut::Step(dx, dy) => {
                let Some(mode) = self.keys.as_mut() else { return };
                let Some(window) = self.desktop.window(mode.id).copied() else {
                    self.keys = None;
                    decisions.push(Decision::KeyMode { on: false });
                    return;
                };
                let (dx, dy) = (i32::from(dx) * KEY_STEP, i32::from(dy) * KEY_STEP);
                if mode.resizing {
                    // Asked for at the end; the size kept to what a grip
                    // could ask for.
                    let room = self.desktop.screen();
                    let grow = |from: u32, by: i32, least: u32, most: u32| (i64::from(from) + i64::from(by)).clamp(i64::from(least), i64::from(most.max(least))) as u32;
                    mode.to = (grow(mode.to.0, dx, crate::desktop::MIN_WIDTH, room.width - 2), grow(mode.to.1, dy, crate::desktop::MIN_HEIGHT, room.height));
                } else {
                    let frame = window.frame();
                    self.desktop.place(mode.id, frame.x + dx, frame.y + dy);
                    if let Some(moved) = self.desktop.window(mode.id) {
                        let frame = moved.frame();
                        decisions.push(Decision::Place { id: mode.id, x: frame.x, y: frame.y });
                    }
                }
            }
            Shortcut::Desk(step) | Shortcut::CarryToDesk(step) => {
                // Not while a window is moved by keys: it would be left
                // behind on the desktop it was on, still being moved.
                if self.keys.is_some() {
                    return;
                }
                let desks = i32::from(crate::desktop::DESKS);
                let to = (i32::from(self.desktop.desk()) + i32::from(step)).rem_euclid(desks) as u8;
                let carried = focus.filter(|_| matches!(shortcut, Shortcut::CarryToDesk(_)));
                if let Some(id) = carried {
                    self.desktop.send_to_desk(id, to);
                    decisions.push(Decision::SendToDesk { id, desk: to });
                }
                let response = self.desktop.switch_desk(to);
                decisions.push(Decision::Desk { desk: to });
                if let Some(id) = carried {
                    self.desktop.bring_to_top(id);
                    self.desktop.focus_on(id);
                    decisions.push(Decision::Raise { id });
                    decisions.push(Decision::Focus { id });
                } else if let Some((_, to)) = response.focus {
                    decisions.push(Decision::Focus { id: to });
                }
            }
            // Not while a window is moved or resized by keys: that mode
            // has the window, and puts it back on Escape.
            Shortcut::Snap(snap) => {
                let Some(id) = focus.filter(|_| self.keys.is_none()) else { return };
                let response = self.desktop.snap(id, snap);
                if let Some((id, x, y)) = response.moved {
                    decisions.push(Decision::Place { id, x, y });
                }
                if let Some((id, width, height)) = response.resize {
                    decisions.push(Decision::Resize { id, width, height });
                }
            }
            Shortcut::Unsnap => {
                let Some(id) = focus.filter(|_| self.keys.is_none()) else { return };
                if self.desktop.window(id).is_some_and(|window| window.maximised.is_some()) {
                    self.maximise(id, decisions);
                } else {
                    self.shortcut(Shortcut::Minimise, decisions);
                }
            }
            Shortcut::EndKeys(done) => {
                let Some(mode) = self.keys.take() else { return };
                decisions.push(Decision::KeyMode { on: false });
                if self.desktop.window(mode.id).is_none() {
                    return;
                }
                match (done, mode.resizing) {
                    (true, true) if mode.to != (mode.width, mode.height) => decisions.push(Decision::Resize { id: mode.id, width: mode.to.0, height: mode.to.1 }),
                    (true, false) => {
                        if let Some(frame) = self.desktop.window(mode.id).map(|w| w.frame()) {
                            decisions.push(Decision::Moved { id: mode.id, x: frame.x, y: frame.y });
                        }
                    }
                    // Escape: put back where it was.
                    (false, false) => {
                        self.desktop.place(mode.id, mode.x, mode.y);
                        decisions.push(Decision::Place { id: mode.id, x: mode.x, y: mode.y });
                    }
                    _ => {}
                }
            }
        }
    }

    /// Every window's number and frame's corner, bottom first.
    fn layout(&self) -> Vec<(Id, i32, i32)> {
        self.desktop.stack().map(|window| (window.id, window.frame().x, window.frame().y)).collect()
    }
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

/// Little-endian numbers, one after another.
struct Writer<'a> {
    out: &'a mut [u8; MESSAGE_MAX],
    length: usize,
}

impl Writer<'_> {
    fn byte(mut self, byte: u8) -> Self {
        self.out[self.length] = byte;
        self.length += 1;
        self
    }
    fn u32(mut self, value: u32) -> Self {
        self.out[self.length..self.length + 4].copy_from_slice(&value.to_le_bytes());
        self.length += 4;
        self
    }
    fn i32(self, value: i32) -> Self {
        self.u32(value as u32)
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.bytes.split_first()?;
        self.bytes = rest;
        Some(first)
    }
    fn u32(&mut self) -> Option<u32> {
        let (number, rest) = self.bytes.split_first_chunk::<4>()?;
        self.bytes = rest;
        Some(u32::from_le_bytes(*number))
    }
    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|value| value as i32)
    }
    /// Everything was read: a message with bytes over is not one.
    fn end<T>(&self, value: T) -> Option<T> {
        self.bytes.is_empty().then_some(value)
    }
}

impl Report {
    /// The message, in `out`; its length.
    pub fn encode(&self, out: &mut [u8; MESSAGE_MAX]) -> usize {
        let writer = Writer { out, length: 0 };
        let writer = match *self {
            Report::Opened { id, width, height, closable, at } => {
                let writer = writer.byte(OPENED).u32(id).u32(width).u32(height).byte(u8::from(closable));
                match at {
                    Some((x, y)) => writer.byte(1).i32(x).i32(y),
                    None => writer.byte(0),
                }
            }
            Report::Existing { id, width, height, closable, x, y, minimised, desk } => {
                writer.byte(EXISTING).u32(id).u32(width).u32(height).byte(u8::from(closable)).i32(x).i32(y).byte(u8::from(minimised)).byte(desk)
            }
            Report::Sized { id, width, height } => writer.byte(SIZED).u32(id).u32(width).u32(height),
            Report::Closed { id } => writer.byte(CLOSED).u32(id),
            Report::Focused { id } => writer.byte(FOCUSED).u32(id),
            Report::Pointer { x, y, buttons } => writer.byte(POINTER).i32(x).i32(y).byte(buttons),
            Report::Reset { width, height, cascaded, menu, desk } => writer.byte(RESET).u32(width).u32(height).u32(cascaded).byte(menu).byte(desk),
            Report::Shortcut(shortcut) => {
                let (kind, n) = match shortcut {
                    Shortcut::Cycle => (1, 0),
                    Shortcut::Maximise => (2, 0),
                    Shortcut::Minimise => (3, 0),
                    Shortcut::Close => (4, 0),
                    Shortcut::Menu => (5, 0),
                    Shortcut::Choose(n) => (6, n),
                    Shortcut::Dismiss => (7, 0),
                    Shortcut::KeyMove => (8, 0),
                    Shortcut::KeyResize => (9, 0),
                    // Each way's step, -1, 0 or 1, kept in two bits.
                    Shortcut::Step(dx, dy) => (10, ((dx + 1) as u8) | (((dy + 1) as u8) << 2)),
                    Shortcut::EndKeys(done) => (11, u8::from(done)),
                    // The step, -1 or 1, as 0 or 2.
                    Shortcut::Desk(step) => (12, (step.signum() + 1) as u8),
                    Shortcut::CarryToDesk(step) => (13, (step.signum() + 1) as u8),
                    Shortcut::Snap(snap) => (14, snap.index()),
                    Shortcut::Unsnap => (15, 0),
                    // The window's number after (many-windows-2).
                    Shortcut::Pick(_) => (16, 0),
                };
                let writer = writer.byte(SHORTCUT).byte(kind).byte(n);
                match shortcut {
                    Shortcut::Pick(id) => writer.u32(id),
                    _ => writer,
                }
            }
            Report::Crash => writer.byte(CRASH),
            Report::Motion { id, on } => writer.byte(MOTION).u32(id).byte(u8::from(on)),
            Report::MenuEntries { count } => writer.byte(MENU_ENTRIES).byte(count),
            Report::Transient { id, parent } => writer.byte(TRANSIENT).u32(id).u32(parent),
        };
        writer.length
    }

    pub fn decode(bytes: &[u8]) -> Option<Report> {
        let mut reader = Reader { bytes };
        let report = match reader.byte()? {
            OPENED => {
                let (id, width, height, closable) = (reader.u32()?, reader.u32()?, reader.u32()?, reader.byte()?);
                let at = match reader.byte()? {
                    0 => None,
                    1 => Some((reader.i32()?, reader.i32()?)),
                    _ => return None,
                };
                Report::Opened { id, width, height, closable: closable != 0, at }
            }
            EXISTING => {
                let (id, width, height, closable) = (reader.u32()?, reader.u32()?, reader.u32()?, reader.byte()?);
                let (x, y) = (reader.i32()?, reader.i32()?);
                Report::Existing { id, width, height, closable: closable != 0, x, y, minimised: reader.byte()? != 0, desk: reader.byte()? }
            }
            SIZED => Report::Sized { id: reader.u32()?, width: reader.u32()?, height: reader.u32()? },
            CLOSED => Report::Closed { id: reader.u32()? },
            FOCUSED => Report::Focused { id: reader.u32()? },
            POINTER => Report::Pointer { x: reader.i32()?, y: reader.i32()?, buttons: reader.byte()? },
            RESET => Report::Reset { width: reader.u32()?, height: reader.u32()?, cascaded: reader.u32()?, menu: reader.byte()?, desk: reader.byte()? },
            SHORTCUT => {
                let (kind, n) = (reader.byte()?, reader.byte()?);
                Report::Shortcut(match (kind, n) {
                    (1, 0) => Shortcut::Cycle,
                    (2, 0) => Shortcut::Maximise,
                    (3, 0) => Shortcut::Minimise,
                    (4, 0) => Shortcut::Close,
                    (5, 0) => Shortcut::Menu,
                    (6, n) => Shortcut::Choose(n),
                    (7, 0) => Shortcut::Dismiss,
                    (8, 0) => Shortcut::KeyMove,
                    (9, 0) => Shortcut::KeyResize,
                    (10, n) if n & 3 <= 2 && (n >> 2) <= 2 => Shortcut::Step((n & 3) as i8 - 1, (n >> 2) as i8 - 1),
                    (11, n @ 0..=1) => Shortcut::EndKeys(n == 1),
                    (12, n @ (0 | 2)) => Shortcut::Desk(n as i8 - 1),
                    (13, n @ (0 | 2)) => Shortcut::CarryToDesk(n as i8 - 1),
                    (14, n) => Shortcut::Snap(crate::desktop::Snap::from_index(n)?),
                    (15, 0) => Shortcut::Unsnap,
                    (16, 0) => Shortcut::Pick(reader.u32()?),
                    _ => return None,
                })
            }
            CRASH => Report::Crash,
            MOTION => match (reader.u32()?, reader.byte()?) {
                (id, 0) => Report::Motion { id, on: false },
                (id, 1) => Report::Motion { id, on: true },
                _ => return None,
            },
            MENU_ENTRIES => Report::MenuEntries { count: reader.byte()? },
            TRANSIENT => Report::Transient { id: reader.u32()?, parent: reader.u32()? },
            _ => return None,
        };
        reader.end(report)
    }
}

impl Decision {
    /// The message, in `out`; its length.
    pub fn encode(&self, out: &mut [u8; MESSAGE_MAX]) -> usize {
        let writer = Writer { out, length: 0 };
        let writer = match *self {
            Decision::Hello => writer.byte(HELLO),
            Decision::Place { id, x, y } => writer.byte(PLACE).u32(id).i32(x).i32(y),
            Decision::Raise { id } => writer.byte(RAISE).u32(id),
            Decision::Focus { id } => writer.byte(FOCUS).u32(id),
            Decision::Deliver { id, x, y, buttons } => writer.byte(DELIVER).u32(id).i32(x).i32(y).byte(buttons),
            Decision::Close { id } => writer.byte(CLOSE).u32(id),
            Decision::Moved { id, x, y } => writer.byte(MOVED).u32(id).i32(x).i32(y),
            Decision::Minimise { id } => writer.byte(MINIMISE).u32(id),
            Decision::Restore { id } => writer.byte(RESTORE).u32(id),
            Decision::Resize { id, width, height } => writer.byte(RESIZE).u32(id).u32(width).u32(height),
            Decision::Menu { open } => writer.byte(MENU).byte(u8::from(open)),
            Decision::Launch { entry } => writer.byte(LAUNCH).byte(entry),
            Decision::KeyMode { on } => writer.byte(KEY_MODE).byte(u8::from(on)),
            Decision::Desk { desk } => writer.byte(DESK).byte(desk),
            Decision::SendToDesk { id, desk } => writer.byte(SEND_TO_DESK).u32(id).byte(desk),
            Decision::Hover { id, x, y } => writer.byte(HOVER).u32(id).i32(x).i32(y),
            Decision::TaskList { open } => writer.byte(TASK_LIST).byte(u8::from(open)),
        };
        writer.length
    }

    pub fn decode(bytes: &[u8]) -> Option<Decision> {
        let mut reader = Reader { bytes };
        let decision = match reader.byte()? {
            HELLO => Decision::Hello,
            PLACE => Decision::Place { id: reader.u32()?, x: reader.i32()?, y: reader.i32()? },
            RAISE => Decision::Raise { id: reader.u32()? },
            FOCUS => Decision::Focus { id: reader.u32()? },
            DELIVER => Decision::Deliver { id: reader.u32()?, x: reader.i32()?, y: reader.i32()?, buttons: reader.byte()? },
            CLOSE => Decision::Close { id: reader.u32()? },
            MOVED => Decision::Moved { id: reader.u32()?, x: reader.i32()?, y: reader.i32()? },
            MINIMISE => Decision::Minimise { id: reader.u32()? },
            RESTORE => Decision::Restore { id: reader.u32()? },
            RESIZE => Decision::Resize { id: reader.u32()?, width: reader.u32()?, height: reader.u32()? },
            MENU => match reader.byte()? {
                0 => Decision::Menu { open: false },
                1 => Decision::Menu { open: true },
                _ => return None,
            },
            LAUNCH => Decision::Launch { entry: reader.byte()? },
            KEY_MODE => match reader.byte()? {
                0 => Decision::KeyMode { on: false },
                1 => Decision::KeyMode { on: true },
                _ => return None,
            },
            DESK => Decision::Desk { desk: reader.byte()? },
            SEND_TO_DESK => Decision::SendToDesk { id: reader.u32()?, desk: reader.byte()? },
            HOVER => Decision::Hover { id: reader.u32()?, x: reader.i32()?, y: reader.i32()? },
            TASK_LIST => match reader.byte()? {
                0 => Decision::TaskList { open: false },
                1 => Decision::TaskList { open: true },
                _ => return None,
            },
            _ => return None,
        };
        reader.end(decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report_again(report: Report) -> Option<Report> {
        let mut out = [0u8; MESSAGE_MAX];
        let length = report.encode(&mut out);
        Report::decode(&out[..length])
    }

    fn decision_again(decision: Decision) -> Option<Decision> {
        let mut out = [0u8; MESSAGE_MAX];
        let length = decision.encode(&mut out);
        Decision::decode(&out[..length])
    }

    #[test]
    fn every_report_comes_back_as_it_went() {
        for report in [
            Report::Opened { id: 3, width: 780, height: 412, closable: true, at: None },
            Report::Opened { id: 1, width: 984, height: 632, closable: false, at: Some((19, 80)) },
            Report::Opened { id: 7, width: 1, height: 1, closable: true, at: Some((-40, -5)) },
            Report::Existing { id: 5, width: 780, height: 412, closable: true, x: -3, y: 40, minimised: true, desk: 0 },
            Report::Sized { id: 2, width: 300, height: 150 },
            Report::Closed { id: 2 },
            Report::Focused { id: 4 },
            Report::Pointer { x: 600, y: -3, buttons: 5 },
            Report::Reset { width: 1024, height: 768, cascaded: 0, menu: 2, desk: 0 },
            Report::Shortcut(Shortcut::Cycle),
            Report::Shortcut(Shortcut::Desk(1)),
            Report::Shortcut(Shortcut::Desk(-1)),
            Report::Shortcut(Shortcut::CarryToDesk(-1)),
            Report::Shortcut(Shortcut::Snap(crate::desktop::Snap::Left)),
            Report::Shortcut(Shortcut::Snap(crate::desktop::Snap::Full)),
            Report::Shortcut(Shortcut::Unsnap),
            Report::Existing { id: 6, width: 100, height: 50, closable: true, x: 0, y: 48, minimised: false, desk: 3 },
            Report::Reset { width: 800, height: 600, cascaded: 2, menu: 1, desk: 2 },
            Report::Shortcut(Shortcut::Maximise),
            Report::Shortcut(Shortcut::Minimise),
            Report::Shortcut(Shortcut::Close),
            Report::Shortcut(Shortcut::Menu),
            Report::Shortcut(Shortcut::Choose(3)),
            Report::Shortcut(Shortcut::Dismiss),
            Report::Shortcut(Shortcut::Pick(0x1234_5678)),
            Report::Shortcut(Shortcut::Pick(1)),
            Report::Crash,
            Report::Motion { id: 3, on: true },
            Report::Motion { id: 3, on: false },
            Report::MenuEntries { count: 0 },
            Report::MenuEntries { count: 9 },
            Report::MenuEntries { count: 255 },
            Report::Transient { id: 9, parent: 0xFFFF_FFFF },
        ] {
            assert_eq!(report_again(report), Some(report));
        }
    }

    /// k233-popup-1: a dialog told the manager - its copy keeps it above
    /// its parent when a click raises the parent, as the server's does.
    #[test]
    fn a_dialog_told_the_manager_comes_forward_with_its_parent() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: Some((300, 300)) });
        manager.report(Report::Opened { id: 4, width: 100, height: 100, closable: true, at: Some((600, 500)) });
        // Counter's dialog, opened while another window is over counter:
        // counter comes up under it.
        manager.report(Report::Opened { id: 3, width: 100, height: 50, closable: true, at: Some((350, 330)) });
        manager.report(Report::Transient { id: 3, parent: 2 });
        assert_eq!(manager.desktop().window(3).unwrap().parent, Some(2));
        assert_eq!(manager.desktop().stack().map(|w| w.id).collect::<Vec<_>>(), [4, 2, 3]);
        // Told again (a new manager's Existing, then this): nothing moves.
        manager.report(Report::Transient { id: 3, parent: 2 });
        assert_eq!(manager.desktop().stack().map(|w| w.id).collect::<Vec<_>>(), [4, 2, 3]);
        manager.report(Report::Shortcut(Shortcut::Cycle));
        let before: Vec<Id> = manager.desktop().stack().map(|w| w.id).collect();
        manager.report(Report::Transient { id: 3, parent: 2 });
        assert_eq!(manager.desktop().stack().map(|w| w.id).collect::<Vec<_>>(), before);
        manager.desktop.bring_to_top(4);
        // A press on counter's content, clear of the dialog: counter and
        // its dialog over it.
        let mut server = Desktop::new(1024, 768);
        for (id, w, h, at) in [(2, 240, 110, (300, 300)), (3, 100, 50, (350, 330)), (4, 100, 100, (600, 500))] {
            server.open_as(id, b"", w, h, true, Some(at)).unwrap();
        }
        server.set_parent(3, 2);
        server.bring_to_top(4);
        let decisions = manager.report(Report::Pointer { x: 310, y: 400, buttons: 1 });
        // What ended on top is raised: the dialog - which on the server's
        // copy brings its parent up under it, the same order.
        assert!(decisions.contains(&Decision::Raise { id: 3 }), "{decisions:?}");
        server.bring_to_top(3);
        let order: Vec<Id> = manager.desktop().stack().map(|w| w.id).collect();
        assert_eq!(order, [4, 2, 3]);
        assert_eq!(server.stack().map(|w| w.id).collect::<Vec<_>>(), order);
        // Read whole or not at all.
        let mut out = [0u8; MESSAGE_MAX];
        let n = Report::Transient { id: 3, parent: 2 }.encode(&mut out);
        assert_eq!(Report::decode(&out[..n - 1]), None);
    }

    #[test]
    fn every_decision_comes_back_as_it_went() {
        for decision in [
            Decision::Hello,
            Decision::Place { id: 2, x: -100, y: 330 },
            Decision::Raise { id: 1 },
            Decision::Focus { id: 9 },
            Decision::Deliver { id: 2, x: 64, y: 74, buttons: 1 },
            Decision::Close { id: 2 },
            Decision::Moved { id: 1, x: 519, y: 330 },
            Decision::Minimise { id: 2 },
            Decision::Restore { id: 2 },
            Decision::Resize { id: 2, width: 300, height: 150 },
            Decision::Menu { open: true },
            Decision::Menu { open: false },
            Decision::Launch { entry: 1 },
            Decision::Hover { id: 2, x: -1, y: 74 },
            Decision::TaskList { open: true },
            Decision::TaskList { open: false },
        ] {
            assert_eq!(decision_again(decision), Some(decision));
        }
    }

    fn screen() -> Manager {
        let mut manager = Manager::new();
        // Two entries in the menu: terminal and counter, say.
        assert!(manager.report(Report::Reset { width: 1024, height: 768, cascaded: 0, menu: 2, desk: 0 }).is_empty());
        manager
    }

    #[test]
    fn a_new_window_is_placed_and_focused() {
        let mut manager = screen();
        let decisions = manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        // Where the cascade puts the first: as the server's own Desktop would.
        assert_eq!(decisions, vec![Decision::Place { id: 2, x: 200, y: 150 }, Decision::Focus { id: 2 }]);
        let decisions = manager.report(Report::Opened { id: 1, width: 984, height: 632, closable: false, at: Some((19, 80)) });
        assert_eq!(decisions, vec![Decision::Place { id: 1, x: 19, y: 80 }, Decision::Focus { id: 1 }]);
    }

    #[test]
    fn a_window_that_asked_is_sent_moves_with_no_button() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: Some((100, 100)) });
        // Content at (101, 123): a move over it decides nothing yet.
        assert!(manager.report(Report::Pointer { x: 150, y: 150, buttons: 0 }).is_empty());
        assert!(manager.report(Report::Motion { id: 2, on: true }).is_empty());
        assert_eq!(manager.report(Report::Pointer { x: 150, y: 150, buttons: 0 }), vec![Decision::Hover { id: 2, x: 49, y: 27 }]);
        // Off the window: nothing.
        assert!(manager.report(Report::Pointer { x: 900, y: 700, buttons: 0 }).is_empty());
        assert!(manager.report(Report::Motion { id: 2, on: false }).is_empty());
        assert!(manager.report(Report::Pointer { x: 150, y: 150, buttons: 0 }).is_empty());
    }

    #[test]
    fn a_press_raises_and_focuses_and_a_drag_places() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 1, width: 984, height: 632, closable: false, at: Some((19, 80)) });
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        // On window 1's title bar, away from window 2: raised, focused.
        let decisions = manager.report(Report::Pointer { x: 100, y: 90, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Raise { id: 1 }, Decision::Focus { id: 1 }]);
        // Dragged: placed as it goes, and said when the button is let go.
        let decisions = manager.report(Report::Pointer { x: 600, y: 340, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Place { id: 1, x: 519, y: 330 }]);
        let decisions = manager.report(Report::Pointer { x: 600, y: 340, buttons: 0 });
        assert_eq!(decisions, vec![Decision::Moved { id: 1, x: 519, y: 330 }]);
    }

    #[test]
    fn a_press_on_content_is_delivered_and_a_close_box_asks() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        // Content at (201, 173): (265, 247) is (64, 74) in it.
        let decisions = manager.report(Report::Pointer { x: 265, y: 247, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Deliver { id: 2, x: 64, y: 74, buttons: 1 }]);
        manager.report(Report::Pointer { x: 265, y: 247, buttons: 0 });
        // The close box at (423, 155): pressed and let go on it.
        assert!(manager.report(Report::Pointer { x: 430, y: 162, buttons: 1 }).is_empty());
        let decisions = manager.report(Report::Pointer { x: 430, y: 162, buttons: 0 });
        assert_eq!(decisions, vec![Decision::Close { id: 2 }]);
    }

    #[test]
    fn minimise_and_restore_are_decided() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 1, width: 984, height: 632, closable: false, at: Some((19, 80)) });
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        // counter's minimise box.
        let decisions = manager.report(Report::Pointer { x: 394, y: 162, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Minimise { id: 2 }, Decision::Focus { id: 1 }]);
        manager.report(Report::Pointer { x: 394, y: 162, buttons: 0 });
        // Its task bar button.
        let decisions = manager.report(Report::Pointer { x: 414, y: 20, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Restore { id: 2 }, Decision::Focus { id: 2 }]);
    }

    #[test]
    fn a_resize_is_asked_for_and_taken_when_answered() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        // counter's grip, dragged 60 right and 40 down.
        manager.report(Report::Pointer { x: 435, y: 277, buttons: 1 });
        let decisions = manager.report(Report::Pointer { x: 495, y: 317, buttons: 0 });
        assert_eq!(decisions, vec![Decision::Resize { id: 2, width: 300, height: 150 }]);
        assert_eq!(manager.desktop().window(2).unwrap().content.width, 240);
        // The program drew at 296 wide: that is the window now.
        assert!(manager.report(Report::Sized { id: 2, width: 296, height: 150 }).is_empty());
        assert_eq!(manager.desktop().window(2).unwrap().content.width, 296);
    }

    #[test]
    fn a_new_manager_carries_on_the_cascade() {
        let mut manager = Manager::new();
        // The server had placed one window by the cascade, at (200, 150):
        // the next goes one step on, as the server shows it.
        manager.report(Report::Reset { width: 1024, height: 768, cascaded: 1, menu: 2, desk: 0 });
        let decisions = manager.report(Report::Opened { id: 3, width: 780, height: 412, closable: true, at: None });
        assert_eq!(decisions[0], Decision::Place { id: 3, x: 232, y: 182 });
    }

    #[test]
    fn a_closed_window_passes_the_focus_on() {
        let mut manager = screen();
        manager.report(Report::Opened { id: 1, width: 300, height: 200, closable: false, at: Some((10, 50)) });
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        assert_eq!(manager.report(Report::Closed { id: 2 }), vec![Decision::Focus { id: 1 }]);
        assert_eq!(manager.desktop().focus(), Some(1));
    }

    #[test]
    fn a_new_manager_is_told_the_screen_as_it_is() {
        let mut manager = screen();
        // Bottom first, where they are, then the focus - and nothing
        // decided about any of it.
        assert!(manager.report(Report::Existing { id: 1, width: 984, height: 632, closable: false, x: 519, y: 330, minimised: false, desk: 0 }).is_empty());
        assert!(manager.report(Report::Existing { id: 3, width: 240, height: 110, closable: true, x: 40, y: 40, minimised: true, desk: 0 }).is_empty());
        assert!(manager.desktop().window(3).unwrap().minimised);
        assert!(manager.report(Report::Focused { id: 1 }).is_empty());
        let stack: Vec<Id> = manager.desktop().stack().map(|window| window.id).collect();
        assert_eq!(stack, vec![1, 3]);
        assert_eq!(manager.desktop().focus(), Some(1));
        assert_eq!(manager.desktop().window(1).unwrap().frame().x, 519);
        // A reset forgets them.
        manager.report(Report::Reset { width: 1024, height: 768, cascaded: 0, menu: 2, desk: 0 });
        assert_eq!(manager.desktop().stack().count(), 0);
    }

    #[test]
    fn what_is_not_a_message_is_refused() {
        assert_eq!(Report::decode(&[]), None);
        assert_eq!(Report::decode(&[99]), None);
        // Cut short, or with bytes over.
        assert_eq!(Report::decode(&[CLOSED, 1, 0]), None);
        assert_eq!(Report::decode(&[RESET, 0, 4, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 2, 0, 0]), None);
        assert_eq!(Decision::decode(&[PLACE, 1, 0, 0, 0]), None);
        // Opened's "where" is 0 or 1.
        let mut out = [0u8; MESSAGE_MAX];
        let length = Report::Opened { id: 1, width: 2, height: 3, closable: true, at: None }.encode(&mut out);
        out[length - 1] = 2;
        assert_eq!(Report::decode(&out[..length]), None);
    }

    // ---- K119, K127: maximise, the menu, the keys -----------------------

    fn terminal_and_counter() -> Manager {
        let mut manager = screen();
        manager.report(Report::Opened { id: 1, width: 984, height: 632, closable: false, at: Some((19, 57)) });
        manager.report(Report::Opened { id: 2, width: 240, height: 110, closable: true, at: None });
        manager
    }

    #[test]
    fn the_maximise_box_moves_and_sizes_and_a_second_press_puts_back() {
        let mut manager = terminal_and_counter();
        // counter's maximise box at (405, 155).
        let decisions = manager.report(Report::Pointer { x: 412, y: 162, buttons: 1 });
        // Below the panel (40 rows), the whole width: 1022 x 704.
        assert_eq!(decisions, vec![Decision::Place { id: 2, x: 0, y: 40 }, Decision::Resize { id: 2, width: 1022, height: 704 }]);
        manager.report(Report::Pointer { x: 412, y: 162, buttons: 0 });
        manager.report(Report::Sized { id: 2, width: 1022, height: 704 });
        // Its box is now at the right end of the screen's width.
        let box_now = manager.desktop().window(2).unwrap().maximise_box().unwrap();
        let decisions = manager.report(Report::Pointer { x: box_now.x + 3, y: box_now.y + 3, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Place { id: 2, x: 200, y: 150 }, Decision::Resize { id: 2, width: 240, height: 110 }]);
        // By key, the window with the focus.
        manager.report(Report::Pointer { x: 0, y: 0, buttons: 0 });
        let decisions = manager.report(Report::Shortcut(Shortcut::Maximise));
        assert_eq!(decisions[0], Decision::Place { id: 2, x: 0, y: 40 });
    }

    #[test]
    fn the_menu_opens_under_the_name_and_an_entry_is_launched() {
        let mut manager = terminal_and_counter();
        // The start button, at the panel's left end.
        assert_eq!(manager.report(Report::Pointer { x: 40, y: 30, buttons: 1 }), vec![Decision::Menu { open: true }]);
        manager.report(Report::Pointer { x: 40, y: 30, buttons: 0 });
        // A press on its search line: nothing (the server's).
        assert!(manager.report(Report::Pointer { x: 40, y: 40 + 20, buttons: 1 }).is_empty());
        manager.report(Report::Pointer { x: 40, y: 60, buttons: 0 });
        // Its second entry: MENU_ENTRY_HEIGHT each, under the search
        // line (44) under the panel's foot (40).
        let row = crate::desktop::MENU_ENTRY_HEIGHT as i32;
        assert_eq!(manager.report(Report::Pointer { x: 40, y: 84 + row + 10, buttons: 1 }), vec![Decision::Menu { open: false }, Decision::Launch { entry: 1 }]);
        manager.report(Report::Pointer { x: 40, y: 84 + row + 10, buttons: 0 });
        // Open again, a press elsewhere only closes it - nothing raised.
        manager.report(Report::Pointer { x: 40, y: 30, buttons: 1 });
        manager.report(Report::Pointer { x: 40, y: 30, buttons: 0 });
        assert_eq!(manager.report(Report::Pointer { x: 600, y: 400, buttons: 1 }), vec![Decision::Menu { open: false }]);
        // By key: Ctrl+Escape, a digit; Escape closes; a digit with the
        // menu closed, or past its entries, does nothing.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Menu)), vec![Decision::Menu { open: true }]);
        assert!(manager.report(Report::Shortcut(Shortcut::Choose(5))).is_empty());
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Choose(0))), vec![Decision::Menu { open: false }, Decision::Launch { entry: 0 }]);
        assert!(manager.report(Report::Shortcut(Shortcut::Choose(0))).is_empty());
        manager.report(Report::Shortcut(Shortcut::Menu));
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Dismiss)), vec![Decision::Menu { open: false }]);
        // Nothing open here: the list closed all the same, for a server
        // whose copy may be open (many-windows-2's review).
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Dismiss)), vec![Decision::TaskList { open: false }]);
        // Ctrl+Escape twice: opened, closed.
        manager.report(Report::Shortcut(Shortcut::Menu));
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Menu)), vec![Decision::Menu { open: false }]);
    }

    #[test]
    fn the_menu_s_entries_change_without_a_reset() {
        let mut manager = terminal_and_counter();
        // Two entries: a third row is no entry.
        manager.report(Report::Shortcut(Shortcut::Menu));
        assert!(manager.report(Report::Shortcut(Shortcut::Choose(2))).is_empty());
        // A package's entry read as the menu opened (K275): the third
        // row starts it - and the windows are as they were.
        let windows = manager.desktop().stack().count();
        assert!(manager.report(Report::MenuEntries { count: 3 }).is_empty());
        assert_eq!(manager.desktop().stack().count(), windows);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Choose(2))), vec![Decision::Menu { open: false }, Decision::Launch { entry: 2 }]);
        // Its third row by the pointer too: MENU_ENTRY_HEIGHT each, from
        // 84 - a pointer near a row's far edge, so a wrong height misses.
        let row = crate::desktop::MENU_ENTRY_HEIGHT as i32;
        manager.report(Report::Pointer { x: 40, y: 30, buttons: 1 });
        manager.report(Report::Pointer { x: 40, y: 30, buttons: 0 });
        assert_eq!(manager.report(Report::Pointer { x: 40, y: 84 + 3 * row - 2, buttons: 1 }), vec![Decision::Menu { open: false }, Decision::Launch { entry: 2 }]);
        manager.report(Report::Pointer { x: 40, y: 84 + 3 * row - 2, buttons: 0 });
        // More than the menu shows: MENU_MAX rows.
        manager.report(Report::MenuEntries { count: 200 });
        manager.report(Report::Shortcut(Shortcut::Menu));
        assert!(manager.report(Report::Shortcut(Shortcut::Choose(crate::desktop::MENU_MAX as u8))).is_empty());
        // None left with it open: closed.
        assert_eq!(manager.report(Report::MenuEntries { count: 0 }), vec![Decision::Menu { open: false }]);
        assert!(manager.report(Report::Shortcut(Shortcut::Menu)).is_empty());
    }

    #[test]
    fn keys_cycle_the_focus_put_away_and_close() {
        let mut manager = terminal_and_counter();
        // counter (2) has the focus: Alt+Tab goes round to 1, then 2.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Cycle)), vec![Decision::Raise { id: 1 }, Decision::Focus { id: 1 }]);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Cycle)), vec![Decision::Raise { id: 2 }, Decision::Focus { id: 2 }]);
        // Put away by key, and brought back by Alt+Tab.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Minimise)), vec![Decision::Minimise { id: 2 }, Decision::Focus { id: 1 }]);
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::Cycle)),
            vec![Decision::Restore { id: 2 }, Decision::Raise { id: 2 }, Decision::Focus { id: 2 }]
        );
        // Alt+F4: counter may be closed; the terminal may not.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Close)), vec![Decision::Close { id: 2 }]);
        manager.report(Report::Closed { id: 2 });
        assert!(manager.report(Report::Shortcut(Shortcut::Close)).is_empty());
        // No windows at all: nothing to cycle to, maximise or put away.
        let mut empty = screen();
        for shortcut in [Shortcut::Cycle, Shortcut::Maximise, Shortcut::Minimise, Shortcut::Close] {
            assert!(empty.report(Report::Shortcut(shortcut)).is_empty(), "{shortcut:?}");
        }
    }

    #[test]
    fn super_and_the_arrows_snap_maximise_and_put_back() {
        use crate::desktop::Snap;
        let mut manager = terminal_and_counter();
        let before = *manager.desktop().window(2).unwrap();
        // Super+Left: counter (the focus) on the left half.
        let (x, y, width, height) = manager.desktop().snap_place(Snap::Left);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Snap(Snap::Left))), vec![Decision::Place { id: 2, x, y }, Decision::Resize { id: 2, width, height }]);
        manager.report(Report::Sized { id: 2, width, height });
        // Super+Up: all the room below the panel, the screen's width.
        let (x, y, width, height) = manager.desktop().snap_place(Snap::Full);
        assert_eq!((x, y, width, height), (0, 40, 1022, 704));
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Snap(Snap::Full))), vec![Decision::Place { id: 2, x, y }, Decision::Resize { id: 2, width, height }]);
        manager.report(Report::Sized { id: 2, width, height });
        // Super+Down: back where it was before the first snap, its size.
        let frame = before.frame();
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::Unsnap)),
            vec![Decision::Place { id: 2, x: frame.x, y: frame.y }, Decision::Resize { id: 2, width: before.content.width, height: before.content.height }]
        );
        manager.report(Report::Sized { id: 2, width: before.content.width, height: before.content.height });
        // Super+Down again, not snapped: put away, the focus to the terminal.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Unsnap)), vec![Decision::Minimise { id: 2 }, Decision::Focus { id: 1 }]);
        // Not while moving by keys.
        manager.report(Report::Shortcut(Shortcut::KeyMove));
        assert!(manager.report(Report::Shortcut(Shortcut::Snap(Snap::Right))).is_empty());
    }

    #[test]
    fn broken_shortcuts_and_menus_are_refused() {
        assert_eq!(Report::decode(&[SHORTCUT, 99, 0]), None);
        assert_eq!(Report::decode(&[SHORTCUT, 1, 4]), None, "Cycle takes no number");
        assert_eq!(Report::decode(&[SHORTCUT, 14, 7]), None, "no seventh snap");
        assert_eq!(Report::decode(&[SHORTCUT, 15, 1]), None, "Unsnap takes no number");
        assert_eq!(Decision::decode(&[MENU, 2]), None);
    }

    // ---- K127: moving and resizing by keys -------------------------------

    #[test]
    fn a_window_is_moved_by_keys_and_put_back_by_escape() {
        let mut manager = terminal_and_counter();
        // counter (2) has the focus, its frame at (200, 150).
        assert_eq!(manager.report(Report::Shortcut(Shortcut::KeyMove)), vec![Decision::KeyMode { on: true }]);
        assert!(manager.report(Report::Shortcut(Shortcut::KeyResize)).is_empty(), "one at a time");
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Step(1, 0))), vec![Decision::Place { id: 2, x: 216, y: 150 }]);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Step(0, -1))), vec![Decision::Place { id: 2, x: 216, y: 134 }]);
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::EndKeys(true))),
            vec![Decision::KeyMode { on: false }, Decision::Moved { id: 2, x: 216, y: 134 }]
        );
        // Again, and Escape: back where it began.
        manager.report(Report::Shortcut(Shortcut::KeyMove));
        manager.report(Report::Shortcut(Shortcut::Step(-1, 1)));
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::EndKeys(false))),
            vec![Decision::KeyMode { on: false }, Decision::Place { id: 2, x: 216, y: 134 }]
        );
        // Not moving: arrows and ends are nothing.
        assert!(manager.report(Report::Shortcut(Shortcut::Step(1, 1))).is_empty());
        assert!(manager.report(Report::Shortcut(Shortcut::EndKeys(true))).is_empty());
    }

    #[test]
    fn a_window_is_resized_by_keys_asked_for_at_the_end() {
        let mut manager = terminal_and_counter();
        manager.report(Report::Shortcut(Shortcut::KeyResize));
        assert!(manager.report(Report::Shortcut(Shortcut::Step(1, 1))).is_empty(), "nothing asked yet");
        manager.report(Report::Shortcut(Shortcut::Step(1, 0)));
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::EndKeys(true))),
            vec![Decision::KeyMode { on: false }, Decision::Resize { id: 2, width: 272, height: 126 }]
        );
        // Smaller than the least: kept to it. Escape: nothing asked.
        manager.report(Report::Shortcut(Shortcut::KeyResize));
        for _ in 0..30 {
            manager.report(Report::Shortcut(Shortcut::Step(-1, -1)));
        }
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::EndKeys(true))),
            vec![Decision::KeyMode { on: false }, Decision::Resize { id: 2, width: 64, height: 32 }]
        );
        manager.report(Report::Shortcut(Shortcut::KeyResize));
        manager.report(Report::Shortcut(Shortcut::Step(1, 0)));
        assert_eq!(manager.report(Report::Shortcut(Shortcut::EndKeys(false))), vec![Decision::KeyMode { on: false }]);
        // The window closed while moving: the mode ends at the next key.
        manager.report(Report::Shortcut(Shortcut::KeyMove));
        manager.report(Report::Closed { id: 2 });
        let after = manager.report(Report::Shortcut(Shortcut::Step(1, 0)));
        assert_eq!(after, vec![Decision::KeyMode { on: false }]);
        // No window with the focus: nothing begins.
        let mut empty = screen();
        assert!(empty.report(Report::Shortcut(Shortcut::KeyMove)).is_empty());
    }

    #[test]
    fn the_key_steps_travel_as_bytes() {
        for shortcut in [Shortcut::KeyMove, Shortcut::KeyResize, Shortcut::Step(-1, 1), Shortcut::Step(1, -1), Shortcut::Step(0, 0), Shortcut::EndKeys(true), Shortcut::EndKeys(false)] {
            assert_eq!(report_again(Report::Shortcut(shortcut)), Some(Report::Shortcut(shortcut)));
        }
        assert_eq!(Report::decode(&[SHORTCUT, 10, 3]), None, "a step of 2");
        assert_eq!(Report::decode(&[SHORTCUT, 11, 2]), None);
        for decision in [Decision::KeyMode { on: true }, Decision::KeyMode { on: false }] {
            assert_eq!(decision_again(decision), Some(decision));
        }
        assert_eq!(Decision::decode(&[KEY_MODE, 2]), None);
    }

    #[test]
    fn desks_are_switched_and_windows_carried_there() {
        for decision in [Decision::Desk { desk: 3 }, Decision::SendToDesk { id: 9, desk: 1 }] {
            assert_eq!(decision_again(decision), Some(decision));
        }
        assert_eq!(Report::decode(&[SHORTCUT, 12, 1]), None, "a desktop step is -1 or 1");
        let mut manager = Manager::new();
        manager.report(Report::Reset { width: 1024, height: 768, cascaded: 0, menu: 2, desk: 0 });
        manager.report(Report::Opened { id: 1, width: 400, height: 300, closable: true, at: None });
        manager.report(Report::Opened { id: 2, width: 200, height: 100, closable: true, at: None });
        // Ctrl+Alt+Left from the first: round to the last, empty.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Desk(-1))), vec![Decision::Desk { desk: 3 }]);
        assert_eq!(manager.desktop().focus(), None);
        // Back: the focus to the top window there.
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Desk(1))), vec![Decision::Desk { desk: 0 }, Decision::Focus { id: 2 }]);
        // Window 2 carried to desktop 1: it keeps the focus, on top.
        assert_eq!(
            manager.report(Report::Shortcut(Shortcut::CarryToDesk(1))),
            vec![Decision::SendToDesk { id: 2, desk: 1 }, Decision::Desk { desk: 1 }, Decision::Raise { id: 2 }, Decision::Focus { id: 2 }]
        );
        assert_eq!(manager.desktop().tasks().map(|(id, _)| id).collect::<Vec<_>>(), vec![2]);
        // A new manager told of a window on desktop 1, desktop 1 shown.
        let mut again = Manager::new();
        again.report(Report::Reset { width: 1024, height: 768, cascaded: 0, menu: 2, desk: 1 });
        again.report(Report::Existing { id: 1, width: 400, height: 300, closable: true, x: 40, y: 60, minimised: false, desk: 0 });
        again.report(Report::Existing { id: 2, width: 200, height: 100, closable: true, x: 80, y: 90, minimised: false, desk: 1 });
        assert_eq!(again.desktop().tasks().map(|(id, _)| id).collect::<Vec<_>>(), vec![2]);
        assert!(again.desktop().window(1).unwrap().away);
    }

    /// The manager with twelve windows (many-windows-2): seven buttons,
    /// "+5" - the server's copy would show the same.
    fn twelve() -> Manager {
        let mut manager = screen();
        for id in 1..=12 {
            manager.report(Report::Opened { id, width: 240, height: 110, closable: true, at: Some((300, 300)) });
        }
        manager
    }

    fn press(manager: &mut Manager, x: i32, y: i32) -> Vec<Decision> {
        let decisions = manager.report(Report::Pointer { x, y, buttons: 1 });
        manager.report(Report::Pointer { x, y, buttons: 0 });
        decisions
    }

    #[test]
    fn plus_n_opens_the_list_and_a_row_brings_its_window_forward() {
        let mut manager = twelve();
        let (button, _) = manager.desktop().task_overflow().expect("twelve overflow the bar");
        assert_eq!(press(&mut manager, button.x + 5, button.y + 5), vec![Decision::TaskList { open: true }]);
        let (id, row) = manager.desktop().task_list().nth(1).unwrap();
        let decisions = press(&mut manager, row.x + 5, row.y + 5);
        assert_eq!(decisions, vec![Decision::TaskList { open: false }, Decision::Raise { id }, Decision::Focus { id }]);
        // A press elsewhere while it is open: only closed.
        press(&mut manager, button.x + 5, button.y + 5);
        assert_eq!(press(&mut manager, 600, 600), vec![Decision::TaskList { open: false }]);
    }

    /// The server's copy of the desktop, as `twelve` makes the manager's:
    /// the same twelve windows, numbered the same (1 to 12).
    fn twelve_at_the_server() -> Desktop {
        let mut server = Desktop::new(1024, 768);
        for _ in 1..=12 {
            server.open(b"w", 240, 110, true, Some((300, 300))).expect("room for twelve");
        }
        server
    }

    /// What the server does with the manager's answer: only the list's
    /// part matters here.
    fn server_follows(server: &mut Desktop, decisions: &[Decision]) {
        for decision in decisions {
            if let Decision::TaskList { open } = decision {
                server.set_task_list(*open);
            }
        }
    }

    // many-windows-2's review: "+N" pressed as a program ends. The manager
    // opens its list and decides so; the server closes the window first
    // (its list not yet open, nothing dropped), then opens its list as
    // decided; the manager hears of the closed window last and drops
    // its list. Before the fix the server's list stayed open with the
    // manager's closed, taking every key: Escape's Dismiss and Enter's
    // Pick decided nothing. Now either closes both.
    #[test]
    fn a_window_closed_as_the_list_opens_leaves_no_list_open_at_the_server_alone() {
        for key in [Shortcut::Dismiss, Shortcut::Pick(5)] {
            let mut manager = twelve();
            let mut server = twelve_at_the_server();
            let (button, _) = manager.desktop().task_overflow().unwrap();
            let opened = press(&mut manager, button.x + 5, button.y + 5);
            assert_eq!(opened, vec![Decision::TaskList { open: true }]);
            server.close(12);
            server_follows(&mut server, &opened);
            assert!(server.task_list_open(), "the race: open at the server");
            manager.report(Report::Closed { id: 12 });
            assert!(!manager.desktop().task_list_open(), "the race: closed at the manager");
            // The server sends the key's shortcut (and closes its own at
            // once - display.rs); even without that, the answer closes it.
            let answer = manager.report(Report::Shortcut(key));
            assert_eq!(answer, vec![Decision::TaskList { open: false }], "{key:?}");
            server_follows(&mut server, &answer);
            assert!(!server.task_list_open(), "{key:?}: the copies agree again");
            assert!(!manager.desktop().task_list_open());
        }
    }

    // The other order of the same race: the list opens at the server
    // and a window closes there before the manager hears of it - both
    // copies close their list on the closed window, so they agree.
    #[test]
    fn a_window_closed_after_the_list_opened_closes_both_copies() {
        let mut manager = twelve();
        let mut server = twelve_at_the_server();
        let (button, _) = manager.desktop().task_overflow().unwrap();
        let opened = press(&mut manager, button.x + 5, button.y + 5);
        server_follows(&mut server, &opened);
        assert!(server.task_list_open() && manager.desktop().task_list_open());
        server.close(12);
        manager.report(Report::Closed { id: 12 });
        assert!(!server.task_list_open() && !manager.desktop().task_list_open());
    }

    #[test]
    fn the_server_picks_by_number_and_escape_or_the_menu_closes_the_list() {
        let mut manager = twelve();
        let (button, _) = manager.desktop().task_overflow().unwrap();
        press(&mut manager, button.x + 5, button.y + 5);
        let id = manager.desktop().task_hidden().last().unwrap();
        let decisions = manager.report(Report::Shortcut(Shortcut::Pick(id)));
        assert_eq!(decisions, vec![Decision::TaskList { open: false }, Decision::Raise { id }, Decision::Focus { id }]);
        // A pick with the list closed, or of a window it does not show:
        // nothing but the list closed (the server's copy may be open).
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Pick(id))), vec![Decision::TaskList { open: false }]);
        press(&mut manager, button.x + 5, button.y + 5);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Pick(99))), vec![Decision::TaskList { open: false }]);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Dismiss)), vec![Decision::TaskList { open: false }]);
        press(&mut manager, button.x + 5, button.y + 5);
        assert_eq!(manager.report(Report::Shortcut(Shortcut::Menu)), vec![Decision::TaskList { open: false }, Decision::Menu { open: true }]);
    }
}
