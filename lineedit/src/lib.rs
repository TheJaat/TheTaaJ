//! The shell's line editor (J83): the line being typed at the prompt,
//! edited where the cursor is, with the lines typed before (history),
//! a search back through them (Ctrl+R) and the end of a word filled in
//! (Tab).
//!
//! Until J83 the terminal's line discipline edited the line (input's
//! `discipline.rs`): characters added at the end, Backspace and Ctrl+U,
//! nothing else - the arrows did nothing. Now, while the shell waits at
//! its prompt, it asks the terminal for every key as it comes (raw,
//! without echo; Ctrl+C still the terminal's) and edits here; while a
//! command runs the terminal is as it was, for the programs.
//!
//! The keys (as the keyboard drivers send them: characters in UTF-8,
//! control codes, ESC [ sequences):
//!
//!   Left, Right, Ctrl+B, Ctrl+F       a character back, forward
//!   Ctrl+Left, Ctrl+Right,            a word back (to its start),
//!   Alt+B, Alt+F                      forward (to its end); a word is
//!                                     letters and digits, as in bash -
//!                                     /usr/bin/file.txt is four
//!   Home, End, Ctrl+A, Ctrl+E         the start, the end of the line
//!   Backspace; Delete, Ctrl+D         the character before; under the
//!                                     cursor (Ctrl+D on an empty line:
//!                                     nothing, as before)
//!   Ctrl+U, Ctrl+K, Ctrl+W            all before the cursor; all after
//!                                     it; the word before it
//!   Up, Down, Ctrl+P, Ctrl+N          the line before, after, in the
//!                                     history; Down past the newest is
//!                                     the line that was being typed
//!   Ctrl+R                            search back: the newest line with
//!                                     what is typed in it; Ctrl+R again,
//!                                     the one before; Enter runs it; any
//!                                     other key takes it to edit; Ctrl+G
//!                                     puts back the line before the search
//!   Tab                               the shell is asked for the words
//!                                     that could go here (`Step::Complete`)
//!   Enter                             the line is done
//!
//! What it shows uses only what every terminal here understands:
//! characters, a space, and Backspace (0x08) - one cell back. Neither
//! `term`'s screen nor the console has cursor movement by escape
//! sequences, and Backspace does not go back up past the start of a row.
//! So a line that does not fit on one row (the prompt and the line) is
//! edited at its end only, and anything that would have to move back
//! over a row's start is shown again on a new row instead: right, if
//! not as tidy. How wide the row is, the shell asks the terminal.
//!
//! Pure logic - bytes in, bytes to show out - so it is tested on the
//! host.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// The longest line, in bytes - the shell's LINE_MAX, as the line
/// discipline's: keys past it are not taken.
pub const LINE_MAX: usize = 256;

/// The most lines kept in the history: the oldest go first.
pub const HISTORY_MAX: usize = 500;

/// How many names a double Tab lists at most; past that, how many more.
pub const LIST_MAX: usize = 100;

const BACKSPACE: u8 = 0x08;

/// What a piece of keys came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// More keys, please.
    Going,
    /// Enter: the line, done. Shown, with the new line after it.
    Line(String),
    /// Tab: the shell is to find what could go in place of `word()`,
    /// and give it to `complete`.
    Complete,
}

/// A key, from the bytes the terminal sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    /// Ctrl and a letter ('a' for Ctrl+A).
    Control(u8),
    Up,
    Down,
    Left,
    Right,
    /// Ctrl+Left or Alt+B (ESC [ 1 ; 5 D, ESC b).
    WordLeft,
    /// Ctrl+Right or Alt+F (ESC [ 1 ; 5 C, ESC f).
    WordRight,
    Home,
    End,
    Delete,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    /// After ESC.
    Escape,
    /// After ESC [, with the number so far, and the modifier's after a
    /// ';' (ESC [ 1 ; 5 C: 5, Ctrl - xterm's 1 + 1 Shift + 2 Alt + 4 Ctrl).
    Csi(u8, Option<u8>),
    /// After ESC O (Home, End and the arrows from some terminals).
    Ss3,
}

