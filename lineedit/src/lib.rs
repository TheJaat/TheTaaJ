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
//!   Alt+B, Alt+F                      forward (to its end); words as
//!                                     edit's (`script::words`): letters,
//!                                     digits and '_', and a run of
//!                                     punctuation a word of its own -
//!                                     /usr/bin/file.txt is eight stops
//!   Alt+Backspace; Ctrl+Delete, Alt+D the word before; after the cursor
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
//!                                     that could go here (`Step::Complete`):
//!                                     names, and after a program's name
//!                                     its options and arguments, `$`
//!                                     variables (`complete`, K267)
//!   Enter                             the line is done
//!
//! What it shows uses only what every terminal here understands:
//! characters, a space, and Backspace (0x08) - one cell back. The serial
//! console has no cursor movement by escape sequences (`term` has since
//! K269), and Backspace does not go back up past the start of a row.
//! So a line that does not fit on one row (the prompt and the line) is
//! edited at its end only, and anything that would have to move back
//! over a row's start is shown again on a new row instead: right, if
//! not as tidy. How wide the row is, the shell asks the terminal.
//!
//! Colours (K268), when the shell turns them on (`set_colours`): the
//! command typed green if the shell knows it, red if not; and a line
//! from the history that starts with what is typed, shown after the
//! cursor in grey - Right (or Ctrl+F) at the end of the line takes it.
//! They are SGR sequences around the characters, so only on a terminal
//! that reads them: the shell turns them on for `term`'s.
//!
//! The prompt (K266): `expand_prompt` turns PS1's escapes - \w, \u, \h,
//! \t, \$, \? and the rest - into its text; its width on the screen
//! leaves out the escape sequences in it (its colours).
//!
//! Pure logic - bytes in, bytes to show out - so it is tested on the
//! host.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod colour;
pub mod complete;
pub mod redirect;
pub mod syntax;

/// The shell's syntax check (shell-12, 14): for a line, where it first
/// goes wrong (a byte) and why, or None.
pub type Checker = alloc::boxed::Box<dyn Fn(&str) -> Option<(usize, String)>>;

use alloc::string::String;
use alloc::vec::Vec;

pub mod jobs;

/// The longest line, in bytes - the shell's LINE_MAX, as the line
/// discipline's: keys past it are not taken.
pub const LINE_MAX: usize = 256;

/// Said on a row of its own when a paste into the line was cut short
/// (term-16) - by the line's room, or by the terminal's keys kept
/// (ESC [ 202 ~) - and at the Enter that only takes it in.
pub const CUT_NOTE: &str = "[the paste was cut short: look at the line - Enter, then Enter again, runs it]";
pub const CUT_SEEN: &str = "[Enter again runs the line as shown]";

/// The most lines kept in the history: the oldest go first.
pub const HISTORY_MAX: usize = 500;

/// How many names a double Tab lists at most; past that, how many more.
pub const LIST_MAX: usize = 100;

const BACKSPACE: u8 = 0x08;

/// How a character of the line is shown (K268): its SGR colour, or none.
const PLAIN: u8 = 0;
/// A command the shell knows: green.
const KNOWN: u8 = 32;
/// A command it does not: red.
const UNKNOWN: u8 = 31;
/// The history's suggestion after the cursor: grey (bright black).
const SUGGESTED: u8 = 90;
/// A quoted string, quotes and all (shell-10): yellow.
const STRING: u8 = 33;
/// A quote not yet closed (shell-10): the quote mark itself, magenta -
/// Enter would ask for more (PS2), not run the line.
const OPEN_QUOTE: u8 = 35;
/// A word the language refuses (shell-12): on red (SGR 41), so that it
/// differs from a command that does not exist (red letters).
const ERROR: u8 = 41;
/// An argument that names a file or a directory there is (k268-paths-1,
/// as fish shows it): underlined.
const PATH: u8 = 4;

/// What a path names, as the shell found it (k268-paths-1): the
/// command or argument's colour. The editor does not look - it has no
/// file service; the shell answers `paths_wanted` with `set_paths`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathKind {
    Missing,
    File,
    Directory,
}

/// The most paths asked for in one `paths_wanted` (k268-paths-1): each
/// is a question to the file service, so a pasted line of many names
/// costs this many at most per batch of keys - the rest are asked after
/// the next keys, or never.
pub const PATHS_ASKED_MAX: usize = 8;
/// The most answers kept for a line (k268-paths-1): past it, the oldest
/// is forgotten. All forgotten at the next line: a file the last command
/// made or removed is looked at again.
pub const PATHS_KEPT_MAX: usize = 64;
/// The longest word looked up (k268-paths-1), in bytes: a longer one is
/// no name the file service takes.
pub const PATH_WORD_MAX: usize = 255;

/// The words of the language that come where a command does: known, as
/// the commands are.
const KEYWORDS: [&str; 17] = ["if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function", "{", "}", "!"];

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
    /// A line's end or a tab in a bracketed paste (term-16): text, not
    /// Enter or Tab.
    Pasted(char),
    /// A paste's end, some of it lost on the way (term-16, ESC [ 202 ~).
    PasteCut,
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
    /// Alt+Backspace (ESC DEL, ESC BS): the word before the cursor
    /// deleted, by the words' rule (Ctrl+W goes back to a blank).
    WordRubOut,
    /// Ctrl+Delete or Alt+D (ESC [ 3 ; 5 ~, ESC d): the word after it.
    WordDelete,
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
    /// Between ESC [ 200 ~ and ESC [ 201 ~ (term-16): what comes is
    /// pasted - its line ends are text, not Enter, and its other control
    /// codes and escapes do nothing.
    pasting: bool,
}

