//! taaj/window.h (c-window-1, K235's step 2): windows for C programs -
//! taaj::window under C names. The header says what each call does;
//! this file says how.
//!
//! A `taaj_window` is a `Window` and the buffer its events are read
//! into, on the heap, owned by the C program until taaj_window_close.
//! A KEY event longer than TAAJ_WINDOW_KEY_MAX is given in pieces, each
//! ending at a character's edge, from that same buffer: no second event
//! is read until the last piece is taken.
//!
//! Reviewed by MaK-WSL as a header (mailbox 272/364) before it was
//! written.
//!
//! The clipboard (clipboard-libc-1, MaK-WSL's 567 for libtaajui): COPY,
//! CUT and PASTE named, and the two calls over taaj::window's own
//! `Window::copy` and `Window::pasted` - the display's protocol as the
//! Rust programs use it (the terminal, counter, edit), nothing new.
//!
//! The file chooser (k275-chooser-1, for libtaajui's taaj_ui_choose_*):
//! CHOSEN named, and three calls over taaj::window's `Window::choose`,
//! `chosen` and `done` - as paint, edit and view ask. The one file the
//! user picked enters this program's descriptor table as any open file
//! does (descriptors.rs's `File`): its channel, an offset, the flags.
//! One choice at a time per window (choice.rs).

use crate::choice::Choice;
use crate::descriptors::{with, Open};
use crate::errno::{errno, EACCES, EAGAIN, EBUSY, EINVAL, EIO, EMFILE, ENOENT, ENOMEM, EPIPE};
use alloc::boxed::Box;
use alloc::vec;
use core::ffi::{c_char, c_int, CStr};
use core::ptr;
use core::sync::atomic::Ordering;
use gfx::Rect;
use gui::protocol::{Event, PopupAsk, Request, CLIPBOARD_MAX, SIZE_MAX, TITLE_MAX};
use taaj::sync::Mutex;
use taaj::window::{Window, WindowError, MESSAGE};
use taaj::Error;

/// TAAJ_WINDOW_KEY_MAX: the most bytes one KEY event carries here.
pub const KEY_MAX: usize = 32;

/// enum taaj_window_kind, in the header's order.
pub mod kind {
    use core::ffi::c_int;
    pub const OTHER: c_int = 0;
    pub const KEY: c_int = 1;
    pub const KEYCODE: c_int = 2;
    pub const POINTER: c_int = 3;
    pub const WHEEL: c_int = 4;
    pub const FOCUS: c_int = 5;
    pub const CLOSE: c_int = 6;
    pub const RESIZE: c_int = 7;
    pub const REDRAW: c_int = 8;
    pub const CONTRAST: c_int = 9;
    pub const LIGHT: c_int = 10;
    pub const READER: c_int = 11;
    pub const SHOWN: c_int = 12;
    pub const COPY: c_int = 13;
    pub const CUT: c_int = 14;
    pub const PASTE: c_int = 15;
    pub const BUFFERED: c_int = 16;
    // 17, after BUFFERED's 16 (k229-blend-1), said in the header as an
    // explicit `= 17` (k275-chooser-1).
    pub const CHOSEN: c_int = 17;
    // 18 and 19 (k233-popup-1): 17 is CHOSEN, the file chooser's
    // (k275-chooser-1), which reached the combined branch first.
    pub const POPUP_DONE: c_int = 18;
    pub const PLACED: c_int = 19;
    // 20 (look-1): the accent colour, after PLACED's 19.
    pub const ACCENT: c_int = 20;
    // 21 (widgets-1): reduce motion, after ACCENT's 20.
    pub const REDUCE_MOTION: c_int = 21;
}

/// TAAJ_WINDOW_CHOOSER_TITLE_MAX and _NAME_MAX.
pub const CHOOSER_TITLE_BYTES: usize = 48;
pub const CHOOSER_NAME_BYTES: usize = 64;
const _: () = assert!(CHOOSER_TITLE_BYTES == gui::chooser::TITLE_MAX && CHOOSER_NAME_BYTES == gui::chooser::NAME_MAX);
// TAAJ_WINDOW_PICKED... are gui::chooser::Status's bytes.
const _: () = {
    use gui::chooser::Status;
    assert!(Status::Picked as u8 == crate::choice::PICKED);
    assert!(Status::Picked as u8 == 0 && Status::Cancelled as u8 == 1 && Status::Failed as u8 == 2 && Status::Refused as u8 == 3);
};
/// fcntl.h's O_RDONLY and O_WRONLY: a picked file's descriptor's flags.
const O_RDONLY: c_int = 0;
const O_WRONLY: c_int = 1;

/// TAAJ_WINDOW_CLIPBOARD_MAX.
pub const CLIPBOARD_BYTES: usize = 65536;
const _: () = assert!(CLIPBOARD_BYTES == CLIPBOARD_MAX as usize);