/// Bytes to keys, a byte at a time: nothing promises that a key's bytes
/// come in one piece (the serial port's come one by one).
#[derive(Default)]
struct Decoder {
    state: State,
    utf8: [u8; 4],
    have: usize,
    need: usize,
    /// The last byte was a carriage return: a line feed right after it
    /// is the same Enter.
    after_cr: bool,
}

impl Decoder {
    fn feed(&mut self, byte: u8) -> Option<Key> {
        let after_cr = core::mem::take(&mut self.after_cr);
        match self.state {
            State::Ground => {}
            State::Escape => {
                self.state = State::Ground;
                match byte {
                    b'[' => {
                        self.state = State::Csi(0, None);
                        return None;
                    }
                    b'O' => {
                        self.state = State::Ss3;
                        return None;
                    }
                    // Alt+B, Alt+F: the keyboard sends Alt + a letter as
                    // ESC and the letter.
                    b'b' => return Some(Key::WordLeft),
                    b'f' => return Some(Key::WordRight),
                    // ESC alone (the Escape key) means nothing here; the
                    // byte after it is a key of its own.
                    _ => {}
                }
            }
            State::Csi(number, modifier) => {
                let more = |n: u8| n.saturating_mul(10).saturating_add(byte - b'0');
                if byte.is_ascii_digit() {
                    self.state = match modifier {
                        Some(m) => State::Csi(number, Some(more(m))),
                        None => State::Csi(more(number), None),
                    };
                    return None;
                }
                if byte == b';' {
                    // The modifier follows (ESC [ 1 ; 5 C).
                    self.state = State::Csi(number, Some(0));
                    return None;
                }
                self.state = State::Ground;
                // Ctrl or Alt with an arrow: a word. With other keys (and
                // Shift alone) the key is what counts.
                let word = modifier.is_some_and(|m| m.saturating_sub(1) & 6 != 0);
                return match (byte, number) {
                    (b'A', _) => Some(Key::Up),
                    (b'B', _) => Some(Key::Down),
                    (b'C', _) if word => Some(Key::WordRight),
                    (b'D', _) if word => Some(Key::WordLeft),
                    (b'C', _) => Some(Key::Right),
                    (b'D', _) => Some(Key::Left),
                    (b'H', _) | (b'~', 1 | 7) => Some(Key::Home),
                    (b'F', _) | (b'~', 4 | 8) => Some(Key::End),
                    (b'~', 3) => Some(Key::Delete),
                    // F-keys, Insert, Page Up and Down: nothing here. A
                    // byte that ends no sequence ends this one, unseen.
                    _ => None,
                };
            }
            State::Ss3 => {
                self.state = State::Ground;
                return match byte {
                    b'A' => Some(Key::Up),
                    b'B' => Some(Key::Down),
                    b'C' => Some(Key::Right),
                    b'D' => Some(Key::Left),
                    b'H' => Some(Key::Home),
                    b'F' => Some(Key::End),
                    _ => None,
                };
            }
        }
        if self.need > 0 {
            if byte & 0xC0 == 0x80 {
                self.utf8[self.have] = byte;
                self.have += 1;
                if self.have < self.need {
                    return None;
                }
                self.need = 0;
                return core::str::from_utf8(&self.utf8[..self.have]).ok().and_then(|s| s.chars().next()).map(Key::Char);
            }
            // Cut short: what came of it is dropped, and this byte is a
            // key of its own.
            self.need = 0;
        }
        match byte {
            b'\r' => {
                self.after_cr = true;
                Some(Key::Enter)
            }
            b'\n' if after_cr => None,
            b'\n' => Some(Key::Enter),
            BACKSPACE | 0x7F => Some(Key::Backspace),
            b'\t' => Some(Key::Tab),
            0x1B => {
                self.state = State::Escape;
                None
            }
            1..=26 => Some(Key::Control(b'a' + byte - 1)),
            0x20..=0x7E => Some(Key::Char(byte as char)),
            0xC2..=0xF4 => {
                self.utf8[0] = byte;
                self.have = 1;
                self.need = match byte {
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    _ => 4,
                };
                None
            }
            // NUL, the other control codes, bytes that start nothing.
            _ => None,
        }
    }
}

