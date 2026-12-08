//! Keyboard input: from the bytes a PS/2 keyboard sends to key events.
//!
//! A keyboard does not send characters. It sends a *scancode* for each
//! key pressed and another for each key released - "key 0x23 went down",
//! "key 0x23 came up". Which character that is depends on the layout and
//! on which modifier keys are held, and that is decided here, in
//! software.
//!
//! Scancode set 1, which the PS/2 controller translates every keyboard
//! to by default:
//!   - one byte per press; the same byte with bit 7 set on release
//!   - keys added after the original PC keyboard (arrows, right Ctrl, ...)
//!     are prefixed by 0xE0
//!
//! The decoder is a small state machine: it remembers a pending 0xE0 and
//! which modifiers are down.
//!
//! Its own crate because two sides use it: it began in the kernel, and
//! now runs in the user-mode keyboard driver. Pure logic, so it is tested
//! on the host.

#![cfg_attr(not(test), no_std)]

pub mod discipline;
pub mod evdev;
pub mod held;
pub mod keyboard;
pub mod pointer;
pub mod serial;
pub mod usb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Function(u8),
    Shift,
    Control,
    Alt,
    CapsLock,
    Unknown(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub pressed: bool,
}

/// US layout, scancodes 0x00-0x39, without and with Shift. 0 = not a
/// character key.
const PLAIN: &[u8; 0x3A] = b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 0x3A] = b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";
/// Dvorak (K116), on the same keys: the letters and the punctuation
/// moved, the digits, Escape, Enter and the space where they were.
/// ASCII only, as the terminal's font is (K43 is a font beyond it).
const DVORAK_PLAIN: &[u8; 0x3A] = b"\0\x1b1234567890[]\x08\t',.pyfgcrl/=\n\0aoeuidhtns-`\0\\;qjkxbmwvz\0*\0 ";
const DVORAK_SHIFTED: &[u8; 0x3A] = b"\0\x1b!@#$%^&*(){}\x08\t\"<>PYFGCRL?+\n\0AOEUIDHTNS_~\0|:QJKXBMWVZ\0*\0 ";

/// Which character each key makes (K116): chosen in user space, by the
/// display (`display layout NAME`), not built into a driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Us,
    Dvorak,
}

impl Layout {
    pub const ALL: [Layout; 2] = [Layout::Us, Layout::Dvorak];

    /// Its name, as `display layout` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Layout::Us => "us",
            Layout::Dvorak => "dvorak",
        }
    }

    pub fn from_name(name: &[u8]) -> Option<Layout> {
        Layout::ALL.into_iter().find(|layout| layout.name().as_bytes() == name)
    }

    fn tables(self) -> (&'static [u8; 0x3A], &'static [u8; 0x3A]) {
        match self {
            Layout::Us => (PLAIN, SHIFTED),
            Layout::Dvorak => (DVORAK_PLAIN, DVORAK_SHIFTED),
        }
    }
}

#[derive(Default)]
pub struct Decoder {
    extended: bool,
    /// The key code (Linux's numbering, `evdev`) of the last key decoded:
    /// what a window is told besides the bytes (K42). 0 before any.
    last: u16,
    left_shift: bool,
    right_shift: bool,
    control: bool,
    alt: bool,
    caps_lock: bool,
    layout: Layout,
}

impl Decoder {
    pub const fn new() -> Decoder {
        Decoder {
            extended: false,
            last: 0,
            left_shift: false,
            right_shift: false,
            control: false,
            alt: false,
            caps_lock: false,
            layout: Layout::Us,
        }
    }

    /// The layout characters are made with from now on (K116).
    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn control_held(&self) -> bool {
        self.control
    }

    /// Either Alt is down: `terminal_bytes` sends Alt + a letter as ESC
    /// and the letter, and Alt with an arrow as its ESC [ 1 ; 3 form.
    pub fn alt_held(&self) -> bool {
        self.alt
    }

    /// The key code of the key the last event that `feed` returned was
    /// about (`evdev`'s numbering, which names keys, not characters: 30
    /// is the A key, whatever the layout or Shift make of it) - K42.
    pub fn code(&self) -> u16 {
        self.last
    }