impl Decoder {
    fn feed(&mut self, byte: u8) -> Option<Key> {
        let after_cr = core::mem::take(&mut self.after_cr);
        match self.state {
            State::Ground => {}
            State::Escape => {
                self.state = State::Ground;
                if self.pasting && byte != b'[' {
                    // Pasted escapes do nothing (the terminal has dropped
                    // them anyway); only the end's CSI counts.
                    return None;
                }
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
                    b'd' => return Some(Key::WordDelete),
                    0x7F | 0x08 => return Some(Key::WordRubOut),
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
                // A paste's start and end (term-16).
                match (byte, number) {
                    (b'~', 200) => {
                        self.pasting = true;
                        return None;
                    }
                    (b'~', 201) => {
                        self.pasting = false;
                        return None;
                    }
                    (b'~', 202) => {
                        self.pasting = false;
                        return Some(Key::PasteCut);
                    }
                    _ if self.pasting => return None,
                    _ => {}
                }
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
                    (b'~', 3) if word => Some(Key::WordDelete),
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
        if self.pasting {
            // Pasted: the line's ends ("\r\n" one) and tabs are text;
            // other control codes nothing - a pasted Ctrl+U must not
            // empty the line. Characters, and ESC for the end, as typed.
            match byte {
                b'\r' => {
                    self.after_cr = true;
                    return Some(Key::Pasted('\n'));
                }
                b'\n' if after_cr => return None,
                b'\n' => return Some(Key::Pasted('\n')),
                b'\t' => return Some(Key::Pasted('\t')),
                0x1B => {}
                0..=0x1F | 0x7F => return None,
                _ => {}
            }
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
    /// The style each character of `shown` was shown in (K268).
    shown_styles: Vec<u8>,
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
    /// A paste into the line was cut short (term-16): said after the
    /// line, and the next Enter only takes the note away - the user runs
    /// it with a second, having seen it.
    cut: bool,
    decoder: Decoder,
    /// Tabs in a row: the second with nothing to add lists the names.
    tabs: u32,
    /// The lines typed here since the history was last saved: what is
    /// added to the file - which another terminal's shell may have
    /// added to meanwhile.
    typed: Vec<String>,
    /// The colours (K268): the command highlighted, the history's
    /// suggestion shown; the commands the shell knows, sorted.
    highlight: bool,
    /// Where the line's syntax is wrong, if anywhere (shell-12, K268's
    /// errors): the shell's, which knows the language - given the line,
    /// the byte where the first word it refuses starts. None from it for
    /// a line that is right or only unfinished.
    checker: Option<Checker>,
    /// The last line `checker` was asked about, and its answer.
    checked: core::cell::RefCell<Option<(String, Option<(usize, String)>)>>,
    suggest: bool,
    commands: Vec<String>,
    /// What the paths typed name (k268-paths-1), as the shell answered:
    /// at most PATHS_KEPT_MAX, the oldest first; cleared at `begin`.
    paths: Vec<(String, PathKind)>,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

/// A character's cells on the screen: 1, 2 for a wide one, 0 for a mark
/// that sits on the letter before it.
fn cells(c: char) -> usize {
    match shown_as(c) {
        Some(_) => 1,
        None => script::cells(c),
    }
}

/// How a pasted line end or tab is shown in the line (term-16): a mark
/// a cell wide - written out, either would move the cursor and the
/// editor would lose its place on the row.
fn shown_as(c: char) -> Option<char> {
    match c {
        '\n' => Some('\u{21B5}'),
        '\t' => Some('\u{21E5}'),
        _ => None,
    }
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
        let c = shown_as(c).unwrap_or(c);
        out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
    }
}

/// `text` in its `styles` (one each; K268): an SGR sequence where the
/// colour changes, and the colours reset after it - so what follows
/// (blanks, the next row) is plain.
fn push_styled(out: &mut Vec<u8>, text: &[char], styles: &[u8]) {
    let mut current = PLAIN;
    let mut buffer = [0u8; 4];
    for (k, &c) in text.iter().enumerate() {
        let style = styles.get(k).copied().unwrap_or(PLAIN);
        if style != current {
            // Underline is an attribute, not a colour: from or to it,
            // through plain, so neither is left over (k268-paths-1).
            if current != PLAIN && style != PLAIN && (current == PATH || style == PATH) {
                set_style(out, PLAIN);
            }
            set_style(out, style);
            current = style;
        }
        out.extend_from_slice(shown_as(c).unwrap_or(c).encode_utf8(&mut buffer).as_bytes());
    }
    if current != PLAIN {
        set_style(out, PLAIN);
    }
}

fn set_style(out: &mut Vec<u8>, style: u8) {
    match style {
        PLAIN => out.extend_from_slice(b"\x1b[0m"),
        style => out.extend_from_slice(alloc::format!("\x1b[{style}m").as_bytes()),
    }
}

/// The cells `text` takes on the screen: its characters', the escape
/// sequences in it none (a prompt's colours) - "ESC [ ... final" and
/// "ESC ] ... BEL or ESC \\", as `console::Grid` reads them.
pub fn visible_cells(text: &str) -> usize {
    let mut cells_so_far = 0;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            c if c.is_control() => {}
            c => cells_so_far += cells(c),
        }
    }
    cells_so_far
}

/// What `history` was asked (shell-17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryAsk {
    /// Every line.
    All,
    /// The newest N.
    Last(usize),
    /// Those holding this text.
    Matching(String),
    /// Forgotten, here and in the file (`-c`).
    Clear,
}

/// `history`'s arguments (shell-17): none, a number, `-c`, or text to
/// look for (several words: one text, as typed between them); `--`
/// makes what follows text even if it is a number or `-c`.
pub fn history_ask(arguments: &[&str]) -> Result<HistoryAsk, String> {
    match arguments {
        [] => Ok(HistoryAsk::All),
        ["-c"] => Ok(HistoryAsk::Clear),
        ["--", rest @ ..] if !rest.is_empty() => Ok(HistoryAsk::Matching(rest.join(" "))),
        [number] if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => Ok(HistoryAsk::Last(number.parse().unwrap_or(usize::MAX))),
        [option, ..] if option.starts_with('-') && *option != "-" => Err(alloc::format!("history: {option}: not an option (history [N | -c | TEXT])")),
        words => Ok(HistoryAsk::Matching(words.join(" "))),
    }
}

/// A history line as `history` shows it (shell-17): a pasted line end
/// or tab as the editor shows them (↵, ⇥), any other control character
/// as '?' - a line is listed, never acted on by the terminal.
pub fn shown_history_line(line: &str) -> String {
    line.chars().map(|c| shown_as(c).unwrap_or(if c.is_control() { '?' } else { c })).collect()
}

/// What a prompt's escapes stand for (K266): the facts the shell knows.
pub struct PromptFacts<'a> {
    /// The current directory, as the shell shows it.
    pub directory: &'a str,
    pub user: &'a str,
    pub host: &'a str,
    /// The wall clock, seconds since 1970 (UTC).
    pub time: u64,
    /// The last command's status.
    pub status: i32,
}

