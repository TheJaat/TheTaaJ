//! ime (K234): an input method - Chinese typed as pinyin, its letters
//! turned into characters; or (ime-2) Devanagari typed as ITRANS spells
//! it, `ime devanagari &` (or `ime hindi`), the letters turned into
//! Devanagari as they are typed; or (ime-3) Korean on the two-set
//! layout, `ime hangul &` (or `ime korean`), each key a jamo, the
//! syllables committed as they are finished. `ime pinyin &` starts it: its window tells the
//! display it is the input method (`Request::InputMethod`), and is put
//! away until Ctrl+Space turns it on. While on, the keys meant for the
//! window with the focus come here; the letters are composed, shown in
//! this window under that window's caret with what they may stand for,
//! and what is chosen is sent back (`Request::Commit`) to be typed into
//! it. Keys that are not the method's - all of them, with nothing
//! composed - are sent back as they came. The state machine is
//! `input::ime`, tested on the host; this is its window.
//!
//! Its own program, not part of the display: the display is given no
//! file service, so that it never waits for the disk while it draws -
//! and the Chinese characters are in a font on the disk (K117). A
//! method with a big dictionary has it here too, out of the display.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::fmt::Write;

use gfx::Rect;
use gui::protocol::Event;
use gui::toolkit::{Looks, Theme, TEXT_SCALE};
use input::ime::{Candidate, Ime, Method, Outcome, CANDIDATES_MAX};
use input::Key;
use taaj::window::{Window, MESSAGE};
use taaj::eprintln;

taaj::program!(main);

const WIDTH: u32 = 460;
const HEIGHT: u32 = 64;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = String::new();
        let _ = write!(line, "[ime] ");
        let _ = write!(line, $($arg)*);
        line.push('\n');
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// A key's bytes as the method's key, if it is one it may take: letters,
/// digits, space, `-` `=`, Enter, Backspace, Escape alone. Anything else
/// (an arrow's escape sequence, a control key) is never the method's.
fn method_key(bytes: &[u8]) -> Option<Key> {
    match bytes {
        [] => None,
        [b'\n' | b'\r'] => Some(Key::Enter),
        [0x08 | 0x7f] => Some(Key::Backspace),
        [0x1b] => Some(Key::Escape),
        [b'\t'] => Some(Key::Tab),
        [c] if c.is_ascii_graphic() || *c == b' ' => Some(Key::Char(*c as char)),
        // The terminal's sequences for the keys that move (ime-3): each
        // a key that is no text, which commits what is composed and then
        // goes to the window as it came (`Outcome::CommitAndPass`).
        [0x1b, b'[' | b'O', b'A'] => Some(Key::Up),
        [0x1b, b'[' | b'O', b'B'] => Some(Key::Down),
        [0x1b, b'[' | b'O', b'C'] => Some(Key::Right),
        [0x1b, b'[' | b'O', b'D'] => Some(Key::Left),
        [0x1b, b'[' | b'O', b'H'] | [0x1b, b'[', b'1' | b'7', b'~'] => Some(Key::Home),
        [0x1b, b'[' | b'O', b'F'] | [0x1b, b'[', b'4' | b'8', b'~'] => Some(Key::End),
        [0x1b, b'[', b'2', b'~'] => Some(Key::Insert),
        [0x1b, b'[', b'3', b'~'] => Some(Key::Delete),
        [0x1b, b'[', b'5', b'~'] => Some(Key::PageUp),
        [0x1b, b'[', b'6', b'~'] => Some(Key::PageDown),
        // A character of another layout (ü, é): text, as a letter is.
        _ if core::str::from_utf8(bytes).is_ok_and(|text| text.chars().count() == 1 && !text.starts_with(|c: char| c.is_control())) => {
            core::str::from_utf8(bytes).ok().and_then(|text| text.chars().next()).map(Key::Char)
        }
        // Anything else - another sequence, a control key (Ctrl+C): no
        // text, so what is composed goes first.
        _ => Some(Key::Unknown(0)),
    }
}

struct Composer {
    window: Window,
    theme: Theme,
    looks: Looks,
    ime: Ime,
    glyphs: Option<gui::glyphs::Glyphs>,
}

