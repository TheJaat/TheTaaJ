//! Pointers: a mouse that says how far it moved, or a tablet that says
//! where it is - and the bytes and events each arrives as.
//!
//! Two sources, one result (`Report`):
//!
//!   - A PS/2 mouse, on the PC's keyboard controller, sends three bytes
//!     per movement (`Ps2Mouse`):
//!
//!     ```text
//!       byte 0   bit 0 left, 1 right, 2 middle button; bit 3 always 1;
//!                bit 4 the sign of X, 5 the sign of Y; 6, 7 overflow
//!       byte 1   X movement, the low eight bits of nine
//!       byte 2   Y movement, likewise - and up is positive
//!     ```
//!
//!   - A virtio input device sends Linux's input events, eight bytes
//!     each: a type, a code and a value (`Events`). A mouse sends
//!     relative movements (EV_REL), a tablet absolute positions
//!     (EV_ABS), both send buttons as keys (EV_KEY with BTN_LEFT...),
//!     and a SYN event says "that was one report: act on it now".

/// Buttons held, one bit each.
pub const LEFT: u8 = 1 << 0;
pub const RIGHT: u8 = 1 << 1;
pub const MIDDLE: u8 = 1 << 2;
/// The two side buttons a mouse may have (K46): back and forward.
pub const SIDE: u8 = 1 << 3;
pub const EXTRA: u8 = 1 << 4;

/// A tablet's position is scaled to 0..=ABSOLUTE_MAX on each axis,
/// whatever range the device itself uses; the screen scales it again to
/// its own size.
pub const ABSOLUTE_MAX: i32 = 0x7FFF;

/// What a pointer said, once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Report {
    /// Moved by (dx, dy) pixels - right and *down* are positive, as on
    /// the screen. `wheel`: the scroll wheel's clicks since the last
    /// report, positive away from the user (up), as Linux counts them.
    Relative { dx: i32, dy: i32, buttons: u8, wheel: i32 },
    /// Is at (x, y), each 0..=ABSOLUTE_MAX across the screen.
    Absolute { x: i32, y: i32, buttons: u8, wheel: i32 },
}

impl Report {
    pub fn buttons(&self) -> u8 {
        match *self {
            Report::Relative { buttons, .. } | Report::Absolute { buttons, .. } => buttons,
        }
    }

    pub fn wheel(&self) -> i32 {
        match *self {
            Report::Relative { wheel, .. } | Report::Absolute { wheel, .. } => wheel,
        }
    }
}

/// Which packets a PS/2 mouse sends: what it answered when asked its ID
/// after the "knocks" (K46). A mouse that knows none of them stays at 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ps2Format {
    /// ID 0: three bytes, three buttons.
    #[default]
    Plain,
    /// ID 3, "IntelliMouse": a fourth byte, the wheel (-128..127).
    Wheel,
    /// ID 4, "IntelliMouse Explorer": a fourth byte, the wheel in its low
    /// four bits (-8..7) and buttons 4 and 5 in bits 4 and 5.
    Explorer,
}

impl Ps2Format {
    /// The format a mouse's ID names; Plain for one not known.
    pub fn from_id(id: u8) -> Ps2Format {
        match id {
            3 => Ps2Format::Wheel,
            4 => Ps2Format::Explorer,
            _ => Ps2Format::Plain,
        }
    }

    fn length(self) -> usize {
        if self == Ps2Format::Plain { 3 } else { 4 }
    }
}

/// A PS/2 mouse's packets, a byte at a time.
#[derive(Default)]
pub struct Ps2Mouse {
    packet: [u8; 4],
    count: usize,
    format: Ps2Format,
}

impl Ps2Mouse {
    pub const fn new() -> Ps2Mouse {
        Ps2Mouse { packet: [0; 4], count: 0, format: Ps2Format::Plain }
    }

    /// For a mouse that answered the knocks with `format` (K46).
    pub const fn with_format(format: Ps2Format) -> Ps2Mouse {
        Ps2Mouse { packet: [0; 4], count: 0, format }
    }

