//! A terminal whose far end is a byte stream from another machine: the
//! SSH session's pty (K185, pty-1; docs/design/k185-terminal-and-login.md
//! sections 3.2-3.4). The pure part - no system calls, no channels.
//!
//! An interactive shell gets its terminal as two channels (the extra
//! shell's standard input and output): its **keys** come in on one, as
//! pieces (a line, or a key in a raw mode), and its **screen** goes out
//! on the other, as `abi::display` messages - TEXT, MODE, READ, SIZE.
//! `term` speaks that protocol to a window, `serial` to a serial line.
//! An SSH client in raw mode is a third such far end: what the person
//! types arrives as the bytes their terminal sends, and what is to be
//! shown must leave as the bytes a terminal takes. So this is what
//! `serial` does (user/src/bin/serial.rs), with its pieces shared rather
//! than copied:
//!
//!   - **The client's bytes to keys** (`input`): each byte through
//!     `serial::Decoder` - Enter arrives as CR, Backspace as DEL, an
//!     escape sequence is held whole, a lone ESC given up by `flush` -
//!     and then through the line discipline (`discipline::Discipline`):
//!     the echo goes back to the client, the pieces to the shell. F11
//!     and F12, the serial driver's own crash tests, are only keys here:
//!     passed on as the bytes they came as (`serial::function_key`).
//!     Ctrl+C, Ctrl+\ and Ctrl+Z, under MODE_SIGNALS, are sent alone
//!     ("\x03", "\x1c", "\x1a"), as `term` and `serial` send them: the
//!     shell turns them into SIGINT, SIGQUIT and SIGTSTP for the
//!     foreground job - or whichever keys a C program's tcsetattr made
//!     them (k45-tty-1: the MODE message's long form).
//!   - **The screen's messages to bytes for the client** (`screen`):
//!       - TEXT: its bytes, each "\n" written as "\r\n" - termios's
//!         ONLCR, Linux's default, which a client in raw mode expects
//!         (its terminal's line feed only moves down) - and a form feed
//!         (the shell's `clear`) as the clear `serial` writes.
//!       - MODE: the discipline's mode. Whether pastes are to be
//!         bracketed (`Discipline::pastes_bracketed`: MODE_PASTE in a
//!         raw mode, the shell's line editor) is told to the client as
//!         DECSET/DECRST 2004, so that its terminal brackets them.
//!       - READ: the reader waits; the keys kept meanwhile are taken.
//!       - SIZE: answered at once with the size the client said
//!         (pty-req's, then each window-change's); 80x24 for a 0.
//!       - anything else (PANE, DIRECTORY, READER, STALL, the display's
//!         own commands): dropped. A remote terminal has no panes, and
//!         the PC's display is not its to stall. The caller closes the
//!         handles that came with every message, SIZE's after answering.
//!   - The echo goes through ONLCR too: the discipline shows Enter as
//!     "\n", and a raw client needs "\r\n".
//!
//! **Pastes.** A client told 2004 sends a paste between ESC [ 200 ~ and
//! ESC [ 201 ~. What is between is typed in as `term` types its
//! clipboard (`Discipline::paste`): control codes dropped - a pasted
//! Ctrl+C is not a signal, a pasted escape moves nothing - and "\r\n"
//! one Enter. The marks are passed on as keys, through the discipline
//! so they keep their place among kept keys, to a reader in a raw mode;
//! in the canonical mode they are dropped (a line edited here has no use
//! for them). `term` also passes them round the discipline to a reader
//! in the canonical mode that asked by DECSET 2004 itself; that needs the
//! screen's text parsed, and no canonical reader here asks (step 1b, if
//! one ever does).
//!
//! **Bounds - nothing grows without limit.**
//!   - Keys: `input` takes the client's bytes only while there is room
//!     (`input_room`): the discipline can keep a key, fewer than
//!     `PIECES_MAX` pieces wait for the shell, and the output has
//!     `HEADROOM`. It says how many it took; the rest are the caller's
//!     to hold - sshd then takes no more from the client, whose SSH
//!     window closes, and nothing typed is lost (as `serial` leaves bytes
//!     in the port). One exception: Ctrl+C and Ctrl+Z under signals,
//!     which drop every key typed before them anyway
//!     (`Discipline::key`), are looked for in what could not be taken,
//!     and taken at once - so a person can stop a program that has
//!     stopped reading even after typing more than the discipline keeps.
//!   - Output: at most `OUTPUT_MAX` bytes wait for the client. The
//!     caller reads the screen only while `screen_room` (the output has
//!     `HEADROOM` for the worst a message can make). Past that it stops
//!     reading the screen, so a program that writes more waits for room
//!     in its screen channel and, after `write_to_display`'s second
//!     (user/src/lib.rs), drops its text - as on a console that stalls.
//!     This is where an SSH terminal is worse than a Unix pty, which
//!     makes the writer wait (the note's question T5). A caller that
//!     reads anyway past the room is not trusted with more: a piece that
//!     does not fit is dropped whole (never half an escape sequence) and
//!     counted (`take_output_dropped`).
//!
//! **The ends.**
//!   - The client's EOF (SSH's CHANNEL_EOF): not this code's. In a pty
//!     session it is ignored, as OpenSSH's sshd does - the person's
//!     Ctrl+D is a byte the discipline reads.
//!   - The client gone (CHANNEL_CLOSE, the connection lost): `hang_up`.
//!     The caller closes the shell's keys channel, which the shell takes
//!     as the hang-up (SIGHUP to its jobs, then it ends: shell.rs's
//!     "the terminal is gone"). From then on the client's bytes and the
//!     screen's text are thrown away - the screen still read, so that
//!     the programs ending do not each wait a second to write - and
//!     SIZE still answered.
//!   - The screen closed by every writer (the shell and its programs
//!     gone): `screen_closed`. The client's bracketed pastes are turned
//!     off again if they were on, and once the rest of the output is
//!     taken (`finished`) the session's output is over: sshd sends the
//!     status after it (sshd-2's order).

