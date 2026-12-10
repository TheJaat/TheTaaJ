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
}

pub const THRESHOLDS: Thresholds = Thresholds { slop: 12, long_press_ms: 600, scroll: 40 };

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

/// The left and right buttons' bits, as in a pointer report.
pub const LEFT: u8 = 1;
pub const RIGHT: u8 = 2;

/// A pointer report the gestures make: the pointer at (x, y), these
/// buttons down, and wheel clicks (positive away from the user, as a
/// mouse's: scrolling up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pointing {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
    pub wheel: i8,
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
    /// Two fingers: `y` is where their middle was at the last click.
    Scrolling { y: i32 },
    /// Done with this touch: nothing until every finger is up.
    Spent,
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
                out(Pointing { x, y, buttons: RIGHT, wheel: 0 });
                out(Pointing { x, y, buttons: 0, wheel: 0 });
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
        let point = |x, y, buttons| Pointing { x, y, buttons, wheel: 0 };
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
                self.state = State::Scrolling { y };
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
            State::Scrolling { y: last } => {
                if fingers.len() < 2 {
                    self.state = State::Spent;
                    return;
                }
                let (x, y) = middle(fingers);
                let clicks = (y - last) / self.thresholds.scroll;
                if clicks != 0 {
                    out(Pointing { x, y, buttons: 0, wheel: clicks.clamp(-127, 127) as i8 });
                    self.state = State::Scrolling { y: last + clicks * self.thresholds.scroll };
                }
            }
            State::Spent => {}
        }
    }
}