    /// Feeds one byte from the mouse; a report once three have come.
    ///
    /// Bit 3 of the first byte is always set. A byte lost somewhere
    /// would shift every packet after it by one - buttons read as
    /// movement, for ever - so a first byte without bit 3 is thrown
    /// away until one with it comes. That finds the start again within
    /// a packet or two (a movement byte can have bit 3 set by chance;
    /// the next packets put it right).
    pub fn feed(&mut self, byte: u8) -> Option<Report> {
        if self.count == 0 && byte & 0x08 == 0 {
            return None;
        }
        self.packet[self.count] = byte;
        self.count += 1;
        if self.count < self.format.length() {
            return None;
        }
        self.count = 0;
        let [flags, x, y, extra] = self.packet;
        // Nine-bit numbers: the sign is in the first byte. On overflow
        // the movement is too big to say, and is better dropped than
        // read wrong.
        let nine = |low: u8, negative: bool, overflow: bool| -> i32 {
            match (overflow, negative) {
                (true, _) => 0,
                (false, true) => i32::from(low) - 256,
                (false, false) => i32::from(low),
            }
        };
        let dx = nine(x, flags & 0x10 != 0, flags & 0x40 != 0);
        let dy = nine(y, flags & 0x20 != 0, flags & 0x80 != 0);
        // The wheel: positive towards the user on the wire, positive away
        // from the user in a Report (Linux's sign) - so negated.
        let (wheel, more) = match self.format {
            Ps2Format::Plain => (0, 0),
            Ps2Format::Wheel => (-i32::from(extra as i8), 0),
            Ps2Format::Explorer => {
                let low = (extra & 0x0F) as i8;
                let z = if low & 0x08 != 0 { low - 16 } else { low };
                let side = if extra & 0x10 != 0 { SIDE } else { 0 };
                let more = if extra & 0x20 != 0 { EXTRA } else { 0 };
                (-i32::from(z), side | more)
            }
        };
        Some(Report::Relative { dx, dy: -dy, buttons: flags & (LEFT | RIGHT | MIDDLE) | more, wheel })
    }

    /// Forgets a packet half read - after the mouse was reset.
    pub fn restart(&mut self) {
        self.count = 0;
    }
}

/// Linux's input event types and codes - what virtio input devices
/// send (the virtio specification takes them from Linux's
/// `input-event-codes.h`).
pub mod codes {
    pub const EV_SYN: u16 = 0x00;
    pub const EV_KEY: u16 = 0x01;
    pub const EV_REL: u16 = 0x02;
    pub const EV_ABS: u16 = 0x03;
    pub const REL_X: u16 = 0x00;
    pub const REL_Y: u16 = 0x01;
    pub const REL_WHEEL: u16 = 0x08;
    pub const ABS_X: u16 = 0x00;
    pub const ABS_Y: u16 = 0x01;
    pub const BTN_LEFT: u16 = 0x110;
    pub const BTN_RIGHT: u16 = 0x111;
    pub const BTN_MIDDLE: u16 = 0x112;
    pub const BTN_SIDE: u16 = 0x113;
    pub const BTN_EXTRA: u16 = 0x114;
    /// Below this, a key code is a keyboard's key; from here up, buttons.
    pub const BTN_MISC: u16 = 0x100;
    /// Multitouch, Linux's "type B" (`input::touch`): which slot the
    /// events after this are about, and that slot's finger.
    pub const ABS_MT_SLOT: u16 = 0x2f;
    pub const ABS_MT_POSITION_X: u16 = 0x35;
    pub const ABS_MT_POSITION_Y: u16 = 0x36;
    /// A new number: a finger touched; -1: it lifted.
    pub const ABS_MT_TRACKING_ID: u16 = 0x39;
}

/// A virtio pointer's events, gathered into reports.
#[derive(Default)]
pub struct Events {
    dx: i32,
    dy: i32,
    x: Option<i32>,
    y: Option<i32>,
    /// The range each absolute axis uses: (minimum, maximum).
    x_range: (i32, i32),
    y_range: (i32, i32),
    buttons: u8,
    /// The wheel's clicks since the last report (K46).
    wheel: i32,
    /// Whether anything has changed since the last report.
    changed: bool,
    absolute: bool,
}

impl Events {
    /// For a device whose absolute axes (if it has any) run over these
    /// ranges - what the device says in its configuration.
    pub fn new(x_range: (i32, i32), y_range: (i32, i32)) -> Events {
        Events { x_range, y_range, ..Events::default() }
    }