use crate::discipline::{Discipline, CANONICAL, PASTE_END, PASTE_START, SIGNALS};
use crate::serial::{self, Decoder, Input, COLUMNS_UNKNOWN, KEY_MAX, ROWS_UNKNOWN};
use abi::{display, stream};
use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// The most bytes kept for the client (the note's 1 MiB, question T5
/// open): a client whose window is shut, or a slow link, holds up the
/// screen past this - the caller stops reading it.
pub const OUTPUT_MAX: usize = 1 << 20;

/// The room the output must have to read one more screen message or
/// client byte: the most one can add. A TEXT message is at most
/// MESSAGE_MAX bytes, and its worst byte - a form feed - becomes the
/// seven of `serial::CLEAR`; a key's echo, or a READ's, is far less
/// (a line, the keys kept). 8 x MESSAGE_MAX covers both.
pub const HEADROOM: usize = 8 * abi::MESSAGE_MAX as usize;

/// The most pieces waiting for the shell before the client's bytes are
/// left untaken (the serial driver's `Held<4, ...>`): the shell's queue
/// is full, and it will read them in time.
pub const PIECES_MAX: usize = 4;

/// What tells the client's terminal to bracket pastes, and to stop.
pub const PASTES_ON: &[u8] = b"\x1b[?2004h";
pub const PASTES_OFF: &[u8] = b"\x1b[?2004l";

/// The longest terminal name (pty-req's TERM) `term_name` takes:
/// terminfo's names are far shorter ("xterm-256color" is 14).
pub const TERM_MAX: usize = 64;

/// The terminal's name as the client sent it in pty-req (SSH's string:
/// any bytes), if it is one to put in a program's environment as TERM:
/// 1 to `TERM_MAX` bytes of letters, digits and `-` `.` `+` `_`, as
/// terminfo names are. Anything else - empty, a space, a control code,
/// a `=` - is no name: the shell's own TERM then stands (pty-2;
/// winch-1 passes it on).
pub fn term_name(term: &[u8]) -> Option<&str> {
    let fits = (1..=TERM_MAX).contains(&term.len());
    let named = term.iter().all(|&byte| byte.is_ascii_alphanumeric() || b"-.+_".contains(&byte));
    (fits && named).then(|| core::str::from_utf8(term).ok()).flatten()
}

/// TheTaaJ's own terminal's terminfo name (term-taaj-1): `term`'s, the
/// entry at /system/share/terminfo/t/taaj (terminfo/taaj.ti in the tree).
/// What the shell says TERM is when nothing gave it one, and what an SSH
/// session's shell is given when the client named no terminal.
pub const OWN_TERM: &str = "taaj";

/// The TERM an SSH session's shell is given (term-taaj-1): the client's
/// own terminal's name if pty-req gave one `term_name` takes - it is the
/// client's terminal that reads what is sent, so its name is kept -
/// else `OWN_TERM`.
pub fn session_term(term: &[u8]) -> &str {
    term_name(term).unwrap_or(OWN_TERM)
}

const CTRL_C: u8 = 0x03;
const CTRL_Z: u8 = 0x1A;

/// What waits for the client: bytes, at most `OUTPUT_MAX`.
struct Output {
    bytes: VecDeque<u8>,
    /// Bytes not kept: there was no room (`take_output_dropped`).
    dropped: u64,
}

impl Output {
    /// `piece` as it is (an escape sequence of this code's own), or
    /// nothing of it if it does not fit.
    fn raw(&mut self, piece: &[u8]) {
        if self.bytes.len() + piece.len() > OUTPUT_MAX {
            self.dropped += piece.len() as u64;
            return;
        }
        self.bytes.extend(piece);
    }

    /// Text for the terminal: each "\n" as "\r\n" (ONLCR). Line by line,
    /// so that what is dropped for want of room is whole lines.
    fn text(&mut self, text: &[u8]) {
        for line in text.split_inclusive(|&byte| byte == b'\n') {
            match line.split_last() {
                Some((b'\n', before)) => {
                    let room = OUTPUT_MAX - self.bytes.len();
                    if before.len() + 2 > room {
                        self.dropped += line.len() as u64;
                        continue;
                    }
                    self.bytes.extend(before);
                    self.bytes.extend(b"\r\n");
                }
                _ => self.raw(line),
            }
        }
    }
}

/// One SSH session's terminal: its keys' line discipline, the size the
/// client said, and what waits for the client and for the shell.
pub struct Pty {
    discipline: Discipline,
    decoder: Decoder,
    columns: u16,
    rows: u16,
    output: Output,
    /// Pieces for the shell's keys channel, oldest first.
    pieces: VecDeque<Vec<u8>>,
    /// Inside a bracketed paste from the client: whether its start mark
    /// was passed on (so its end is too, whatever the mode is by then).
    pasting: Option<bool>,
    /// The last byte of the client's, inside a paste, was CR: an LF
    /// right after it is the same line end.
    after_cr: bool,
    /// What the client was last told about bracketing pastes.
    client_pastes: bool,
    /// Client bytes thrown away unread to reach a Ctrl+C or Ctrl+Z
    /// (`signal_ahead`), since the last `take_dropped`.
    skipped: u64,
    hung_up: bool,
    screen_ended: bool,
}

/// One dimension as the client said it (SSH's uint32): 0 is "unknown",
/// and a terminal's size is 16 bits here (abi::display::size_answer,
/// as Linux's winsize).
fn dimension(given: u32, unknown: u16) -> u16 {
    match given {
        0 => unknown,
        n => n.min(u16::MAX as u32) as u16,
    }
}