/// What taaj_window_clipboard_offer takes as its kind: NULL or one of
/// these (TAAJ_WINDOW_TEXT first) - the display has plain text alone.
pub const TEXT_KINDS: [&[u8]; 2] = [b"text/plain;charset=utf-8", b"text/plain"];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Key {
    pub bytes: [u8; KEY_MAX],
    pub length: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KeyCode {
    pub code: u16,
    pub down: u8,
    pub modifiers: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Pointer {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Wheel {
    pub x: i32,
    pub y: i32,
    pub clicks: i8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// A frame's answer (window-frames-1): the time in two halves, so that
/// the union keeps its 4-byte alignment and the event its layout.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Shown {
    pub serial: u32,
    pub refresh_ns: u32,
    pub time_low: u32,
    pub time_high: u32,
    pub outcome: u8,
}

/// A paste's length (clipboard-libc-1).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Paste {
    pub length: u32,
}

/// The chooser's answer (k275-chooser-1): its status, and the picked
/// name's length.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Chosen {
    pub status: u32,
    pub length: u32,
}

/// struct taaj_window_frame_stats.
#[repr(C)]
pub struct FrameStats {
    pub shown: u64,
    pub throttled: u64,
    pub discarded: u64,
    pub measured: u64,
    pub latency_total_ns: u64,
    pub latency_max_ns: u64,
}

/// struct taaj_window_event's union `u`.
#[repr(C)]
#[derive(Clone, Copy)]
pub union Payload {
    pub key: Key,
    pub keycode: KeyCode,
    pub pointer: Pointer,
    pub wheel: Wheel,
    pub resize: Size,
    pub on: c_int,
    pub shown: Shown,
    pub paste: Paste,
    pub chosen: Chosen,
    /// TAAJ_WINDOW_ACCENT's colour, 0xRRGGBB (look-1).
    pub rgb: u32,
}

/// struct taaj_window_event. `kind` is the C enum: an int on every
/// target TheTaaJ builds for.
#[repr(C)]
pub struct WindowEvent {
    pub kind: c_int,
    pub u: Payload,
}

/// struct taaj_window_format.
#[repr(C)]
pub struct WindowFormat {
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

/// The C program's `taaj_window *`.
pub struct CWindow {
    window: Window,
    /// Where events are read; on the heap (16 KiB, too much for a
    /// small thread's stack).
    buffer: Box<[u8; MESSAGE]>,
    /// The part of the last KEY event's bytes not yet given:
    /// buffer[key_at..key_end].
    key_at: usize,
    key_end: usize,
    /// A TAAJ_WINDOW_RESIZE was given and not yet answered: the display
    /// takes new pixels only then (it refuses others, and goes on
    /// showing the old - a program would draw where nothing shows).
    resize_asked: bool,
    /// A TAAJ_WINDOW_COPY or CUT was given and not yet answered: the
    /// display keeps only an answer to the copy it just asked for (it
    /// closes any other, and the program would think it copied).
    copy_asked: bool,
    /// The last TAAJ_WINDOW_PASTE's length, until it is read: its text
    /// is in the memory `window` keeps for `Window::pasted`.
    paste: Option<u32>,
    /// The window's file choice: asked, a save being written, or none.
    choice: Choice,
    /// The last TAAJ_WINDOW_CHOSEN's pick, until taaj_window_chosen_fd
    /// takes it: whether it is a save's (to write), and its name. The
    /// file itself is in `window` (`Window::chosen`) - or in `file`.
    picked: Option<(bool, [u8; CHOOSER_NAME_BYTES], usize)>,
    /// The picked file, taken from `window` and asked its kind, kept
    /// here by a taaj_window_chosen_fd that then found no descriptor
    /// free (another thread took the last): for the next call, so that
    /// EMFILE keeps the file as the header says. Let go (closed) with
    /// the next answer, and with the window.
    file: Option<taaj::files::File>,
    /// Whether the last pick's file was given to the program (a
    /// descriptor from taaj_window_chosen_fd): only then may a save be
    /// kept - else nothing was written to it, and keeping it would put
    /// an empty file in place of the one chosen (the third review).
    taken: bool,
    /// The descriptor taaj_window_fd gave, or -1: closed with the window.
    fd: c_int,
}

/// The display's words for the last EACCES from taaj_window_open, and
/// how many of them.
static REFUSED: Mutex<([u8; 64], usize)> = Mutex::new(([0; 64], 0));

fn fail<T>(code: c_int, value: T) -> T {
    errno.store(code, Ordering::Relaxed);
    value
}

/// How many of `bytes`, at most `max`, end at a character's edge: a
/// UTF-8 sequence that `max` would split is left out whole. Bytes that
/// are not UTF-8 (more than three continuation bytes before `max`) are
/// cut at `max`.
pub const fn cut(bytes: &[u8], max: usize) -> usize {
    if bytes.len() <= max {
        return bytes.len();
    }
    // bytes[max] is the first byte left out: if it continues a
    // sequence (10xxxxxx), that sequence starts at most three before.
    let mut end = max;
    while end > 0 && max - end < 3 && bytes[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    if bytes[end] & 0xc0 == 0x80 {
        max
    } else {
        end
    }
}

/// A C string's bytes, cut to a title's TITLE_MAX; NULL is "".
///
/// # Safety
/// `title` is NULL or a string ended with a 0.
unsafe fn title_bytes<'a>(title: *const c_char) -> &'a [u8] {
    if title.is_null() {
        return b"";
    }
    // SAFETY: the caller's.
    let bytes = unsafe { CStr::from_ptr(title) }.to_bytes();
    &bytes[..cut(bytes, TITLE_MAX)]
}

/// The errno for a system call's error on the way (the header's list).
fn system_errno(error: Error) -> c_int {
    match error {
        Error::TimedOut => EAGAIN,
        Error::PeerClosed => EPIPE,
        Error::OutOfMemory | Error::TooManyHandles => ENOMEM,
        _ => EIO,
    }
}

fn window_errno(error: &WindowError) -> c_int {
    match error {
        WindowError::NoServer => ENOENT,
        WindowError::Invalid => EINVAL,
        WindowError::Refused(..) => EACCES,
        WindowError::System(error) => system_errno(*error),
    }
}

/// # Safety
/// `title` is NULL or a string ended with a 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_open(title: *const c_char, width: u32, height: u32) -> *mut CWindow {
    if !(1..=SIZE_MAX).contains(&width) || !(1..=SIZE_MAX).contains(&height) {
        return fail(EINVAL, ptr::null_mut());
    }
    // SAFETY: the caller's.
    let title = unsafe { title_bytes(title) };
    match Window::open(title, width, height) {
        Ok(window) => made(window),
        Err(error) => {
            if let WindowError::Refused(words, length) = error {
                *REFUSED.lock() = (words, length.min(words.len()));
            }
            fail(window_errno(&error), ptr::null_mut())
        }
    }
}

/// A CWindow around a window just opened.
fn made(window: Window) -> *mut CWindow {
    let buffer = vec![0u8; MESSAGE].into_boxed_slice().try_into().expect("MESSAGE bytes");
    Box::into_raw(Box::new(CWindow { window, buffer, key_at: 0, key_end: 0, resize_asked: false, copy_asked: false, paste: None, choice: Choice::Idle, picked: None, file: None, taken: false, fd: -1 }))
}

/// taaj_window_popup's arguments as the request they make (k233-popup-1):
/// None if out of range - a kind or edge not known, a size of 0 or past
/// SIZE_MAX, an anchor side past SIZE_MAX, a dialog with an edge.
pub fn popup_ask(kind: c_int, edge: c_int, x: i32, y: i32, anchor: (u32, u32), size: (u32, u32), title: &[u8]) -> Option<PopupAsk<'_>> {
    let kind = gui::popup::Kind::from_byte(u8::try_from(kind).ok()?)?;
    let edge = gui::popup::Edge::from_byte(u8::try_from(edge).ok()?)?;
    let ask = PopupAsk { kind, edge, x, y, anchor_width: anchor.0, anchor_height: anchor.1, width: size.0, height: size.1, title };
    // The request's own checks: what it can say is what is taken.
    Request::Popup(ask).encode(&mut [0u8; 64]).map(|_| ask)
}

/// # Safety
/// `parent` is NULL or from taaj_window_open or taaj_window_popup, not
/// closed before; `title` is NULL or a string ended with a 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_popup(parent: *mut CWindow, kind: c_int, edge: c_int, x: i32, y: i32, anchor_width: u32, anchor_height: u32, width: u32, height: u32, title: *const c_char) -> *mut CWindow {
    // SAFETY: the caller's.
    let Some(parent) = (unsafe { parent.as_ref() }) else {
        return fail(EINVAL, ptr::null_mut());
    };
    // SAFETY: the caller's.
    let title = unsafe { title_bytes(title) };
    let Some(ask) = popup_ask(kind, edge, x, y, (anchor_width, anchor_height), (width, height), title) else {
        return fail(EINVAL, ptr::null_mut());
    };
    match parent.window.popup(&ask) {
        Ok(window) => made(window),
        Err(error) => {
            if let WindowError::Refused(words, length) = error {
                *REFUSED.lock() = (words, length.min(words.len()));
            }
            fail(window_errno(&error), ptr::null_mut())
        }
    }
}

