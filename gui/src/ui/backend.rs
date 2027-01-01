//! Where libtaajui's windows are (k275-capi-1): on TheTaaJ, libc's
//! taaj/window.h (the program links libc.a after libtaajui.a, and these
//! names are found there); on the host, windows in memory, which the
//! tests fill with events and read the pixels of.
//!
//! Why libc's windows and not the window protocol spoken here: libc
//! already speaks it (`taaj::window`), and holds the program's channels
//! and the one copy of the taaj runtime. libtaajui carries its own Rust
//! runtime, made private to it (the Makefile's TAAJUI_PRIVATE), and so
//! must not keep any of the program's system state of its own - it
//! asks libc, by C names, for everything (windows, memory, the clock).

use alloc::string::String;
use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use super::Error;

/// What a wait on a window found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wait {
    Ready,
    Timeout,
    /// The display has gone (the window with it).
    Gone,
}

/// A window's event, as libc gives it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RawEvent {
    /// What a terminal sends for the keys ("a", "\r", "\x1b[A").
    Key(Vec<u8>),
    KeyCode { code: u16, down: bool, modifiers: u8 },
    Pointer { x: i32, y: i32, buttons: u8 },
    Wheel { x: i32, y: i32, clicks: i8 },
    Focus(bool),
    Close,
    Resize { width: u32, height: u32 },
    Redraw,
    Contrast(bool),
    Light(bool),
    /// The accent colour, 0xRRGGBB (look-1, TAAJ_WINDOW_ACCENT).
    Accent(u32),
    /// Reduce motion on or off (widgets-1).
    ReduceMotion(bool),
    /// Ctrl+Shift+C (k275-capi-2): the display asks for what is
    /// selected - answered with `Backend::offer`, once, or not at all.
    Copy,
    /// Ctrl+Shift+X: as Copy, and what was offered is taken out.
    Cut,
    /// Ctrl+Shift+V, or text dropped on the window: the text, read from
    /// libc at once (its memory is freed by the read; a paste is read
    /// once), at most CLIPBOARD_MAX bytes.
    Paste(Vec<u8>),
    /// The file chooser's answer (k275-chooser-1): its status
    /// (`chooser::Status`'s byte, as taaj/window.h's TAAJ_WINDOW_PICKED...),
    /// and for a pick the file as a descriptor of libc's - taken from libc
    /// at once - and its name. A pick whose file libc could not give is
    /// FAILED, with no descriptor (-1).
    Chosen { status: u8, fd: i32, name: String },
    /// A popup of this library's (widgets-1: a drop-down's list, a
    /// tooltip) ended by the display (TAAJ_WINDOW_POPUP_DONE): why.
    PopupDone(u8),
    /// Something this library does not use (the reader, frames' answers).
    Other,
    Gone,
}

#[cfg(target_os = "none")]
pub use self::libc_windows::Backend;
#[cfg(not(target_os = "none"))]
pub use self::memory::Backend;

#[cfg(target_os = "none")]
mod libc_windows {
    use super::*;
    use core::ffi::{c_char, c_int, c_void};

    const KEY_MAX: usize = 32;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Key {
        bytes: [u8; KEY_MAX],
        length: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeyCode {
        code: u16,
        down: u8,
        modifiers: u8,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Pointer {
        x: i32,
        y: i32,
        buttons: u8,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Wheel {
        x: i32,
        y: i32,
        clicks: i8,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        width: u32,
        height: u32,
    }
    /// u.paste (clipboard-libc-1).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Paste {
        length: u32,
    }
    /// u.chosen (k275-chooser-1).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Chosen {
        status: u32,
        length: u32,
    }
    /// struct taaj_window_event's union (libc/include/taaj/window.h).
    #[repr(C)]
    #[derive(Clone, Copy)]
    union Payload {
        key: Key,
        keycode: KeyCode,
        pointer: Pointer,
        wheel: Wheel,
        resize: Size,
        on: c_int,
        paste: Paste,
        chosen: Chosen,
        rgb: u32,
    }
    #[repr(C)]
    struct WindowEvent {
        kind: c_int,
        u: Payload,
    }
    #[repr(C)]
    #[derive(Default)]
    struct WindowFormat {
        red_size: u8,
        red_shift: u8,
        green_size: u8,
        green_shift: u8,
        blue_size: u8,
        blue_shift: u8,
    }
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanoseconds: i64,
    }
    // The header's sizes: a change to libc's layout is a build error here.
    const _: () = assert!(core::mem::size_of::<WindowEvent>() == 40);
    const _: () = assert!(core::mem::offset_of!(WindowEvent, u) == 4);

