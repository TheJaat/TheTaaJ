//! The SSH session's terminal, its channel side (K185, pty-2;
//! docs/design/k185-terminal-and-login.md sections 3 and 5): `Session`
//! around `input::pty::Pty`, which is the pure part (pty-1) - the line
//! discipline, the screen's messages turned into a terminal's bytes, and
//! every bound.
//!
//! A shell's terminal is two channels: its **keys**, pieces sent to the
//! shell (its standard input), and its **screen**, `abi::display`
//! messages from the shell and every program it runs (its standard
//! output). `term` is that terminal for a window, `serial` for a serial
//! line; this is the same for a byte stream from an SSH client, in the
//! program that holds the connection (sshd). `Session::new` makes the
//! two channel pairs and keeps this side's ends; the shell's ends
//! (`ShellEnds`) are what the shell is started with:
//!
//! ```text
//! taaj::start::start_built_in("shell", &[], &environment,
//!     Given { input: Some(ends.keys), output: Some(ends.screen), no_log: true, services: true, ..Default::default() })
//! ```
//!
//! Then, in the connection's loop, as sshd-2 drives its `Command`:
//!   - the client's bytes to `input`, as many as it takes (it says how
//!     many; the rest wait in the SSH layer, whose window then closes),
//!     and only while `input_room`;
//!   - `resize` on window-change (the shell is told: stream::RESIZED);
//!   - `step` each time round: keys sent, screen messages read, output
//!     handed to the client, a lone ESC given up when its time came;
//!   - `waits` and `deadline` for the wait;
//!   - `hang_up` when the client has gone; `finished` when the session's
//!     output is over (then the shell's status, sshd-2's order).
//!
//! Nothing here can panic on what the shell or the client sends: a
//! message the pty has no use for is dropped (and counted, if it is not
//! one a terminal may be sent), every handle that comes is closed, and a
//! channel that fails for good is closed and treated as the shell's end.
//! As serial's driver, nothing typed is lost to a shell that reads
//! slowly: a piece its keys channel has no room for stays first in line
//! and is sent when there is (`waits` asks for WRITABLE).

use crate::{Error, Handle};
use alloc::vec::Vec;
use input::pty::Pty;

pub use input::pty::{session_term, term_name, OWN_TERM, TERM_MAX};

/// The most bytes handed to the client in one call of `to_client`: a
/// size an SSH channel's data message takes comfortably (sshd-2 writes
/// its command's output in pieces of MESSAGE_MAX), so the caller can
/// pass each on whole.
pub const CLIENT_PIECE: usize = 16 * 1024;

/// The most screen messages one `step` reads: then the client gets what
/// they made and the caller's loop goes round (the screen is still
/// ready, so it does not wait). A shell printing fast does not keep the
/// loop from the client's keys.
const MESSAGES_PER_STEP: usize = 64;

/// What the client's pty-req said: the terminal's name and size in
/// characters (0 if it did not say). Its modes (pty-req's encoded
/// termios) are not used yet: question T6.
pub struct Terminal<'a> {
    pub term: &'a [u8],
    pub columns: u32,
    pub rows: u32,
}

/// The shell's ends of its terminal, to start it with: `keys` is its
/// standard input (pieces arrive on it), `screen` its standard output
/// (it sends `abi::display` messages, and hands copies to its programs).
pub struct ShellEnds {
    pub keys: Handle,
    pub screen: Handle,
}

/// What a session dropped since the last `take_dropped`.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    /// Client bytes: keys the discipline had no room for, and bytes
    /// thrown away to reach a Ctrl+C (`Pty::take_dropped`).
    pub keys: u64,
    /// Output bytes past the bound (`Pty::take_output_dropped`).
    pub output: u64,
    /// Messages that no terminal is sent: empty ones, a SIZE without its
    /// one handle, anything with handles but SIZE, anything on the keys
    /// channel (the shell sends nothing there).
    pub messages: u64,
}

/// One SSH session's terminal: the pty and this side's two channel ends.
pub struct Session {
    pty: Pty,
    /// Where the shell's pieces go. None once closed: the client hung up
    /// (`hang_up`), or the shell let go of its keys (it ended).
    keys: Option<Handle>,
    /// Where the shell's screen messages come from. None once every
    /// writer has closed it (`screen_closed`).
    screen: Option<Handle>,
    /// The terminal's name: pty-req's if it gave a usable one
    /// (`term_name`), else TheTaaJ's own (`input::pty::session_term`).
    term: alloc::string::String,
    /// When the pty began holding part of an escape sequence (a lone
    /// ESC so far), in ticks: `deadline` is SEQUENCE_WAIT after it.
    holding_since: Option<u64>,
    /// Messages dropped, since `take_dropped` (`Dropped::messages`).
    bad_messages: u64,
    /// One screen message's room, kept: not 4 KiB allocated per message.
    message: Vec<u8>,
}