    /// Takes one event. A report when it ends one (EV_SYN) and something
    /// changed.
    pub fn feed(&mut self, kind: u16, code: u16, value: u32) -> Option<Report> {
        let value = value as i32;
        match (kind, code) {
            (codes::EV_REL, codes::REL_X) => self.dx = self.dx.saturating_add(value),
            (codes::EV_REL, codes::REL_Y) => self.dy = self.dy.saturating_add(value),
            (codes::EV_REL, codes::REL_WHEEL) => self.wheel = self.wheel.saturating_add(value),
            (codes::EV_ABS, codes::ABS_X) => {
                self.x = Some(scale(value, self.x_range));
                self.absolute = true;
            }
            (codes::EV_ABS, codes::ABS_Y) => {
                self.y = Some(scale(value, self.y_range));
                self.absolute = true;
            }
            (codes::EV_KEY, codes::BTN_LEFT | codes::BTN_RIGHT | codes::BTN_MIDDLE | codes::BTN_SIDE | codes::BTN_EXTRA) => {
                let bit = match code {
                    codes::BTN_LEFT => LEFT,
                    codes::BTN_RIGHT => RIGHT,
                    codes::BTN_MIDDLE => MIDDLE,
                    codes::BTN_SIDE => SIDE,
                    _ => EXTRA,
                };
                // 0 is up; 1 down, 2 "still down" (repeat).
                if value == 0 {
                    self.buttons &= !bit;
                } else {
                    self.buttons |= bit;
                }
            }
            (codes::EV_SYN, _) => {
                if !self.changed {
                    return None;
                }
                self.changed = false;
                return Some(if self.absolute {
                    // An axis that did not move keeps its last place.
                    let report = Report::Absolute { x: self.x.unwrap_or(0), y: self.y.unwrap_or(0), buttons: self.buttons, wheel: self.wheel };
                    self.wheel = 0;
                    report
                } else {
                    let report = Report::Relative { dx: self.dx, dy: self.dy, buttons: self.buttons, wheel: self.wheel };
                    (self.dx, self.dy, self.wheel) = (0, 0, 0);
                    report
                });
            }
            _ => return None,
        }
        self.changed = true;
        None
    }
}

/// `value` within `(min, max)`, scaled to 0..=ABSOLUTE_MAX - clamped,
/// so a device that strays outside its own range lands on the edge.
pub(crate) fn scale(value: i32, (min, max): (i32, i32)) -> i32 {
    if max <= min {
        return value.clamp(0, ABSOLUTE_MAX);
    }
    let value = i64::from(value.clamp(min, max)) - i64::from(min);
    (value * i64::from(ABSOLUTE_MAX) / (i64::from(max) - i64::from(min))) as i32
}

/// Pointer acceleration (K46): a mouse moved fast goes further than its
/// counts say, one moved slowly exactly as far - so a small mouse pad
/// crosses a big screen and a button can still be hit to the pixel.
///
/// The X Window System's old rule, per report: a move of `m` counts
/// (the length of (dx, dy)) up to `threshold` is taken as it is; past it,
/// what is past is multiplied by `numerator / denominator`, the
/// direction kept. A mouse reports 100 to 200 times a second, so the
/// counts in one report are its speed. What the division leaves, a
/// fraction of a pixel, is kept for the next move: a slow, steady hand
/// does not lose it. A tablet says where it is: it is never accelerated.
///
/// The rule is the report's own, not the time's: the same reports give
/// the same pointer, under any load - what the tests rely on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Acceleration {
    level: u8,
    /// The fractions left over, in 1/denominator pixels.
    left: (i64, i64),
}

impl Default for Acceleration {
    fn default() -> Self {
        Acceleration::new(Acceleration::DEFAULT)
    }
}

impl Acceleration {
    /// Levels 0 (off: every count a pixel) to MAX.
    pub const MAX: u8 = 3;
    /// What a pointer starts with.
    pub const DEFAULT: u8 = 1;
    /// The counts per report taken as they are.
    pub const THRESHOLD: i64 = 4;
    /// The factor past the threshold at each level, as a fraction over
    /// DENOMINATOR: 1, 1.5, 2, 3.
    const NUMERATORS: [i64; Acceleration::MAX as usize + 1] = [2, 3, 4, 6];
    const DENOMINATOR: i64 = 2;

    /// A pointer at `level`, clamped to 0..=MAX.
    pub fn new(level: u8) -> Self {
        Acceleration { level: level.min(Acceleration::MAX), left: (0, 0) }
    }

    pub fn level(&self) -> u8 {
        self.level
    }

    /// The level changed; the fractions kept go.
    pub fn set_level(&mut self, level: u8) {
        *self = Acceleration::new(level);
    }