/// # Safety
/// `window` is NULL or from taaj_window_open, not closed before.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_close(window: *mut CWindow) {
    if !window.is_null() {
        // SAFETY: made by Box::into_raw in taaj_window_open; the caller
        // gives it back once.
        let window = unsafe { Box::from_raw(window) };
        // Its descriptor first, if the program has not closed it: the
        // handle it names is about to be closed, and its number may be
        // given to something else after.
        forget_watch(window.window.handle());
        drop(window);
    }
}

/// Closes every descriptor that watches `handle`: the one
/// taaj_window_fd gave and any copy dup made of it - none may name the
/// handle once it is closed (its number could be given to another
/// object). A descriptor the program closed, whose number now stands for
/// something else, is not touched.
fn forget_watch(handle: taaj::Handle) {
    with(|state| {
        for slot in 0..state.table.len() {
            if matches!(state.table[slot], Some(Open::Watch(watched)) if watched == handle) {
                state.table[slot] = None;
                state.set_cloexec(slot, false);
            }
        }
    });
}

/// A descriptor for poll and select: readable when the display has sent
/// this window something (qt-1). The same one each time, until the
/// program closes it (then a new one). Never read it: take the events
/// with taaj_window_event, after taaj_window_wait(window, 0) says one is
/// there - a KEY event given in pieces has its next piece here already,
/// and the descriptor does not say so.
///
/// # Safety
/// `window` is NULL or from taaj_window_open and not yet closed.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_fd(window: *mut CWindow) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    let handle = window.window.handle();
    let fd = window.fd;
    let made = with(|state| {
        if let Ok(slot) = usize::try_from(fd) {
            if matches!(state.table.get(slot), Some(Some(Open::Watch(watched))) if *watched == handle) {
                return Ok(fd);
            }
        }
        match state.free_slot() {
            Some(slot) => {
                state.table[slot] = Some(Open::Watch(handle));
                // Close-on-exec: a window is this program's alone.
                state.set_cloexec(slot, true);
                Ok(slot as c_int)
            }
            None => Err(EMFILE),
        }
    });
    match made {
        Ok(fd) => {
            window.fd = fd;
            fd
        }
        Err(code) => fail(code, -1),
    }
}

