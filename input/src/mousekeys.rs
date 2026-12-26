//! Mouse keys (K127): the numeric keypad moves the pointer and presses
//! its buttons, for people who cannot hold or steer a mouse.
//!
//! As X11's AccessX has it (the X Keyboard Extension's `MouseKeys` and
//! `MouseKeysAccel` controls, xkeyboard-config's `keypad(pointerkeys)`)
//! and Windows' Mouse Keys:
//!
//!   - **8 2 4 6** move up, down, left, right; **7 9 1 3** the diagonals.
//!     Keys held together add up (8 and 6: up and right).
//!   - **5** clicks the chosen button, **+** clicks it twice.
//!   - **/ * -** choose the button: left, middle, right - X's KP_Divide,
//!     KP_Multiply and KP_Subtract (buttons 1, 2 and 3). Left at first.
//!   - **0** holds the chosen button down (a drag), **.** lets go every
//!     button held so - X's KP_Insert and KP_Delete (LockPtrBtn). Every
//!     one, not only the chosen: a person who chose another button
//!     meanwhile is never left with one stuck down.
//!   - **Shift+Alt+NumLock** turns mouse keys on and off (Windows' Left
//!     Alt+Left Shift+Num Lock; either Shift or Alt here). NumLock itself
//!     still goes on to the keyboard: it is a key between Alt and Shift,
//!     so the layouts' Alt+Shift switch (layouts-2) does not fire.
//!
//! While on, the keypad's keys above are taken here and never reach the
//! keyboard: they no longer type digits (Enter and NumLock still do what
//! they did). Off - the default - nothing is taken, and every key goes on
//! as before (`off_takes_nothing`).
//!
//! **The acceleration is X's** (`_XkbPtrAccelExpire` in the X server's
//! xkb/xkbActions.c), with its defaults (`XkbInitControls`): a key
//! pressed moves the pointer one pixel at once; after `delay` (160 ms)
//! it moves again every `interval` (40 ms), the n-th time by
//! `max_speed * (n / time_to_max) ^ 1.5` pixels rounded up (X's
//! `mk_curve` 500: the exponent is 1 + 500/1000), until `time_to_max`
//! (30) intervals, then `max_speed` (30) pixels each. In ticks of 10 ms,
//! 160 and 40 ms are 16 and 4 ticks exactly.
//!
//! Pure logic with the time passed in (the caller's ticks): what it
//! makes is kept as `Event`s, taken by the caller (`take`), who moves the
//! pointer through the same path a mouse's reports go - so windows see
//! ordinary pointer events.
//!
//! **The keys' buttons are their own** (`Buttons`): the caller keeps what
//! mouse keys holds apart from what a mouse (or touchscreen) holds, and
//! windows see the two together. A mouse's report says only what the
//! mouse holds, so it neither lets go a drag keypad 0 holds, nor is a
//! button held on the mouse let go by keypad 5's click.

/// X's mouse keys acceleration, in ticks of 10 ms and pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Accel {
    /// From the press to the second move (X's `mk_delay`, 160 ms).
    pub delay: u64,
    /// Between moves after that (X's `mk_interval`, 40 ms).
    pub interval: u64,
    /// Moves until full speed (X's `mk_time_to_max`, 30).
    pub time_to_max: u32,
    /// Pixels a move at full speed (X's `mk_max_speed`, 30).
    pub max_speed: u32,
}

impl Accel {
    /// The X server's defaults (`XkbInitControls`).
    pub const X: Accel = Accel { delay: 16, interval: 4, time_to_max: 30, max_speed: 30 };

    /// Pixels the `count`-th timed move goes (from 1): X's curve with
    /// `mk_curve` 500, `max_speed * (count / time_to_max) ^ 1.5`, rounded
    /// up (X's `ceil` for a positive step) - found exactly in integers,
    /// as the least `s` with `s^2 * T^3 >= max^2 * count^3`, since there
    /// is no floating point `pow` here.
    pub fn speed(&self, count: u32) -> u32 {
        let (max, to_max) = (self.max_speed, self.time_to_max.max(1));
        if count >= to_max {
            return max;
        }
        let (count, t, m) = (u64::from(count), u64::from(to_max), u64::from(max));
        let want = m * m * count * count * count;
        (1..=max).find(|&s| u64::from(s) * u64::from(s) * t * t * t >= want).unwrap_or(max)
    }
}