impl Composer {
    /// The composition on the first line, the page of candidates on the
    /// second, numbered as the keys that choose them.
    fn draw(&mut self) {
        let theme = self.theme;
        let format = self.window.format();
        let bounds = Rect::new(0, 0, WIDTH, HEIGHT);
        let mut line = String::new();
        let mut out = [Candidate { text: "", letters: 0 }; CANDIDATES_MAX];
        let shown = self.ime.shown(&mut out);
        for (n, candidate) in shown.iter().enumerate() {
            let _ = write!(line, "{}.{} ", n + 1, candidate.text);
        }
        let composition = self.ime.composition();
        // Devanagari has no candidates: what the letters stand for, and
        // what each key commits (shaped by the toolkit's text, K117).
        if self.ime.method() == Method::Devanagari && !composition.is_empty() {
            let _ = write!(line, "space: {}   Enter: {composition}", self.ime.preview());
        }
        // Hangul (ime-3): the syllable being typed is the composition,
        // shown as Hangul, not as the keys that made it.
        let hangul = self.ime.method() == Method::Hangul;
        if hangul && !composition.is_empty() {
            let _ = write!(line, "space or Enter: {}", self.ime.preview());
        }
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        let cells = (WIDTH / ((gui::toolkit::GLYPH_WIDTH + 1) * TEXT_SCALE)) as usize;
        let first = if composition.is_empty() {
            self.ime.method().name()
        } else if hangul {
            self.ime.preview()
        } else {
            composition
        };
        gui::widgets::text_line(&mut surface, 8, 8, first, cells, theme.text, &mut self.glyphs, &format);
        gui::widgets::text_line(&mut surface, 8, 36, &line, cells, theme.text, &mut self.glyphs, &format);
        self.window.damage(bounds);
    }

    fn commit(&self, text: &[u8]) {
        if !text.is_empty() {
            self.window.commit(text);
        }
    }
}

fn main() -> i64 {
    let method = match taaj::arguments().first().map(String::as_str) {
        None => Method::Pinyin,
        Some(name) => match Method::from_name(name.as_bytes()) {
            Some(method) => method,
            None => {
                eprintln!("ime: no input method \"{name}\" (there are: pinyin, devanagari, hangul)");
                return 1;
            }
        },
    };
    let window = match Window::open(b"ime", WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("ime: no window: {}", error.describe());
            return 1;
        }
    };
    // The disk's fonts: the characters it offers are in them.
    let glyphs = match taaj::file_service() {
        Some(files) => taaj::fonts::toolkit_glyphs(&files, "ime"),
        None => gui::glyphs::Glyphs::new(TEXT_SCALE as usize),
    };
    let theme = Theme::new(window.format());
    let mut ime = Composer { window, theme, looks: Looks::default(), ime: Ime::new(method), glyphs };
    ime.window.input_method();
    ime.draw();
    log!("{} in window {}: Ctrl+Space to turn it on", method.name(), ime.window.id());
    let mut buffer = [0u8; MESSAGE];
    let mut on = false;
    loop {
        let event = match ime.window.event(&mut buffer) {
            Ok(event) => event,
            Err(_) => {
                log!("the window server is gone");
                return 2;
            }
        };
        match event {
            // Off, nothing is composed: a key that reaches it anyway is
            // given back as it came (ime-1's bug 3).
            Event::Key(bytes) if !on => ime.commit(bytes),
            Event::Key(bytes) => {
                let outcome = match method_key(bytes) {
                    Some(key) => ime.ime.key(key),
                    None => Outcome::Pass,
                };
                match outcome {
                    Outcome::Pass => ime.commit(bytes),
                    Outcome::Shown | Outcome::Closed => ime.draw(),
                    Outcome::Commit { .. } => {
                        let committed = ime.ime.committed();
                        log!("committed \"{}\"", core::str::from_utf8(committed).unwrap_or("?"));
                        ime.commit(committed);
                        ime.draw();
                    }
                    // What was composed, then the key itself (ime-3): in
                    // this order on one channel, so the window gets them
                    // so.
                    Outcome::CommitAndPass => {
                        let committed = ime.ime.committed();
                        log!("committed \"{}\" before a key that is no text", core::str::from_utf8(committed).unwrap_or("?"));
                        ime.commit(committed);
                        ime.commit(bytes);
                        ime.draw();
                    }
                }
            }
            Event::InputMethod(now) => {
                on = now;
                // Off with letters composed: given up, as Escape would
                // give them up - but a Hangul syllable is committed, as
                // Korean input methods do (it is text already typed).
                if !on && !ime.ime.composition().is_empty() {
                    if ime.ime.method() == Method::Hangul {
                        if let Outcome::Commit { .. } = ime.ime.key(Key::Enter) {
                            let committed = ime.ime.committed();
                            ime.commit(committed);
                        }
                    } else {
                        ime.ime.key(Key::Escape);
                    }
                    ime.draw();
                }
                log!("{}", if on { "on" } else { "off" });
            }
            Event::Close => {
                log!("closed");
                return 0;
            }
            Event::Contrast(on) | Event::Light(on) => {
                if matches!(event, Event::Contrast(_)) {
                    ime.looks.contrast = on;
                } else {
                    ime.looks.light = on;
                }
                ime.theme = Theme::of(ime.window.format(), ime.looks);
                ime.draw();
            }
            Event::Resize { .. } | Event::Pointer { .. } | Event::Wheel { .. } | Event::KeyCode { .. } | Event::Focus(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Reader(_) | Event::Opened { .. } | Event::Refused(_) | Event::Launch(_) | Event::Speak(_) => {}
        }
    }
}