impl Pty {
    /// A terminal of the size pty-req gave (in characters; 0 if the
    /// client did not say). Its reader is new and has not asked for keys
    /// yet (`Discipline::not_asked`): keys typed before the shell's first
    /// READ are shown after its greeting and prompt, not before.
    pub fn new(columns: u32, rows: u32) -> Pty {
        Pty {
            discipline: Discipline::not_asked(),
            decoder: Decoder::new(),
            columns: dimension(columns, COLUMNS_UNKNOWN),
            rows: dimension(rows, ROWS_UNKNOWN),
            output: Output { bytes: VecDeque::new(), dropped: 0 },
            pieces: VecDeque::new(),
            pasting: None,
            after_cr: false,
            client_pastes: false,
            skipped: 0,
            hung_up: false,
            screen_ended: false,
        }
    }

    /// The size SIZE is answered with: columns, rows.
    pub fn size(&self) -> (u16, u16) {
        (self.columns, self.rows)
    }

    /// The client's window changed (window-change). True if the size is
    /// another now: then the shell is told, by a `stream::RESIZED` piece
    /// (winch-1), and sends SIGWINCH to what runs - as `term` tells it
    /// when its window is resized. SIZE is answered with the new size
    /// from now on, so a program woken by the signal finds it.
    ///
    /// One RESIZED waits at most: a client dragging its window corner
    /// sends a window-change for each step, and a shell that is slow to
    /// read needs only the last size - the one waiting is made that
    /// size, in its place. Not held back by PIECES_MAX (it is not typing,
    /// and must not wait behind it): it adds one piece at most to what
    /// waits. Nothing after `hang_up`: the keys are closed.
    pub fn resize(&mut self, columns: u32, rows: u32) -> bool {
        let size = (dimension(columns, COLUMNS_UNKNOWN), dimension(rows, ROWS_UNKNOWN));
        let changed = size != (self.columns, self.rows);
        (self.columns, self.rows) = size;
        if changed && !self.hung_up {
            let told = stream::resized_message(size.0, size.1);
            match self.pieces.iter_mut().find(|piece| stream::resized(piece).is_some()) {
                Some(waiting) => *waiting = told.to_vec(),
                None => self.pieces.push_back(told.to_vec()),
            }
        }
        changed
    }

    /// The mode the reader asked for (abi::display::MODE's bits).
    pub fn mode(&self) -> u8 {
        self.discipline.mode()
    }

    /// Whether `input` would take a byte now.
    pub fn input_room(&self) -> bool {
        !self.hung_up && self.pieces.len() < PIECES_MAX && self.discipline.has_room(KEY_MAX) && self.output_room()
    }

    fn output_room(&self) -> bool {
        self.output.bytes.len() + HEADROOM <= OUTPUT_MAX
    }

    /// The client's bytes: as many as there is room for, from the first.
    /// How many were taken; the caller keeps the rest for later (and
    /// takes no more from the client meanwhile). After `hang_up`, all
    /// are taken and thrown away.
    pub fn input(&mut self, bytes: &[u8]) -> usize {
        if self.hung_up {
            return bytes.len();
        }
        let mut taken = 0;
        while taken < bytes.len() {
            if !self.input_room() {
                match self.signal_ahead(&bytes[taken..]) {
                    Some(at) => taken += at,
                    None => break,
                }
            }
            let byte = bytes[taken];
            taken += 1;
            // Inside a paste "\r\n" is one line end, as in `term`'s
            // (Discipline::paste); the decoder has made the CR a "\n".
            let after_cr = core::mem::replace(&mut self.after_cr, self.pasting.is_some() && byte == b'\r');
            if after_cr && byte == b'\n' && !self.decoder.holding() {
                continue;
            }
            match self.decoder.feed(byte) {
                Input::Nothing => {}
                Input::Bytes(key) => self.key(key.as_bytes()),
                // The serial driver's crash tests (serial.rs): only keys
                // at a terminal a person reached over the network.
                Input::Function(number) => {
                    if let Some(key) = serial::function_key(number) {
                        self.key(key);
                    }
                }
            }
        }
        taken
    }

    /// With no room for keys only because the discipline keeps all it
    /// can (the reader has not read for a while): where in `rest` a
    /// Ctrl+C or Ctrl+Z under signals is, outside a paste. What comes
    /// before it would only be kept and then dropped by it
    /// (`Discipline::key` drops the kept keys and the line): it is
    /// dropped now, and counted, so that the signal is not stuck behind
    /// it. None if there is no such key, or the room is short for
    /// another reason (the shell's queue, the output) - those clear by
    /// themselves.
    fn signal_ahead(&mut self, rest: &[u8]) -> Option<usize> {
        if self.pieces.len() >= PIECES_MAX || !self.output_room() || self.pasting.is_some() || self.discipline.mode() & SIGNALS == 0 {
            return None;
        }
        let at = rest.iter().position(|&byte| byte == CTRL_C || byte == CTRL_Z)?;
        // A sequence half held: given up with the rest. ESC then Ctrl+C
        // is two keys, so the Ctrl+C is still a key of its own.
        self.decoder.flush();
        self.skipped += at as u64;
        Some(at)
    }

    /// One key's bytes, whole, from the decoder.
    fn key(&mut self, key: &[u8]) {
        let raw = self.discipline.mode() & CANONICAL == 0;
        let Pty { discipline, output, pieces, pasting, .. } = self;
        let echo = &mut |shown: &[u8]| output.text(shown);
        let send = &mut |piece: &[u8]| pieces.push_back(piece.to_vec());
        match *pasting {
            None if key == PASTE_START => {
                *pasting = Some(raw);
                if raw {
                    discipline.key(PASTE_START, echo, send);
                }
            }
            Some(passed) if key == PASTE_END => {
                *pasting = None;
                // A reader that had the start has the end - else it takes
                // every later Enter as pasted. If it went canonical in
                // the middle (no reader here does), the discipline would
                // drop the mark: it goes round it, as `term` sends the
                // marks to a canonical reader.
                match (passed, raw) {
                    (false, _) => {}
                    (true, true) => discipline.key(PASTE_END, echo, send),
                    (true, false) => send(PASTE_END),
                }
            }
            // A second start inside a paste: a paste cannot hold its own
            // marks (the client's terminal drops them); nothing.
            Some(_) if key == PASTE_START => {}
            Some(_) => discipline.paste(key, echo, send),
            None => discipline.key(key, echo, send),
        }
    }

