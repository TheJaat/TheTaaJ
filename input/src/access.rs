//! Sticky keys and slow keys (K127): keys for people who cannot hold two
//! keys at once, or whose fingers touch keys they did not mean to press.
//!
//! Both as X11's AccessX defines them (the X Keyboard Extension,
//! "AccessX": `StickyKeys` and `SlowKeys`) and as Windows has them:
//!
//!   - **Sticky keys.** A modifier - Shift, Control, Alt, AltGr (the
//!     right Alt), Super - pressed and let go alone is *latched*: it
//!     stays down for the next key that is not a modifier, and comes up
//!     when that key does. Pressed and let go twice it is *locked*: down
//!     for every key until it is pressed a third time. A modifier pressed
//!     together with another key - the ordinary chord, Ctrl+C held as
//!     two fingers do it - is not latched: it comes up when let go, as
//!     always, so a person who can chord loses nothing. A locked one
//!     used in a chord stays locked.
//!
//!     AccessX's "two keys pressed together turn sticky keys off" option
//!     (`AX_TwoKeys`) is *not* done: a person whose hand slips onto two
//!     keys would lose the feature without knowing why, and it is turned
//!     off as it was turned on (five Shift presses, or `display sticky
//!     off`). Two modifiers pressed and let go together latch both, so
//!     that Ctrl+Shift+C can be typed one key at a time.
//!
//!   - **Slow keys.** A key counts only once it has been held `delay`
//!     ticks (300 ms by default, X's `SlowKeysDelay` default): a key
//!     brushed in passing is not typed. Let go before that, it was never
//!     pressed - its release is dropped too. Accepted, it goes down at
//!     that moment, so the display's repeat (`keyboard::Keyboard`) starts
//!     its delay from the acceptance, not from the touch. A new key
//!     pressed while one waits takes its place: the one waiting was
//!     never accepted (one finger rolling onto the next key).
//!
//!   - **Bounce keys** (bounce-mouse-keys-1): a key pressed again within
//!     `delay` ticks (300 ms by default, the X server's default
//!     `debounce_delay`) of its own release is ignored - that press and
//!     its release, and its repeats. For a finger that shakes on a key
//!     and types it twice. As X, only the key let go last is watched: a
//!     key let go between (a, b, a typed quickly) is ordinary typing. The
//!     window starts again at every release of the key, so a key
//!     chattering many times types once. Bounce keys looks at the
//!     keyboard's own presses, in front of slow keys (X's order: both
//!     look at the keys as pressed, and a bounced press never reaches
//!     slow keys' wait).
//!
//! The ways to turn them on, as Windows has them, are always watched,
//! whether the two are on or off - they are how a person who needs them
//! turns them on without being able to type a command first:
//!
//!   - **Shift pressed five times** in a row (each within a second of
//!     the one before, no other key between): sticky keys on, or off.
//!   - **The right Shift held eight seconds** (no other key meanwhile):
//!     slow keys on (with the default delay), or off.
//!
//! These count the keyboard's own presses, before slow keys filters
//! them: five quick taps turn sticky keys on even while slow keys would
//! drop each tap. The 8 s hold is checked by the caller's clock
//! (`next`, `due`), which is armed only while the right Shift is held.
//!
//! Both off - the default - every key goes through unchanged, one event
//! for one event, at once: nothing changes for anyone who does not turn
//! them on (the tests' `both_off_passes_every_event_unchanged`).
//!
//! Where it sits: in front of `keyboard::Keyboard`, on Linux key codes
//! going down and up, so that everything after it - the decoder's Shift,
//! the display's modifier bits, the system's shortcuts, the windows'
//! `KeyCode` events - sees a latched Shift as a held one. Pure logic,
//! with the time passed in, so it is tested on the host.

/// Key codes kept track of, as `keyboard`'s KEYS (Linux's KEY_MAX).
const KEYS: usize = 0x300;

/// Slow keys' delay when turned on without one: 300 ms in ticks of
/// 10 ms (abi::TICKS_PER_SECOND), X's default `SlowKeysDelay`.
pub const SLOW_DEFAULT: u64 = 30;

/// Bounce keys' delay when turned on without one: 300 ms in ticks, the X
/// server's default `debounce_delay` (`AccessXInit`), as slow keys'.
pub const BOUNCE_DEFAULT: u64 = 30;

/// Shift presses that turn sticky keys on or off, as on Windows.
pub const TOGGLE_PRESSES: u8 = 5;

/// The most ticks between two of those presses: 1 s. Five Shift presses
/// spread over a minute of typing are not the shortcut.
pub const TOGGLE_GAP: u64 = 100;

/// How long the right Shift is held to turn slow keys on or off: 8 s,
/// Windows' "hold right Shift for eight seconds" (FilterKeys).
pub const SLOW_TOGGLE_HOLD: u64 = 800;

const LEFT_SHIFT: u16 = 42;
const RIGHT_SHIFT: u16 = 54;

/// The modifiers sticky keys latches: left and right Shift, Control and
/// Alt (the right Alt is AltGr where the layout has one), left and right
/// Super. Caps Lock is not one: it latches by itself already.
const MODIFIERS: [u16; 8] = [42, 54, 29, 97, 56, 100, 125, 126];

fn modifier(code: u16) -> Option<usize> {
    MODIFIERS.iter().position(|&m| m == code)
}

/// What a modifier was before its press now held: what its release
/// makes of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Before {
    Up,
    Latched,
    Locked,
}