    const CLOCK_MONOTONIC: c_int = 1;
    /// TAAJ_WINDOW_COPY, _CUT, _PASTE (clipboard-libc-1: after SHOWN, 12).
    const KIND_COPY: c_int = 13;
    const KIND_CUT: c_int = 14;
    const KIND_PASTE: c_int = 15;
    /// TAAJ_WINDOW_CHOSEN (k275-chooser-1: 17 - 16 is BUFFERED's).
    const KIND_CHOSEN: c_int = 17;
    /// TAAJ_WINDOW_ACCENT (look-1: 20, after PLACED's 19).
    const KIND_ACCENT: c_int = 20;
    /// TAAJ_WINDOW_REDUCE_MOTION (widgets-1: 21, after ACCENT's 20).
    const KIND_REDUCE_MOTION: c_int = 21;
    /// TAAJ_WINDOW_POPUP_DONE (k233-popup-1).
    const KIND_POPUP_DONE: c_int = 18;
    /// poll's POLLIN, and its struct pollfd.
    const POLLIN: i16 = 1;
    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }
    /// errno's EBUSY and EINVAL, as taaj_window_choose says them.
    const EBUSY: c_int = 16;
    const EINVAL: c_int = 22;
    /// TAAJ_WINDOW_CLIPBOARD_MAX: a paste's length is never more (libc
    /// says so); a bigger one is read only this far.
    const CLIPBOARD_MAX: usize = crate::protocol::CLIPBOARD_MAX as usize;

    extern "C" {
        fn taaj_window_open(title: *const c_char, width: u32, height: u32) -> *mut c_void;
        fn taaj_window_popup(parent: *mut c_void, kind: c_int, edge: c_int, x: i32, y: i32, anchor_width: u32, anchor_height: u32, width: u32, height: u32, title: *const c_char) -> *mut c_void;
        fn taaj_window_fd(window: *mut c_void) -> c_int;
        fn taaj_window_motion(window: *mut c_void, on: c_int);
        fn poll(fds: *mut PollFd, count: core::ffi::c_ulong, timeout: c_int) -> c_int;
        fn taaj_window_close(window: *mut c_void);
        fn taaj_window_pixels(window: *mut c_void, width: *mut u32, height: *mut u32, stride: *mut usize) -> *mut u32;
        fn taaj_window_format(window: *const c_void, format: *mut WindowFormat);
        fn taaj_window_damage(window: *mut c_void, x: i32, y: i32, width: u32, height: u32);
        fn taaj_window_resize(window: *mut c_void, width: u32, height: u32) -> c_int;
        fn taaj_window_set_title(window: *mut c_void, title: *const c_char);
        fn taaj_window_wait(window: *mut c_void, timeout_ms: c_int) -> c_int;
        fn taaj_window_event(window: *mut c_void, event: *mut WindowEvent) -> c_int;
        fn taaj_window_clipboard_offer(window: *mut c_void, kind: *const c_char, data: *const c_void, size: usize) -> c_int;
        fn taaj_window_clipboard_read(window: *mut c_void, out: *mut c_void, size: usize) -> c_int;
        fn taaj_window_choose(window: *mut c_void, save: c_int, title: *const c_char, name: *const c_char) -> c_int;
        fn taaj_window_chosen_fd(window: *mut c_void, name: *mut c_char, size: usize) -> c_int;
        fn taaj_window_chosen_done(window: *mut c_void, kept: c_int) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn __errno_location() -> *mut c_int;
        fn clock_gettime(clock: c_int, time: *mut Timespec) -> c_int;
    }

    /// The windows open, by place: libc's handles.
    pub struct Backend {
        windows: Vec<*mut c_void>,
    }

    impl Default for Backend {
        fn default() -> Backend {
            Backend::new()
        }
    }

    /// `text` with a 0 after it, for C (a 0 inside ends it early, as C
    /// would read it).
    fn c_string(text: &str) -> Vec<u8> {
        let mut bytes: Vec<u8> = text.bytes().take_while(|&b| b != 0).collect();
        bytes.push(0);
        bytes
    }

    impl Backend {
        pub fn new() -> Backend {
            Backend { windows: Vec::new() }
        }

        fn window(&self, id: usize) -> *mut c_void {
            self.windows.get(id).copied().unwrap_or(core::ptr::null_mut())
        }

        pub fn open(&mut self, title: &str, width: u32, height: u32) -> Option<usize> {
            let title = c_string(title);
            // Safety: a string ended by 0; libc checks the sizes.
            let window = unsafe { taaj_window_open(title.as_ptr().cast(), width, height) };
            if window.is_null() {
                return None;
            }
            if let Some(place) = self.windows.iter().position(|w| w.is_null()) {
                self.windows[place] = window;
                return Some(place);
            }
            self.windows.push(window);
            Some(self.windows.len() - 1)
        }

        /// A popup of window `parent` (widgets-1; libc's taaj_window_popup):
        /// `kind` TAAJ_POPUP_MENU or _TOOLTIP, below the anchor (x, y,
        /// width, height) of the parent's, `size` big. None if refused.
        pub fn popup(&mut self, parent: usize, kind: i32, anchor: Rect, size: (u32, u32)) -> Option<usize> {
            let parent = self.window(parent);
            if parent.is_null() {
                return None;
            }
            // Safety: a handle of ours, a title ended by 0; libc checks the rest.
            let window = unsafe { taaj_window_popup(parent, kind, 0, anchor.x, anchor.y, anchor.width, anchor.height, size.0, size.1, c"popup".as_ptr()) };
            if window.is_null() {
                return None;
            }
            if let Some(place) = self.windows.iter().position(|w| w.is_null()) {
                self.windows[place] = window;
                return Some(place);
            }
            self.windows.push(window);
            Some(self.windows.len() - 1)
        }

        /// Every move of the pointer told (the window has tooltips), or
        /// only those with a button held.
        pub fn motion(&mut self, id: usize, on: bool) {
            // Safety: a handle of ours (or NULL, which libc refuses).
            unsafe { taaj_window_motion(self.window(id), c_int::from(on)) };
        }

        /// The first of `ids` with an event, waiting at most `timeout_ms`
        /// (-1: as long as it takes) for one: poll on libc's descriptors,
        /// so that a window and its popups are waited on together.
        pub fn wait_any(&mut self, ids: &[usize], timeout_ms: i32) -> Option<usize> {
            // A long key's later pieces are in libc already: no descriptor
            // says them.
            for &id in ids {
                if self.wait(id, 0) != Wait::Timeout {
                    return Some(id);
                }
            }
            if timeout_ms == 0 {
                return None;
            }
            let mut fds: [PollFd; 24] = core::array::from_fn(|_| PollFd { fd: -1, events: POLLIN, revents: 0 });
            for (slot, &id) in fds.iter_mut().zip(ids) {
                let window = self.window(id);
                // Safety: a handle of ours (NULL: libc says -1, skipped).
                slot.fd = if window.is_null() { -1 } else { unsafe { taaj_window_fd(window) } };
            }
            let count = ids.len().min(fds.len());
            // Safety: `count` pollfds of ours.
            let ready = unsafe { poll(fds.as_mut_ptr(), count as core::ffi::c_ulong, timeout_ms) };
            if ready <= 0 {
                return None;
            }
            fds[..count].iter().zip(ids).find(|(fd, _)| fd.revents != 0).map(|(_, &id)| id)
        }

        pub fn close(&mut self, id: usize) {
            if let Some(window) = self.windows.get_mut(id) {
                // Safety: libc's handle, closed once (then NULL here, and
                // libc does nothing with a NULL).
                unsafe { taaj_window_close(*window) };
                *window = core::ptr::null_mut();
            }
        }

        pub fn format(&self, id: usize) -> Format {
            let mut f = WindowFormat::default();
            // Safety: a handle of ours (or NULL, which libc refuses).
            unsafe { taaj_window_format(self.window(id), &mut f) };
            if f.red_size == 0 && f.green_size == 0 && f.blue_size == 0 {
                return Format::XRGB8888;
            }
            Format { red_size: f.red_size, red_shift: f.red_shift, green_size: f.green_size, green_shift: f.green_shift, blue_size: f.blue_size, blue_shift: f.blue_shift }
        }

        pub fn surface(&mut self, id: usize) -> Option<Surface<'_>> {
            let window = self.window(id);
            if window.is_null() {
                return None;
            }
            let (mut width, mut height, mut stride) = (0u32, 0u32, 0usize);
            // Safety: libc gives the pixels' address and their shape,
            // valid until the next resize or close - neither of which
            // happens while the surface (borrowing self) lives.
            let pixels = unsafe { taaj_window_pixels(window, &mut width, &mut height, &mut stride) };
            if pixels.is_null() || width == 0 || height == 0 || stride < width as usize {
                return None;
            }
            let length = (height as usize - 1).checked_mul(stride)?.checked_add(width as usize)?;
            // Safety: as above - `length` pixels from `pixels` are the window's.
            let pixels = unsafe { core::slice::from_raw_parts_mut(pixels, length) };
            Surface::new(pixels, width, height, stride)
        }

        pub fn damage(&mut self, id: usize, rect: Rect) {
            // Safety: a handle of ours; libc clips.
            unsafe { taaj_window_damage(self.window(id), rect.x, rect.y, rect.width, rect.height) };
        }

        pub fn resize(&mut self, id: usize, width: u32, height: u32) -> bool {
            // Safety: a handle of ours.
            unsafe { taaj_window_resize(self.window(id), width, height) == 0 }
        }

        pub fn set_title(&mut self, id: usize, title: &str) {
            let title = c_string(title);
            // Safety: a handle of ours, a string ended by 0.
            unsafe { taaj_window_set_title(self.window(id), title.as_ptr().cast()) };
        }

        pub fn wait(&mut self, id: usize, timeout_ms: i32) -> Wait {
            let window = self.window(id);
            if window.is_null() {
                return Wait::Gone;
            }
            // Safety: a handle of ours.
            match unsafe { taaj_window_wait(window, timeout_ms) } {
                1 => Wait::Ready,
                0 => Wait::Timeout,
                _ => Wait::Gone,
            }
        }

        pub fn event(&mut self, id: usize) -> RawEvent {
            let window = self.window(id);
            if window.is_null() {
                return RawEvent::Gone;
            }
            let mut event = WindowEvent { kind: 0, u: Payload { on: 0 } };
            // Safety: a handle of ours; libc fills every byte of `u`.
            if unsafe { taaj_window_event(window, &mut event) } != 0 {
                return RawEvent::Gone;
            }
            // Safety: each arm reads the member `kind` says libc wrote.
            unsafe {
                match event.kind {
                    1 => {
                        let key = event.u.key;
                        let length = (key.length as usize).min(KEY_MAX);
                        RawEvent::Key(key.bytes[..length].to_vec())
                    }
                    2 => RawEvent::KeyCode { code: event.u.keycode.code, down: event.u.keycode.down != 0, modifiers: event.u.keycode.modifiers },
                    3 => RawEvent::Pointer { x: event.u.pointer.x, y: event.u.pointer.y, buttons: event.u.pointer.buttons },
                    4 => RawEvent::Wheel { x: event.u.wheel.x, y: event.u.wheel.y, clicks: event.u.wheel.clicks },
                    5 => RawEvent::Focus(event.u.on != 0),
                    6 => RawEvent::Close,
                    7 => RawEvent::Resize { width: event.u.resize.width, height: event.u.resize.height },
                    8 => RawEvent::Redraw,
                    9 => RawEvent::Contrast(event.u.on != 0),
                    10 => RawEvent::Light(event.u.on != 0),
                    KIND_ACCENT => RawEvent::Accent(event.u.rgb),
                    KIND_REDUCE_MOTION => RawEvent::ReduceMotion(event.u.on != 0),
                    KIND_POPUP_DONE => RawEvent::PopupDone(u8::try_from(event.u.on).unwrap_or(0)),
                    KIND_COPY => RawEvent::Copy,
                    KIND_CUT => RawEvent::Cut,
                    KIND_PASTE => {
                        let length = (event.u.paste.length as usize).min(CLIPBOARD_MAX);
                        let mut text = alloc::vec![0u8; length];
                        // Safety: a handle of ours and `length` bytes to fill.
                        let read = taaj_window_clipboard_read(window, text.as_mut_ptr().cast(), length);
                        // Unreadable (libc says ENOENT or EIO): an empty
                        // paste, as Rust's Window::pasted gives.
                        text.truncate(usize::try_from(read).unwrap_or(0));
                        RawEvent::Paste(text)
                    }
                    KIND_CHOSEN => {
                        let status = u8::try_from(event.u.chosen.status).unwrap_or(FAILED);
                        if status != PICKED {
                            return RawEvent::Chosen { status, fd: -1, name: String::new() };
                        }
                        // The file into libc's descriptor table now, with
                        // its name: a later event would close it.
                        let mut name = [0u8; NAME_MAX + 1];
                        // Safety: a handle of ours, and room for the name
                        // and its 0.
                        let fd = taaj_window_chosen_fd(window, name.as_mut_ptr().cast(), name.len());
                        if fd < 0 {
                            // A save's choice stays open in libc until
                            // its done: given up here, as the program is
                            // told FAILED and will never say it (for an
                            // open libc refuses the done, harmlessly).
                            taaj_window_chosen_done(window, 0);
                            return RawEvent::Chosen { status: FAILED, fd: -1, name: String::new() };
                        }
                        let length = name.iter().position(|&b| b == 0).unwrap_or(NAME_MAX);
                        RawEvent::Chosen { status, fd, name: String::from_utf8_lossy(&name[..length]).into_owned() }
                    }
                    _ => RawEvent::Other,
                }
            }
        }

        /// What is selected, to the display, answering the last Copy or
        /// Cut: the bytes it took (cut at a character's edge to
        /// CLIPBOARD_MAX by libc), or None if it did not.
        pub fn offer(&mut self, id: usize, text: &[u8]) -> Option<usize> {
            let window = self.window(id);
            if window.is_null() {
                return None;
            }
            // Safety: a handle of ours, `text.len()` bytes; NULL kind is
            // plain text. libc copies them before it returns.
            let offered = unsafe { taaj_window_clipboard_offer(window, core::ptr::null(), text.as_ptr().cast(), text.len()) };
            usize::try_from(offered).ok()
        }

        /// Asks the chooser (libc checks the name as the display would).
        pub fn choose(&mut self, id: usize, save: bool, title: &str, name: &str) -> Result<(), Error> {
            let window = self.window(id);
            if window.is_null() {
                return Err(Error::NoWindow);
            }
            let (title, name) = (c_string(title), c_string(name));
            // Safety: a handle of ours, strings ended by 0.
            if unsafe { taaj_window_choose(window, c_int::from(save), title.as_ptr().cast(), name.as_ptr().cast()) } == 0 {
                return Ok(());
            }
            // Safety: libc's errno, this thread's.
            Err(match unsafe { *__errno_location() } {
                EBUSY => Error::Busy,
                EINVAL => Error::Invalid,
                _ => Error::NoWindow,
            })
        }

        /// A picked save written (`kept`) or given up.
        pub fn chosen_done(&mut self, id: usize, kept: bool) -> bool {
            // Safety: a handle of ours (or NULL, which libc refuses).
            unsafe { taaj_window_chosen_done(self.window(id), c_int::from(kept)) == 0 }
        }

        /// A descriptor nobody will be given (an answer nothing waits for).
        pub fn close_fd(&mut self, fd: i32) {
            // Safety: a descriptor libc gave this library, closed once.
            unsafe { close(fd) };
        }

        pub fn now_ms(&self) -> u64 {
            let mut time = Timespec { seconds: 0, nanoseconds: 0 };
            // Safety: a timespec to fill.
            if unsafe { clock_gettime(CLOCK_MONOTONIC, &mut time) } != 0 {
                return 0;
            }
            (time.seconds.max(0) as u64).saturating_mul(1000).saturating_add(time.nanoseconds.max(0) as u64 / 1_000_000)
        }
    }
}