/// Mouse keys' speeds (K127, m8-small-1): `abi::display::MOUSE_KEYS_SPEED`'s
/// levels, slowest first. Each keeps X's delay and interval and changes
/// how soon the pointer is at full speed and how fast that is - slower
/// for a hand that needs to place it to the pixel, faster across a big
/// screen. Level 2 is X's own.
pub const SPEEDS: [Accel; 5] = [
    Accel { time_to_max: 60, max_speed: 10, ..Accel::X },
    Accel { time_to_max: 45, max_speed: 20, ..Accel::X },
    Accel::X,
    Accel { time_to_max: 20, max_speed: 45, ..Accel::X },
    Accel { time_to_max: 10, max_speed: 60, ..Accel::X },
];

/// The level mouse keys starts at: X's acceleration.
pub const SPEED_DEFAULT: u8 = 2;

/// The buttons, as the display's `Mouse` keeps them (a report's bits).
pub const LEFT: u8 = 1;
pub const RIGHT: u8 = 2;
pub const MIDDLE: u8 = 4;

const NUM_LOCK: u16 = 69;
const KP_ASTERISK: u16 = 55;
const KP_MINUS: u16 = 74;
const KP_PLUS: u16 = 78;
const KP_5: u16 = 76;
const KP_0: u16 = 82;
const KP_DOT: u16 = 83;
const KP_SLASH: u16 = 98;

/// The direction keys (Linux key codes) and where each goes.
const DIRECTIONS: [(u16, i32, i32); 8] = [
    (71, -1, -1), // 7
    (72, 0, -1),  // 8
    (73, 1, -1),  // 9
    (75, -1, 0),  // 4
    (77, 1, 0),   // 6
    (79, -1, 1),  // 1
    (80, 0, 1),   // 2
    (81, 1, 1),   // 3
];

fn direction(code: u16) -> Option<usize> {
    DIRECTIONS.iter().position(|&(c, _, _)| c == code)
}

/// The keypad's keys mouse keys takes while on.
fn keypad(code: u16) -> bool {
    direction(code).is_some() || matches!(code, KP_ASTERISK | KP_MINUS | KP_PLUS | KP_5 | KP_0 | KP_DOT | KP_SLASH)
}

/// What mouse keys made, for the caller to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// The pointer moved by this many pixels.
    Move { dx: i32, dy: i32 },
    /// Mouse keys holds these buttons down now (all it holds: LEFT,
    /// RIGHT, MIDDLE) - its own share only, for `Buttons::keys`; a
    /// mouse's buttons are not in it.
    Buttons(u8),
    /// Mouse keys turned on or off by Shift+Alt+NumLock - to be said, the
    /// user may have pressed it by chance.
    MouseKeys(bool),
}

/// The most events kept between two `take`s: a double click is four, a
/// toggle off two; keys come one at a time and are taken after each.
const EVENTS: usize = 16;

/// What `take` hands over, in order.
#[derive(Clone, Copy, Debug)]
pub struct Events {
    items: [Event; EVENTS],
    length: usize,
    at: usize,
}

impl Events {
    const fn new() -> Events {
        Events { items: [Event::Buttons(0); EVENTS], length: 0, at: 0 }
    }

    pub fn as_slice(&self) -> &[Event] {
        &self.items[self.at..self.length]
    }
}

impl Iterator for Events {
    type Item = Event;
    fn next(&mut self) -> Option<Event> {
        (self.at < self.length).then(|| {
            self.at += 1;
            self.items[self.at - 1]
        })
    }
}

/// The pointer moving: when it moves next, and how many timed moves so
/// far (the acceleration's count).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Motion {
    next: u64,
    count: u32,
}

