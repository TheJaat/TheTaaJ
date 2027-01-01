//! The terminal, for termios (J85): its mode and its size, asked of it
//! over the screen's channel (abi::display::MODE and SIZE) - what `stty`
//! asks at the keyboard's shell. libc/c/termios.c builds tcgetattr,
//! tcsetattr and TIOCGWINSZ on these two.
//!
//! The terminal is the screen this program was given: standard output
//! when it is the screen, else standard error - which a program started
//! at the keyboard is always given, a copy of the shell's screen. (So a
//! program whose output goes into a file or a pipe still reaches its
//! terminal, as `less` and `vi` must.) Which descriptors are a terminal
//! is isatty's to say.

use core::ffi::c_int;
use core::sync::atomic::Ordering;

use crate::descriptors::isatty;
use crate::errno::*;
use taaj::Handle;

/// How long the terminal is waited for to say its size, in ticks: a
/// second - a terminal being started again answers once it runs.
const SIZE_PATIENCE: u64 = 100;

/// The channel to the terminal: the screen's. Standard error is it
/// only if it was not sent elsewhere (`2> FILE` at the keyboard,
/// j82-shell-1): a file is no terminal.
fn terminal() -> Option<Handle> {
    if taaj::output_is_screen() {
        taaj::stdout()
    } else if taaj::error_is_screen() {
        taaj::stderr()
    } else {
        None
    }
}

fn fail(code: c_int) -> c_int {
    errno.store(code, Ordering::Relaxed);
    -1
}

extern "C" {
    fn __taaj_signal_disposition(signal: c_int) -> c_int;
    fn __taaj_signal_blocked() -> u64;
    fn __taaj_handlers_run() -> core::ffi::c_ulong;
}

/// How many of this program's signal handlers have run (signal.c's
/// count): `taaj::terminal_wait` ends with Caught when one ran while it
/// was stopped (k45-2).
pub(crate) fn handlers_run() -> u64 {
    // SAFETY: signal.c's counter, read atomically there.
    u64::from(unsafe { __taaj_handlers_run() })
}

/// Whether a write to the terminal, or a change of its settings, goes
/// on after the terminal's answer (`taaj::terminal_wait`, K45's
/// SIGTTOU, k45-2) - the one place libc decides it: refused for an
/// orphaned job (`refused`: EIO). A caught signal goes on for now -
/// TheJat-WSL's eintr-1 makes it EINTR here for a handler without
/// SA_RESTART, as Linux's write.
///
/// eintr-1's hook is this line's: callers take `Unless::restartable()`
/// before they ask, and judge with `|wait| goes_on(wait) && !(wait ==
/// Caught && unless.ran())` - EINTR (`refused`) for a handler without
/// SA_RESTART, on for one with it.
pub(crate) fn goes_on(wait: taaj::TerminalWait) -> bool {
    wait != taaj::TerminalWait::Orphaned
}

/// The error number of an answer `goes_on` refused: EIO for an
/// orphaned job (POSIX's write and tcsetattr), EINTR for a caught
/// signal.
pub(crate) fn refused(wait: taaj::TerminalWait) -> c_int {
    match wait {
        taaj::TerminalWait::Caught => EINTR,
        _ => EIO,
    }
}

/// A change of the terminal's settings is asked for (K45's SIGTTOU):
/// 0 to go on, or -1 and errno (`refused`). tcsetattr's (through
/// `__taaj_tty_mode`) and, k45-2, tcsetpgrp's, tcflush's, tcdrain's,
/// tcflow's and tcsendbreak's - POSIX's list of the calls a background
/// job is stopped in.
fn settings_asked() -> c_int {
    settings_judged(goes_on)
}

/// `settings_asked`, with the answer judged by `judge` (eintr-1's hook,
/// as `goes_on` says).
fn settings_judged(judge: impl FnOnce(taaj::TerminalWait) -> bool) -> c_int {
    match taaj::terminal_wait(abi::job_terminal::SETTINGS) {
        wait if judge(wait) => 0,
        wait => fail(refused(wait)),
    }
}

/// termios.c's tcflush, tcdrain, tcflow, tcsendbreak and tcsetpgrp
/// (k45-2): 0 if `fd` is a terminal and the change may be made - a job
/// in the background stopped first by SIGTTOU, as for tcsetattr - or -1
/// and errno (ENOTTY or EBADF; EIO for an orphaned job).
#[no_mangle]
pub extern "C" fn __taaj_tty_change(fd: c_int) -> c_int {
    if isatty(fd) == 0 {
        return -1; // errno set by isatty
    }
    settings_asked()
}

