//! The line discipline (K?-line-discipline): what a terminal does with
//! the keys typed before anyone reads them.
//!
//! Until this step the shell edited the line being typed: it was sent
//! every key, showed it, took a character away at Backspace, and at
//! Enter had a line - for itself, or for the program asking for input.
//! So nothing else could ever get keys as they are typed: a program
//! that wants every key (an editor in the terminal, `less`, a game) had
//! no way to ask for them, and termios (J85) had nothing to stand on.
//!
//! Now the terminal does it, as a Unix terminal's line discipline does:
//! `term` where there is a screen, the serial port's driver where there
//! is not - both with this one piece of logic. Whoever has the screen
//! sets the mode (abi::display::MODE, flags with the same bits as
//! here), and what the reader of the keys gets is:
//!
//!   - canonical (the default): whole lines, each ending in "\n" - or a
//!     Ctrl+D's piece: "\x04" alone on an empty line (the end of the
//!     input), the half-typed line without a "\n" otherwise. Backspace
//!     (and DEL) take the last character away, Ctrl+U the whole line.
//!     Other control keys and escape sequences (the arrows) do nothing
//!     here, as they did in the shell.
//!   - not canonical (raw): each key's bytes, as they come. A key that
//!     the reader would take for the terminal's word - Ctrl+D, the end
//!     of the input, and Ctrl+C when it is not a signal - is sent
//!     marked, abi::stream::LITERAL and the key (J85): a program in a
//!     raw mode reads it as a key; the shell, which hands the pieces on,
//!     takes the mark off (abi::stream::as_typed).
//!   - with signals (the default): Ctrl+C is not a key. The line being
//!     typed is dropped, "^C" and a new line shown, and "\x03" sent
//!     alone - which the shell turns into SIGINT for the job in the
//!     foreground.
//!   - with echo (the default): what is typed is shown as it is edited.
//!
//! When: a key is taken (edited, shown) only while the reader waits for
//! the next piece - it says so (`read`: abi::display::READ, from the
//! shell when it waits for a line, or for a program that asked for
//! input). Keys typed while nobody waits are kept, unseen, and taken
//! when someone does: the screen shows a command where the shell takes
//! it, after the output of the one before - as the shell showed it when
//! it edited the line itself. A Unix terminal shows type-ahead at once,
//! in the middle of whatever is being printed; that scrambled a
//! program's lines (`rtlibrary: 156 checks`, the boot tests' first run
//! with this, K?-line-discipline's bug 1). Ctrl+C, with signals, is not
//! kept: it is taken at once, and drops what was kept with the line.
//! A terminal that replaces one that ended starts as if asked - whoever
//! reads may have asked the one before it (`new`); a first terminal
//! does not, so keys typed early show after its reader's greeting
//! (`not_asked`, term-first-keys).
//!
//! The keys named above are the default special characters (termios's
//! `c_cc`). Since k45-tty-1 they are whichever keys the mode's long form
//! says (abi::display::MODE, a C program's tcsetattr): VINTR, VQUIT and
//! VSUSP under signals - each sent as the shell's word for its signal,
//! "\x03", "\x1c" or "\x1a", and echoed as the key typed ("^X");
//! VERASE, VKILL, VWERASE and VEOF in the canonical mode (VEOF's end of
//! the input sent as "\x04"); and one set to DISABLED (`_POSIX_VDISABLE`)
//! is no key's. In a raw mode every key that alone would be one of the
//! shell's words is sent marked (LITERAL) - Ctrl+\ and Ctrl+Z too, not
//! only Ctrl+C and Ctrl+D. VMIN and VTIME are kept, for the reader to
//! time its reads by (libc): each key is still sent as it comes.
//!
//! What is shown and what is sent are the caller's to do (`echo` and
//! `send`): pure logic, so it is tested on the host.

/// The bytes of a line, without its "\n": the shell's LINE_MAX. Keys
/// past it are not taken (the line is full), as the shell did.
pub const LINE_MAX: usize = 256;

/// The longest piece sent: a whole line and its "\n".
pub const PIECE_MAX: usize = LINE_MAX + 1;

/// The mode's bits - abi::display's MODE_*, which the programs that use
/// this check are the same.
pub const CANONICAL: u8 = 1;
pub const ECHO: u8 = 2;
pub const SIGNALS: u8 = 4;
pub const DEFAULT: u8 = CANONICAL | ECHO | SIGNALS;
/// Pastes bracketed (term-16, abi::display::MODE_PASTE): kept here for
/// the terminal to read (`pastes_bracketed`); the discipline itself does
/// nothing with it.
pub const PASTE: u8 = 8;
/// What a bracketed paste comes between (xterm's).
pub const PASTE_START: &[u8] = b"\x1b[200~";
pub const PASTE_END: &[u8] = b"\x1b[201~";
/// The end of a paste some of which was lost (term-16): TheTaaJ's own,
/// sent only to a reader that asked by MODE_PASTE (the shell's line
/// editor, which then makes the user look before running it). A reader
/// that asked by DECSET 2004 gets PASTE_END, which it knows.
pub const PASTE_END_CUT: &[u8] = b"\x1b[202~";

/// What marks a key sent as a key, not as what the reader would take
/// it for (abi::stream::LITERAL): Ctrl+C and Ctrl+D in a raw mode.
pub use abi::stream::LITERAL;

// The keys that were fixed before k45-tty-1 - Ctrl+C, Ctrl+D, Ctrl+Z,
// Ctrl+U, Ctrl+W - are abi::display::CHARS_DEFAULT's now.
const ESC: u8 = 0x1B;
const BACKSPACE: u8 = 0x08;
const DELETE: u8 = 0x7F;

/// Bytes of keys kept while nobody waits (`Discipline::kept`): each key
/// its length and its bytes. A long paste fits; past this, keys are not
/// kept - `has_room` says so first, so a driver that can hold back (the
/// serial port's) does.
pub const KEPT_MAX: usize = 4096;

/// termios's special characters (K45, k45-tty-1): abi::display's
/// CHAR_* indices, CHARS_DEFAULT at first. DISABLED is no key's.
pub use abi::display::{CHARS, CHARS_DEFAULT, CHAR_EOF, CHAR_ERASE, CHAR_INTR, CHAR_KILL, CHAR_MIN, CHAR_QUIT, CHAR_SUSP, CHAR_TIME, CHAR_WERASE, DISABLED};

/// One terminal's mode, the line being typed in it, and the keys typed
/// while nobody waited.
pub struct Discipline {
    mode: u8,
    /// The special characters (k45-tty-1): until then the keys were
    /// fixed - Ctrl+C, Ctrl+Z, Ctrl+D, BS/DEL, Ctrl+U, Ctrl+W.
    chars: [u8; CHARS],
    line: [u8; PIECE_MAX],
    length: usize,
    /// The reader waits for a piece: keys are taken as they come.
    waited: bool,
    kept: [u8; KEPT_MAX],
    kept_length: usize,
    /// Keys not kept: there was no room.
    dropped: u64,
}

/// POSIX's non-canonical read (K45, k45-tty-1), for the reader that
/// times it (taaj's `Input::read_for`, libc's read): whether a read that
/// has `got` of `size` bytes is done, by VMIN (`min`) - at its first
/// byte with VMIN 0, at VMIN bytes (or `size`) otherwise.
pub fn timed_read_done(min: usize, got: usize, size: usize) -> bool {
    got >= size || if min == 0 { got > 0 } else { got >= min }
}

/// When such a read stops waiting for its next byte: None for never
/// (VMIN bytes are waited for), Some(0) for at once (VMIN 0 and VTIME
/// 0: only what is there), else the tick - VTIME (`time`, in ticks)
/// from the read's start (`started`) with VMIN 0, or from the last byte
/// (`last`) once one came with VMIN above 0 (POSIX's byte timer, which
/// starts at the first byte).
pub fn timed_read_deadline(min: usize, time: u64, got: usize, started: u64, last: u64) -> Option<u64> {
    match (min, time) {
        (0, 0) => Some(0),
        (0, time) => Some(started.saturating_add(time)),
        (_, 0) => None,
        (_, _) if got == 0 => None,
        (_, time) => Some(last.saturating_add(time)),
    }
}