/// Ctrl+R's state: what is looked for, and the history line found.
struct Search {
    query: Vec<char>,
    found: Option<usize>,
    /// The line as it was before the search, for Ctrl+G.
    before: Vec<char>,
    before_cursor: usize,
}

/// One terminal's line editor: the line, the history, and what is on
/// the screen after the prompt.
pub struct Editor {
    line: Vec<char>,
    cursor: usize,
    /// What is on the screen after the prompt, and where the cursor is
    /// in it - so that a change is shown by rewriting only what differs.
    shown: Vec<char>,
    shown_cursor: usize,
    prompt: String,
    prompt_cells: usize,
    columns: usize,
    history: Vec<String>,
    /// Up and Down: the history line shown, and the line that was being
    /// typed before the first Up.
    browsing: Option<usize>,
    draft: Vec<char>,
    search: Option<Search>,
    decoder: Decoder,
    /// Tabs in a row: the second with nothing to add lists the names.
    tabs: u32,
    /// The lines typed here since the history was last saved: what is
    /// added to the file - which another terminal's shell may have
    /// added to meanwhile.
    typed: Vec<String>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

/// A character's cells on the screen: 1, 2 for a wide one, 0 for a mark
/// that sits on the letter before it.
fn cells(c: char) -> usize {
    script::cells(c)
}

fn cells_of(text: &[char]) -> usize {
    text.iter().map(|&c| cells(c)).sum()
}

fn bytes_of(text: &[char]) -> usize {
    text.iter().map(|c| c.len_utf8()).sum()
}

fn push_chars(out: &mut Vec<u8>, text: &[char]) {
    let mut buffer = [0u8; 4];
    for &c in text {
        out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    }
}

/// Is `c` part of a word, for Ctrl+Left and Right, Alt+B and F: letters
/// and digits, as bash's (readline's) - so a path or a name with dots
/// is several words, and the cursor stops inside it. (Ctrl+W, which
/// takes a word away, goes back to a blank, as bash's does.)
fn in_word(c: char) -> bool {
    c.is_alphanumeric()
}

/// Is `c` where a word ends, for Ctrl+W and Tab: blanks, and the
/// language's operators.
fn separates(c: char) -> bool {
    matches!(c, ' ' | '\t' | ';' | '|' | '&' | '<' | '>' | '(' | ')')
}

impl Editor {
    pub fn new() -> Editor {
        Editor {
            line: Vec::new(),
            cursor: 0,
            shown: Vec::new(),
            shown_cursor: 0,
            prompt: String::new(),
            prompt_cells: 0,
            columns: 80,
            history: Vec::new(),
            browsing: None,
            draft: Vec::new(),
            search: None,
            decoder: Decoder::default(),
            tabs: 0,
            typed: Vec::new(),
        }
    }

    /// A new line: the prompt has just been shown (`prompt`), on a row
    /// of `columns` cells (0: not known - taken as 80).
    pub fn begin(&mut self, prompt: &str, columns: usize) {
        self.line.clear();
        self.cursor = 0;
        self.shown.clear();
        self.shown_cursor = 0;
        self.prompt = String::from(prompt);
        self.prompt_cells = prompt.chars().map(cells).sum();
        self.columns = if columns == 0 { 80 } else { columns };
        self.browsing = None;
        self.draft.clear();
        self.search = None;
        self.tabs = 0;
    }

