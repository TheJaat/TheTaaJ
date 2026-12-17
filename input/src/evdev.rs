//! A virtio keyboard's keys, as the PS/2 keyboard would have sent them.
//!
//! A virtio input device names keys by Linux's key codes (KEY_A is 30,
//! KEY_UP is 103), one event per press and per release. The PS/2 path
//! already turns scancode set 1 into key events (`Decoder`), with Shift,
//! Caps Lock and the layout. So a virtio key is turned into the set-1
//! bytes for the same key and fed to the same decoder - one place that
//! knows what Shift-2 is.
//!
//! That is less of a translation than it sounds. Linux numbered its key
//! codes after set 1: codes 1 to 88 *are* the set-1 scancodes (Escape
//! is 1 in both, F12 is 88). The keys the original PC keyboard did not
//! have - the arrows, Home, Delete - are where they differ: Linux gave
//! them codes of their own above 88, set 1 gives them a 0xE0 prefix and
//! a code that a key of the old keyboard also has.

/// KEY_SYSRQ: Print Screen / SysRq, one key in Linux's codes (a USB
/// keyboard's PrintScreen usage, 0x46, and virtio's alike).
pub const KEY_SYSRQ: u16 = 99;

/// Whether key `code` going down, with Ctrl and Alt as given, is
/// Ctrl+Alt+SysRq: the kernel's state dump (K222). Set 1 has no single
/// byte for the key (it is 0xE0 0x37, or 0x54 with Alt held), so the
/// drivers that get Linux's codes - `hid`, `usbhid` - look before the
/// scancode is made.
pub fn is_sysrq(code: u16, pressed: bool, control: bool, alt: bool) -> bool {
    code == KEY_SYSRQ && pressed && control && alt
}

/// The set-1 bytes for key `code` going down or up: one or two, and how
/// many. None for keys set 1 has no code for here.
pub fn scancode(code: u16, pressed: bool) -> Option<([u8; 2], usize)> {
    let release = if pressed { 0 } else { 0x80 };
    let extended = match code {
        1..=88 => return Some(([code as u8 | release, 0], 1)),
        96 => 0x1C,  // KEY_KPENTER
        97 => 0x1D,  // KEY_RIGHTCTRL
        98 => 0x35,  // KEY_KPSLASH
        100 => 0x38, // KEY_RIGHTALT
        102 => 0x47, // KEY_HOME
        103 => 0x48, // KEY_UP
        104 => 0x49, // KEY_PAGEUP
        105 => 0x4B, // KEY_LEFT
        106 => 0x4D, // KEY_RIGHT
        107 => 0x4F, // KEY_END
        108 => 0x50, // KEY_DOWN
        109 => 0x51, // KEY_PAGEDOWN
        110 => 0x52, // KEY_INSERT
        111 => 0x53, // KEY_DELETE
        // The volume keys (K237): a multimedia keyboard's, and a laptop's
        // Fn keys as their firmware sends them.
        113 => 0x20, // KEY_MUTE
        114 => 0x2E, // KEY_VOLUMEDOWN
        115 => 0x30, // KEY_VOLUMEUP
        125 => 0x5B, // KEY_LEFTMETA: the left Super (Windows) key
        126 => 0x5C, // KEY_RIGHTMETA
        127 => 0x5D, // KEY_COMPOSE: the menu key
        _ => return None,
    };
    Some(([0xE0, extended | release], 2))
}

