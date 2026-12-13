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
//!
//! On the screen a character is not always one cell (K117): a Chinese
//! one takes two, an accent or a vowel sign none - it is drawn with the
//! letter before it, as one cluster (`script::cluster`). So the cursor
//! moves by clusters, wrapped lines break between them, and the view's
//! columns (`left`, `wanted`, a click) are cells. The cursor's column is
//! still an index in the line, always where a cluster starts; Backspace
//! takes off one character (a vowel sign, then its consonant), Delete a
//! whole cluster. A line of characters below U+0300 - most text - takes
//! the short way: one character, one cell.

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
    /// After ESC [ NUMBER ;: the modifier's digits, passed over.
    Modifier(u8),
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
            State::Modifier(number) => {
                if byte.is_ascii_digit() {
                    return None;
                }
                self.state = State::Csi(number);
                self.feed(byte)
            }
            State::Csi(number) => {
                if byte.is_ascii_digit() {
                    self.state = State::Csi(number.saturating_mul(10).saturating_add(byte - b'0'));
                    return None;
                }
                if byte == b';' {
                    // Modifiers (ESC [ 1 ; 5 D, Ctrl+Left; ESC [ 3 ; 5 ~,
                    // Ctrl+Delete): the key is what counts here - the
                    // editor has Control from `set_modifiers`. The key's
                    // number is kept and the modifier's digits passed
                    // over: lineedit-words found ESC [ 3 ; 5 ~ read as
                    // 5 ~, Page Up.
                    self.state = State::Modifier(number);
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
    /// Ctrl+R (edit-1): what to replace...
    Replace,
    /// ...and with what (empty: taken out).
    ReplaceWith,
    /// A match selected: replace it (Enter), all of them (`a`), or stop
    /// (Escape) - `confirm`.
    Confirm,
}

/// What to do with the match selected while replacing (edit-1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Replace {
    /// This one, then on to the next.
    This,
    /// Every one in the text, from its start - one undo.
    All,
    /// No more.
    Stop,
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
    /// The column Up and Down try to keep, in cells: going through a
    /// short line does not lose it. With wrapping, the column on the
    /// screen's row.
    wanted: usize,
    /// The view's first line and first column (a cell); with wrapping,
    /// the first line and which of its rows on the screen (`top_part`).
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
    /// Control held (edit-6): the arrows, Backspace and Delete then go
    /// by words.
    control: bool,
    /// Alt held (edit-7): Up and Down then move the lines.
    alt: bool,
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
    /// What Ctrl+R replaces, and with what (edit-1).
    replacing: Vec<char>,
    replacement: Vec<char>,
    /// Where the replacing began, so it ends there once round the text
    /// (`next_to_replace`): a row and column, until it has gone on from
    /// the text's start; then counted from the text's end, as what is
    /// replaced before the place moves it but not what is after it.
    replace_from: (usize, usize),
    replace_round: bool,
    /// Find and replace take a pattern, not text (edit-8): Ctrl+T in
    /// their question turns it on and off. `\1`..`\9` in a replacement
    /// are the groups, `\0` the whole match.
    regex: bool,
    /// Set by `replace_all` when the pattern ran out of its work budget
    /// (`pattern::STEPS_DEFAULT`): why nothing was replaced.
    too_slow: Option<&'static str>,
    /// The work budget of one Find or Replace All, in the pattern
    /// matcher's thread steps: `pattern::STEPS_DEFAULT`, smaller in the
    /// (unoptimised) tests.
    steps: u64,
    /// What the last key did, said once (`take_action`): for the program
    /// to put in its log, where a test reads it.
    action: Option<&'static str>,
}