/// One modifier, as sticky keys keeps it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sticky {
    /// Up, as far as anyone after this was told.
    Up,
    /// Held down by a finger now. `chorded`: another key went down
    /// meanwhile - an ordinary chord, so not latched when let go.
    Held { chorded: bool, before: Before },
    /// Let go alone: still down for whoever is told. `by`: the key that
    /// uses it - its release lets this go - once one has gone down.
    Latched { by: Option<u16> },
    /// Let go alone twice: down until pressed again.
    Locked,
}

/// A group of modifiers as sticky keys holds it (K127, m8-small-1):
/// let go alone once (latched: for the next key), twice (locked: until
/// pressed again), or neither. Ordered: locked wins over latched in a
/// group.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Latch {
    #[default]
    Off,
    Latched,
    Locked,
}

/// The groups `Access::latches` gives, in order: both Shifts, both
/// Controls, both Alts (AltGr is the right Alt), both Supers.
pub const LATCH_NAMES: [&str; 4] = ["Shift", "Control", "Alt", "Super"];

/// Each of MODIFIERS' group in LATCH_NAMES.
const LATCH_GROUPS: [usize; MODIFIERS.len()] = [0, 0, 1, 1, 2, 2, 3, 3];

/// What changed from `before` to `after` in words, for the screen
/// reader: "Shift latched", "Control locked, Shift off" - each group
/// that changed, in LATCH_NAMES' order; None if none did.
pub fn latches_said(before: &[Latch; LATCH_NAMES.len()], after: &[Latch; LATCH_NAMES.len()]) -> Option<alloc::string::String> {
    let mut out = alloc::string::String::new();
    for (name, (was, now)) in LATCH_NAMES.iter().zip(before.iter().zip(after)) {
        if was == now {
            continue;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(name);
        out.push_str(match now {
            Latch::Off => " off",
            Latch::Latched => " latched",
            Latch::Locked => " locked",
        });
    }
    (!out.is_empty()).then_some(out)
}

/// What comes out: keys to pass on, in order, and the shortcuts' news.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Out {
    Key { code: u16, down: bool },
    /// Sticky keys turned on or off by its shortcut (five Shift presses).
    StickyKeys(bool),
    /// Slow keys turned on or off by its shortcut (the right Shift held).
    SlowKeys(bool),
}

/// At most: a key's up, the ups of the eight modifiers it used, a
/// shortcut's news - or, turning sticky keys off, the eight ups.
const OUTS: usize = 12;

/// What one call made, in order; an iterator over it.
#[derive(Clone, Copy, Debug)]
pub struct Outs {
    items: [Out; OUTS],
    length: usize,
    at: usize,
}

impl Outs {
    const fn new() -> Outs {
        Outs { items: [Out::StickyKeys(false); OUTS], length: 0, at: 0 }
    }

    fn push(&mut self, out: Out) {
        // OUTS is the most one call can make (see above); a push past it
        // would be a mistake here, and losing an up is worse than a
        // panic in a test - so the tests check the bound, and here it is
        // kept rather than overrun.
        if self.length < OUTS {
            self.items[self.length] = out;
            self.length += 1;
        }
    }

    fn key(&mut self, code: u16, down: bool) {
        self.push(Out::Key { code, down });
    }

    pub fn as_slice(&self) -> &[Out] {
        &self.items[self.at..self.length]
    }
}

impl Iterator for Outs {
    type Item = Out;
    fn next(&mut self) -> Option<Out> {
        (self.at < self.length).then(|| {
            self.at += 1;
            self.items[self.at - 1]
        })
    }
}

pub struct Access {
    sticky: bool,
    /// Slow keys' delay in ticks, None when off.
    slow: Option<u64>,
    mods: [Sticky; MODIFIERS.len()],
    /// One bit per key code: down on the keyboard now, whatever was
    /// passed on.
    physical: [u64; KEYS / 64],
    /// Slow keys: passed on as down (accepted), not yet let go.
    accepted: [u64; KEYS / 64],
    /// Slow keys: the key waiting to be accepted, and when it will be.
    pending: Option<(u16, u64)>,
    /// Shift presses in a row for the sticky-keys shortcut, the last when.
    shift_presses: u8,
    last_shift: u64,
    /// When the right Shift went down, while held and the slow-keys
    /// shortcut has not fired for this hold.
    right_shift_since: Option<u64>,
    /// Bounce keys' delay in ticks, None when off.
    bounce: Option<u64>,
    /// Bounce keys: the key let go last, and until when a press of it
    /// again is a bounce.
    inactive: Option<(u16, u64)>,
    /// Bounce keys: keys whose down was dropped as a bounce - their
    /// repeats and their up are dropped too.
    bounced: [u64; KEYS / 64],
}

impl Default for Access {
    fn default() -> Access {
        Access::new()
    }
}

fn bit(map: &[u64; KEYS / 64], code: u16) -> bool {
    map[usize::from(code) / 64] & (1 << (code % 64)) != 0
}

fn set(map: &mut [u64; KEYS / 64], code: u16, on: bool) {
    let (word, mask) = (usize::from(code) / 64, 1u64 << (code % 64));
    if on {
        map[word] |= mask;
    } else {
        map[word] &= !mask;
    }
}

impl Access {
    /// Both off.
    pub const fn new() -> Access {
        Access {
            sticky: false,
            slow: None,
            mods: [Sticky::Up; MODIFIERS.len()],
            physical: [0; KEYS / 64],
            accepted: [0; KEYS / 64],
            pending: None,
            shift_presses: 0,
            last_shift: 0,
            right_shift_since: None,
            bounce: None,
            inactive: None,
            bounced: [0; KEYS / 64],
        }
    }