/// Whether this program's job is behind at its terminal (k45-2): what
/// tcgetpgrp says - another group in front, not this one.
#[no_mangle]
pub extern "C" fn __taaj_tty_background() -> c_int {
    let word = taaj::job_terminal_get(abi::signal::SELF).unwrap_or(0);
    c_int::from(word & abi::job_terminal::BACKGROUND != 0)
}

/// K45's SIGTTOU (k45-k253-1): whether this program writes to its
/// terminal or changes its settings without asking the kernel
/// (`taaj::terminal_wait`) - when it ignores SIGTTOU or the calling
/// thread blocks it. POSIX: then the write or the change goes ahead
/// even from the background, and no SIGTTOU is sent. (The kernel knows
/// what is ignored, but a blocked signal is one signal.c catches to keep
/// - the kernel would send it, and it would stop the program when
/// unblocked.)
pub(crate) fn sigttou_unasked() -> bool {
    let signal = abi::signal::SIGTTOU as c_int;
    // SAFETY: signal.c's, reading its own table and the thread's mask.
    let (disposition, blocked) = unsafe { (__taaj_signal_disposition(signal), __taaj_signal_blocked()) };
    disposition == 1 || blocked & abi::signal::bit(abi::signal::SIGTTOU) != 0
}

/// This program's word at its terminal, as its shell set it (K45,
/// abi::job_terminal): whether `stty tostop` is on there - what
/// termios.c's TOSTOP says (`__taaj_tty_tostop`).
#[no_mangle]
pub extern "C" fn __taaj_tty_tostop() -> c_int {
    let word = taaj::job_terminal_get(abi::signal::SELF).unwrap_or(0);
    c_int::from(word & abi::job_terminal::TOSTOP != 0)
}

/// How this program's reads of the keyboard are timed (K45, k45-tty-1):
/// termios's VMIN and VTIME as its tcsetattr last set them, in a raw
/// mode - `READ_TIMED`'s bit 16 set, VMIN in bits 0-7, VTIME in 8-15 -
/// or 0: canonical, or VMIN 1 and VTIME 0, a read as it always was (a
/// key's bytes, when one comes). The program's own: it is its read that
/// is timed, and a program it starts reads as the terminal is.
static READ_TIMED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const TIMED: u32 = 1 << 16;

/// VMIN and VTIME (in ticks: tenths of a second, ten ticks each) for a
/// read of the keyboard, if this program's mode times its reads
/// (descriptors.rs's `read_input`).
pub(crate) fn read_timing() -> Option<(usize, u64)> {
    let word = READ_TIMED.load(Ordering::Relaxed);
    (word & TIMED != 0).then(|| ((word & 0xff) as usize, u64::from((word >> 8) & 0xff) * 10))
}

/// What `READ_TIMED` holds for `mode` and `chars` (the long MODE form's):
/// abi::display::timed_read's answer.
fn timing_word(mode: u8, chars: &[u8; abi::display::CHARS]) -> u32 {
    match abi::display::timed_read(mode, chars) {
        Some((min, time)) => TIMED | u32::from(min) | (u32::from(time) << 8),
        None => 0,
    }
}

/// tcsetattr (k45-tty-1): the terminal told the mode (abi::display's
/// MODE_* bits) and termios's special characters - CHARS bytes at
/// `chars`, in abi::display's CHAR_* order (VINTR, VQUIT, VERASE, VKILL,
/// VEOF, VSUSP, VWERASE, VMIN, VTIME) - in MODE's long form; and this
/// program's reads timed by VMIN and VTIME from then on. 0, or -1 and
/// errno, as `__taaj_tty_mode`.
///
/// # Safety
///
/// `chars` points at abi::display::CHARS readable bytes.
#[no_mangle]
pub unsafe extern "C" fn __taaj_tty_mode_chars(fd: c_int, mode: c_int, chars: *const u8) -> c_int {
    if chars.is_null() {
        return fail(EFAULT);
    }
    let mut kept = [0u8; abi::display::CHARS];
    // SAFETY: the caller's promise.
    kept.copy_from_slice(unsafe { core::slice::from_raw_parts(chars, abi::display::CHARS) });
    if isatty(fd) == 0 {
        return -1; // errno set by isatty
    }
    if settings_asked() < 0 {
        return -1;
    }
    let Some(screen) = terminal() else { return fail(ENOTTY) };
    let bits = (mode.max(0) & c_int::from(abi::display::MODE_DEFAULT)) as u8;
    // The long form only (k45-tty-1's second review): every receiver
    // takes it - term, serial and the ssh pty all parse it with
    // display::mode_of_message - and one message is one change: the
    // short form sent first ran the default characters for a moment, and
    // a full queue between the two left them for good. A full queue is
    // waited out, as a write's is.
    let long = abi::display::mode_message(bits, &kept);
    if taaj::send_patiently(screen, &long).is_err() {
        return fail(EIO);
    }
    tell_shell(&long);
    retime(timing_word(bits, &kept));
    0
}