    /// Nothing more came for a moment (the caller's timer, as serial's
    /// SEQUENCE_WAIT, while `holding`): an ESC alone was the Escape key,
    /// half a sequence the bytes it was. Left for later if there is no
    /// room for a key now.
    pub fn flush(&mut self) {
        if self.input_room() {
            if let Some(key) = self.decoder.flush() {
                self.key(key.as_bytes());
            }
        }
    }

    /// Whether part of an escape sequence is held: `flush` is to be
    /// called if nothing more comes soon.
    pub fn holding(&self) -> bool {
        self.decoder.holding()
    }

    /// Whether `screen` should be given another message: the output has
    /// room for the most it can make. Always after `hang_up` (the text
    /// is thrown away, and the programs must not wait).
    pub fn screen_room(&self) -> bool {
        self.hung_up || self.output_room()
    }

    /// One message from the shell's screen (abi::display), which came
    /// with `handles` handles. The caller closes every handle that came;
    /// if this gives an answer, it is sent on the first one before that
    /// (SIZE's question, K44).
    pub fn screen(&mut self, message: &[u8], handles: usize) -> Option<[u8; display::SIZE_ANSWER]> {
        match message {
            // Which messages, and how many handles, as serial.rs takes
            // them (`receive`).
            [display::SIZE] if handles == 1 => return Some(display::size_answer(self.columns, self.rows)),
            _ if self.hung_up => {}
            [display::TEXT, text @ ..] => {
                let output = &mut self.output;
                serial::form_feeds_cleared(text, &mut |piece: &[u8]| output.text(piece));
            }
            // Either form (k45-tty-1: the long one carries the special
            // characters).
            [display::MODE, ..] if display::mode_of_message(message).is_some() => {
                let Pty { discipline, pieces, .. } = self;
                discipline.mode_message(message, &mut |piece: &[u8]| pieces.push_back(piece.to_vec()));
                self.tell_pastes();
            }
            [display::READ] => {
                let Pty { discipline, output, pieces, .. } = self;
                discipline.read(&mut |shown: &[u8]| output.text(shown), &mut |piece: &[u8]| pieces.push_back(piece.to_vec()));
            }
            _ => {} // PANE, DIRECTORY, the display's own: not a remote terminal's
        }
        None
    }

    /// The client's terminal told to bracket pastes, or to stop, when
    /// whether the reader wants them changed.
    fn tell_pastes(&mut self) {
        let wanted = self.discipline.pastes_bracketed();
        if wanted != self.client_pastes {
            self.output.raw(if wanted { PASTES_ON } else { PASTES_OFF });
            self.client_pastes = wanted;
        }
    }

    /// The next piece for the shell's keys channel, oldest first. It
    /// stays until `piece_sent` - the caller tries again when the
    /// shell's queue was full.
    pub fn piece(&self) -> Option<&[u8]> {
        self.pieces.front().map(|piece| piece.as_slice())
    }

    /// How many pieces wait for the shell.
    pub fn pieces_waiting(&self) -> usize {
        self.pieces.len()
    }

    /// The piece `piece` gave has gone (or can never go).
    pub fn piece_sent(&mut self) {
        self.pieces.pop_front();
    }

    /// What waits for the client, from the oldest byte: some of it (the
    /// rest after `output_taken`).
    pub fn output(&self) -> &[u8] {
        self.output.bytes.as_slices().0
    }

    /// How many bytes wait for the client in all.
    pub fn output_len(&self) -> usize {
        self.output.bytes.len()
    }

    /// `count` bytes of `output` have gone to the client.
    pub fn output_taken(&mut self, count: usize) {
        let count = count.min(self.output.bytes.len());
        self.output.bytes.drain(..count);
    }

    /// Keys dropped since the last call - the discipline had no room, or
    /// a key took the form of a terminal's mark - and bytes of the
    /// client's thrown away to reach a Ctrl+C or Ctrl+Z; now 0 again.
    pub fn take_dropped(&mut self) -> u64 {
        self.discipline.take_dropped() + core::mem::take(&mut self.skipped)
    }

    /// Output bytes dropped since the last call (the output was full:
    /// the caller read the screen past `screen_room`), now 0 again.
    pub fn take_output_dropped(&mut self) -> u64 {
        core::mem::take(&mut self.output.dropped)
    }

    /// The client is gone. What waits for it and for the shell is thrown
    /// away; the caller closes the shell's keys (the hang-up).
    pub fn hang_up(&mut self) {
        self.hung_up = true;
        self.output.bytes = VecDeque::new();
        self.pieces.clear();
    }

    /// Whether `hang_up` was called.
    pub fn hung_up(&self) -> bool {
        self.hung_up
    }

    /// Every writer of the screen has closed it: no more output will
    /// come. A client told to bracket pastes is told to stop - its
    /// terminal goes back to whatever runs there next.
    pub fn screen_closed(&mut self) {
        self.screen_ended = true;
        if self.client_pastes && !self.hung_up {
            self.output.raw(PASTES_OFF);
            self.client_pastes = false;
        }
    }