impl Session {
    /// A terminal of `terminal`'s size, and the shell's ends of it. Only
    /// a channel that cannot be made fails it (the handle table full);
    /// nothing is left open then.
    pub fn new(terminal: &Terminal) -> Result<(Session, ShellEnds), Error> {
        let (keys, shell_keys) = crate::channel_create()?;
        let (shell_screen, screen) = match crate::channel_create() {
            Ok(pair) => pair,
            Err(error) => {
                let _ = crate::close(keys);
                let _ = crate::close(shell_keys);
                return Err(error);
            }
        };
        let session = Session {
            pty: Pty::new(terminal.columns, terminal.rows),
            keys: Some(keys),
            screen: Some(screen),
            term: alloc::string::String::from(session_term(terminal.term)),
            holding_since: None,
            bad_messages: 0,
            message: alloc::vec![0; abi::MESSAGE_MAX as usize],
        };
        Ok((session, ShellEnds { keys: shell_keys, screen: shell_screen }))
    }

    /// The terminal's name for the shell's TERM (term-taaj-1): the one
    /// pty-req named, if `term_name` takes it - the client's terminal
    /// reads what is sent, so its own name is the right one - else
    /// TheTaaJ's own, `taaj` (`input::pty::OWN_TERM`).
    pub fn term(&self) -> &str {
        &self.term
    }

    /// `TERM=name` for the shell's environment (`term`). The shell keeps
    /// it, exported, as its TERM (winch-1).
    pub fn environment(&self) -> alloc::string::String {
        alloc::format!("TERM={}", self.term)
    }

    /// The size SIZE is answered with: columns, rows.
    pub fn size(&self) -> (u16, u16) {
        self.pty.size()
    }

    /// Whether `input` would take a byte now. While it would not, the
    /// caller takes no more from the client.
    pub fn input_room(&self) -> bool {
        self.pty.input_room()
    }

    /// The client's bytes: how many were taken, from the first. The
    /// caller keeps the rest and offers them again after a `step`.
    /// What they make - echo, pieces for the shell - goes in `step`.
    pub fn input(&mut self, bytes: &[u8]) -> usize {
        let taken = self.pty.input(bytes);
        self.note_holding();
        taken
    }

    /// The client's window changed (window-change). True if the size is
    /// another now: the next SIZE question is answered with it, and the
    /// shell is sent a `stream::RESIZED` piece by the next `step`s, in
    /// its place among the keys (winch-1) - it sends SIGWINCH to what
    /// runs.
    pub fn resize(&mut self, columns: u32, rows: u32) -> bool {
        self.pty.resize(columns, rows)
    }

    /// The ESC timer's start, or its end, after the pty took bytes.
    fn note_holding(&mut self) {
        match (self.pty.holding(), self.holding_since) {
            (true, None) => self.holding_since = Some(crate::ticks()),
            (false, _) => self.holding_since = None,
            (true, Some(_)) => {}
        }
    }

    /// When `step` must run even if nothing is ready: a lone ESC's time
    /// is up then (SEQUENCE_WAIT), and it becomes the Escape key. None
    /// while there is no room for a key: the room comes back with an
    /// event `waits` already has (the keys channel writable, a READ on
    /// the screen, the client taking output), and a deadline that had
    /// passed would only spin the caller's loop meanwhile.
    pub fn deadline(&self) -> Option<u64> {
        let since = self.holding_since?;
        self.pty.input_room().then_some(since.saturating_add(input::serial::SEQUENCE_WAIT))
    }

    /// What the caller's loop waits on for this session, beside its own
    /// (as sshd-2's `Command::waits`): the keys channel's room while a
    /// piece waits for it, else its other end closing (the shell's end);
    /// the screen while the output has room for another message. With
    /// no room the screen is not waited on - it would be ready at once,
    /// again and again - until the client has taken output.
    pub fn waits(&self, waits: &mut Vec<[Handle; 2]>) {
        if let Some(keys) = self.keys {
            let what = if self.pty.piece().is_some() { abi::wait::WRITABLE } else { abi::wait::READY };
            waits.push([keys, what]);
        }
        if let Some(screen) = self.screen.filter(|_| self.pty.screen_room()) {
            waits.push([screen, abi::wait::READY]);
        }
    }

    /// Everything that can be done now without waiting: a lone ESC
    /// given up if its time came; pieces sent to the shell while its
    /// keys channel has room; screen messages read while the output has
    /// room, each SIZE answered on the channel it came with and every
    /// handle closed; and the output handed to `to_client`, a piece of
    /// at most `CLIENT_PIECE` bytes at a time. `to_client` says how many
    /// bytes of each piece it took; fewer than all (the SSH window is
    /// shut) and the rest waits for the next `step`.
    pub fn step(&mut self, to_client: &mut dyn FnMut(&[u8]) -> usize) {
        let now = crate::ticks();
        if self.deadline().is_some_and(|at| now >= at) {
            self.pty.flush();
            self.note_holding();
        }
        self.send_keys();
        let mut read = 0;
        loop {
            self.give_output(to_client);
            if read >= MESSAGES_PER_STEP || !self.read_screen() {
                break;
            }
            read += 1;
        }
        // A READ or a MODE read just now may have made pieces of keys
        // kept meanwhile.
        self.send_keys();
    }

