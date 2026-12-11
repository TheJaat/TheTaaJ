//! The screen reader's order (`user/src/speaker_queue.rs`, K127): the
//! display's own words before a window's text, tested on the host as
//! `settings_retry` is (the user crate is built for TheTaaJ only).

#[path = "../../user/src/speaker_queue.rs"]
mod speaker_queue;

use speaker_queue::{cuts_off, Urgency::{After, Now}, Urgency, Waiting};

#[test]
fn a_windows_text_never_cuts_off_the_displays_words_but_waits_for_them() {
    assert!(!cuts_off(Now, After), "the window's text waits");
    assert!(cuts_off(Now, Now), "newer words of the display's own");
    assert!(cuts_off(After, Now), "the display's words over a window's");
    assert!(cuts_off(After, After), "a newer line over a stale one");
}

#[test]
fn the_displays_words_come_first_and_drop_a_stale_windows_text() {
    // "Window: ed" and the editor's line arrive together: in that order.
    let mut waiting = Waiting::default();
    waiting.push(Now, "Window: ed");
    waiting.push(After, "line 3: hello");
    assert_eq!(waiting.next(), Some((Now, "Window: ed")));
    assert_eq!(waiting.next(), Some((After, "line 3: hello")));
    assert!(waiting.is_empty());
    // The window's text first, then the focus moves on: the text was
    // about the window left, and is dropped.
    waiting.push(After, "output of ls");
    waiting.push(Now, "Window: calculator");
    assert_eq!(waiting.next(), Some((Now, "Window: calculator")));
    assert_eq!(waiting.next(), None);
    // Of each kind, only the newest.
    waiting.push(After, "line 1");
    waiting.push(After, "line 2");
    assert_eq!(waiting.next(), Some((After, "line 2")));
    waiting.push(Now, "Menu");
    waiting.push(Now, "Menu: files");
    assert_eq!(waiting.next(), Some((Now, "Menu: files")));
    // A hush (the display's, empty) is said as nothing, and drops a
    // window's text waiting.
    waiting.push(After, "more output");
    waiting.push(Now, "");
    assert_eq!(waiting.next(), Some((Now, "")));
    assert_eq!(waiting.next(), None);
}

#[test]
fn a_message_says_its_kind_in_its_first_byte() {
    for (urgency, text) in [(Now, &b"Window: ed"[..]), (After, &b""[..])] {
        let mut message = vec![urgency.byte()];
        message.extend_from_slice(text);
        assert_eq!(Urgency::split(&message), Some((urgency, text)));
    }
    assert_eq!(Urgency::split(&[]), None);
    assert_eq!(Urgency::split(&[2, b'a']), None);
}