    /// Feeds one byte from the keyboard. Returns an event once a whole
    /// scancode has arrived (a prefix alone produces nothing).
    pub fn feed(&mut self, byte: u8) -> Option<KeyEvent> {
        if byte == 0xE0 {
            self.extended = true;
            return None;
        }
        let extended = core::mem::take(&mut self.extended);
        let pressed = byte & 0x80 == 0;
        let code = byte & 0x7F;
        self.last = evdev::from_scancode(extended, code).unwrap_or(0);

        let key = if extended {
            match code {
                0x1C => Key::Enter, // keypad Enter
                0x1D => Key::Control,
                0x38 => Key::Alt,
                0x47 => Key::Home,
                0x48 => Key::Up,
                0x49 => Key::PageUp,
                0x4B => Key::Left,
                0x4D => Key::Right,
                0x4F => Key::End,
                0x50 => Key::Down,
                0x51 => Key::PageDown,
                0x52 => Key::Insert,
                0x53 => Key::Delete,
                0x35 => Key::Char('/'), // keypad /
                // 0x2A/0x37 are halves of Print Screen's "fake shift"
                // sequence; ignore them rather than report Shift.
                _ => return None,
            }
        } else {
            match code {
                0x01 => Key::Escape,
                0x0E => Key::Backspace,
                0x0F => Key::Tab,
                0x1C => Key::Enter,
                0x1D => Key::Control,
                0x2A | 0x36 => Key::Shift,
                0x38 => Key::Alt,
                0x3A => Key::CapsLock,
                0x3B..=0x44 => Key::Function(code - 0x3B + 1),
                0x57 => Key::Function(11),
                0x58 => Key::Function(12),
                _ => match self.character(code) {
                    Some(c) => Key::Char(c),
                    None => Key::Unknown(code),
                },
            }
        };

        match (key, code) {
            (Key::Shift, 0x2A) => self.left_shift = pressed,
            (Key::Shift, _) => self.right_shift = pressed,
            (Key::Control, _) => self.control = pressed,
            (Key::Alt, _) => self.alt = pressed,
            (Key::CapsLock, _) if pressed => self.caps_lock = !self.caps_lock,
            _ => {}
        }
        Some(KeyEvent { key, pressed })
    }

    fn character(&self, code: u8) -> Option<char> {
        let index = code as usize;
        let (plain_table, shifted_table) = self.layout.tables();
        let plain = *plain_table.get(index)?;
        if plain == 0 || plain.is_ascii_control() {
            return None; // Escape, Backspace, Tab, Enter are handled above
        }
        let shift = self.left_shift || self.right_shift;
        // Caps Lock flips the case of letters only - not digits or symbols.
        let use_shifted = if plain.is_ascii_alphabetic() { shift != self.caps_lock } else { shift };
        let byte = if use_shifted { shifted_table[index] } else { plain };
        Some(byte as char)
    }
}

/// The bytes a terminal sends for a key press: at most eight - an arrow
/// with Ctrl or Alt is six (ESC [ 1 ; 5 C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalBytes {
    bytes: [u8; 8],
    length: usize,
}