    /// The pty's pieces to the shell, oldest first, until its keys
    /// channel is full - the rest wait, in order, for `waits`' WRITABLE.
    /// With no keys channel (hung up, or the shell gone) they are let go:
    /// nobody will read them.
    fn send_keys(&mut self) {
        let Some(keys) = self.keys else {
            while self.pty.piece().is_some() {
                self.pty.piece_sent();
            }
            return;
        };
        // Anything the shell sent back on its keys: nothing should come
        // (a keyboard's WANT goes to the program's own feed, not here).
        // Read so that it cannot keep READY up; a closed end is the
        // shell's end.
        let mut handles = [0; abi::MESSAGE_HANDLES_MAX as usize];
        loop {
            match crate::receive_until(keys, &mut self.message, &mut handles, crate::ticks()) {
                Ok((_, count)) => {
                    close_all(&handles[..count]);
                    self.bad_messages += 1;
                }
                Err(Error::TimedOut) => break,
                Err(_) => return self.keys_gone(),
            }
        }
        while let Some(piece) = self.pty.piece() {
            match crate::send(keys, piece, &[]) {
                Ok(()) => self.pty.piece_sent(),
                Err(Error::QueueFull) => break,
                // PeerClosed: the shell has ended. Anything else (the
                // handle no longer a channel's) can never send either.
                Err(_) => return self.keys_gone(),
            }
        }
    }

    /// The shell's keys channel is no use any more: closed, and what
    /// waited for it let go.
    fn keys_gone(&mut self) {
        if let Some(keys) = self.keys.take() {
            let _ = crate::close(keys);
        }
        while self.pty.piece().is_some() {
            self.pty.piece_sent();
        }
    }

    /// One screen message, if one is there and the output has room for
    /// it: false if not (or the screen has closed).
    fn read_screen(&mut self) -> bool {
        let Some(screen) = self.screen.filter(|_| self.pty.screen_room()) else { return false };
        let mut handles = [0; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = match crate::receive_until(screen, &mut self.message, &mut handles, crate::ticks()) {
            Ok(received) => received,
            Err(Error::TimedOut) => return false,
            // PeerClosed: every writer has let go - the shell and every
            // program it gave its screen to. Any other error (a message
            // bigger than MESSAGE_MAX cannot come) would repeat for ever:
            // the screen is given up the same way.
            Err(_) => {
                let _ = crate::close(screen);
                self.screen = None;
                self.pty.screen_closed();
                return false;
            }
        };
        let message = &self.message[..n];
        let handles = &handles[..count];
        let is_size = message == [abi::display::SIZE];
        if message.is_empty() || (is_size && count != 1) || (!is_size && count > 0) {
            self.bad_messages += 1;
        }
        if let Some(answer) = self.pty.screen(message, count) {
            // The asker may have stopped waiting: nothing to do about a
            // failed answer.
            let _ = crate::send(handles[0], &answer, &[]);
        }
        // Every handle that came, closed: SIZE's after its answer, any
        // other's unused - kept, they would fill the handle table.
        close_all(handles);
        true
    }

    /// The output to the client, while it takes it.
    fn give_output(&mut self, to_client: &mut dyn FnMut(&[u8]) -> usize) {
        loop {
            let output = self.pty.output();
            if output.is_empty() {
                return;
            }
            let piece = &output[..output.len().min(CLIENT_PIECE)];
            let length = piece.len();
            let taken = to_client(piece).min(length);
            self.pty.output_taken(taken);
            if taken < length {
                return;
            }
        }
    }

    /// The client has gone (CHANNEL_CLOSE, or the connection lost): what
    /// waits either way is thrown away, and the shell's keys channel
    /// closed - the shell's hang-up (SIGHUP to its jobs, then its end).
    /// The screen is still read, its text dropped, until it closes, so
    /// the programs ending do not each wait a second to write; SIZE is
    /// still answered.
    pub fn hang_up(&mut self) {
        self.pty.hang_up();
        self.keys_gone();
        self.holding_since = None;
    }

    /// Whether every writer has closed the screen: the shell and its
    /// programs have all let go of it.
    pub fn screen_closed(&self) -> bool {
        self.screen.is_none()
    }

    /// Whether the shell has let go of its keys - it has ended - or the
    /// client hung up.
    pub fn keys_closed(&self) -> bool {
        self.keys.is_none()
    }

    /// The screen is closed and all its output was taken by the client:
    /// the session's output is over, and the status goes next. (The
    /// shell's keys closing is not enough: programs it started may still
    /// be writing; a shell ends its jobs before it ends.)
    pub fn finished(&self) -> bool {
        self.screen.is_none() && self.pty.finished()
    }

    /// What was dropped since the last call, now 0 again - for the log.
    pub fn take_dropped(&mut self) -> Dropped {
        Dropped { keys: self.pty.take_dropped(), output: self.pty.take_output_dropped(), messages: core::mem::take(&mut self.bad_messages) }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for handle in [self.keys.take(), self.screen.take()].into_iter().flatten() {
            let _ = crate::close(handle);
        }
    }
}

fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = crate::close(handle);
    }
}
