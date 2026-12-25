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

/// `mode` < 0: 0 if `fd` is a terminal, -1 and errno (ENOTTY, EBADF) if
/// not. Else: the terminal told to treat the keys so (abi::display's
/// MODE_* bits: canonical 1, echo 2, signals 4) - 0, or -1 and errno.
#[no_mangle]
pub extern "C" fn __taaj_tty_mode(fd: c_int, mode: c_int) -> c_int {
    if isatty(fd) == 0 {
        return -1; // errno set by isatty
    }
    if mode < 0 {
        return 0;
    }
    let Some(screen) = terminal() else { return fail(ENOTTY) };
    let bits = (mode & c_int::from(abi::display::MODE_DEFAULT)) as u8;
    match taaj::send(screen, &[abi::display::MODE, bits], &[]) {
        Ok(()) => 0,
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
