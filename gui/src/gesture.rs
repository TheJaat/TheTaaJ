//! What fingers on a touchscreen mean (K232): the display's, in one
//! place, so every touchscreen behaves alike whichever driver reported
//! it (`abi::display::Touch`, one form for virtio's and USB's).
//!
//! - **One finger** puts the pointer where it is. Lifted again without
//!   having moved: a click of the left button, where it first touched
//!   (a tap). Moved further than `slop`: the left button goes down where
//!   it touched and the pointer follows the finger - a drag, which is
//!   also how a window is moved or text selected. Lifted: the button
//!   comes up.
//! - **Held still** for `long_press_ms`: a click of the right button
//!   there - the context menu, as on Windows and Android. Nothing more
//!   until every finger has lifted.
//! - **Two fingers**: scrolling, as a wheel - a click for each `scroll`
//!   pixels the two move together up or down, the content following the
//!   fingers (down shows what is above). The pointer stays between them,
//!   so the window under them is the one scrolled.
//! - **Two fingers apart or together** (K232, small-display-1): a
//!   pinch - a step of zoom for each `pinch` pixels their distance
//!   grows (in) or shrinks (out); the display zooms the desktop round
//!   the pointer, between them (`display zoom`). A touch is a scroll or
//!   a pinch, whichever its fingers do first, not both: two fingers
//!   scrolling never drift apart into a zoom.
//! - **More fingers, or a second during a drag**: ignored; the drag goes
//!   on with its own finger.
//!
//! The pointer never jitters: a finger still within `slop` of where it
//! touched leaves the pointer there, so a tap lands where it began.
//!
//! The gestures make pointer reports (`Pointing`), which the display
//! takes as it takes a mouse's - one path for what a pointer does, not
//! a second one for touch. Host-tested on recorded finger sequences.

/// Every threshold, here and nowhere else. In pixels at the screen's
/// own size and in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    /// How far a finger may wander and still be a tap or a long press:
    /// a fingertip is about 40 pixels wide on a laptop's screen, and
    /// rolls a few as it presses. Windows uses about this much.
    pub slop: i32,
    /// How long a finger held still is a long press (Android: 400 ms,
    /// Windows' press-and-hold: about 1 s; between, so a slow tap is
    /// not taken for one).
    pub long_press_ms: u64,
    /// How far two fingers move for one wheel click: a click scrolls
    /// three lines (`wheel`), about 40 pixels of text, so the content
    /// stays near the fingers.
    pub scroll: i32,
    /// How much two fingers' distance changes for one step of zoom: a
    /// third of a phone's width - zoom is a step from 1x to 3x, so
    /// two steps take one broad pinch.
    pub pinch: i32,
}

pub const THRESHOLDS: Thresholds = Thresholds { slop: 12, long_press_ms: 600, scroll: 40, pinch: 80 };

/// Where a finger is on the desktop: `x` and `y` on 0..=`range` across
/// the screens (the absolute pointer's range, as a touchscreen's driver
/// gives them), in the desktop's pixels - `desktop` is its size, which
/// is the screens' size divided by their scale (`gui::screen`). So the
/// thresholds, in the desktop's pixels, are the same size under the
/// finger on a 4K screen at scale 2 as on a full-HD one at scale 1:
/// high-DPI needs nothing more here.
pub fn on_desktop(x: u16, y: u16, desktop: (u32, u32), range: i32) -> (i32, i32) {
    let along = |v: u16, size: u32| {
        let last = i64::from(size.max(1)) - 1;
        (i64::from(v).min(i64::from(range)) * last / i64::from(range.max(1))) as i32
    };
    (along(x, desktop.0), along(y, desktop.1))
}

/// `on_desktop` for a touchscreen that is one monitor of several (K232,
/// small-display-1): `x` and `y` across that monitor's part of the
/// desktop, `part` (its left edge, top and size in the desktop's
/// pixels), not across the whole desktop - a laptop's touchscreen with
/// a second monitor beside it touches its own panel, not both.
pub fn on_monitor(x: u16, y: u16, part: (i32, i32, u32, u32), range: i32) -> (i32, i32) {
    let (left, top, width, height) = part;
    let (x, y) = on_desktop(x, y, (width, height), range);
    (left.saturating_add(x), top.saturating_add(y))
}

/// The left and right buttons' bits, as in a pointer report.
pub const LEFT: u8 = 1;
pub const RIGHT: u8 = 2;

/// A pointer report the gestures make: the pointer at (x, y), these
/// buttons down, and wheel clicks (positive away from the user, as a
/// mouse's: scrolling up), and steps of zoom (a pinch: positive in, the
/// fingers apart).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointing {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
    pub wheel: i8,
    pub zoom: i8,
}

/// A finger in a frame: the driver's number for it, where (pixels).
pub type Finger = (u8, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No finger down.
    Idle,
    /// One finger, nothing pressed yet: a tap, a long press or a drag.
    Pending { id: u8, start: (i32, i32), since_ms: u64 },
    /// The left button down, following finger `id`.
    Dragging { id: u8, at: (i32, i32) },
    /// Two fingers: `y` is where their middle was at the last click,
    /// `spread` their distance at the last step of zoom; `kind` which of
    /// the two this touch is, once its fingers have said.
    Scrolling { y: i32, spread: i32, kind: Two },
    /// Done with this touch: nothing until every finger is up.
    Spent,
}

/// What two fingers are doing: not yet known, scrolling, or pinching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Two {
    Undecided,
    Scroll,
    Pinch,
}