/// How a key is echoed when it does its job (k45-tty-1): a control
/// code as ^ and its letter ("^C"), DEL as "^?", anything else itself -
/// Linux's ECHOCTL; a byte from 0x80 up (a special character can be one,
/// a single byte no screen shows) as "M-" and its low half's echo
/// (k45-tty-1's review: 0xE9 "M-i", 0x83 "M-^C"), as `cat -v`. The
/// bytes and how many.
fn caret(byte: u8) -> ([u8; 4], usize) {
    match byte {
        0..=0x1F => ([b'^', byte + 0x40, 0, 0], 2),
        DELETE => ([b'^', b'?', 0, 0], 2),
        0x80.. => {
            let (low, n) = caret(byte & 0x7f);
            ([b'M', b'-', low[0], low[1]], 2 + n)
        }
        _ => ([byte, 0, 0, 0], 1),
    }
}

impl Default for Discipline {
    fn default() -> Self {
        Self::new()
    }
}

impl Discipline {
    pub const fn new() -> Self {
        Discipline { mode: DEFAULT, chars: CHARS_DEFAULT, line: [0; PIECE_MAX], length: 0, waited: true, kept: [0; KEPT_MAX], kept_length: 0, dropped: 0 }
    }

    /// A terminal whose reader is new and has not asked yet: keys typed
    /// before it does are kept, and shown when it asks - after whatever
    /// it shows first. The shell's greeting and prompt come before its
    /// first READ, in the same channel, so they are on the screen before
    /// any key is. Starting as if asked (`new`) is for a terminal that
    /// replaces one that crashed, whose reader asked the one before;
    /// a first terminal that did so showed keys typed at once ahead of
    /// the greeting - "countWe" selected where "Welcome" was
    /// (`aarch64-gui-test` under load, term-first-keys' bug 1).
    pub const fn not_asked() -> Self {
        Discipline { waited: false, ..Self::new() }
    }

    /// Whether a key of `size` bytes would be kept, if nobody waits.
    pub fn has_room(&self, size: usize) -> bool {
        self.waited || self.kept_length + 1 + size <= KEPT_MAX
    }

    /// Keys dropped since the last call (there was no room), now 0 again.
    pub fn take_dropped(&mut self) -> u64 {
        core::mem::take(&mut self.dropped)
    }

    /// Whether the reader waits for a piece.
    pub fn waited(&self) -> bool {
        self.waited
    }

    /// The reader waits for the next piece (abi::display::READ): the
    /// keys kept meanwhile are taken now, until one makes a piece - the
    /// rest stay kept, for the next time.
    pub fn read(&mut self, echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        self.waited = true;
        let mut at = 0;
        while self.waited && at < self.kept_length {
            let size = self.kept[at] as usize;
            let mut key = [0u8; 255];
            key[..size].copy_from_slice(&self.kept[at + 1..at + 1 + size]);
            at += 1 + size;
            self.take(&key[..size], echo, send);
        }
        self.kept.copy_within(at..self.kept_length, 0);
        self.kept_length -= at;
    }

    pub fn mode(&self) -> u8 {
        self.mode
    }

    /// The line typed so far, not yet sent.
    pub fn line(&self) -> &[u8] {
        &self.line[..self.length]
    }

    /// Whether the reader asked for pastes between ESC [ 200 ~ and
    /// ESC [ 201 ~ (term-16): PASTE, outside the canonical mode - a
    /// line edited here has no use for them.
    pub fn pastes_bracketed(&self) -> bool {
        self.mode & PASTE != 0 && self.mode & CANONICAL == 0
    }

    /// A new mode (bits other than DEFAULT's and PASTE ignored), with the
    /// special characters as they were at first (abi::display::MODE's
    /// short form). Leaving the canonical mode with half a line typed
    /// sends that half: the keys are the reader's now, and they were
    /// typed.
    pub fn set_mode(&mut self, mode: u8, send: &mut impl FnMut(&[u8])) {
        self.set_mode_and_chars(mode, CHARS_DEFAULT, send);
    }

    /// A new mode and new special characters (abi::display::MODE's long
    /// form, k45-tty-1: a C program's tcsetattr).
    pub fn set_mode_and_chars(&mut self, mode: u8, chars: [u8; CHARS], send: &mut impl FnMut(&[u8])) {
        let mode = mode & (DEFAULT | PASTE);
        if self.mode & CANONICAL != 0 && mode & CANONICAL == 0 && self.length > 0 {
            send(&self.line[..self.length]);
            self.length = 0;
        }
        self.mode = mode;
        self.chars = chars;
    }

    /// A MODE message of either form (abi::display::mode_of_message):
    /// false, and nothing changed, if it is not one. (The shell hears of
    /// a program's mode from the program, on its input -
    /// abi::stream::MODE_TOLD, k45-tty-1's second review - not from here:
    /// a terminal cannot tell whose job sent it.)
    pub fn mode_message(&mut self, message: &[u8], send: &mut impl FnMut(&[u8])) -> bool {
        match abi::display::mode_of_message(message) {
            Some((mode, chars)) => {
                self.set_mode_and_chars(mode, chars, send);
                true
            }
            None => false,
        }
    }

    /// The special characters as set.
    pub fn chars(&self) -> [u8; CHARS] {
        self.chars
    }

    /// Whether `key` is the special character at `index`: a one-byte key
    /// equal to it, never a DISABLED one. The Backspace key's two codes,
    /// BS and DEL, are one key for VERASE when VERASE is one of them -
    /// a PC's keyboard sends BS for it, a serial line DEL, and both erased
    /// before k45-tty-1 - unless the other is a special character itself
    /// (k45-tty-1's review: VERASE DEL with VKILL BS kills on BS, as on
    /// Linux, which tells them apart always).
    fn is_char(&self, key: &[u8], index: usize) -> bool {
        let wanted = self.chars[index];
        let [byte] = *key else { return false };
        if wanted == DISABLED {
            return false;
        }
        let other_code = matches!(wanted, BACKSPACE | DELETE) && matches!(byte, BACKSPACE | DELETE) && !self.in_use(byte);
        byte == wanted || (index == CHAR_ERASE && other_code)
    }

    /// Whether `byte` is a special character in use now (k45-tty-1's
    /// second review): VINTR, VQUIT and VSUSP under ISIG (SIGNALS),
    /// VERASE, VKILL, VEOF and VWERASE in the canonical mode - never VMIN
    /// or VTIME, which are numbers.
    fn in_use(&self, byte: u8) -> bool {
        let signals = [CHAR_INTR, CHAR_QUIT, CHAR_SUSP];
        let editing = [CHAR_ERASE, CHAR_KILL, CHAR_EOF, CHAR_WERASE];
        let used = |indexes: &[usize]| indexes.iter().any(|&index| self.chars[index] == byte);
        (self.mode & SIGNALS != 0 && used(&signals)) || (self.mode & CANONICAL != 0 && used(&editing))
    }

    /// The shell's word for a signal key under SIGNALS (abi::stream's
    /// INTERRUPT, QUIT, SUSPEND), if `key` is one.
    fn signal_word(&self, key: &[u8]) -> Option<u8> {
        if self.mode & SIGNALS == 0 {
            return None;
        }
        if self.is_char(key, CHAR_INTR) {
            Some(abi::stream::INTERRUPT)
        } else if self.is_char(key, CHAR_QUIT) {
            Some(abi::stream::QUIT)
        } else if self.is_char(key, CHAR_SUSP) {
            Some(abi::stream::SUSPEND)
        } else {
            None
        }
    }

    /// One key's bytes, as the keyboard made them: a character (UTF-8),
    /// a control code, or an escape sequence. `echo` is given what to
    /// show, `send` what goes to the reader.
    pub fn key(&mut self, key: &[u8], echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        self.key_as(key, true, echo, send);
    }