    /// Ctrl+C (the terminal's, and the shell has shown "^C"): the line
    /// is dropped. A half-read key with it.
    pub fn cancel(&mut self) {
        self.line.clear();
        self.cursor = 0;
        self.search = None;
        self.browsing = None;
        self.decoder = Decoder::default();
    }

    /// The line typed so far (the cursor anywhere in it), taken: for a
    /// whole line that arrives as one piece - the panel's menu asking
    /// for a program - which is run with it.
    pub fn take_line(&mut self) -> String {
        let text = self.line.iter().collect();
        self.cancel();
        text
    }

    /// The history, oldest first.
    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Lines for the history (the file it is kept in): each line of
    /// `text`, oldest first, after those there are. Lines that could not
    /// have been typed - too long, control codes - are left out.
    pub fn load_history(&mut self, text: &str) {
        for line in text.lines() {
            if !line.trim().is_empty() && line.len() <= LINE_MAX && !line.chars().any(|c| c.is_control()) {
                self.remember(line);
            }
        }
    }

    /// The history as the file keeps it: a line each, oldest first.
    pub fn history_text(&self) -> String {
        let mut text = String::new();
        for line in &self.history {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    /// What to keep in the history file, which says `file` now: its
    /// lines, then those typed here since the last save - the newest
    /// HISTORY_MAX of them. Once written, `saved`.
    pub fn to_save(&self, file: &str) -> String {
        let mut all = Editor::new();
        all.load_history(file);
        for line in &self.typed {
            all.remember(line);
        }
        all.history_text()
    }

    /// The history file has the lines typed so far.
    pub fn saved(&mut self) {
        self.typed.clear();
    }

    fn remember(&mut self, line: &str) {
        if line.trim().is_empty() || self.history.last().is_some_and(|last| last == line) {
            return;
        }
        if self.history.len() == HISTORY_MAX {
            self.history.remove(0);
        }
        self.history.push(String::from(line));
    }

    /// Keys, as the terminal sent them. What to show goes to `out`. Stops
    /// after a key that needs the shell (Enter, Tab): the step, and how
    /// many bytes were taken - the rest are for after it.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> (Step, usize) {
        for (at, &byte) in bytes.iter().enumerate() {
            let Some(key) = self.decoder.feed(byte) else { continue };
            match self.key(key, out) {
                Step::Going => {}
                step => {
                    // "\r\n" is one Enter: its "\n" is taken with it, not
                    // left for after the line has run.
                    if self.decoder.after_cr && bytes.get(at + 1) == Some(&b'\n') {
                        self.decoder.after_cr = false;
                        return (step, at + 2);
                    }
                    return (step, at + 1);
                }
            }
        }
        (Step::Going, bytes.len())
    }

    fn key(&mut self, key: Key, out: &mut Vec<u8>) -> Step {
        if key == Key::Tab {
            self.tabs += 1;
        } else {
            self.tabs = 0;
        }
        if self.search.is_some() {
            match self.search_key(key, out) {
                Some(step) => return step,
                // The search is over, the line found taken to edit: the
                // key is for it.
                None => {}
            }
        }
        match key {
            Key::Enter => {
                let text: String = self.line.iter().collect();
                // The cursor to the end, then the new row.
                let all = self.line.clone();
                self.show(&all, all.len(), out);
                out.push(b'\n');
                if !text.trim().is_empty() && self.history.last() != Some(&text) {
                    if self.typed.len() == HISTORY_MAX {
                        self.typed.remove(0);
                    }
                    self.typed.push(text.clone());
                }
                self.remember(&text);
                self.line.clear();
                self.cursor = 0;
                self.shown.clear();
                self.shown_cursor = 0;
                self.browsing = None;
                return Step::Line(text);
            }
            // The shell finds the words, and gives them to `complete`.
            Key::Tab => return Step::Complete,
            Key::Char(c) => {
                if bytes_of(&self.line) + c.len_utf8() <= LINE_MAX && !c.is_control() {
                    self.line.insert(self.cursor, c);
                    self.cursor += 1;
                }
            }
            Key::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.line.remove(self.cursor);
                }
            }
            Key::Delete => {
                if self.cursor < self.line.len() {
                    self.line.remove(self.cursor);
                }
            }
            Key::Control(b'd') => {
                // On an empty line Ctrl+D is the end of input, which the
                // shell at the keyboard has no use for: nothing, as before.
                if self.cursor < self.line.len() {
                    self.line.remove(self.cursor);
                }
            }
            Key::Left | Key::Control(b'b') => self.cursor = self.cursor.saturating_sub(1),
            Key::Right | Key::Control(b'f') => self.cursor = (self.cursor + 1).min(self.line.len()),
            Key::WordLeft => {
                // Back over what is not a word, then over the word: to
                // its start (readline's backward-word).
                while self.cursor > 0 && !in_word(self.line[self.cursor - 1]) {
                    self.cursor -= 1;
                }
                while self.cursor > 0 && in_word(self.line[self.cursor - 1]) {
                    self.cursor -= 1;
                }
            }
            Key::WordRight => {
                // Over what is not a word, then over the word: to its end
                // (readline's forward-word).
                while self.cursor < self.line.len() && !in_word(self.line[self.cursor]) {
                    self.cursor += 1;
                }
                while self.cursor < self.line.len() && in_word(self.line[self.cursor]) {
                    self.cursor += 1;
                }
            }
            Key::Home | Key::Control(b'a') => self.cursor = 0,
            Key::End | Key::Control(b'e') => self.cursor = self.line.len(),
            Key::Control(b'u') => {
                self.line.drain(..self.cursor);
                self.cursor = 0;
            }
            Key::Control(b'k') => self.line.truncate(self.cursor),
            Key::Control(b'w') => {
                let mut start = self.cursor;
                while start > 0 && self.line[start - 1] == ' ' {
                    start -= 1;
                }
                while start > 0 && self.line[start - 1] != ' ' {
                    start -= 1;
                }
                self.line.drain(start..self.cursor);
                self.cursor = start;
            }
            Key::Up | Key::Control(b'p') => self.older(),
            Key::Down | Key::Control(b'n') => self.newer(),
            Key::Control(b'r') => {
                self.search = Some(Search { query: Vec::new(), found: None, before: self.line.clone(), before_cursor: self.cursor });
                self.show_search(out);
                return Step::Going;
            }
            // Other control keys: nothing.
            Key::Control(_) => {}
        }
        // A line that does not fit on its row is edited at its end: the
        // cursor cannot be shown anywhere else.
        if !self.fits(&self.line) {
            self.cursor = self.line.len();
        }
        let line = self.line.clone();
        self.show(&line, self.cursor, out);
        Step::Going
    }