pub struct MouseKeys {
    on: bool,
    accel: Accel,
    /// Shift and Alt held (left and right bits), as passed on to the
    /// keyboard - so a latched Shift (sticky keys) counts too.
    shift: u8,
    alt: u8,
    /// NumLock down now: its keyboard's own repeats do not toggle again.
    num_lock: bool,
    /// Keys below 128 whose down was taken here: their repeats and up are
    /// taken too, even after mouse keys is turned off - the keyboard never
    /// saw the down. (A keypad key held when mouse keys came on went to
    /// the keyboard: its up goes there too.)
    taken: u128,
    /// The direction keys held, a bit each (DIRECTIONS' order).
    held: u8,
    /// The button 5, + and 0 press.
    button: u8,
    /// The buttons 0 holds down.
    locked: u8,
    /// The buttons last told down (`Event::Buttons`): mouse keys' own
    /// share, which only these events change (`Buttons::keys`) - a
    /// mouse's report never does - so it is what the caller holds for
    /// the keys, and an event that would not change it is not sent.
    sent: u8,
    motion: Option<Motion>,
    events: Events,
}

impl Default for MouseKeys {
    fn default() -> MouseKeys {
        MouseKeys::new()
    }
}

impl MouseKeys {
    /// Off, X's acceleration.
    pub const fn new() -> MouseKeys {
        MouseKeys {
            on: false,
            accel: Accel::X,
            shift: 0,
            alt: 0,
            num_lock: false,
            taken: 0,
            held: 0,
            button: LEFT,
            locked: 0,
            sent: 0,
            motion: None,
            events: Events::new(),
        }
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// Its speed, a level of `SPEEDS` (K127, m8-small-1).
    pub fn speed(&self) -> u8 {
        SPEEDS.iter().position(|accel| *accel == self.accel).map_or(SPEED_DEFAULT, |at| at as u8)
    }

    /// Its speed set to `level` of `SPEEDS`: false (nothing changed) for
    /// a level past them. A move under way goes on from as far along
    /// the new curve as it was along the old one: at full speed, the new
    /// full speed.
    pub fn set_speed(&mut self, level: u8) -> bool {
        let Some(accel) = SPEEDS.get(usize::from(level)) else { return false };
        let before = self.accel.time_to_max.max(1);
        self.accel = *accel;
        if let Some(motion) = self.motion.as_mut() {
            let share = u64::from(motion.count.min(before)) * u64::from(accel.time_to_max) / u64::from(before);
            motion.count = share as u32;
        }
        true
    }

    fn push(&mut self, event: Event) {
        // EVENTS is more than one key or one `due` makes; the caller takes
        // them after each. Kept rather than overrun if it ever were not.
        if self.events.length < EVENTS {
            self.events.items[self.events.length] = event;
            self.events.length += 1;
        }
    }

    fn buttons(&mut self, buttons: u8) {
        if buttons != self.sent {
            self.sent = buttons;
            self.push(Event::Buttons(buttons));
        }
    }

    fn click(&mut self) {
        self.buttons(self.locked | self.button);
        self.buttons(self.locked);
    }

    /// Mouse keys on or off. Off, the pointer stops and every button it
    /// held is let go (no button left down that no key can let go).
    pub fn set(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        if !on {
            self.held = 0;
            self.motion = None;
            self.locked = 0;
            self.buttons(0);
        }
    }

    /// What was made since the last take, in order.
    pub fn take(&mut self) -> Events {
        core::mem::replace(&mut self.events, Events::new())
    }

    /// Key `code` went down or up at tick `now` (after sticky, slow and
    /// bounce keys): true if it is taken here - not to be passed on to
    /// the keyboard.
    pub fn key(&mut self, code: u16, down: bool, now: u64) -> bool {
        let side = |left: u16| if code == left { 1 } else { 2 };
        match code {
            42 | 54 => set_bit(&mut self.shift, side(42), down),
            56 | 100 => set_bit(&mut self.alt, side(56), down),
            NUM_LOCK => {
                if down && !self.num_lock && self.shift != 0 && self.alt != 0 {
                    let on = !self.on;
                    self.set(on);
                    self.push(Event::MouseKeys(on));
                }
                self.num_lock = down;
            }
            _ => {}
        }
        let bit = 1u128 << (code % 128);
        if code < 128 && self.taken & bit != 0 {
            if !down {
                self.taken &= !bit;
                self.release(code);
            }
            // (A down: the keyboard's own repeat of a key held - nothing,
            // the motion has its own clock.)
            return true;
        }
        if !self.on || !down || !keypad(code) {
            return false;
        }
        self.taken |= bit;
        self.press(code, now);
        true
    }

    fn press(&mut self, code: u16, now: u64) {
        if let Some(at) = direction(code) {
            let still = self.held == 0;
            self.held |= 1 << at;
            if still {
                // One pixel at once, as X's MovePtr does, then the timer.
                let (dx, dy) = self.heading();
                self.moved(dx, dy);
                self.motion = Some(Motion { next: now + self.accel.delay, count: 0 });
            }
            return;
        }
        match code {
            KP_5 => self.click(),
            KP_PLUS => {
                self.click();
                self.click();
            }
            KP_SLASH => self.button = LEFT,
            KP_ASTERISK => self.button = MIDDLE,
            KP_MINUS => self.button = RIGHT,
            KP_0 => {
                self.locked |= self.button;
                self.buttons(self.locked);
            }
            KP_DOT => {
                self.locked = 0;
                self.buttons(0);
            }
            _ => {}
        }
    }

    fn release(&mut self, code: u16) {
        if let Some(at) = direction(code) {
            self.held &= !(1 << at);
            if self.held == 0 {
                self.motion = None;
            }
        }
    }

    /// Where the held direction keys point together, each axis -1 to 1.
    fn heading(&self) -> (i32, i32) {
        let (mut dx, mut dy) = (0, 0);
        for (at, &(_, x, y)) in DIRECTIONS.iter().enumerate() {
            if self.held & (1 << at) != 0 {
                dx += x;
                dy += y;
            }
        }
        (dx.signum(), dy.signum())
    }

    fn moved(&mut self, dx: i32, dy: i32) {
        if (dx, dy) != (0, 0) {
            self.push(Event::Move { dx, dy });
        }
    }

    /// When to call `due` next: the pointer's next move, while it moves.
    pub fn next(&self) -> Option<u64> {
        self.motion.map(|motion| motion.next)
    }

    /// The moves the time `now` makes. A caller woken late gets the moves
    /// it missed (at most a second's), added up into one.
    pub fn due(&mut self, now: u64) {
        let Some(mut motion) = self.motion else { return };
        let (x, y) = self.heading();
        let (mut dx, mut dy) = (0, 0);
        let mut steps = 0;
        let interval = self.accel.interval.max(1);
        while motion.next <= now && steps < 25 {
            motion.count = motion.count.saturating_add(1).min(self.accel.time_to_max);
            let speed = self.accel.speed(motion.count) as i32;
            dx += x * speed;
            dy += y * speed;
            motion.next += interval;
            steps += 1;
        }
        // Far behind (the loop asleep for more than a second): from now.
        if motion.next <= now {
            motion.next = now + interval;
        }
        self.motion = Some(motion);
        self.moved(dx, dy);
    }
}

/// The pointer's buttons from its two sources (bounce-mouse-keys-1): a
/// mouse's (or a touchscreen's) report and mouse keys' `Event::Buttons`.
/// Each sets only its own share; a button is down while either holds it,
/// and goes down or up only when the two together change.
///
/// One share for both did not work: a mouse nudged during keypad 0's
/// drag reported buttons 0 and let the drag go, while mouse keys still
/// thought it held - keypad 0 and 5 then did nothing until `.`; and
/// keypad 5's click let go a button held down on the mouse.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Buttons {
    device: u8,
    keys: u8,
}

