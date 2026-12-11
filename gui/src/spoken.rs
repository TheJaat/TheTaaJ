//! What a terminal says to the screen reader (K127): the text it has
//! shown, gathered until the output pauses, then said as one.
//!
//! A program's output comes in pieces - a line, a prompt, a character
//! echoed - and each said as it came would cut off the one before it.
//! So the pieces are kept until nothing has come for QUIET_TICKS, and
//! then said together. Of a long output only the end is kept (SAY_MAX
//! bytes): the screen reader is about now, and what scrolled past can
//! be read back. What is kept is what the screen shows: the escape
//! sequences that colour it or move the cursor are left out, and so are
//! the other control bytes, but for the line ends - pauses, when said.

use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::SAY_MAX;

/// How long the output must pause before it is said: 150 ms, at the
/// kernel's 100 ticks a second - longer than between the pieces of one
/// output, shorter than a person notices.
pub const QUIET_TICKS: u64 = 15;

/// Where an escape sequence is, between the pieces: one may be cut in
/// two.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Escape {
    #[default]
    None,
    /// ESC seen: the next byte says what kind.
    Start,
    /// Inside "ESC [": up to a byte from 0x40 to 0x7E.
    Control,
    /// Inside a string - "ESC ]" (a window's title), DCS, SOS, PM, APC -
    /// up to BEL or "ESC \\" (K269): none of it is shown, so none said.
    String,
    /// ESC inside a string: "\\" ends it; anything else ends it too, and
    /// starts another sequence.
    StringEscape,
    /// "ESC (" and the like - a character set's name follows: that one
    /// byte more (K269: "ESC ( B" is not a "B").
    Designate,
}

#[derive(Default)]
pub struct Spoken {
    text: Vec<u8>,
    escape: Escape,
    /// The tick by which it is to be said; None with nothing kept.
    due: Option<u64>,
}

impl Spoken {
    pub fn new() -> Spoken {
        Spoken::default()
    }

    /// `bytes` were shown at tick `now`.
    pub fn shown(&mut self, bytes: &[u8], now: u64) {
        for &byte in bytes {
            match (self.escape, byte) {
                (Escape::Start, b'[') => self.escape = Escape::Control,
                (Escape::Start, b']' | b'P' | b'X' | b'^' | b'_') => self.escape = Escape::String,
                (Escape::Start, b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'#' | b'%' | b' ') => self.escape = Escape::Designate,
                (Escape::Start, 0x1B) => {}
                // Another kind (ESC 7, ESC c): that one byte.
                (Escape::Start, _) => self.escape = Escape::None,
                (Escape::Control, 0x40..=0x7E) => self.escape = Escape::None,
                // Cancelled, or a new sequence: as the terminal reads it.
                (Escape::Control, 0x18 | 0x1A) => self.escape = Escape::None,
                (Escape::Control, 0x1B) => self.escape = Escape::Start,
                (Escape::Control, _) => {}
                (Escape::String, 0x07 | 0x18 | 0x1A) => self.escape = Escape::None,
                (Escape::String, 0x1B) => self.escape = Escape::StringEscape,
                (Escape::String, _) => {}
                (Escape::StringEscape, b'\\') => self.escape = Escape::None,
                (Escape::StringEscape, b'[') => self.escape = Escape::Control,
                (Escape::StringEscape, _) => self.escape = Escape::None,
                (Escape::Designate, _) => self.escape = Escape::None,
                (Escape::None, 0x1B) => self.escape = Escape::Start,
                (Escape::None, b'\n') => self.text.push(b'\n'),
                (Escape::None, b'\t') => self.text.push(b' '),
                // Backspace, as an echo rubs a character out ("\x08 \x08"):
                // the last character kept goes too, if there is one.
                (Escape::None, 0x08 | 0x7F) => {
                    while let Some(last) = self.text.pop() {
                        // A whole UTF-8 character: its continuation bytes,
                        // then its first.
                        if last & 0xC0 != 0x80 {
                            break;
                        }
                    }
                }
                (Escape::None, 0x00..=0x1F) => {}
                (Escape::None, _) => self.text.push(byte),
            }
        }
        // Only the end: past twice the most, cut to the most.
        if self.text.len() > 2 * SAY_MAX {
            let cut = self.text.len() - SAY_MAX;
            self.text.drain(..cut);
        }
        if !bytes.is_empty() {
            self.due = Some(now + QUIET_TICKS);
        }
    }

    /// The tick by which `take` has something; None if nothing is kept.
    pub fn due(&self) -> Option<u64> {
        self.due
    }

    /// At tick `now`: the text to say, if the output has paused - at
    /// most SAY_MAX bytes, the end of it, whole characters, starting at
    /// a line's start when the cut falls in the middle of one. None if
    /// it is not yet time, or if all that was shown was spaces (a
    /// character typed and rubbed out).
    pub fn take(&mut self, now: u64) -> Option<String> {
        if self.due.is_none_or(|due| now < due) {
            return None;
        }
        self.due = None;
        // The escape state is kept: a sequence cut by a pause goes on
        // in the next piece, as it does on the screen (K269).
        let text = core::mem::take(&mut self.text);
        let mut start = text.len().saturating_sub(SAY_MAX);
        if start > 0 {
            // A whole line if there is one in the end kept; a whole
            // character at least.
            match text[start..].iter().position(|&b| b == b'\n') {
                Some(n) if n + 1 < text.len() - start => start += n + 1,
                _ => {
                    while start < text.len() && text[start] & 0xC0 == 0x80 {
                        start += 1;
                    }
                }
            }
        }
        let said = String::from_utf8_lossy(&text[start..]);
        let said = said.trim();
        (!said.is_empty()).then(|| String::from(said))
    }
}