impl TerminalBytes {
    fn new(bytes: &[u8]) -> TerminalBytes {
        let mut b = [0; 8];
        b[..bytes.len()].copy_from_slice(bytes);
        TerminalBytes { bytes: b, length: bytes.len() }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// What a terminal sends when this key is pressed - the stream programs
/// on Unix-like systems have read for fifty years:
///   - characters as UTF-8; Ctrl + a letter as its control code (Ctrl-C
///     is 0x03)
///   - Enter as "\n", Backspace as 0x08, Tab, Escape
///   - arrows and editing keys as VT100/ANSI escape sequences:
///     ESC [ A is Up, ESC [ 3 ~ is Delete
///   - with Ctrl or Alt, the arrows, Home and End as xterm sends them:
///     ESC [ 1 ; m and the key's letter, m 1 + 2 for Alt + 4 for Ctrl
///     (ESC [ 1 ; 5 D is Ctrl+Left) - the line editor's word movement
///   - Alt + a letter or digit as ESC and the character, as xterm's
///     "meta sends escape" (Alt+B is ESC b) - the same, Emacs's way
///
/// Until then the modifiers were dropped there, and Ctrl+Left was Left.
/// Shift is not sent with an arrow: nothing here selects text by it.
///
/// None for releases, and for keys that send nothing alone (modifiers).
pub fn terminal_bytes(event: KeyEvent, control: bool, alt: bool) -> Option<TerminalBytes> {
    if !event.pressed {
        return None;
    }
    let sequence: &[u8] = match event.key {
        Key::Char(c) if control && c.is_ascii_alphabetic() => {
            return Some(TerminalBytes::new(&[c.to_ascii_lowercase() as u8 - b'a' + 1]));
        }
        Key::Char(c) if alt && c.is_ascii_alphanumeric() => {
            return Some(TerminalBytes::new(&[0x1b, c as u8]));
        }
        Key::Up | Key::Down | Key::Right | Key::Left | Key::Home | Key::End if control || alt => {
            let letter = match event.key {
                Key::Up => b'A',
                Key::Down => b'B',
                Key::Right => b'C',
                Key::Left => b'D',
                Key::Home => b'H',
                _ => b'F',
            };
            let modifier = b'1' + if alt { 2 } else { 0 } + if control { 4 } else { 0 };
            return Some(TerminalBytes::new(&[0x1b, b'[', b'1', b';', modifier, letter]));
        }
        Key::Char(c) => {
            let mut buffer = [0; 4];
            return Some(TerminalBytes::new(c.encode_utf8(&mut buffer).as_bytes()));
        }
        Key::Enter => b"\n",
        Key::Backspace => b"\x08",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::Up => b"\x1b[A",
        Key::Down => b"\x1b[B",
        Key::Right => b"\x1b[C",
        Key::Left => b"\x1b[D",
        Key::Home => b"\x1b[H",
        Key::End => b"\x1b[F",
        Key::Insert => b"\x1b[2~",
        Key::Delete => b"\x1b[3~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        _ => return None,
    };
    Some(TerminalBytes::new(sequence))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(d: &mut Decoder, codes: &[u8]) -> Vec<KeyEvent> {
        codes.iter().filter_map(|&b| d.feed(b)).collect()
    }

    /// Types `codes` (press then release each) and returns the characters.
    fn typed(d: &mut Decoder, codes: &[u8]) -> String {
        let mut text = String::new();
        for &code in codes {
            for event in press(d, &[code, code | 0x80]) {
                if let (Key::Char(c), true) = (event.key, event.pressed) {
                    text.push(c);
                }
            }
        }
        text
    }

    #[test]
    fn letters_digits_and_space() {
        let mut d = Decoder::new();
        // h i space 4 2
        assert_eq!(typed(&mut d, &[0x23, 0x17, 0x39, 0x05, 0x03]), "hi 42");
    }

    #[test]
    fn release_is_bit_7() {
        let mut d = Decoder::new();
        assert_eq!(d.feed(0x1E), Some(KeyEvent { key: Key::Char('a'), pressed: true }));
        assert_eq!(d.feed(0x9E), Some(KeyEvent { key: Key::Char('a'), pressed: false }));
    }

    #[test]
    fn shift_changes_letters_and_symbols() {
        let mut d = Decoder::new();
        d.feed(0x2A); // left shift down
        assert_eq!(typed(&mut d, &[0x23, 0x02, 0x0C]), "H!_");
        d.feed(0xAA); // left shift up
        assert_eq!(typed(&mut d, &[0x23, 0x02, 0x0C]), "h1-");
    }

    #[test]
    fn both_shifts_are_tracked_separately() {
        let mut d = Decoder::new();
        d.feed(0x2A); // left down
        d.feed(0x36); // right down
        d.feed(0xAA); // left up - right still held
        assert_eq!(typed(&mut d, &[0x1E]), "A");
        d.feed(0xB6);
        assert_eq!(typed(&mut d, &[0x1E]), "a");
    }

    #[test]
    fn caps_lock_toggles_letters_only() {
        let mut d = Decoder::new();
        press(&mut d, &[0x3A, 0xBA]);
        assert_eq!(typed(&mut d, &[0x1E, 0x02]), "A1");
        d.feed(0x2A); // shift with caps lock: lower case again
        assert_eq!(typed(&mut d, &[0x1E]), "a");
        d.feed(0xAA);
        press(&mut d, &[0x3A, 0xBA]); // off again
        assert_eq!(typed(&mut d, &[0x1E]), "a");
    }

    #[test]
    fn extended_keys() {
        let mut d = Decoder::new();
        assert_eq!(press(&mut d, &[0xE0, 0x48]), vec![KeyEvent { key: Key::Up, pressed: true }]);
        assert_eq!(press(&mut d, &[0xE0, 0xC8]), vec![KeyEvent { key: Key::Up, pressed: false }]);
        // Without the prefix, 0x48 is keypad 8 - not an arrow.
        assert_ne!(d.feed(0x48).unwrap().key, Key::Up);
        // Right Ctrl counts as Ctrl.
        d.feed(0xE0);
        d.feed(0x1D);
        assert!(d.control_held());
    }

    #[test]
    fn special_keys() {
        let mut d = Decoder::new();
        let keys: Vec<Key> = press(&mut d, &[0x1C, 0x0E, 0x0F, 0x01, 0x3B, 0x58]).iter().map(|e| e.key).collect();
        assert_eq!(
            keys,
            vec![Key::Enter, Key::Backspace, Key::Tab, Key::Escape, Key::Function(1), Key::Function(12)]
        );
    }

    #[test]
    fn key_presses_become_terminal_bytes() {
        let press = |key| KeyEvent { key, pressed: true };
        let bytes = |key, control| terminal_bytes(press(key), control, false).map(|t| t.as_bytes().to_vec());
        assert_eq!(bytes(Key::Char('h'), false), Some(b"h".to_vec()));
        assert_eq!(bytes(Key::Char('c'), true), Some(vec![3]), "Ctrl-C");
        assert_eq!(bytes(Key::Char('C'), true), Some(vec![3]), "Ctrl-Shift-C");
        assert_eq!(bytes(Key::Enter, false), Some(b"\n".to_vec()));
        assert_eq!(bytes(Key::Up, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(bytes(Key::PageDown, false), Some(b"\x1b[6~".to_vec()));
        assert_eq!(bytes(Key::Shift, false), None);
        assert_eq!(terminal_bytes(KeyEvent { key: Key::Char('h'), pressed: false }, false, false), None);
    }

    #[test]
    fn ctrl_and_alt_with_arrows_and_letters() {
        let press = |key| KeyEvent { key, pressed: true };
        let bytes = |key, control, alt| terminal_bytes(press(key), control, alt).map(|t| t.as_bytes().to_vec());
        // Word movement: Ctrl+Left and Right, Alt+B and F.
        assert_eq!(bytes(Key::Left, true, false), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(bytes(Key::Right, true, false), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(bytes(Key::Left, false, true), Some(b"\x1b[1;3D".to_vec()));
        assert_eq!(bytes(Key::Home, true, true), Some(b"\x1b[1;7H".to_vec()));
        assert_eq!(bytes(Key::Char('b'), false, true), Some(b"\x1bb".to_vec()));
        assert_eq!(bytes(Key::Char('F'), false, true), Some(b"\x1bF".to_vec()));
        // Ctrl wins over Alt for a letter: Ctrl+Alt+C is still 0x03.
        assert_eq!(bytes(Key::Char('c'), true, true), Some(vec![3]));
        // Alt with what is not a letter or digit, and Delete with Ctrl: as
        // without them.
        assert_eq!(bytes(Key::Char('.'), false, true), Some(b".".to_vec()));
        assert_eq!(bytes(Key::Delete, true, false), Some(b"\x1b[3~".to_vec()));
        assert_eq!(bytes(Key::Left, false, false), Some(b"\x1b[D".to_vec()));
    }

    #[test]
    fn the_decoder_knows_alt() {
        let mut d = Decoder::new();
        // Left Alt down (0x38), then up (0xB8); right Alt is E0 38.
        d.feed(0x38);
        assert!(d.alt_held());
        d.feed(0xB8);
        assert!(!d.alt_held());
        d.feed(0xE0);
        d.feed(0x38);
        assert!(d.alt_held());
    }
}