#[cfg(not(target_os = "none"))]
pub mod memory {
    //! Windows in memory, for the host's tests: events queued by the
    //! test, pixels read back, a clock the test moves.
    use super::*;
    use alloc::collections::VecDeque;
    use alloc::string::String;
    use alloc::vec;

    pub struct Window {
        pub title: String,
        pub width: u32,
        pub height: u32,
        pub pixels: Vec<u32>,
        pub events: VecDeque<RawEvent>,
        pub damaged: usize,
        pub open: bool,
        /// The display has gone: every wait says so.
        pub gone: bool,
        /// A popup (widgets-1): (parent, kind, anchor).
        pub popup: Option<(usize, i32, Rect)>,
    }

    #[derive(Default)]
    pub struct Backend {
        pub windows: Vec<Window>,
        pub now: u64,
        /// The display refuses windows (no "windows" in the manifest).
        pub refuse: bool,
        /// Waits that ran out, for the tests' sake.
        pub timeouts: usize,
        /// What each window offered the clipboard, in order.
        pub offers: Vec<(usize, Vec<u8>)>,
        /// The display takes no offer (it has gone).
        pub refuse_offers: bool,
        /// What each window asked the chooser: (window, save, title, name).
        pub choices: Vec<(usize, bool, String, String)>,
        /// The answer the next ask gets instead of being sent (the
        /// display gone: NoWindow; libc's own one-at-a-time: Busy).
        pub refuse_choose: Option<Error>,
        /// What each window said of its save: (window, kept).
        pub dones: Vec<(usize, bool)>,
        /// Descriptors this library closed itself.
        pub closed: Vec<i32>,
        /// The display refuses popups (the window without the focus).
        pub refuse_popups: bool,
        /// Each window's hover reports asked on or off, in order.
        pub motions: Vec<(usize, bool)>,
    }