/// A prompt template (PS1, PS2) made its text (K266), as bash's escapes:
///
///   \w  the current directory      \W  its last name ("/" at the root)
///   \u  the user's name            \h  the machine's
///   \t  the time, HH:MM:SS (UTC)   \$  "$" (no one is root here)
///   \?  the last command's status   \e  ESC, for colours: \e[32m
///   \n  a new line                  \\  a backslash
///   \[ \]  dropped: bash marks the colours with them, and the width
///         is worked out here without (`visible_cells`)
///
/// Anything else after a backslash is kept as it is, backslash and all.
pub fn expand_prompt(template: &str, facts: &PromptFacts) -> String {
    decode_prompt(template, facts, |out, text| out.push_str(text), |out, c| out.push(c))
}

/// PS1 made one word of the shell's language, double-quoted, for the
/// shell to expand (shell-8, K266: `$VARIABLES`, `${...}`, `$(...)` and
/// `$((...))` in a prompt, as bash's promptvars). As bash: the escapes
/// first, what they give quoted - a directory named `$(rm x)` in `\w`
/// is shown as it is, never run - and then the expansion, once: what a
/// variable or a command gives is not expanded again. The template's
/// own `"` is quoted too, so the word ends where it should.
pub fn prompt_word(template: &str, facts: &PromptFacts) -> String {
    let quote = |out: &mut String, text: &str| {
        for c in text.chars() {
            if matches!(c, '\\' | '$' | '`' | '"') {
                out.push('\\');
            }
            out.push(c);
        }
    };
    let decoded = decode_prompt(template, facts, quote, |out, c| {
        if c == '"' {
            out.push('\\');
        }
        out.push(c)
    });
    alloc::format!("\"{decoded}\"")
}

/// The escapes of a prompt decoded (`expand_prompt`): what each gives to
/// `fact`, the template's own characters to `own`.
fn decode_prompt(template: &str, facts: &PromptFacts, fact: impl Fn(&mut String, &str), own: impl Fn(&mut String, char)) -> String {
    let mut out = String::new();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            own(&mut out, c);
            continue;
        }
        match chars.next() {
            Some('w') => fact(&mut out, facts.directory),
            Some('W') => fact(&mut out, match facts.directory.trim_end_matches('/').rsplit('/').next() {
                Some(name) if !name.is_empty() => name,
                _ => "/",
            }),
            Some('u') => fact(&mut out, facts.user),
            Some('h') => fact(&mut out, facts.host),
            Some('t') => {
                let second = facts.time % 86_400;
                fact(&mut out, &alloc::format!("{:02}:{:02}:{:02}", second / 3600, second / 60 % 60, second % 60));
            }
            Some('$') => fact(&mut out, "$"),
            Some('?') => fact(&mut out, &alloc::format!("{}", facts.status)),
            Some('e') => fact(&mut out, "\x1b"),
            Some('n') => fact(&mut out, "\n"),
            Some('\\') => fact(&mut out, "\\"),
            Some('[' | ']') => {}
            Some(other) => {
                let mut kept = [0u8; 8];
                fact(&mut out, "\\");
                fact(&mut out, other.encode_utf8(&mut kept));
            }
            None => fact(&mut out, "\\"),
        }
    }
    out
}

/// Is `c` where a word ends, for Ctrl+W and Tab: blanks, and the
/// language's operators.
fn separates(c: char) -> bool {
    matches!(c, ' ' | '\t' | ';' | '|' | '&' | '<' | '>' | '(' | ')')
}

/// A word of a typed line, as the highlighting reads it (shell-10).
struct Word {
    /// Its text with the quotes taken off.
    value: String,
    /// Some of it was quoted (or escaped with `\`).
    quoted: bool,
    /// A quote or `\` came before its first `=` (`'A=1'` is no
    /// assignment).
    quoted_before_equals: bool,
    /// A `$` or a backquote outside single quotes: its text is not known
    /// until it runs.
    dynamic: bool,
    /// Each quoted part: from its opening quote to past its closing one.
    strings: Vec<(usize, usize)>,
    /// A quote not closed by the line's end: where it opened.
    open: Option<usize>,
}

