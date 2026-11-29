//! Text to edit: lines of characters, a cursor in them, the part of
//! them a window shows, and the keys that change them.
//!
//! The editor program (`edit`) reads a file, hands its bytes to an
//! `Editor`, gives it every byte the keyboard sends, draws the rows it
//! says changed, and writes the text back when it says "save". All the
//! deciding - what Backspace at the start of a line does, where the
//! cursor goes on a shorter line, when the view scrolls - is here, and
//! tested on the host.
//!
//! The text is a list of lines, each a list of `char`s. Not one long
//! string: nearly every key changes one line, and a line is short, so
//! inserting into it is cheap; and a column is an index, not a walk
//! along UTF-8 bytes. A file is the lines joined by '\n' - so the bytes
//! read are exactly the bytes written back, a final newline or not.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// The biggest file the editor takes: a journal entry is tens of
/// kilobytes, and each character costs four bytes in memory here.
pub const FILE_MAX: usize = 1 << 20;

/// Tab inserts spaces, up to the next multiple of this.
pub const TAB: usize = 4;

/// A key, once the bytes for it have all arrived.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Control with a letter: `Control(b's')`.
    Control(u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum State {
    #[default]
    Ground,
    /// After ESC.
    Escape,
    /// After ESC [, with the number so far.
    Csi(u8),
}

/// Turns the bytes a keyboard driver sends (`input::terminal_bytes`)
/// back into keys: arrows and the like arrive as ESC [ sequences,
/// characters beyond ASCII as several UTF-8 bytes. One byte at a time,
/// because nothing promises a key's bytes arrive in one message.
#[derive(Default)]
pub struct Keys {
    state: State,
    utf8: [u8; 4],
    have: usize,
    need: usize,
}

impl Keys {
    pub fn new() -> Keys {
        Keys::default()
    }

    /// The next byte; the key, if this byte finished one.
    pub fn feed(&mut self, byte: u8) -> Option<Key> {
        match self.state {
            State::Ground => self.ground(byte),
            State::Escape => {
                self.state = State::Ground;
                if byte == b'[' {
                    self.state = State::Csi(0);
                    None
                } else {
                    // ESC alone (the Escape key) means nothing here; the
                    // byte after it is a key of its own.
                    self.ground(byte)
                }
            }
            State::Csi(number) => {
                if byte.is_ascii_digit() {
                    self.state = State::Csi(number.saturating_mul(10).saturating_add(byte - b'0'));
                    return None;
                }
                self.state = State::Ground;
                match (byte, number) {
                    (b'A', _) => Some(Key::Up),
                    (b'B', _) => Some(Key::Down),
                    (b'C', _) => Some(Key::Right),
                    (b'D', _) => Some(Key::Left),
                    (b'H', _) | (b'~', 1 | 7) => Some(Key::Home),
                    (b'F', _) | (b'~', 4 | 8) => Some(Key::End),
                    (b'~', 3) => Some(Key::Delete),
                    (b'~', 5) => Some(Key::PageUp),
                    (b'~', 6) => Some(Key::PageDown),
                    // Insert (2~) and whatever else: nothing to do.
                    _ => None,
                }
            }
        }
    }

    fn ground(&mut self, byte: u8) -> Option<Key> {
        // In the middle of a character, only its continuation bytes
        // belong; anything else means the character was cut short, and
        // what came of it is dropped.
        if self.need > 0 {
            if byte & 0xC0 == 0x80 {
                self.utf8[self.have] = byte;
                self.have += 1;
                if self.have < self.need {
                    return None;
                }
                let character = core::str::from_utf8(&self.utf8[..self.need]).ok().and_then(|s| s.chars().next());
                self.need = 0;
                return character.map(Key::Char);
            }
            self.need = 0;
        }
        match byte {
            b'\n' | b'\r' => Some(Key::Enter),
            0x08 | 0x7F => Some(Key::Backspace),
            b'\t' => Some(Key::Tab),
            0x1B => {
                self.state = State::Escape;
                None
            }
            1..=26 => Some(Key::Control(b'a' + byte - 1)),
            0x20..=0x7E => Some(Key::Char(byte as char)),
            // The first byte of a longer character: how long it says.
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
            _ => None,
        }
    }
}

/// What the program must do after a key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Nothing,
    /// Write `Editor::text` to the file, then call `saved`.
    Save,
    /// End: the text is saved, or the user said twice to drop it.
    Quit,
    /// Ctrl+Q with unsaved changes: not yet - the message says why,
    /// and another Ctrl+Q straight after quits.
    Warned,
}

/// Which rows of the view must be drawn again, counted from the top
/// of the view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Damage {
    None,
    /// `first` to `last`, both drawn.
    Rows { first: usize, last: usize },
    /// The view moved: every row.
    All,
}

/// The file isn't UTF-8, so it can't be shown or edited as text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NotText;

/// A place in the text: a line, and a column in it (0 = before the
/// first character, the line's length = after the last).
pub type Place = (usize, usize);

/// One change to the text, kept to be undone (J49): text put in at
/// `at`, or taken out from there - a line's end is '\n' in `text`. And
/// where the cursor was before it and after it, to put it back.
#[derive(Clone, Debug)]
struct Change {
    inserted: bool,
    at: Place,
    text: Vec<char>,
    before: Place,
    after: Place,
    /// Undone with the change before it, as one: a selection typed over
    /// is taken out and the key put in, and Ctrl+Z puts both back.
    with_previous: bool,
}

/// A question the editor asks (J49): what to find, which line to go
/// to. Keys answer it until Enter (or Escape, `cancel`) - or a program
/// asks it in a dialog of its own (K121: `asking`, `answer`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prompt {
    Find,
    GoTo,
}

/// How many changes are kept to undo; the oldest go first.
pub const UNDO_MAX: usize = 1000;

/// The text, the cursor, and the view of `rows` x `columns` cells.
pub struct Editor {
    lines: Vec<Vec<char>>,
    /// The cursor: a line and a column in it (0 = before the first
    /// character, `len` = after the last).
    row: usize,
    column: usize,
    /// The column Up and Down try to keep: going through a short line
    /// does not lose it. With wrapping, the column on the screen's row.
    wanted: usize,
    /// The view's first line and first column; with wrapping, the first
    /// line and which of its rows on the screen (`top_part`).
    top: usize,
    top_part: usize,
    left: usize,
    rows: usize,
    columns: usize,
    modified: bool,
    /// Ctrl+Q (or the close box) was pressed once with unsaved changes.
    quit_asked: bool,
    keys: Keys,
    damage: Damage,
    message: String,
    /// The other end of the selection, if there is one: the cursor is
    /// this end (J49).
    anchor: Option<Place>,
    /// Shift held, as the window was last told (`set_modifiers`): the
    /// moves then select.
    shift: bool,
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// How many changes the undo list held when the text was last as
    /// in the file; None if no undoing can get back there.
    saved_at: Option<usize>,
    /// The last change was a key typed, and the next may join it: one
    /// Ctrl+Z takes back a word typed, not a letter.
    typing: bool,
    /// Long lines shown on as many rows as they need, not cut (J49).
    wrap: bool,
    prompt: Option<Prompt>,
    answer: String,
    /// What was last searched for, for Ctrl+N.
    found: Vec<char>,
    /// What the last key did, said once (`take_action`): for the program
    /// to put in its log, where a test reads it.
    action: Option<&'static str>,
}

