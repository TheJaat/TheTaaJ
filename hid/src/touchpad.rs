//! A precision touchpad's fingers as a pointer (i2c-hid-1, K220): what
//! a laptop's touchpad does under the hand.
//!
//! A touchpad reports where its fingers are on the pad, in its own
//! units (`report::touchpad`, made into frames by `report::Frames`);
//! the display wants a mouse's motion, buttons and wheel. So:
//!
//! - **one finger** moves the pointer by how far it moved, scaled so
//!   that crossing the pad's width is TRAVEL pixels (the same on both
//!   axes, so a circle stays a circle when the pad's units are square,
//!   as Microsoft's rules ask);
//! - **two fingers** scroll: their mean movement up or down, a wheel
//!   click every SCROLL_STEP of the pad's width - fingers moving up
//!   (away from the user) are the wheel turned away from the user;
//! - **the pad pressed** (a clickpad's button) is the left button, or
//!   the right one if two fingers are down as it goes down;
//! - **a tap** - one finger down and up within TAP_MS, hardly moved - is
//!   a left click, a two-finger tap a right click.
//!
//! A change in the fingers down (one more, one fewer) starts their
//! movement afresh: a finger put down is not a jump from where the last
//! one was. A finger said to move more than a quarter of the pad in one
//! frame is taken as a new touch (a device's ID mistake), not a leap.
//!
//! Nothing here reads a device or a clock: the frames and the time come
//! in, the pointer's events go out - host-tested, and fuzzed.

use crate::report::{self, Descriptor, Frame, Kind};

/// Pixels the pointer moves for a finger crossing the whole pad.
pub const TRAVEL: i64 = 1600;
/// A wheel click for every this many parts of the pad's width moved by
/// two fingers (a twentieth: about 5 mm on a 100 mm pad).
pub const SCROLL_STEP: i64 = 20;
/// The longest a tap's finger may stay down.
pub const TAP_MS: u64 = 180;
/// The furthest a tap's finger may move, in parts of the pad's width
/// (a fiftieth: about 2 mm).
pub const TAP_TRAVEL: i64 = 50;

/// What the display is sent: a mouse's report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Event {
    pub buttons: u8,
    pub dx: i32,
    pub dy: i32,
    pub wheel: i8,
}

const LEFT: u8 = 1;
const RIGHT: u8 = 2;

/// One touchpad's movement, frame to frame.
pub struct Motion {
    /// The pad's width in its own units (X's logical range): at least 1.
    width: i64,
    /// The fingers of the last frame, by number.
    last: [Option<(i32, i32)>; report::FRAME_FINGERS],
    /// How many fingers the last frame had.
    down: usize,
    /// Parts of a pixel and of a wheel click not yet sent (in the pad's
    /// units times TRAVEL, and in its units).
    rest: (i64, i64, i64),
    /// The button held, while the pad is pressed: LEFT or RIGHT.
    pressed: u8,
    /// A touch that may be a tap: when it began, the most fingers it
    /// had, how far they moved (in the pad's units), whether the pad
    /// was pressed during it.
    touch: Option<Touch>,
}

#[derive(Clone, Copy)]
struct Touch {
    since: u64,
    fingers: usize,
    moved: i64,
    clicked: bool,
}

impl Motion {
    /// For a pad whose fingers' X runs over `x_min..=x_max`.
    pub fn new(x_min: i32, x_max: i32) -> Motion {
        let width = (i64::from(x_max) - i64::from(x_min)).max(1);
        Motion { width, last: [None; report::FRAME_FINGERS], down: 0, rest: (0, 0, 0), pressed: 0, touch: None }
    }