    pub fn sticky(&self) -> bool {
        self.sticky
    }

    /// Each group of modifiers (`LATCH_NAMES`) as sticky keys holds it
    /// now (K127, m8-small-1): for the panel's indicator and the screen
    /// reader. A group is locked if one of its keys is, else latched if
    /// one is; a modifier a finger holds is what it was before the press
    /// (pressed from up, it is down as any key: off). All off with
    /// sticky keys off.
    pub fn latches(&self) -> [Latch; LATCH_NAMES.len()] {
        let mut out = [Latch::Off; LATCH_NAMES.len()];
        for (at, state) in self.mods.iter().enumerate() {
            let group = LATCH_GROUPS[at];
            let latch = match state {
                Sticky::Latched { .. } | Sticky::Held { before: Before::Latched, .. } => Latch::Latched,
                Sticky::Locked | Sticky::Held { before: Before::Locked, .. } => Latch::Locked,
                Sticky::Up | Sticky::Held { before: Before::Up, .. } => Latch::Off,
            };
            out[group] = out[group].max(latch);
        }
        out
    }

    pub fn slow(&self) -> Option<u64> {
        self.slow
    }

    /// Sticky keys on or off. Off, every latched or locked modifier that
    /// no finger holds is let go - its up is in what comes back; one a
    /// finger holds comes up when it is let go, as any key.
    pub fn set_sticky(&mut self, on: bool) -> Outs {
        let mut outs = Outs::new();
        if on == self.sticky {
            return outs;
        }
        self.sticky = on;
        for (at, state) in self.mods.iter_mut().enumerate() {
            if matches!(state, Sticky::Latched { .. } | Sticky::Locked) {
                outs.key(MODIFIERS[at], false);
            }
            *state = Sticky::Up;
        }
        outs
    }

    /// Slow keys on with `delay` ticks (0 is off), or off (None). Turned
    /// on, the keys down now were passed on already: they count as
    /// accepted, and their ups go through. Turned off, a key waiting is
    /// forgotten - it was never passed on, and its up, when it comes, is
    /// one `keyboard` takes for a key it never saw (harmless: ignored).
    pub fn set_slow(&mut self, delay: Option<u64>) {
        let delay = delay.filter(|&d| d > 0);
        match (self.slow, delay) {
            (None, Some(_)) => self.accepted = self.physical,
            (Some(_), None) => {
                self.pending = None;
                self.accepted = [0; KEYS / 64];
            }
            _ => {}
        }
        self.slow = delay;
    }

    pub fn bounce(&self) -> Option<u64> {
        self.bounce
    }

    /// Bounce keys on with `delay` ticks (0 is off), or off (None). Either
    /// way the key watched is forgotten: a release before bounce keys was
    /// on does not make the next press a bounce. Turned off, a key down
    /// whose press was dropped is forgotten too - its up goes through, an
    /// up `keyboard` never saw the down of (harmless: ignored).
    pub fn set_bounce(&mut self, delay: Option<u64>) {
        self.bounce = delay.filter(|&d| d > 0);
        self.inactive = None;
        if self.bounce.is_none() {
            self.bounced = [0; KEYS / 64];
        }
    }

    /// Bounce keys: whether this event of the keyboard's is dropped.
    fn bounces(&mut self, code: u16, down: bool, again: bool, now: u64) -> bool {
        let Some(delay) = self.bounce else { return false };
        if bit(&self.bounced, code) {
            if !down {
                set(&mut self.bounced, code, false);
                // Chattering: the window starts again from this release.
                self.inactive = Some((code, now + delay));
            }
            return true;
        }
        if !down {
            self.inactive = Some((code, now + delay));
            return false;
        }
        if !again && matches!(self.inactive, Some((key, until)) if key == code && now < until) {
            set(&mut self.bounced, code, true);
            return true;
        }
        false
    }

    /// Key `code` went down or up on the keyboard at tick `now`: what to
    /// pass on. Codes past KEY_MAX go through untouched (the keyboard
    /// refuses them). A keyboard's own repeat - a down for a key already
    /// down - is passed on if the key was (the keyboard drops it), kept
    /// back if slow keys has not accepted the key yet.
    pub fn key(&mut self, code: u16, down: bool, now: u64) -> Outs {
        let mut outs = Outs::new();
        if usize::from(code) >= KEYS {
            outs.key(code, down);
            return outs;
        }
        let was_down = bit(&self.physical, code);
        let again = down && was_down;
        set(&mut self.physical, code, down);
        let toggle = self.shortcuts(code, down, again, now);
        let bounced = self.bounces(code, down, again, now);
        match self.slow {
            _ if bounced => {}
            None => self.sticky_stage(code, down, again, &mut outs),
            Some(delay) => {
                if down && !again {
                    // Held from now; a key waiting before it was never
                    // accepted, and its up will be dropped.
                    self.pending = Some((code, now + delay));
                } else if bit(&self.accepted, code) {
                    if !down {
                        set(&mut self.accepted, code, false);
                    }
                    self.sticky_stage(code, down, again, &mut outs);
                } else if !down && was_down {
                    // Never accepted: its release is not a key either.
                    if matches!(self.pending, Some((waiting, _)) if waiting == code) {
                        self.pending = None;
                    }
                } else if !down {
                    // An up for a key never seen down (it went down
                    // before the display started): passed on, so that a
                    // Shift's up still ends Shift.
                    self.sticky_stage(code, down, again, &mut outs);
                }
                // (A repeat of a key not accepted yet: nothing.)
            }
        }
        if toggle {
            let on = !self.sticky;
            for out in self.set_sticky(on) {
                outs.push(out);
            }
            outs.push(Out::StickyKeys(on));
        }
        outs
    }