impl Editor {
    /// An empty text - a new file - shown in `rows` x `columns`.
    pub fn new(rows: usize, columns: usize) -> Editor {
        Editor {
            lines: vec![Vec::new()],
            row: 0,
            column: 0,
            wanted: 0,
            top: 0,
            top_part: 0,
            left: 0,
            rows: rows.max(1),
            columns: columns.max(1),
            modified: false,
            quit_asked: false,
            keys: Keys::new(),
            damage: Damage::All,
            message: String::new(),
            anchor: None,
            shift: false,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_at: Some(0),
            typing: false,
            wrap: false,
            prompt: None,
            answer: String::new(),
            found: Vec::new(),
            action: None,
        }
    }

    /// Replaces the text with a file's bytes, the cursor at the start.
    pub fn load(&mut self, bytes: &[u8]) -> Result<(), NotText> {
        let text = core::str::from_utf8(bytes).map_err(|_| NotText)?;
        self.lines = text.split('\n').map(|line| line.chars().collect()).collect();
        (self.row, self.column, self.wanted, self.top, self.top_part, self.left) = (0, 0, 0, 0, 0, 0);
        self.modified = false;
        self.quit_asked = false;
        self.damage = Damage::All;
        self.anchor = None;
        self.undo.clear();
        self.redo.clear();
        self.saved_at = Some(0);
        self.typing = false;
        Ok(())
    }