    fn older(&mut self) {
        let at = match self.browsing {
            None if self.history.is_empty() => return,
            None => {
                self.draft = self.line.clone();
                self.history.len() - 1
            }
            Some(0) => return,
            Some(at) => at - 1,
        };
        self.browsing = Some(at);
        self.line = self.history[at].chars().collect();
        self.cursor = self.line.len();
    }

    fn newer(&mut self) {
        let Some(at) = self.browsing else { return };
        if at + 1 < self.history.len() {
            self.browsing = Some(at + 1);
            self.line = self.history[at + 1].chars().collect();
        } else {
            self.browsing = None;
            self.line = core::mem::take(&mut self.draft);
        }
        self.cursor = self.line.len();
    }

    /// A key while searching (Ctrl+R): Some - what it came to; None - the
    /// search is over and the line found is the line, to which the key
    /// goes next.
    fn search_key(&mut self, key: Key, out: &mut Vec<u8>) -> Option<Step> {
        let search = self.search.as_mut()?;
        match key {
            Key::Char(c) if !c.is_control() && search.query.len() < LINE_MAX => {
                search.query.push(c);
                let from = self.history.len();
                self.find(from);
            }
            Key::Backspace => {
                search.query.pop();
                let from = self.history.len();
                self.find(from);
            }
            Key::Control(b'r') => {
                // The one before the line found - or, when nothing is
                // found, nothing more to find.
                if let Some(found) = search.found {
                    if !self.find(found) {
                        // Stays on the one found: none older has it.
                        if let Some(search) = self.search.as_mut() {
                            search.found = Some(found);
                        }
                    }
                }
            }
            Key::Control(b'g') => {
                let search = self.search.take()?;
                self.line = search.before;
                self.cursor = search.before_cursor.min(self.line.len());
                if !self.fits(&self.line) {
                    self.cursor = self.line.len();
                }
                let line = self.line.clone();
                self.show(&line, self.cursor, out);
                return Some(Step::Going);
            }
            _ => {
                // Any other key ends the search with the line found.
                let search = self.search.take()?;
                self.line = match search.found {
                    Some(found) => self.history[found].chars().collect(),
                    None => search.before,
                };
                self.cursor = self.line.len();
                self.browsing = None;
                return None;
            }
        }
        self.show_search(out);
        Some(Step::Going)
    }