    /// When to call `due` next: a key slow keys is waiting to accept, or
    /// the right Shift's eight seconds.
    pub fn next(&self) -> Option<u64> {
        let pending = self.pending.map(|(_, at)| at);
        let hold = self.right_shift_since.map(|since| since + SLOW_TOGGLE_HOLD);
        match (pending, hold) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// What the time `now` makes: a waiting key accepted (its down), or
    /// slow keys turned on or off by the right Shift's hold.
    pub fn due(&mut self, now: u64) -> Outs {
        let mut outs = Outs::new();
        if let Some((code, at)) = self.pending {
            if now >= at {
                self.pending = None;
                set(&mut self.accepted, code, true);
                self.sticky_stage(code, true, false, &mut outs);
            }
        }
        if let Some(since) = self.right_shift_since {
            if now >= since + SLOW_TOGGLE_HOLD {
                // Once per hold: still holding it does not toggle back.
                self.right_shift_since = None;
                let on = self.slow.is_none();
                self.set_slow(on.then_some(SLOW_DEFAULT));
                outs.push(Out::SlowKeys(on));
            }
        }
        outs
    }

    /// The shortcuts, on the keyboard's own presses: true if this one is
    /// the fifth Shift in a row (sticky keys to be turned over). Starts
    /// and stops the right Shift's hold.
    fn shortcuts(&mut self, code: u16, down: bool, again: bool, now: u64) -> bool {
        if again {
            return false;
        }
        if !down {
            if code == RIGHT_SHIFT {
                self.right_shift_since = None;
            }
            return false;
        }
        if code == RIGHT_SHIFT {
            self.right_shift_since = Some(now);
        } else {
            // Shift held while typing is typing, not the shortcut.
            self.right_shift_since = None;
        }
        if code != LEFT_SHIFT && code != RIGHT_SHIFT {
            self.shift_presses = 0;
            return false;
        }
        if self.shift_presses > 0 && now.saturating_sub(self.last_shift) > TOGGLE_GAP {
            self.shift_presses = 0;
        }
        self.shift_presses += 1;
        self.last_shift = now;
        if self.shift_presses == TOGGLE_PRESSES {
            self.shift_presses = 0;
            return true;
        }
        false
    }

    /// A key down or up that counts (slow keys accepted it, or is off):
    /// through sticky keys into `outs`.
    fn sticky_stage(&mut self, code: u16, down: bool, again: bool, outs: &mut Outs) {
        if !self.sticky {
            outs.key(code, down);
            return;
        }
        if let Some(at) = modifier(code) {
            let state = &mut self.mods[at];
            if down {
                let before = match *state {
                    // The keyboard's own repeat of a held modifier.
                    Sticky::Held { .. } => return,
                    Sticky::Up => {
                        outs.key(code, true);
                        Before::Up
                    }
                    // Down already, for everyone after this: not again.
                    Sticky::Latched { .. } => Before::Latched,
                    Sticky::Locked => Before::Locked,
                };
                *state = Sticky::Held { chorded: false, before };
                return;
            }
            *state = match *state {
                Sticky::Held { chorded: false, before: Before::Up } => Sticky::Latched { by: None },
                Sticky::Held { chorded: false, before: Before::Latched } => Sticky::Locked,
                // Used in a chord while locked: still locked.
                Sticky::Held { chorded: true, before: Before::Locked } => Sticky::Locked,
                // Pressed a third time, or used in a chord: up.
                Sticky::Held { .. } => {
                    outs.key(code, false);
                    Sticky::Up
                }
                // An up never seen down: passed on, as `keyboard` does.
                Sticky::Up => {
                    outs.key(code, false);
                    Sticky::Up
                }
                // An up with no down between (cannot come from one
                // keyboard): the latch or lock stays.
                kept => kept,
            };
            return;
        }
        if down {
            outs.key(code, true);
            for state in self.mods.iter_mut() {
                match state {
                    Sticky::Held { chorded, .. } => *chorded = true,
                    // The latch is this key's; not a repeat's of a key
                    // that was down before the latch.
                    Sticky::Latched { by } if by.is_none() && !again => *by = Some(code),
                    _ => {}
                }
            }
        } else {
            outs.key(code, false);
            // Its latched modifiers let go after it, as AccessX does:
            // its repeats, until now, were made with them.
            for (at, state) in self.mods.iter_mut().enumerate() {
                if *state == (Sticky::Latched { by: Some(code) }) {
                    *state = Sticky::Up;
                    outs.key(MODIFIERS[at], false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    const SHIFT: u16 = 42;
    const CONTROL: u16 = 29;
    const ALT: u16 = 56;
    const SUPER: u16 = 125;
    const A: u16 = 30;
    const B: u16 = 48;

    fn keys(outs: Outs) -> Vec<(u16, bool)> {
        outs.filter_map(|out| match out {
            Out::Key { code, down } => Some((code, down)),
            _ => None,
        })
        .collect()
    }

    /// Each (code, down) at tick 0: everything passed on, in order.
    fn run(access: &mut Access, events: &[(u16, bool)]) -> Vec<(u16, bool)> {
        events.iter().flat_map(|&(code, down)| keys(access.key(code, down, 0))).collect()
    }

    fn sticky() -> Access {
        let mut access = Access::new();
        assert!(access.set_sticky(true).as_slice().is_empty());
        access
    }

    #[test]
    fn latches_are_shown_and_said_per_group() {
        // m8-small-1: Shift let go alone latched, again locked, again
        // off; a Control latched beside it; a held modifier pressed from
        // up is not a latch; the right Alt (AltGr) counts as Alt.
        use Latch::{Latched, Locked, Off};
        let mut a = sticky();
        assert_eq!(a.latches(), [Off; 4]);
        run(&mut a, &[(SHIFT, true)]);
        assert_eq!(a.latches(), [Off; 4], "held, not latched");
        run(&mut a, &[(SHIFT, false)]);
        assert_eq!(a.latches(), [Latched, Off, Off, Off]);
        run(&mut a, &[(SHIFT, true)]);
        assert_eq!(a.latches(), [Latched, Off, Off, Off], "pressed again while latched: still latched while held");
        run(&mut a, &[(SHIFT, false), (CONTROL, true), (CONTROL, false)]);
        assert_eq!(a.latches(), [Locked, Latched, Off, Off]);
        run(&mut a, &[(A, true), (A, false)]);
        assert_eq!(a.latches(), [Locked, Off, Off, Off], "the latched Control used by A, the locked Shift kept");
        run(&mut a, &[(100, true), (100, false), (SUPER, true), (SUPER, false)]);
        assert_eq!(a.latches(), [Locked, Off, Latched, Latched]);
        run(&mut a, &[(SHIFT, true), (SHIFT, false)]);
        assert_eq!(a.latches()[0], Off, "a third press lets it go");
        let _ = a.set_sticky(false);
        assert_eq!(a.latches(), [Off; 4], "sticky keys off lets every latch go");
        let _ = ALT;
    }

    #[test]
    fn latches_are_said_as_they_change() {
        use Latch::{Latched, Locked, Off};
        assert_eq!(latches_said(&[Off; 4], &[Off; 4]), None);
        assert_eq!(latches_said(&[Off; 4], &[Latched, Off, Off, Off]).as_deref(), Some("Shift latched"));
        assert_eq!(latches_said(&[Latched, Off, Off, Off], &[Locked, Off, Off, Off]).as_deref(), Some("Shift locked"));
        assert_eq!(latches_said(&[Locked, Latched, Off, Off], &[Off, Off, Off, Locked]).as_deref(), Some("Shift off, Control off, Super locked"));
        assert_eq!(latches_said(&[Off, Off, Latched, Off], &[Off, Off, Off, Off]).as_deref(), Some("Alt off"));
    }

    #[test]
    fn both_off_passes_every_event_unchanged() {
        let mut access = Access::new();
        // A typist's mix: a chord, a key's own repeats, an up never seen
        // down, a code past KEY_MAX - every one through, as it came.
        let events = [
            (SHIFT, true),
            (A, true),
            (A, true),
            (A, false),
            (SHIFT, false),
            (CONTROL, false),
            (B, true),
            (0x300, true),
            (B, false),
            (SUPER, true),
            (SUPER, false),
        ];
        for (tick, &(code, down)) in events.iter().enumerate() {
            let outs = access.key(code, down, tick as u64 * 7);
            assert_eq!(outs.as_slice(), [Out::Key { code, down }], "event {tick}");
        }
        assert_eq!(access.next(), None);
        assert!(access.due(10_000).as_slice().is_empty());
    }

    #[test]
    fn a_modifier_let_go_alone_latches_for_the_next_key() {
        let mut access = sticky();
        // Shift down goes on; its up is kept back.
        assert_eq!(run(&mut access, &[(SHIFT, true), (SHIFT, false)]), [(SHIFT, true)]);
        // A: typed with Shift; Shift up after A's up.
        assert_eq!(run(&mut access, &[(A, true), (A, false)]), [(A, true), (A, false), (SHIFT, false)]);
        // The next key is plain.
        assert_eq!(run(&mut access, &[(B, true), (B, false)]), [(B, true), (B, false)]);
    }

    #[test]
    fn every_modifier_latches_altgr_and_super_too() {
        // Shift, Control, Alt, AltGr (100), Super, left and right.
        for modifier in MODIFIERS {
            let mut access = sticky();
            assert_eq!(run(&mut access, &[(modifier, true), (modifier, false), (A, true), (A, false)]), [(modifier, true), (A, true), (A, false), (modifier, false)], "{modifier}");
        }
    }

    #[test]
    fn pressed_twice_it_locks_until_pressed_again() {
        let mut access = sticky();
        let lock = run(&mut access, &[(CONTROL, true), (CONTROL, false), (CONTROL, true), (CONTROL, false)]);
        assert_eq!(lock, [(CONTROL, true)]);
        // Two keys, Control still down for both.
        assert_eq!(run(&mut access, &[(A, true), (A, false), (B, true), (B, false)]), [(A, true), (A, false), (B, true), (B, false)]);
        // A third press: up at its release.
        assert_eq!(run(&mut access, &[(CONTROL, true), (CONTROL, false)]), [(CONTROL, false)]);
        assert_eq!(run(&mut access, &[(A, true), (A, false)]), [(A, true), (A, false)]);
    }

    #[test]
    fn a_chord_is_an_ordinary_chord_not_a_latch() {
        let mut access = sticky();
        let chord = run(&mut access, &[(CONTROL, true), (A, true), (A, false), (CONTROL, false)]);
        assert_eq!(chord, [(CONTROL, true), (A, true), (A, false), (CONTROL, false)]);
        // Nothing latched after it.
        assert_eq!(run(&mut access, &[(B, true), (B, false)]), [(B, true), (B, false)]);
        // A latched Shift used in a chord with itself held again: up
        // when let go - the latch was used.
        assert_eq!(run(&mut access, &[(SHIFT, true), (SHIFT, false), (SHIFT, true), (A, true), (A, false), (SHIFT, false)]), [(SHIFT, true), (A, true), (A, false), (SHIFT, false)]);
        assert_eq!(run(&mut access, &[(B, true), (B, false)]), [(B, true), (B, false)]);
    }

    #[test]
    fn a_locked_modifier_stays_locked_through_a_chord() {
        let mut access = sticky();
        run(&mut access, &[(ALT, true), (ALT, false), (ALT, true), (ALT, false)]);
        assert_eq!(run(&mut access, &[(ALT, true), (A, true), (A, false), (ALT, false)]), [(A, true), (A, false)]);
        assert_eq!(run(&mut access, &[(B, true), (B, false)]), [(B, true), (B, false)]);
        assert_eq!(run(&mut access, &[(ALT, true), (ALT, false)]), [(ALT, false)]);
    }

    #[test]
    fn two_modifiers_latch_together_for_ctrl_shift_c() {
        let mut access = sticky();
        const C: u16 = 46;
        let typed = run(&mut access, &[(CONTROL, true), (CONTROL, false), (SHIFT, true), (SHIFT, false), (C, true), (C, false)]);
        assert_eq!(typed, [(CONTROL, true), (SHIFT, true), (C, true), (C, false), (SHIFT, false), (CONTROL, false)]);
    }

    #[test]
    fn a_latch_is_the_next_keys_not_a_key_already_held() {
        let mut access = sticky();
        // A held, Shift tapped, A's own repeat, A let go: the latch is
        // still there for B.
        let out = run(&mut access, &[(A, true), (SHIFT, true), (SHIFT, false), (A, true), (A, false)]);
        assert_eq!(out, [(A, true), (SHIFT, true), (A, true), (A, false)]);
        assert_eq!(run(&mut access, &[(B, true), (B, false)]), [(B, true), (B, false), (SHIFT, false)]);
    }

    #[test]
    fn turning_sticky_keys_off_lets_go_what_is_latched_or_locked() {
        let mut access = sticky();
        run(&mut access, &[(SHIFT, true), (SHIFT, false), (CONTROL, true), (CONTROL, false), (CONTROL, true), (CONTROL, false), (ALT, true)]);
        // Shift latched, Control locked, Alt held by a finger.
        let mut ups = keys(access.set_sticky(false));
        ups.sort();
        assert_eq!(ups, [(CONTROL, false), (SHIFT, false)]);
        // Alt's up comes when the finger lets go.
        assert_eq!(run(&mut access, &[(ALT, false), (A, true), (A, false)]), [(ALT, false), (A, true), (A, false)]);
    }

    #[test]
    fn slow_keys_accept_a_held_key_and_drop_a_brushed_one() {
        let mut access = Access::new();
        access.set_slow(Some(SLOW_DEFAULT));
        // Brushed: down and up within the delay - nothing at all.
        assert!(keys(access.key(A, true, 100)).is_empty());
        assert_eq!(access.next(), Some(100 + SLOW_DEFAULT));
        assert!(keys(access.key(A, false, 100 + SLOW_DEFAULT - 1)).is_empty());
        assert_eq!(access.next(), None);
        assert!(keys(access.due(1000)).is_empty());
        // Held: down when the delay is up, not before; its up after.
        assert!(keys(access.key(B, true, 200)).is_empty());
        assert!(keys(access.due(200 + SLOW_DEFAULT - 1)).is_empty());
        assert_eq!(keys(access.due(200 + SLOW_DEFAULT)), [(B, true)]);
        assert_eq!(access.next(), None);
        assert_eq!(keys(access.key(B, false, 300)), [(B, false)]);
    }

    #[test]
    fn slow_keys_a_new_key_replaces_the_one_waiting() {
        let mut access = Access::new();
        access.set_slow(Some(SLOW_DEFAULT));
        access.key(A, true, 0);
        access.key(B, true, 10);
        assert_eq!(access.next(), Some(10 + SLOW_DEFAULT));
        assert_eq!(keys(access.due(10 + SLOW_DEFAULT)), [(B, true)]);
        // A was never accepted: its up is dropped.
        assert!(keys(access.key(A, false, 50)).is_empty());
        assert_eq!(keys(access.key(B, false, 60)), [(B, false)]);
    }

    #[test]
    fn slow_keys_repeat_starts_after_acceptance() {
        use crate::keyboard::Keyboard;
        use crate::usb::REPEAT_DELAY;
        let mut access = Access::new();
        let mut keyboard = Keyboard::new();
        access.set_slow(Some(SLOW_DEFAULT));
        // The keyboard's own repeats while waiting are kept back.
        assert!(keys(access.key(A, true, 0)).is_empty());
        assert!(keys(access.key(A, true, 10)).is_empty());
        for (code, down) in keys(access.due(SLOW_DEFAULT)) {
            keyboard.key(code, down, SLOW_DEFAULT);
        }
        assert!(keyboard.is_down(A));
        // The display's repeat counts from the acceptance.
        assert_eq!(keyboard.next(), Some(SLOW_DEFAULT + REPEAT_DELAY));
        // An accepted key's own repeats go on (the keyboard drops them).
        assert_eq!(keys(access.key(A, true, 40)), [(A, true)]);
    }

    #[test]
    fn slow_keys_pass_an_up_never_seen_down_and_keys_down_when_turned_on() {
        let mut access = Access::new();
        access.key(SHIFT, true, 0); // down before slow keys was on
        access.set_slow(Some(5));
        assert_eq!(keys(access.key(SHIFT, false, 1)), [(SHIFT, false)]);
        // Never seen down at all: passed on.
        assert_eq!(keys(access.key(CONTROL, false, 2)), [(CONTROL, false)]);
        // Off again: a key waiting is forgotten, every event goes on.
        access.key(A, true, 3);
        access.set_slow(None);
        assert_eq!(access.next(), None);
        assert_eq!(keys(access.key(B, true, 4)), [(B, true)]);
        // A delay of 0 is off.
        access.set_slow(Some(0));
        assert_eq!(access.slow(), None);
    }

    #[test]
    fn slow_and_sticky_together() {
        let mut access = sticky();
        access.set_slow(Some(SLOW_DEFAULT));
        // A brushed Shift does not latch; a held one does.
        access.key(SHIFT, true, 0);
        assert!(keys(access.key(SHIFT, false, 5)).is_empty());
        access.key(SHIFT, true, 100);
        assert_eq!(keys(access.due(100 + SLOW_DEFAULT)), [(SHIFT, true)]);
        assert!(keys(access.key(SHIFT, false, 200)).is_empty());
        access.key(A, true, 300);
        assert_eq!(keys(access.due(300 + SLOW_DEFAULT)), [(A, true)]);
        assert_eq!(keys(access.key(A, false, 400)), [(A, false), (SHIFT, false)]);
    }

    #[test]
    fn five_shift_presses_turn_sticky_keys_on_and_off() {
        let mut access = Access::new();
        let mut news = Vec::new();
        for i in 0..5u64 {
            for down in [true, false] {
                for out in access.key(SHIFT, down, i * 20) {
                    if let Out::StickyKeys(on) = out {
                        news.push(on);
                    }
                }
            }
        }
        assert_eq!(news, [true]);
        assert!(access.sticky());
        // The fifth press's up went through: nothing is left latched.
        assert_eq!(run(&mut access, &[(A, true), (A, false)]), [(A, true), (A, false)]);
        // Five again, the right Shift this time: off, and the Shift the
        // presses latched or locked on the way is let go.
        let mut out = Vec::new();
        for i in 0..5u64 {
            out.extend(access.key(RIGHT_SHIFT, true, 1000 + i * 20));
            out.extend(access.key(RIGHT_SHIFT, false, 1000 + i * 20 + 5));
        }
        assert!(out.contains(&Out::StickyKeys(false)));
        assert!(!access.sticky());
        let downs = out.iter().filter(|o| **o == Out::Key { code: RIGHT_SHIFT, down: true }).count();
        let ups = out.iter().filter(|o| **o == Out::Key { code: RIGHT_SHIFT, down: false }).count();
        assert_eq!(downs, ups, "every Shift down passed on has its up: {out:?}");
    }

    #[test]
    fn shift_presses_with_a_key_between_or_slow_are_not_the_shortcut() {
        let mut access = Access::new();
        for i in 0..4u64 {
            access.key(SHIFT, true, i * 10);
            access.key(SHIFT, false, i * 10 + 1);
        }
        access.key(A, true, 50);
        access.key(A, false, 51);
        access.key(SHIFT, true, 60);
        access.key(SHIFT, false, 61);
        assert!(!access.sticky());
        // Five presses, but two seconds between the fourth and fifth.
        let mut access = Access::new();
        for i in 0..4u64 {
            access.key(SHIFT, true, i * 10);
            access.key(SHIFT, false, i * 10 + 1);
        }
        access.key(SHIFT, true, 30 + 200);
        assert!(!access.sticky());
        // Shift held while typing capitals: never the shortcut.
        let mut access = Access::new();
        for _ in 0..10 {
            run(&mut access, &[(SHIFT, true), (A, true), (A, false), (SHIFT, false)]);
        }
        assert!(!access.sticky());
    }

    #[test]
    fn the_right_shift_held_eight_seconds_turns_slow_keys_on_and_off() {
        let mut access = Access::new();
        assert_eq!(keys(access.key(RIGHT_SHIFT, true, 100)), [(RIGHT_SHIFT, true)]);
        assert_eq!(access.next(), Some(100 + SLOW_TOGGLE_HOLD));
        assert!(access.due(100 + SLOW_TOGGLE_HOLD - 1).as_slice().is_empty());
        assert_eq!(access.due(100 + SLOW_TOGGLE_HOLD).as_slice(), [Out::SlowKeys(true)]);
        assert_eq!(access.slow(), Some(SLOW_DEFAULT));
        // Once per hold.
        assert_eq!(access.next(), None);
        // Its up goes through: it was down before slow keys was on.
        assert_eq!(keys(access.key(RIGHT_SHIFT, false, 1000)), [(RIGHT_SHIFT, false)]);
        // Held again (slow keys on: accepted after the delay): off.
        assert!(keys(access.key(RIGHT_SHIFT, true, 2000)).is_empty());
        assert_eq!(keys(access.due(2000 + SLOW_DEFAULT)), [(RIGHT_SHIFT, true)]);
        assert_eq!(access.due(2000 + SLOW_TOGGLE_HOLD).as_slice(), [Out::SlowKeys(false)]);
        assert_eq!(access.slow(), None);
        assert_eq!(keys(access.key(RIGHT_SHIFT, false, 3000)), [(RIGHT_SHIFT, false)]);
        // A key pressed while it is held: not the shortcut.
        let mut access = Access::new();
        access.key(RIGHT_SHIFT, true, 0);
        access.key(A, true, 10);
        assert_eq!(access.next(), None);
        // The left Shift held is not it either.
        let mut access = Access::new();
        access.key(SHIFT, true, 0);
        assert_eq!(access.next(), None);
    }

    #[test]
    fn the_most_one_call_makes_fits() {
        // Every modifier latched, then one key's up: its up and eight.
        let mut access = sticky();
        for m in MODIFIERS {
            run(&mut access, &[(m, true), (m, false)]);
        }
        access.key(A, true, 0);
        let outs = access.key(A, false, 0);
        assert_eq!(outs.as_slice().len(), 1 + MODIFIERS.len());
        assert!(OUTS >= 1 + MODIFIERS.len() + 1);
    }

    fn at(access: &mut Access, events: &[(u16, bool, u64)]) -> Vec<(u16, bool)> {
        events.iter().flat_map(|&(code, down, now)| keys(access.key(code, down, now))).collect()
    }

    #[test]
    fn bounce_keys_drop_a_press_soon_after_the_release() {
        let mut access = Access::new();
        access.set_bounce(Some(BOUNCE_DEFAULT));
        // A, let go at 10, pressed again at 20 (100 ms later): a bounce -
        // the press, its repeats and its release dropped.
        assert_eq!(at(&mut access, &[(A, true, 0), (A, false, 10)]), [(A, true), (A, false)]);
        assert!(at(&mut access, &[(A, true, 20), (A, true, 25), (A, false, 30)]).is_empty());
        // The window starts again at that release: 30 + 30 = 60.
        assert!(at(&mut access, &[(A, true, 59), (A, false, 61)]).is_empty());
        // 300 ms after the last release: a key again.
        assert_eq!(at(&mut access, &[(A, true, 91), (A, false, 95)]), [(A, true), (A, false)]);
        // Another key let go between: ordinary typing (only the key let
        // go last is watched, as X).
        assert_eq!(at(&mut access, &[(B, true, 96), (B, false, 97), (A, true, 98), (A, false, 99)]), [(B, true), (B, false), (A, true), (A, false)]);
        // A different key soon after: never a bounce.
        assert_eq!(at(&mut access, &[(B, true, 100), (B, false, 101)]), [(B, true), (B, false)]);
        // No timer: the comparison is made at the next press.
        assert_eq!(access.next(), None);
    }

    #[test]
    fn bounce_keys_off_and_turned_off() {
        // Off (the default): a key typed twice quickly is typed twice.
        let mut access = Access::new();
        assert_eq!(at(&mut access, &[(A, true, 0), (A, false, 1), (A, true, 2), (A, false, 3)]), [(A, true), (A, false), (A, true), (A, false)]);
        // Turned on after a release: that release does not count.
        access.set_bounce(Some(BOUNCE_DEFAULT));
        assert_eq!(at(&mut access, &[(A, true, 4)]), [(A, true)]);
        assert_eq!(at(&mut access, &[(A, false, 5), (A, true, 6)]), [(A, false)]);
        // Turned off while a bounced key is down: its up goes through,
        // and the next quick press is a key.
        access.set_bounce(None);
        assert_eq!(access.bounce(), None);
        assert_eq!(at(&mut access, &[(A, false, 7), (A, true, 8), (A, false, 9)]), [(A, false), (A, true), (A, false)]);
        // 0 is off.
        access.set_bounce(Some(0));
        assert_eq!(access.bounce(), None);
    }

    #[test]
    fn bounce_keys_with_slow_and_sticky_keys() {
        // With slow keys: a bounced press never waits to be accepted.
        let mut access = Access::new();
        access.set_bounce(Some(BOUNCE_DEFAULT));
        access.set_slow(Some(SLOW_DEFAULT));
        assert!(at(&mut access, &[(A, true, 0)]).is_empty());
        assert_eq!(keys(access.due(30)), [(A, true)]);
        assert_eq!(at(&mut access, &[(A, false, 40)]), [(A, false)]);
        assert!(at(&mut access, &[(A, true, 50)]).is_empty());
        assert_eq!(access.next(), None, "not waiting: it bounced");
        assert!(keys(access.due(200)).is_empty());
        assert!(at(&mut access, &[(A, false, 200)]).is_empty());
        // With sticky keys: a Shift bouncing does not lock (two presses).
        let mut access = Access::new();
        access.set_bounce(Some(BOUNCE_DEFAULT));
        assert!(access.set_sticky(true).as_slice().is_empty());
        assert_eq!(at(&mut access, &[(SHIFT, true, 0), (SHIFT, false, 5), (SHIFT, true, 8), (SHIFT, false, 9)]), [(SHIFT, true)]);
        // Latched, not locked: A uses it, B is plain.
        assert_eq!(at(&mut access, &[(A, true, 50), (A, false, 51), (B, true, 52), (B, false, 53)]), [(A, true), (A, false), (SHIFT, false), (B, true), (B, false)]);
    }
}