    /// The text as a file holds it: the lines joined by '\n'.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for (n, line) in self.lines.iter().enumerate() {
            if n > 0 {
                text.push('\n');
            }
            text.extend(line.iter());
        }
        text
    }

    /// The program wrote the text: it is no longer modified.
    pub fn saved(&mut self) {
        self.modified = false;
        self.quit_asked = false;
        self.saved_at = Some(self.undo.len());
        // What is typed next is a change of its own: undoing it comes
        // back to the text as saved.
        self.typing = false;
    }

    pub fn modified(&self) -> bool {
        self.modified
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The cursor's line and column in the text, from 0.
    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.column)
    }

    /// The view's first line, from 0.
    pub fn top(&self) -> usize {
        self.top
    }

    /// Whether long lines are wrapped (Ctrl+W).
    pub fn wrapping(&self) -> bool {
        self.wrap
    }

    /// The cursor in the view: (column, row). After every key the view
    /// has moved to keep the cursor in it.
    pub fn screen_cursor(&self) -> (usize, usize) {
        if self.wrap {
            let part = self.column / self.columns;
            (self.column - part * self.columns, self.rows_between((self.top, self.top_part), (self.row, part)))
        } else {
            (self.column - self.left, self.row - self.top)
        }
    }

    /// What row `row` of the view shows: at most `columns` characters,
    /// from the view's first column (or, wrapped, the part of its line
    /// on that row). Below the last line, nothing.
    pub fn visible(&self, row: usize) -> &[char] {
        match self.shown(row) {
            Some((line, start, end)) => &self.lines[line][start..end],
            None => &[],
        }
    }

    /// The columns of view row `row` that are selected, as a range of
    /// the view's columns; a selection that goes on past the line's end
    /// takes one more cell, for the line's end. None if none.
    pub fn selected(&self, row: usize) -> Option<(usize, usize)> {
        let (from, to) = self.selection()?;
        let (line, start, end) = self.shown_or_empty(row)?;
        let first = if line == from.0 { from.1.max(start) } else if line > from.0 { start } else { return None };
        let line_end_selected = line < to.0;
        let last = if line == to.0 {
            to.1.min(end)
        } else if line < to.0 {
            end
        } else {
            return None;
        };
        // The row's own end: the line's end shows on its last row only.
        let last_row_of_line = end == self.lines[line].len() && (!self.wrap || end - start < self.columns || end == start);
        let extra = usize::from(line_end_selected && last_row_of_line);
        let (first, last) = (first.max(start), last + extra);
        (first < last).then(|| (first - start, last - start))
    }

    /// The selection, its start first; None if nothing is selected.
    pub fn selection(&self) -> Option<(Place, Place)> {
        let anchor = self.anchor?;
        let cursor = (self.row, self.column);
        match anchor.cmp(&cursor) {
            core::cmp::Ordering::Less => Some((anchor, cursor)),
            core::cmp::Ordering::Greater => Some((cursor, anchor)),
            core::cmp::Ordering::Equal => None,
        }
    }

    /// The selected text, lines joined by '\n': what Copy gives.
    pub fn selected_text(&self) -> Option<String> {
        let (from, to) = self.selection()?;
        Some(self.between(from, to).into_iter().collect())
    }

    /// A line for the status bar, for the program to show: a question
    /// being answered, or what the last key did.
    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn set_message(&mut self, message: &str) {
        self.message.clear();
        self.message.push_str(message);
    }

    /// What the last keys did that is worth saying - "undone", "redone",
    /// "found", "not found", "went to a line", "wrapped", "cut" - once.
    pub fn take_action(&mut self) -> Option<&'static str> {
        self.action.take()
    }

    /// The rows changed since the last call.
    pub fn take_damage(&mut self) -> Damage {
        core::mem::replace(&mut self.damage, Damage::None)
    }

    /// Marks the cursor's row for drawing: for when only its look
    /// changes, as when the window gains or loses the focus.
    pub fn touch_cursor(&mut self) {
        self.touch(self.row);
    }

    /// The modifier keys held (`gui::protocol::SHIFT`...), from each key
    /// the window is told of: with Shift, the moves select.
    pub fn set_modifiers(&mut self, modifiers: u8) {
        self.shift = modifiers & crate::protocol::SHIFT != 0;
    }

    /// The next byte from the keyboard.
    pub fn feed(&mut self, byte: u8) -> Outcome {
        match self.keys.feed(byte) {
            Some(key) => self.command(key),
            None => Outcome::Nothing,
        }
    }

    /// A click on cell (`column`, `row`) of the view: the cursor goes
    /// there, or to the nearest place in the text. With Shift, the
    /// selection is stretched there.
    pub fn click(&mut self, column: usize, row: usize) {
        let before = (self.row, self.top, self.left);
        self.quit_asked = false;
        self.message.clear();
        self.prompt = None;
        self.typing = false;
        self.select_from((self.row, self.column), self.shift);
        let (line, start) = match self.shown_or_empty(row) {
            Some((line, start, _)) => (line, start),
            None => {
                let last = self.lines.len() - 1;
                (last, if self.wrap { self.lines[last].len() / self.columns * self.columns } else { self.left })
            }
        };
        self.row = line;
        self.column = (start + column).min(self.lines[self.row].len());
        self.wanted = if self.wrap { self.column % self.columns } else { self.column };
        self.follow(before);
    }

    /// The pointer dragged to cell (`column`, `row`), the button held
    /// since a click: the selection runs from where it was clicked.
    pub fn drag(&mut self, column: usize, row: usize) {
        let anchor = self.anchor.unwrap_or((self.row, self.column));
        let shift = core::mem::replace(&mut self.shift, false);
        self.click(column, row);
        self.shift = shift;
        if anchor != (self.row, self.column) {
            self.anchor = Some(anchor);
            self.damage = Damage::All;
        }
    }

    /// The close box: true if the window may close now. With unsaved
    /// changes, the first time only warns.
    pub fn close(&mut self) -> bool {
        if !self.modified || self.quit_asked {
            return true;
        }
        self.quit_asked = true;
        self.set_message("unsaved changes: close again to drop them");
        false
    }

    /// Escape: a question in the status line is dropped, else the
    /// selection.
    pub fn cancel(&mut self) {
        if self.prompt.take().is_some() {
            self.message.clear();
        } else if self.anchor.take().is_some() {
            self.damage = Damage::All;
        }
    }

    /// Text put in at once (a paste): one change, one Ctrl+Z.
    pub fn paste(&mut self, text: &str) {
        let before = (self.row, self.top, self.left);
        self.quit_asked = false;
        self.message.clear();
        let chars: Vec<char> = text.chars().filter(|&c| c == '\n' || c == '\t' || !c.is_control()).collect();
        let joined = self.delete_selection();
        if !chars.is_empty() {
            self.put(&chars, joined);
        }
        self.typing = false;
        self.wanted = self.column;
        self.follow(before);
    }

    /// Takes the selection out, and gives it (Cut).
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        let before = (self.row, self.top, self.left);
        self.delete_selection();
        self.typing = false;
        self.wanted = self.column;
        self.follow(before);
        Some(text)
    }

    /// One key.
    pub fn command(&mut self, key: Key) -> Outcome {
        if let Some(prompt) = self.prompt {
            self.answer_key(prompt, key);
            return Outcome::Nothing;
        }
        let before = (self.row, self.top, self.left);
        let asked = core::mem::replace(&mut self.quit_asked, false);
        self.message.clear();
        let mut outcome = Outcome::Nothing;
        let typing = core::mem::replace(&mut self.typing, false);
        let moving = matches!(key, Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown);
        if moving {
            self.select_from((self.row, self.column), self.shift);
        }
        match key {
            Key::Char(c) => self.type_char(c, typing),
            Key::Tab => {
                let joined = self.delete_selection();
                let spaces = vec![' '; TAB - self.column % TAB];
                self.put(&spaces, joined);
            }
            Key::Enter => {
                let joined = self.delete_selection();
                self.put(&['\n'], joined);
            }
            Key::Backspace => {
                if self.selection().is_some() {
                    self.delete_selection();
                } else if self.column > 0 {
                    self.remove((self.row, self.column - 1), (self.row, self.column), false);
                } else if self.row > 0 {
                    let end = self.lines[self.row - 1].len();
                    self.remove((self.row - 1, end), (self.row, 0), false);
                }
            }
            Key::Delete => {
                if self.selection().is_some() {
                    self.delete_selection();
                } else if self.column < self.lines[self.row].len() {
                    self.remove((self.row, self.column), (self.row, self.column + 1), false);
                } else if self.row + 1 < self.lines.len() {
                    self.remove((self.row, self.column), (self.row + 1, 0), false);
                }
            }
            Key::Left => {
                if self.column > 0 {
                    self.column -= 1;
                } else if self.row > 0 {
                    self.row -= 1;
                    self.column = self.lines[self.row].len();
                }
            }
            Key::Right => {
                if self.column < self.lines[self.row].len() {
                    self.column += 1;
                } else if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.column = 0;
                }
            }
            Key::Up => self.up(),
            Key::Down => self.down(),
            Key::Home => self.column = 0,
            Key::End => self.column = self.lines[self.row].len(),
            // A page is the view less one line, so the line that was
            // last stays in sight as the first: the view and the
            // cursor move together.
            Key::PageUp if self.wrap => {
                for _ in 0..self.page() {
                    self.up();
                }
            }
            Key::PageDown if self.wrap => {
                for _ in 0..self.page() {
                    self.down();
                }
            }
            Key::PageUp => {
                let page = self.page();
                self.top = self.top.saturating_sub(page);
                self.go_to(self.row.saturating_sub(page));
            }
            Key::PageDown => {
                let page = self.page();
                self.top = (self.top + page).min(self.lines.len() - 1);
                self.go_to(self.row + page);
            }
            Key::Control(b's') => outcome = Outcome::Save,
            Key::Control(b'q') => {
                if !self.modified || asked {
                    outcome = Outcome::Quit;
                } else {
                    self.quit_asked = true;
                    self.set_message("unsaved changes: ctrl+q again to drop them");
                    outcome = Outcome::Warned;
                }
            }
            Key::Control(b'z') => self.undo_one(),
            Key::Control(b'y') => self.redo_one(),
            Key::Control(b'a') => {
                self.anchor = Some((0, 0));
                self.row = self.lines.len() - 1;
                self.column = self.lines[self.row].len();
                self.damage = Damage::All;
            }
            Key::Control(b'f') => self.ask(Prompt::Find, "find: "),
            Key::Control(b'l') => self.ask(Prompt::GoTo, "go to line: "),
            Key::Control(b'n') => {
                let what = self.found.clone();
                self.find(&what);
            }
            Key::Control(b'w') => {
                self.wrap = !self.wrap;
                (self.left, self.top_part) = (0, 0);
                self.damage = Damage::All;
                self.set_message(if self.wrap { "long lines wrapped" } else { "long lines cut" });
                self.action = Some(if self.wrap { "wrapped" } else { "cut long lines" });
            }
            Key::Control(_) => {}
        }
        // Up, Down and the pages keep the column they were trying for;
        // everything else sets it to where the cursor now is.
        if !matches!(key, Key::Up | Key::Down | Key::PageUp | Key::PageDown) {
            self.wanted = if self.wrap { self.column % self.columns } else { self.column };
        }
        if moving && self.anchor.is_some() {
            self.damage = Damage::All;
        }
        self.follow(before);
        outcome
    }

    // ---- the question in the status line -------------------------------

    /// The question asked now, if one is: a program that asks it in a
    /// dialog (K121) gives the answer to `answer`, or drops it (`cancel`).
    pub fn asking(&self) -> Option<Prompt> {
        self.prompt
    }

    /// The question's answer, whole: what Enter does to the answer typed
    /// in the status line.
    pub fn answer(&mut self, answer: &str) {
        let Some(prompt) = self.prompt.take() else { return };
        self.answer.clear();
        self.message.clear();
        match prompt {
            Prompt::Find => {
                self.found = answer.chars().collect();
                let what = self.found.clone();
                self.find(&what);
            }
            Prompt::GoTo => match answer.trim().parse::<usize>() {
                Ok(line) if line >= 1 => {
                    let before = (self.row, self.top, self.left);
                    self.anchor = None;
                    self.row = (line - 1).min(self.lines.len() - 1);
                    self.column = 0;
                    self.wanted = 0;
                    self.follow(before);
                    self.damage = Damage::All;
                    self.action = Some("went to a line");
                }
                _ => self.set_message("no such line"),
            },
        }
    }

    fn ask(&mut self, prompt: Prompt, question: &str) {
        self.prompt = Some(prompt);
        self.answer.clear();
        self.set_message(question);
    }

    fn answer_key(&mut self, prompt: Prompt, key: Key) {
        let question = match prompt {
            Prompt::Find => "find: ",
            Prompt::GoTo => "go to line: ",
        };
        match key {
            Key::Char(c) if prompt == Prompt::Find || c.is_ascii_digit() => self.answer.push(c),
            Key::Backspace => {
                self.answer.pop();
            }
            Key::Enter => {
                let answer = core::mem::take(&mut self.answer);
                self.answer(&answer);
                return;
            }
            // Ctrl+G, or Escape (`cancel`): drop the question.
            Key::Control(b'g') => {
                self.prompt = None;
                self.message.clear();
                return;
            }
            _ => {}
        }
        self.message.clear();
        self.message.push_str(question);
        let answer = core::mem::take(&mut self.answer);
        self.message.push_str(&answer);
        self.answer = answer;
    }

    /// The next place `what` is, after the cursor (after the selection,
    /// if it is a match), round to the start: selected there.
    fn find(&mut self, what: &[char]) {
        if what.is_empty() {
            return;
        }
        let start = match self.selection() {
            Some((from, _)) => (from.0, from.1 + 1),
            None => (self.row, self.column),
        };
        // Every line from the cursor's on, round to the start, and the
        // cursor's line again up to where it began.
        let count = self.lines.len();
        for step in 0..=count {
            let line = (start.0 + step) % count;
            let text = &self.lines[line];
            if text.len() < what.len() {
                continue;
            }
            let lowest = if step == 0 { start.1 } else { 0 };
            let mut highest = text.len() - what.len();
            if step == count {
                match start.1.checked_sub(1) {
                    Some(before) => highest = highest.min(before),
                    None => continue,
                }
            }
            if let Some(at) = (lowest..=highest).find(|&at| text[at..at + what.len()] == *what) {
                let before = (self.row, self.top, self.left);
                self.anchor = Some((line, at));
                self.row = line;
                self.column = at + what.len();
                self.wanted = self.column;
                self.follow(before);
                self.damage = Damage::All;
                self.action = Some("found");
                return;
            }
        }
        self.action = Some("not found");
        let mut message = String::from("not found: ");
        message.extend(what.iter());
        self.set_message(&message);
    }

    // ---- changing the text: everything goes through `put` and `remove` --

    fn type_char(&mut self, c: char, typing: bool) {
        let joined = self.delete_selection();
        // A letter typed straight after another, where it ended, joins
        // its change: Ctrl+Z takes back the word. A space ends a word.
        let joins = typing && !joined && self.undo.last().is_some_and(|last| last.inserted && last.after == (self.row, self.column) && !last.text.ends_with(&[' ']));
        if joins {
            let at = (self.row, self.column);
            self.insert_at(at, &[c]);
            let change = self.undo.last_mut().expect("checked");
            change.text.push(c);
            change.after = (self.row, self.column);
            self.redo.clear();
        } else {
            self.put(&[c], joined);
        }
        self.typing = true;
    }

    /// Puts `text` in at the cursor, as a change of its own (or of the
    /// one before, `with_previous`).
    fn put(&mut self, text: &[char], with_previous: bool) {
        let before = (self.row, self.column);
        self.insert_at(before, text);
        self.record(Change { inserted: true, at: before, text: text.to_vec(), before, after: (self.row, self.column), with_previous });
    }

    /// Takes out `from` to `to`, the cursor left at `from`.
    fn remove(&mut self, from: Place, to: Place, with_previous: bool) {
        let before = (self.row, self.column);
        let text = self.delete_range(from, to);
        (self.row, self.column) = from;
        self.record(Change { inserted: false, at: from, text, before, after: from, with_previous });
    }

    /// Takes out the selection, if there is one: true if it did.
    fn delete_selection(&mut self) -> bool {
        let Some((from, to)) = self.selection() else {
            self.anchor = None;
            return false;
        };
        self.anchor = None;
        self.remove(from, to, false);
        self.damage = Damage::All;
        true
    }

    fn record(&mut self, change: Change) {
        self.modified = true;
        self.redo.clear();
        // The text as saved can't come back by undoing past here.
        if self.saved_at.is_some_and(|saved| saved > self.undo.len()) {
            self.saved_at = None;
        }
        self.undo.push(change);
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
            self.saved_at = self.saved_at.and_then(|saved| saved.checked_sub(1));
        }
    }

    fn undo_one(&mut self) {
        let mut undone = 0;
        while let Some(change) = self.undo.pop() {
            self.apply(&change, true);
            let with_previous = change.with_previous;
            self.redo.push(change);
            undone += 1;
            if !with_previous {
                break;
            }
        }
        if undone == 0 {
            self.set_message("nothing to undo");
        } else {
            self.action = Some("undone");
        }
        self.after_history();
    }

    fn redo_one(&mut self) {
        let mut first = true;
        while let Some(change) = self.redo.last() {
            if !first && !change.with_previous {
                break;
            }
            let change = self.redo.pop().expect("checked");
            self.apply(&change, false);
            self.undo.push(change);
            first = false;
        }
        if first {
            self.set_message("nothing to redo");
        } else {
            self.action = Some("redone");
        }
        self.after_history();
    }

    fn after_history(&mut self) {
        self.anchor = None;
        self.modified = self.saved_at != Some(self.undo.len());
        self.wanted = self.column;
        self.damage = Damage::All;
    }

    /// Does a change again (`backwards` false) or takes it back.
    fn apply(&mut self, change: &Change, backwards: bool) {
        if change.inserted != backwards {
            self.insert_at(change.at, &change.text);
        } else {
            let end = end_of(change.at, &change.text);
            self.delete_range(change.at, end);
        }
        (self.row, self.column) = if backwards { change.before } else { change.after };
    }

    /// Puts `text` in at `at`; the cursor ends after it.
    fn insert_at(&mut self, at: Place, text: &[char]) {
        let rest = self.lines[at.0].split_off(at.1);
        let mut line = at.0;
        for &c in text {
            if c == '\n' {
                line += 1;
                self.lines.insert(line, Vec::new());
            } else {
                self.lines[line].push(c);
            }
        }
        let column = self.lines[line].len();
        self.lines[line].extend(rest);
        if line == at.0 && !self.wrap {
            self.touch(at.0);
        } else {
            self.touch_from(at.0);
        }
        (self.row, self.column) = (line, column);
    }

    /// Takes out `from` to `to` (from first) and gives what it was.
    fn delete_range(&mut self, from: Place, to: Place) -> Vec<char> {
        let text = self.between(from, to);
        let tail = self.lines[to.0].split_off(to.1);
        self.lines[from.0].truncate(from.1);
        self.lines[from.0].extend(tail);
        self.lines.drain(from.0 + 1..=to.0);
        if from.0 == to.0 && !self.wrap {
            self.touch(from.0);
        } else {
            self.touch_from(from.0);
        }
        text
    }

    /// The text from `from` to `to`, a line's end as '\n'.
    fn between(&self, from: Place, to: Place) -> Vec<char> {
        let mut text = Vec::new();
        for line in from.0..=to.0 {
            let start = if line == from.0 { from.1 } else { 0 };
            let end = if line == to.0 { to.1 } else { self.lines[line].len() };
            text.extend_from_slice(&self.lines[line][start..end]);
            if line < to.0 {
                text.push('\n');
            }
        }
        text
    }

    /// Before a move: with Shift, the selection starts where the cursor
    /// is (if it has not started); without, it goes.
    fn select_from(&mut self, place: Place, shift: bool) {
        if shift {
            self.anchor.get_or_insert(place);
        } else if self.anchor.take().is_some() {
            self.damage = Damage::All;
        }
    }

    // ---- moving --------------------------------------------------------

    fn up(&mut self) {
        if self.wrap {
            let part = self.column / self.columns;
            if part > 0 {
                self.column = ((part - 1) * self.columns + self.wanted).min(self.lines[self.row].len());
            } else if self.row > 0 {
                self.row -= 1;
                let last = self.lines[self.row].len() / self.columns;
                self.column = (last * self.columns + self.wanted).min(self.lines[self.row].len());
            }
        } else {
            self.go_to(self.row.saturating_sub(1));
        }
    }

    fn down(&mut self) {
        if self.wrap {
            let part = self.column / self.columns;
            let len = self.lines[self.row].len();
            if part < len / self.columns {
                self.column = ((part + 1) * self.columns + self.wanted).min(len);
            } else if self.row + 1 < self.lines.len() {
                self.row += 1;
                self.column = self.wanted.min(self.lines[self.row].len());
            }
        } else {
            self.go_to(self.row + 1);
        }
    }

    /// To line `row` (or the last), as near the wanted column as it has.
    fn go_to(&mut self, row: usize) {
        self.row = row.min(self.lines.len() - 1);
        self.column = self.wanted.min(self.lines[self.row].len());
    }

    fn page(&self) -> usize {
        (self.rows - 1).max(1)
    }

    // ---- the view ------------------------------------------------------

    /// How many rows of the view line `line` takes: one, or wrapped, as
    /// many as its length needs - and one more for the cursor after a
    /// line that fills its last row exactly.
    fn parts(&self, line: usize) -> usize {
        if self.wrap {
            self.lines[line].len() / self.columns + 1
        } else {
            1
        }
    }

    /// The rows from (line, part) `from` down to `to`.
    fn rows_between(&self, from: (usize, usize), to: (usize, usize)) -> usize {
        if to <= from {
            return 0;
        }
        let mut rows = 0;
        let (mut line, mut part) = from;
        while (line, part) < to {
            part += 1;
            if part >= self.parts(line) {
                line += 1;
                part = 0;
            }
            rows += 1;
        }
        rows
    }

    /// View row `row`: its line, and the columns of it shown there. None
    /// below the last line.
    fn shown(&self, row: usize) -> Option<(usize, usize, usize)> {
        let (line, start, end) = self.shown_or_empty(row)?;
        Some((line, start, end))
    }

    fn shown_or_empty(&self, row: usize) -> Option<(usize, usize, usize)> {
        if self.wrap {
            let (mut line, mut part) = (self.top, self.top_part);
            for _ in 0..row {
                part += 1;
                if part >= self.parts(line) {
                    line += 1;
                    part = 0;
                }
                if line >= self.lines.len() {
                    return None;
                }
            }
            let len = self.lines.get(line)?.len();
            let start = (part * self.columns).min(len);
            Some((line, start, (start + self.columns).min(len)))
        } else {
            let line = self.top + row;
            let len = self.lines.get(line)?.len();
            let start = self.left.min(len);
            Some((line, start, len.min(self.left + self.columns)))
        }
    }

    /// Moves the view so the cursor is in it, and marks what must be
    /// drawn: everything if the view moved, else the row the cursor
    /// left and the row it is on.
    fn follow(&mut self, (row, top, left): (usize, usize, usize)) {
        if self.wrap {
            let here = (self.row, self.column / self.columns);
            let view = (self.top, self.top_part);
            if here < view {
                (self.top, self.top_part) = here;
            } else if self.rows_between(view, here) >= self.rows {
                // Back from the cursor's row by the view less one.
                let (mut line, mut part) = here;
                for _ in 0..self.rows - 1 {
                    if part > 0 {
                        part -= 1;
                    } else if line > 0 {
                        line -= 1;
                        part = self.parts(line) - 1;
                    }
                }
                (self.top, self.top_part) = (line, part);
            }
            if (self.top, self.top_part) != view || (self.top, self.left) != (top, left) {
                self.damage = Damage::All;
            } else {
                // Wrapped, a change in one line can move every row
                // under it; the rows are few.
                self.damage = Damage::All;
            }
            let _ = row;
            return;
        }
        if self.row < self.top {
            self.top = self.row;
        } else if self.row >= self.top + self.rows {
            self.top = self.row + 1 - self.rows;
        }
        if self.column < self.left {
            self.left = self.column;
        } else if self.column >= self.left + self.columns {
            self.left = self.column + 1 - self.columns;
        }
        if (self.top, self.left) != (top, left) {
            self.damage = Damage::All;
        } else {
            self.touch(row);
            self.touch(self.row);
        }
    }

    /// Line `line` must be drawn again, if it is in the view.
    fn touch(&mut self, line: usize) {
        if self.wrap {
            self.damage = Damage::All;
            return;
        }
        if let Some(row) = line.checked_sub(self.top).filter(|&row| row < self.rows) {
            self.mark(row, row);
        }
    }

    /// Line `line` and every one below it in the view: lines moved up
    /// or down.
    fn touch_from(&mut self, line: usize) {
        if self.wrap {
            self.damage = Damage::All;
            return;
        }
        let first = line.saturating_sub(self.top);
        if first < self.rows {
            self.mark(first, self.rows - 1);
        }
    }

    fn mark(&mut self, first: usize, last: usize) {
        self.damage = match self.damage {
            Damage::None => Damage::Rows { first, last },
            Damage::Rows { first: f, last: l } => Damage::Rows { first: f.min(first), last: l.max(last) },
            Damage::All => Damage::All,
        };
    }
}