/// # Safety
/// `out` is NULL or has room for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_refused(out: *mut c_char, size: usize) {
    if out.is_null() || size == 0 {
        return;
    }
    let refused = REFUSED.lock();
    let words = &refused.0[..refused.1];
    let n = cut(words, size - 1);
    // SAFETY: n + 1 <= size bytes at `out`, the caller's; `words` is
    // ours, so they do not overlap.
    unsafe {
        ptr::copy_nonoverlapping(words.as_ptr(), out.cast::<u8>(), n);
        *out.add(n) = 0;
    }
}

/// # Safety
/// `window` is NULL or open; each out pointer is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_pixels(window: *mut CWindow, width: *mut u32, height: *mut u32, stride: *mut usize) -> *mut u32 {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, ptr::null_mut());
    };
    let (w, h) = (window.window.width(), window.window.height());
    // SAFETY: each is NULL or writable, the caller's.
    unsafe {
        if let Some(width) = width.as_mut() {
            *width = w;
        }
        if let Some(height) = height.as_mut() {
            *height = h;
        }
        if let Some(stride) = stride.as_mut() {
            *stride = w as usize;
        }
    }
    window.window.pixels_raw()
}

/// # Safety
/// `window` is NULL or open; `format` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_format(window: *const CWindow, format: *mut WindowFormat) {
    // SAFETY: the caller's.
    let (Some(window), Some(out)) = (unsafe { window.as_ref() }, unsafe { format.as_mut() }) else {
        return;
    };
    let f = window.window.format();
    *out = WindowFormat {
        red_size: f.red_size,
        red_shift: f.red_shift,
        green_size: f.green_size,
        green_shift: f.green_shift,
        blue_size: f.blue_size,
        blue_shift: f.blue_shift,
    };
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_damage(window: *mut CWindow, x: i32, y: i32, width: u32, height: u32) {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return;
    };
    let bounds = Rect { x: 0, y: 0, width: window.window.width(), height: window.window.height() };
    let rect = Rect { x, y, width, height }.clip(&bounds);
    if !rect.is_empty() {
        window.window.damage(rect);
    }
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_present(window: *mut CWindow, x: i32, y: i32, width: u32, height: u32) {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return;
    };
    let bounds = Rect { x: 0, y: 0, width: window.window.width(), height: window.window.height() };
    // An empty part is still a frame: asked about, so that the pacing
    // goes on (the display answers it at its next tick).
    window.window.present(Rect { x, y, width, height }.clip(&bounds));
}

/// The window's pixels a GPU resource (k229-compose-1): taaj/window.h.
///
/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_buffer(window: *mut CWindow, share: u32, proof: u64) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        if proof != 0 {
            let _ = taaj::close(proof);
        }
        return fail(EINVAL, -1);
    };
    match window.window.buffer(share, (proof != 0).then_some(proof)) {
        Ok(()) => 0,
        Err(error) => fail(system_errno(error), -1),
    }
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_until_frame(window: *const CWindow) -> c_int {
    // SAFETY: the caller's.
    // NULL: -1 and EINVAL, as taaj_window_wait and taaj_window_event say
    // (window-frames-2, TheJat-WSL's review, mail 449): 0 - "draw now" -
    // had a render loop given no window spin.
    let Some(window) = (unsafe { window.as_ref() }) else {
        return fail(EINVAL, -1);
    };
    // Up, to the millisecond: a wait that ends early draws a frame the
    // display would hold for its next tick anyway.
    window.window.until_frame().div_ceil(1_000_000).min(c_int::MAX as u64) as c_int
}