/// The word starting at `*at` in `line`, read to the first blank or
/// operator outside quotes; `*at` left past it. Single quotes keep all;
/// in double quotes `\` escapes `"`, `\`, `$` and the backquote; outside,
/// `\` escapes any one character.
fn scan_word(line: &[char], at: &mut usize) -> Word {
    let mut word = Word { value: String::new(), quoted: false, quoted_before_equals: false, dynamic: false, strings: Vec::new(), open: None };
    let mut i = *at;
    let mut seen_equals = false;
    while i < line.len() && !separates(line[i]) {
        let c = line[i];
        match c {
            '\'' | '"' => {
                word.quoted = true;
                if !seen_equals {
                    word.quoted_before_equals = true;
                }
                let start = i;
                i += 1;
                let mut closed = false;
                while i < line.len() {
                    let d = line[i];
                    if d == c {
                        closed = true;
                        i += 1;
                        break;
                    }
                    if c == '"' && d == '\\' && i + 1 < line.len() {
                        word.value.push(line[i + 1]);
                        i += 2;
                        continue;
                    }
                    if c == '"' && (d == '$' || d == '`') {
                        word.dynamic = true;
                    }
                    word.value.push(d);
                    i += 1;
                }
                word.strings.push((start, i));
                if !closed {
                    word.open = Some(start);
                }
            }
            '\\' => {
                word.quoted = true;
                if !seen_equals {
                    word.quoted_before_equals = true;
                }
                if let Some(&next) = line.get(i + 1) {
                    word.value.push(next);
                }
                i = (i + 2).min(line.len());
            }
            _ => {
                if c == '$' || c == '`' {
                    word.dynamic = true;
                }
                if c == '=' {
                    seen_equals = true;
                }
                word.value.push(c);
                i += 1;
            }
        }
    }
    *at = i;
    word
}

/// Whether `text` holds a control character (a newline, an escape):
/// such a name is never completed (shell-11).
fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// What the language acts on outside quotes (shell-11): blanks,
/// operators, quotes and escapes, expansions, globs, and `=` (an
/// assignment, at a command's place). `#` and `~` only at a word's start.
fn special(c: char, at_start: bool) -> bool {
    " \t'\"\\;|&<>()$`*?[]=".contains(c) || (at_start && (c == '#' || c == '~'))
}

