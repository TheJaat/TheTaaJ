//! One keyboard, as the display sees it (K116): key codes going down and
//! up, from whichever driver - kbd (PS/2), hid (virtio), usb - turned
//! into what a window or the terminal is told.
//!
//! The drivers used to make the terminal's bytes themselves, each with
//! the US layout built in, and each repeated a held key its own way: a
//! PS/2 keyboard repeats by itself, usb had a timer, hid dropped
//! repeats. Here, in the display, once for all of them:
//!
//!   - **the layout**, chosen while running (`display layout dvorak`);
//!   - **repeat**: a held key repeats after half a second, then 25 times
//!     a second (`usb::REPEAT_DELAY`, `REPEAT_INTERVAL`), whatever the
//!     keyboard. A keyboard's own repeats - a key going down that is
//!     already down - are dropped, so a PS/2 key does not repeat twice
//!     as fast as a virtio one;
//!   - **the bytes** a terminal sends for each press (`terminal_bytes`).
//!
//! The drivers still make bytes too: for the serial terminal, where
//! there is no display (init.rs), and that path is unchanged.
//!
//! Pure logic, with the time passed in, so it is tested on the host.

use crate::usb::Repeat;
use crate::{evdev, terminal_bytes, Decoder, Layout, TerminalBytes};

/// Key codes kept track of: Linux's go up to 0x2FF (KEY_MAX); the
/// keyboards here send codes below 112.
const KEYS: usize = 0x300;

/// What a key going down or up, or repeating, comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press {
    /// Linux's key code: 30 is the A key, whatever the layout makes of it.
    pub code: u16,
    pub down: bool,
    /// Made here because the key is held, not by the keyboard.
    pub repeat: bool,
    /// What a terminal sends for it - none for an up, or a modifier.
    pub bytes: Option<TerminalBytes>,
}

pub struct Keyboard {
    decoder: Decoder,
    /// One bit per key code: down now.
    down: [u64; KEYS / 64],
    repeat: Repeat,
    /// The key `repeat` is repeating, if any.
    repeating: Option<u16>,
}

impl Default for Keyboard {
    fn default() -> Keyboard {
        Keyboard::new()
    }
}

/// Modifiers and Caps Lock do not repeat: holding Shift is not pressing
/// it again and again. Left and right Shift, Control, Alt; Caps Lock.
fn repeats(code: u16) -> bool {
    !matches!(code, 29 | 42 | 54 | 56 | 58 | 97 | 100)
}

impl Keyboard {
    pub const fn new() -> Keyboard {
        Keyboard { decoder: Decoder::new(), down: [0; KEYS / 64], repeat: Repeat::new(), repeating: None }
    }

    pub fn set_layout(&mut self, layout: Layout) {
        self.decoder.set_layout(layout);
    }

    pub fn layout(&self) -> Layout {
        self.decoder.layout()
    }

    /// The layout in use: the chosen one, or US after Alt+Shift
    /// (layouts-2, `Decoder::active`).
    pub fn active_layout(&self) -> Layout {
        self.decoder.active()
    }

    /// The layout the panel shows (layout-shown-1): the one in use,
    /// whenever the chosen one is not US - so Russian shows `ru`, and `us`
    /// after Alt+Shift, telling which of the two the keys make now. With
    /// US chosen, nothing: Alt+Shift has nothing to switch to there, and a
    /// panel that shows nothing for US is the panel every boot test has
    /// always seen.
    pub fn shown_layout(&self) -> Option<Layout> {
        (self.layout() != Layout::Us).then(|| self.active_layout())
    }

    /// The last Alt+Shift switch, once: from, to (`Decoder::take_switch`).
    pub fn take_switch(&mut self) -> Option<(Layout, Layout)> {
        self.decoder.take_switch()
    }

    /// Whether a held key repeats: `repeats`, and Caps Lock where the
    /// layout in use makes it a Backspace (layouts-2: Colemak), which
    /// repeats as Backspace does.
    fn repeats(&self, code: u16) -> bool {
        repeats(code) || (code == 58 && self.decoder.active().caps_is_backspace())
    }

    pub fn is_down(&self, code: u16) -> bool {
        let code = usize::from(code);
        code < KEYS && self.down[code / 64] & (1 << (code % 64)) != 0
    }