/// What a terminal's voice does with a window event (K127,
/// reader-queue-1): the display's words (`Speak`) said at once, cutting
/// off what was being said, or a hush when empty; a window's own text
/// (`SpeakAfter`) said after them, never over them. None for any other
/// event, and for `SpeakAfter` that is empty or not UTF-8 - only the
/// display's words hush.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Voice<'a> {
    Say(&'a str),
    After(&'a str),
    Hush,
}

impl<'a> Voice<'a> {
    pub fn of(event: &crate::protocol::Event<'a>) -> Option<Voice<'a>> {
        use crate::protocol::Event;
        match *event {
            Event::Speak(text) => Some(match core::str::from_utf8(text) {
                Ok(text) if !text.is_empty() => Voice::Say(text),
                _ => Voice::Hush,
            }),
            Event::SpeakAfter(text) => core::str::from_utf8(text).ok().filter(|t| !t.is_empty()).map(Voice::After),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_s_text_is_said_after_the_display_s_words() {
        use crate::protocol::Event;
        assert_eq!(Voice::of(&Event::Speak(b"menu")), Some(Voice::Say("menu")));
        assert_eq!(Voice::of(&Event::Speak(b"")), Some(Voice::Hush));
        assert_eq!(Voice::of(&Event::Speak(b"\xff")), Some(Voice::Hush));
        assert_eq!(Voice::of(&Event::SpeakAfter(b"saved")), Some(Voice::After("saved")));
        // A window's text never hushes the display's words.
        assert_eq!(Voice::of(&Event::SpeakAfter(b"")), None);
        assert_eq!(Voice::of(&Event::SpeakAfter(b"\xff")), None);
        assert_eq!(Voice::of(&Event::Copy), None);
        // Through the window protocol and back: both are window events.
        for event in [Event::Speak(b"menu"), Event::SpeakAfter(b"saved")] {
            let mut buffer = [0u8; 64];
            let n = event.encode(&mut buffer).expect("fits");
            assert_eq!(Voice::of(&Event::decode(&buffer[..n]).expect("decodes")), Voice::of(&event));
        }
    }

    use super::*;

    #[test]
    fn the_pieces_are_said_together_once_the_output_pauses() {
        let mut spoken = Spoken::new();
        assert_eq!(spoken.due(), None);
        spoken.shown(b"bin  docs\r\n", 100);
        spoken.shown(b"\x1b[1;32m$\x1b[0m ", 105);
        assert_eq!(spoken.due(), Some(105 + QUIET_TICKS));
        assert_eq!(spoken.take(110), None, "not yet: the output has not paused");
        assert_eq!(spoken.take(120).as_deref(), Some("bin  docs\n$"));
        assert_eq!(spoken.due(), None);
        assert_eq!(spoken.take(500), None, "said once");
    }

    #[test]
    fn a_character_rubbed_out_is_nothing_to_say() {
        let mut spoken = Spoken::new();
        spoken.shown(b"x", 0);
        spoken.shown(b"\x08 \x08", 1);
        assert_eq!(spoken.take(100), None);
        // A wide character rubbed out whole.
        spoken.shown("ab中".as_bytes(), 0);
        spoken.shown(b"\x7f", 0);
        assert_eq!(spoken.take(100).as_deref(), Some("ab"));
    }

    #[test]
    fn titles_and_character_sets_are_not_said() {
        // A window's title (OSC) ended by BEL and by ST, a DCS, "ESC ( B",
        // a sequence cancelled - none of them is text (K269).
        let mut spoken = Spoken::new();
        spoken.shown(b"a\x1b]0;my title\x07b\x1b]2;x\x1b\\c\x1bPq#0\x1b\\d\x1b(Be\x1b[3\x18f", 0);
        assert_eq!(spoken.take(100).as_deref(), Some("abcdef"));
        // A title cut by a pause: the rest is still the title's.
        spoken.shown(b"g\x1b]0;half", 0);
        assert_eq!(spoken.take(100).as_deref(), Some("g"));
        spoken.shown(b" a title\x07h", 200);
        assert_eq!(spoken.take(300).as_deref(), Some("h"));
    }

    #[test]
    fn an_escape_cut_in_two_is_still_left_out() {
        let mut spoken = Spoken::new();
        spoken.shown(b"red \x1b[3", 0);
        spoken.shown(b"1mtext\x1b", 0);
        spoken.shown(b"7done", 0);
        assert_eq!(spoken.take(100).as_deref(), Some("red textdone"), "ESC [31m and ESC 7 gone");
    }

    #[test]
    fn of_a_long_output_the_last_lines_are_said() {
        let mut spoken = Spoken::new();
        for n in 0..200 {
            spoken.shown(alloc::format!("line {n}\n").as_bytes(), 0);
        }
        let said = spoken.take(100).unwrap();
        assert!(said.len() <= SAY_MAX, "{} bytes", said.len());
        assert!(said.starts_with("line "), "starts at a line's start: {said:?}");
        assert!(said.ends_with("line 199"), "{said:?}");
        // Cut in a long line of wide characters: whole characters.
        let mut spoken = Spoken::new();
        spoken.shown("中".repeat(300).as_bytes(), 0);
        let said = spoken.take(100).unwrap();
        assert!(said.chars().all(|c| c == '中') && said.len() <= SAY_MAX && !said.is_empty());
    }
}