/// Where text put in at `at` ends.
fn end_of(at: Place, text: &[char]) -> Place {
    match text.iter().rposition(|&c| c == '\n') {
        Some(last) => (at.0 + text.iter().filter(|&&c| c == '\n').count(), text.len() - last - 1),
        None => (at.0, at.1 + text.len()),
    }
}

/// The byte TheTaaJ's bitmap font draws for `c`: itself if it is
/// printable ASCII; a blank for any other character, which a TrueType
/// glyph is drawn over (`glyphs`, K43); '?' for a control character (a
/// tab or a stray escape in a line), which nothing draws.
pub fn glyph(c: char) -> u8 {
    if c == ' ' || c.is_ascii_graphic() {
        c as u8
    } else if c.is_control() {
        b'?'
    } else {
        b' '
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor holding `text`, shown 5 rows x 10 columns.
    fn editor(text: &str) -> Editor {
        let mut editor = Editor::new(5, 10);
        editor.load(text.as_bytes()).unwrap();
        editor.take_damage();
        editor
    }

    fn type_bytes(editor: &mut Editor, bytes: &[u8]) -> Vec<Outcome> {
        bytes.iter().map(|&b| editor.feed(b)).filter(|&o| o != Outcome::Nothing).collect()
    }

    fn keys(bytes: &[u8]) -> Vec<Key> {
        let mut keys = Keys::new();
        bytes.iter().filter_map(|&b| keys.feed(b)).collect()
    }

    #[test]
    fn the_keyboards_bytes_become_keys() {
        assert_eq!(keys(b"a\n\x08\t"), [Key::Char('a'), Key::Enter, Key::Backspace, Key::Tab]);
        assert_eq!(keys(b"\x1b[A\x1b[B\x1b[C\x1b[D"), [Key::Up, Key::Down, Key::Right, Key::Left]);
        assert_eq!(keys(b"\x1b[H\x1b[F\x1b[3~\x1b[5~\x1b[6~"), [Key::Home, Key::End, Key::Delete, Key::PageUp, Key::PageDown]);
        assert_eq!(keys(b"\x13\x11"), [Key::Control(b's'), Key::Control(b'q')]);
        // Insert means nothing; Escape alone means nothing, and the
        // key after it is still a key.
        assert_eq!(keys(b"\x1b[2~x\x1bq"), [Key::Char('x'), Key::Char('q')]);
    }

    #[test]
    fn characters_beyond_ascii_arrive_whole() {
        assert_eq!(keys("é€😀".as_bytes()), [Key::Char('é'), Key::Char('€'), Key::Char('😀')]);
        // Cut short: the broken one is dropped, the next byte is kept -
        // and a continuation byte after that cannot finish it.
        assert_eq!(keys(b"\xE2\x82a\xACb"), [Key::Char('a'), Key::Char('b')]);
        // A continuation byte alone is nothing.
        assert_eq!(keys(b"\x82b"), [Key::Char('b')]);
    }

    #[test]
    fn a_file_comes_back_byte_for_byte() {
        for text in ["", "one", "one\n", "one\ntwo", "\n\n", "tab\there é\n"] {
            let editor = editor(text);
            assert_eq!(editor.text(), text);
        }
        assert_eq!(Editor::new(5, 10).load(b"bad \xFF byte"), Err(NotText));
    }

    #[test]
    fn typing_inserts_at_the_cursor_and_marks_its_row() {
        let mut e = editor("ac");
        e.command(Key::Right);
        e.take_damage();
        type_bytes(&mut e, b"b");
        assert_eq!(e.text(), "abc");
        assert_eq!(e.cursor(), (0, 2));
        assert!(e.modified());
        assert_eq!(e.take_damage(), Damage::Rows { first: 0, last: 0 });
    }

    #[test]
    fn enter_splits_a_line_and_backspace_joins_it_again() {
        let mut e = editor("hello\nend");
        e.command(Key::Right);
        e.command(Key::Right);
        e.take_damage();
        e.command(Key::Enter);
        assert_eq!(e.text(), "he\nllo\nend");
        assert_eq!(e.cursor(), (1, 0));
        // Every row from the split down moved.
        assert_eq!(e.take_damage(), Damage::Rows { first: 0, last: 4 });
        e.command(Key::Backspace);
        assert_eq!(e.text(), "hello\nend");
        assert_eq!(e.cursor(), (0, 2));
        // At the very start, Backspace changes nothing.
        let mut e = editor("x");
        e.command(Key::Backspace);
        assert!(!e.modified());
    }

    #[test]
    fn delete_removes_under_the_cursor_or_joins_the_next_line() {
        let mut e = editor("ab\ncd");
        e.command(Key::Delete);
        assert_eq!(e.text(), "b\ncd");
        e.command(Key::End);
        e.command(Key::Delete);
        assert_eq!(e.text(), "bcd");
        e.command(Key::End);
        e.command(Key::Delete);
        assert_eq!(e.text(), "bcd");
    }

    #[test]
    fn tab_inserts_spaces_to_the_next_stop() {
        let mut e = editor("ab");
        e.command(Key::End);
        e.command(Key::Tab);
        assert_eq!(e.text(), "ab  ");
        e.command(Key::Tab);
        assert_eq!(e.text(), "ab      ");
    }

    #[test]
    fn up_and_down_keep_the_column_through_a_short_line() {
        let mut e = editor("long line\nab\nanother line");
        for _ in 0..7 {
            e.command(Key::Right);
        }
        e.command(Key::Down);
        assert_eq!(e.cursor(), (1, 2));
        e.command(Key::Down);
        assert_eq!(e.cursor(), (2, 7));
        e.command(Key::Down);
        assert_eq!(e.cursor(), (2, 7));
        // Left sets a new column to keep.
        e.command(Key::Left);
        e.command(Key::Up);
        e.command(Key::Up);
        assert_eq!(e.cursor(), (0, 6));
    }

    #[test]
    fn left_and_right_cross_line_ends() {
        let mut e = editor("ab\ncd");
        e.command(Key::End);
        e.command(Key::Right);
        assert_eq!(e.cursor(), (1, 0));
        e.command(Key::Left);
        assert_eq!(e.cursor(), (0, 2));
        e.command(Key::Home);
        e.command(Key::Left);
        assert_eq!(e.cursor(), (0, 0));
    }

    #[test]
    fn the_view_follows_the_cursor_down_and_back() {
        let text: Vec<String> = (1..=12).map(|n| alloc::format!("line {n}")).collect();
        let mut e = editor(&text.join("\n"));
        for _ in 0..3 {
            e.command(Key::Down);
        }
        e.take_damage();
        e.command(Key::Down);
        assert_eq!(e.top(), 0);
        assert_eq!(e.take_damage(), Damage::Rows { first: 3, last: 4 });
        e.command(Key::Down);
        assert_eq!((e.top(), e.screen_cursor()), (1, (0, 4)));
        assert_eq!(e.take_damage(), Damage::All);
        assert_eq!(e.visible(0), "line 2".chars().collect::<Vec<_>>());
        for _ in 0..5 {
            e.command(Key::Up);
        }
        assert_eq!((e.top(), e.cursor()), (0, (0, 0)));
    }

    #[test]
    fn pages_move_the_view_and_the_cursor_together() {
        let text: Vec<String> = (1..=12).map(|n| alloc::format!("{n}")).collect();
        let mut e = editor(&text.join("\n"));
        e.command(Key::PageDown);
        // 5 rows: a page is 4 lines.
        assert_eq!((e.top(), e.cursor()), (4, (4, 0)));
        e.command(Key::PageDown);
        e.command(Key::PageDown);
        // The last line, and the view does not run past it.
        assert_eq!((e.top(), e.cursor()), (11, (11, 0)));
        assert_eq!(e.visible(1), &[] as &[char]);
        e.command(Key::PageUp);
        assert_eq!((e.top(), e.cursor()), (7, (7, 0)));
        for _ in 0..3 {
            e.command(Key::PageUp);
        }
        assert_eq!((e.top(), e.cursor()), (0, (0, 0)));
    }

    #[test]
    fn a_long_line_scrolls_sideways() {
        let mut e = editor("0123456789abcdef");
        e.command(Key::End);
        // 10 columns: the cursor after 'f' is in the last one.
        assert_eq!(e.screen_cursor(), (9, 0));
        assert_eq!(e.visible(0), "789abcdef".chars().collect::<Vec<_>>());
        e.command(Key::Home);
        assert_eq!(e.screen_cursor(), (0, 0));
        assert_eq!(e.visible(0).len(), 10);
    }

    #[test]
    fn save_and_quit() {
        let mut e = editor("x");
        assert_eq!(type_bytes(&mut e, b"\x11"), [Outcome::Quit]);
        type_bytes(&mut e, b"y");
        // Unsaved: the first Ctrl+Q only warns, and another key in
        // between starts that over.
        assert_eq!(type_bytes(&mut e, b"\x11"), [Outcome::Warned]);
        assert!(e.message().contains("unsaved"));
        assert_eq!(type_bytes(&mut e, b"\x1b[C\x11"), [Outcome::Warned]);
        assert_eq!(type_bytes(&mut e, b"\x11"), [Outcome::Quit]);
        // Saved, it quits at once.
        assert_eq!(type_bytes(&mut e, b"\x13"), [Outcome::Save]);
        e.saved();
        assert_eq!(type_bytes(&mut e, b"\x11"), [Outcome::Quit]);
    }

    #[test]
    fn the_close_box_asks_twice_only_with_unsaved_changes() {
        let mut e = editor("x");
        assert!(e.close());
        e.command(Key::Char('y'));
        assert!(!e.close());
        assert!(e.close());
    }

    #[test]
    fn a_click_puts_the_cursor_in_the_text() {
        let mut e = editor("abc\nde");
        e.click(1, 1);
        assert_eq!(e.cursor(), (1, 1));
        // Past a line's end, or below the last line: the nearest place.
        e.click(9, 0);
        assert_eq!(e.cursor(), (0, 3));
        e.click(9, 4);
        assert_eq!(e.cursor(), (1, 2));
    }

    #[test]
    fn only_printable_ascii_is_drawn_as_itself() {
        assert_eq!(glyph('a'), b'a');
        assert_eq!(glyph(' '), b' ');
        assert_eq!(glyph('é'), b' ', "drawn by a TrueType glyph");
        assert_eq!(glyph('\t'), b'?');
    }

    // ---- J49: undo, selection, copy and paste, search, go to line, wrap --

    fn shifted(e: &mut Editor, key: Key) {
        e.set_modifiers(crate::protocol::SHIFT);
        e.command(key);
        e.set_modifiers(0);
    }

    #[test]
    fn undo_takes_back_a_word_and_redo_does_it_again() {
        let mut e = editor("");
        type_bytes(&mut e, b"one two");
        assert_eq!(e.text(), "one two");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "one ", "the word typed after the space");
        assert_eq!(e.take_action(), Some("undone"));
        assert_eq!(e.take_action(), None, "said once");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "");
        assert!(!e.modified(), "back to the text as loaded");
        e.command(Key::Control(b'y'));
        assert_eq!(e.text(), "one ");
        assert_eq!(e.cursor(), (0, 4));
        e.command(Key::Control(b'y'));
        assert_eq!(e.text(), "one two");
        e.command(Key::Control(b'y'));
        assert_eq!(e.message(), "nothing to redo");
        e.take_action();
        e.command(Key::Control(b'y'));
        assert_eq!(e.take_action(), None, "nothing done, nothing said");
        let mut fresh = editor("x");
        fresh.command(Key::Control(b'z'));
        assert_eq!(fresh.message(), "nothing to undo");
        // A line split and joined again, each undone.
        let mut e = editor("ab");
        e.command(Key::Right);
        e.command(Key::Enter);
        e.command(Key::Backspace);
        e.command(Key::Backspace);
        assert_eq!(e.text(), "b");
        e.command(Key::Control(b'z'));
        e.command(Key::Control(b'z'));
        assert_eq!((e.text().as_str(), e.cursor()), ("a\nb", (1, 0)));
        e.command(Key::Control(b'z'));
        assert_eq!((e.text().as_str(), e.cursor()), ("ab", (0, 1)));
        assert!(!e.modified());
    }

    #[test]
    fn a_move_or_a_save_ends_a_word_and_undo_knows_the_saved_text() {
        let mut e = editor("");
        type_bytes(&mut e, b"ab");
        e.command(Key::Left);
        type_bytes(&mut e, b"x");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "ab", "x was a change of its own");
        type_bytes(&mut e, b"\x1b[Cc");
        e.saved();
        type_bytes(&mut e, b"d");
        assert!(e.modified());
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "abc");
        assert!(!e.modified(), "the text as saved");
        e.command(Key::Control(b'z'));
        assert!(e.modified(), "before the save");
        // A new change after undoing past the save: the saved text is
        // gone from the history, and stays modified.
        type_bytes(&mut e, b"z");
        e.command(Key::Control(b'z'));
        assert!(e.modified());
    }

    #[test]
    fn shift_and_the_arrows_select_and_typing_replaces_the_selection() {
        let mut e = editor("hello world\nnext");
        for _ in 0..6 {
            e.command(Key::Right);
        }
        shifted(&mut e, Key::End);
        assert_eq!(e.selection(), Some(((0, 6), (0, 11))));
        assert_eq!(e.selected_text().as_deref(), Some("world"));
        // In the view's columns: the cursor after 'd', column 11 of a
        // 10-column view, has scrolled it two to the right.
        assert_eq!(e.selected(0), Some((4, 9)));
        assert_eq!(e.selected(1), None);
        type_bytes(&mut e, b"there");
        assert_eq!(e.text(), "hello there\nnext");
        assert_eq!(e.selection(), None);
        // One Ctrl+Z: "there" out and "world" back, as before.
        e.command(Key::Control(b'z'));
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "hello world\nnext");
        // Backwards over a line's end: the end counts as one cell.
        let mut e = editor("ab\ncd");
        e.command(Key::Down);
        shifted(&mut e, Key::Left);
        shifted(&mut e, Key::Left);
        assert_eq!(e.selected_text().as_deref(), Some("b\n"));
        assert_eq!(e.selected(0), Some((1, 3)), "the b, and the line's end");
        e.command(Key::Backspace);
        assert_eq!(e.text(), "acd");
        // A move without Shift drops it; Escape too.
        shifted(&mut e, Key::Right);
        e.command(Key::Right);
        assert_eq!(e.selection(), None);
        shifted(&mut e, Key::Home);
        e.cancel();
        assert_eq!(e.selection(), None);
    }

    #[test]
    fn select_all_cut_and_paste() {
        let mut e = editor("one\ntwo");
        e.command(Key::Control(b'a'));
        assert_eq!(e.selected_text().as_deref(), Some("one\ntwo"));
        assert_eq!(e.cut().as_deref(), Some("one\ntwo"));
        assert_eq!(e.text(), "");
        assert_eq!(e.cut(), None, "nothing selected");
        e.paste("x\ny\tz\u{7}");
        assert_eq!(e.text(), "x\ny\tz", "control bytes left out, but not \\n or \\t");
        assert_eq!(e.cursor(), (1, 3));
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "", "a paste is one change");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "one\ntwo");
    }

    #[test]
    fn a_drag_selects_from_where_it_was_clicked() {
        let mut e = editor("abcdef\nghij");
        e.click(1, 0);
        e.drag(3, 1);
        assert_eq!(e.selected_text().as_deref(), Some("bcdef\nghi"));
        e.click(0, 0);
        assert_eq!(e.selection(), None);
        // A click with Shift stretches the selection.
        e.set_modifiers(crate::protocol::SHIFT);
        e.click(2, 1);
        assert_eq!(e.selection(), Some(((0, 0), (1, 2))));
    }

    #[test]
    fn find_selects_the_next_match_round_to_the_start() {
        let mut e = editor("cat dog\nbird cat\nfish");
        type_bytes(&mut e, b"\x06cat");
        assert_eq!(e.message(), "find: cat");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.selection(), Some(((0, 0), (0, 3))));
        assert_eq!(e.take_action(), Some("found"));
        assert_eq!(e.message(), "");
        type_bytes(&mut e, b"\x0e");
        assert_eq!(e.selection(), Some(((1, 5), (1, 8))), "Ctrl+N: the next");
        type_bytes(&mut e, b"\x0e");
        assert_eq!(e.selection(), Some(((0, 0), (0, 3))), "round to the start");
        type_bytes(&mut e, b"\x06cow\n");
        assert_eq!(e.message(), "not found: cow");
        assert_eq!(e.take_action(), Some("not found"));
        // Backspace edits the question; Ctrl+G drops it, and the keys
        // edit the text again.
        type_bytes(&mut e, b"\x06ab\x08");
        assert_eq!(e.message(), "find: a");
        type_bytes(&mut e, b"\x07");
        assert_eq!(e.message(), "");
        assert!(!e.modified(), "nothing typed went into the text");
    }

    #[test]
    fn go_to_a_line() {
        let text: Vec<String> = (1..=30).map(|n| alloc::format!("line {n}")).collect();
        let mut e = editor(&text.join("\n"));
        type_bytes(&mut e, b"\x0c2x0\n");
        assert_eq!(e.cursor(), (19, 0), "only digits are taken");
        assert_eq!(e.take_action(), Some("went to a line"));
        assert!(e.top() <= 19 && 19 < e.top() + 5);
        type_bytes(&mut e, b"\x0c999\n");
        assert_eq!(e.cursor(), (29, 0), "past the end: the last line");
        type_bytes(&mut e, b"\x0c\n");
        assert_eq!(e.message(), "no such line");
        e.cancel();
    }

    #[test]
    fn a_question_is_answered_from_a_dialog() {
        // K121: the program asks it in a dialog with a field, and gives
        // the answer whole.
        let mut e = editor("cat dog\nbird cat\nfish");
        assert_eq!(e.asking(), None);
        type_bytes(&mut e, b"\x06");
        assert_eq!(e.asking(), Some(Prompt::Find));
        e.answer("bird");
        assert_eq!(e.asking(), None);
        assert_eq!(e.selection(), Some(((1, 0), (1, 4))));
        type_bytes(&mut e, b"\x0c");
        assert_eq!(e.asking(), Some(Prompt::GoTo));
        e.answer(" 3 ");
        assert_eq!(e.cursor(), (2, 0));
        type_bytes(&mut e, b"\x0c");
        e.answer("three");
        assert_eq!(e.message(), "no such line");
        // Not asked: an answer does nothing; Escape drops a question.
        e.answer("1");
        assert_eq!(e.cursor(), (2, 0));
        type_bytes(&mut e, b"\x06");
        e.cancel();
        assert_eq!(e.asking(), None);
        assert!(!e.modified());
    }

    #[test]
    fn long_lines_wrap_onto_rows_of_their_own() {
        // 10 columns: 23 characters take three rows.
        let mut e = editor("0123456789abcdefghijKLM\nshort");
        e.command(Key::Control(b'w'));
        assert!(e.wrapping());
        assert_eq!(e.take_action(), Some("wrapped"));
        assert_eq!(e.visible(0), "0123456789".chars().collect::<Vec<_>>());
        assert_eq!(e.visible(1), "abcdefghij".chars().collect::<Vec<_>>());
        assert_eq!(e.visible(2), "KLM".chars().collect::<Vec<_>>());
        assert_eq!(e.visible(3), "short".chars().collect::<Vec<_>>());
        // Down goes a row on the screen, keeping the column.
        e.command(Key::Right);
        e.command(Key::Right);
        e.command(Key::Down);
        assert_eq!((e.cursor(), e.screen_cursor()), ((0, 12), (2, 1)));
        e.command(Key::Down);
        assert_eq!(e.cursor(), (0, 22));
        e.command(Key::Down);
        assert_eq!(e.cursor(), (1, 2));
        e.command(Key::Up);
        assert_eq!(e.screen_cursor(), (2, 2));
        // A click on the second row of the long line.
        e.click(4, 1);
        assert_eq!(e.cursor(), (0, 14));
        // The end of the long line: no sideways scrolling.
        e.command(Key::End);
        assert_eq!(e.screen_cursor(), (3, 2));
        // Off again: cut, scrolled sideways to the cursor at the end.
        e.command(Key::Control(b'w'));
        assert!(!e.wrapping());
        assert_eq!(e.visible(0), "efghijKLM".chars().collect::<Vec<_>>());
        e.command(Key::Home);
        assert_eq!(e.visible(1), "short".chars().collect::<Vec<_>>());
    }

    #[test]
    fn wrapped_the_view_follows_the_cursor_by_rows() {
        let line = "x".repeat(25);
        let text: Vec<&str> = (0..4).map(|_| line.as_str()).collect();
        let mut e = editor(&text.join("\n"));
        e.command(Key::Control(b'w'));
        // Each line is three rows; five rows show; the fourth line's
        // first row is the tenth.
        for _ in 0..9 {
            e.command(Key::Down);
        }
        assert_eq!(e.cursor().0, 3);
        assert_eq!(e.screen_cursor().1, 4, "on the view's last row");
        assert_eq!(e.visible(4).len(), 10);
        e.command(Key::PageUp);
        assert_eq!(e.screen_cursor().1, 0);
    }

    #[test]
    fn where_inserted_text_ends() {
        assert_eq!(end_of((2, 3), &['a', 'b']), (2, 5));
        assert_eq!(end_of((2, 3), &['a', '\n', 'b', 'c']), (3, 2));
        assert_eq!(end_of((0, 1), &['\n', '\n']), (2, 0));
    }
}