    /// The screen is closed and all its output taken: the session's
    /// output is over (then the status, sshd-2's order).
    pub fn finished(&self) -> bool {
        self.screen_ended && self.output.bytes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discipline::{DEFAULT, ECHO, KEPT_MAX, LITERAL, PASTE, PIECE_MAX};

    /// The mode the shell's line editor asks for at its prompt
    /// (shell.rs: MODE_SIGNALS | MODE_PASTE, raw).
    const PROMPT: u8 = SIGNALS | PASTE;

    /// A pty whose shell has asked for keys (its first READ).
    fn asked() -> Pty {
        let mut pty = Pty::new(100, 30);
        assert_eq!(pty.screen(&[display::READ], 0), None);
        pty
    }

    fn mode(pty: &mut Pty, mode: u8) {
        assert_eq!(pty.screen(&[display::MODE, mode], 0), None);
    }

    fn read(pty: &mut Pty) {
        assert_eq!(pty.screen(&[display::READ], 0), None);
    }

    fn text(pty: &mut Pty, text: &[u8]) {
        let mut message = alloc::vec![display::TEXT];
        message.extend_from_slice(text);
        assert_eq!(pty.screen(&message, 0), None);
    }

    /// Everything waiting for the client, taken.
    fn out(pty: &mut Pty) -> Vec<u8> {
        let mut all = Vec::new();
        while pty.output_len() > 0 {
            let some = pty.output().to_vec();
            pty.output_taken(some.len());
            all.extend(some);
        }
        all
    }

    /// Every piece waiting for the shell, taken.
    fn pieces(pty: &mut Pty) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        while let Some(piece) = pty.piece() {
            all.push(piece.to_vec());
            pty.piece_sent();
        }
        all
    }

    /// The client types `bytes` (all of them taken), the shell reading
    /// each piece as it comes and asking again (READ), as it does.
    fn typed(pty: &mut Pty, bytes: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
        let mut sent = Vec::new();
        for &byte in bytes {
            assert_eq!(pty.input(&[byte]), 1);
            let got = pieces(pty);
            if !got.is_empty() {
                read(pty);
            }
            sent.extend(got);
        }
        (out(pty), sent)
    }

    #[test]
    fn a_line_is_typed_with_echo_and_backspace() {
        let mut pty = asked();
        // Backspace comes as DEL from a client; Enter as CR.
        let (shown, sent) = typed(&mut pty, b"lx\x7fs -l\r");
        assert_eq!(shown, b"lx\x08 \x08s -l\r\n");
        assert_eq!(sent, [b"ls -l\n".to_vec()]);
    }

    #[test]
    fn keys_before_the_first_read_show_after_the_greeting() {
        let mut pty = Pty::new(0, 0);
        assert_eq!(pty.input(b"ls\r"), 3);
        assert_eq!(out(&mut pty), b""); // kept, unseen
        text(&mut pty, b"Welcome\n$ ");
        read(&mut pty);
        assert_eq!(out(&mut pty), b"Welcome\r\n$ ls\r\n");
        assert_eq!(pieces(&mut pty), [b"ls\n".to_vec()]);
    }

    #[test]
    fn raw_mode_passes_keys_as_they_come() {
        let mut pty = asked();
        mode(&mut pty, 0);
        let (shown, sent) = typed(&mut pty, b"q\x7f\x04");
        assert_eq!(shown, b""); // no echo asked
        let mut ctrl_d = LITERAL.to_vec();
        ctrl_d.push(0x04);
        assert_eq!(sent, [b"q".to_vec(), b"\x08".to_vec(), ctrl_d]);
        // With echo, what can be seen is shown.
        mode(&mut pty, ECHO);
        let (shown, _) = typed(&mut pty, b"a\x01");
        assert_eq!(shown, b"a");
    }