    /// Looks for the newest history line before `before` with the query
    /// in it; true if there is one (the search then holds it).
    fn find(&mut self, before: usize) -> bool {
        let Some(search) = self.search.as_mut() else { return false };
        let query: String = search.query.iter().collect();
        let found = self.history[..before.min(self.history.len())].iter().rposition(|line| line.contains(query.as_str()));
        search.found = found;
        found.is_some()
    }

    /// What a search shows in place of the line: what is looked for, and
    /// what was found - "(search) ls: ls docs".
    fn show_search(&mut self, out: &mut Vec<u8>) {
        let Some(search) = &self.search else { return };
        let mut text: Vec<char> = "(search) ".chars().collect();
        text.extend_from_slice(&search.query);
        match search.found {
            Some(found) => {
                text.extend(": ".chars());
                text.extend(self.history[found].chars());
            }
            None if search.query.is_empty() => {}
            None => text.extend(" - none".chars()),
        }
        let end = text.len();
        self.show(&text, end, out);
    }

    /// Whether the prompt and `text`, and the cursor after it, fit on one
    /// row.
    fn fits(&self, text: &[char]) -> bool {
        self.prompt_cells + cells_of(text) < self.columns
    }

    /// Shows `text` after the prompt, the cursor at `cursor` in it,
    /// where `shown` is shown now: back to where they differ, the rest
    /// written, what is left of the old blanked.
    fn show(&mut self, text: &[char], cursor: usize, out: &mut Vec<u8>) {
        if text == self.shown.as_slice() && cursor == self.shown_cursor {
            return;
        }
        let mut same = self.shown.iter().zip(text).take_while(|(a, b)| a == b).count();
        // Not between a letter and its marks: they are drawn together.
        while same > 0 && (text.get(same).is_some_and(|&c| cells(c) == 0) || self.shown.get(same).is_some_and(|&c| cells(c) == 0)) {
            same -= 1;
        }
        let old_cells = cells_of(&self.shown);
        let new_cells = cells_of(text);
        // Going back is by Backspace, which stays on its row: only on a
        // line that fits on it - the old and the new.
        let goes_back = self.shown_cursor > same || new_cells < old_cells || cursor < text.len();
        if goes_back && !(self.fits(&self.shown) && self.fits(text)) {
            // On a row of its own, the prompt again, the whole line; the
            // cursor back to its place if that row holds it all.
            out.push(b'\n');
            out.extend_from_slice(self.prompt.as_bytes());
            push_chars(out, text);
            self.shown = text.to_vec();
            self.shown_cursor = text.len();
            if self.fits(text) {
                for _ in 0..cells_of(&text[cursor..]) {
                    out.push(BACKSPACE);
                }
                self.shown_cursor = cursor;
            }
            return;
        }
        if self.shown_cursor > same {
            for _ in 0..cells_of(&self.shown[same..self.shown_cursor]) {
                out.push(BACKSPACE);
            }
        } else {
            push_chars(out, &self.shown[self.shown_cursor..same]);
        }
        push_chars(out, &text[same..]);
        // What the old line had past the new one's end: blanked.
        let left_over = old_cells.saturating_sub(new_cells);
        for _ in 0..left_over {
            out.push(b' ');
        }
        for _ in 0..left_over + cells_of(&text[cursor..]) {
            out.push(BACKSPACE);
        }
        self.shown = text.to_vec();
        self.shown_cursor = cursor;
    }

