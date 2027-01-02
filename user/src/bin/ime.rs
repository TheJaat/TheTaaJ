//! ime (K234): an input method - Chinese typed as pinyin, its letters
//! turned into characters; or (ime-2) Devanagari typed as ITRANS spells
//! it, `ime devanagari &` (or `ime hindi`), the letters turned into
//! Devanagari as they are typed; or (ime-3) Korean on the two-set
//! layout, `ime hangul &` (or `ime korean`), each key a jamo, the
//! syllables committed as they are finished; or (ime-4) Japanese kana
//! typed in romaji, `ime kana &` (or `ime japanese`), committed in
//! hiragana, or katakana with F7 or Ctrl+K, or a word's kanji by its
//! digit when the dictionary has it (ime-6); or (k234-scripts-1)
//! Gujarati by Devanagari's spelling, `ime gujarati &`; or (k234-ime-2)
//! the other Indian scripts by the same spelling with each one's own
//! rules, `ime bengali &`, `punjabi`, `tamil`, `telugu`, `kannada`,
//! `malayalam`, and (k234-k232-rest-1) `oriya` (or `odia`). With the
//! word dictionary on the disk (k234-k232-rest-1, IPAdic's), kana cuts
//! a whole sentence into phrases: the digits choose the first phrase's
//! words, space commits the sentence converted. Several at once (ime-5):
//! `ime hangul kana &` holds both, the first in use, and F8 turns to the
//! next - what is being composed committed first, so nothing typed is
//! lost. `ime pinyin &` starts it: its window tells the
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
use input::ime::{Candidate, Ime, Method, Methods, Outcome, CANDIDATES_MAX, NEXT_METHOD};
use input::Key;
use taaj::window::{Window, MESSAGE};
use taaj::eprintln;

taaj::program!(main);

const WIDTH: u32 = 460;
const HEIGHT: u32 = 64;
/// The big dictionary (k234-2; tools/put-fonts.sh puts it there).
const DICTIONARY: &str = "fonts/ime/unihan.imedict";
/// The most of it read (the file is 90 KB).
const DICTIONARY_MAX: usize = 1 << 20;
/// The kana method's word dictionary (k234-k232-rest-1, IPAdic's;
/// tools/put-fonts.sh puts it there).
const WORDS: &str = "fonts/ime/ipadic.imewords";
/// The most of it read (the file is 6.1 MiB).
const WORDS_MAX: usize = 8 << 20;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = String::new();
        let _ = write!(line, "[ime] ");
        let _ = write!(line, $($arg)*);
        line.push('\n');
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// A text file of the disk read whole, at most `max` bytes (MaK-WSL's
/// 302: the program's memory is never decided by a file's size, even a
/// system file's - a damaged or replaced one would take the heap at the
/// first key), leaked to be `'static`; None, said with `otherwise`, if
/// it is missing, too long or not UTF-8.
fn read_text(files: &taaj::files::Files, path: &str, max: usize, otherwise: &str) -> Option<&'static str> {
    // Its size asked first, so the bytes are one allocation of that
    // size, kept as they are - not a vector doubling as it fills and
    // then copied to fit (twice the file at its peak: 14 MB for the
    // kana method's words). A file that grows while read is still cut
    // at `max`.
    let size = match files.stat(path) {
        Ok((_, size)) => size,
        Err(error) => {
            log!("no {path} ({}): {otherwise}", error.describe());
            return None;
        }
    };
    if size > max as u64 {
        log!("{path} is longer than {} KiB: {otherwise}", max / 1024);
        return None;
    }
    let mut bytes = alloc::vec::Vec::with_capacity(size as usize);
    let mut too_long = false;
    let read = files.read(path, |piece| {
        if too_long || bytes.len() + piece.len() > max {
            too_long = true;
            bytes = alloc::vec::Vec::new();
            return;
        }
        bytes.extend_from_slice(piece);
    });
    if let Err(error) = read {
        log!("no {path} ({}): {otherwise}", error.describe());
        return None;
    }
    if too_long {
        log!("{path} is longer than {} KiB: {otherwise}", max / 1024);
        return None;
    }
    let Ok(text) = String::from_utf8(bytes) else {
        log!("{path} is not UTF-8: {otherwise}");
        return None;
    };
    Some(text.leak())
}