    #[test]
    fn arrows_come_whole_even_split_across_inputs() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        assert_eq!(pty.input(b"\x1b["), 2);
        assert!(pty.holding());
        assert_eq!(pieces(&mut pty), Vec::<Vec<u8>>::new());
        assert_eq!(pty.input(b"A"), 1);
        assert_eq!(pieces(&mut pty), [b"\x1b[A".to_vec()]);
        read(&mut pty);
        // Delete, a byte at a time.
        for &byte in b"\x1b[3~" {
            assert_eq!(pty.input(&[byte]), 1);
        }
        assert_eq!(pieces(&mut pty), [b"\x1b[3~".to_vec()]);
        read(&mut pty);
        // In the canonical mode an arrow edits nothing and shows nothing.
        mode(&mut pty, DEFAULT);
        out(&mut pty); // the brackets on and off (another test's)
        let (shown, sent) = typed(&mut pty, b"a\x1b[Db\r");
        assert_eq!((shown, sent), (b"ab\r\n".to_vec(), alloc::vec![b"ab\n".to_vec()]));
    }

    #[test]
    fn a_lone_escape_is_given_up_by_flush() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        pty.input(b"\x1b");
        assert!(pty.holding());
        assert!(pieces(&mut pty).is_empty());
        pty.flush();
        assert!(!pty.holding());
        assert_eq!(pieces(&mut pty), [b"\x1b".to_vec()]);
    }

    #[test]
    fn f11_and_f12_are_only_keys_here() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        let (_, sent) = typed(&mut pty, b"\x1b[23~\x1b[24~");
        assert_eq!(sent, [b"\x1b[23~".to_vec(), b"\x1b[24~".to_vec()]);
    }

    #[test]
    fn ctrl_c_and_ctrl_z_go_to_the_shell_alone() {
        let mut pty = asked();
        let (shown, sent) = typed(&mut pty, b"sleep 9\x03");
        assert_eq!(shown, b"sleep 9^C\r\n");
        assert_eq!(sent, [b"\x03".to_vec()]);
        // Not waited for (a program runs and reads nothing): at once,
        // and what was typed meanwhile goes with it, unseen.
        assert_eq!(pty.input(b"ls\r"), 3);
        assert_eq!(pieces(&mut pty), [b"ls\n".to_vec()]);
        assert_eq!(pty.input(b"x\x1a"), 2);
        assert_eq!(pieces(&mut pty), [b"\x1a".to_vec()]);
        assert_eq!(out(&mut pty), b"ls\r\n^Z\r\n");
        // Ctrl+\ is VQUIT since k45-tty-1: sent alone, as the shell's
        // word for SIGQUIT, in either mode with signals; without them a
        // key, marked so that the shell does not take it for the word.
        read(&mut pty);
        let (_, sent) = typed(&mut pty, b"\x1c");
        assert_eq!(sent, [b"\x1c".to_vec()]);
        mode(&mut pty, PROMPT);
        read(&mut pty);
        let (_, sent) = typed(&mut pty, b"\x1c");
        assert_eq!(sent, [b"\x1c".to_vec()]);
        mode(&mut pty, 0);
        read(&mut pty);
        let (_, sent) = typed(&mut pty, b"\x1c");
        assert_eq!(sent, [b"\0key\0\x1c".to_vec()]);
    }

    #[test]
    fn screen_text_is_written_with_crlf_and_clear() {
        let mut pty = asked();
        text(&mut pty, b"one\ntwo\n\nthree");
        assert_eq!(out(&mut pty), b"one\r\ntwo\r\n\r\nthree");
        // The shell's `clear` is a form feed.
        text(&mut pty, b"\x0c$ ");
        assert_eq!(out(&mut pty), b"\x1b[2J\x1b[H$ ");
        // Other bytes and sequences as they are.
        text(&mut pty, "\x1b[1mé\r".as_bytes());
        assert_eq!(out(&mut pty), "\x1b[1mé\r".as_bytes());
    }

    #[test]
    fn size_is_answered_and_changed_by_resize() {
        let mut pty = Pty::new(100, 30);
        assert_eq!(pty.screen(&[display::SIZE], 1), Some(display::size_answer(100, 30)));
        assert!(pty.resize(132, 43));
        assert!(!pty.resize(132, 43));
        assert_eq!(pty.screen(&[display::SIZE], 1), Some(display::size_answer(132, 43)));
        // 0 is "not said": 80 by 24, as the serial line says.
        assert!(pty.resize(0, 0));
        assert_eq!(pty.size(), (80, 24));
        // Past 16 bits: as large as can be said, never wrapped round.
        pty.resize(70_000, 1);
        assert_eq!(pty.size(), (u16::MAX, 1));
        // A SIZE without its one handle is not a question.
        assert_eq!(pty.screen(&[display::SIZE], 0), None);
        assert_eq!(pty.screen(&[display::SIZE], 2), None);
        assert_eq!(pty.screen(&[display::SIZE, 0], 1), None);
        assert!(out(&mut pty).is_empty());
    }

    #[test]
    fn a_resize_tells_the_shell_once_per_change() {
        let mut pty = asked();
        // At the start (pty-req's size): nothing to tell.
        assert!(pieces(&mut pty).is_empty());
        assert!(pty.resize(132, 43));
        assert_eq!(pieces(&mut pty), [stream::resized_message(132, 43).to_vec()]);
        // The same size again: no change, nothing told.
        assert!(!pty.resize(132, 43));
        assert!(pieces(&mut pty).is_empty());
        // 0 is 80 by 24 (`dimension`): a change, told as 80 by 24.
        assert!(pty.resize(0, 0));
        assert_eq!(pieces(&mut pty), [stream::resized_message(80, 24).to_vec()]);
        assert!(out(&mut pty).is_empty(), "nothing for the client");
    }

    #[test]
    fn a_shell_slow_to_read_gets_only_the_last_size_and_keys_never_hold_it_up() {
        let mut pty = asked();
        mode(&mut pty, 0);
        assert_eq!(pty.input(b"a"), 1);
        // A drag: many window-changes before the shell reads.
        for width in 81..=99 {
            assert!(pty.resize(width, 30));
        }
        // The key, then one size: the last.
        assert_eq!(pieces(&mut pty), [b"a".to_vec(), stream::resized_message(99, 30).to_vec()]);
        // No room for keys (the reader has not asked again; the
        // discipline keeps what it can): a size is told all the same.
        let mut typed = 0;
        while pty.input_room() && typed < 10_000 {
            typed += pty.input(b"x");
        }
        assert!(!pty.input_room());
        let waiting = pty.pieces_waiting();
        assert!(pty.resize(120, 40));
        assert_eq!(pty.pieces_waiting(), waiting + 1);
        assert_eq!(pieces(&mut pty).last().map(|piece| stream::resized(piece)), Some(Some((120, 40))));
    }

    #[test]
    fn after_the_hang_up_a_resize_tells_nobody() {
        let mut pty = asked();
        pty.hang_up();
        assert!(pty.resize(132, 43));
        assert!(pieces(&mut pty).is_empty());
        assert_eq!(pty.screen(&[display::SIZE], 1), Some(display::size_answer(132, 43)));
    }

    #[test]
    fn display_only_messages_are_dropped() {
        let mut pty = asked();
        for message in [&[display::PANE, 1][..], &[display::DIRECTORY, b'/'], &[display::STALL, 1, 0, 0, 0, 0, 0, 0, 0], &[display::READER], &[]] {
            assert_eq!(pty.screen(message, 1), None);
        }
        assert!(out(&mut pty).is_empty());
        assert!(pieces(&mut pty).is_empty());
        assert_eq!(pty.mode(), DEFAULT);
    }

    #[test]
    fn mode_and_read_work_as_in_serial() {
        let mut pty = asked();
        // Half a line, then the reader goes raw: the half is sent.
        let (_, sent) = typed(&mut pty, b"ab");
        assert!(sent.is_empty());
        mode(&mut pty, PROMPT);
        assert_eq!(pieces(&mut pty), [b"ab".to_vec()]);
        assert_eq!(pty.mode(), PROMPT);
        // Keys while nobody waits are kept until READ.
        pty.input(b"x");
        pty.input(b"y");
        assert_eq!(pieces(&mut pty), [b"x".to_vec()]);
        read(&mut pty);
        assert_eq!(pieces(&mut pty), [b"y".to_vec()]);
    }

    #[test]
    fn pastes_are_bracketed_when_the_reader_asks() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        assert_eq!(out(&mut pty), PASTES_ON);
        mode(&mut pty, PROMPT); // told once
        assert!(out(&mut pty).is_empty());
        // A paste: its marks are keys, its text typed in with a pasted
        // Ctrl+C dropped (not a signal) and "\r\n" one line end.
        assert_eq!(pty.input(b"\x1b[200~ls\x03\r\ncd\r\x1b[201~"), 20);
        let sent = drained(&mut pty);
        let flat: Vec<u8> = sent.concat();
        assert_eq!(flat, b"\x1b[200~ls\ncd\n\x1b[201~");
        assert!(!sent.contains(&b"\x03".to_vec()));
        // A job runs: the canonical mode, brackets off.
        mode(&mut pty, DEFAULT);
        assert_eq!(out(&mut pty), PASTES_OFF);
        // A paste that was on its way: no marks in the canonical mode,
        // its lines typed in.
        let (shown, sent) = typed(&mut pty, b"\x1b[200~echo hi\r\x1b[201~");
        assert_eq!(sent, [b"echo hi\n".to_vec()]);
        assert_eq!(shown, b"echo hi\r\n");
        // After the paste, Ctrl+C is a signal again.
        let (_, sent) = typed(&mut pty, b"\x03");
        assert_eq!(sent, [b"\x03".to_vec()]);
    }

    #[test]
    fn a_paste_ends_marked_however_the_mode_changed() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        out(&mut pty);
        pty.input(b"\x1b[200~a");
        mode(&mut pty, DEFAULT); // in the middle of it
        pty.input(b"\x1b[201~");
        let sent = drained(&mut pty).concat();
        assert!(sent.starts_with(PASTE_START) && sent.ends_with(PASTE_END), "{sent:?}");
    }

    #[test]
    fn the_output_is_held_then_the_screen_is_no_longer_read() {
        let mut pty = asked();
        let chunk = [b'x'; 16_000];
        let mut messages = 0;
        while pty.screen_room() {
            text(&mut pty, &chunk);
            messages += 1;
        }
        // Up to the bound, less the room for one more message's worst.
        assert!(pty.output_len() <= OUTPUT_MAX && pty.output_len() + HEADROOM > OUTPUT_MAX);
        assert_eq!(messages * chunk.len(), pty.output_len());
        assert_eq!(pty.take_output_dropped(), 0);
        // No more keys either: their echo has nowhere to go. They wait
        // with the caller (the client's window), not lost.
        assert!(!pty.input_room());
        assert_eq!(pty.input(b"ls\r"), 0);
        // A caller that reads the screen anyway: the bound holds, and
        // what did not fit is counted, whole messages' lines at a time.
        let before = pty.output_len();
        for _ in 0..20 {
            text(&mut pty, &chunk);
        }
        assert!(pty.output_len() <= OUTPUT_MAX);
        assert_eq!(pty.output_len() - before + pty.take_output_dropped() as usize, 20 * chunk.len());
        // The client reads: room again, and the keys go in.
        let taken = pty.output_len() - 1000;
        pty.output_taken(taken);
        assert!(pty.screen_room() && pty.input_room());
        assert_eq!(pty.input(b"ls\r"), 3);
    }

    #[test]
    fn keys_past_what_is_kept_wait_with_the_caller_but_not_ctrl_c() {
        let mut pty = asked();
        // The reader is busy (it asked no more after one line): keys are
        // kept until the discipline can keep no more, then left.
        assert_eq!(pty.input(b"x\r"), 2);
        let many = [b'a'; 10_000];
        let taken = pty.input(&many);
        assert!(taken > 1000 && taken < many.len(), "{taken}");
        assert_eq!(pty.take_dropped(), 0);
        // But a Ctrl+C after them is not stuck behind them: it would
        // drop them anyway.
        let mut rest = many[taken..].to_vec();
        rest.extend_from_slice(b"\x03zz");
        // All of it taken: what is before the Ctrl+C thrown away, and
        // "zz" kept for the next READ.
        assert_eq!(pty.input(&rest), rest.len());
        assert_eq!(pieces(&mut pty), [b"x\n".to_vec(), b"\x03".to_vec()]);
        assert_eq!(pty.take_dropped(), (many.len() - taken) as u64);
        // Not in a raw mode without signals: there it is a key, and
        // waits its turn like the others.
        let mut pty = asked();
        mode(&mut pty, 0);
        pty.input(b"x");
        let taken = pty.input(&many);
        assert!(taken < many.len());
        assert_eq!(pty.input(b"\x03"), 0);
    }

    /// The pieces, the shell reading each and asking again, until no
    /// more come.
    fn drained(pty: &mut Pty) -> Vec<Vec<u8>> {
        let mut all = Vec::new();
        loop {
            let got = pieces(pty);
            if got.is_empty() {
                return all;
            }
            all.extend(got);
            read(pty);
        }
    }

    #[test]
    fn the_shell_not_reading_holds_the_client_back() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        // Pieces nobody takes (the shell's queue is full): after
        // PIECES_MAX, no more bytes are taken.
        let mut n = 0;
        for _ in 0..PIECES_MAX {
            n += pty.input(b"k");
            read(&mut pty);
        }
        assert_eq!(n, PIECES_MAX);
        assert_eq!(pty.input(b"k"), 0);
        pty.piece_sent();
        assert_eq!(pty.input(b"k"), 1);
    }

    #[test]
    fn hang_up_throws_everything_away_but_answers_size() {
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        pty.input(b"abc");
        pty.hang_up();
        assert!(pty.hung_up());
        assert_eq!((pty.output_len(), pty.piece()), (0, None));
        assert_eq!(pty.input(b"more"), 4);
        text(&mut pty, b"bye\n");
        read(&mut pty);
        assert_eq!((pty.output_len(), pty.piece()), (0, None));
        assert!(pty.screen_room());
        assert_eq!(pty.screen(&[display::SIZE], 1), Some(display::size_answer(100, 30)));
        pty.screen_closed();
        assert!(pty.finished());
    }

    #[test]
    fn the_end_comes_after_the_last_output() {
        let mut pty = asked();
        mode(&mut pty, PROMPT); // the client brackets pastes now
        text(&mut pty, b"logout\n");
        pty.screen_closed();
        assert!(!pty.finished());
        // The output, then the brackets off.
        let mut want = PASTES_ON.to_vec();
        want.extend_from_slice(b"logout\r\n");
        want.extend_from_slice(PASTES_OFF);
        assert_eq!(out(&mut pty), want);
        assert!(pty.finished());
    }

    #[test]
    fn no_typing_makes_a_terminals_mark() {
        // A zero byte then more is the form of stream::LAUNCH and the
        // like: a client cannot type one (the discipline drops it), and
        // pieces are never longer than a line.
        let mut pty = asked();
        mode(&mut pty, PROMPT);
        let (_, mut sent) = typed(&mut pty, b"\0launch\0");
        // Nor a size (winch-1): only `resize` tells the shell one.
        sent.extend(typed(&mut pty, b"\0resized\0\x50\0\x18\0").1);
        for piece in &sent {
            assert!(stream::resized(piece).is_none(), "{piece:?}");
            assert!(piece.len() <= PIECE_MAX);
            assert!(!(piece.len() > 1 && piece[0] == 0 && !piece.starts_with(LITERAL)), "{piece:?}");
        }
    }

    /// The same numbers each run (xorshift, as console's tests).
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// Whatever the client sends and the screen says, in any order: no
    /// panic, the output never past its bound, no piece longer than a
    /// line, and the pieces waiting stay few. (The fuzz target `pty`,
    /// fuzz/src/bin/pty.rs, does the same with libFuzzer's inputs.)
    #[test]
    fn any_bytes_both_ways_stay_in_bounds() {
        let interesting: &[&[u8]] = &[b"\x1b", b"[", b"200~", b"201~", b"\x03", b"\x1a", b"\r", b"\n", b"\x7f", b"\x04", b"\0", b"\x0c", "é".as_bytes(), b"23~", b"O"];
        for seed in 1..200u64 {
            let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut pty = Pty::new(random.next() as u32, random.next() as u32);
            for _ in 0..400 {
                let mut bytes = Vec::new();
                for _ in 0..random.next() % 40 {
                    match random.next() % 3 {
                        0 => bytes.extend_from_slice(interesting[random.next() as usize % interesting.len()]),
                        _ => bytes.push(random.next() as u8),
                    }
                }
                match random.next() % 9 {
                    0 | 1 => {
                        let taken = pty.input(&bytes);
                        assert!(taken <= bytes.len());
                    }
                    2 => {
                        let mut message = alloc::vec![[display::TEXT, display::MODE, display::READ, display::SIZE][random.next() as usize % 4]];
                        message.extend_from_slice(&bytes[..bytes.len().min(random.next() as usize % 3)]);
                        let _ = pty.screen(&message, random.next() as usize % 3);
                    }
                    3 => {
                        let _ = pty.screen(&[display::TEXT].iter().chain(bytes.iter()).copied().collect::<Vec<u8>>(), 0);
                    }
                    4 => pty.flush(),
                    5 => {
                        let n = random.next() as usize % (pty.output_len() + 1);
                        pty.output_taken(n);
                    }
                    6 => {
                        if random.next().is_multiple_of(2) {
                            pty.piece_sent();
                        }
                    }
                    7 => {
                        pty.resize(random.next() as u32, random.next() as u32);
                    }
                    _ => {
                        if random.next().is_multiple_of(50) {
                            pty.hang_up();
                        }
                    }
                }
                assert!(pty.output_len() <= OUTPUT_MAX);
                // PIECES_MAX from the keys; past that only what a READ
                // or a MODE makes of keys already kept - one-byte keys
                // and their lengths, at most KEPT_MAX / 2.
                // And one RESIZED (winch-1), the last size.
                assert!(pty.pieces_waiting() <= PIECES_MAX + KEPT_MAX / 2 + 1, "{}", pty.pieces_waiting());
                for piece in &pty.pieces {
                    assert!(!piece.is_empty() && piece.len() <= PIECE_MAX);
                }
                let resized: Vec<(u16, u16)> = pty.pieces.iter().filter_map(|piece| stream::resized(piece)).collect();
                assert!(resized.len() <= 1 && resized.iter().all(|&size| size == pty.size()), "{resized:?}");
                let (columns, rows) = pty.size();
                assert!(columns > 0 && rows > 0);
            }
        }
    }

    #[test]
    fn a_terminal_name_is_letters_digits_and_four_marks() {
        for good in ["xterm-256color", "vt100", "screen.xterm-256color", "rxvt-unicode+x", "a_b"] {
            assert_eq!(term_name(good.as_bytes()), Some(good));
        }
        let long = [b'x'; TERM_MAX + 1];
        assert_eq!(term_name(&long[..TERM_MAX]).map(str::len), Some(TERM_MAX));
        for bad in [&b""[..], b"xterm 256", b"TERM=x", b"x\x1b[2J", b"caf\xc3\xa9", b"a/b", b"x\n", &long[..]] {
            assert_eq!(term_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_session_keeps_the_clients_terminal_or_says_taaj() {
        assert_eq!(OWN_TERM, "taaj");
        assert_eq!(term_name(OWN_TERM.as_bytes()), Some(OWN_TERM), "the own name is one a client could send");
        for client in ["xterm-256color", "vt220", "screen-256color", "taaj"] {
            assert_eq!(session_term(client.as_bytes()), client, "the client's own name kept");
        }
        for none in [&b""[..], b"xterm 256", b"x\x1b[2J", &[b'x'; TERM_MAX + 1][..]] {
            assert_eq!(session_term(none), "taaj", "{none:?}: no name, the own one");
        }
    }
}