/// `added` - the rest of a name Tab completes - made inert where it goes
/// (shell-11): inside '...' a `'` closes, is escaped and reopens (`'\''`);
/// inside "..." `$`, backquote, `"` and `\` are escaped; outside quotes,
/// anything special puts it in '...' (`'\''` for a `'` in it), which
/// nothing in the language looks into. `start`: it starts the word.
/// `variable`: a `$NAME` Tab offered from the shell's own names, put in
/// as it is (its `{` and `}` are the expansion's). `whole`: the last of
/// the name, so an open quote is closed after it.
fn quote_for(added: &[char], open: Option<char>, start: bool, variable: bool, whole: bool) -> Vec<char> {
    let mut out = Vec::new();
    if variable && added.iter().all(|&c| c.is_ascii_alphanumeric() || c == '_' || c == '{' || c == '}') {
        out.extend_from_slice(added);
        if let (Some(q), true) = (open, whole) {
            out.push(q);
        }
        return out;
    }
    match open {
        Some('\'') => {
            for &c in added {
                if c == '\'' {
                    out.extend_from_slice(&['\'', '\\', '\'', '\'']);
                } else {
                    out.push(c);
                }
            }
            if whole {
                out.push('\'');
            }
        }
        Some(_) => {
            for &c in added {
                if matches!(c, '$' | '`' | '"' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
            if whole {
                out.push('"');
            }
        }
        None if added.iter().enumerate().any(|(n, &c)| special(c, start && n == 0)) => {
            out.push('\'');
            for &c in added {
                if c == '\'' {
                    out.extend_from_slice(&['\'', '\\', '\'', '\'']);
                } else {
                    out.push(c);
                }
            }
            out.push('\'');
        }
        None => out.extend_from_slice(added),
    }
    out
}

/// Whether a word's text may be a file's name worth asking the shell
/// about (k268-paths-1): not empty, not too long, not an option (`-l`), a
/// pattern (`*.rs`) or `~` (both the shell's to expand), no control
/// character.
fn may_be_path(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= PATH_WORD_MAX
        && !word.starts_with('-')
        && !word.starts_with('~')
        && !word.contains(['*', '?', '['])
        && !word.chars().any(char::is_control)
}

/// A word's quoted parts in `STRING`, an open quote's mark `OPEN_QUOTE`.
fn mark_strings(styles: &mut [u8], word: &Word) {
    for &(start, end) in &word.strings {
        styles[start..end].fill(STRING);
    }
    if let Some(open) = word.open {
        styles[open] = OPEN_QUOTE;
    }
}

impl Editor {
    pub fn new() -> Editor {
        Editor {
            line: Vec::new(),
            cursor: 0,
            shown: Vec::new(),
            shown_styles: Vec::new(),
            shown_cursor: 0,
            prompt: String::new(),
            prompt_cells: 0,
            columns: 80,
            history: Vec::new(),
            browsing: None,
            draft: Vec::new(),
            search: None,
            cut: false,
            decoder: Decoder::default(),
            tabs: 0,
            typed: Vec::new(),
            highlight: false,
            checker: None,
            checked: core::cell::RefCell::new(None),
            suggest: false,
            commands: Vec::new(),
            paths: Vec::new(),
        }
    }

    /// The commands known changed while a line is typed (shell-13: the
    /// shell heard `/bin` change): the list replaced, and the line shown
    /// again if a colour changed - nothing is written otherwise.
    pub fn set_commands(&mut self, mut commands: Vec<String>, out: &mut Vec<u8>) {
        commands.sort();
        commands.dedup();
        if commands == self.commands {
            return;
        }
        self.commands = commands;
        if self.highlight {
            self.show_line(out);
        }
    }

    /// The syntax checked as the line is typed (shell-12), with
    /// highlighting on: `checker` gives the byte of the line where the
    /// first wrong word starts, and why (shell-14). That word is shown on
    /// red, and the reason greyed after the line while the cursor is at
    /// its end and there is no suggestion.
    pub fn set_checker(&mut self, checker: Option<Checker>) {
        self.checker = checker;
    }

    /// The colours (K268): `highlight` the command typed - green if it
    /// is one of `commands` (or a word of the language), red if not;
    /// `suggest` the newest history line that starts with what is typed.
    /// Both off by default: they are escape sequences, for a terminal
    /// that reads them.
    pub fn set_colours(&mut self, highlight: bool, suggest: bool, mut commands: Vec<String>) {
        commands.sort();
        commands.dedup();
        (self.highlight, self.suggest, self.commands) = (highlight, suggest, commands);
    }

    /// A new line: the prompt has just been shown (`prompt`), on a row
    /// of `columns` cells (0: not known - taken as 80).
    pub fn begin(&mut self, prompt: &str, columns: usize) {
        self.paths.clear();
        self.line.clear();
        self.cursor = 0;
        self.shown.clear();
        self.shown_styles.clear();
        self.shown_cursor = 0;
        self.prompt = String::from(prompt);
        // Its colours take no room (K266): only what shows counts.
        self.prompt_cells = visible_cells(prompt);
        self.columns = if columns == 0 { 80 } else { columns };
        self.browsing = None;
        self.draft.clear();
        self.search = None;
        self.tabs = 0;
        // A paste never runs over into a new line's (term-16).
        self.decoder.pasting = false;
        self.cut = false;
    }

    /// The terminal's width changed while this line is typed (winch-1:
    /// its RESIZED), to `columns` cells (0: not known - taken as 80).
    /// The width is kept for what fits: Backspace's moves, Tab's lists.
    ///
    /// A line on one row at the old width and at the new needs nothing:
    /// it is whole where it was, and the cursor with it. Any other was,
    /// or now is, wrapped by the terminal - and a terminal may wrap its
    /// text again at a new width, or not: where the line's rows and the
    /// cursor are is no longer known here. So it is drawn again on a row
    /// of its own, after the prompt, as `show` draws a line that does
    /// not fit. If the row holds it all, it is drawn as any change is,
    /// from nothing: the suggestion cut to the new width, the cursor
    /// where the editor has it. If not, whole, and the cursor at its end
    /// - where `feed` keeps it on a line that does not fit.
    pub fn resize(&mut self, columns: usize, out: &mut Vec<u8>) {
        let columns = if columns == 0 { 80 } else { columns };
        if columns == self.columns {
            return;
        }
        let fitted = self.fits(&self.shown);
        self.columns = columns;
        if fitted && self.fits(&self.shown) {
            return;
        }
        out.push(b'\n');
        out.extend_from_slice(self.prompt.as_bytes());
        if self.fits(&self.shown) {
            self.shown.clear();
            self.shown_styles.clear();
            self.shown_cursor = 0;
            if self.search.is_some() {
                self.show_search(out);
            } else {
                self.show_line(out);
            }
        } else {
            push_styled(out, &self.shown, &self.shown_styles);
            self.shown_cursor = self.shown.len();
            // As `feed` keeps it: a line that does not fit on its row is
            // edited at its end.
            if self.search.is_none() {
                self.cursor = self.line.len();
            }
        }
    }

    /// Ctrl+C (the terminal's, and the shell has shown "^C"): the line
    /// is dropped. A half-read key with it.
    pub fn cancel(&mut self) {
        self.cut = false;
        self.line.clear();
        self.cursor = 0;
        self.search = None;
        self.browsing = None;
        self.decoder = Decoder::default();
    }

    /// Whether nothing has been typed on the line (term-20: a prompt
    /// with nothing typed can be drawn again, its directory changed).
    pub fn is_blank(&self) -> bool {
        self.line.is_empty()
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

    /// The history forgotten (shell-17's `history -c`): the lines kept
    /// and those typed since the last save. The file is the shell's to
    /// empty.
    pub fn clear_history(&mut self) {
        self.history.clear();
        self.typed.clear();
        self.browsing = None;
        self.draft.clear();
    }

    /// The lines `history` lists (shell-17): each numbered from 1, oldest
    /// first, as `ask` says - shown safely (`shown_history_line`).
    pub fn history_listing(&self, ask: &HistoryAsk) -> Vec<(usize, String)> {
        let all = self.history.iter().enumerate().map(|(n, line)| (n + 1, line));
        let chosen: Vec<(usize, &String)> = match ask {
            HistoryAsk::All => all.collect(),
            HistoryAsk::Last(count) => {
                let skip = self.history.len().saturating_sub(*count);
                all.skip(skip).collect()
            }
            HistoryAsk::Matching(text) => all.filter(|(_, line)| line.contains(text.as_str())).collect(),
            HistoryAsk::Clear => Vec::new(),
        };
        chosen.into_iter().map(|(n, line)| (n, shown_history_line(line))).collect()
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
        let was_cut = self.cut;
        let step = self.key_now(key, out);
        if self.cut && !was_cut {
            self.note_row(CUT_NOTE, out);
        }
        step
    }

    /// `note` on a row of its own under the line, then the prompt and the
    /// line again under it, the cursor where it was (term-16): seen
    /// however long the line is - after it, a long line has no room.
    fn note_row(&mut self, note: &str, out: &mut Vec<u8>) {
        out.push(b'\n');
        out.extend_from_slice(note.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(self.prompt.as_bytes());
        self.shown.clear();
        self.shown_styles.clear();
        self.shown_cursor = 0;
        self.show_line(out);
    }

    fn key_now(&mut self, key: Key, out: &mut Vec<u8>) -> Step {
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
            // A cut paste in the line (term-16): this Enter only takes the
            // note away; the next runs the line.
            Key::Enter if self.cut => {
                self.cut = false;
                self.note_row(CUT_SEEN, out);
                return Step::Going;
            }
            Key::PasteCut => self.cut = true,
            Key::Enter => {
                let text: String = self.line.iter().collect();
                // The cursor to the end, then the new row.
                // Shown as typed, highlighted, without a suggestion.
                let all = self.line.clone();
                let styles = self.styles_of(&all);
                self.show(&all, &styles, all.len(), out);
                out.push(b'\n');
                // A pasted line of several (term-16) is kept for this
                // session's Up, not for the file: it keeps a line each.
                if !text.trim().is_empty() && self.history.last() != Some(&text) && !has_control(&text) {
                    if self.typed.len() == HISTORY_MAX {
                        self.typed.remove(0);
                    }
                    self.typed.push(text.clone());
                }
                self.remember(&text);
                self.line.clear();
                self.cursor = 0;
                self.shown.clear();
                self.shown_styles.clear();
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
                } else if self.decoder.pasting {
                    // The line is full: the rest of the paste is lost.
                    self.cut = true;
                }
            }
            // Pasted line ends and tabs (term-16): in the line, run only
            // at Enter - with the rest, as the language reads a script.
            Key::Pasted(c) => {
                if bytes_of(&self.line) + c.len_utf8() <= LINE_MAX {
                    self.line.insert(self.cursor, c);
                    self.cursor += 1;
                } else {
                    self.cut = true;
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
            // At the end of the line, the suggestion taken (K268).
            Key::Right | Key::Control(b'f') => match self.suggestion() {
                Some(rest) if bytes_of(&self.line) + bytes_of(&rest) <= LINE_MAX => {
                    self.line.extend(rest);
                    self.cursor = self.line.len();
                }
                _ => self.cursor = (self.cursor + 1).min(self.line.len()),
            },
            // By words, as edit goes (lineedit-words, `script::words`):
            // the same stops in both, clusters whole.
            Key::WordLeft => self.cursor = script::words::before(&self.line, self.cursor),
            Key::WordRight => self.cursor = script::words::after(&self.line, self.cursor),
            Key::WordRubOut => {
                let start = script::words::before(&self.line, self.cursor);
                self.line.drain(start..self.cursor);
                self.cursor = start;
            }
            Key::WordDelete => {
                let end = script::words::after(&self.line, self.cursor);
                self.line.drain(self.cursor..end);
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
        self.show_line(out);
        Step::Going
    }

    /// The line shown as it is now: highlighted, and the suggestion after
    /// it (K268) - as much of it as fits on the row.
    fn show_line(&mut self, out: &mut Vec<u8>) {
        let mut text = self.line.clone();
        let mut styles = self.styles_of(&text);
        // After the line, greyed: the history's suggestion, or else why
        // the line is wrong (shell-14) - only with the cursor at the end,
        // and only as much as fits. Right takes a suggestion, never this.
        let hint = || -> Option<Vec<char>> {
            if !self.highlight || self.search.is_some() || self.cursor != self.line.len() {
                return None;
            }
            let line: String = self.line.iter().collect();
            let (_, why) = self.error_of(&line)?;
            Some("  ".chars().chain(why.chars().filter(|c| !c.is_control())).collect())
        };
        if let Some(rest) = self.suggestion().or_else(hint) {
            for c in rest {
                text.push(c);
                if !self.fits(&text) {
                    text.pop();
                    break;
                }
                styles.push(SUGGESTED);
            }
        }
        let cursor = self.cursor;
        self.show(&text, &styles, cursor, out);
    }

    /// What the history suggests after the line (K268): the rest of the
    /// newest line that starts with it, when the cursor is at its end and
    /// nothing is being searched.
    fn suggestion(&self) -> Option<Vec<char>> {
        if !self.suggest || self.search.is_some() || self.line.is_empty() || self.cursor != self.line.len() {
            return None;
        }
        let typed: String = self.line.iter().collect();
        let found = self.history.iter().rev().find(|line| line.len() > typed.len() && line.starts_with(typed.as_str()))?;
        Some(found[typed.len()..].chars().collect())
    }

    /// Whether `word` names a command: one the shell gave, or a word of
    /// the language; a path is one if it is a file - not if the shell
    /// said it is missing or a directory (k268-paths-1), and taken to be
    /// one until the shell has said.
    fn known(&self, word: &str) -> bool {
        if word.contains('/') {
            return !matches!(self.path_kind(word), Some(PathKind::Missing | PathKind::Directory));
        }
        KEYWORDS.contains(&word) || self.commands.binary_search_by(|c| c.as_str().cmp(word)).is_ok()
    }

    /// What the shell said `path` names, if it has (k268-paths-1).
    fn path_kind(&self, path: &str) -> Option<PathKind> {
        self.paths.iter().rev().find(|(p, _)| p == path).map(|&(_, kind)| kind)
    }

    /// The paths of the line the shell is to look up (k268-paths-1), with
    /// highlighting on: each command named by a path, and each plain
    /// argument that may be a name (not an option, a pattern, `~` or a
    /// `$`'s) - not those already answered, PATHS_ASKED_MAX at most, in
    /// the line's order. The shell answers with `set_paths`, before it
    /// shows what the keys wrote.
    pub fn paths_wanted(&self) -> Vec<String> {
        if !self.highlight || self.search.is_some() {
            return Vec::new();
        }
        let mut wanted: Vec<String> = Vec::new();
        for word in self.scan(&self.line).1 {
            if wanted.len() == PATHS_ASKED_MAX {
                break;
            }
            if self.path_kind(&word).is_none() && !wanted.contains(&word) {
                wanted.push(word);
            }
        }
        wanted
    }

    /// The shell's answers to `paths_wanted` (k268-paths-1): kept for this
    /// line, and the line shown again if a colour changed (nothing is
    /// written otherwise). An answer for a word not asked about is kept
    /// as well: it is only ever used for that word.
    pub fn set_paths(&mut self, answers: Vec<(String, PathKind)>, out: &mut Vec<u8>) {
        for (path, kind) in answers {
            if path.is_empty() || path.len() > PATH_WORD_MAX {
                continue;
            }
            self.paths.retain(|(p, _)| *p != path);
            if self.paths.len() == PATHS_KEPT_MAX {
                self.paths.remove(0);
            }
            self.paths.push((path, kind));
        }
        if self.highlight && self.search.is_none() {
            self.show_line(out);
        }
    }

    /// The style of each character of `line` (K268): with highlighting
    /// on, each command's name - the first word, and the first after
    /// `;`, `|`, `&` or `(`, past any NAME=value - in green or red.
    /// Quotes are read as the language reads them (shell-10): a word
    /// runs on through quoted blanks and operators; a quoted name is
    /// looked up without its quotes (`'ls'` is `ls`; a quoted `if` is no
    /// keyword); a name made by `$` or a backquote is not known until it
    /// runs, so not coloured; a quoted string in an argument is yellow,
    /// and a quote not yet closed is marked.
    fn styles_of(&self, line: &[char]) -> Vec<u8> {
        self.scan(line).0
    }

    /// `styles_of`'s styles, and the paths in `line` worth looking up
    /// (`paths_wanted`): read in the same pass, so that the two never
    /// disagree on which word is a command.
    fn scan(&self, line: &[char]) -> (Vec<u8>, Vec<String>) {
        let mut styles = alloc::vec![PLAIN; line.len()];
        let mut paths = Vec::new();
        if !self.highlight {
            return (styles, paths);
        }
        let mut command = true;
        let mut i = 0;
        while i < line.len() {
            match line[i] {
                ' ' | '\t' => i += 1,
                ';' | '|' | '&' | '(' => {
                    command = true;
                    i += 1;
                }
                ')' | '<' | '>' => {
                    command = false;
                    i += 1;
                }
                // A comment: to the line's end, as typed.
                '#' => break,
                _ => {
                    let start = i;
                    let word = scan_word(line, &mut i);
                    if command {
                        // An assignment before the command: not it.
                        if word.value.find('=').is_some_and(|at| at > 0) && !word.quoted_before_equals {
                            mark_strings(&mut styles, &word);
                            continue;
                        }
                        if !word.dynamic && word.value.contains('/') && may_be_path(&word.value) {
                            paths.push(word.value.clone());
                        }
                        let style = if word.dynamic {
                            PLAIN
                        } else if self.known_name(&word.value, word.quoted) {
                            KNOWN
                        } else {
                            UNKNOWN
                        };
                        styles[start..i].fill(style);
                        if let Some(open) = word.open {
                            styles[open] = OPEN_QUOTE;
                        }
                        // After these words a command comes again.
                        command = !word.quoted && matches!(word.value.as_str(), "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{");
                    } else {
                        mark_strings(&mut styles, &word);
                        // A plain argument naming what there is
                        // (k268-paths-1): underlined. A quoted one keeps
                        // its string's colour.
                        if !word.dynamic && !word.quoted && may_be_path(&word.value) {
                            if matches!(self.path_kind(&word.value), Some(PathKind::File | PathKind::Directory)) {
                                styles[start..i].fill(PATH);
                            }
                            paths.push(word.value.clone());
                        }
                    }
                }
            }
        }
        // A syntax error (shell-12): the word where it is, on red, over
        // whatever colour it had.
        let text: String = line.iter().collect();
        if let Some(at) = self.error_of(&text).map(|(at, _)| at).filter(|&at| at <= text.len() && text.is_char_boundary(at)) {
            let start = text[..at].chars().count().min(line.len().saturating_sub(1));
            let mut end = start + 1;
            while end < line.len() && !separates(line[end]) && !separates(line[start]) {
                end += 1;
            }
            if start < line.len() {
                styles[start..end].fill(ERROR);
            }
        }
        (styles, paths)
    }

    /// Where `text` goes wrong and why, from the checker (shell-12, 14):
    /// the last line asked about kept, so a redraw of the same line, or
    /// the cursor moving, parses nothing; nothing past CHECK_MAX bytes.
    fn error_of(&self, text: &str) -> Option<(usize, String)> {
        let check = self.checker.as_ref()?;
        let mut checked = self.checked.borrow_mut();
        match &*checked {
            Some((was, found)) if was == text => found.clone(),
            _ => {
                let found = if text.len() > syntax::CHECK_MAX { None } else { check(text) };
                *checked = Some((String::from(text), found.clone()));
                found
            }
        }
    }

    /// `known`, for a name as the language sees it: a keyword only when
    /// not quoted.
    fn known_name(&self, word: &str, quoted: bool) -> bool {
        if quoted && KEYWORDS.contains(&word) {
            return word.contains('/') || self.commands.binary_search_by(|c| c.as_str().cmp(word)).is_ok();
        }
        self.known(word)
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
                self.show_line(out);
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
        let plain = alloc::vec![PLAIN; end];
        self.show(&text, &plain, end, out);
    }

    /// Whether the prompt and `text`, and the cursor after it, fit on one
    /// row.
    fn fits(&self, text: &[char]) -> bool {
        self.prompt_cells + cells_of(text) < self.columns
    }

    /// Shows `text` after the prompt, the cursor at `cursor` in it,
    /// where `shown` is shown now: back to where they differ, the rest
    /// written, what is left of the old blanked.
    /// Each character in its style (K268): one that was shown in another
    /// is shown again.
    fn show(&mut self, text: &[char], styles: &[u8], cursor: usize, out: &mut Vec<u8>) {
        if text == self.shown.as_slice() && styles == self.shown_styles.as_slice() && cursor == self.shown_cursor {
            return;
        }
        let mut same = (0..text.len().min(self.shown.len()))
            .take_while(|&k| text[k] == self.shown[k] && styles.get(k) == self.shown_styles.get(k))
            .count();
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
            push_styled(out, text, styles);
            self.shown = text.to_vec();
            self.shown_styles = styles.to_vec();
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
            push_styled(out, &self.shown[self.shown_cursor..same], &self.shown_styles[self.shown_cursor.min(self.shown_styles.len())..same.min(self.shown_styles.len())]);
        }
        push_styled(out, &text[same..], &styles[same.min(styles.len())..]);
        // What the old line had past the new one's end: blanked.
        let left_over = old_cells.saturating_sub(new_cells);
        for _ in 0..left_over {
            out.push(b' ');
        }
        for _ in 0..left_over + cells_of(&text[cursor..]) {
            out.push(BACKSPACE);
        }
        self.shown = text.to_vec();
        self.shown_styles = styles.to_vec();
        self.shown_cursor = cursor;
    }

    /// The word the cursor is at the end of, for Tab: from the blank or
    /// operator before it; and whether it is a command's name - the
    /// first word, or the first after `;`, `|`, `&` or `(`. Quotes are
    /// not looked at: a word with a quote in it is completed as typed.
    /// The line up to the cursor: what `complete::context` reads (K267).
    pub fn before_cursor(&self) -> String {
        self.line[..self.cursor].iter().collect()
    }

    /// The word the cursor ends, as the language reads it (shell-11):
    /// its text without quotes or escapes, and the quote open at the
    /// cursor (`'` or `"`), if one is. Blanks and operators inside quotes
    /// are the word's.
    pub fn word_value(&self) -> (String, Option<char>) {
        let mut value = String::new();
        let mut open = None;
        let mut escaped = false;
        for &c in &self.line[..self.cursor] {
            if escaped {
                value.push(c);
                escaped = false;
                continue;
            }
            match (open, c) {
                (None, '\\') => escaped = true,
                (None, '\'' | '"') => open = Some(c),
                (None, c) if separates(c) => value.clear(),
                (Some('"'), '\\') => escaped = true,
                (Some(q), c) if c == q => open = None,
                (_, c) => value.push(c),
            }
        }
        (value, open)
    }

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
        self.complete_noted(words, &[], out)
    }

    /// `complete`, with what some of the words do (shell-9: options'
    /// descriptions): a list with any of these in it is one word a row,
    /// its note after it, cut to the screen's width, as fish and zsh
    /// show options; without, the words in rows as before.
    ///
    /// The word is read as the language reads it (shell-11, `word_value`):
    /// `'my fi` is `my fi`. What is added is made inert whatever it holds
    /// (`quote_for`): inside '...' and "..." as those quotes need, outside
    /// them in '...' if it holds anything the language would act on. A
    /// name with a control character (a newline among them) is never put
    /// in the line nor shown in the list: no quoting makes a newline in a
    /// typed line safe, and an escape would act on the terminal.
    pub fn complete_noted(&mut self, words: &[String], notes: &[(String, String)], out: &mut Vec<u8>) -> bool {
        let (word, open) = self.word_value();
        let typed = word.chars().count();
        let words: Vec<Vec<char>> = words.iter().filter(|w| w.starts_with(word.as_str()) && !has_control(w)).map(|w| w.chars().collect()).collect();
        let Some(first) = words.first() else { return false };
        let mut common = first.len();
        for other in &words[1..] {
            common = common.min(first.iter().zip(other).take_while(|(a, b)| a == b).count());
        }
        let raw: Vec<char> = first[typed.min(common)..common].to_vec();
        let whole = words.len() == 1 && first.last() != Some(&'/');
        let mut adding = quote_for(&raw, open, typed == 0, word.starts_with('$'), whole);
        if whole {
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
            self.show_line(out);
            return false;
        }
        if self.tabs < 2 || words.len() < 2 {
            return false;
        }
        // The list: after the line, then the prompt and the line again.
        let all = self.line.clone();
        let styles = self.styles_of(&all);
        self.show(&all, &styles, all.len(), out);
        out.push(b'\n');
        let mut row = 0;
        let note_of = |word: &[char]| {
            let word: String = word.iter().collect();
            notes.iter().find(|(w, _)| *w == word).map(|(_, note)| note.as_str())
        };
        // The notes' column: after the longest word, but never past a
        // third of the screen (a long word's note starts on its own).
        let noted = words.iter().take(LIST_MAX).any(|w| note_of(w).is_some());
        let column = words.iter().take(LIST_MAX).map(|w| cells_of(w)).max().unwrap_or(0).min(self.columns / 3) + 2;
        for (n, word) in words.iter().enumerate() {
            if noted {
                if n == LIST_MAX {
                    let more = alloc::format!("(and {} more)\n", words.len() - LIST_MAX);
                    out.extend_from_slice(more.as_bytes());
                    break;
                }
                push_chars(out, word);
                if let Some(note) = note_of(word) {
                    let at = cells_of(word);
                    let pad = if at + 2 <= column { column - at } else { 2 };
                    out.extend(core::iter::repeat_n(b' ', pad));
                    // Cut to what is left of the row: the list must not
                    // wrap, or the prompt's place is lost.
                    let room = self.columns.saturating_sub(at + pad + 1);
                    let note: Vec<char> = note.chars().filter(|c| !c.is_control()).collect();
                    let mut used = 0;
                    let mut shown = Vec::new();
                    for c in note {
                        let w = cells_of(&[c]);
                        if used + w > room {
                            break;
                        }
                        used += w;
                        shown.push(c);
                    }
                    push_chars(out, &shown);
                }
                out.push(b'\n');
                continue;
            }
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
        self.shown_styles.clear();
        self.shown_cursor = 0;
        self.show_line(out);
        self.tabs = 0;
        true
    }
}

// What was typed ahead, handed to a program that asks (cat-stall-3).
pub mod typed;

#[cfg(test)]
mod tests;