    /// Key `code` went down or up, at tick `now`. None for a key that
    /// went down while it was down - the keyboard's own repeat, dropped
    /// (repeat is made here) - and for codes past KEY_MAX.
    ///
    /// An up for a key not down is passed on: it may have gone down
    /// before the display started, and Shift's up must still end Shift.
    pub fn key(&mut self, code: u16, down: bool, now: u64) -> Option<Press> {
        let index = usize::from(code);
        if index >= KEYS || (down && self.is_down(code)) {
            return None;
        }
        if down {
            self.down[index / 64] |= 1 << (index % 64);
        } else {
            self.down[index / 64] &= !(1 << (index % 64));
        }
        let bytes = self.decode(code, down);
        // The newest key down repeats, as on every desktop; its up ends
        // that - an older key still held does not start again.
        if down && self.repeats(code) {
            self.repeating = Some(code);
            self.repeat.held(None, now); // a new key: its delay from now
            self.repeat.held(Some(code), now);
        } else if !down && self.repeating == Some(code) {
            self.repeating = None;
            self.repeat.held(None, now);
        }
        Some(Press { code, down, repeat: false, bytes })
    }

    /// When the held key next repeats, if one is held.
    pub fn next(&self) -> Option<u64> {
        self.repeat.next()
    }

    /// The held key pressed again, if its time has come at `now`.
    pub fn due(&mut self, now: u64) -> Option<Press> {
        let code = self.repeat.due(now)?;
        let bytes = self.decode(code, true);
        Some(Press { code, down: true, repeat: true, bytes })
    }

    /// Through the decoder, as set-1 bytes (`evdev`): the one place
    /// that knows Shift, Caps Lock, Control and the layout.
    fn decode(&mut self, code: u16, down: bool) -> Option<TerminalBytes> {
        let (bytes, length) = evdev::scancode(code, down)?;
        let mut event = None;
        for &byte in &bytes[..length] {
            event = self.decoder.feed(byte);
        }
        terminal_bytes(event?, self.decoder.control_held(), self.decoder.alt_held())
    }
}

/// The keys the drivers said are down, as they said them (K285): before
/// sticky, slow and mouse keys, which may hold a key back or take it, so
/// that `Keyboard`'s own set would miss some. When a driver starts again
/// (`abi::display::KEYS_UP`) the display lets go of each one here, as if
/// its up had come - through every layer, as a real up goes.
pub struct KeysDown {
    down: [u64; KEYS / 64],
}

impl Default for KeysDown {
    fn default() -> KeysDown {
        KeysDown::new()
    }
}

impl KeysDown {
    pub const fn new() -> KeysDown {
        KeysDown { down: [0; KEYS / 64] }
    }

    /// A driver's KEY: `code` went down or up. Codes past KEY_MAX are
    /// not kept (`Keyboard::key` drops them too).
    pub fn key(&mut self, code: u16, down: bool) {
        let index = usize::from(code);
        if index >= KEYS {
            return;
        }
        if down {
            self.down[index / 64] |= 1 << (index % 64);
        } else {
            self.down[index / 64] &= !(1 << (index % 64));
        }
    }

    pub fn is_down(&self, code: u16) -> bool {
        let code = usize::from(code);
        code < KEYS && self.down[code / 64] & (1 << (code % 64)) != 0
    }

    /// Every key down, lowest code first, given to `up` - and none down
    /// any more.
    pub fn take_all(&mut self, mut up: impl FnMut(u16)) {
        let down = core::mem::replace(&mut self.down, [0; KEYS / 64]);
        for (word, bits) in down.iter().enumerate() {
            let mut bits = *bits;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                up((word * 64 + bit) as u16);
            }
        }
    }
}

/// Each keyboard driver's keys apart (K285, small-display-1): a
/// `KeysDown` per driver number (`abi::display::KEY_FROM_*`; 0 for a
/// KEY that named none). When one driver starts again, only the keys it
/// said are down are let go - and of those, only the ones no other
/// driver also holds: the display has one state per code, so a key held
/// on two keyboards stays down while the other still holds it.
pub struct DriverKeys {
    sources: [KeysDown; abi::display::KEY_SOURCES],
}