    /// A relative move of (dx, dy) counts, as pixels.
    pub fn apply(&mut self, dx: i32, dy: i32) -> (i32, i32) {
        let (dx, dy) = (i64::from(dx), i64::from(dy));
        let length = isqrt(dx * dx + dy * dy);
        let numerator = Acceleration::NUMERATORS[usize::from(self.level)];
        if self.level == 0 || length <= Acceleration::THRESHOLD {
            return (dx as i32, dy as i32);
        }
        // The new length, in 1/DENOMINATOR pixels.
        let scaled = Acceleration::THRESHOLD * Acceleration::DENOMINATOR + (length - Acceleration::THRESHOLD) * numerator;
        let step = |d: i64, left: &mut i64| -> i32 {
            // d * scaled / length, in 1/DENOMINATOR pixels, plus what was
            // left; whole pixels go, the rest stays (rounded towards zero,
            // so it stays below one pixel either way).
            let total = d * scaled / length + *left;
            let whole = total / Acceleration::DENOMINATOR;
            *left = total - whole * Acceleration::DENOMINATOR;
            whole.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        };
        let x = step(dx, &mut self.left.0);
        let y = step(dy, &mut self.left.1);
        (x, y)
    }
}

/// The integer square root: the largest r with r * r <= n.
fn isqrt(n: i64) -> i64 {
    if n < 2 {
        return n.max(0);
    }
    // Newton's method from above: it falls to the root and stops.
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(mouse: &mut Ps2Mouse, bytes: [u8; 3]) -> Option<Report> {
        assert_eq!(mouse.feed(bytes[0]), None);
        assert_eq!(mouse.feed(bytes[1]), None);
        mouse.feed(bytes[2])
    }

    #[test]
    fn a_ps2_packet_is_movement_and_buttons() {
        let mut mouse = Ps2Mouse::new();
        // Right 5, up 3, left button: the screen's y goes down.
        assert_eq!(packet(&mut mouse, [0x09, 5, 3]), Some(Report::Relative { dx: 5, dy: -3, buttons: LEFT, wheel: 0 }));
        // Left 1 and down 2 (both negative): nine-bit numbers.
        assert_eq!(packet(&mut mouse, [0x08 | 0x10 | 0x20, 0xFF, 0xFE]), Some(Report::Relative { dx: -1, dy: 2, buttons: 0, wheel: 0 }));
        // The farthest each way.
        assert_eq!(packet(&mut mouse, [0x08 | 0x10, 0x00, 0xFF]), Some(Report::Relative { dx: -256, dy: -255, buttons: 0, wheel: 0 }));
        // Overflow: movement dropped, buttons kept.
        assert_eq!(packet(&mut mouse, [0x08 | 0x40 | 0x80 | 0x06, 0x12, 0x34]), Some(Report::Relative { dx: 0, dy: 0, buttons: RIGHT | MIDDLE, wheel: 0 }));
    }

    #[test]
    fn a_ps2_mouse_finds_the_start_of_a_packet_again() {
        let mut mouse = Ps2Mouse::new();
        // A stray byte without bit 3 before a packet: thrown away.
        assert_eq!(mouse.feed(0x00), None);
        assert_eq!(mouse.feed(0x20), None);
        assert_eq!(packet(&mut mouse, [0x08, 7, 0]), Some(Report::Relative { dx: 7, dy: 0, buttons: 0, wheel: 0 }));
        // A packet cut short, and the mouse reset: start over.
        assert_eq!(mouse.feed(0x08), None);
        mouse.restart();
        assert_eq!(packet(&mut mouse, [0x08, 0, 1]), Some(Report::Relative { dx: 0, dy: -1, buttons: 0, wheel: 0 }));
    }

    #[test]
    fn a_virtio_mouse_reports_at_each_sync() {
        use codes::*;
        let mut events = Events::new((0, 0), (0, 0));
        assert_eq!(events.feed(EV_REL, REL_X, 3), None);
        assert_eq!(events.feed(EV_REL, REL_X, 4), None);
        assert_eq!(events.feed(EV_REL, REL_Y, (-2i32) as u32), None);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Relative { dx: 7, dy: -2, buttons: 0, wheel: 0 }));
        // Nothing new: no report.
        assert_eq!(events.feed(EV_SYN, 0, 0), None);
        // A button alone, then held while moving, then let go.
        assert_eq!(events.feed(EV_KEY, BTN_LEFT, 1), None);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Relative { dx: 0, dy: 0, buttons: LEFT, wheel: 0 }));
        events.feed(EV_REL, REL_Y, 1);
        events.feed(EV_KEY, BTN_RIGHT, 1);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Relative { dx: 0, dy: 1, buttons: LEFT | RIGHT, wheel: 0 }));
        events.feed(EV_KEY, BTN_LEFT, 0);
        events.feed(EV_KEY, BTN_MIDDLE, 2);
        assert_eq!(events.feed(EV_SYN, 0, 0).map(|report| report.buttons()), Some(RIGHT | MIDDLE));
        // Codes it does not know change nothing.
        assert_eq!(events.feed(EV_REL, 6, 1), None); // a horizontal wheel (REL_HWHEEL): not yet (the wheel, 8, is since K46)
        assert_eq!(events.feed(EV_KEY, 30, 1), None); // a keyboard's 'a'
        assert_eq!(events.feed(EV_SYN, 0, 0), None);
    }

    #[test]
    fn a_tablet_is_scaled_to_one_range() {
        use codes::*;
        // QEMU's tablet: 0..=32767 on both axes.
        let mut events = Events::new((0, 32767), (0, 32767));
        events.feed(EV_ABS, ABS_X, 16384);
        events.feed(EV_ABS, ABS_Y, 0);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Absolute { x: 16384, y: 0, buttons: 0, wheel: 0 }));
        // Only Y moved: X stays.
        events.feed(EV_ABS, ABS_Y, 32767);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Absolute { x: 16384, y: ABSOLUTE_MAX, buttons: 0, wheel: 0 }));
        // Another device's range, and a value outside it.
        let mut events = Events::new((100, 300), (-50, 50));
        events.feed(EV_ABS, ABS_X, 200);
        events.feed(EV_ABS, ABS_Y, 1000);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Absolute { x: ABSOLUTE_MAX / 2, y: ABSOLUTE_MAX, buttons: 0, wheel: 0 }));
        // A range that says nothing: the value as it is, clamped.
        let mut events = Events::new((0, 0), (5, 5));
        events.feed(EV_ABS, ABS_X, 40000);
        events.feed(EV_ABS, ABS_Y, 7);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Absolute { x: ABSOLUTE_MAX, y: 7, buttons: 0, wheel: 0 }));
        assert_eq!(scale(i32::MIN, (i32::MIN, i32::MAX)), 0);
        assert_eq!(scale(i32::MAX, (i32::MIN, i32::MAX)), ABSOLUTE_MAX);
    }

    // ---- K46: the wheel, the side buttons, acceleration ----------------------

    #[test]
    fn an_explorer_mouse_sends_its_wheel_and_side_buttons() {
        let mut mouse = Ps2Mouse::with_format(Ps2Format::Explorer);
        let mut feed = |bytes: [u8; 4]| bytes.iter().filter_map(|&b| mouse.feed(b)).last();
        // Wheel -1 on the wire (towards the user): +1... no - down, so -1 up is +1.
        assert_eq!(feed([0x08, 0, 0, 0x0F]), Some(Report::Relative { dx: 0, dy: 0, buttons: 0, wheel: 1 }));
        assert_eq!(feed([0x08, 0, 0, 0x01]), Some(Report::Relative { dx: 0, dy: 0, buttons: 0, wheel: -1 }));
        assert_eq!(feed([0x09, 3, 0, 0x30]), Some(Report::Relative { dx: 3, dy: 0, buttons: LEFT | SIDE | EXTRA, wheel: 0 }));
        assert_eq!(feed([0x08, 0, 0, 0x08]), Some(Report::Relative { dx: 0, dy: 0, buttons: 0, wheel: 8 }), "-8, the most it says");
    }

    #[test]
    fn a_wheel_mouse_sends_its_wheel_in_a_whole_byte() {
        let mut mouse = Ps2Mouse::with_format(Ps2Format::Wheel);
        let mut feed = |bytes: [u8; 4]| bytes.iter().filter_map(|&b| mouse.feed(b)).last();
        assert_eq!(feed([0x08, 0, 0, 0xFE]), Some(Report::Relative { dx: 0, dy: 0, buttons: 0, wheel: 2 }));
        assert_eq!(feed([0x08, 0, 0, 0x30]), Some(Report::Relative { dx: 0, dy: 0, buttons: 0, wheel: -48 }), "bits 4, 5 are wheel here, not buttons");
    }

    #[test]
    fn a_mouse_s_id_names_its_packets() {
        assert_eq!(Ps2Format::from_id(0), Ps2Format::Plain);
        assert_eq!(Ps2Format::from_id(3), Ps2Format::Wheel);
        assert_eq!(Ps2Format::from_id(4), Ps2Format::Explorer);
        assert_eq!(Ps2Format::from_id(0xFA), Ps2Format::Plain, "an ACK, not an ID: as plain");
        // A plain mouse's packets stay three bytes.
        let mut mouse = Ps2Mouse::with_format(Ps2Format::Plain);
        assert_eq!([0x08, 1, 0].iter().filter_map(|&b| mouse.feed(b)).last(), Some(Report::Relative { dx: 1, dy: 0, buttons: 0, wheel: 0 }));
    }

    #[test]
    fn a_virtio_wheel_and_side_buttons_reach_the_report() {
        use codes::*;
        let mut events = Events::default();
        events.feed(EV_REL, codes::REL_WHEEL, 1);
        events.feed(EV_REL, codes::REL_WHEEL, 1);
        events.feed(EV_KEY, codes::BTN_SIDE, 1);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Relative { dx: 0, dy: 0, buttons: SIDE, wheel: 2 }));
        events.feed(EV_REL, codes::REL_WHEEL, (-1i32) as u32);
        events.feed(EV_KEY, codes::BTN_SIDE, 0);
        events.feed(EV_KEY, codes::BTN_EXTRA, 1);
        assert_eq!(events.feed(EV_SYN, 0, 0), Some(Report::Relative { dx: 0, dy: 0, buttons: EXTRA, wheel: -1 }), "the wheel counted afresh");
        // A tablet's wheel too.
        let mut tablet = Events::new((0, 100), (0, 100));
        tablet.feed(EV_ABS, ABS_X, 50);
        tablet.feed(EV_REL, codes::REL_WHEEL, 1);
        assert_eq!(tablet.feed(EV_SYN, 0, 0).map(|r| r.wheel()), Some(1));
    }

    #[test]
    fn a_slow_move_is_taken_as_it_is_and_level_0_never_accelerates() {
        let mut slow = Acceleration::new(3);
        assert_eq!(slow.apply(3, -2), (3, -2), "under the threshold");
        assert_eq!(slow.apply(4, 0), (4, 0), "at it");
        let mut off = Acceleration::new(0);
        assert_eq!(off.apply(120, 120), (120, 120));
        assert_eq!(off.apply(-100, 50), (-100, 50));
        assert_eq!(Acceleration::default().level(), Acceleration::DEFAULT);
        assert_eq!(Acceleration::new(9).level(), Acceleration::MAX, "clamped");
    }

    #[test]
    fn a_fast_move_goes_further_and_keeps_its_direction() {
        // Level 2, twice past the threshold: 4 + (100 - 4) * 2 = 196.
        let mut two = Acceleration::new(2);
        assert_eq!(two.apply(100, 0), (196, 0));
        assert_eq!(two.apply(0, -100), (0, -196));
        // (60, 80) is 100 long: 196 along it is (117.6, 156.8).
        let mut diagonal = Acceleration::new(2);
        assert_eq!(diagonal.apply(60, 80), (117, 156));
        // Level 1: 4 + 96 * 1.5 = 148. Level 3: 4 + 96 * 3 = 292.
        assert_eq!(Acceleration::new(1).apply(100, 0), (148, 0));
        assert_eq!(Acceleration::new(3).apply(-100, 0), (-292, 0));
    }

    #[test]
    fn the_fractions_are_kept_for_the_next_move() {
        // Level 1, a move of 5: 4 + 1.5 = 5.5 pixels. Twice is 11.
        let mut one = Acceleration::new(1);
        assert_eq!(one.apply(5, 0), (5, 0));
        assert_eq!(one.apply(5, 0), (6, 0), "the half kept, now whole");
        assert_eq!(one.apply(-5, 0), (-5, 0), "back: the half cancels");
        // A new level starts afresh.
        one.set_level(1);
        assert_eq!(one.apply(5, 0), (5, 0));
    }

    #[test]
    fn integer_square_roots() {
        for n in 0..2000i64 {
            let r = isqrt(n);
            assert!(r * r <= n && (r + 1) * (r + 1) > n, "{n}");
        }
        assert_eq!(isqrt(-5), 0);
        let big = 2 * 2147483647i64 * 2147483647;
        let r = isqrt(big);
        assert!(r * r <= big && (r + 1) * (r + 1) > big);
    }
}