/// # Safety
/// `window` is NULL or open; `stats` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_frame_stats(window: *const CWindow, stats: *mut FrameStats) {
    // SAFETY: the caller's.
    let (Some(window), Some(out)) = (unsafe { window.as_ref() }, unsafe { stats.as_mut() }) else {
        return;
    };
    let s = window.window.frame_stats();
    *out = FrameStats { shown: s.shown, throttled: s.throttled, discarded: s.discarded, measured: s.measured, latency_total_ns: s.latency_total_ns, latency_max_ns: s.latency_max_ns };
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_frame_stats_reset(window: *mut CWindow) {
    // SAFETY: the caller's.
    if let Some(window) = unsafe { window.as_ref() } {
        window.window.frame_stats_reset();
    }
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_pace_by_tick(window: *mut CWindow, on: c_int) {
    // SAFETY: the caller's.
    if let Some(window) = unsafe { window.as_ref() } {
        window.window.pace_by_tick(on != 0);
    }
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_resize(window: *mut CWindow, width: u32, height: u32) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    if !window.resize_asked {
        return fail(EINVAL, -1);
    }
    match window.window.resize(width, height) {
        Ok(()) => {
            window.resize_asked = false;
            0
        }
        Err(error) => fail(window_errno(&error), -1),
    }
}

/// # Safety
/// `window` is NULL or open; `title` is NULL or ended with a 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_set_title(window: *mut CWindow, title: *const c_char) {
    // SAFETY: the caller's.
    if let Some(window) = unsafe { window.as_mut() } {
        // SAFETY: the caller's.
        window.window.set_title(unsafe { title_bytes(title) });
    }
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_motion(window: *mut CWindow, on: c_int) {
    // SAFETY: the caller's.
    if let Some(window) = unsafe { window.as_mut() } {
        window.window.motion(on != 0);
    }
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_wait(window: *mut CWindow, timeout_ms: c_int) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    if window.key_at < window.key_end {
        return 1;
    }
    let handle = window.window.handle();
    // The monotonic clock's nanoseconds, as poll's waits (K191): exact,
    // not rounded to ticks. A deadline, not a length, so a signal's
    // interruption waits again only for what is left.
    let deadline = u64::try_from(timeout_ms).ok().map(|ms| taaj::monotonic_ns().saturating_add(ms * 1_000_000));
    loop {
        let ready = if timeout_ms == 0 {
            taaj::poll(&[handle])
        } else {
            taaj::object_wait_for_or_signal_ns(&[[handle, abi::wait::READY]], deadline)
        };
        match ready {
            Ok(Some(_)) => return 1,
            Ok(None) => return 0,
            Err(Error::Interrupted) => continue,
            Err(error) => return fail(system_errno(error), -1),
        }
    }
}

/// The next piece of the KEY event's bytes, as an event.
fn key_piece(window: &mut CWindow) -> WindowEvent {
    let rest = &window.buffer[window.key_at..window.key_end];
    let mut n = cut(rest, KEY_MAX);
    if n == 0 {
        // Only when KEY_MAX is under 4 and a sequence would not fit:
        // never, but a piece of none would never end.
        n = rest.len().min(KEY_MAX);
    }
    let mut key = Key { bytes: [0; KEY_MAX], length: n as u32 };
    key.bytes[..n].copy_from_slice(&rest[..n]);
    window.key_at += n;
    WindowEvent { kind: kind::KEY, u: Payload { key } }
}

/// # Safety
/// `window` is NULL or open; `event` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_event(window: *mut CWindow, event: *mut WindowEvent) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    if event.is_null() {
        return fail(EINVAL, -1);
    }
    if window.key_at >= window.key_end {
        let base = window.buffer.as_ptr() as usize;
        let mut key = None;
        // Every byte of the union set (to 0 first), whatever the kind:
        // nothing of the stack's old contents reaches the program.
        let mut u = Payload { key: Key { bytes: [0; KEY_MAX], length: 0 } };
        let kind = loop {
            // One message, waited for if none is there; one this library
            // cannot read (a newer display's) is OTHER, not skipped by
            // waiting for the next: after taaj_window_wait said 1, this
            // call must not block (qt-1's review: Qt's loop froze until
            // a known event came).
            let next = match window.window.event_once(&mut window.buffer) {
                Ok(Some(next)) => next,
                Ok(None) => break kind::OTHER,
                Err(Error::Interrupted) => continue,
                Err(error) => return fail(system_errno(error), -1),
            };
            break match next {
                Event::Key(bytes) if !bytes.is_empty() => {
                    let at = bytes.as_ptr() as usize - base;
                    key = Some((at, at + bytes.len()));
                    kind::KEY
                }
                Event::KeyCode { code, down, modifiers } => {
                    u.keycode = KeyCode { code, down: down as u8, modifiers };
                    kind::KEYCODE
                }
                Event::Pointer { x, y, buttons } => {
                    u.pointer = Pointer { x, y, buttons };
                    kind::POINTER
                }
                Event::Wheel { x, y, clicks } => {
                    u.wheel = Wheel { x, y, clicks };
                    kind::WHEEL
                }
                Event::Focus(on) => {
                    u.on = on as c_int;
                    kind::FOCUS
                }
                Event::Close => kind::CLOSE,
                Event::Resize { width, height } => {
                    window.resize_asked = true;
                    u.resize = Size { width, height };
                    kind::RESIZE
                }
                Event::Redraw => kind::REDRAW,
                Event::Contrast(on) => {
                    u.on = on as c_int;
                    kind::CONTRAST
                }
                Event::Light(on) => {
                    u.on = on as c_int;
                    kind::LIGHT
                }
                Event::Reader(on) => {
                    u.on = on as c_int;
                    kind::READER
                }
                Event::Accent(rgb) => {
                    u.rgb = rgb;
                    kind::ACCENT
                }
                Event::ReduceMotion(on) => {
                    u.on = on as c_int;
                    kind::REDUCE_MOTION
                }
                // The pacer has it already (taaj::window's receive);
                // passed on for a program that counts its frames.
                Event::Shown { serial, outcome, time, refresh } => {
                    u.shown = Shown { serial, refresh_ns: refresh, time_low: time as u32, time_high: (time >> 32) as u32, outcome: outcome as u8 };
                    kind::SHOWN
                }
                // k229-compose-1: the answer to taaj_window_buffer.
                Event::Buffered(status) => {
                    u.on = c_int::from(status);
                    kind::BUFFERED
                }
                Event::Copy => {
                    window.copy_asked = true;
                    kind::COPY
                }
                Event::Cut => {
                    window.copy_asked = true;
                    kind::CUT
                }
                // Its memory is the window's (taaj::window's receive),
                // until taaj_window_clipboard_read or the next paste.
                Event::Paste(length) => {
                    window.paste = Some(length);
                    u.paste = Paste { length };
                    kind::PASTE
                }
                // The file, when picked, is the window's (taaj::window's
                // receive), until taaj_window_chosen_fd or the next
                // answer; the name is kept here with it.
                Event::Chosen { status, name } => match window.choice.answered(status as u8) {
                    // While a picked save is written, a pick is none of its
                    // (a display started again, a second answer): the
                    // save's pick, its kept file and whether it was taken
                    // stay, so a done(kept) after still keeps what was
                    // written (the final review); a failed, cancelled or
                    // refused answer then ends the save as before (Some,
                    // below: the program told, its done refused). The pick's own file,
                    // if any, is closed: never handed out. taaj::window's
                    // receive has already closed a save's file not taken
                    // yet (any answer replaces the one waiting): then the
                    // save has no file to give - its pick goes, and a
                    // done(kept) is refused (nothing was written to it).
                    None => {
                        if window.picked.is_some() && window.file.is_none() {
                            window.picked = None;
                        }
                        if let Some(handle) = window.window.chosen() {
                            let _ = taaj::close(handle);
                        }
                        kind::OTHER
                    }
                    Some(save) => {
                        let mut length = 0;
                        window.picked = None;
                        // A file kept by an EMFILE goes as taaj::window's
                        // own does: the next answer closes a pick not taken.
                        window.file = None;
                        window.taken = false;
                        if status == gui::chooser::Status::Picked {
                            // A plain name, at most NAME_MAX: the protocol's
                            // decode checked it.
                            let bytes = name.as_bytes();
                            length = bytes.len().min(CHOOSER_NAME_BYTES);
                            let mut kept = [0u8; CHOOSER_NAME_BYTES];
                            kept[..length].copy_from_slice(&bytes[..length]);
                            window.picked = Some((save, kept, length));
                        }
                        u.chosen = Chosen { status: status as u32, length: length as u32 };
                        kind::CHOSEN
                    }
                },
                // k233-popup-1: a popup's end, and where it went.
                Event::PopupDone(why) => {
                    u.on = c_int::from(why);
                    kind::POPUP_DONE
                }
                Event::Placed { x, y } => {
                    u.pointer = Pointer { x, y, buttons: 0 };
                    kind::PLACED
                }
                _ => kind::OTHER,
            };
        };
        if let Some((at, end)) = key {
            (window.key_at, window.key_end) = (at, end);
        } else {
            // SAFETY: `event` is writable, the caller's, and checked
            // not NULL above.
            unsafe { ptr::write(event, WindowEvent { kind, u }) };
            return 0;
        }
    }
    let piece = key_piece(window);
    // SAFETY: as above.
    unsafe { ptr::write(event, piece) };
    0
}