struct Composer {
    window: Window,
    theme: Theme,
    looks: Looks,
    ime: Ime,
    /// The methods held, F8's order (ime-5).
    methods: Methods,
    glyphs: Option<gui::glyphs::Glyphs>,
    /// The big dictionary (k234-2) has been looked for: read once, at
    /// the first key while on - never on the way of a key after.
    looked_for_dictionary: bool,
    /// The kana method's words looked for (k234-k232-rest-1): at the
    /// first key the kana method takes, not before - a program holding
    /// Korean and kana that is never turned to kana never reads them.
    looked_for_words: bool,
}

impl Composer {
    /// The composition on the first line, the page of candidates on the
    /// second, numbered as the keys that choose them.
    fn draw(&mut self) {
        let theme = self.theme;
        let format = self.window.format();
        let bounds = Rect::new(0, 0, WIDTH, HEIGHT);
        let mut line = String::new();
        let mut out = [Candidate::EMPTY; CANDIDATES_MAX];
        let shown = self.ime.shown(&mut out);
        for (n, candidate) in shown.iter().enumerate() {
            let _ = write!(line, "{}.{} ", n + 1, candidate.text());
        }
        let composition = self.ime.composition();
        // Devanagari and Gujarati have no candidates: what the letters
        // stand for, and what each key commits (shaped by the toolkit's
        // text, K117).
        if self.ime.method().is_indic() && !composition.is_empty() {
            let _ = write!(line, "space: {}   Enter: {composition}", self.ime.preview());
        }
        // Hangul (ime-3): the syllable being typed is the composition,
        // shown as Hangul, not as the keys that made it.
        let hangul = self.ime.method() == Method::Hangul;
        if hangul && !composition.is_empty() {
            let _ = write!(line, "space or Enter: {}", self.ime.preview());
            // The hanja (k234-2): offered, or to be asked for.
            if self.ime.hanja() {
                let _ = write!(line, "   Esc: back");
            } else if self.ime.hanja_known() {
                let _ = write!(line, "   F9: hanja");
            }
        }
        // Kana (ime-4): the kana as typed above, and what commits them.
        let kana = self.ime.method() == Method::Kana;
        if kana && !composition.is_empty() {
            // With kanji offered (ime-6), their digits come first and the
            // line is shorter: what space commits, the kana.
            // With the word dictionary (k234-k232-rest-1), the digits
            // are the first phrase's, and space commits the sentence
            // converted: shown with that phrase in brackets.
            if let Some((converted, first)) = self.ime.conversion() {
                let _ = write!(line, " space: [{}]{}", &converted[..first], &converted[first..]);
            } else if shown.is_empty() {
                let _ = write!(line, "space or Enter: {}   F7 or Ctrl+K: katakana", self.ime.preview());
            } else {
                let _ = write!(line, " space: {}", self.ime.preview());
            }
        }
        // Nothing composed, several methods held (ime-5): which F8 turns
        // through, the one in use first.
        if composition.is_empty() && self.methods.several() {
            let _ = write!(line, "F8: next of");
            for method in self.methods.all() {
                let _ = write!(line, " {}", method.name());
            }
        }
        let mut surface = self.window.surface();
        surface.fill(bounds, theme.panel);
        let cells = (WIDTH / ((gui::toolkit::GLYPH_WIDTH + 1) * TEXT_SCALE)) as usize;
        let first = if composition.is_empty() {
            self.ime.method().name()
        } else if hangul || kana {
            self.ime.preview()
        } else {
            composition
        };
        gui::widgets::text_line(&mut surface, 8, 8, first, cells, theme.text, &mut self.glyphs, &format);
        gui::widgets::text_line(&mut surface, 8, 36, &line, cells, theme.text, &mut self.glyphs, &format);
        self.window.damage(bounds);
    }

    /// The big dictionary read from the disk (k234-2), once: given to
    /// the method for as long as the program runs (so leaked, to be
    /// `'static` as candidates are). Without it, the built-in tables.
    fn look_for_dictionary(&mut self) {
        if self.looked_for_dictionary {
            return;
        }
        self.looked_for_dictionary = true;
        let Some(files) = taaj::file_service() else { return };
        if let Some(text) = read_text(&files, DICTIONARY, DICTIONARY_MAX, "the built-in tables only") {
            match imedict::Dictionary::parse(text) {
                Ok(dictionary) => {
                    let count = |name| dictionary.section(name).map_or(0, |s| s.len());
                    log!("dictionary: {} pinyin, {} kana, {} hangul readings", count(imedict::PINYIN), count(imedict::KANA), count(imedict::HANGUL));
                    self.ime.set_dictionary(alloc::boxed::Box::leak(alloc::boxed::Box::new(dictionary)));
                }
                Err(error) => log!("{DICTIONARY} refused ({error:?}): the built-in tables only"),
            }
        }
    }

