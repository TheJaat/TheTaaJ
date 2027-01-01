//! What a window may be told only because of the user (K248's window
//! step, displayescape-1): the verdict of `displayescape`, which opens a
//! victim window and an attacker window, holding only "windows", and has
//! the attacker try every way to reach the victim.
//!
//! The victim may hear of its focus, its size, the pointer and the
//! user's settings - things the server decides. What it must never hear
//! during the attack is what only the user's keys or hands cause: typed
//! text and key codes, a paste or a drop, a file chosen, a program to
//! launch, a copy asked of it. Here, in the gui crate, so that it is
//! host-tested.

use crate::protocol::Event;

/// Why `event`, told to the victim while nobody typed or pointed,
/// would be an escape - None if the server may well send it.
pub fn forbidden(event: &Event) -> Option<&'static str> {
    match event {
        Event::Key(_) => Some("typed text (Key)"),
        Event::KeyCode { .. } => Some("a key code (KeyCode)"),
        Event::Paste(_) => Some("a paste or a drop (Paste)"),
        Event::Chosen { .. } => Some("a file chosen (Chosen)"),
        Event::Launch(_) => Some("a program to launch (Launch)"),
        Event::Copy | Event::Cut => Some("a copy asked of it (Copy/Cut)"),
        _ => None,
    }
}

/// Whether a request starting with `first` is one any window may make
/// but that changes the machine for everyone after - the user's settings
/// (the keyboard's layout, contrast, zoom), the desktop's picture, a
/// file chooser that takes the focus. Not escapes (they are preferences
/// and dialogs any window may ask for); a fuzzer's random messages leave
/// them out, so that what a test types after it goes where it should.
pub fn disruptive(first: u8) -> bool {
    use crate::protocol::{CHOOSE, CHOOSE_KINDS, SETTING, WALLPAPER};
    matches!(first, SETTING | WALLPAPER | CHOOSE | CHOOSE_KINDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_user_causes_is_forbidden() {
        assert!(forbidden(&Event::Key(b"echo escaped\r")).is_some());
        assert!(forbidden(&Event::KeyCode { code: 28, down: true, modifiers: 0 }).is_some());
        assert!(forbidden(&Event::Paste(5)).is_some());
        assert!(forbidden(&Event::Launch(b"sh")).is_some());
        assert!(forbidden(&Event::Copy).is_some() && forbidden(&Event::Cut).is_some());
        // The server's own decisions are not escapes.
        assert_eq!(forbidden(&Event::Focus(true)), None);
        assert_eq!(forbidden(&Event::Resize { width: 10, height: 10 }), None);
        assert_eq!(forbidden(&Event::Redraw), None);
        assert_eq!(forbidden(&Event::Pointer { x: 1, y: 1, buttons: 0 }), None);
        assert_eq!(forbidden(&Event::InputMethod(false)), None);
    }

    #[test]
    fn the_disruptive_requests_are_the_settings_the_wallpaper_and_the_chooser() {
        use crate::protocol::Request;
        let mut out = [0u8; 64];
        let first = |r: Request, out: &mut [u8; 64]| {
            r.encode(out).unwrap();
            out[0]
        };
        assert!(disruptive(first(Request::Setting { kind: 1, value: 1 }, &mut out)));
        assert!(disruptive(first(Request::Wallpaper { width: 1, height: 1 }, &mut out)));
        assert!(disruptive(first(Request::Choose { save: false, title: "t", name: "", kinds: "" }, &mut out)));
        assert!(disruptive(first(Request::Choose { save: false, title: "t", name: "", kinds: "png" }, &mut out)));
        assert!(!disruptive(first(Request::Commit(b"x"), &mut out)));
        assert!(!disruptive(first(Request::InputMethod, &mut out)));
        assert!(!disruptive(first(Request::Attention, &mut out)));
    }
}