/// Whether `kind` names what taaj_window_clipboard_offer can offer: NULL
/// (None) or one of TEXT_KINDS.
pub const fn text_kind(kind: Option<&[u8]>) -> bool {
    let Some(kind) = kind else { return true };
    let mut k = 0;
    while k < TEXT_KINDS.len() {
        let known = TEXT_KINDS[k];
        if known.len() == kind.len() {
            let mut i = 0;
            while i < kind.len() && kind[i] == known[i] {
                i += 1;
            }
            if i == kind.len() {
                return true;
            }
        }
        k += 1;
    }
    false
}

/// # Safety
/// `window` is NULL or open; `kind` is NULL or ended with a 0; `data`
/// is NULL or has `size` bytes to read.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_clipboard_offer(window: *mut CWindow, kind: *const c_char, data: *const u8, size: usize) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    // SAFETY: NULL or ended with a 0, the caller's.
    let kind = (!kind.is_null()).then(|| unsafe { CStr::from_ptr(kind) }.to_bytes());
    if !text_kind(kind) || (data.is_null() && size > 0) || !window.copy_asked {
        return fail(EINVAL, -1);
    }
    let text: &[u8] = if size == 0 {
        &[]
    } else {
        // SAFETY: `size` bytes at `data`, not NULL (above), the caller's.
        unsafe { core::slice::from_raw_parts(data, size) }
    };
    let text = &text[..cut(text, CLIPBOARD_BYTES)];
    match window.window.copy(text) {
        Ok(()) => {
            window.copy_asked = false;
            text.len() as c_int
        }
        Err(error) => fail(system_errno(error), -1),
    }
}