    /// `key`, or a pasted character (`signals` false): a paste never
    /// sends a signal - its control codes are dropped before they get
    /// here, and since k45-tty-1 a special character can be printable
    /// (VINTR as 'q'), which a paste must not turn into SIGINT either.
    fn key_as(&mut self, key: &[u8], signals: bool, echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        if let Some(word) = self.signal_word(key).filter(|_| signals) {
            // At once, waited for or not; what was typed before it was
            // for what it stops. Ctrl+Z the same (K45): POSIX's VSUSP
            // drops the line as VINTR does, and VQUIT too (k45-tty-1).
            // The key is whichever the characters say; what is sent is
            // the shell's word for its signal.
            self.kept_length = 0;
            self.length = 0;
            if self.mode & ECHO != 0 {
                let shown = caret(key[0]);
                echo(&shown.0[..shown.1]);
                echo(b"\n");
            }
            send(&[word]);
            return;
        }
        // The form of the terminal's own marks on the keys (LAUNCH, OPEN,
        // PANE, START_IN: a zero byte, then more) is never a key: one
        // that came so - an input method's text, a driver's - is dropped,
        // so that no typing can stand for a mark (term-20). A lone zero
        // byte, Ctrl+Space, is a key.
        if key.len() > 1 && key[0] == 0 {
            self.dropped += 1;
            return;
        }
        if !self.waited {
            if key.is_empty() || key.len() > 255 || !self.has_room(key.len()) {
                self.dropped += 1;
                return;
            }
            self.kept[self.kept_length] = key.len() as u8;
            self.kept[self.kept_length + 1..self.kept_length + 1 + key.len()].copy_from_slice(key);
            self.kept_length += 1 + key.len();
            return;
        }
        self.take(key, echo, send);
    }

    /// A key taken: edited, shown, sent - the reader waits. A piece sent
    /// ends the wait.
    fn take(&mut self, key: &[u8], echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        let echoing = self.mode & ECHO != 0;
        if self.mode & CANONICAL == 0 {
            // Raw: the key as it is. Shown only if it is something to
            // see - a control code or an escape is not.
            if echoing && (key == b"\n" || key.first().is_some_and(|&b| b >= 0x20 && b != DELETE)) {
                echo(key);
            }
            self.waited = false;
            if let [byte] = *key {
                if abi::stream::is_word(byte) {
                    // Alone, the shell would take "\x03" for SIGINT,
                    // "\x1c" for SIGQUIT, "\x1a" for SIGTSTP and "\x04"
                    // for the end of the input. (A signal key with
                    // signals on never gets here: `key` took it.) Before
                    // k45-tty-1 only Ctrl+C and Ctrl+D were marked, and a
                    // raw Ctrl+Z without signals stopped the job anyway.
                    let mut marked = [0u8; LITERAL.len() + 1];
                    marked[..LITERAL.len()].copy_from_slice(LITERAL);
                    marked[LITERAL.len()] = byte;
                    send(&marked);
                    return;
                }
            }
            send(key);
            return;
        }
        // The special characters first (k45-tty-1): each is whichever key
        // c_cc says, or none.
        // In Linux's order (k45-tty-1's review): the editing keys before
        // VEOF, so a key that is both erases.
        let special = if self.is_char(key, CHAR_ERASE) {
            Some(CHAR_ERASE)
        } else if self.is_char(key, CHAR_KILL) {
            Some(CHAR_KILL)
        } else if self.is_char(key, CHAR_WERASE) || key == [ESC, BACKSPACE] {
            Some(CHAR_WERASE)
        } else if self.is_char(key, CHAR_EOF) {
            Some(CHAR_EOF)
        } else {
            None
        };
        match (special, key) {
            (None, b"\n") => {
                if echoing {
                    echo(b"\n");
                }
                self.line[self.length] = b'\n';
                self.waited = false;
                send(&self.line[..self.length + 1]);
                self.length = 0;
            }
            (Some(CHAR_ERASE), _) => {
                if let Some(gone) = self.rub_out() {
                    if echoing {
                        self.echo_erase(gone, echo);
                    }
                }
            }
            (Some(CHAR_KILL), _) => {
                while let Some(gone) = self.rub_out() {
                    if echoing {
                        self.echo_erase(gone, echo);
                    }
                }
            }
            // A word back (lineedit-words): Ctrl+W, POSIX's WERASE, and
            // Ctrl or Alt with Backspace (ESC BS) - back over blanks, then
            // to the blank before the word. Before, both did nothing here.
            (Some(CHAR_WERASE), _) => {
                let mut seen_word = false;
                while let Some(last) = self.last_char() {
                    let blank = last == ' ' || last == '\t';
                    if blank && seen_word {
                        break;
                    }
                    seen_word |= !blank;
                    if let Some(gone) = self.rub_out() {
                        if echoing {
                            self.echo_erase(gone, echo);
                        }
                    }
                }
            }
            (Some(_), _) if self.length == 0 => {
                // VEOF on an empty line: the end of the input, the
                // shell's word for it whatever the key.
                self.waited = false;
                send(&[abi::stream::END]);
            }
            (Some(_), _) => {
                self.waited = false;
                send(&self.line[..self.length]);
                self.length = 0;
            }
            // Other control keys, escapes: nothing yet. (A special
            // character that is not a control key - VERASE as '#' - is
            // taken above; with it changed, '#' is text again.)
            (None, [first, ..]) if *first < 0x20 || *first == DELETE => {}
            (None, text) if self.length + text.len() <= LINE_MAX => {
                self.line[self.length..self.length + text.len()].copy_from_slice(text);
                self.length += text.len();
                if echoing {
                    echo(text);
                }
            }
            _ => {} // the line is full
        }
    }

    /// Pasted text (K120): typed in as if by the keyboard, a character
    /// at a time - each line's end an Enter ("\r\n" and "\r" too).
    /// Other control codes in it are dropped: a pasted Ctrl+C must not
    /// stop a program, nor a pasted escape move anything.
    pub fn paste(&mut self, text: &[u8], echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        let mut rest = text;
        while let Some(&first) = rest.first() {
            let size = if first == b'\r' && rest.get(1) == Some(&b'\n') {
                2
            } else if first < 0x80 {
                1
            } else {
                // A character's bytes: its first says how many, and only
                // the ones that are its continuation are taken with it.
                let wanted = match first {
                    0xC0..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    0xF0..=0xF7 => 4,
                    _ => 1,
                };
                1 + rest[1..].iter().take(wanted - 1).take_while(|&&b| b & 0xC0 == 0x80).count()
            };
            let (character, after) = rest.split_at(size);
            rest = after;
            match first {
                b'\r' | b'\n' => self.key_as(b"\n", false, echo, send),
                _ if first < 0x20 || first == DELETE => {}
                _ => self.key_as(character, false, echo, send),
            }
        }
    }

    /// Pasted text between ESC [ 200 ~ and ESC [ 201 ~ (term-16), outside
    /// the canonical mode: the marks are keys of their own, so that they
    /// keep their place among the keys kept for the reader's next READ -
    /// sent past the discipline, the end could reach the reader before
    /// the paste it ends. The end always arrives: if the paste filled the
    /// keys kept, its last characters make room for it (a reader left
    /// waiting for an end would take every later Enter as pasted). In
    /// the canonical mode, as `paste`.
    pub fn paste_bracketed(&mut self, text: &[u8], echo: &mut impl FnMut(&[u8]), send: &mut impl FnMut(&[u8])) {
        if self.mode & CANONICAL != 0 {
            return self.paste(text, echo, send);
        }
        let dropped = self.dropped;
        self.key(PASTE_START, echo, send);
        self.paste(text, echo, send);
        while !self.has_room(PASTE_END_CUT.len()) && self.drop_last_kept() {}
        // Cut: the reader that asked by the mode is told so - a path cut
        // short is another path, and the line must not run unseen.
        let cut = self.dropped > dropped && self.mode & PASTE != 0;
        self.key(if cut { PASTE_END_CUT } else { PASTE_END }, echo, send);
    }

    /// The last key kept taken off (term-16): false if none is.
    fn drop_last_kept(&mut self) -> bool {
        let mut at = 0;
        let mut last = None;
        while at < self.kept_length {
            last = Some(at);
            at += 1 + self.kept[at] as usize;
        }
        match last {
            Some(at) => {
                self.kept_length = at;
                self.dropped += 1;
                true
            }
            None => false,
        }
    }