/// How far apart two fingers are, in pixels (the integer square root of
/// the squares' sum; no float in the display).
fn spread(a: Finger, b: Finger) -> i32 {
    let (dx, dy) = (i64::from(a.1) - i64::from(b.1), i64::from(a.2) - i64::from(b.2));
    let square = (dx * dx + dy * dy) as u64;
    square.isqrt().min(i32::MAX as u64) as i32
}

pub struct Gestures {
    state: State,
    thresholds: Thresholds,
}

impl Default for Gestures {
    fn default() -> Self {
        Gestures::new(THRESHOLDS)
    }
}

impl Gestures {
    pub fn new(thresholds: Thresholds) -> Gestures {
        Gestures { state: State::Idle, thresholds }
    }

    /// When `tick` has a long press to make, if a finger is waiting.
    pub fn due_ms(&self) -> Option<u64> {
        match self.state {
            State::Pending { since_ms, .. } => Some(since_ms.saturating_add(self.thresholds.long_press_ms)),
            _ => None,
        }
    }

    /// The time passing with nothing from the screen: a finger held
    /// still long enough is a right click.
    pub fn tick(&mut self, now_ms: u64, out: &mut impl FnMut(Pointing)) {
        if let State::Pending { start: (x, y), since_ms, .. } = self.state {
            if now_ms.saturating_sub(since_ms) >= self.thresholds.long_press_ms {
                out(Pointing { x, y, buttons: RIGHT, wheel: 0, zoom: 0 });
                out(Pointing { x, y, buttons: 0, wheel: 0, zoom: 0 });
                self.state = State::Spent;
            }
        }
    }

    /// One frame: every finger on the screen now (none: the touch has
    /// ended). The pointer reports it makes go to `out`, in order.
    pub fn frame(&mut self, now_ms: u64, fingers: &[Finger], out: &mut impl FnMut(Pointing)) {
        // A frame that comes late still makes the long press it was due
        // to make, before what the frame says.
        self.tick(now_ms, out);
        let point = |x, y, buttons| Pointing { x, y, buttons, wheel: 0, zoom: 0 };
        if fingers.is_empty() {
            match self.state {
                State::Pending { start: (x, y), .. } => {
                    out(point(x, y, LEFT));
                    out(point(x, y, 0));
                }
                State::Dragging { at: (x, y), .. } => out(point(x, y, 0)),
                _ => {}
            }
            self.state = State::Idle;
            return;
        }
        let middle = |fingers: &[Finger]| {
            let (a, b) = (fingers[0], fingers[1]);
            ((a.1 + b.1) / 2, (a.2 + b.2) / 2)
        };
        match self.state {
            State::Idle | State::Pending { .. } if fingers.len() >= 2 => {
                let (x, y) = middle(fingers);
                out(point(x, y, 0));
                self.state = State::Scrolling { y, spread: spread(fingers[0], fingers[1]), kind: Two::Undecided };
            }
            State::Idle => {
                let (id, x, y) = fingers[0];
                out(point(x, y, 0));
                self.state = State::Pending { id, start: (x, y), since_ms: now_ms };
            }
            State::Pending { id, start, since_ms } => match fingers.iter().find(|f| f.0 == id) {
                Some(&(_, x, y)) => {
                    let far = (x - start.0).abs().max((y - start.1).abs()) > self.thresholds.slop;
                    if far {
                        // The press where the finger touched, then the
                        // move: what is dragged is what was touched.
                        out(point(start.0, start.1, LEFT));
                        out(point(x, y, LEFT));
                        self.state = State::Dragging { id, at: (x, y) };
                    }
                }
                // Its finger lifted and another touched in one frame: a
                // new start, the first one's tap lost (too quick to be
                // meant).
                None => {
                    let (id, x, y) = fingers[0];
                    out(point(x, y, 0));
                    self.state = State::Pending { id, start: (x, y), since_ms: now_ms.max(since_ms) };
                }
            },
            State::Dragging { id, at } => match fingers.iter().find(|f| f.0 == id) {
                Some(&(_, x, y)) if (x, y) != at => {
                    out(point(x, y, LEFT));
                    self.state = State::Dragging { id, at: (x, y) };
                }
                Some(_) => {}
                // Its finger lifted, others still down: the drag ends.
                None => {
                    out(point(at.0, at.1, 0));
                    self.state = State::Spent;
                }
            },
            State::Scrolling { y: last, spread: was, kind } => {
                if fingers.len() < 2 {
                    self.state = State::Spent;
                    return;
                }
                let (x, y) = middle(fingers);
                let clicks = (y - last) / self.thresholds.scroll.max(1);
                let now = spread(fingers[0], fingers[1]);
                let steps = (now - was) / self.thresholds.pinch.max(1);
                // Whichever the fingers did first decides the touch; the
                // same frame doing both is a scroll (the old behaviour).
                let kind = match kind {
                    Two::Undecided if clicks != 0 => Two::Scroll,
                    Two::Undecided if steps != 0 => Two::Pinch,
                    kind => kind,
                };
                match kind {
                    Two::Scroll if clicks != 0 => {
                        out(Pointing { x, y, buttons: 0, wheel: clicks.clamp(-127, 127) as i8, zoom: 0 });
                        self.state = State::Scrolling { y: last + clicks * self.thresholds.scroll, spread: was, kind };
                    }
                    Two::Pinch if steps != 0 => {
                        out(Pointing { x, y, buttons: 0, wheel: 0, zoom: steps.clamp(-127, 127) as i8 });
                        self.state = State::Scrolling { y: last, spread: was + steps * self.thresholds.pinch, kind };
                    }
                    _ => self.state = State::Scrolling { y: last, spread: was, kind },
                }
            }
            State::Spent => {}
        }
    }
}