    impl Backend {
        pub fn new() -> Backend {
            Backend::default()
        }

        pub fn open(&mut self, title: &str, width: u32, height: u32) -> Option<usize> {
            if self.refuse {
                return None;
            }
            self.windows.push(Window { title: String::from(title), width, height, pixels: vec![0; width as usize * height as usize], events: VecDeque::new(), damaged: 0, open: true, gone: false, popup: None });
            Some(self.windows.len() - 1)
        }

        pub fn popup(&mut self, parent: usize, kind: i32, anchor: Rect, size: (u32, u32)) -> Option<usize> {
            if self.refuse_popups || !self.windows.get(parent).is_some_and(|w| w.open) {
                return None;
            }
            let (width, height) = size;
            self.windows.push(Window { title: String::from("popup"), width, height, pixels: vec![0; width as usize * height as usize], events: VecDeque::new(), damaged: 0, open: true, gone: false, popup: Some((parent, kind, anchor)) });
            Some(self.windows.len() - 1)
        }

        pub fn motion(&mut self, id: usize, on: bool) {
            self.motions.push((id, on));
        }

        /// The first of `ids` with an event queued; else the clock moves
        /// on by the time asked, as `wait`.
        pub fn wait_any(&mut self, ids: &[usize], timeout_ms: i32) -> Option<usize> {
            if let Some(&id) = ids.iter().find(|&&id| self.windows.get(id).is_some_and(|w| w.open && (w.gone || !w.events.is_empty()))) {
                return Some(id);
            }
            if timeout_ms > 0 {
                self.now += timeout_ms as u64;
            }
            self.timeouts += 1;
            None
        }