impl Buttons {
    pub const fn new() -> Buttons {
        Buttons { device: 0, keys: 0 }
    }

    /// The buttons down: either source's.
    pub fn down(&self) -> u8 {
        self.device | self.keys
    }

    /// What mouse keys holds.
    pub fn keys_held(&self) -> u8 {
        self.keys
    }

    /// A mouse's report: these buttons down on it. Returns the buttons
    /// that went down (none if mouse keys already held them).
    pub fn device(&mut self, buttons: u8) -> u8 {
        let before = self.down();
        self.device = buttons;
        self.down() & !before
    }

    /// Mouse keys' `Event::Buttons`: these held by the keys. Returns the
    /// buttons that went down.
    pub fn keys(&mut self, buttons: u8) -> u8 {
        let before = self.down();
        self.keys = buttons;
        self.down() & !before
    }
}

fn set_bit(bits: &mut u8, bit: u8, on: bool) {
    if on {
        *bits |= bit;
    } else {
        *bits &= !bit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    const SHIFT: u16 = 42;
    const ALT: u16 = 56;
    const KP_8: u16 = 72;
    const KP_6: u16 = 77;
    const KP_4: u16 = 75;
    const KP_9: u16 = 73;
    const KP_1: u16 = 79;

    fn on() -> MouseKeys {
        let mut keys = MouseKeys::new();
        keys.set(true);
        assert!(keys.take().as_slice().is_empty());
        keys
    }

    /// Each timed move's pixels, holding keypad 6 from tick 0 for `moves`.
    fn steps(keys: &mut MouseKeys, moves: usize) -> Vec<i32> {
        assert!(keys.key(KP_6, true, 0));
        let mut out = Vec::new();
        let _ = keys.take();
        while out.len() < moves {
            let at = keys.next().expect("not moving");
            keys.due(at);
            for event in keys.take() {
                if let Event::Move { dx, .. } = event {
                    out.push(dx);
                }
            }
        }
        out
    }

    #[test]
    fn its_speed_is_a_level_and_changes_the_curve() {
        // m8-small-1: level 2 is X's; slower levels reach a lower top
        // later, faster ones a higher top sooner; a level past them is
        // refused and changes nothing.
        let mut keys = on();
        assert_eq!(keys.speed(), SPEED_DEFAULT);
        assert_eq!(SPEEDS[usize::from(SPEED_DEFAULT)], Accel::X);
        let x = steps(&mut keys, 70);
        assert_eq!(x[29], 30, "X's top after 30 moves");
        assert_eq!(*x.iter().max().unwrap(), 30);
        for level in 0..SPEEDS.len() as u8 {
            let mut keys = on();
            assert!(keys.set_speed(level));
            assert_eq!(keys.speed(), level);
            let got = steps(&mut keys, 70);
            let accel = SPEEDS[usize::from(level)];
            assert_eq!(*got.iter().max().unwrap(), accel.max_speed as i32, "level {level}'s top");
            assert_eq!(got[accel.time_to_max as usize - 1], accel.max_speed as i32, "level {level} at full speed in time");
            assert!(got[0] < accel.max_speed as i32, "level {level} at full speed at once");
            assert!(got.windows(2).all(|pair| pair[0] <= pair[1]), "level {level} slowed while held");
        }
        let total = |level: u8| {
            let mut keys = on();
            keys.set_speed(level);
            steps(&mut keys, 40).iter().sum::<i32>()
        };
        assert!((0..4).all(|level| total(level) < total(level + 1)), "each level faster than the one before");
        let mut keys = on();
        assert!(keys.set_speed(4));
        assert!(!keys.set_speed(5));
        assert!(!keys.set_speed(255));
        assert_eq!(keys.speed(), 4, "a refused level changed it");
    }

    #[test]
    fn a_slower_speed_takes_a_move_under_way_down_to_its_top() {
        let mut keys = on();
        let fast = steps(&mut keys, 40);
        assert_eq!(*fast.last().unwrap(), 30);
        assert!(keys.set_speed(0));
        let at = keys.next().unwrap();
        keys.due(at);
        let next: Vec<Event> = keys.take().collect();
        assert_eq!(next, [Event::Move { dx: 10, dy: 0 }], "not at the new top at once");
    }

    fn tap(keys: &mut MouseKeys, code: u16, now: u64) -> Vec<Event> {
        assert!(keys.key(code, true, now), "{code} taken");
        assert!(keys.key(code, false, now), "{code}'s up taken");
        keys.take().collect()
    }

    #[test]
    fn off_takes_nothing() {
        let mut keys = MouseKeys::new();
        for code in [KP_8, KP_5, KP_0, KP_DOT, KP_SLASH, KP_ASTERISK, KP_MINUS, KP_PLUS, NUM_LOCK, 96, 30] {
            assert!(!keys.key(code, true, 0), "{code}");
            assert!(!keys.key(code, false, 0), "{code}");
        }
        assert!(keys.take().as_slice().is_empty());
        assert_eq!(keys.next(), None);
    }

    #[test]
    fn shift_alt_num_lock_turns_it_on_and_off() {
        let mut keys = MouseKeys::new();
        // NumLock alone, or with Shift only: nothing.
        assert!(!keys.key(NUM_LOCK, true, 0));
        assert!(!keys.key(NUM_LOCK, false, 0));
        keys.key(SHIFT, true, 0);
        keys.key(NUM_LOCK, true, 0);
        keys.key(NUM_LOCK, false, 0);
        assert!(!keys.on());
        // Shift+Alt+NumLock: on, NumLock still passed on (not taken).
        keys.key(ALT, true, 0);
        assert!(!keys.key(NUM_LOCK, true, 0));
        assert!(keys.on());
        // Its keyboard's repeats do not turn it back.
        keys.key(NUM_LOCK, true, 5);
        keys.key(NUM_LOCK, false, 6);
        assert_eq!(keys.take().as_slice(), [Event::MouseKeys(true)]);
        // The right Shift and the right Alt work too: off again.
        keys.key(SHIFT, false, 7);
        keys.key(ALT, false, 7);
        keys.key(54, true, 8);
        keys.key(100, true, 8);
        keys.key(NUM_LOCK, true, 8);
        assert!(!keys.on());
        assert_eq!(keys.take().as_slice(), [Event::MouseKeys(false)]);
    }

    #[test]
    fn the_keypad_no_longer_types_while_on_but_enter_does() {
        let mut keys = on();
        for code in [71, 72, 73, 75, 76, 77, 79, 80, 81, 82, 83, KP_SLASH, KP_ASTERISK, KP_MINUS, KP_PLUS] {
            assert!(keys.key(code, true, 0), "{code}");
            assert!(keys.key(code, false, 0), "{code}");
        }
        // The keypad's Enter, NumLock and the top row's 8: still keys.
        for code in [96, NUM_LOCK, 9] {
            assert!(!keys.key(code, true, 0), "{code}");
            assert!(!keys.key(code, false, 0), "{code}");
        }
    }

    #[test]
    fn a_direction_moves_one_pixel_then_accelerates_as_x() {
        let mut keys = on();
        assert!(keys.key(KP_6, true, 100));
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: 1, dy: 0 }]);
        // Nothing until the delay (160 ms, 16 ticks).
        assert_eq!(keys.next(), Some(116));
        keys.due(115);
        assert!(keys.take().as_slice().is_empty());
        // Then every 40 ms, faster each time, to 30 pixels after 30.
        let mut speeds = Vec::new();
        let mut now = 116;
        for _ in 0..32 {
            assert_eq!(keys.next(), Some(now));
            keys.due(now);
            match keys.take().as_slice() {
                [Event::Move { dx, dy: 0 }] => speeds.push(*dx),
                other => panic!("{other:?}"),
            }
            now += 4;
        }
        // X's ceil(30 * (n / 30) ^ 1.5): 0.18 -> 1, n = 10: 5.77 -> 6,
        // n = 20: 16.33 -> 17, n = 29: 28.5 -> 29, then 30.
        assert_eq!(speeds[0], 1);
        assert_eq!(speeds[9], 6);
        assert_eq!(speeds[19], 17);
        assert_eq!(speeds[28], 29);
        assert_eq!(&speeds[29..], [30, 30, 30]);
        assert!(speeds.windows(2).all(|pair| pair[0] <= pair[1]), "{speeds:?}");
        // Let go: it stops.
        assert!(keys.key(KP_6, false, now));
        assert_eq!(keys.next(), None);
        keys.due(now + 100);
        assert!(keys.take().as_slice().is_empty());
    }

    #[test]
    fn the_curve_matches_xs_formula() {
        // Each step against the floating point formula, X's own.
        let accel = Accel::X;
        for n in 1..40u32 {
            let x = if n >= 30 { 30.0 } else { (30.0 * (f64::from(n) / 30.0).powf(1.5)).ceil() };
            assert_eq!(f64::from(accel.speed(n)), x, "step {n}");
        }
    }

    #[test]
    fn diagonals_and_keys_held_together() {
        let mut keys = on();
        keys.key(KP_9, true, 0);
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: 1, dy: -1 }]);
        keys.key(KP_9, false, 0);
        keys.key(KP_1, true, 0);
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: -1, dy: 1 }]);
        keys.key(KP_1, false, 0);
        // 8 then 6 held: up and right; the second key does not restart
        // the acceleration, nor move at once.
        keys.key(KP_8, true, 0);
        keys.key(KP_6, true, 2);
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: 0, dy: -1 }]);
        keys.due(16);
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: 1, dy: -1 }]);
        // 8 let go: right only, still moving.
        keys.key(KP_8, false, 17);
        keys.due(20);
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: 1, dy: 0 }]);
        // 4 and 6 together cancel out: no move, no event.
        keys.key(KP_4, true, 21);
        keys.due(24);
        assert!(keys.take().as_slice().is_empty());
    }

    #[test]
    fn a_late_wake_gets_the_moves_it_missed() {
        let mut keys = on();
        keys.key(KP_6, true, 0);
        keys.take();
        // Woken at 28 instead of 16, 20, 24, 28: four steps, 1 + 1 + 1 + 2
        // (the fourth: 30 * (4 / 30) ^ 1.5 = 1.46, rounded up).
        keys.due(28);
        assert_eq!(keys.take().as_slice(), [Event::Move { dx: 5, dy: 0 }]);
        assert_eq!(keys.next(), Some(32));
        // Asleep ten seconds: at most a second's moves, then from now.
        keys.due(1028);
        assert_eq!(keys.next(), Some(1032));
    }

    #[test]
    fn five_clicks_plus_double_clicks_and_the_keys_choose_the_button() {
        let mut keys = on();
        assert_eq!(tap(&mut keys, KP_5, 0), [Event::Buttons(LEFT), Event::Buttons(0)]);
        assert_eq!(tap(&mut keys, KP_PLUS, 0), [Event::Buttons(LEFT), Event::Buttons(0), Event::Buttons(LEFT), Event::Buttons(0)]);
        assert!(tap(&mut keys, KP_MINUS, 0).is_empty());
        assert_eq!(tap(&mut keys, KP_5, 0), [Event::Buttons(RIGHT), Event::Buttons(0)]);
        assert!(tap(&mut keys, KP_ASTERISK, 0).is_empty());
        assert_eq!(tap(&mut keys, KP_5, 0), [Event::Buttons(MIDDLE), Event::Buttons(0)]);
        assert!(tap(&mut keys, KP_SLASH, 0).is_empty());
        assert_eq!(tap(&mut keys, KP_5, 0), [Event::Buttons(LEFT), Event::Buttons(0)]);
    }

    #[test]
    fn zero_holds_a_button_for_a_drag_and_dot_lets_every_one_go() {
        let mut keys = on();
        assert_eq!(tap(&mut keys, KP_0, 0), [Event::Buttons(LEFT)]);
        // A drag: moves with the button held (the display's Mouse keeps
        // the buttons; a Move does not change them).
        assert_eq!(tap(&mut keys, KP_6, 0), [Event::Move { dx: 1, dy: 0 }]);
        // The right one held too, then a click of it keeps the left held.
        tap(&mut keys, KP_MINUS, 0);
        assert_eq!(tap(&mut keys, KP_0, 0), [Event::Buttons(LEFT | RIGHT)]);
        tap(&mut keys, KP_SLASH, 0);
        assert!(tap(&mut keys, KP_5, 0).is_empty(), "the left is held already: no change");
        // . lets both go, whichever is chosen.
        assert_eq!(tap(&mut keys, KP_DOT, 0), [Event::Buttons(0)]);
        assert!(tap(&mut keys, KP_DOT, 0).is_empty());
    }

    #[test]
    fn turned_off_it_stops_lets_go_and_still_takes_the_ups_it_owes() {
        let mut keys = on();
        tap(&mut keys, KP_0, 0);
        keys.key(KP_8, true, 0);
        keys.take();
        keys.set(false);
        assert_eq!(keys.take().as_slice(), [Event::Buttons(0)]);
        assert_eq!(keys.next(), None);
        // KP 8's up: its down was taken, so is its up.
        assert!(keys.key(KP_8, false, 1));
        assert!(!keys.key(KP_8, true, 2), "off: a key again");
        // And the other way: a key held when turned on goes to the
        // keyboard, its up too.
        keys.set(true);
        assert!(!keys.key(KP_8, false, 3));
        assert!(keys.take().as_slice().is_empty());
    }

    /// The events through `Buttons`, as the display takes them: the
    /// buttons windows see after each.
    fn seen(held: &mut Buttons, events: &[Event]) -> Vec<u8> {
        events
            .iter()
            .filter_map(|event| match *event {
                Event::Buttons(buttons) => {
                    held.keys(buttons);
                    Some(held.down())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_mouses_report_does_not_end_keypad_zeros_drag_nor_deaden_the_keys() {
        // The review's first case: keypad 0 starts a drag, the mouse is
        // nudged (its report: no buttons).
        let mut keys = on();
        let mut held = Buttons::new();
        assert_eq!(seen(&mut held, &tap(&mut keys, KP_0, 0)), [LEFT]);
        assert_eq!(held.device(0), 0);
        assert_eq!(held.down(), LEFT, "the drag is still held");
        // . lets it go, and 5 clicks again (it was dead until `.` before).
        assert_eq!(seen(&mut held, &tap(&mut keys, KP_DOT, 0)), [0]);
        assert_eq!(seen(&mut held, &tap(&mut keys, KP_5, 0)), [LEFT, 0]);
        assert_eq!(seen(&mut held, &tap(&mut keys, KP_0, 0)), [LEFT]);
        assert_eq!(held.keys_held(), LEFT);
    }

    #[test]
    fn keypad_fives_click_does_not_let_go_the_mouses_held_button() {
        // The review's second case: the left held on the mouse, 5 clicks
        // the left: no release (and no second press) while it is held.
        let mut keys = on();
        let mut held = Buttons::new();
        assert_eq!(held.device(LEFT), LEFT);
        assert_eq!(seen(&mut held, &tap(&mut keys, KP_5, 0)), [LEFT, LEFT]);
        // A click of the right meanwhile: it goes down and up, the left
        // stays down.
        tap(&mut keys, KP_MINUS, 0);
        assert_eq!(seen(&mut held, &tap(&mut keys, KP_5, 0)), [LEFT | RIGHT, LEFT]);
        // The mouse lets go: up now.
        assert_eq!(held.device(0), 0);
        assert_eq!(held.down(), 0);
    }

    #[test]
    fn turned_off_mouse_keys_lets_go_only_its_own_buttons() {
        let mut keys = on();
        let mut held = Buttons::new();
        tap(&mut keys, KP_MINUS, 0);
        seen(&mut held, &tap(&mut keys, KP_0, 0));
        held.device(LEFT);
        assert_eq!(held.down(), LEFT | RIGHT);
        keys.set(false);
        assert_eq!(seen(&mut held, &keys.take().collect::<Vec<_>>()), [LEFT]);
    }

    #[test]
    fn buttons_say_what_went_down_from_either_side() {
        let mut held = Buttons::new();
        assert_eq!(held.keys(LEFT), LEFT);
        assert_eq!(held.device(LEFT | MIDDLE), MIDDLE, "the left was down already");
        assert_eq!(held.keys(0), 0);
        assert_eq!(held.down(), LEFT | MIDDLE);
        assert_eq!(held.device(0), 0);
        assert_eq!(held.down(), 0);
    }

    #[test]
    fn a_held_keys_repeats_are_taken_and_move_nothing() {
        let mut keys = on();
        keys.key(KP_8, true, 0);
        keys.take();
        assert!(keys.key(KP_8, true, 3));
        assert!(keys.take().as_slice().is_empty());
        assert_eq!(keys.next(), Some(16), "the repeat does not restart the delay");
    }
}