    /// The kana method's word dictionary (k234-k232-rest-1), once, at
    /// the first key the kana method takes: without it, kana converts a
    /// word at a time.
    fn look_for_words(&mut self) {
        if self.looked_for_words {
            return;
        }
        self.looked_for_words = true;
        let Some(files) = taaj::file_service() else { return };
        if let Some(text) = read_text(&files, WORDS, WORDS_MAX, "kana converts a word at a time") {
            match imedict::words::Words::parse(text) {
                Ok(words) => {
                    log!("words: {} readings", words.len());
                    self.ime.set_words(alloc::boxed::Box::leak(alloc::boxed::Box::new(words)));
                }
                Err(error) => log!("{WORDS} refused ({error:?}): kana converts a word at a time"),
            }
        }
    }

    fn commit(&self, text: &[u8]) {
        if !text.is_empty() {
            self.window.commit(text);
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let methods = match Methods::from_names(arguments.iter().map(|name| name.as_bytes())) {
        Ok(methods) => methods,
        Err(name) => {
            eprintln!("ime: no input method \"{}\" (there are: pinyin, devanagari, hangul, kana, gujarati, bengali, gurmukhi, tamil, telugu, kannada, malayalam, oriya)", core::str::from_utf8(name).unwrap_or("?"));
            return 1;
        }
    };
    let method = methods.current();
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
    let mut ime = Composer { window, theme, looks: Looks::default(), ime: Ime::new(method), methods, glyphs, looked_for_dictionary: false, looked_for_words: false };
    ime.window.input_method();
    ime.draw();
    if methods.several() {
        let mut then = String::new();
        for other in &methods.all()[1..] {
            let _ = write!(then, " {}", other.name());
        }
        log!("{} in window {}: Ctrl+Space to turn it on, F8 for{then}", method.name(), ime.window.id());
    } else {
        log!("{} in window {}: Ctrl+Space to turn it on", method.name(), ime.window.id());
    }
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
            // F8 with several methods held (ime-5): the next one, what
            // was composed committed first. Never passed to the window.
            Event::Key(bytes) if ime.methods.several() && input::ime::key_of(bytes) == Some(NEXT_METHOD) => {
                let to = ime.methods.next();
                if let Outcome::Commit { .. } = ime.ime.switch(to) {
                    let committed = ime.ime.committed();
                    log!("committed \"{}\" before turning to {}", core::str::from_utf8(committed).unwrap_or("?"), to.name());
                    ime.commit(committed);
                }
                log!("{} now", to.name());
                ime.draw();
            }
            Event::Key(bytes) => {
                if !ime.ime.method().is_indic() {
                    ime.look_for_dictionary();
                }
                if ime.ime.method() == Method::Kana {
                    ime.look_for_words();
                }
                let outcome = match input::ime::key_of(bytes) {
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
                // give them up - but Hangul and kana are committed, as
                // Korean and Japanese input methods do (they are text
                // already shown as typed).
                if !on && !ime.ime.composition().is_empty() {
                    if matches!(ime.ime.method(), Method::Hangul | Method::Kana) {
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
            // Subpixel text (K231, m8-small-1): the candidates drawn the
            // new way.
            Event::Subpixel(way) => {
                if let Some(glyphs) = ime.glyphs.as_mut() {
                    glyphs.set_render(way.render(glyphs.render()));
                }
                ime.draw();
            }
            // A display started again (desktop-19): drawn again.
            Event::Redraw => ime.draw(),
            Event::Resize { .. } | Event::Pointer { .. } | Event::Wheel { .. } | Event::KeyCode { .. } | Event::Focus(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Reader(_) | Event::Opened { .. } | Event::Refused(_) | Event::Launch(_) | Event::Speak(_) | Event::SpeakAfter(_) | Event::Chosen { .. } | Event::Shown { .. } | Event::Buffered(_) | Event::Scale(_) | Event::Dropped { .. } | Event::Fullscreen(_) | Event::PopupDone(_) | Event::Placed { .. } | Event::Accent(_) | Event::ReduceMotion(_) => {}
        }
    }
}