        pub fn close(&mut self, id: usize) {
            if let Some(window) = self.windows.get_mut(id) {
                window.open = false;
            }
        }

        pub fn format(&self, _id: usize) -> Format {
            Format::XRGB8888
        }

        pub fn surface(&mut self, id: usize) -> Option<Surface<'_>> {
            let window = self.windows.get_mut(id).filter(|w| w.open)?;
            Surface::new(&mut window.pixels, window.width, window.height, window.width as usize)
        }

        pub fn damage(&mut self, id: usize, _rect: Rect) {
            if let Some(window) = self.windows.get_mut(id) {
                window.damaged += 1;
            }
        }

        pub fn resize(&mut self, id: usize, width: u32, height: u32) -> bool {
            let Some(window) = self.windows.get_mut(id).filter(|w| w.open) else { return false };
            window.width = width;
            window.height = height;
            window.pixels = vec![0; width as usize * height as usize];
            true
        }

        pub fn set_title(&mut self, id: usize, title: &str) {
            if let Some(window) = self.windows.get_mut(id) {
                window.title = String::from(title);
            }
        }

        /// Ready if an event is queued; else the clock moves on by the
        /// time asked (none for "as long as it takes": the test is over).
        pub fn wait(&mut self, id: usize, timeout_ms: i32) -> Wait {
            let Some(window) = self.windows.get(id).filter(|w| w.open) else { return Wait::Gone };
            if window.gone {
                return Wait::Gone;
            }
            if !window.events.is_empty() {
                return Wait::Ready;
            }
            if timeout_ms > 0 {
                self.now += timeout_ms as u64;
            }
            self.timeouts += 1;
            Wait::Timeout
        }