/// The cursor's place and its line's length (`Editor::spot`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Spot {
    pub row: usize,
    pub column: usize,
    pub length: usize,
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
            control: false,
            alt: false,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_at: Some(0),
            typing: false,
            wrap: false,
            prompt: None,
            answer: String::new(),
            found: Vec::new(),
            replacing: Vec::new(),
            replacement: Vec::new(),
            replace_from: (0, 0),
            replace_round: false,
            regex: false,
            too_slow: None,
            steps: pattern::STEPS_DEFAULT,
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

    /// Where the cursor is, for the screen reader (K127): its line and
    /// column, and that line's length - what `spoken` compares with.
    pub fn spot(&self) -> Spot {
        Spot { row: self.row, column: self.column, length: self.lines[self.row].len() }
    }

    /// What the screen reader says after a key (K127), the cursor having
    /// been at `before`: on another line, that line ("blank" if empty);
    /// one character typed, that character; the cursor moved along the
    /// line, the character it is on now ("end" past the last). Nothing
    /// if nothing moved.
    pub fn spoken(&self, before: Spot) -> Option<String> {
        let now = self.spot();
        let line = &self.lines[self.row];
        if now.row != before.row {
            if line.iter().all(|c| c.is_whitespace()) {
                return Some(String::from("blank"));
            }
            return Some(line.iter().collect());
        }
        if now.length == before.length + 1 && now.column == before.column + 1 {
            return Some(line[now.column - 1].into());
        }
        if now.column != before.column || now.length != before.length {
            return Some(match line.get(now.column) {
                Some(&c) => c.into(),
                None => String::from("end"),
            });
        }
        None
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
        let line = &self.lines[self.row];
        if self.wrap {
            let part = self.part_of(self.row, self.column);
            let start = self.starts(self.row)[part];
            (cells(line, start, self.column), self.rows_between((self.top, self.top_part), (self.row, part)))
        } else {
            let start = first_at(line, self.left);
            (cells(line, start, self.column.max(start)), self.row - self.top)
        }
    }

    /// What row `row` of the view shows: its line, and the characters
    /// of it there (start, end). None below the last line. For drawing a
    /// row whose clusters take more or less than a cell (K117).
    pub fn shown_at(&self, row: usize) -> Option<(usize, usize, usize)> {
        self.shown_or_empty(row)
    }

    /// What row `row` of the view shows: as many characters as fit in
    /// `columns` cells, from the view's first column (or, wrapped, the
    /// part of its line on that row). Below the last line, nothing.
    pub fn visible(&self, row: usize) -> &[char] {
        match self.shown(row) {
            Some((line, start, end)) => &self.lines[line][start..end],
            None => &[],
        }
    }

    /// The characters of view row `row` that are selected, as a range
    /// of `visible(row)`; a selection that goes on past the line's end
    /// takes one more, past the row's text, for the line's end. None if
    /// none. (For a line of one-cell characters, the view's columns.)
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
        let last_row_of_line = end == self.lines[line].len() && (!self.wrap || self.starts(line).last() == Some(&start));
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
        self.control = modifiers & crate::protocol::CONTROL != 0;
        self.alt = modifiers & crate::protocol::ALT != 0;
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
                (last, if self.wrap { *self.starts(last).last().expect("a part at least") } else { first_at(&self.lines[last], self.left) })
            }
        };
        self.row = line;
        self.column = if self.wrap { self.in_part(line, start, column) } else { index_at(&self.lines[line], start, column) };
        self.wanted = self.wanted_here();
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
        // Alt+Up and Down (edit-7) move lines, not the cursor: the
        // selection stays.
        let lines_moved = self.alt && matches!(key, Key::Up | Key::Down);
        let moving = !lines_moved && matches!(key, Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown);
        if moving {
            self.select_from((self.row, self.column), self.shift);
        }
        match key {
            Key::Char(c) => self.type_char(c, typing),
            // Shift+Tab (edit-4): the line, or the selected lines, a stop
            // back.
            Key::Tab if self.shift => self.outdent(),
            // Tab over several lines selected (edit-4): each a stop in.
            Key::Tab if self.selection().is_some_and(|(from, to)| from.0 != to.0) => self.indent(),
            Key::Tab => {
                let joined = self.delete_selection();
                let spaces = vec![' '; TAB - cells(&self.lines[self.row], 0, self.column) % TAB];
                self.put(&spaces, joined);
            }
            // Enter keeps the line's indentation (edit-4): the blanks it
            // starts with, as far as the cursor.
            Key::Enter => {
                let joined = self.delete_selection();
                let line = &self.lines[self.row];
                let blanks = line.iter().take(self.column).take_while(|&&c| c == ' ' || c == '\t').count();
                let mut text = vec!['\n'];
                text.extend_from_slice(&line[..blanks]);
                self.put(&text, joined);
            }
            // A word back (edit-6), or the line joined at its start.
            Key::Backspace if self.control && self.selection().is_none() && self.column > 0 => {
                let from = script::words::before(&self.lines[self.row], self.column);
                self.remove((self.row, from), (self.row, self.column), false);
            }
            // A word forward (edit-6), or the next line joined at the end.
            Key::Delete if self.control && self.selection().is_none() && self.column < self.lines[self.row].len() => {
                let to = script::words::after(&self.lines[self.row], self.column);
                self.remove((self.row, self.column), (self.row, to), false);
            }
            // In the indentation (edit-6): a stop forward, as far as the
            // spaces go - what Backspace does back (edit-5).
            Key::Delete if self.selection().is_none() && self.lines[self.row][..self.column].iter().all(|&c| c == ' ') && self.lines[self.row].get(self.column) == Some(&' ') => {
                let line = &self.lines[self.row];
                let spaces = line[self.column..].iter().take_while(|&&c| c == ' ').count();
                let gone = spaces.min(TAB - self.column % TAB);
                self.remove((self.row, self.column), (self.row, self.column + gone), false);
            }
            Key::Backspace => {
                if self.selection().is_some() {
                    self.delete_selection();
                } else if self.column > 0 && self.lines[self.row][..self.column].iter().all(|&c| c == ' ') {
                    // In the indentation (edit-5): back to the stop before,
                    // as Tab put it in.
                    let gone = (self.column - 1) % TAB + 1;
                    self.remove((self.row, self.column - gone), (self.row, self.column), false);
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
                    // The whole cluster: a letter with its accents.
                    let end = cluster_after(&self.lines[self.row], self.column);
                    self.remove((self.row, self.column), (self.row, end), false);
                } else if self.row + 1 < self.lines.len() {
                    self.remove((self.row, self.column), (self.row + 1, 0), false);
                }
            }
            // By words (edit-6): to the start of this word or the one
            // before; at a line's start, the end of the line above.
            Key::Left if self.control && self.column > 0 => self.column = script::words::before(&self.lines[self.row], self.column),
            // To the end of this word or the next.
            Key::Right if self.control && self.column < self.lines[self.row].len() => self.column = script::words::after(&self.lines[self.row], self.column),
            Key::Left => {
                if self.column > 0 {
                    self.column = cluster_before(&self.lines[self.row], self.column);
                } else if self.row > 0 {
                    self.row -= 1;
                    self.column = self.lines[self.row].len();
                }
            }
            Key::Right => {
                if self.column < self.lines[self.row].len() {
                    self.column = cluster_after(&self.lines[self.row], self.column);
                } else if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.column = 0;
                }
            }
            // The lines, or the selection's, copied below them (edit-7);
            // the cursor on the copy with Down, on the first with Up.
            Key::Up | Key::Down if lines_moved && self.shift => self.duplicate_lines(key == Key::Down),
            // The lines, or the selection's, one up or down (edit-7).
            Key::Up | Key::Down if lines_moved => self.move_lines(key == Key::Down),
            Key::Up => self.up(),
            Key::Down => self.down(),
            // Home (edit-5): to the first character after the line's
            // indentation; there, to the line's start.
            Key::Home => {
                let line = &self.lines[self.row];
                let first = line.iter().take_while(|&&c| c == ' ' || c == '\t').count();
                self.column = if self.column == first { 0 } else { first };
            }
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
            Key::Control(b'f') => self.ask(Prompt::Find, self.question(Prompt::Find)),
            Key::Control(b'l') => self.ask(Prompt::GoTo, "go to line: "),
            Key::Control(b'r') => self.ask(Prompt::Replace, self.question(Prompt::Replace)),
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
            self.wanted = self.wanted_here();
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
            Prompt::Replace => {
                // Nothing to look for would match everywhere, and
                // forever: refused.
                if answer.is_empty() {
                    self.set_message("nothing to replace");
                    self.action = Some("nothing to replace");
                    return;
                }
                let replacing: Vec<char> = answer.chars().collect();
                // A pattern refused is said now, not after "with:".
                if self.matcher(&replacing).is_none() {
                    return;
                }
                self.replacing = replacing;
                self.ask(Prompt::ReplaceWith, "with: ");
            }
            Prompt::ReplaceWith => {
                self.replacement = answer.chars().collect();
                self.replace_from = (self.row, self.column);
                self.replace_round = false;
                self.found = self.replacing.clone();
                self.next_to_replace();
            }
            Prompt::Confirm => self.confirm(match answer {
                "all" => Replace::All,
                "stop" => Replace::Stop,
                _ => Replace::This,
            }),
            Prompt::GoTo => match answer.trim().parse::<usize>() {
                Ok(line) if line >= 1 => {
                    self.go_to_place(line, None);
                }
                _ => self.set_message("no such line"),
            },
        }
    }

    /// The cursor to `line` and `column` (edit-3), both counted from 1 - not `go_to`, the pages' move:
    /// as near as the text allows - past the last line, the last; past a
    /// line's end, its end; 0 as 1 - and at a cluster's start, never
    /// between a letter and its marks. Where it went (from 1).
    pub fn go_to_place(&mut self, line: usize, column: Option<usize>) -> (usize, usize) {
        let before = (self.row, self.top, self.left);
        self.anchor = None;
        self.row = line.saturating_sub(1).min(self.lines.len() - 1);
        let text = &self.lines[self.row];
        let mut at = column.unwrap_or(1).saturating_sub(1).min(text.len());
        while at > 0 && at < text.len() && script::extends(text[at]) {
            at -= 1;
        }
        self.column = at;
        self.wanted = at;
        self.follow(before);
        self.damage = Damage::All;
        self.action = Some("went to a line");
        (self.row + 1, self.column + 1)
    }

    /// Find's and Replace's question: saying whether a pattern is asked
    /// for (edit-8).
    fn question(&self, prompt: Prompt) -> &'static str {
        match (prompt, self.regex) {
            (Prompt::Find, false) => "find: ",
            (Prompt::Find, true) => "find pattern: ",
            (_, false) => "replace: ",
            (_, true) => "replace pattern: ",
        }
    }

    /// What `what` matches with, as find and replace are set: text, or a
    /// pattern - None, said, if the pattern is refused.
    fn matcher<'a>(&mut self, what: &'a [char]) -> Option<Matcher<'a>> {
        if !self.regex {
            return Some(Matcher::Plain(what));
        }
        match pattern::Regex::new(what, !pattern::has_capitals(what)) {
            Ok(regex) => Some(Matcher::Pattern(regex)),
            Err(error) => {
                let mut message = String::from("pattern: ");
                message.push_str(error.describe());
                self.set_message(&message);
                self.action = Some("pattern refused");
                None
            }
        }
    }

    fn ask(&mut self, prompt: Prompt, question: &str) {
        self.prompt = Some(prompt);
        self.answer.clear();
        self.set_message(question);
    }

    fn answer_key(&mut self, prompt: Prompt, key: Key) {
        // Ctrl+T, asked what to find or replace: a pattern, or text
        // (edit-8) - said in the question.
        if key == Key::Control(b't') && matches!(prompt, Prompt::Find | Prompt::Replace) {
            self.regex = !self.regex;
            self.action = Some(if self.regex { "patterns" } else { "plain text" });
        }
        let question = match prompt {
            Prompt::Find => self.question(prompt),
            Prompt::GoTo => "go to line: ",
            Prompt::Replace => self.question(prompt),
            Prompt::ReplaceWith => "with: ",
            Prompt::Confirm => {
                // Not typed: a key each.
                match key {
                    Key::Enter => self.confirm(Replace::This),
                    Key::Char('a' | 'A') => self.confirm(Replace::All),
                    Key::Control(b'g') => self.confirm(Replace::Stop),
                    _ => {}
                }
                return;
            }
        };
        match key {
            Key::Char(c) if prompt != Prompt::GoTo || c.is_ascii_digit() => self.answer.push(c),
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

    /// The match selected while replacing (edit-1, `Prompt::Confirm`):
    /// replaced and on to the next, every one replaced, or no more.
    pub fn confirm(&mut self, choice: Replace) {
        self.prompt = None;
        self.message.clear();
        match choice {
            Replace::Stop => {
                self.anchor = None;
                self.damage = Damage::All;
                self.action = Some("replacing stopped");
            }
            Replace::This => {
                if let Some(replacement) = self.replacement_here() {
                    let before = (self.row, self.top, self.left);
                    let joined = self.delete_selection();
                    if !replacement.is_empty() {
                        self.put(&replacement, joined);
                    }
                    self.typing = false;
                    self.wanted = self.column;
                    self.follow(before);
                }
                // On from after what was put in: a replacement that holds
                // what is replaced is never looked in.
                self.next_to_replace();
            }
            Replace::All => {
                let count = self.replace_all();
                if let Some(why) = self.too_slow.take() {
                    self.action = Some("too slow");
                    self.set_message(why);
                    return;
                }
                self.action = Some("replaced all");
                self.set_message(&alloc::format!("replaced {count}"));
            }
        }
    }

    /// What the selection is replaced with, if it is (still) a match of
    /// what is replaced: the replacement - with a pattern, its groups put
    /// in (edit-8). None if it is not one.
    fn replacement_here(&mut self) -> Option<Vec<char>> {
        let (from, to) = self.selection()?;
        if from.0 != to.0 {
            return None;
        }
        let what = self.replacing.clone();
        let matcher = self.matcher(&what)?;
        let line = &self.lines[from.0];
        match matcher {
            Matcher::Plain(what) => {
                let chosen = &line[from.1..to.1];
                same(chosen, what).then(|| self.replacement.clone())
            }
            Matcher::Pattern(regex) => {
                let line = &self.lines[from.0];
                let found = regex.find_within(line, from.1, |at| whole_at(line, at), &mut self.steps.clone()).ok()??;
                (found.whole() == (from.1, to.1)).then(|| pattern::expand(&self.replacement, &found, line))
            }
        }
    }

    /// The next match of what is replaced, selected and asked about; or
    /// none left, said. Once round the text, no further than where it
    /// began: `find` goes round for ever, and what was put in may match
    /// again - "line" finds the "LINE" it was replaced with, in any case
    /// (edit64-test, night-b8: asked about the one match without end).
    fn next_to_replace(&mut self) {
        let what = self.replacing.clone();
        self.anchor = None;
        let (row, column) = (self.row, self.column);
        self.find(&what);
        if self.action == Some("found") {
            let found = self.anchor.unwrap_or((self.row, self.column));
            let from_end = |(row, column): (usize, usize)| (self.lines.len() - row, self.lines[row].len() - column);
            let mut over = false;
            if found < (row, column) {
                // Round to the start: a second time, or at the place it
                // began or after it, it has been everywhere.
                over = self.replace_round || found >= self.replace_from;
                if !self.replace_round {
                    self.replace_from = from_end(self.replace_from);
                    self.replace_round = true;
                }
            } else if self.replace_round {
                over = from_end(found) <= self.replace_from;
            }
            if !over {
                self.prompt = Some(Prompt::Confirm);
                self.set_message("replace? enter: this one, a: all, escape: stop");
                return;
            }
            // Back to where the last was put in, nothing selected.
            let before = (self.row, self.top, self.left);
            self.anchor = None;
            (self.row, self.column) = (row, column);
            self.wanted = column;
            self.follow(before);
            self.damage = Damage::All;
            self.set_message("nothing more to replace");
        }
        self.action = Some("nothing more to replace");
    }

    /// Every match in the text replaced, from its start, left to right:
    /// each looked for after the last one put in, so a replacement that
    /// holds what is replaced ("a" with "aa") is not replaced again, and
    /// it ends. Within a line - a match never spans a line's end - and
    /// whole clusters only (`matches_at`). One undo for them all. How
    /// many.
    fn replace_all(&mut self) -> usize {
        let what = self.replacing.clone();
        if what.is_empty() {
            return 0;
        }
        let Some(matcher) = self.matcher(&what) else { return 0 };
        let mut count = 0;
        // One work budget for the whole replace (edit-9, the
        // coordinator's review): a pattern that would take minutes on
        // this text stops it with nothing changed - the text is only
        // replaced below, once every line is done.
        let mut budget = self.steps;
        let mut lines: Vec<Vec<char>> = Vec::with_capacity(self.lines.len());
        for line in &self.lines {
            let mut out = Vec::with_capacity(line.len());
            let mut at = 0;
            match &matcher {
                Matcher::Plain(what) => {
                    while at < line.len() {
                        if matches_at(line, at, what) {
                            out.extend_from_slice(&self.replacement);
                            at += what.len();
                            count += 1;
                        } else {
                            out.push(line[at]);
                            at += 1;
                        }
                    }
                }
                // A pattern (edit-8): each match after the last one's
                // end, its groups put in the replacement; an empty match
                // is passed over (it would replace nothing with
                // something, everywhere).
                // One pass over the line (`pattern::Regex::replace_all`).
                Matcher::Pattern(regex) => match regex.replace_all(line, |at| whole_at(line, at), &self.replacement, &mut budget) {
                    Ok((new, replaced)) => {
                        out = new;
                        count += replaced;
                    }
                    Err(error) => {
                        self.too_slow = Some(error.describe());
                        return 0;
                    }
                },
            }
            lines.push(out);
        }
        if count == 0 {
            self.set_message("nothing to replace");
            return 0;
        }
        // As two changes undone as one: the whole text out, the new in.
        let before = (self.row, self.top, self.left);
        let (row, column) = (self.row, self.column);
        let last = self.lines.len() - 1;
        let end = (last, self.lines[last].len());
        self.anchor = None;
        self.remove((0, 0), end, false);
        let mut text: Vec<char> = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            if n > 0 {
                text.push('\n');
            }
            text.extend_from_slice(line);
        }
        (self.row, self.column) = (0, 0);
        self.put(&text, true);
        // The cursor where it was, as near as the new text allows.
        self.row = row.min(self.lines.len() - 1);
        self.column = column.min(self.lines[self.row].len());
        self.typing = false;
        self.wanted = self.column;
        self.follow(before);
        self.damage = Damage::All;
        count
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
        let Some(matcher) = self.matcher(what) else { return };
        // One work budget for the whole Find, every line (edit-9).
        let mut budget = self.steps;
        // Every line from the cursor's on, round to the start, and the
        // cursor's line again up to where it began.
        let count = self.lines.len();
        for step in 0..=count {
            let line = (start.0 + step) % count;
            let text = &self.lines[line];
            let lowest = if step == 0 { start.1 } else { 0 };
            // The last a match may start at.
            let mut highest = text.len();
            if step == count {
                match start.1.checked_sub(1) {
                    Some(before) => highest = highest.min(before),
                    None => continue,
                }
            }
            let found = match &matcher {
                Matcher::Plain(what) => {
                    if text.len() < what.len() || lowest > highest.min(text.len() - what.len()) {
                        None
                    } else {
                        (lowest..=highest.min(text.len() - what.len())).find(|&at| matches_at(text, at, what)).map(|at| (at, at + what.len()))
                    }
                }
                // The first match not empty (an empty one selects nothing,
                // and Ctrl+N would find it again and again), linear-time
                // (pattern/), whole clusters only.
                Matcher::Pattern(regex) => {
                    let mut from = lowest;
                    loop {
                        let found = match regex.find_within(text, from, |at| whole_at(text, at), &mut budget) {
                            Ok(found) => found.map(|found| found.whole()),
                            Err(error) => {
                                self.action = Some("too slow");
                                self.set_message(error.describe());
                                return;
                            }
                        };
                        match found {
                            Some((s, e)) if s == e && s < text.len() => from = s + 1,
                            Some((s, e)) if s < e && s <= highest => break Some((s, e)),
                            _ => break None,
                        }
                    }
                }
            };
            if let Some((at, end)) = found {
                let before = (self.row, self.top, self.left);
                self.anchor = Some((line, at));
                self.row = line;
                self.column = end;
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

    /// The lines Tab and Shift+Tab work on (edit-4): the selection's -
    /// not the last if the selection ends at its start - or the cursor's.
    fn indented_lines(&self) -> core::ops::RangeInclusive<usize> {
        match self.selection() {
            Some((from, to)) if to.0 > from.0 && to.1 == 0 => from.0..=to.0 - 1,
            Some((from, to)) => from.0..=to.0,
            None => self.row..=self.row,
        }
    }

    /// Each line selected a stop in (edit-4): TAB spaces at its start,
    /// empty lines left as they are. One undo for them all; the
    /// selection moved with its text.
    fn indent(&mut self) {
        let lines = self.indented_lines();
        let (cursor, anchor) = ((self.row, self.column), self.anchor);
        let mut count = 0;
        for line in lines.clone() {
            if self.lines[line].is_empty() {
                continue;
            }
            let spaces = [' '; TAB];
            self.insert_at((line, 0), &spaces);
            self.record(Change { inserted: true, at: (line, 0), text: spaces.to_vec(), before: cursor, after: cursor, with_previous: count > 0 });
            count += 1;
        }
        let moved = |(row, column): Place, this: &Self| if lines.contains(&row) && !this.lines[row].is_empty() { (row, column + TAB) } else { (row, column) };
        (self.row, self.column) = moved(cursor, self);
        self.anchor = anchor.map(|a| moved(a, self));
        self.redone_at(count);
        self.action = Some("indented");
        self.damage = Damage::All;
    }

    /// The cursor's line, or the selection's lines, one place up or down
    /// (edit-7, Alt+Up, Alt+Down): the line they pass taken round to
    /// the other side. The cursor and the selection go with them. At the
    /// first or last line, nothing. One undo: the lines' text taken out
    /// and put back in the new order.
    fn move_lines(&mut self, down: bool) {
        let lines = self.indented_lines();
        let (first, last) = (*lines.start(), *lines.end());
        if (!down && first == 0) || (down && last + 1 >= self.lines.len()) {
            return;
        }
        let (low, high) = if down { (first, last + 1) } else { (first - 1, last) };
        let mut order: Vec<Vec<char>> = self.lines[low..=high].to_vec();
        if down {
            let passed = order.pop().unwrap_or_default();
            order.insert(0, passed);
        } else {
            let passed = order.remove(0);
            order.push(passed);
        }
        let text = order.join(&'\n');
        let (cursor, anchor) = ((self.row, self.column), self.anchor);
        let end = self.lines[high].len();
        self.remove((low, 0), (high, end), false);
        self.put(&text, true);
        let shift = |(row, column): Place| if down { (row + 1, column) } else { (row - 1, column) };
        (self.row, self.column) = shift(cursor);
        self.anchor = anchor.map(shift);
        self.redone_at(2);
        self.action = Some("moved");
        self.damage = Damage::All;
    }

    /// The cursor's line, or the selection's lines, copied below them
    /// (edit-7, Alt+Shift+Down; Up the same, the cursor left on the
    /// first). One undo.
    fn duplicate_lines(&mut self, down: bool) {
        let lines = self.indented_lines();
        let (first, last) = (*lines.start(), *lines.end());
        let mut text = vec!['\n'];
        text.extend(self.lines[first..=last].join(&'\n'));
        let (cursor, anchor) = ((self.row, self.column), self.anchor);
        (self.row, self.column) = (last, self.lines[last].len());
        self.put(&text, false);
        let count = last - first + 1;
        let shift = |(row, column): Place| if down { (row + count, column) } else { (row, column) };
        (self.row, self.column) = shift(cursor);
        self.anchor = anchor.map(shift);
        self.redone_at(1);
        self.action = Some("duplicated");
        self.damage = Damage::All;
    }

    /// The last `changes` recorded (edit-4's lines) end with the cursor
    /// where it is now: a redo puts it there, as the change did.
    fn redone_at(&mut self, changes: usize) {
        let now = (self.row, self.column);
        let from = self.undo.len().saturating_sub(changes);
        for change in &mut self.undo[from..] {
            change.after = now;
        }
    }

    /// Each line selected, or the cursor's, a stop out (edit-4): a tab
    /// at its start taken out, or up to TAB spaces. One undo.
    fn outdent(&mut self) {
        let lines = self.indented_lines();
        let (cursor, anchor) = ((self.row, self.column), self.anchor);
        let mut taken: Vec<(usize, usize)> = Vec::new();
        for line in lines {
            let text = &self.lines[line];
            let n = if text.first() == Some(&'\t') { 1 } else { text.iter().take(TAB).take_while(|&&c| c == ' ').count() };
            if n == 0 {
                continue;
            }
            let gone = self.delete_range((line, 0), (line, n));
            self.record(Change { inserted: false, at: (line, 0), text: gone, before: cursor, after: cursor, with_previous: !taken.is_empty() });
            taken.push((line, n));
        }
        if taken.is_empty() {
            return;
        }
        let moved = |(row, column): Place| match taken.iter().find(|(line, _)| *line == row) {
            Some((_, n)) => (row, column.saturating_sub(*n)),
            None => (row, column),
        };
        (self.row, self.column) = moved(cursor);
        self.anchor = anchor.map(moved);
        self.redone_at(taken.len());
        self.action = Some("outdented");
        self.damage = Damage::All;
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
            let part = self.part_of(self.row, self.column);
            if part > 0 {
                let start = self.starts(self.row)[part - 1];
                self.column = self.in_part(self.row, start, self.wanted);
            } else if self.row > 0 {
                self.row -= 1;
                let start = *self.starts(self.row).last().expect("a part at least");
                self.column = self.in_part(self.row, start, self.wanted);
            }
        } else {
            self.go_to(self.row.saturating_sub(1));
        }
    }

    fn down(&mut self) {
        if self.wrap {
            let part = self.part_of(self.row, self.column);
            let starts = self.starts(self.row);
            if part + 1 < starts.len() {
                self.column = self.in_part(self.row, starts[part + 1], self.wanted);
            } else if self.row + 1 < self.lines.len() {
                self.row += 1;
                self.column = self.in_part(self.row, 0, self.wanted);
            }
        } else {
            self.go_to(self.row + 1);
        }
    }

    /// To line `row` (or the last), as near the wanted column as it has.
    fn go_to(&mut self, row: usize) {
        self.row = row.min(self.lines.len() - 1);
        self.column = index_at(&self.lines[self.row], 0, self.wanted);
    }

    /// The column, in cells, the cursor is at: on its row of the screen
    /// when wrapping, in its line when not.
    fn wanted_here(&self) -> usize {
        let line = &self.lines[self.row];
        if self.wrap {
            let start = self.starts(self.row)[self.part_of(self.row, self.column)];
            cells(line, start, self.column)
        } else {
            cells(line, 0, self.column)
        }
    }

    /// Wrapped, where line `line`'s rows on the screen start: the first
    /// at 0, each next where the one before has no room for the next
    /// cluster - and one more, empty, after a line that fills its last
    /// row exactly, for the cursor at its end.
    fn starts(&self, line: usize) -> Vec<usize> {
        let text = &self.lines[line];
        if plain(text) {
            return (0..=text.len() / self.columns).map(|part| part * self.columns).collect();
        }
        let mut starts = vec![0];
        let mut used = 0;
        let mut start = 0;
        while start < text.len() {
            let end = script::cluster::end(text, start);
            let width = script::cluster::width(&text[start..end]);
            if used + width > self.columns && used > 0 {
                starts.push(start);
                used = 0;
            }
            used += width;
            start = end;
        }
        if used >= self.columns {
            starts.push(text.len());
        }
        starts
    }

    /// Wrapped, which of line `line`'s rows `column` is on.
    fn part_of(&self, line: usize, column: usize) -> usize {
        self.starts(line).iter().rposition(|&start| start <= column).unwrap_or(0)
    }

    /// Wrapped, the place on line `line`'s row that starts at `start`
    /// nearest `cell` cells in: never past the row (its end is the next
    /// row's start), unless it is the line's last.
    fn in_part(&self, line: usize, start: usize, cell: usize) -> usize {
        let text = &self.lines[line];
        let starts = self.starts(line);
        let end = starts.iter().copied().find(|&s| s > start).unwrap_or(text.len());
        let at = index_at(text, start, cell).min(end);
        if at == end && end < text.len() && at > start {
            cluster_before(text, end)
        } else {
            at
        }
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
            self.starts(line).len()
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
            let text = self.lines.get(line)?;
            let starts = self.starts(line);
            let start = starts.get(part).copied().unwrap_or(text.len());
            Some((line, start, starts.get(part + 1).copied().unwrap_or(text.len())))
        } else {
            let line = self.top + row;
            let text = self.lines.get(line)?;
            let start = first_at(text, self.left);
            Some((line, start, fit(text, start, self.columns)))
        }
    }

    /// Moves the view so the cursor is in it, and marks what must be
    /// drawn: everything if the view moved, else the row the cursor
    /// left and the row it is on.
    fn follow(&mut self, (row, top, left): (usize, usize, usize)) {
        if self.wrap {
            let here = (self.row, self.part_of(self.row, self.column));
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
        // In cells: the cursor's, and the cluster's under it (one past
        // the end).
        let text = &self.lines[self.row];
        let at = cells(text, 0, self.column);
        let width = if self.column < text.len() { cells(text, self.column, cluster_after(text, self.column)) } else { 1 };
        if at < self.left {
            self.left = at;
        } else if at + width > self.left + self.columns {
            self.left = at + width - self.columns; // past the edge, so at + width > columns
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

// ---- cells and clusters (K117) ---------------------------------------------

/// Whether every character of `line` is one cell and a cluster of its
/// own: all below U+0300, where the combining marks start.
fn plain(line: &[char]) -> bool {
    line.iter().all(|&c| (c as u32) < 0x0300)
}

/// Where the cluster before place `at` starts.
fn cluster_before(line: &[char], at: usize) -> usize {
    if plain(line) {
        return at.saturating_sub(1);
    }
    let mut start = 0;
    loop {
        let end = script::cluster::end(line, start);
        if end >= at || end >= line.len() {
            return start;
        }
        start = end;
    }
}

/// Where the cluster at place `at` ends.
fn cluster_after(line: &[char], at: usize) -> usize {
    if plain(line) || at >= line.len() {
        return (at + 1).min(line.len());
    }
    script::cluster::end(line, at)
}

/// The cells `line[from..to]` takes on the screen (`from` where a
/// cluster starts).
fn cells(line: &[char], from: usize, to: usize) -> usize {
    if plain(line) {
        return to.saturating_sub(from);
    }
    let mut total = 0;
    let mut start = from;
    while start < to.min(line.len()) {
        let end = script::cluster::end(line, start);
        total += script::cluster::width(&line[start..end]);
        start = end;
    }
    total
}

/// The place `cell` cells after `from`: the start of the cluster in
/// that cell, or the line's end.
fn index_at(line: &[char], from: usize, cell: usize) -> usize {
    if plain(line) {
        return (from + cell).min(line.len());
    }
    let (mut used, mut start) = (0, from);
    while start < line.len() {
        let end = script::cluster::end(line, start);
        let width = script::cluster::width(&line[start..end]);
        if used + width > cell {
            return start;
        }
        used += width;
        start = end;
    }
    line.len()
}

/// The first cluster at least `cell` cells into the line: where a view
/// scrolled sideways starts (a wide character cut by its edge is left
/// out).
fn first_at(line: &[char], cell: usize) -> usize {
    if plain(line) {
        return cell.min(line.len());
    }
    let (mut used, mut start) = (0, 0);
    while start < line.len() && used < cell {
        let end = script::cluster::end(line, start);
        used += script::cluster::width(&line[start..end]);
        start = end;
    }
    start
}

/// How far from `from` the clusters fit in `columns` cells.
fn fit(line: &[char], from: usize, columns: usize) -> usize {
    if plain(line) {
        return line.len().min(from + columns).max(from.min(line.len()));
    }
    let (mut used, mut start) = (0, from);
    while start < line.len() {
        let end = script::cluster::end(line, start);
        let width = script::cluster::width(&line[start..end]);
        if used + width > columns {
            break;
        }
        used += width;
        start = end;
    }
    start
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


/// A number of a place (edit-3): digits only, at most 19 of them -
/// more is past any text, so it is the most there is.
fn place_number(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(text.parse::<usize>().unwrap_or(usize::MAX))
}

/// A file's name with a place after it (edit-3), as compilers and grep
/// write them: `NAME:LINE` or `NAME:LINE:COLUMN`. None if there are no
/// numbers at its end, or nothing before them. The name is not looked
/// at: whether it, or the whole, is a file is the caller's to find.
pub fn split_place(name: &str) -> Option<(&str, usize, Option<usize>)> {
    let (rest, last) = name.rsplit_once(':')?;
    let last = place_number(last)?;
    let (base, line, column) = match rest.rsplit_once(':') {
        Some((base, line)) if place_number(line).is_some() => (base, place_number(line)?, Some(last)),
        _ => (rest, last, None),
    };
    (!base.is_empty()).then_some((base, line, column))
}

/// `+LINE` or `+LINE:COLUMN` (edit-3): `edit +12 FILE`, as vi takes it.
pub fn place_argument(argument: &str) -> Option<(usize, Option<usize>)> {
    let place = argument.strip_prefix('+')?;
    match place.split_once(':') {
        Some((line, column)) => Some((place_number(line)?, Some(place_number(column)?))),
        None => Some((place_number(place)?, None)),
    }
}

/// How find and replace match (edit-8): the text asked for, or a
/// pattern.
enum Matcher<'a> {
    Plain(&'a [char]),
    Pattern(pattern::Regex),
}

/// Whether a match may start or end at `at` in `line`: a cluster's edge
/// (as `matches_at`'s rule), never between a letter and its marks.
fn whole_at(line: &[char], at: usize) -> bool {
    at == 0 || line.get(at).is_none_or(|&c| !script::extends(c))
}

/// Whether `text` is `what` (edit-2's smart case, as `matches_at`).
fn same(text: &[char], what: &[char]) -> bool {
    if text.len() != what.len() {
        return false;
    }
    if what.iter().any(|c| c.is_uppercase()) {
        return text == what;
    }
    text.iter().zip(what).all(|(&a, &b)| a == b || a.to_lowercase().eq(b.to_lowercase()))
}

/// Whether `what` is in `line` at `at` (edit-1): the same characters,
/// and whole clusters - not a letter whose accent follows as a mark of
/// its own ("e" is not found in "e\u{301}", é written in two), nor from
/// the middle of one unless what is looked for begins with a mark.
///
/// Smart case (edit-2): `what` with no capital letter matches any case
/// ("taaj" finds "TaaJ"); with one, exactly. Letter for letter, as
/// core's Unicode lowercase has them: "ß" finds "ẞ", but not "ss" (one
/// letter is never two), and "i" not "İ" (whose lowercase is two).
fn matches_at(line: &[char], at: usize, what: &[char]) -> bool {
    let end = at + what.len();
    if what.is_empty() || end > line.len() || !same(&line[at..end], what) {
        return false;
    }
    let ends_whole = line.get(end).is_none_or(|&c| !script::extends(c));
    let starts_whole = at == 0 || !script::extends(line[at]) || script::extends(what[0]);
    ends_whole && starts_whole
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
    fn the_screen_reader_says_the_line_the_character_or_the_key_typed() {
        let mut e = editor("first\n\nthird");
        let said = |e: &mut Editor, keys: &[u8]| {
            let before = e.spot();
            type_bytes(e, keys);
            e.spoken(before)
        };
        assert_eq!(said(&mut e, b"\x1b[B").as_deref(), Some("blank"), "Down to the empty line");
        assert_eq!(said(&mut e, b"\x1b[B").as_deref(), Some("third"));
        assert_eq!(said(&mut e, b"\x1b[C").as_deref(), Some("h"), "Right: the character now under the cursor");
        assert_eq!(said(&mut e, b"\x1b[F").as_deref(), Some("end"), "End: past the last");
        assert_eq!(said(&mut e, b"!").as_deref(), Some("!"), "typed: the character typed");
        assert_eq!(said(&mut e, b"\x7f").as_deref(), Some("end"), "Backspace: the cursor's place again");
        assert_eq!(said(&mut e, b"\x1b[F"), None, "End again: nothing moved");
    }

    #[test]
    fn wide_characters_and_clusters_take_their_cells() {
        // 中文 is four cells; e and its accent one; क्ष - a conjunct, one
        // cluster - two, a cell for each consonant, as the terminal has it.
        let mut e = editor("中文e\u{301}क्षz");
        assert_eq!(e.screen_cursor(), (0, 0));
        type_bytes(&mut e, b"\x1b[C");
        assert_eq!((e.cursor(), e.screen_cursor()), ((0, 1), (2, 0)), "Right: over 中, two cells");
        type_bytes(&mut e, b"\x1b[C\x1b[C");
        assert_eq!((e.cursor(), e.screen_cursor()), ((0, 4), (5, 0)), "over 文, then e with its accent");
        type_bytes(&mut e, b"\x1b[C");
        assert_eq!((e.cursor(), e.screen_cursor()), ((0, 7), (7, 0)), "over the whole conjunct");
        type_bytes(&mut e, b"\x1b[D");
        assert_eq!(e.cursor(), (0, 4), "Left: back over it");
        // Delete takes the cluster, Backspace one character.
        type_bytes(&mut e, b"\x1b[3~");
        assert_eq!(e.text(), "中文e\u{301}z");
        type_bytes(&mut e, b"\x7f");
        assert_eq!((e.text(), e.cursor()), ("中文ez".into(), (0, 3)), "the accent goes, not the e");
    }

    #[test]
    fn a_wrapped_line_breaks_between_clusters() {
        // Ten columns: four wide characters fill eight; the fifth does
        // not fit in the two left, so it starts the next row.
        let mut e = editor("一二三四五六");
        type_bytes(&mut e, b"\x17"); // Ctrl+W: wrap
        assert_eq!(e.visible(0), &['一', '二', '三', '四', '五']);
        assert_eq!(e.visible(1), &['六']);
        type_bytes(&mut e, b"\x1b[F"); // End
        assert_eq!(e.screen_cursor(), (2, 1));
        // Up keeps the cell column: two cells in is 二.
        type_bytes(&mut e, b"\x1b[A");
        assert_eq!(e.cursor(), (0, 1));
        // Exactly full, a row more for the cursor at the end.
        let mut e = editor("一二三四五");
        type_bytes(&mut e, b"\x17\x1b[F");
        assert_eq!(e.screen_cursor(), (0, 1));
        // A click on the second cell of 三 (cells 4, 5) is before 三.
        e.click(5, 0);
        assert_eq!(e.cursor(), (0, 2));
    }

    #[test]
    fn the_view_scrolls_sideways_in_cells() {
        // Not wrapped: the cursor at cell 12 of a 10-column view.
        let mut e = editor("一二三四五六七八");
        for _ in 0..6 {
            type_bytes(&mut e, b"\x1b[C");
        }
        let (column, _) = e.screen_cursor();
        assert!(column < 10, "the cursor in the view: {column}");
        assert_eq!(e.visible(0).iter().map(|&c| script::cells(c)).sum::<usize>(), 10);
        // Down to a line of one-cell characters keeps the cell column.
        let mut e = editor("一二三\nabcdefgh");
        type_bytes(&mut e, b"\x1b[F\x1b[B");
        assert_eq!(e.cursor(), (1, 6));
        // Tab counts cells: after 一 (two) to four.
        let mut e = editor("一");
        type_bytes(&mut e, b"\x1b[F\t");
        assert_eq!(e.text(), "一  ");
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
        // With Ctrl or Alt (ESC [ 1 ; m): the key alone, nothing typed.
        assert_eq!(keys(b"\x1b[1;5D\x1b[1;3C\x1b[1;7H"), [Key::Left, Key::Right, Key::Home]);
        // lineedit-words: the key's number kept past the modifier -
        // Ctrl+Delete is Delete, not Page Up; Ctrl+Backspace (ESC BS)
        // is Backspace.
        assert_eq!(keys(b"\x1b[3;5~\x1b[3;3~\x1b[5;5~\x1b\x08"), [Key::Delete, Key::Delete, Key::PageUp, Key::Backspace]);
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

    /// Ctrl+R, `what`, Enter, `with`, Enter.
    fn ask_replace(e: &mut Editor, what: &str, with: &str) {
        type_bytes(e, b"\x12");
        assert_eq!(e.asking(), Some(Prompt::Replace));
        type_bytes(e, what.as_bytes());
        type_bytes(e, b"\n");
        if what.is_empty() {
            return;
        }
        assert_eq!(e.asking(), Some(Prompt::ReplaceWith));
        type_bytes(e, with.as_bytes());
        type_bytes(e, b"\n");
    }

    #[test]
    fn replace_asks_at_each_match_and_all_replaces_the_rest() {
        // edit-1: Ctrl+R, what, with; Enter replaces the match selected
        // and goes on, `a` replaces every one, Escape stops.
        let mut e = editor("cat dog\nbird cat\ncat");
        ask_replace(&mut e, "cat", "cow");
        assert_eq!(e.asking(), Some(Prompt::Confirm));
        assert_eq!(e.selection(), Some(((0, 0), (0, 3))));
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "cow dog\nbird cat\ncat");
        assert_eq!(e.selection(), Some(((1, 5), (1, 8))), "on to the next");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "cow dog\nbird cow\ncow");
        assert_eq!(e.message(), "replaced 2");
        assert_eq!(e.asking(), None);
        // Undo: all of them at once, then the first.
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "cow dog\nbird cat\ncat");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "cat dog\nbird cat\ncat");
        // Stopped: nothing more changes.
        ask_replace(&mut e, "dog", "");
        e.cancel();
        assert_eq!(e.asking(), None);
        assert_eq!(e.text(), "cat dog\nbird cat\ncat");
        // With nothing: taken out.
        ask_replace(&mut e, " dog", "");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "cat\nbird cat\ncat");
        assert_eq!(e.take_action(), Some("nothing more to replace"));
    }

    #[test]
    fn replacing_one_at_a_time_ends_once_round_the_text() {
        // What was put in matches again (any case), and is not asked
        // about again: every other match once, from the cursor on and
        // round to it - replaced on the way, by longer and by shorter.
        let mut e = editor("a line and a line\nno more\nline");
        e.go_to_place(1, Some(5));
        ask_replace(&mut e, "line", "LINES");
        let mut asked = Vec::new();
        while e.asking() == Some(Prompt::Confirm) && asked.len() < 10 {
            asked.push(e.selection().unwrap().0);
            type_bytes(&mut e, b"\n");
        }
        assert_eq!(asked, [(0, 13), (2, 0), (0, 2)]);
        assert_eq!(e.text(), "a LINES and a LINES\nno more\nLINES");
        assert_eq!(e.take_action(), Some("nothing more to replace"));
        assert_eq!((e.selection(), e.cursor()), (None, (0, 7)));
        // The one match there is, replaced by itself: asked once.
        let mut e = editor("x line");
        ask_replace(&mut e, "line", "line");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.asking(), None);
        assert_eq!(e.text(), "x line");
        // Shorter, two on the cursor's own line before it.
        let mut e = editor("ab ab ab");
        e.go_to_place(1, Some(7));
        ask_replace(&mut e, "ab", "B");
        type_bytes(&mut e, b"\n\n\n");
        assert_eq!((e.asking(), e.text().as_str()), (None, "B B B"));
    }

    /// Ctrl+R with Ctrl+T first: a pattern (edit-8).
    fn ask_replace_pattern(e: &mut Editor, what: &str, with: &str) {
        type_bytes(e, b"\x12");
        if e.message() == "replace: " {
            type_bytes(e, b"\x14");
        }
        assert_eq!(e.message(), "replace pattern: ");
        type_bytes(e, what.as_bytes());
        type_bytes(e, b"\n");
        if e.asking() == Some(Prompt::ReplaceWith) {
            type_bytes(e, with.as_bytes());
            type_bytes(e, b"\n");
        }
    }

    #[test]
    fn a_pattern_finds_and_replaces_with_its_groups_one_undo_for_all() {
        // edit-8: Ctrl+T in the question asks for a pattern.
        let mut e = editor("width: 10\nheight: 200\nname: x");
        type_bytes(&mut e, b"\x06\x14");
        assert_eq!(e.message(), "find pattern: ");
        type_bytes(&mut e, b"[0-9]{3}\n");
        assert_eq!(e.selection(), Some(((1, 8), (1, 11))));
        // The mode stays: Ctrl+R asks for a pattern too.
        type_bytes(&mut e, b"\x12");
        assert_eq!(e.message(), "replace pattern: ");
        e.cancel();
        // Replace all, the groups swapped: one undo takes all of it back.
        let mut e = editor("width: 10\nheight: 200\nname: x");
        ask_replace_pattern(&mut e, "^(\\w+): (\\d+)$", "\\2 = \\1");
        assert_eq!(e.selection(), Some(((0, 0), (0, 9))));
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "10 = width\n200 = height\nname: x");
        assert_eq!(e.message(), "replaced 2");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "width: 10\nheight: 200\nname: x", "the whole replace-all, one undo");
        // One at a time, the groups put in each, from the start.
        e.go_to_place(1, None);
        ask_replace_pattern(&mut e, "(\\d+)", "<\\1>");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "width: <10>\nheight: 200\nname: x");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "width: <10>\nheight: <200>\nname: x");
    }

    #[test]
    fn a_pattern_refused_says_why_and_empty_matches_are_passed_over() {
        let mut e = editor("abc");
        ask_replace_pattern(&mut e, "(a)\\1", "x");
        assert!(e.message().starts_with("pattern: back-references"), "{}", e.message());
        assert_eq!(e.asking(), None, "not asked with what");
        assert_eq!(e.text(), "abc");
        // x* matches the empty string everywhere: passed over, and the
        // x's still replaced.
        let mut e = editor("axxbx");
        ask_replace_pattern(&mut e, "x*", "-");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "a-b-");
        // Find of a pattern that only matches empty: not found, no loop.
        let mut e = editor("abc");
        type_bytes(&mut e, b"\x06\x14q*\n");
        assert_eq!(e.take_action(), Some("not found"));
    }

    #[test]
    fn a_pattern_matches_whole_clusters_and_smart_case() {
        // "e" is not found inside "e" + combining acute; "E" exact.
        let mut e = editor("e\u{301} e E");
        ask_replace_pattern(&mut e, "e", "x");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "e\u{301} x x", "smart case: any case; not inside the cluster");
        let mut e = editor("e E");
        ask_replace_pattern(&mut e, "E", "x");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "e x");
    }

    #[test]
    #[cfg_attr(miri, ignore)] // a pattern's steps over 20000 characters: too slow there
    fn a_pathological_pattern_on_a_long_line_ends() {
        let line = "a".repeat(20_000);
        let mut e = editor(&line);
        // Ends: linear, and within the editor's budget (pattern/'s
        // tests count the steps; no wall-clock limit here to flake on a
        // loaded machine).
        ask_replace_pattern(&mut e, "(a*)*b", "x");
        assert_eq!(e.take_action(), Some("nothing more to replace"));
    }

    #[test]
    fn a_pattern_finds_other_scripts_by_property() {
        // edit-9: \p{..} and Unicode \w; a Devanagari word whole, with
        // its vowel signs and virama, not cut at them.
        let mut e = editor("TheTaaJ ताज OS, नमस्ते");
        ask_replace_pattern(&mut e, "\\p{Devanagari}+", "[\\0]");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "TheTaaJ [ताज] OS, [नमस्ते]");
        let mut e = editor("naïve café 12");
        ask_replace_pattern(&mut e, "\\b(\\w)(\\w*)", "\\2\\1");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "aïven aféc 21");
        // Find, with Ctrl+T: the Greek word.
        let mut e = editor("alpha αβγ beta");
        type_bytes(&mut e, b"\x06\x14");
        type_bytes(&mut e, "\\p{Greek}+\n".as_bytes());
        assert_eq!(e.selection(), Some(((0, 6), (0, 9))));
    }

    #[test]
    #[cfg_attr(miri, ignore)] // millions of a pattern's steps: too slow there
    fn a_replace_all_too_slow_changes_nothing() {
        // edit-9: `a.*b|a` on a long line of a's - each match's first
        // choice runs on to the line's end - is quadratic over the line;
        // the budget stops it, the text and the undo list untouched.
        let line = "a".repeat(100_000);
        let mut e = editor(&line);
        e.steps = 2_000_000;
        ask_replace_pattern(&mut e, "a.*b|a", "x");
        assert_eq!(e.selection(), Some(((0, 0), (0, 1))));
        type_bytes(&mut e, b"a");
        assert_eq!(e.take_action(), Some("too slow"));
        assert_eq!(e.message(), "pattern too slow on this text: nothing changed");
        assert_eq!(e.text(), line);
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), line, "nothing to undo");
        // The same with the lighter choice first: done, one undo.
        ask_replace_pattern(&mut e, "a|a.*b", "x");
        type_bytes(&mut e, b"a");
        assert_eq!(e.message(), "replaced 100000");
    }

    #[test]
    fn a_replacement_holding_what_it_replaces_ends() {
        // edit-1: "a" with "aa" - all, and one at a time from the start
        // round again - never replaces its own replacement, never loops.
        let mut e = editor("a b a\naa");
        ask_replace(&mut e, "a", "aa");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "aa b aa\naaaa");
        assert_eq!(e.message(), "replaced 4");
        let mut e = editor("xa");
        ask_replace(&mut e, "a", "aa");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "xaa");
        // The next is looked for after what was put in: round to the
        // start, the only "a"s are the replacement's - the user's to
        // stop, one Enter at a time, never a loop of its own.
        let mut steps = 0;
        while e.asking() == Some(Prompt::Confirm) && steps < 10 {
            e.confirm(Replace::Stop);
            steps += 1;
        }
        assert!(steps <= 1);
        // Empty: refused, nothing asked after it.
        let mut e = editor("abc");
        ask_replace(&mut e, "", "x");
        assert_eq!(e.asking(), None);
        assert_eq!(e.message(), "nothing to replace");
        assert_eq!(e.text(), "abc");
    }

    #[test]
    fn replace_matches_within_lines_and_whole_clusters() {
        // edit-1: a match never spans a line's end; multi-byte letters
        // as any; and not a letter whose accent is a mark after it.
        let mut e = editor("ab\nab");
        ask_replace(&mut e, "ba", "X");
        assert_eq!(e.asking(), None, "\"b\" then \"a\" across a line's end is no match");
        assert_eq!(e.text(), "ab\nab");
        let mut e = editor("日本語 日本\nñandú");
        ask_replace(&mut e, "日本", "にほん");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "にほん語 にほん\nñandú");
        ask_replace(&mut e, "ú", "u");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "にほん語 にほん\nñandu");
        // é in two (e and U+0301): "e" is not found inside it; a plain
        // e is.
        let mut e = editor("cafe\u{301} fe");
        ask_replace(&mut e, "e", "E");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "cafe\u{301} fE", "the accented e left whole");
        // The cluster looked for whole is found.
        ask_replace(&mut e, "e\u{301}", "é");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "café fE");
        // Find follows the same rule.
        let mut e = editor("e\u{301} e");
        type_bytes(&mut e, b"\x06e\n");
        assert_eq!(e.selection(), Some(((0, 3), (0, 4))));
    }

    #[test]
    fn smart_case_lowercase_finds_any_case_a_capital_exactly() {
        // edit-2: as less and vim's smartcase.
        let mut e = editor("TaaJ taaj TAAJ");
        ask_replace(&mut e, "taaj", "x");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "x x x");
        assert_eq!(e.message(), "replaced 3");
        let mut e = editor("TaaJ taaj TAAJ");
        ask_replace(&mut e, "TaaJ", "x");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "x taaj TAAJ", "a capital: exactly");
        // Beyond ASCII: Cyrillic, Greek; one at a time keeps the case
        // rule when it replaces the match selected.
        let mut e = editor("Жук ЖУК ΣΟΦΙΑ σοφια");
        ask_replace(&mut e, "жук", "жук");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "жук жук ΣΟΦΙΑ σοφια");
        ask_replace(&mut e, "σοφια", "s");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "жук жук s σοφια", "the capitals first: the next after the cursor");
        type_bytes(&mut e, b"\n");
        assert_eq!(e.text(), "жук жук s s");
        // Letters whose case is not one letter: ẞ's lowercase is ß, so ß
        // finds it; İ's is two letters, so i does not; ß is not ss.
        let mut e = editor("Straẞe İzmir strasse");
        type_bytes(&mut e, b"\x06");
        type_bytes(&mut e, "ß".as_bytes());
        type_bytes(&mut e, b"\n");
        assert_eq!(e.selection(), Some(((0, 4), (0, 5))));
        ask_replace(&mut e, "i", "I");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "Straẞe İzmIr strasse", "İ is not i");
        // A match is the same number of letters in the text as in what
        // was asked - never more or fewer, as lowercasing could make it
        // - so a replace takes whole letters out, never part of one:
        // the text around İ, ẞ and the i + U+0307 written out stays
        // whole, and every match is where it was asked.
        let mut e = editor("İ1 ẞ2 i\u{307}3 ß4");
        ask_replace(&mut e, "ß", "ss");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "İ1 ss2 i\u{307}3 ss4");
        ask_replace(&mut e, "i\u{307}", "I");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "İ1 ss2 I3 ss4", "İ is one letter: not its two-letter lowercase");
        ask_replace(&mut e, "1", "-");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "İ- ss2 I3 ss4", "the letter before the match left whole");
        ask_replace(&mut e, "s2", "");
        type_bytes(&mut e, b"a");
        assert_eq!(e.text(), "İ- s I3 ss4");
        // Find too, and still whole clusters.
        let mut e = editor("E\u{301} WORD");
        type_bytes(&mut e, b"\x06e\n");
        assert_eq!(e.take_action(), Some("not found"));
        type_bytes(&mut e, b"\x06word\n");
        assert_eq!(e.selection(), Some(((0, 3), (0, 7))));
    }

    #[test]
    fn places_after_names_and_going_to_them() {
        // edit-3: what compilers and grep write, and vi's +LINE.
        assert_eq!(split_place("/src/main.rs:12:5"), Some(("/src/main.rs", 12, Some(5))));
        assert_eq!(split_place("notes:7"), Some(("notes", 7, None)));
        assert_eq!(split_place("a:b:3"), Some(("a:b", 3, None)));
        assert_eq!(split_place("a:x:3:4"), Some(("a:x", 3, Some(4))));
        for none in ["notes", "notes:", ":12", "a:1x", "a:-1", "a:+1", "a: 1", "a:\u{661}"] {
            assert_eq!(split_place(none), None, "{none:?}");
        }
        assert_eq!(split_place("a:99999999999999999999999"), Some(("a", usize::MAX, None)));
        assert_eq!(place_argument("+12"), Some((12, None)));
        assert_eq!(place_argument("+12:5"), Some((12, Some(5))));
        for none in ["12", "+", "+x", "+1:", "+:2", "+1:2:3", "-12"] {
            assert_eq!(place_argument(none), None, "{none:?}");
        }
        // Going there: clamped, never a panic; at a cluster's start.
        let mut e = editor("one\ntwo\ncafe\u{301}s");
        assert_eq!(e.go_to_place(2, Some(2)), (2, 2));
        assert_eq!(e.cursor(), (1, 1));
        assert_eq!(e.go_to_place(usize::MAX, Some(usize::MAX)), (3, 7), "the last line's end");
        assert_eq!(e.go_to_place(0, Some(0)), (1, 1));
        assert_eq!(e.go_to_place(3, Some(5)), (3, 4), "on the accent: back to its e");
        assert_eq!(e.go_to_place(3, None), (3, 1));
        assert_eq!(e.take_action(), Some("went to a line"));
    }

    #[test]
    fn enter_keeps_the_indentation() {
        // edit-4: the blanks the line starts with, as far as the cursor.
        let mut e = editor("    if x {\n\tfoo");
        e.command(Key::End);
        e.command(Key::Enter);
        assert_eq!(e.text(), "    if x {\n    \n\tfoo");
        assert_eq!(e.cursor(), (1, 4));
        e.command(Key::Down);
        e.command(Key::End);
        e.command(Key::Enter);
        assert_eq!(e.text(), "    if x {\n    \n\tfoo\n\t", "a tab kept as a tab");
        // In the indentation: only what is before the cursor.
        let mut e = editor("      x");
        e.command(Key::Right);
        e.command(Key::Right);
        e.command(Key::Enter);
        assert_eq!(e.text(), "  \n      x");
        // No indentation: a plain new line; one undo takes it all back.
        let mut e = editor("ab");
        e.command(Key::End);
        e.command(Key::Enter);
        assert_eq!(e.text(), "ab\n");
        let mut e = editor("  ab");
        e.command(Key::End);
        e.command(Key::Enter);
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "  ab");
    }

    #[test]
    fn tab_and_shift_tab_move_lines_a_stop() {
        // edit-4: several lines selected, Tab: each a stop in, empty
        // ones left; Shift+Tab: a stop out - a tab, or up to TAB spaces.
        let mut e = editor("a\n\nb\nc");
        e.set_modifiers(crate::protocol::SHIFT);
        e.command(Key::Down);
        e.command(Key::Down);
        e.command(Key::End);
        e.set_modifiers(0);
        e.command(Key::Tab);
        assert_eq!(e.text(), "    a\n\n    b\nc");
        assert_eq!(e.selection(), Some(((0, 4), (2, 5))), "the selection moved with its text");
        assert_eq!(e.take_action(), Some("indented"));
        // One undo, one redo.
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "a\n\nb\nc");
        e.command(Key::Control(b'y'));
        assert_eq!(e.text(), "    a\n\n    b\nc");
        assert_eq!(e.cursor(), (2, 5));
        // Shift+Tab, mixed: a tab, two spaces, six spaces (four go).
        let mut e = editor("\tx\n  y\n      z\nw");
        e.set_modifiers(crate::protocol::SHIFT);
        e.command(Key::Down);
        e.command(Key::Down);
        e.command(Key::End);
        e.command(Key::Tab);
        assert_eq!(e.text(), "x\ny\n  z\nw");
        assert_eq!(e.take_action(), Some("outdented"));
        e.set_modifiers(0);
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "\tx\n  y\n      z\nw");
        // Without a selection, Shift+Tab is the cursor's line; nothing
        // to take, nothing recorded.
        let mut e = editor("    q\nr");
        e.command(Key::End);
        e.set_modifiers(crate::protocol::SHIFT);
        e.command(Key::Tab);
        assert_eq!(e.text(), "q\nr");
        assert_eq!(e.cursor(), (0, 1));
        let undoable = e.undo.len();
        e.cancel();
        e.command(Key::Down);
        e.set_modifiers(crate::protocol::SHIFT);
        e.cancel();
        e.command(Key::Tab);
        assert_eq!(e.undo.len(), undoable, "r has nothing to take out");
        // A selection ending at a line's start leaves that line be.
        let mut e = editor("a\nb\nc");
        e.set_modifiers(crate::protocol::SHIFT);
        e.command(Key::Down);
        e.command(Key::Down);
        e.set_modifiers(0);
        assert_eq!(e.selection(), Some(((0, 0), (2, 0))));
        e.command(Key::Tab);
        assert_eq!(e.text(), "    a\n    b\nc");
    }

    #[test]
    fn alt_moves_and_duplicates_lines() {
        // edit-7.
        use crate::protocol::{ALT, SHIFT};
        let mut e = editor("one\ntwo\nthree\nfour");
        e.command(Key::Down);
        e.command(Key::Right);
        e.set_modifiers(ALT);
        e.command(Key::Down);
        assert_eq!(e.text(), "one\nthree\ntwo\nfour");
        assert_eq!(e.cursor(), (2, 1), "the cursor with its line");
        e.command(Key::Down);
        e.command(Key::Down);
        assert_eq!(e.text(), "one\nthree\nfour\ntwo", "at the last line: no further");
        assert_eq!(e.cursor(), (3, 1));
        e.set_modifiers(0);
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "one\nthree\ntwo\nfour", "one undo a move");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "one\ntwo\nthree\nfour");
        e.command(Key::Control(b'y'));
        assert_eq!(e.text(), "one\nthree\ntwo\nfour");
        assert_eq!(e.cursor(), (2, 1), "redo puts the cursor with the line");
        // A selection over two lines moves up as one, and stays.
        let mut e = editor("a\nb\nc\nd");
        e.command(Key::Down);
        e.command(Key::Down);
        e.set_modifiers(SHIFT);
        e.command(Key::Down);
        e.command(Key::End);
        e.set_modifiers(ALT);
        e.command(Key::Up);
        assert_eq!(e.text(), "a\nc\nd\nb");
        assert_eq!(e.selection(), Some(((1, 0), (2, 1))));
        e.command(Key::Up);
        assert_eq!(e.text(), "c\nd\na\nb");
        e.command(Key::Up);
        assert_eq!(e.text(), "c\nd\na\nb", "at the first line: no further");
        // A selection ending at a line's start leaves that line be.
        let mut e = editor("x\ny\nz");
        e.set_modifiers(SHIFT);
        e.command(Key::Down);
        e.set_modifiers(ALT);
        e.command(Key::Down);
        assert_eq!(e.text(), "y\nx\nz");
        // Duplicate: below, the cursor on the copy with Down; on the
        // first with Up; a selection's lines all.
        let mut e = editor("p\nq");
        e.command(Key::Right);
        e.set_modifiers(ALT | SHIFT);
        e.command(Key::Down);
        assert_eq!(e.text(), "p\np\nq");
        assert_eq!(e.cursor(), (1, 1));
        e.command(Key::Up);
        assert_eq!(e.text(), "p\np\np\nq");
        assert_eq!(e.cursor(), (1, 1));
        e.set_modifiers(0);
        e.command(Key::Control(b'z'));
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "p\nq", "one undo each");
        let mut e = editor("1\n2\n3");
        e.set_modifiers(SHIFT);
        e.command(Key::Down);
        e.command(Key::End);
        e.set_modifiers(ALT | SHIFT);
        e.command(Key::Down);
        assert_eq!(e.text(), "1\n2\n1\n2\n3");
        assert_eq!(e.selection(), Some(((2, 0), (3, 1))), "the copy selected");
        // A single line file: a move does nothing; a copy works.
        let mut e = editor("only");
        e.set_modifiers(ALT);
        e.command(Key::Up);
        e.command(Key::Down);
        assert_eq!(e.text(), "only");
        assert!(!e.modified());
    }

    #[test]
    fn control_moves_and_deletes_by_words() {
        // edit-6.
        use crate::protocol::{CONTROL, SHIFT};
        let mut e = editor("let x_1 = foo(bar);\nnext");
        e.set_modifiers(CONTROL);
        e.command(Key::Right);
        assert_eq!(e.cursor(), (0, 3), "the end of `let`");
        e.command(Key::Right);
        assert_eq!(e.cursor(), (0, 7), "x_1 is one word");
        e.command(Key::Right);
        assert_eq!(e.cursor(), (0, 9), "`=` a word of its own");
        e.command(Key::Right);
        e.command(Key::Right);
        assert_eq!(e.cursor(), (0, 14), "`foo` then `(`");
        e.command(Key::End);
        e.command(Key::Right);
        assert_eq!(e.cursor(), (1, 0), "past the end: the next line");
        e.command(Key::Left);
        assert_eq!(e.cursor(), (0, 19), "and back");
        e.command(Key::Left);
        assert_eq!(e.cursor(), (0, 17), "`);` back");
        e.command(Key::Left);
        assert_eq!(e.cursor(), (0, 14), "`bar`");
        // With Shift: a word selected.
        e.set_modifiers(CONTROL | SHIFT);
        e.command(Key::Left);
        e.set_modifiers(0);
        assert_eq!(e.selection(), Some(((0, 13), (0, 14))));
        e.cancel();
        // Ctrl+Backspace and Ctrl+Delete: a word, one undo each.
        let mut e = editor("one two three");
        e.command(Key::End);
        e.set_modifiers(CONTROL);
        e.command(Key::Backspace);
        assert_eq!(e.text(), "one two ");
        e.command(Key::Backspace);
        assert_eq!(e.text(), "one ");
        e.command(Key::Home);
        e.command(Key::Delete);
        assert_eq!(e.text(), " ");
        e.set_modifiers(0);
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "one ");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "one two ");
        // At a line's ends: the lines joined, as without Control.
        let mut e = editor("ab\ncd");
        e.command(Key::Down);
        e.set_modifiers(CONTROL);
        e.command(Key::Backspace);
        assert_eq!(e.text(), "abcd");
        // Accents stay with their letters: "café" one word, decomposed.
        let mut e = editor("cafe\u{301} x");
        e.set_modifiers(CONTROL);
        e.command(Key::Right);
        assert_eq!(e.cursor(), (0, 5));
        e.command(Key::Backspace);
        assert_eq!(e.text(), " x");
        let mut e = editor("ε\u{301}ναι, δύο");
        e.set_modifiers(CONTROL);
        e.command(Key::Right);
        assert_eq!(e.cursor(), (0, 5), "a Greek word, its accent kept");
        // Delete in the indentation: a stop forward.
        let mut e = editor("      x");
        e.command(Key::Delete);
        assert_eq!(e.text(), "  x");
        e.command(Key::Delete);
        assert_eq!(e.text(), "x");
        let mut e = editor("      x");
        e.command(Key::Right);
        e.command(Key::Delete);
        assert_eq!(e.text(), "   x", "from column 1 to the stop at 4: three");
        let mut e = editor("a   b");
        e.command(Key::Right);
        e.command(Key::Delete);
        assert_eq!(e.text(), "a  b", "after text: one character");
    }

    #[test]
    fn home_goes_to_the_text_then_the_start_and_backspace_takes_a_stop() {
        // edit-5.
        let mut e = editor("      word\nplain\n\t x");
        e.command(Key::End);
        e.command(Key::Home);
        assert_eq!(e.cursor(), (0, 6), "first to the text");
        e.command(Key::Home);
        assert_eq!(e.cursor(), (0, 0), "then the start");
        e.command(Key::Home);
        assert_eq!(e.cursor(), (0, 6), "and back");
        // Shift+Home selects to the text.
        e.command(Key::End);
        e.set_modifiers(crate::protocol::SHIFT);
        e.command(Key::Home);
        e.set_modifiers(0);
        assert_eq!(e.selection(), Some(((0, 6), (0, 10))));
        e.cancel();
        // No indentation: Home is the start, as before; tabs count.
        e.command(Key::Down);
        e.command(Key::End);
        e.command(Key::Home);
        assert_eq!(e.cursor(), (1, 0));
        e.command(Key::Down);
        e.command(Key::End);
        e.command(Key::Home);
        assert_eq!(e.cursor(), (2, 2));
        // Backspace in spaces: to the stop before - 6 to 4, 4 to 0.
        let mut e = editor("      word");
        e.command(Key::Home);
        e.command(Key::Backspace);
        assert_eq!(e.text(), "    word");
        e.command(Key::Backspace);
        assert_eq!(e.text(), "word");
        e.command(Key::Control(b'z'));
        assert_eq!(e.text(), "    word", "one undo a stop");
        // After text, or after a tab, one character.
        let mut e = editor("  a  b");
        e.command(Key::End);
        e.command(Key::Left);
        e.command(Key::Backspace);
        assert_eq!(e.text(), "  a b");
        let mut e = editor("\t  x");
        e.command(Key::Home);
        e.command(Key::Backspace);
        assert_eq!(e.text(), "\t x");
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