/// The other way (K42): the key code for set-1 scancode `code` (bit 7,
/// the release bit, already taken off), after a 0xE0 prefix if
/// `extended`. None for what is no key of the table above.
pub fn from_scancode(extended: bool, code: u8) -> Option<u16> {
    if !extended {
        return (1..=88).contains(&code).then_some(u16::from(code));
    }
    Some(match code {
        0x1C => 96,
        0x1D => 97,
        0x35 => 98,
        0x38 => 100,
        0x47 => 102,
        0x48 => 103,
        0x49 => 104,
        0x4B => 105,
        0x4D => 106,
        0x4F => 107,
        0x50 => 108,
        0x51 => 109,
        0x52 => 110,
        0x53 => 111,
        // The volume keys (K237).
        0x20 => 113,
        0x2E => 114,
        0x30 => 115,
        // The Super keys and the menu key (K233): the display snaps
        // windows with Super and the arrows.
        0x5B => 125,
        0x5C => 126,
        0x5D => 127,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_volume_keys_have_codes_both_ways() {
        // K237: a PS/2 keyboard's E0 20 / E0 2E / E0 30, Linux's 113-115,
        // and a USB keyboard's usages 0x7F, 0x81, 0x80 - one key each.
        for (code, set1, usage) in [(113u16, 0x20u8, 0x7Fu8), (114, 0x2E, 0x81), (115, 0x30, 0x80)] {
            assert_eq!(super::scancode(code, true), Some(([0xE0, set1], 2)));
            assert_eq!(super::scancode(code, false), Some(([0xE0, set1 | 0x80], 2)));
            assert_eq!(super::from_scancode(true, set1), Some(code));
            assert_eq!(crate::usb::key_code(usage), Some(code));
        }
        // Without the prefix those bytes are D, '.' and B, as ever.
        assert_eq!(super::from_scancode(false, 0x20), Some(0x20));
        assert_eq!(crate::usb::key_code(0x68), None, "F13: not a key here yet");
        // And the PS/2 decoder reports them, so their codes reach the
        // display: a press and a release each, no character.
        let mut decoder = crate::Decoder::default();
        for set1 in [0x20u8, 0x2E, 0x30] {
            assert_eq!(decoder.feed(0xE0), None);
            let down = decoder.feed(set1).expect("a volume key's press is an event");
            assert!(down.pressed && matches!(down.key, crate::Key::Unknown(_)));
            assert_eq!(decoder.code(), super::from_scancode(true, set1).unwrap());
            assert_eq!(decoder.feed(0xE0), None);
            assert!(!decoder.feed(set1 | 0x80).expect("and its release").pressed);
        }
    }


    #[test]
    fn ctrl_alt_sysrq_is_the_dump_and_nothing_less() {
        assert!(is_sysrq(KEY_SYSRQ, true, true, true));
        assert!(!is_sysrq(KEY_SYSRQ, false, true, true), "its release");
        assert!(!is_sysrq(KEY_SYSRQ, true, false, true), "without Ctrl");
        assert!(!is_sysrq(KEY_SYSRQ, true, true, false), "without Alt");
        assert!(!is_sysrq(98, true, true, true), "another key");
        assert_eq!(crate::usb::key_code(0x46), Some(KEY_SYSRQ), "a USB keyboard's PrintScreen");
    }

    use super::*;
    use crate::{Decoder, Key, KeyEvent};

    /// What the decoder makes of a virtio key.
    fn decode(decoder: &mut Decoder, code: u16, pressed: bool) -> Option<KeyEvent> {
        let (bytes, length) = scancode(code, pressed)?;
        let mut event = None;
        for &byte in &bytes[..length] {
            event = decoder.feed(byte);
        }
        event
    }

    #[test]
    fn old_keys_are_their_own_scancodes() {
        assert_eq!(scancode(30, true), Some(([0x1E, 0], 1))); // a
        assert_eq!(scancode(30, false), Some(([0x9E, 0], 1)));
        assert_eq!(scancode(1, true), Some(([0x01, 0], 1))); // Escape
        assert_eq!(scancode(88, false), Some(([0xD8, 0], 1))); // F12 up
        assert_eq!(scancode(0, true), None);
        assert_eq!(scancode(89, true), None);
        assert_eq!(scancode(0x110, true), None); // a mouse button, not a key
    }

    /// Every key there is a scancode for comes back as itself (K42).
    #[test]
    fn every_key_code_comes_back_from_its_scancode() {
        for code in 0..0x200u16 {
            if let Some((bytes, length)) = scancode(code, true) {
                let back = if length == 1 { from_scancode(false, bytes[0]) } else { from_scancode(true, bytes[1]) };
                assert_eq!(back, Some(code), "key {code}");
            }
        }
        assert_eq!(from_scancode(false, 0), None);
        assert_eq!(from_scancode(true, 0x2A), None); // half of Print Screen's sequence
    }

    #[test]
    fn the_decoder_names_the_key_it_decoded() {
        let mut decoder = Decoder::new();
        decode(&mut decoder, 42, true); // left Shift: an event, and no character
        assert_eq!(decoder.code(), 42);
        decode(&mut decoder, 103, false); // Up, released: 0xE0 0xC8
        assert_eq!(decoder.code(), 103);
        decode(&mut decoder, 30, true);
        assert_eq!(decoder.code(), 30);
    }

    #[test]
    fn new_keys_get_the_prefix() {
        assert_eq!(scancode(103, true), Some(([0xE0, 0x48], 2))); // up
        assert_eq!(scancode(111, false), Some(([0xE0, 0xD3], 2))); // delete, up
    }

    #[test]
    fn the_decoder_reads_them_as_the_same_keys() {
        let mut decoder = Decoder::new();
        assert_eq!(decode(&mut decoder, 30, true), Some(KeyEvent { key: Key::Char('a'), pressed: true }));
        // Shift held: Shift-2 is '@' on this layout.
        decode(&mut decoder, 42, true);
        assert_eq!(decode(&mut decoder, 3, true), Some(KeyEvent { key: Key::Char('@'), pressed: true }));
        decode(&mut decoder, 42, false);
        assert_eq!(decode(&mut decoder, 3, true), Some(KeyEvent { key: Key::Char('2'), pressed: true }));
        for (code, key) in [
            (28, Key::Enter),
            (14, Key::Backspace),
            (96, Key::Enter),
            (102, Key::Home),
            (103, Key::Up),
            (104, Key::PageUp),
            (105, Key::Left),
            (106, Key::Right),
            (107, Key::End),
            (108, Key::Down),
            (109, Key::PageDown),
            (110, Key::Insert),
            (111, Key::Delete),
            (59, Key::Function(1)),
            (87, Key::Function(11)),
            (88, Key::Function(12)),
            (98, Key::Char('/')),
            // Super and the menu key: no character, a code of their own.
            (125, Key::Unknown(0x5B)),
            (126, Key::Unknown(0x5C)),
            (127, Key::Unknown(0x5D)),
        ] {
            assert_eq!(decode(&mut decoder, code, true), Some(KeyEvent { key, pressed: true }), "code {code}");
            assert_eq!(decode(&mut decoder, code, false), Some(KeyEvent { key, pressed: false }), "code {code}");
        }
        // Right Control is Control: Ctrl-C.
        decode(&mut decoder, 97, true);
        assert!(decoder.control_held());
        decode(&mut decoder, 97, false);
        assert!(!decoder.control_held());
        // The Super keys' codes are evdev's, as USB keyboards give them.
        decode(&mut decoder, 125, true);
        assert_eq!(decoder.code(), 125);
        decode(&mut decoder, 126, false);
        assert_eq!(decoder.code(), 126);
    }
}