    /// Takes the last character (however many bytes) off the line;
    /// false if there was none.
    /// The last character taken off the line: which it was.
    /// The line's last character, if any (as `rub_out` would take it).
    fn last_char(&self) -> Option<char> {
        let mut start = self.length.checked_sub(1)?;
        while start > 0 && self.line[start] & 0xC0 == 0x80 {
            start -= 1;
        }
        Some(core::str::from_utf8(&self.line[start..self.length]).ok().and_then(|s| s.chars().next()).unwrap_or('?'))
    }

    fn rub_out(&mut self) -> Option<char> {
        if self.length == 0 {
            return None;
        }
        let end = self.length;
        self.length -= 1;
        while self.length > 0 && self.line[self.length] & 0xC0 == 0x80 {
            self.length -= 1;
        }
        Some(core::str::from_utf8(&self.line[self.length..end]).ok().and_then(|s| s.chars().next()).unwrap_or('?'))
    }

    /// What shows `gone` taken off the end of the line (K117): back over
    /// its cells, blank them, back again - one cell, or two for a wide
    /// character. A mark takes no cell of its own: it is in its letter's,
    /// so the terminal is taken back to that letter and given it again
    /// with the marks it still has.
    fn echo_erase(&self, gone: char, echo: &mut impl FnMut(&[u8])) {
        match script::cells(gone) {
            2 => echo(b"\x08\x08  \x08\x08"),
            0 => {
                // The letter the mark was on: back over the marks before it.
                // Only if what is left is text: bytes that are not UTF-8
                // (a serial line's or an SSH client's - they come a byte
                // at a time, and are not checked) have no letter to draw
                // again, and are shown as nothing - as a mark alone at
                // the start. Before, `unwrap_or("")` here left `start` at
                // the line's length past the end of "": `text[start..]`
                // panicked (pty-1's bug 1, found by its fuzz target).
                let Ok(text) = core::str::from_utf8(&self.line[..self.length]) else { return };
                let mut start = self.length;
                for (at, c) in text.char_indices().rev() {
                    start = at;
                    if script::cells(c) != 0 {
                        break;
                    }
                }
                let base = text[start..].chars().next();
                match base {
                    Some(base) => {
                        for _ in 0..script::cells(base).max(1) {
                            echo(b"\x08");
                        }
                        echo(&self.line[start..self.length]);
                    }
                    None => {} // a mark alone at the start: it had a cell
                }
            }
            _ => echo(b"\x08 \x08"), // back, blank, back
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Typed keys, and what was shown and sent (each piece sent apart),
    /// to a reader that waits again as soon as it has a piece.
    fn run(discipline: &mut Discipline, keys: &[&[u8]]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let (mut shown, mut sent) = (Vec::new(), Vec::new());
        for key in keys {
            discipline.key(key, &mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
            while !discipline.waited() {
                discipline.read(&mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
            }
        }
        (shown, sent)
    }

    /// Typed keys, to a reader that does not wait again by itself.
    fn typed_to(discipline: &mut Discipline, keys: &[&[u8]]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let (mut shown, mut sent) = (Vec::new(), Vec::new());
        for key in keys {
            discipline.key(key, &mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
        }
        (shown, sent)
    }

    fn read(discipline: &mut Discipline) -> (Vec<u8>, Vec<Vec<u8>>) {
        let (mut shown, mut sent) = (Vec::new(), Vec::new());
        discipline.read(&mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
        (shown, sent)
    }

    #[test]
    fn a_new_reader_sees_keys_typed_before_it_asked_after_its_own_text() {
        let mut discipline = Discipline::not_asked();
        let (shown, sent) = typed_to(&mut discipline, &[b"c", b"o"]);
        assert!(shown.is_empty() && sent.is_empty(), "nothing shown before the reader asks");
        assert!(!discipline.waited());
        // The reader shows its greeting (not this logic's), then asks.
        let (shown, sent) = read(&mut discipline);
        assert_eq!(shown, b"co");
        assert!(sent.is_empty());
        assert!(discipline.waited());
        let (shown, sent) = typed_to(&mut discipline, &[b"\n"]);
        assert_eq!((shown, sent), (b"\n".to_vec(), vec![b"co\n".to_vec()]));
    }

    #[test]
    fn keys_typed_while_nobody_waits_are_kept_unseen() {
        let mut discipline = Discipline::new();
        // The first line: the terminal starts as if asked.
        let (shown, sent) = typed_to(&mut discipline, &[b"a", b"\n", b"b", b"c", b"\n", b"d"]);
        assert_eq!(shown, b"a\n");
        assert_eq!(sent, vec![b"a\n".to_vec()]);
        assert!(!discipline.waited());
        // Asked again: one line taken, shown and sent; the rest kept.
        let (shown, sent) = read(&mut discipline);
        assert_eq!(shown, b"bc\n");
        assert_eq!(sent, vec![b"bc\n".to_vec()]);
        // Again: "d" taken and shown; no line yet, so it still waits.
        let (shown, sent) = read(&mut discipline);
        assert_eq!(shown, b"d");
        assert!(sent.is_empty());
        assert!(discipline.waited());
        let (shown, sent) = typed_to(&mut discipline, &[b"\n"]);
        assert_eq!((shown, sent), (b"\n".to_vec(), vec![b"d\n".to_vec()]));
    }

    #[test]
    fn ctrl_c_is_taken_at_once_and_drops_what_was_kept() {
        let mut discipline = Discipline::new();
        typed_to(&mut discipline, &[b"\n", b"x", b"y"]);
        let (shown, sent) = typed_to(&mut discipline, &[b"\x03"]);
        assert_eq!(shown, b"^C\n");
        assert_eq!(sent, vec![b"\x03".to_vec()]);
        let (shown, sent) = read(&mut discipline);
        assert!(shown.is_empty() && sent.is_empty());
    }

    #[test]
    fn keys_past_the_room_are_dropped_and_counted() {
        let mut discipline = Discipline::new();
        typed_to(&mut discipline, &[b"\n"]);
        assert!(discipline.has_room(1));
        let keys: Vec<&[u8]> = vec![b"x"; KEPT_MAX / 2 + 3];
        typed_to(&mut discipline, &keys);
        assert!(!discipline.has_room(1));
        assert_eq!(discipline.take_dropped(), 3);
        assert_eq!(discipline.take_dropped(), 0);
    }

    fn typed(keys: &[&[u8]]) -> (Vec<u8>, Vec<Vec<u8>>) {
        run(&mut Discipline::new(), keys)
    }

    #[test]
    fn a_line_is_sent_whole_at_enter() {
        let (shown, sent) = typed(&[b"l", b"s", b"\n"]);
        assert_eq!(shown, b"ls\n");
        assert_eq!(sent, vec![b"ls\n".to_vec()]);
    }

    #[test]
    fn nothing_is_sent_before_enter() {
        let (shown, sent) = typed(&[b"l", b"s"]);
        assert_eq!(shown, b"ls");
        assert!(sent.is_empty());
    }

    #[test]
    fn backspace_takes_a_whole_character_away() {
        // "é" is two bytes; Backspace and DEL both rub out.
        let (shown, sent) = typed(&[b"a", "\u{e9}".as_bytes(), b"\x08", b"b", b"\x7f", b"c", b"\n"]);
        assert_eq!(sent, vec![b"ac\n".to_vec()]);
        assert_eq!(shown, "a\u{e9}\x08 \x08b\x08 \x08c\n".as_bytes());
    }

    #[test]
    fn backspace_takes_a_wide_character_or_a_mark_away() {
        // 中 takes two cells: back two, blank two, back two.
        let (shown, sent) = typed(&["\u{4E2D}".as_bytes(), b"\x08", b"\n"]);
        assert_eq!(shown, "\u{4E2D}\x08\x08  \x08\x08\n".as_bytes());
        assert_eq!(sent, vec![b"\n".to_vec()]);
        // क् then Backspace: the virama is a mark in क's cell, so the
        // terminal goes back to क and is given it again, bare.
        let (shown, sent) = typed(&["\u{915}\u{94D}".as_bytes(), b"\x08", b"x", b"\n"]);
        assert_eq!(shown, "\u{915}\u{94D}\x08\u{915}x\n".as_bytes());
        assert_eq!(sent, vec!["\u{915}x\n".as_bytes().to_vec()]);
    }

    #[test]
    fn backspace_on_an_empty_line_shows_nothing() {
        let (shown, sent) = typed(&[b"\x08", b"\n"]);
        assert_eq!(shown, b"\n");
        assert_eq!(sent, vec![b"\n".to_vec()]);
    }

    #[test]
    fn rubbing_out_a_mark_after_bytes_that_are_not_text_shows_nothing() {
        // A lone lead byte, then U+0301 (a mark, no cell of its own):
        // the bytes a serial line or an SSH client may send. Backspace
        // took the mark off and panicked looking for its letter (pty-1's
        // bug 1). Now it shows nothing, and the line keeps the byte.
        let (shown, sent) = typed(&[b"\xc3", "\u{301}".as_bytes(), b"\x7f", b"\n"]);
        assert_eq!(shown, b"\xc3\xcc\x81\n");
        assert_eq!(sent, [b"\xc3\n".to_vec()]);
    }

    #[test]
    fn ctrl_u_rubs_out_the_line() {
        let (shown, sent) = typed(&[b"a", b"b", b"\x15", b"c", b"\n"]);
        assert_eq!(shown, b"ab\x08 \x08\x08 \x08c\n");
        assert_eq!(sent, vec![b"c\n".to_vec()]);
    }

    #[test]
    fn ctrl_w_and_ctrl_backspace_rub_out_a_word() {
        // lineedit-words: back over the blank, then the word - "é" whole.
        let (shown, sent) = typed(&[b"a", b" ", "é".as_bytes(), b"b", b" ", b"\x17", b"c", b"\n"]);
        assert_eq!(shown, "a éb \x08 \x08\x08 \x08\x08 \x08c\n".as_bytes());
        assert_eq!(sent, vec![b"a c\n".to_vec()]);
        let (_, sent) = typed(&[b"x", b"y", b" ", b"z", b"\x1b\x08", b"\x1b\x08", b"w", b"\n"]);
        assert_eq!(sent, vec![b"w\n".to_vec()]);
        // On an empty line: nothing.
        let (shown, sent) = typed(&[b"\x17", b"\n"]);
        assert_eq!((shown, sent), (b"\n".to_vec(), vec![b"\n".to_vec()]));
    }

    #[test]
    fn ctrl_c_drops_the_line_and_is_sent_alone() {
        let (shown, sent) = typed(&[b"a", b"\x03", b"b", b"\n"]);
        assert_eq!(shown, b"a^C\nb\n");
        assert_eq!(sent, vec![b"\x03".to_vec(), b"b\n".to_vec()]);
    }

    #[test]
    fn ctrl_d_ends_the_input_or_sends_the_half_line() {
        assert_eq!(typed(&[b"\x04"]).1, vec![b"\x04".to_vec()]);
        let (shown, sent) = typed(&[b"a", b"\x04", b"b", b"\n"]);
        assert_eq!(shown, b"ab\n");
        assert_eq!(sent, vec![b"a".to_vec(), b"b\n".to_vec()]);
    }

    #[test]
    fn other_control_keys_and_escapes_do_nothing() {
        let (shown, sent) = typed(&[b"\t", b"\x1b[A", b"x", b"\n"]);
        assert_eq!(shown, b"x\n");
        assert_eq!(sent, vec![b"x\n".to_vec()]);
    }

    #[test]
    fn a_full_line_takes_no_more() {
        let mut keys: Vec<&[u8]> = vec![b"x"; LINE_MAX + 5];
        keys.push(b"\n");
        let (shown, sent) = typed(&keys);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].len(), LINE_MAX + 1);
        assert_eq!(shown.len(), LINE_MAX + 1);
    }

    #[test]
    fn raw_sends_every_key_as_it_comes() {
        let mut discipline = Discipline::new();
        discipline.set_mode(0, &mut |_: &[u8]| panic!("nothing was typed"));
        let (shown, sent) = run(&mut discipline, &[b"a", b"\x08", b"\x1b[A", b"\n"]);
        assert!(shown.is_empty());
        assert_eq!(sent, vec![b"a".to_vec(), b"\x08".to_vec(), b"\x1b[A".to_vec(), b"\n".to_vec()]);
    }

    /// No key, paste or typed line is ever sent in the form of the
    /// terminal's marks (term-20): what starts with a zero byte and goes
    /// on - but the discipline's own LITERAL, which it makes itself.
    fn no_mark_in(sent: &[Vec<u8>]) {
        for piece in sent {
            let marked = piece.len() > 1 && piece[0] == 0;
            assert!(!marked || (piece.starts_with(abi::stream::LITERAL) && piece.len() == abi::stream::LITERAL.len() + 1), "a mark sent: {piece:?}");
            assert!(abi::stream::start_in(piece).is_none() && abi::stream::pane_asked(piece).is_none() && abi::stream::launched(piece).is_none() && abi::stream::opened(piece).is_none() && abi::stream::resized(piece).is_none());
        }
    }

    #[test]
    fn no_typing_or_paste_can_make_a_mark() {
        // winch-1: RESIZED too, a size of 80 by 24.
        let marks: [&[u8]; 5] = [b"\0start-in\0/etc", b"\0pane\0/etc", b"\0launch\0x", b"\0open\0/etc", b"\0resized\0\x50\0\x18\0"];
        for mode in [0, SIGNALS, CANONICAL | ECHO | SIGNALS] {
            // As one key (an input method's text, a driver's bytes).
            let mut discipline = Discipline::new();
            discipline.set_mode(mode, &mut |_: &[u8]| {});
            let (_, sent) = run(&mut discipline, &[marks[0], marks[1], marks[2], marks[3], marks[4], b"\n"]);
            no_mark_in(&sent);
            // Typed a byte at a time, then Enter.
            let mut discipline = Discipline::new();
            discipline.set_mode(mode, &mut |_: &[u8]| {});
            let keys: Vec<&[u8]> = marks.iter().flat_map(|mark| mark.chunks(1)).chain([&b"\n"[..]]).collect();
            let (_, sent) = run(&mut discipline, &keys);
            no_mark_in(&sent);
            // Pasted, plain and bracketed, a mark on each line.
            for bracketed in [false, true] {
                let mut discipline = Discipline::new();
                discipline.set_mode(mode | PASTE, &mut |_: &[u8]| {});
                let text = marks.join(&b"\n"[..]);
                let mut sent = Vec::new();
                if bracketed {
                    discipline.paste_bracketed(&text, &mut |_: &[u8]| {}, &mut |piece: &[u8]| sent.push(piece.to_vec()));
                } else {
                    discipline.paste(&text, &mut |_: &[u8]| {}, &mut |piece: &[u8]| sent.push(piece.to_vec()));
                }
                no_mark_in(&sent);
            }
        }
        // A lone zero byte (Ctrl+Space) is still a key in a raw mode.
        let mut discipline = Discipline::new();
        discipline.set_mode(0, &mut |_: &[u8]| {});
        let (_, sent) = run(&mut discipline, &[b"\0"]);
        assert_eq!(sent, vec![b"\0".to_vec()]);
    }

    #[test]
    fn raw_sends_ctrl_c_and_ctrl_d_marked_as_keys() {
        let mut discipline = Discipline::new();
        discipline.set_mode(0, &mut |_: &[u8]| panic!("nothing was typed"));
        let (shown, sent) = run(&mut discipline, &[b"\x03", b"\x04"]);
        assert!(shown.is_empty());
        assert_eq!(sent, vec![b"\0key\0\x03".to_vec(), b"\0key\0\x04".to_vec()]);
        assert_eq!(abi::stream::as_typed(&sent[0]), b"\x03");
        assert_eq!(abi::stream::as_typed(&sent[1]), b"\x04");
    }

    #[test]
    fn raw_with_signals_marks_only_ctrl_d() {
        let mut discipline = Discipline::new();
        discipline.set_mode(SIGNALS, &mut |_: &[u8]| {});
        let (_, sent) = run(&mut discipline, &[b"\x04", b"\x03"]);
        assert_eq!(sent, vec![b"\0key\0\x04".to_vec(), b"\x03".to_vec()]);
    }

    #[test]
    fn raw_with_echo_shows_what_can_be_seen() {
        let mut discipline = Discipline::new();
        discipline.set_mode(ECHO, &mut |_: &[u8]| {});
        let (shown, _) = run(&mut discipline, &[b"a", b"\x08", b"\x1b[A", b"\n"]);
        assert_eq!(shown, b"a\n");
    }

    /// K45: Ctrl+Z is a signal key as Ctrl+C is - sent alone, the line
    /// typed so far dropped, "^Z" shown - and only under SIGNALS.
    #[test]
    fn ctrl_z_is_a_signal_key_under_signals_only() {
        let mut discipline = Discipline::new();
        let (shown, sent) = run(&mut discipline, &[b"a", b"b", b"\x1a"]);
        assert_eq!(shown, b"ab^Z\n");
        assert_eq!(sent, vec![b"\x1a".to_vec()]);
        assert!(discipline.line().is_empty());
        // Without SIGNALS it is a key like any other - marked, so that the
        // shell does not take it for its word (k45-tty-1: it was sent
        // bare, and the shell stopped the job anyway).
        discipline.set_mode(0, &mut |_: &[u8]| {});
        let (shown, sent) = run(&mut discipline, &[b"\x1a"]);
        assert!(shown.is_empty());
        assert_eq!(sent, vec![b"\0key\0\x1a".to_vec()]);
        assert_eq!(abi::stream::as_typed(&sent[0]), b"\x1a");
    }

    /// k45-tty-1: POSIX's four cases of VMIN and VTIME.
    #[test]
    fn a_timed_read_by_posixs_four_cases() {
        // VMIN 0, VTIME 0: done at once, with or without bytes.
        assert_eq!(timed_read_deadline(0, 0, 0, 100, 100), Some(0));
        assert!(!timed_read_done(0, 0, 8) && timed_read_done(0, 1, 8));
        // VMIN 0, VTIME 5 (50 ticks): from the read's start, not the last byte.
        assert_eq!(timed_read_deadline(0, 50, 0, 100, 130), Some(150));
        // VMIN 3, VTIME 0: for ever, until 3 - or the buffer is full.
        assert_eq!(timed_read_deadline(3, 0, 2, 100, 130), None);
        assert!(!timed_read_done(3, 2, 8) && timed_read_done(3, 3, 8) && timed_read_done(3, 2, 2));
        // VMIN 3, VTIME 5: no timer before the first byte, then from the last.
        assert_eq!(timed_read_deadline(3, 50, 0, 100, 100), None);
        assert_eq!(timed_read_deadline(3, 50, 1, 100, 130), Some(180));
        assert_eq!(timed_read_deadline(3, 50, 2, 100, u64::MAX), Some(u64::MAX));
    }

    /// k45-tty-1: a discipline in `mode` with `chars` changed at `index`.
    fn with_chars(mode: u8, changes: &[(usize, u8)]) -> Discipline {
        let mut discipline = Discipline::new();
        let mut chars = CHARS_DEFAULT;
        for &(index, value) in changes {
            chars[index] = value;
        }
        discipline.set_mode_and_chars(mode, chars, &mut |_: &[u8]| {});
        discipline
    }

    #[test]
    fn a_changed_intr_key_sends_the_interrupt_word_and_ctrl_c_is_a_key() {
        // Canonical: ^X drops the line and is sent as "\x03", echoed "^X";
        // Ctrl+C is a control key, which does nothing here.
        let mut discipline = with_chars(DEFAULT, &[(CHAR_INTR, 0x18)]);
        let (shown, sent) = run(&mut discipline, &[b"a", b"\x03", b"b", b"\x18", b"c", b"\n"]);
        assert_eq!(shown, b"ab^X\nc\n");
        assert_eq!(sent, vec![b"\x03".to_vec(), b"c\n".to_vec()]);
        // Raw with signals: Ctrl+C reaches the reader as a key, marked.
        let mut discipline = with_chars(SIGNALS, &[(CHAR_INTR, 0x18)]);
        let (_, sent) = run(&mut discipline, &[b"\x03", b"\x18"]);
        assert_eq!(sent, vec![b"\0key\0\x03".to_vec(), b"\x03".to_vec()]);
    }

    #[test]
    fn quit_is_a_signal_key_and_any_key_can_be_it() {
        let mut discipline = Discipline::new();
        let (shown, sent) = run(&mut discipline, &[b"a", b"\x1c"]);
        assert_eq!((shown, sent), (b"a^\\\n".to_vec(), vec![b"\x1c".to_vec()]));
        assert!(discipline.line().is_empty());
        // VQUIT as ^X; a printable VSUSP is echoed as itself.
        let mut discipline = with_chars(SIGNALS | ECHO, &[(CHAR_QUIT, 0x18), (CHAR_SUSP, b'q')]);
        let (shown, sent) = run(&mut discipline, &[b"\x18", b"q", b"\x1c"]);
        assert_eq!(sent, vec![b"\x1c".to_vec(), b"\x1a".to_vec(), b"\0key\0\x1c".to_vec()]);
        assert_eq!(shown, b"^X\nq\n");
    }

    #[test]
    fn a_disabled_character_is_no_keys() {
        // VSUSP off: Ctrl+Z is a key, marked in a raw mode, nothing in
        // the canonical one; VINTR off the same.
        let mut discipline = with_chars(SIGNALS, &[(CHAR_SUSP, DISABLED), (CHAR_INTR, DISABLED)]);
        let (_, sent) = run(&mut discipline, &[b"\x1a", b"\x03"]);
        assert_eq!(sent, vec![b"\0key\0\x1a".to_vec(), b"\0key\0\x03".to_vec()]);
        let mut discipline = with_chars(DEFAULT, &[(CHAR_SUSP, DISABLED), (CHAR_EOF, DISABLED), (CHAR_ERASE, DISABLED)]);
        let (shown, sent) = run(&mut discipline, &[b"a", b"\x1a", b"\x04", b"\x7f", b"\x08", b"\n"]);
        assert_eq!((shown, sent), (b"a\n".to_vec(), vec![b"a\n".to_vec()]));
        // A disabled character is never the zero byte typed (Ctrl+Space).
        let mut discipline = with_chars(SIGNALS, &[(CHAR_INTR, DISABLED)]);
        let (_, sent) = run(&mut discipline, &[b"\0"]);
        assert_eq!(sent, vec![b"\0".to_vec()]);
    }

    #[test]
    fn erase_kill_and_werase_are_the_characters_set() {
        // The classic '#' and '@': text no more, and Backspace text no
        // more either (it is a control key: nothing).
        let mut discipline = with_chars(DEFAULT, &[(CHAR_ERASE, b'#'), (CHAR_KILL, b'@'), (CHAR_WERASE, b'!')]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"#", b"c", b"\x7f", b"\n", b"x", b"@", b"y", b"\x15", b"\n", b"p", b" ", b"q", b"!", b"\x17", b"\n"]);
        assert_eq!(sent, vec![b"ac\n".to_vec(), b"y\n".to_vec(), b"p \n".to_vec()]);
        // VERASE as BS: DEL erases too - the Backspace key's two codes.
        let mut discipline = with_chars(DEFAULT, &[(CHAR_ERASE, 0x08)]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"\x7f", b"c", b"\x08", b"\n"]);
        assert_eq!(sent, vec![b"a\n".to_vec()]);
        // '#' is text again with the defaults.
        let (_, sent) = typed(&[b"#", b"\n"]);
        assert_eq!(sent, vec![b"#\n".to_vec()]);
    }

    /// k45-tty-1's review: the editing characters before VEOF, as Linux
    /// checks them - '#' as both VERASE and VEOF erases.
    #[test]
    fn erase_comes_before_eof() {
        let mut discipline = with_chars(DEFAULT, &[(CHAR_ERASE, b'#'), (CHAR_EOF, b'#')]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"#", b"c", b"\n"]);
        assert_eq!(sent, vec![b"ac\n".to_vec()]);
        let mut discipline = with_chars(DEFAULT, &[(CHAR_KILL, b'@'), (CHAR_EOF, b'@')]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"@", b"c", b"\n"]);
        assert_eq!(sent, vec![b"c\n".to_vec()]);
        let mut discipline = with_chars(DEFAULT, &[(CHAR_WERASE, b'!'), (CHAR_EOF, b'!')]);
        let (_, sent) = run(&mut discipline, &[b"a", b" ", b"b", b"!", b"c", b"\n"]);
        assert_eq!(sent, vec![b"a c\n".to_vec()]);
    }

