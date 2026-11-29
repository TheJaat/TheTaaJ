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
    Existing { id: Id, width: u32, height: u32, closable: bool, x: i32, y: i32, minimised: bool },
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
    /// it would have (K40's bug 1).
    Reset { width: u32, height: u32, cascaded: u32 },
    /// A test: the manager crashes (the shell's `display crash wm`), to
    /// show that the screen stays and a new manager finds it as it was.
    Crash,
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
}

/// The window manager's mind: its `Desktop`, and what each report from
/// the server makes it decide. Pure logic - `wm` is this, and two
/// channels.
pub struct Manager {
    desktop: Desktop,
}

impl Manager {
    /// A manager that knows no screen yet: it waits for `Reset`.
    pub fn new() -> Manager {
        Manager { desktop: Desktop::new(0, 0) }
    }

    /// Its copy of the screen.
    pub fn desktop(&self) -> &Desktop {
        &self.desktop
    }

    /// What a report from the server makes the manager decide.
    pub fn report(&mut self, report: Report) -> Vec<Decision> {
        let mut decisions = Vec::new();
        match report {
            Report::Reset { width, height, cascaded } => {
                self.desktop = Desktop::new(width, height);
                self.desktop.set_cascaded(cascaded);
            }
            // The program's to do (it panics); nothing to decide.
            Report::Crash => {}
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
            Report::Existing { id, width, height, closable, x, y, minimised } => {
                let _ = self.desktop.open_as(id, b"", width, height, closable, Some((x, y)));
                if minimised {
                    self.desktop.minimise(id);
                }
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
                let after = self.layout();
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
                if let Some((id, x, y)) = response.moved {
                    decisions.push(Decision::Moved { id, x, y });
                }
                if let Some(id) = response.close {
                    decisions.push(Decision::Close { id });
                }
                if let Some((id, width, height)) = response.resize {
                    decisions.push(Decision::Resize { id, width, height });
                }
            }
        }
        decisions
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
            Report::Existing { id, width, height, closable, x, y, minimised } => {
                writer.byte(EXISTING).u32(id).u32(width).u32(height).byte(u8::from(closable)).i32(x).i32(y).byte(u8::from(minimised))
            }
            Report::Sized { id, width, height } => writer.byte(SIZED).u32(id).u32(width).u32(height),
            Report::Closed { id } => writer.byte(CLOSED).u32(id),
            Report::Focused { id } => writer.byte(FOCUSED).u32(id),
            Report::Pointer { x, y, buttons } => writer.byte(POINTER).i32(x).i32(y).byte(buttons),
            Report::Reset { width, height, cascaded } => writer.byte(RESET).u32(width).u32(height).u32(cascaded),
            Report::Crash => writer.byte(CRASH),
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
                Report::Existing { id, width, height, closable: closable != 0, x, y, minimised: reader.byte()? != 0 }
            }
            SIZED => Report::Sized { id: reader.u32()?, width: reader.u32()?, height: reader.u32()? },
            CLOSED => Report::Closed { id: reader.u32()? },
            FOCUSED => Report::Focused { id: reader.u32()? },
            POINTER => Report::Pointer { x: reader.i32()?, y: reader.i32()?, buttons: reader.byte()? },
            RESET => Report::Reset { width: reader.u32()?, height: reader.u32()?, cascaded: reader.u32()? },
            CRASH => Report::Crash,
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
            Report::Existing { id: 5, width: 780, height: 412, closable: true, x: -3, y: 40, minimised: true },
            Report::Sized { id: 2, width: 300, height: 150 },
            Report::Closed { id: 2 },
            Report::Focused { id: 4 },
            Report::Pointer { x: 600, y: -3, buttons: 5 },
            Report::Reset { width: 1024, height: 768, cascaded: 0 },
            Report::Crash,
        ] {
            assert_eq!(report_again(report), Some(report));
        }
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
        ] {
            assert_eq!(decision_again(decision), Some(decision));
        }
    }

    fn screen() -> Manager {
        let mut manager = Manager::new();
        assert!(manager.report(Report::Reset { width: 1024, height: 768, cascaded: 0 }).is_empty());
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
        let decisions = manager.report(Report::Pointer { x: 412, y: 162, buttons: 1 });
        assert_eq!(decisions, vec![Decision::Minimise { id: 2 }, Decision::Focus { id: 1 }]);
        manager.report(Report::Pointer { x: 412, y: 162, buttons: 0 });
        // Its task bar button.
        let decisions = manager.report(Report::Pointer { x: 585, y: 32, buttons: 1 });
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
        manager.report(Report::Reset { width: 1024, height: 768, cascaded: 1 });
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
        assert!(manager.report(Report::Existing { id: 1, width: 984, height: 632, closable: false, x: 519, y: 330, minimised: false }).is_empty());
        assert!(manager.report(Report::Existing { id: 3, width: 240, height: 110, closable: true, x: 40, y: 40, minimised: true }).is_empty());
        assert!(manager.desktop().window(3).unwrap().minimised);
        assert!(manager.report(Report::Focused { id: 1 }).is_empty());
        let stack: Vec<Id> = manager.desktop().stack().map(|window| window.id).collect();
        assert_eq!(stack, vec![1, 3]);
        assert_eq!(manager.desktop().focus(), Some(1));
        assert_eq!(manager.desktop().window(1).unwrap().frame().x, 519);
        // A reset forgets them.
        manager.report(Report::Reset { width: 1024, height: 768, cascaded: 0 });
        assert_eq!(manager.desktop().stack().count(), 0);
    }

    #[test]
    fn what_is_not_a_message_is_refused() {
        assert_eq!(Report::decode(&[]), None);
        assert_eq!(Report::decode(&[99]), None);
        // Cut short, or with bytes over.
        assert_eq!(Report::decode(&[CLOSED, 1, 0]), None);
        assert_eq!(Report::decode(&[RESET, 0, 4, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(Decision::decode(&[PLACE, 1, 0, 0, 0]), None);
        // Opened's "where" is 0 or 1.
        let mut out = [0u8; MESSAGE_MAX];
        let length = Report::Opened { id: 1, width: 2, height: 3, closable: true, at: None }.encode(&mut out);
        out[length - 1] = 2;
        assert_eq!(Report::decode(&out[..length]), None);
    }
}