    /// The word the cursor is at the end of, for Tab: from the blank or
    /// operator before it; and whether it is a command's name - the
    /// first word, or the first after `;`, `|`, `&` or `(`. Quotes are
    /// not looked at: a word with a quote in it is completed as typed.
    pub fn word(&self) -> (String, bool) {
        let mut start = self.cursor;
        while start > 0 && !separates(self.line[start - 1]) {
            start -= 1;
        }
        let before = self.line[..start].iter().rev().find(|&&c| c != ' ' && c != '\t');
        let first = matches!(before, None | Some(';' | '|' | '&' | '('));
        (self.line[start..self.cursor].iter().collect(), first)
    }

    /// Tab's answer: the words that could go in place of `word()` (each
    /// starting with it; a directory's ending in '/'). One: it, and a
    /// space after a whole word. Several: as much as they all start with;
    /// at a second Tab with nothing to add, they are listed under the
    /// line and the line shown again - true then.
    pub fn complete(&mut self, words: &[String], out: &mut Vec<u8>) -> bool {
        let (word, _) = self.word();
        let typed = word.chars().count();
        let words: Vec<Vec<char>> = words.iter().filter(|w| w.starts_with(word.as_str())).map(|w| w.chars().collect()).collect();
        let Some(first) = words.first() else { return false };
        let mut common = first.len();
        for other in &words[1..] {
            common = common.min(first.iter().zip(other).take_while(|(a, b)| a == b).count());
        }
        let mut adding: Vec<char> = first[typed.min(common)..common].to_vec();
        if words.len() == 1 && first.last() != Some(&'/') {
            adding.push(' ');
        }
        if !adding.is_empty() {
            if bytes_of(&self.line) + bytes_of(&adding) > LINE_MAX {
                return false;
            }
            for c in adding {
                self.line.insert(self.cursor, c);
                self.cursor += 1;
            }
            if !self.fits(&self.line) {
                self.cursor = self.line.len();
            }
            let line = self.line.clone();
            self.show(&line, self.cursor, out);
            return false;
        }
        if self.tabs < 2 || words.len() < 2 {
            return false;
        }
        // The list: after the line, then the prompt and the line again.
        let all = self.line.clone();
        self.show(&all, all.len(), out);
        out.push(b'\n');
        let mut row = 0;
        for (n, word) in words.iter().enumerate() {
            if n == LIST_MAX {
                let more = alloc::format!("(and {} more)", words.len() - LIST_MAX);
                out.extend_from_slice(more.as_bytes());
                row += 1;
                break;
            }
            let width = cells_of(word) + 2;
            if row > 0 && row + width > self.columns {
                out.push(b'\n');
                row = 0;
            }
            push_chars(out, word);
            out.extend_from_slice(b"  ");
            row += width;
        }
        if row > 0 {
            out.push(b'\n');
        }
        out.extend_from_slice(self.prompt.as_bytes());
        self.shown.clear();
        self.shown_cursor = 0;
        let line = self.line.clone();
        self.show(&line, self.cursor, out);
        self.tabs = 0;
        true
    }
}

// What was typed ahead, handed to a program that asks (cat-stall-3).
pub mod typed;

#[cfg(test)]
mod tests;