/// # Safety
/// `window` is NULL or open; `out` is NULL or has room for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_clipboard_read(window: *mut CWindow, out: *mut u8, size: usize) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    if out.is_null() && size > 0 {
        return fail(EINVAL, -1);
    }
    let Some(length) = window.paste.take() else {
        return fail(ENOENT, -1);
    };
    let mut none = [0u8; 0];
    let out: &mut [u8] = if size == 0 {
        &mut none
    } else {
        // SAFETY: room for `size` bytes at `out`, not NULL (above), the
        // caller's.
        unsafe { core::slice::from_raw_parts_mut(out, size) }
    };
    // Its memory closed, whatever fits: nothing kept for a second read.
    window.window.pasted(length, out).len() as c_int
}

/// A C string's bytes, cut at a character's edge to `max`; NULL is "".
///
/// # Safety
/// `text` is NULL or a string ended with a 0.
unsafe fn c_bytes<'a>(text: *const c_char, max: usize) -> &'a [u8] {
    if text.is_null() {
        return b"";
    }
    // SAFETY: the caller's.
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    &bytes[..cut(bytes, max)]
}

/// # Safety
/// `window` is NULL or open; `title` and `name` are NULL or strings
/// ended with a 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_choose(window: *mut CWindow, save: c_int, title: *const c_char, name: *const c_char) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    let save = save != 0;
    // SAFETY: NULL or ended with a 0, the caller's. A title is cut, as a
    // window's is; a name never is - cut, it would be another name.
    let title = unsafe { c_bytes(title, CHOOSER_TITLE_BYTES) };
    let name: &[u8] = if name.is_null() {
        b""
    } else {
        // SAFETY: as above.
        unsafe { CStr::from_ptr(name) }.to_bytes()
    };
    let (Ok(title), Ok(name)) = (core::str::from_utf8(title), core::str::from_utf8(name)) else {
        return fail(EINVAL, -1);
    };
    // The display's own rule (protocol.rs's choose_valid): for a save a
    // plain name, for an open none - said here, not sent to be refused.
    let fits = if save { gui::chooser::plain_name(name) } else { name.is_empty() };
    if !fits {
        return fail(EINVAL, -1);
    }
    if !window.choice.ask(save) {
        return fail(EBUSY, -1);
    }
    if !window.window.choose(save, title, name) {
        // Checked above, so only the send failed: the display has gone.
        window.choice = Choice::Idle;
        return fail(EPIPE, -1);
    }
    0
}

/// # Safety
/// `window` is NULL or open; `name` is NULL or has room for `size` bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_chosen_fd(window: *mut CWindow, name: *mut c_char, size: usize) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    if name.is_null() && size > 0 {
        return fail(EINVAL, -1);
    }
    let Some((save, kept, length)) = window.picked else {
        return fail(ENOENT, -1);
    };
    // A descriptor free first, so that the file service is not asked
    // for nothing: the file stays the window's if not.
    if crate::descriptors::with(|state| state.free_slot().is_none()) {
        return fail(EMFILE, -1);
    }
    let file = match window.file.take() {
        // Kept by an EMFILE before: asked its kind already.
        Some(file) => file,
        None => {
            let Some(handle) = window.window.chosen() else {
                window.picked = None;
                return fail(ENOENT, -1);
            };
            // Its kind asked of the file service on its own channel -
            // with no lock held (descriptors.rs: nothing that waits under
            // the table's).
            match taaj::files::File::from_handle(handle) {
                Ok(file) => file,
                Err(_) => {
                    window.picked = None;
                    return fail(EIO, -1); // from_handle's File closed it
                }
            }
        }
    };
    let picked = &kept[..length];
    // Not a path: the file is in the chooser's namespace, not this
    // program's. descriptors.rs's `File::path` says what the mark means
    // (fstat numbers it apart from every path; fchdir, fdopendir refuse).
    let path = alloc::format!("{}{}", crate::descriptors::CHOSEN_PATH, core::str::from_utf8(picked).unwrap_or(""));
    let flags = if save { O_WRONLY } else { O_RDONLY };
    // The slot found and filled under one lock. The table looked at above
    // may have changed - another thread may have taken the last
    // descriptor meanwhile: then the file is kept (`file`), the pick with
    // it, for a call after a close - EMFILE keeps the file.
    let mut file = Some(file);
    let fd = crate::descriptors::with(|state| {
        let slot = state.free_slot()?;
        let file = file.take()?;
        state.table[slot] = Some(crate::descriptors::Open::File(crate::descriptors::shared(crate::descriptors::File::new(file, path, 0, flags))));
        // Close-on-exec (window.h): a program this one starts is not
        // handed the user's file unless this one says so (fcntl).
        state.set_cloexec(slot, true);
        Some(slot)
    });
    let Some(fd) = fd else {
        window.file = file;
        return fail(EMFILE, -1);
    };
    window.picked = None;
    window.taken = true;
    if size > 0 {
        // snprintf's way, at a character's edge (a plain name is UTF-8).
        let n = cut(picked, size - 1);
        // SAFETY: room for `size` bytes at `name`, not NULL (above); n <
        // size, and the 0 at n.
        unsafe {
            ptr::copy_nonoverlapping(picked.as_ptr(), name.cast::<u8>(), n);
            *name.add(n) = 0;
        }
    }
    fd as c_int
}