/// The mode a program set told to its shell (abi::stream::MODE_TOLD, on
/// the keyboard input - so the shell knows whose job's it is, k45-tty-1's
/// second review), for `fg` to set again after Ctrl+Z. Only a program
/// whose input is the keyboard; nothing if it cannot be sent.
fn tell_shell(long: &[u8; abi::display::MODE_LONG]) {
    if !taaj::input_is_keyboard() {
        return;
    }
    if let Some(input) = taaj::stdin() {
        let _ = taaj::send_patiently(input, &abi::stream::mode_told_message(long));
    }
}

/// `READ_TIMED` set to `word` (k45-tty-1's review): a timed mode asks the
/// keyboard ahead for its keys (descriptors.rs's `input_want_ahead`); a
/// mode no longer timed takes the asking back.
fn retime(word: u32) {
    let before = READ_TIMED.swap(word, Ordering::Relaxed);
    if word != 0 {
        crate::descriptors::input_want_ahead();
    } else if before != 0 {
        crate::descriptors::input_unwant();
    }
}

/// `mode` < 0: 0 if `fd` is a terminal, -1 and errno (ENOTTY, EBADF) if
/// not. Else: the terminal told to treat the keys so (abi::display's
/// MODE_* bits: canonical 1, echo 2, signals 4) - 0, or -1 and errno.
/// A job in the background is first stopped by SIGTTOU, as POSIX's
/// tcsetattr is, unless it ignores or blocks it (K45, k45-k253-1:
/// `taaj::terminal_wait`); continued in front, it goes on. An orphaned
/// job's: -1 and EIO (k45-2).
#[no_mangle]
pub extern "C" fn __taaj_tty_mode(fd: c_int, mode: c_int) -> c_int {
    if isatty(fd) == 0 {
        return -1; // errno set by isatty
    }
    if mode < 0 {
        return 0;
    }
    if settings_asked() < 0 {
        return -1;
    }
    let Some(screen) = terminal() else { return fail(ENOTTY) };
    let bits = (mode & c_int::from(abi::display::MODE_DEFAULT)) as u8;
    match taaj::send(screen, &[abi::display::MODE, bits], &[]) {
        Ok(()) => {
            // The short form: the default characters, VMIN 1, VTIME 0.
            retime(0);
            0
        }
        Err(_) => fail(EIO),
    }
}

/// The terminal's rows and columns into `rows` and `columns`: 0, or -1
/// and errno - ENOTTY if `fd` is not a terminal, EIO if it did not say.
///
/// # Safety
///
/// `rows` and `columns` are null or point at writable `unsigned short`s.
#[no_mangle]
pub unsafe extern "C" fn __taaj_tty_size(fd: c_int, rows: *mut u16, columns: *mut u16) -> c_int {
    if rows.is_null() || columns.is_null() {
        return fail(EFAULT);
    }
    if isatty(fd) == 0 {
        return -1;
    }
    let Some(screen) = terminal() else { return fail(ENOTTY) };
    let Ok((answer_to, answers)) = taaj::channel_create() else { return fail(EIO) };
    if taaj::send(screen, &[abi::display::SIZE], &[answer_to]).is_err() {
        let _ = taaj::close(answer_to);
        let _ = taaj::close(answers);
        return fail(EIO);
    }
    let mut answer = [0u8; abi::display::SIZE_ANSWER];
    let size = match taaj::receive_until(answers, &mut answer, &mut [], taaj::ticks() + SIZE_PATIENCE) {
        Ok((n, _)) => abi::display::size_of_answer(&answer[..n]),
        Err(_) => None,
    };
    let _ = taaj::close(answers);
    let Some((width, height)) = size else { return fail(EIO) };
    // SAFETY: both checked non-null above; the caller promises they are
    // writable `unsigned short`s.
    unsafe {
        *rows = height;
        *columns = width;
    }
    0
}