impl Default for DriverKeys {
    fn default() -> DriverKeys {
        DriverKeys::new()
    }
}

impl DriverKeys {
    pub const fn new() -> DriverKeys {
        DriverKeys { sources: [const { KeysDown::new() }; abi::display::KEY_SOURCES] }
    }

    /// Driver `source`'s KEY. A number past the last is not kept (the
    /// display refuses such a message before this).
    pub fn key(&mut self, source: u8, code: u16, down: bool) {
        if let Some(keys) = self.sources.get_mut(usize::from(source)) {
            keys.key(code, down);
        }
    }

    /// Whether any driver holds `code` down.
    pub fn is_down(&self, code: u16) -> bool {
        self.sources.iter().any(|keys| keys.is_down(code))
    }

    /// Driver `source` started again: its keys forgotten, and each that
    /// no other driver holds given to `up`, lowest code first. Source 0
    /// (a KEYS_UP that named no driver) is every driver's: all let go.
    pub fn let_go(&mut self, source: u8, mut up: impl FnMut(u16)) {
        if source == 0 {
            let mut all = KeysDown::new();
            for keys in self.sources.iter_mut() {
                keys.take_all(|code| all.key(code, true));
            }
            all.take_all(up);
            return;
        }
        let Some(keys) = self.sources.get_mut(usize::from(source)) else { return };
        let mut held = core::mem::take(keys);
        held.take_all(|code| {
            if !self.is_down(code) {
                up(code);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::{REPEAT_DELAY, REPEAT_INTERVAL};

    /// Every code `take_all` gives, in order.
    fn all_up(keys: &mut KeysDown) -> Vec<u16> {
        let mut out = Vec::new();
        keys.take_all(|code| out.push(code));
        out
    }

    #[test]
    fn keys_down_gives_every_held_key_up_once() {
        let mut keys = KeysDown::new();
        assert!(all_up(&mut keys).is_empty());
        // Codes at each word's edges, and the last kept one.
        for code in [0, 63, 64, 127, 128, 0x2FF, 30] {
            keys.key(code, true);
        }
        keys.key(127, false);
        // A second down changes nothing; past KEY_MAX is not kept.
        keys.key(30, true);
        keys.key(0x300, true);
        keys.key(u16::MAX, true);
        assert!(keys.is_down(30) && !keys.is_down(127) && !keys.is_down(0x300));
        assert_eq!(all_up(&mut keys), [0, 30, 63, 64, 128, 0x2FF]);
        // Taken: nothing down now, and nothing given a second time.
        assert!(!keys.is_down(30));
        assert!(all_up(&mut keys).is_empty());
    }

    fn let_go(keys: &mut DriverKeys, source: u8) -> Vec<u16> {
        let mut out = Vec::new();
        keys.let_go(source, |code| out.push(code));
        out
    }

    /// K285's second half: one driver's restart lets go of its own keys,
    /// not another's - and not a key another driver holds too.
    #[test]
    fn a_drivers_restart_lets_go_of_its_own_keys_only() {
        use abi::display::{KEY_FROM_PS2 as PS2, KEY_FROM_USB as USB, KEY_SOURCES};
        let mut keys = DriverKeys::new();
        keys.key(PS2, 30, true);
        keys.key(PS2, 42, true);
        keys.key(USB, 36, true);
        keys.key(USB, 42, true);
        // A number past the last is not kept.
        keys.key(KEY_SOURCES as u8, 50, true);
        assert!(!keys.is_down(50));
        // USB starts again: J let go; Shift stays down, PS/2 holds it.
        assert_eq!(let_go(&mut keys, USB), [36]);
        assert!(keys.is_down(30) && keys.is_down(42) && !keys.is_down(36));
        assert!(let_go(&mut keys, USB).is_empty());
        // PS/2's Shift up, then PS/2 starts again: only A is left.
        keys.key(PS2, 42, false);
        assert_eq!(let_go(&mut keys, PS2), [30]);
        assert!(!keys.is_down(30));
        // A number past the last lets go of nothing.
        keys.key(PS2, 1, true);
        assert!(let_go(&mut keys, KEY_SOURCES as u8).is_empty());
        assert!(keys.is_down(1));
    }

    /// A KEYS_UP that names no driver (the four-byte form) lets go of
    /// every driver's keys, each once, as before K285's second half.
    #[test]
    fn a_restart_naming_no_driver_lets_go_of_every_drivers_keys() {
        use abi::display::{KEY_FROM_BLUETOOTH as BT, KEY_FROM_PS2 as PS2, KEY_FROM_VIRTIO as VIRTIO};
        let mut keys = DriverKeys::new();
        keys.key(0, 2, true);
        keys.key(PS2, 30, true);
        keys.key(VIRTIO, 30, true);
        keys.key(BT, 0x2FF, true);
        assert_eq!(let_go(&mut keys, 0), [2, 30, 0x2FF]);
        for code in [2, 30, 0x2FF] {
            assert!(!keys.is_down(code));
        }
        assert!(let_go(&mut keys, 0).is_empty());
    }

    /// The display's path for a driver restarted with a key held: the
    /// key's repeat stops, and its next press is a press, not dropped as
    /// the keyboard's own repeat (usbtwo64-test's lost Enter, K285).
    #[test]
    fn a_held_key_let_go_stops_repeating_and_presses_again() {
        let mut keyboard = Keyboard::new();
        let mut keys = KeysDown::new();
        const J: u16 = 36;
        keys.key(J, true);
        assert!(keyboard.key(J, true, 0).is_some());
        assert!(keyboard.due(REPEAT_DELAY).is_some_and(|press| press.repeat));
        // The driver restarts: its up never came.
        let mut ups = Vec::new();
        keys.take_all(|code| ups.push(keyboard.key(code, false, REPEAT_DELAY + 1)));
        assert_eq!(ups.len(), 1);
        assert!(ups[0].is_some_and(|press| !press.down && press.code == J));
        assert_eq!(keyboard.next(), None);
        assert_eq!(keyboard.due(REPEAT_DELAY + 10 * REPEAT_INTERVAL), None);
        // Pressed again: a press.
        assert!(keyboard.key(J, true, REPEAT_DELAY + 20 * REPEAT_INTERVAL).is_some_and(|press| press.down && !press.repeat));
    }

    const SHIFT: u16 = 42;
    const CONTROL: u16 = 29;

    /// Each key down and up at once; the bytes made.
    fn typed(keyboard: &mut Keyboard, codes: &[u16]) -> Vec<u8> {
        let mut out = Vec::new();
        for &code in codes {
            for down in [true, false] {
                if let Some(bytes) = keyboard.key(code, down, 0).and_then(|press| press.bytes) {
                    out.extend_from_slice(bytes.as_bytes());
                }
            }
        }
        out
    }

    // The keys of "hello" on the keyboard: h e l l o.
    const HELLO: [u16; 5] = [35, 18, 38, 38, 24];

    #[test]
    fn the_layout_decides_the_characters() {
        let mut keyboard = Keyboard::new();
        assert_eq!(keyboard.layout(), Layout::Us);
        assert_eq!(typed(&mut keyboard, &HELLO), b"hello");
        keyboard.set_layout(Layout::Dvorak);
        // On Dvorak those keys are d . n n r.
        assert_eq!(typed(&mut keyboard, &HELLO), b"d.nnr");
        // And "hello" is typed on the keys j d p p s.
        assert_eq!(typed(&mut keyboard, &[36, 32, 25, 25, 31]), b"hello");
        // Digits, Enter and the space stay where they were.
        assert_eq!(typed(&mut keyboard, &[2, 57, 28]), b"1 \n");
        keyboard.set_layout(Layout::Us);
        assert_eq!(typed(&mut keyboard, &HELLO), b"hello");
    }

    #[test]
    fn shift_and_control_follow_the_layout() {
        let mut keyboard = Keyboard::new();
        keyboard.set_layout(Layout::Dvorak);
        // Shift and the Q key: Dvorak's '"' there.
        keyboard.key(SHIFT, true, 0);
        assert_eq!(typed(&mut keyboard, &[16, 35]), b"\"D");
        keyboard.key(SHIFT, false, 0);
        // Control and the key Dvorak puts C on (US I): Ctrl-C, 0x03 - the
        // character, not the key, as terminals do.
        keyboard.key(CONTROL, true, 0);
        assert_eq!(typed(&mut keyboard, &[23]), [3]);
        keyboard.key(CONTROL, false, 0);
        assert_eq!(typed(&mut keyboard, &[23]), b"c");
    }

    #[test]
    fn colemaks_caps_lock_repeats_as_backspace() {
        // layouts-2: Colemak's Caps Lock is a Backspace, held it repeats.
        let mut keyboard = Keyboard::new();
        keyboard.set_layout(Layout::Colemak);
        let press = keyboard.key(58, true, 0).unwrap();
        assert_eq!(press.bytes.unwrap().as_bytes(), b"\x08");
        let due = keyboard.next().expect("a repeat is due");
        let again = keyboard.due(due).unwrap();
        assert!(again.repeat);
        assert_eq!(again.bytes.unwrap().as_bytes(), b"\x08");
        keyboard.key(58, false, due);
        // Elsewhere Caps Lock is a lock and does not repeat.
        keyboard.set_layout(Layout::Us);
        keyboard.key(58, true, due);
        assert_eq!(keyboard.next(), None);
        keyboard.key(58, false, due);
        // And after Alt+Shift (US in use), not either.
        keyboard.set_layout(Layout::Colemak);
        for (code, down) in [(56, true), (42, true), (42, false), (56, false)] {
            keyboard.key(code, down, due);
        }
        assert_eq!((keyboard.layout(), keyboard.active_layout()), (Layout::Colemak, Layout::Us));
        assert_eq!(keyboard.take_switch(), Some((Layout::Colemak, Layout::Us)));
        keyboard.key(58, true, due);
        assert_eq!(keyboard.next(), None);
    }

    #[test]
    fn the_panel_shows_the_layout_in_use_unless_us_is_chosen() {
        // layout-shown-1: US chosen, nothing - Alt+Shift switches nothing.
        let mut keyboard = Keyboard::new();
        assert_eq!(keyboard.shown_layout(), None);
        for (code, down) in [(56, true), (42, true), (42, false), (56, false)] {
            keyboard.key(code, down, 0);
        }
        assert_eq!(keyboard.take_switch(), None);
        assert_eq!(keyboard.shown_layout(), None);
        // Russian chosen: `ru`; Alt+Shift, `us`; again, `ru`.
        keyboard.set_layout(Layout::Ru);
        assert_eq!(keyboard.shown_layout(), Some(Layout::Ru));
        for (code, down) in [(56, true), (42, true), (42, false), (56, false)] {
            keyboard.key(code, down, 0);
        }
        assert_eq!(keyboard.take_switch(), Some((Layout::Ru, Layout::Us)));
        assert_eq!(keyboard.shown_layout(), Some(Layout::Us));
        for (code, down) in [(42, true), (56, true), (56, false), (42, false)] {
            keyboard.key(code, down, 0);
        }
        assert_eq!(keyboard.shown_layout(), Some(Layout::Ru));
        // US chosen again: nothing shown, as at the start.
        keyboard.set_layout(Layout::Us);
        assert_eq!(keyboard.shown_layout(), None);
        // Every short name fits the room the clock leaves: six letters.
        for layout in Layout::ALL {
            assert!(layout.short().len() <= 6 && !layout.short().is_empty(), "{}", layout.name());
        }
        assert_eq!(Layout::Colemak.short(), "cmk");
        assert_eq!(Layout::Ru.short(), "ru");
    }

    #[test]
    fn layouts_by_name() {
        assert_eq!(Layout::from_name(b"us"), Some(Layout::Us));
        assert_eq!(Layout::from_name(b"dvorak"), Some(Layout::Dvorak));
        assert_eq!(Layout::from_name(b"qwertz"), None);
        assert_eq!(Layout::from_name(b""), None);
        for layout in Layout::ALL {
            assert_eq!(Layout::from_name(layout.name().as_bytes()), Some(layout));
        }
    }

    #[test]
    fn a_keyboards_own_repeat_is_dropped() {
        let mut keyboard = Keyboard::new();
        let first = keyboard.key(30, true, 0).unwrap();
        assert_eq!(first.bytes.unwrap().as_bytes(), b"a");
        // A PS/2 keyboard sends the key down again while it is held.
        assert_eq!(keyboard.key(30, true, 10), None);
        assert_eq!(keyboard.key(30, true, 20), None);
        assert!(keyboard.is_down(30));
        let up = keyboard.key(30, false, 30).unwrap();
        assert!(!up.down && up.bytes.is_none());
        assert!(!keyboard.is_down(30));
        // Down again after the up: a new press.
        assert!(keyboard.key(30, true, 40).is_some());
    }

    #[test]
    fn a_held_key_repeats_after_the_delay_then_at_the_interval() {
        let mut keyboard = Keyboard::new();
        keyboard.key(30, true, 100);
        assert_eq!(keyboard.next(), Some(100 + REPEAT_DELAY));
        assert_eq!(keyboard.due(100 + REPEAT_DELAY - 1), None);
        let again = keyboard.due(100 + REPEAT_DELAY).unwrap();
        assert_eq!(again, Press { code: 30, down: true, repeat: true, bytes: again.bytes });
        assert_eq!(again.bytes.unwrap().as_bytes(), b"a");
        assert_eq!(keyboard.next(), Some(100 + REPEAT_DELAY + REPEAT_INTERVAL));
        assert!(keyboard.due(100 + REPEAT_DELAY + REPEAT_INTERVAL).is_some());
        keyboard.key(30, false, 200);
        assert_eq!(keyboard.next(), None);
        assert_eq!(keyboard.due(1000), None);
    }

    #[test]
    fn a_repeat_is_shifted_while_shift_is_held() {
        let mut keyboard = Keyboard::new();
        keyboard.key(30, true, 0);
        keyboard.key(SHIFT, true, 10); // Shift down while A is held
        assert_eq!(keyboard.due(REPEAT_DELAY).unwrap().bytes.unwrap().as_bytes(), b"A");
    }

    #[test]
    fn modifiers_do_not_repeat() {
        let mut keyboard = Keyboard::new();
        for code in [SHIFT, 54, CONTROL, 97, 56, 100, 58] {
            keyboard.key(code, true, 0);
            assert_eq!(keyboard.next(), None, "key {code}");
            keyboard.key(code, false, 0);
        }
        // Caps Lock, pressed once in that loop, is on; again, off.
        assert_eq!(typed(&mut keyboard, &[30]), b"A");
        typed(&mut keyboard, &[58]);
        assert_eq!(typed(&mut keyboard, &[30]), b"a");
    }

    #[test]
    fn the_newest_key_repeats_and_its_up_ends_it() {
        let mut keyboard = Keyboard::new();
        keyboard.key(30, true, 0); // a
        keyboard.key(48, true, 20); // b, while a is held: b repeats, its delay from 20
        assert_eq!(keyboard.next(), Some(20 + REPEAT_DELAY));
        assert_eq!(keyboard.due(20 + REPEAT_DELAY).unwrap().bytes.unwrap().as_bytes(), b"b");
        // a's up does not stop b.
        keyboard.key(30, false, 80);
        assert!(keyboard.next().is_some());
        // b's up does; a is not down to start again anyway.
        keyboard.key(48, false, 90);
        assert_eq!(keyboard.next(), None);
        // b's up while a is still held: nothing repeats (a was not
        // pressed again).
        keyboard.key(30, true, 100);
        keyboard.key(48, true, 110);
        keyboard.key(48, false, 120);
        assert_eq!(keyboard.next(), None);
    }

    #[test]
    fn an_up_never_seen_down_still_ends_shift() {
        let mut keyboard = Keyboard::new();
        // Shift went down before anyone was listening: its up arrives.
        let up = keyboard.key(SHIFT, false, 0).unwrap();
        assert!(!up.down);
        assert_eq!(typed(&mut keyboard, &[30]), b"a");
    }

    #[test]
    fn codes_past_key_max_are_refused() {
        let mut keyboard = Keyboard::new();
        assert_eq!(keyboard.key(0x300, true, 0), None);
        assert_eq!(keyboard.key(u16::MAX, false, 0), None);
        assert!(!keyboard.is_down(0x300));
        // A key with no set-1 code: told down and up, with no bytes.
        let press = keyboard.key(0x160, true, 0).unwrap();
        assert!(press.down && press.bytes.is_none());
    }
}