        pub fn event(&mut self, id: usize) -> RawEvent {
            self.windows.get_mut(id).and_then(|w| w.events.pop_front()).unwrap_or(RawEvent::Gone)
        }

        pub fn now_ms(&self) -> u64 {
            self.now
        }

        /// As libc: cut at a character's edge to CLIPBOARD_MAX.
        pub fn offer(&mut self, id: usize, text: &[u8]) -> Option<usize> {
            if self.refuse_offers || !self.windows.get(id).is_some_and(|w| w.open) {
                return None;
            }
            let mut length = text.len().min(CLIPBOARD_MAX);
            while length < text.len() && length > 0 && text[length] & 0xC0 == 0x80 {
                length -= 1;
            }
            self.offers.push((id, text[..length].to_vec()));
            Some(length)
        }
    }

    impl Backend {
        /// As libc: the name checked as the display would (a plain one for
        /// a save, none for an open), the title cut to TITLE_MAX.
        pub fn choose(&mut self, id: usize, save: bool, title: &str, name: &str) -> Result<(), Error> {
            if !self.windows.get(id).is_some_and(|w| w.open) {
                return Err(Error::NoWindow);
            }
            let fits = if save { crate::chooser::plain_name(name) } else { name.is_empty() };
            if !fits {
                return Err(Error::Invalid);
            }
            if let Some(error) = self.refuse_choose {
                return Err(error);
            }
            let mut end = title.len().min(crate::chooser::TITLE_MAX);
            while !title.is_char_boundary(end) {
                end -= 1;
            }
            self.choices.push((id, save, String::from(&title[..end]), String::from(name)));
            Ok(())
        }

        pub fn chosen_done(&mut self, id: usize, kept: bool) -> bool {
            if !self.windows.get(id).is_some_and(|w| w.open) {
                return false;
            }
            self.dones.push((id, kept));
            true
        }

        pub fn close_fd(&mut self, fd: i32) {
            self.closed.push(fd);
        }
    }

    /// gui::protocol::CLIPBOARD_MAX, as libc's TAAJ_WINDOW_CLIPBOARD_MAX.
    pub const CLIPBOARD_MAX: usize = crate::protocol::CLIPBOARD_MAX as usize;
}

/// `chooser::Status`'s bytes (taaj/window.h's TAAJ_WINDOW_PICKED...,
/// taaj/ui.h's TAAJ_UI_CHOSEN_*).
pub const PICKED: u8 = crate::chooser::Status::Picked as u8;
pub const CANCELLED: u8 = crate::chooser::Status::Cancelled as u8;
pub const FAILED: u8 = crate::chooser::Status::Failed as u8;
pub const REFUSED: u8 = crate::chooser::Status::Refused as u8;
/// The longest name a pick has (TAAJ_WINDOW_CHOOSER_NAME_MAX).
pub const NAME_MAX: usize = crate::chooser::NAME_MAX;