/// # Safety
/// `window` is NULL or open.
#[no_mangle]
pub unsafe extern "C" fn taaj_window_chosen_done(window: *mut CWindow, kept: c_int) -> c_int {
    // SAFETY: the caller's.
    let Some(window) = (unsafe { window.as_mut() }) else {
        return fail(EINVAL, -1);
    };
    if !window.choice.done() {
        return fail(EINVAL, -1);
    }
    // The save is over: a file not taken yet is let go with it - never
    // handed out by a taaj_window_chosen_fd after (the second review's
    // W2) - wherever it waits (libc's `file`, taaj::window's).
    window.picked = None;
    window.file = None;
    if let Some(handle) = window.window.chosen() {
        let _ = taaj::close(handle);
    }
    // Kept only when its file was given out: one never taken (not asked
    // for, refused EMFILE, or EIO) holds nothing the program wrote, and
    // keeping it would empty the file the user chose. Given up instead,
    // and said (the third review).
    let taken = core::mem::replace(&mut window.taken, false);
    window.window.done(kept != 0 && taken);
    if kept != 0 && !taken {
        return fail(EINVAL, -1);
    }
    0
}

// Checked at every build, for every target: libc's crate builds only
// for TheTaaJ, so tests here could not run on the host.

// The layout taaj/window.h gives C.
const _: () = {
    use core::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Key>() == 36);
    assert!(size_of::<KeyCode>() == 4);
    assert!(size_of::<Pointer>() == 12);
    assert!(size_of::<Wheel>() == 12);
    assert!(size_of::<Payload>() == 36);
    assert!(align_of::<Payload>() == 4);
    assert!(offset_of!(WindowEvent, u) == 4);
    assert!(size_of::<WindowEvent>() == 40);
    assert!(size_of::<WindowFormat>() == 6);
    // window-frames-1's answer fits the union as it was: no layout moved.
    assert!(size_of::<Shown>() == 20);
    assert!(align_of::<Shown>() == 4);
    assert!(size_of::<FrameStats>() == 48);
    // clipboard-libc-1's paste fits the union as it was too.
    assert!(size_of::<Paste>() == 4);
    // k275-chooser-1's answer fits the union as it was too.
    assert!(size_of::<Chosen>() == 8);
    assert!(CLIPBOARD_BYTES <= c_int::MAX as usize, "an offer's or a read's count is an int");
    assert!(CLIPBOARD_BYTES as u64 <= abi::MEMORY_COPY_MAX, "a paste is read whole in one MEMORY_READ");
    assert!(KEY_MAX >= 4, "a piece must hold any one character");
};

/// `count` ASCII bytes, then U+1F600 (4 bytes: f0 9f 98 80), then more
/// ASCII, 40 bytes in all.
const fn with_face(count: usize) -> [u8; 40] {
    let mut bytes = [b'a'; 40];
    let face = [0xf0, 0x9f, 0x98, 0x80];
    let mut i = 0;
    while i < 4 {
        bytes[count + i] = face[i];
        i += 1;
    }
    bytes
}

// The title cut (MaK-WSL's 364): a 4-byte character across byte 32 is
// left out whole, wherever it stands; one ending at 32 is kept.
const _: () = {
    assert!(cut(&with_face(28), 32) == 32);
    assert!(cut(&with_face(29), 32) == 29);
    assert!(cut(&with_face(30), 32) == 30);
    assert!(cut(&with_face(31), 32) == 31);
    assert!(cut(&with_face(32), 32) == 32);
    // a (1), é (2), € (3).
    let s = b"a\xc3\xa9\xe2\x82\xac";
    assert!(cut(s, 6) == 6);
    assert!(cut(s, 5) == 3);
    assert!(cut(s, 4) == 3);
    assert!(cut(s, 3) == 3);
    assert!(cut(s, 2) == 1);
    assert!(cut(s, 0) == 0);
    assert!(cut(b"", 32) == 0);
    // Not UTF-8: cut where asked.
    assert!(cut(&[0x80; 40], 32) == 32);
    assert!(cut(&[0xff; 40], 32) == 32);
};

// What an offer takes as its kind (clipboard-libc-1): NULL, or plain
// text named as the header names it - not another type, not a prefix.
const _: () = {
    assert!(text_kind(None));
    assert!(text_kind(Some(b"text/plain;charset=utf-8")));
    assert!(text_kind(Some(b"text/plain")));
    assert!(!text_kind(Some(b"")));
    assert!(!text_kind(Some(b"text/plai")));
    assert!(!text_kind(Some(b"text/plainx")));
    assert!(!text_kind(Some(b"text/html")));
    assert!(!text_kind(Some(b"image/png")));
    // A big offer is cut to the clipboard at a character's edge: a
    // 2-byte character across the end left out whole.
    assert!(cut(&[b'a'; CLIPBOARD_BYTES + 1], CLIPBOARD_BYTES) == CLIPBOARD_BYTES);
};