    /// k45-tty-1's review: BS and DEL are told apart when either is a
    /// character of its own - VERASE DEL with VKILL BS kills on BS. The
    /// other is the Backspace key's second code only when it is nothing
    /// else (a PC sends BS, a serial line DEL, for the same key).
    #[test]
    fn bs_and_del_are_apart_when_both_are_set() {
        let mut discipline = with_chars(DEFAULT, &[(CHAR_KILL, 0x08)]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"\x08", b"c", b"\x7f", b"d", b"\n"]);
        assert_eq!(sent, vec![b"d\n".to_vec()]);
        let mut discipline = with_chars(DEFAULT, &[(CHAR_ERASE, 0x08), (CHAR_WERASE, 0x7f)]);
        let (_, sent) = run(&mut discipline, &[b"a", b" ", b"b", b"c", b"\x08", b"\x7f", b"d", b"\n"]);
        assert_eq!(sent, vec![b"a d\n".to_vec()]);
        // With the defaults (VERASE DEL), BS still erases: nothing else is it.
        let (_, sent) = typed(&[b"a", b"b", b"\x08", b"\n"]);
        assert_eq!(sent, vec![b"a\n".to_vec()]);
    }

    /// k45-tty-1's second review: only the characters in use make BS and
    /// DEL two keys - VMIN or VTIME (numbers, not keys) equal to 0x08 or
    /// 0x7f, or a signal character with ISIG off, leave Backspace's two
    /// codes one key for VERASE.
    #[test]
    fn only_active_characters_part_bs_and_del() {
        for index in [CHAR_MIN, CHAR_TIME] {
            for code in [0x08, 0x7f] {
                let mut discipline = with_chars(DEFAULT, &[(index, code)]);
                let (_, sent) = run(&mut discipline, &[b"a", b"b", b"\x08", b"\n"]);
                assert_eq!(sent, vec![b"a\n".to_vec()], "VMIN/VTIME {code:#x}: BS still erases");
                let (_, sent) = run(&mut discipline, &[b"a", b"b", b"\x7f", b"\n"]);
                assert_eq!(sent, vec![b"a\n".to_vec()], "VMIN/VTIME {code:#x}: DEL still erases");
            }
        }
        // VINTR BS with ISIG off: not a key in use, so BS erases.
        let mut discipline = with_chars(CANONICAL | ECHO, &[(CHAR_INTR, 0x08)]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"\x08", b"\n"]);
        assert_eq!(sent, vec![b"a\n".to_vec()]);
        // With ISIG on it is VINTR's.
        let mut discipline = with_chars(DEFAULT, &[(CHAR_INTR, 0x08)]);
        let (_, sent) = run(&mut discipline, &[b"a", b"b", b"\x08"]);
        assert_eq!(sent, vec![b"\x03".to_vec()]);
    }

    /// k45-tty-1's review: a signal key at or above 0x80 is echoed as
    /// "M-" and its low half, not as a lone byte a screen cannot show.
    #[test]
    fn a_high_signal_key_is_echoed_with_m() {
        let mut discipline = with_chars(DEFAULT, &[(CHAR_INTR, 0xe9)]);
        let (shown, sent) = run(&mut discipline, &[b"a", &[0xe9]]);
        assert_eq!(shown, b"aM-i\n");
        assert_eq!(sent, vec![b"\x03".to_vec()]);
        let mut discipline = with_chars(DEFAULT, &[(CHAR_QUIT, 0x83)]);
        let (shown, _) = run(&mut discipline, &[&[0x83]]);
        assert_eq!(shown, b"M-^C\n");
        let mut discipline = with_chars(DEFAULT, &[(CHAR_QUIT, 0xff)]);
        let (shown, _) = run(&mut discipline, &[&[0xff]]);
        assert_eq!(shown, b"M-^?\n");
    }

    /// k45-tty-1's second review: a mode change sends the reader only
    /// what was typed (the half line a raw mode lets go), never anything
    /// about the mode - the shell hears of it from the program.
    #[test]
    fn a_mode_change_sends_only_what_was_typed() {
        let mut chars = CHARS_DEFAULT;
        chars[CHAR_INTR] = 0x18;
        let long = abi::display::mode_message(SIGNALS, &chars);
        let mut discipline = Discipline::new();
        let (_, mut sent) = typed_to(&mut discipline, &[b"a"]);
        discipline.mode_message(&long, &mut |b: &[u8]| sent.push(b.to_vec()));
        assert_eq!(sent, vec![b"a".to_vec()]);
    }

    /// k45-tty-1's review: libc sends the short form, then the long one
    /// (an old receiver takes the mode from the first and leaves the
    /// second): the half line typed goes once, the characters are the
    /// long form's.
    #[test]
    fn the_short_form_then_the_long_one_is_the_long_one() {
        let mut chars = CHARS_DEFAULT;
        chars[CHAR_INTR] = 0x18;
        let long = abi::display::mode_message(SIGNALS, &chars);
        let mut alone = Discipline::new();
        let (_, mut sent_alone) = typed_to(&mut alone, &[b"a", b"b"]);
        alone.mode_message(&long, &mut |b: &[u8]| sent_alone.push(b.to_vec()));
        let mut both = Discipline::new();
        let (_, mut sent_both) = typed_to(&mut both, &[b"a", b"b"]);
        both.mode_message(&[abi::display::MODE, SIGNALS], &mut |b: &[u8]| sent_both.push(b.to_vec()));
        both.mode_message(&long, &mut |b: &[u8]| sent_both.push(b.to_vec()));
        assert_eq!(sent_both, sent_alone);
        assert_eq!((both.mode(), both.chars()), (SIGNALS, chars));
    }

    #[test]
    fn a_printable_signal_key_pasted_sends_no_signal() {
        let mut discipline = with_chars(DEFAULT, &[(CHAR_INTR, b'q')]);
        let (_, sent) = pasted(&mut discipline, b"quit\n");
        assert_eq!(sent, vec![b"quit\n".to_vec()]);
        let (_, sent) = run(&mut discipline, &[b"q"]);
        assert_eq!(sent, vec![b"\x03".to_vec()]);
    }

    #[test]
    fn a_changed_eof_key_ends_the_input_and_ctrl_d_does_not() {
        let mut discipline = with_chars(DEFAULT, &[(CHAR_EOF, 0x05)]);
        let (_, sent) = run(&mut discipline, &[b"a", b"\x04", b"b", b"\x05", b"\x05"]);
        assert_eq!(sent, vec![b"ab".to_vec(), b"\x04".to_vec()]);
    }

    #[test]
    fn the_short_mode_message_puts_the_characters_back() {
        let mut discipline = with_chars(DEFAULT, &[(CHAR_INTR, 0x18), (CHAR_MIN, 0), (CHAR_TIME, 5)]);
        assert_eq!(discipline.chars()[CHAR_TIME], 5);
        assert!(discipline.mode_message(&[abi::display::MODE, DEFAULT], &mut |_: &[u8]| {}));
        assert_eq!(discipline.chars(), CHARS_DEFAULT);
        // set_mode itself (the shell's stty, the short form's callers) too.
        let mut discipline = with_chars(DEFAULT, &[(CHAR_INTR, 0x18)]);
        discipline.set_mode(SIGNALS, &mut |_: &[u8]| {});
        assert_eq!(discipline.chars(), CHARS_DEFAULT);
        let long = abi::display::mode_message(SIGNALS, &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert!(discipline.mode_message(&long, &mut |_: &[u8]| {}));
        assert_eq!((discipline.mode(), discipline.chars()), (SIGNALS, [1, 2, 3, 4, 5, 6, 7, 8, 9]));
        assert!(!discipline.mode_message(&long[..5], &mut |_: &[u8]| {}));
        assert_eq!(discipline.mode(), SIGNALS);
    }

    #[test]
    fn raw_with_signals_keeps_ctrl_c_a_signal() {
        let mut discipline = Discipline::new();
        discipline.set_mode(SIGNALS, &mut |_: &[u8]| {});
        let (shown, sent) = run(&mut discipline, &[b"a", b"\x03"]);
        assert!(shown.is_empty());
        assert_eq!(sent, vec![b"a".to_vec(), b"\x03".to_vec()]);
    }

    #[test]
    fn leaving_canonical_sends_the_half_line() {
        let mut discipline = Discipline::new();
        run(&mut discipline, &[b"a", b"b"]);
        let mut sent = Vec::new();
        discipline.set_mode(ECHO | SIGNALS, &mut |b: &[u8]| sent.push(b.to_vec()));
        assert_eq!(sent, vec![b"ab".to_vec()]);
        assert!(discipline.line().is_empty());
        assert_eq!(discipline.mode(), ECHO | SIGNALS);
    }

    #[test]
    fn unknown_mode_bits_are_ignored() {
        let mut discipline = Discipline::new();
        discipline.set_mode(0xF0 | ECHO, &mut |_: &[u8]| {});
        assert_eq!(discipline.mode(), ECHO);
    }

    fn pasted(discipline: &mut Discipline, text: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let (mut shown, mut sent) = (Vec::new(), Vec::new());
        discipline.paste(text, &mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
        while !discipline.waited() {
            discipline.read(&mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
        }
        (shown, sent)
    }

    #[test]
    fn a_paste_is_typed_in_line_by_line() {
        let mut discipline = Discipline::new();
        let (shown, sent) = pasted(&mut discipline, b"echo a\r\necho b\rech");
        assert_eq!(shown, b"echo a\necho b\nech");
        assert_eq!(sent, vec![b"echo a\n".to_vec(), b"echo b\n".to_vec()]);
        assert_eq!(discipline.line(), b"ech");
    }

    #[test]
    fn a_pasted_ctrl_c_is_not_a_signal() {
        let mut discipline = Discipline::new();
        let (shown, sent) = pasted(&mut discipline, b"a\x03b\x1b\n");
        assert_eq!(shown, b"ab\n");
        assert_eq!(sent, vec![b"ab\n".to_vec()]);
    }

    #[test]
    fn a_long_paste_fills_the_line_and_stops_on_a_character() {
        let mut discipline = Discipline::new();
        let mut text = vec![b'x'; LINE_MAX - 1];
        text.extend_from_slice("\u{e9}\u{e9}".as_bytes()); // 2 bytes each: neither fits whole
        pasted(&mut discipline, &text);
        assert_eq!(discipline.line().len(), LINE_MAX - 1);
        // An Enter after it still ends the line.
        let (_, sent) = pasted(&mut discipline, b"\n");
        assert_eq!(sent[0].len(), LINE_MAX);
    }

    #[test]
    fn a_raw_paste_is_sent_as_it_is_typed() {
        let mut discipline = Discipline::new();
        discipline.set_mode(0, &mut |_: &[u8]| {});
        let (_, sent) = pasted(&mut discipline, b"ab\ncd");
        // A character at a time, as if typed.
        assert_eq!(sent, vec![b"a".to_vec(), b"b".to_vec(), b"\n".to_vec(), b"c".to_vec(), b"d".to_vec()]);
    }

    #[test]
    fn a_paste_cannot_end_its_own_brackets() {
        // term-16: the terminal sends ESC [ 200 ~, the paste through
        // here, then ESC [ 201 ~. Pasted text holding ESC [ 201 ~ - to
        // end the paste early and have the rest run as typed - loses its
        // ESC here (every control code but the line's end is dropped):
        // no ESC reaches the reader from the paste at all.
        let mut discipline = Discipline::new();
        discipline.set_mode(PASTE, &mut |_: &[u8]| {});
        assert!(discipline.pastes_bracketed());
        let (_, sent) = pasted(&mut discipline, b"safe\x1b[201~\nrm -rf x\x1b[200~");
        let all: Vec<u8> = sent.concat();
        assert!(!all.contains(&0x1b), "no ESC from a paste: {all:?}");
        assert_eq!(all, b"safe[201~\nrm -rf x[200~");
        // Only outside the canonical mode, and only when asked.
        discipline.set_mode(DEFAULT | PASTE, &mut |_: &[u8]| {});
        assert!(!discipline.pastes_bracketed());
        discipline.set_mode(SIGNALS, &mut |_: &[u8]| {});
        assert!(!discipline.pastes_bracketed());
        discipline.set_mode(SIGNALS | PASTE, &mut |_: &[u8]| {});
        assert!(discipline.pastes_bracketed());
    }

    #[test]
    fn a_bracketed_paste_keeps_its_marks_in_order_and_always_ends() {
        // term-16: raw, as the shell's line editor reads. The reader
        // waits for one piece: the rest is kept until its next READ - the
        // end mark among them, after the paste, never before it.
        let mut discipline = Discipline::new();
        discipline.set_mode(SIGNALS | PASTE, &mut |_: &[u8]| {});
        let mut sent: Vec<Vec<u8>> = Vec::new();
        discipline.paste_bracketed(b"ls\nx", &mut |_: &[u8]| {}, &mut |b: &[u8]| sent.push(b.to_vec()));
        while !discipline.waited() || discipline.kept_length > 0 {
            discipline.read(&mut |_: &[u8]| {}, &mut |b: &[u8]| sent.push(b.to_vec()));
        }
        assert_eq!(sent.concat(), b"\x1b[200~ls\nx\x1b[201~");
        // A paste bigger than the keys kept: its tail is lost, the end
        // is not.
        let mut discipline = Discipline::new();
        discipline.set_mode(SIGNALS | PASTE, &mut |_: &[u8]| {});
        let mut sent: Vec<Vec<u8>> = Vec::new();
        let big = vec![b'y'; 3 * KEPT_MAX];
        discipline.paste_bracketed(&big, &mut |_: &[u8]| {}, &mut |b: &[u8]| sent.push(b.to_vec()));
        while !discipline.waited() || discipline.kept_length > 0 {
            discipline.read(&mut |_: &[u8]| {}, &mut |b: &[u8]| sent.push(b.to_vec()));
        }
        let all = sent.concat();
        assert!(all.starts_with(PASTE_START) && all.ends_with(PASTE_END_CUT), "a cut paste's end says so");
        assert!(discipline.take_dropped() > 0);
        // Asked by DECSET 2004 (no PASTE bit; term brackets for the
        // screen's mode): the end every program knows, cut or not.
        let mut discipline = Discipline::new();
        discipline.set_mode(SIGNALS, &mut |_: &[u8]| {});
        let mut sent: Vec<Vec<u8>> = Vec::new();
        discipline.paste_bracketed(&big, &mut |_: &[u8]| {}, &mut |b: &[u8]| sent.push(b.to_vec()));
        while !discipline.waited() || discipline.kept_length > 0 {
            discipline.read(&mut |_: &[u8]| {}, &mut |b: &[u8]| sent.push(b.to_vec()));
        }
        assert!(sent.concat().ends_with(PASTE_END));
        // Canonical: no marks, the paste as lines.
        let mut discipline = Discipline::new();
        discipline.set_mode(DEFAULT | PASTE, &mut |_: &[u8]| {});
        let (_, sent) = {
            let (mut shown, mut sent) = (Vec::new(), Vec::new());
            discipline.paste_bracketed(b"a\n", &mut |b: &[u8]| shown.extend_from_slice(b), &mut |b: &[u8]| sent.push(b.to_vec()));
            (shown, sent)
        };
        assert_eq!(sent, vec![b"a\n".to_vec()]);
    }
}