    /// A frame of fingers (`report::Frames`'s), the pad's button as the
    /// same report said, at `now_ms`: the events for the display, each
    /// given to `out` - none for a frame that changes nothing.
    pub fn frame(&mut self, now_ms: u64, frame: &Frame, button: bool, out: &mut impl FnMut(Event)) {
        let fingers = frame.fingers();
        let count = fingers.len();
        // The button: which one is chosen as the pad goes down, kept
        // until it comes up.
        let buttons_before = self.pressed;
        if button && self.pressed == 0 {
            self.pressed = if count >= 2 { RIGHT } else { LEFT };
        } else if !button {
            self.pressed = 0;
        }
        // The movement, from the fingers that were down before too.
        let (mut dx, mut dy, mut moved) = (0i64, 0i64, 0i64);
        let jump = self.width / 4;
        let mut matched = 0i64;
        if count == self.down {
            for &(number, x, y) in fingers {
                let Some((was_x, was_y)) = self.last.get(usize::from(number)).copied().flatten() else { continue };
                let (fx, fy) = (i64::from(x) - i64::from(was_x), i64::from(y) - i64::from(was_y));
                if fx.abs() > jump || fy.abs() > jump {
                    continue;
                }
                dx += fx;
                dy += fy;
                moved = moved.max(fx.abs().max(fy.abs()));
                matched += 1;
            }
        }
        self.last = [None; report::FRAME_FINGERS];
        for &(number, x, y) in fingers {
            if let Some(slot) = self.last.get_mut(usize::from(number)) {
                *slot = Some((x, y));
            }
        }
        let changed = count != self.down;
        self.down = count;
        if changed {
            self.rest = (0, 0, 0);
        }
        // A tap: watched from the first finger down to the last up.
        match (&mut self.touch, count) {
            (None, 0) => {}
            (None, n) => self.touch = Some(Touch { since: now_ms, fingers: n, moved: 0, clicked: button }),
            (Some(touch), 0) => {
                let touch = *touch;
                self.touch = None;
                let quick = now_ms.saturating_sub(touch.since) <= TAP_MS;
                let still = touch.moved * TAP_TRAVEL <= self.width;
                if quick && still && !touch.clicked && self.pressed == 0 {
                    let tapped = if touch.fingers >= 2 { RIGHT } else { LEFT };
                    out(Event { buttons: tapped, ..Event::default() });
                    out(Event::default());
                    return;
                }
            }
            (Some(touch), n) => {
                touch.fingers = touch.fingers.max(n);
                touch.moved += moved;
                touch.clicked |= button;
            }
        }
        let mut event = Event { buttons: self.pressed, ..Event::default() };
        match (count, matched) {
            (1, 1) => {
                // In the pad's units times TRAVEL, so nothing is lost to
                // rounding: what is short of a pixel is kept for the next.
                self.rest.0 += dx * TRAVEL;
                self.rest.1 += dy * TRAVEL;
                event.dx = (self.rest.0 / self.width).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                event.dy = (self.rest.1 / self.width).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                self.rest.0 -= i64::from(event.dx) * self.width;
                self.rest.1 -= i64::from(event.dy) * self.width;
            }
            (2, 2) => {
                // The mean of the two: up (y falling) is away from the user.
                self.rest.2 -= dy / 2;
                let step = (self.width / SCROLL_STEP).max(1);
                let clicks = (self.rest.2 / step).clamp(-127, 127);
                self.rest.2 -= clicks * step;
                event.wheel = clicks as i8;
            }
            _ => {}
        }
        if event.dx != 0 || event.dy != 0 || event.wheel != 0 || event.buttons != buttons_before {
            out(event);
        }
    }
}

/// The touchpad's fingers' X range, for `Motion::new`: the first
/// finger's X field in a touch pad application. None if the descriptor
/// has no touchpad (it is then read as a mouse, `report::pointer`).
pub fn x_range(d: &Descriptor) -> Option<(i32, i32)> {
    let pad = d.collections().iter().position(|c| c.kind == 1 && c.usage == report::TOUCH_PAD)?;
    d.fields()
        .iter()
        .find(|f| f.kind == Kind::Input && f.usage == report::X && !f.relative && f.application as usize == pad && d.collections().get(f.collection as usize).is_some_and(|c| c.usage == report::FINGER))
        .map(|f| (f.logical_min, f.logical_max))
}

/// The Input Mode feature (Digitizer 0x52): 3 is "touchpad", the
/// precision touchpad's own reports; a touchpad starts in 0, a mouse's.
pub const INPUT_MODE: report::Usage = report::usage(report::DIGITIZER, 0x52);
/// Selective reporting (Digitizer 0x57, 0x58): the surface's and the
/// button's reports switched on.
pub const SURFACE_SWITCH: report::Usage = report::usage(report::DIGITIZER, 0x57);
pub const BUTTON_SWITCH: report::Usage = report::usage(report::DIGITIZER, 0x58);
pub const MODE_TOUCHPAD: u32 = 3;

/// The feature report that turns a precision touchpad's own reports on:
/// its report ID, and the report (that ID's byte first if the
/// descriptor has IDs) with Input Mode 3 - and, if the same report has
/// them, the surface and button switches on. None without Input Mode.
pub fn input_mode_report(d: &Descriptor, out: &mut [u8; 16]) -> Option<(u8, usize)> {
    let mode = d.fields().iter().find(|f| f.kind == Kind::Feature && f.usage == INPUT_MODE && f.variable)?;
    let id = mode.report_id;
    let skip = if d.has_ids { 8 } else { 0 };
    // The report's length: to the end of its last feature field.
    let bits = d.fields().iter().filter(|f| f.kind == Kind::Feature && f.report_id == id).map(|f| f.bit + u32::from(f.size)).max()?;
    let length = (skip + bits).div_ceil(8) as usize;
    if length > out.len() {
        return None;
    }
    out[..length].fill(0);
    if d.has_ids {
        out[0] = id;
    }
    for field in d.fields().iter().filter(|f| f.kind == Kind::Feature && f.report_id == id && f.variable) {
        let value = match field.usage {
            INPUT_MODE => MODE_TOUCHPAD,
            SURFACE_SWITCH | BUTTON_SWITCH => 1,
            _ => continue,
        };
        for n in 0..u32::from(field.size).min(32) {
            if value >> n & 1 != 0 {
                let at = skip + field.bit + n;
                out[(at / 8) as usize] |= 1 << (at % 8);
            }
        }
    }
    Some((id, length))
}
