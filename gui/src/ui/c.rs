//! libtaajui's C names (k275-capi-1): libc/include/taaj/ui.h says what
//! each does. Every one checks what it is given before anything else - a
//! NULL, a handle stale or of another kind, an index, a size - and
//! answers with an error code, never a crash. None panics on purpose:
//! the work they call indexes nothing it has not checked, and does its
//! arithmetic saturating or in a wider type. (A Rust panic cannot cross
//! into C: libtaajui is built with panic = "abort", and its panic
//! handler ends the program, saying so - `taajui/src/lib.rs`.)
//!
//! Handlers are called by `run_calls`, after `with` has let the state
//! go: so a handler may call any of these.

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};
use core::sync::atomic::{AtomicI32, Ordering};

use super::*;

/// taaj_ui_last_error's answer.
static LAST_ERROR: AtomicI32 = AtomicI32::new(0);

fn failed<T>(error: Error) -> *mut T {
    LAST_ERROR.store(error.code(), Ordering::Relaxed);
    core::ptr::null_mut()
}

/// 0, or the error's code.
fn code(result: Result<(), Error>) -> c_int {
    match result {
        Ok(()) => 0,
        Err(error) => error.code(),
    }
}

/// A count or id, or the error's code.
fn number(result: Result<i32, Error>) -> c_int {
    match result {
        Ok(n) => n,
        Err(error) => error.code(),
    }
}

/// A handle from C: NULL is Invalid; anything else is looked up (and is
/// Stale if it is not one of ours).
fn handle(pointer: *mut c_void) -> Result<Handle, Error> {
    if pointer.is_null() {
        return Err(Error::Invalid);
    }
    Ok(Handle(pointer as usize as u64))
}

fn app_of(pointer: *mut c_void) -> Result<u64, Error> {
    if pointer.is_null() {
        return Err(Error::Invalid);
    }
    Ok(pointer as usize as u64)
}

/// A string from C: at most `max` bytes before its 0 (Range if none is
/// found by then - no reading on past it), a broken byte as U+FFFD.
///
/// # Safety
/// `text` is NULL or a string ended by 0, or at least `max + 1`
/// readable bytes.
unsafe fn string(text: *const c_char, max: usize) -> Result<String, Error> {
    if text.is_null() {
        return Err(Error::Invalid);
    }
    let mut length = 0;
    // Safety: read one byte at a time, stopping at the 0 or at max.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
        if length > max {
            return Err(Error::Range);
        }
    }
    // Safety: `length` bytes were just read.
    let bytes = unsafe { core::slice::from_raw_parts(text.cast::<u8>(), length) };
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// `text` into C's buffer, snprintf's way: its whole length returned,
/// at most `size - 1` bytes and a 0 written, cut at a character's edge.
///
/// # Safety
/// `buffer` is NULL (with size 0) or `size` writable bytes.
unsafe fn copy_out(text: &str, buffer: *mut c_char, size: usize) -> Result<i32, Error> {
    let length = i32::try_from(text.len()).map_err(|_| Error::Range)?;
    if size == 0 {
        return Ok(length);
    }
    if buffer.is_null() {
        return Err(Error::Invalid);
    }
    let mut room = text.len().min(size - 1);
    while !text.is_char_boundary(room) {
        room -= 1;
    }
    // Safety: room < size bytes, and the 0 at `room`, all within `size`.
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), buffer.cast::<u8>(), room);
        *buffer.add(room) = 0;
    }
    Ok(length)
}

/// A widget made in the app.
fn make(app: *mut c_void, kind: impl FnOnce() -> Result<Kind, Error>) -> *mut c_void {
    let made = app_of(app).and_then(|app| with_app(app, |state| state.make(kind()?)));
    match made {
        Ok(handle) => to_c(handle),
        Err(error) => failed(error),
    }
}

/// `f` with the widget's object, as `Kind` says.
fn on_widget<R>(widget: *mut c_void, f: impl FnOnce(&mut State, Handle) -> Result<R, Error>) -> Result<R, Error> {
    let handle = handle(widget)?;
    with(|state| {
        state.object(handle)?;
        f(state, handle)
    })
}

/// `f` with the widget's kind, if the call is for it (`pick`); the
/// window drawn again after.
fn on_kind<R>(widget: *mut c_void, f: impl FnOnce(&mut Kind) -> Result<R, Error>) -> Result<R, Error> {
    on_widget(widget, |state, handle| {
        let result = f(&mut state.object_mut(handle)?.kind)?;
        state.touch(handle);
        Ok(result)
    })
}

/// An index from C, within `count`.
fn index(index: c_int, count: usize) -> Result<usize, Error> {
    usize::try_from(index).ok().filter(|&i| i < count).ok_or(Error::Range)
}

// ---- the library --------------------------------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_version() -> u32 {
    (u32::from(VERSION.0) << 16) | u32::from(VERSION.1)
}

#[no_mangle]
pub extern "C" fn taaj_ui_last_error() -> c_int {
    LAST_ERROR.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn taaj_ui_strerror(error: c_int) -> *const c_char {
    // Each a static string ended by 0.
    let text: &'static [u8] = match error {
        0 => b"no error\0",
        -1 => b"a NULL, or an argument out of its range\0",
        -2 => b"a handle destroyed, or never made\0",
        -3 => b"a widget of another kind than the call is for\0",
        -4 => b"in a container already, an app already, or a call in progress\0",
        -5 => b"the display did not open the window\0",
        -6 => b"an index past the end, or more than a limit\0",
        -7 => b"nothing to answer: no copy asked, no paste being handled, or no save picked\0",
        _ => b"not an error of taaj/ui.h\0",
    };
    text.as_ptr().cast()
}

// ---- the app ----------------------------------------------------------------------

/// # Safety
/// `name` is NULL or a string ended by 0 (it is only checked; the
/// display takes each window's own title).
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_app_new(name: *const c_char) -> *mut c_void {
    // Safety: as the caller promises.
    if let Err(error) = unsafe { string(name, TEXT_MAX) } {
        return failed(error);
    }
    match app_new(Backend::new()) {
        Ok(app) => app as usize as *mut c_void,
        Err(error) => failed(error),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_app_run(app: *mut c_void) -> c_int {
    code(app_of(app).and_then(run))
}

#[no_mangle]
pub extern "C" fn taaj_ui_app_iterate(app: *mut c_void, timeout_ms: c_int) -> c_int {
    match app_of(app).and_then(|app| iterate(app, timeout_ms)) {
        Ok(handled) => c_int::from(handled),
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_app_quit(app: *mut c_void) -> c_int {
    code(app_of(app).and_then(|app| {
        with_app(app, |state| {
            state.quit = true;
            Ok(())
        })
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_app_destroy(app: *mut c_void) -> c_int {
    match app_of(app).and_then(app_destroy) {
        Ok(calls) => {
            run_calls(calls);
            0
        }
        Err(error) => error.code(),
    }
}

// ---- signals and timers -------------------------------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_signal_connect(widget: *mut c_void, signal: c_int, callback: Option<Callback>, data: *mut c_void) -> c_int {
    let Some(callback) = callback else { return Error::Invalid.code() };
    let Some(signal) = Signal::from_code(signal) else { return Error::Invalid.code() };
    number(on_widget(widget, |state, handle| state.connect(handle, signal, callback, data)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_signal_disconnect(widget: *mut c_void, id: c_int) -> c_int {
    code(on_widget(widget, |state, handle| state.disconnect(handle, id)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_timer_add(app: *mut c_void, interval_ms: u32, callback: Option<TimerCallback>, data: *mut c_void) -> c_int {
    let Some(callback) = callback else { return Error::Invalid.code() };
    number(app_of(app).and_then(|app| with_app(app, |state| state.timer_add(interval_ms, callback, data))))
}

#[no_mangle]
pub extern "C" fn taaj_ui_timer_remove(app: *mut c_void, id: c_int) -> c_int {
    code(app_of(app).and_then(|app| with_app(app, |state| state.timer_remove(id))))
}

// ---- every widget ---------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_widget_destroy(widget: *mut c_void) -> c_int {
    let result = on_widget(widget, |state, handle| {
        if matches!(state.object(handle)?.kind, Kind::Canvas(_)) {
            return Err(Error::Kind);
        }
        state.destroy(handle);
        Ok(core::mem::take(&mut state.calls))
    });
    match result {
        Ok(calls) => {
            run_calls(calls);
            0
        }
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_widget_set_size_request(widget: *mut c_void, width: u32, height: u32) -> c_int {
    code(on_widget(widget, |state, handle| {
        let object = state.object_mut(handle)?;
        if matches!(object.kind, Kind::Window(_) | Kind::Canvas(_)) {
            return Err(Error::Kind);
        }
        set_request(object, width, height);
        state.touch(handle);
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_widget_grab_focus(widget: *mut c_void) -> c_int {
    code(on_widget(widget, |state, handle| state.grab_focus(handle)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_widget_has_focus(widget: *mut c_void) -> c_int {
    match on_widget(widget, |state, handle| state.has_focus(handle)) {
        Ok(focused) => c_int::from(focused),
        Err(error) => error.code(),
    }
}

/// # Safety
/// Each out pointer is NULL or a place to write its value.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_widget_get_rect(widget: *mut c_void, x: *mut i32, y: *mut i32, width: *mut u32, height: *mut u32) -> c_int {
    let result = on_widget(widget, |state, handle| {
        let rect = state.object(handle)?.rect;
        let (ox, oy) = state.origin(handle);
        Ok((rect.x.saturating_add(ox), rect.y.saturating_add(oy), rect.width, rect.height))
    });
    match result {
        Ok((rx, ry, rw, rh)) => {
            // Safety: each NULL or writable, as the caller promises.
            unsafe {
                if !x.is_null() {
                    *x = rx;
                }
                if !y.is_null() {
                    *y = ry;
                }
                if !width.is_null() {
                    *width = rw;
                }
                if !height.is_null() {
                    *height = rh;
                }
            }
            0
        }
        Err(error) => error.code(),
    }
}

// ---- windows -------------------------------------------------------------------------

/// # Safety
/// `title` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_window_new(app: *mut c_void, title: *const c_char, width: u32, height: u32) -> *mut c_void {
    // Safety: as the caller promises.
    let title = match unsafe { string(title, TEXT_MAX) } {
        Ok(title) => title,
        Err(error) => return failed(error),
    };
    match app_of(app).and_then(|app| with_app(app, |state| state.window_new(&title, width, height))) {
        Ok(handle) => to_c(handle),
        Err(error) => failed(error),
    }
}

/// # Safety
/// `title` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_window_set_title(window: *mut c_void, title: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let title = match unsafe { string(title, TEXT_MAX) } {
        Ok(title) => title,
        Err(error) => return error.code(),
    };
    code(on_widget(window, |state, handle| state.set_title(handle, &title)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_window_set_child(window: *mut c_void, child: *mut c_void) -> c_int {
    let result = handle(child).and_then(|child| {
        on_widget(window, |state, handle| {
            if !matches!(state.object(handle)?.kind, Kind::Window(_)) {
                return Err(Error::Kind);
            }
            state.set_child(handle, child)?;
            Ok(core::mem::take(&mut state.calls))
        })
    });
    match result {
        Ok(calls) => {
            run_calls(calls);
            0
        }
        Err(error) => error.code(),
    }
}

// ---- layout ----------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_box_new(app: *mut c_void, vertical: c_int, spacing: u32, margin: u32) -> *mut c_void {
    make(app, || Ok(box_(vertical != 0, spacing.min(SIDE_MAX), margin.min(SIDE_MAX))))
}

#[no_mangle]
pub extern "C" fn taaj_ui_box_add(container: *mut c_void, child: *mut c_void, expand: c_int) -> c_int {
    let child = match handle(child) {
        Ok(child) => child,
        Err(error) => return error.code(),
    };
    code(on_widget(container, |state, handle| state.box_add(handle, child, expand != 0)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_scroll_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(scroll()))
}

#[no_mangle]
pub extern "C" fn taaj_ui_scroll_set_child(container: *mut c_void, child: *mut c_void) -> c_int {
    let result = handle(child).and_then(|child| {
        on_widget(container, |state, handle| {
            if !matches!(state.object(handle)?.kind, Kind::Scroll(_)) {
                return Err(Error::Kind);
            }
            state.set_child(handle, child)?;
            Ok(core::mem::take(&mut state.calls))
        })
    });
    match result {
        Ok(calls) => {
            run_calls(calls);
            0
        }
        Err(error) => error.code(),
    }
}

// ---- widgets ----------------------------------------------------------------------------

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_label_new(app: *mut c_void, text: *const c_char) -> *mut c_void {
    // Safety: as the caller promises.
    let text = unsafe { string(text, TEXT_MAX) };
    make(app, || Ok(label(text?)))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_label_set_text(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    code(on_kind(widget, |kind| match kind {
        Kind::Label(old) => {
            *old = text;
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_button_new(app: *mut c_void, text: *const c_char) -> *mut c_void {
    // Safety: as the caller promises.
    let text = unsafe { string(text, TEXT_MAX) };
    make(app, || Ok(button(text?)))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_button_set_label(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    code(on_kind(widget, |kind| match kind {
        Kind::Button(data) => {
            data.label = text;
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_entry_new(app: *mut c_void, max: u32) -> *mut c_void {
    make(app, || {
        let max = max as usize;
        if max == 0 || max > TEXT_MAX {
            return Err(Error::Invalid);
        }
        Ok(entry(max))
    })
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_entry_set_text(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    // Held as a Secret: a password entry's new text leaves no copy here.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => crate::widgets::Secret::wrap(text),
        Err(error) => return error.code(),
    };
    code(on_kind(widget, |kind| match kind {
        Kind::Entry(field) => {
            field.set_text(text.as_str());
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

/// # Safety
/// `buffer` is NULL (size 0) or `size` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_entry_get_text(widget: *mut c_void, buffer: *mut c_char, size: usize) -> c_int {
    // Through a Secret, zeroed when dropped: a password's text leaves no
    // copy here (the caller wipes its own buffer).
    let text = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Entry(field) => Ok(field.secret()),
        _ => Err(Error::Kind),
    });
    // Safety: as the caller promises.
    number(text.and_then(|text| unsafe { copy_out(text.as_str(), buffer, size) }))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_check_new(app: *mut c_void, text: *const c_char, checked: c_int) -> *mut c_void {
    // Safety: as the caller promises.
    let text = unsafe { string(text, TEXT_MAX) };
    make(app, || Ok(check(text?, checked != 0)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_check_set(widget: *mut c_void, checked: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Check(data) => {
            data.checked = checked != 0;
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_check_get(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Check(data) => Ok(c_int::from(data.checked)),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_list_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(list()))
}

/// The list's rows changed by `f`, the selection kept where it was if
/// that row is still there (List::set_items puts it on the first).
fn change_rows(widget: *mut c_void, f: impl FnOnce(&mut Vec<String>) -> Result<i32, Error>) -> c_int {
    number(on_kind(widget, |kind| {
        let Kind::List(list) = kind else { return Err(Error::Kind) };
        let mut rows = list.items().to_vec();
        let selected = list.selected();
        let top = list.top();
        let answer = f(&mut rows)?;
        let count = rows.len();
        list.set_items(rows);
        if let Some(row) = selected.filter(|&row| row < count) {
            // Back to where it was, scrolled as it was where it can be.
            list.select_row(top.min(count - 1));
            list.select_row(row);
        }
        Ok(answer)
    }))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_list_append(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    change_rows(widget, |rows| {
        if rows.len() >= ITEMS_MAX {
            return Err(Error::Range);
        }
        rows.push(text);
        Ok(rows.len() as i32 - 1)
    })
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_list_set(widget: *mut c_void, at: c_int, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    change_rows(widget, |rows| {
        let at = index(at, rows.len())?;
        rows[at] = text;
        Ok(0)
    })
}

#[no_mangle]
pub extern "C" fn taaj_ui_list_remove(widget: *mut c_void, at: c_int) -> c_int {
    // The selection: on the row after the one removed, which takes its
    // place - or the new last row.
    number(on_kind(widget, |kind| {
        let Kind::List(list) = kind else { return Err(Error::Kind) };
        let mut rows = list.items().to_vec();
        let at = index(at, rows.len())?;
        let selected = list.selected();
        rows.remove(at);
        let count = rows.len();
        list.set_items(rows);
        if let Some(row) = selected.filter(|_| count > 0) {
            let row = if row > at { row - 1 } else { row };
            list.select_row(row.min(count - 1));
        }
        Ok(0)
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_list_clear(widget: *mut c_void) -> c_int {
    change_rows(widget, |rows| {
        rows.clear();
        Ok(0)
    })
}

#[no_mangle]
pub extern "C" fn taaj_ui_list_count(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::List(list) => Ok(list.items().len() as i32),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_list_selected(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::List(list) => Ok(list.selected().map_or(-1, |row| row as i32)),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_list_select(widget: *mut c_void, at: c_int) -> c_int {
    code(on_kind(widget, |kind| {
        let Kind::List(list) = kind else { return Err(Error::Kind) };
        let at = index(at, list.items().len())?;
        list.select_row(at);
        Ok(())
    }))
}

/// # Safety
/// `buffer` is NULL (size 0) or `size` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_list_get(widget: *mut c_void, at: c_int, buffer: *mut c_char, size: usize) -> c_int {
    let text = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::List(list) => {
            let at = index(at, list.items().len())?;
            Ok(list.items()[at].clone())
        }
        _ => Err(Error::Kind),
    });
    // Safety: as the caller promises.
    number(text.and_then(|text| unsafe { copy_out(&text, buffer, size) }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_text_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(text_view()))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_text_set_text(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    code(on_kind(widget, |kind| match kind {
        Kind::Text(view) => {
            view.set_text(&text);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

/// # Safety
/// `buffer` is NULL (size 0) or `size` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_text_get_text(widget: *mut c_void, buffer: *mut c_char, size: usize) -> c_int {
    let text = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Text(view) => Ok(view.text()),
        _ => Err(Error::Kind),
    });
    // Safety: as the caller promises.
    number(text.and_then(|text| unsafe { copy_out(&text, buffer, size) }))
}

// ---- copy and paste (k275-capi-2) ---------------------------------------------------

/// A window's handle from C: Kind if it is a widget of another kind.
fn window_handle(state: &mut State, window: *mut c_void) -> Result<Handle, Error> {
    let handle = handle(window)?;
    state.window_mut(handle)?;
    Ok(handle)
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_clipboard_offer_text(window: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    number(with(|state| {
        let window = window_handle(state, window)?;
        state.clipboard_offer(window, &text)
    }))
}

/// # Safety
/// `buffer` is NULL (size 0) or `size` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_clipboard_paste_text(window: *mut c_void, buffer: *mut c_char, size: usize) -> c_int {
    let text = with(|state| {
        let window = window_handle(state, window)?;
        state.clipboard_paste(window)
    });
    // Safety: as the caller promises.
    number(text.and_then(|text| unsafe { copy_out(&text, buffer, size) }))
}

// ---- files the user picks (k275-chooser-1) ----------------------------------------------

/// A title from C for the chooser's window: NULL is none.
///
/// # Safety
/// `title` is NULL or a string ended by 0.
unsafe fn title_or_none(title: *const c_char) -> Result<String, Error> {
    if title.is_null() {
        return Ok(String::new());
    }
    // Safety: as the caller promises.
    unsafe { string(title, TEXT_MAX) }
}

/// # Safety
/// `title` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_choose_open(window: *mut c_void, title: *const c_char, callback: Option<ChosenCallback>, data: *mut c_void) -> c_int {
    let Some(callback) = callback else { return Error::Invalid.code() };
    // Safety: as the caller promises.
    let title = match unsafe { title_or_none(title) } {
        Ok(title) => title,
        Err(error) => return error.code(),
    };
    code(with(|state| {
        let window = window_handle(state, window)?;
        state.choose(window, false, &title, "", callback, data)
    }))
}

/// # Safety
/// `title` is NULL or a string ended by 0; `suggested` is a string
/// ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_choose_save(window: *mut c_void, title: *const c_char, suggested: *const c_char, callback: Option<ChosenCallback>, data: *mut c_void) -> c_int {
    let Some(callback) = callback else { return Error::Invalid.code() };
    // Safety: as the caller promises.
    let title = match unsafe { title_or_none(title) } {
        Ok(title) => title,
        Err(error) => return error.code(),
    };
    // A name is never cut (it would be another name): over NAME_MAX is
    // not plain, and the backend says Invalid.
    // Safety: as the caller promises.
    let suggested = match unsafe { string(suggested, TEXT_MAX) } {
        Ok(name) => name,
        Err(error) => return error.code(),
    };
    code(with(|state| {
        let window = window_handle(state, window)?;
        state.choose(window, true, &title, &suggested, callback, data)
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_choose_done(window: *mut c_void, kept: c_int) -> c_int {
    code(with(|state| {
        let window = window_handle(state, window)?;
        state.choose_done(window, kept != 0)
    }))
}

// ---- the theme (k275-theme-1) ------------------------------------------------------------

/// # Safety
/// `rgb` is NULL or a writable `uint32_t`.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_theme_color(widget: *mut c_void, role: c_int, rgb: *mut u32) -> c_int {
    if rgb.is_null() {
        return Error::Invalid.code();
    }
    match on_widget(widget, |state, handle| {
        let (looks, accent) = state.look_of(handle)?;
        theme_rgb_accented(looks, accent, role)
    }) {
        Ok(colour) => {
            // Safety: not NULL, and writable, as the caller promises.
            unsafe { rgb.write(colour) };
            0
        }
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_theme_colors() -> c_int {
    THEME_COLORS as c_int
}

#[no_mangle]
pub extern "C" fn taaj_ui_theme_metric(widget: *mut c_void, metric: c_int) -> c_int {
    // A metric is a few pixels to a few hundred: always within c_int.
    number(on_widget(widget, |state, handle| theme_metric(state.looks_of(handle)?, metric).map(|n| n.min(i32::MAX as u32) as i32)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_theme_flags(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| Ok(theme_flags(state.looks_of(handle)?))))
}

// ---- drawing --------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_drawing_new(app: *mut c_void, width: u32, height: u32, focusable: c_int) -> *mut c_void {
    make(app, || {
        if width > SIDE_MAX || height > SIDE_MAX {
            return Err(Error::Invalid);
        }
        Ok(drawing(width, height, focusable != 0))
    })
}

#[no_mangle]
pub extern "C" fn taaj_ui_drawing_queue_draw(widget: *mut c_void) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Drawing(data) => {
            data.wanted = true;
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

/// `f` on the canvas's surface.
fn on_canvas<R>(canvas: *mut c_void, f: impl FnOnce(&mut Surface, &mut u32, &Look, &mut Option<Glyphs>) -> R) -> Result<R, Error> {
    let handle = handle(canvas)?;
    with(|state| state.with_canvas(handle, f))
}

#[no_mangle]
pub extern "C" fn taaj_ui_canvas_set_color(canvas: *mut c_void, rgb: u32) -> c_int {
    code(on_canvas(canvas, |_, colour, look, _| {
        *colour = look.format.pixel((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_canvas_set_theme_color(canvas: *mut c_void, which: c_int) -> c_int {
    code(on_canvas(canvas, |_, colour, look, _| match theme_colour(&look.theme, which) {
        Some(pixel) => {
            *colour = pixel;
            Ok(())
        }
        None => Err(Error::Invalid),
    })
    .and_then(|r| r))
}

#[no_mangle]
pub extern "C" fn taaj_ui_canvas_fill_rect(canvas: *mut c_void, x: i32, y: i32, width: u32, height: u32) -> c_int {
    code(on_canvas(canvas, |surface, colour, _, _| surface.fill(Rect::new(x, y, width.min(SIDE_MAX * 2), height.min(SIDE_MAX * 2)), *colour)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_canvas_stroke_rect(canvas: *mut c_void, x: i32, y: i32, width: u32, height: u32, line_width: u32) -> c_int {
    if line_width == 0 || line_width > 64 {
        return Error::Invalid.code();
    }
    code(on_canvas(canvas, |surface, colour, _, _| {
        let (w, h) = (width.min(SIDE_MAX * 2), height.min(SIDE_MAX * 2));
        let t = line_width.min(w).min(h);
        let right = x.saturating_add(w as i32).saturating_sub(t as i32);
        let bottom = y.saturating_add(h as i32).saturating_sub(t as i32);
        surface.fill(Rect::new(x, y, w, t), *colour);
        surface.fill(Rect::new(x, bottom, w, t), *colour);
        surface.fill(Rect::new(x, y, t, h), *colour);
        surface.fill(Rect::new(right, y, t, h), *colour);
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_canvas_line(canvas: *mut c_void, x0: i32, y0: i32, x1: i32, y1: i32) -> c_int {
    code(on_canvas(canvas, |surface, colour, _, _| line(surface, *colour, x0, y0, x1, y1)))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_canvas_text(canvas: *mut c_void, x: i32, y: i32, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    number(on_canvas(canvas, |surface, colour, look, glyphs| {
        let cells = (surface.width() / CELL_WIDTH + 1) as usize;
        text_line(surface, x, y, &text, cells, *colour, glyphs, &look.format) as i32
    }))
}

/// # Safety
/// `rgba` is NULL or `height` rows of `stride` readable bytes (the last
/// row `width * 4`).
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_canvas_image(canvas: *mut c_void, x: i32, y: i32, width: u32, height: u32, rgba: *const u8, stride: usize) -> c_int {
    if rgba.is_null() || width == 0 || height == 0 || width > IMAGE_SIDE_MAX || height > IMAGE_SIDE_MAX {
        return Error::Invalid.code();
    }
    let row = width as usize * 4;
    if stride < row {
        return Error::Invalid.code();
    }
    let Some(length) = (height as usize - 1).checked_mul(stride).and_then(|n| n.checked_add(row)) else { return Error::Invalid.code() };
    // Safety: the caller promises `length` readable bytes.
    let pixels = unsafe { core::slice::from_raw_parts(rgba, length) };
    code(on_canvas(canvas, |surface, _, look, _| image(surface, &look.format, x, y, width, height, pixels, stride)))
}

/// # Safety
/// `text` is NULL or a string ended by 0; `width`, `height` NULL or
/// places to write.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_text_size(text: *const c_char, width: *mut u32, height: *mut u32) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    let (w, h) = text_size(&text);
    // Safety: as the caller promises.
    unsafe {
        if !width.is_null() {
            *width = w;
        }
        if !height.is_null() {
            *height = h;
        }
    }
    0
}

// ---- 1.4 (widgets-1): the drop-down, tooltips, the spoken words ----------------------

#[no_mangle]
pub extern "C" fn taaj_ui_combo_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::Combo(ComboBox::new(Rect::default(), &[]))))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_combo_append(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    number(on_kind(widget, |kind| {
        let Kind::Combo(combo) = kind else { return Err(Error::Kind) };
        if combo.items().len() >= ITEMS_MAX {
            return Err(Error::Range);
        }
        // The choice kept (set_items puts it on the first).
        let chosen = combo.selected();
        let mut items = combo.items().to_vec();
        items.push(text);
        let count = items.len();
        combo.set_items(items);
        if let Some(chosen) = chosen {
            combo.select(chosen);
        }
        Ok(count as i32 - 1)
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_combo_count(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Combo(combo) => Ok(combo.items().len() as i32),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_combo_selected(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Combo(combo) => Ok(combo.selected().map_or(-1, |i| i as i32)),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_combo_select(widget: *mut c_void, at: c_int) -> c_int {
    code(on_kind(widget, |kind| {
        let Kind::Combo(combo) = kind else { return Err(Error::Kind) };
        let at = index(at, combo.items().len())?;
        combo.close();
        combo.select(at);
        Ok(())
    }))
}

/// # Safety
/// `buffer` is NULL (size 0) or `size` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_combo_get(widget: *mut c_void, at: c_int, buffer: *mut c_char, size: usize) -> c_int {
    let text = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Combo(combo) => Ok(combo.items()[index(at, combo.items().len())?].clone()),
        _ => Err(Error::Kind),
    });
    // Safety: as the caller promises.
    number(text.and_then(|text| unsafe { copy_out(&text, buffer, size) }))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_widget_set_tooltip(widget: *mut c_void, text: *const c_char) -> c_int {
    let text = if text.is_null() {
        None
    } else {
        // Safety: as the caller promises.
        match unsafe { string(text, TEXT_MAX) } {
            Ok(text) if text.is_empty() => None,
            Ok(text) => Some(text),
            Err(error) => return error.code(),
        }
    };
    code(on_widget(widget, |state, handle| state.set_tooltip(handle, text)))
}

/// # Safety
/// `buffer` is NULL (size 0) or `size` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_widget_get_spoken(widget: *mut c_void, buffer: *mut c_char, size: usize) -> c_int {
    let text = on_widget(widget, |state, handle| state.spoken(handle));
    // Safety: as the caller promises.
    number(text.and_then(|text| unsafe { copy_out(&text, buffer, size) }))
}

// ---- 1.4 (widgets-1): radio buttons and tabs --------------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_radio_new(app: *mut c_void, vertical: c_int) -> *mut c_void {
    make(app, || Ok(Kind::Radio(RadioGroup::new(Rect::default(), &[], vertical != 0))))
}

/// # Safety
/// `label` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_radio_append(widget: *mut c_void, label: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let label = match unsafe { string(label, TEXT_MAX) } {
        Ok(label) => label,
        Err(error) => return error.code(),
    };
    number(on_kind(widget, |kind| {
        let Kind::Radio(radio) = kind else { return Err(Error::Kind) };
        if radio.options().len() >= ITEMS_MAX {
            return Err(Error::Range);
        }
        Ok(radio.push(&label) as i32)
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_radio_selected(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Radio(radio) => Ok(radio.selected().map_or(-1, |i| i as i32)),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_radio_select(widget: *mut c_void, at: c_int) -> c_int {
    code(on_kind(widget, |kind| {
        let Kind::Radio(radio) = kind else { return Err(Error::Kind) };
        radio.select(index(at, radio.options().len())?);
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_tabs_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::Tabs(TabsData { bar: Tabs::new(Rect::default(), &[]), pages: Vec::new() })))
}

/// # Safety
/// `title` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_tabs_append(widget: *mut c_void, title: *const c_char, page: *mut c_void) -> c_int {
    // Safety: as the caller promises.
    let title = match unsafe { string(title, TEXT_MAX) } {
        Ok(title) => title,
        Err(error) => return error.code(),
    };
    let page = match handle(page) {
        Ok(page) => page,
        Err(error) => return error.code(),
    };
    number(on_widget(widget, |state, tabs| state.tabs_append(tabs, title, page)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_tabs_selected(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Tabs(data) => Ok(data.bar.selected().map_or(-1, |i| i as i32)),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_tabs_select(widget: *mut c_void, at: c_int) -> c_int {
    code(on_widget(widget, |state, handle| {
        let Kind::Tabs(data) = &mut state.object_mut(handle)?.kind else { return Err(Error::Kind) };
        data.bar.select(index(at, data.pages.len())?);
        state.touch(handle);
        if let Some(window) = state.window_of(handle) {
            state.keep_focus_shown(window);
        }
        Ok(())
    }))
}

// ---- 1.4 (widgets-1): password entries, split panes ----------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_entry_set_password(widget: *mut c_void, on: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Entry(field) => {
            field.set_password(on != 0);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_entry_show_password(widget: *mut c_void, show: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Entry(field) => {
            field.set_shown(show != 0);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_split_new(app: *mut c_void, side_by_side: c_int) -> *mut c_void {
    make(app, || {
        let pane = SplitPane::new(Rect::default(), side_by_side != 0, 0, SPLIT_LEAST);
        Ok(Kind::Split(SplitData { pane, children: [None, None], wanted: Some(SPLIT_HALF) }))
    })
}

#[no_mangle]
pub extern "C" fn taaj_ui_split_add(widget: *mut c_void, child: *mut c_void) -> c_int {
    let child = match handle(child) {
        Ok(child) => child,
        Err(error) => return error.code(),
    };
    code(on_widget(widget, |state, split| state.split_add(split, child)))
}

#[no_mangle]
pub extern "C" fn taaj_ui_split_get_position(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        // Laid out: where the divider is. Before: the place asked, or -1
        // for the middle not yet known.
        Kind::Split(data) => {
            let r = data.pane.rect;
            let laid_out = if data.pane.is_side_by_side() { r.width } else { r.height } > 0;
            Ok(match data.wanted {
                Some(SPLIT_HALF) if !laid_out => -1,
                Some(at) if !laid_out => at.min(i32::MAX as u32) as i32,
                _ => data.pane.position().min(i32::MAX as u32) as i32,
            })
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_split_set_position(widget: *mut c_void, at: c_int) -> c_int {
    let Ok(at) = u32::try_from(at) else { return Error::Range.code() };
    code(on_widget(widget, |state, handle| {
        let Kind::Split(data) = &mut state.object_mut(handle)?.kind else { return Err(Error::Kind) };
        // Kept to the next layout, which has the room to keep it in.
        data.wanted = Some(at.min(SPLIT_HALF - 1));
        state.touch(handle);
        Ok(())
    }))
}

// ---- 1.4 (widgets-1): progress bars, sliders, spin boxes -----------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_progress_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::Progress(ProgressBar::new(Rect::default()))))
}

#[no_mangle]
pub extern "C" fn taaj_ui_progress_set(widget: *mut c_void, done: u32, total: u32) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Progress(bar) => {
            bar.set(done, total);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_progress_set_busy(widget: *mut c_void, busy: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Progress(bar) => {
            bar.set_busy(busy != 0);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

/// The busy band one frame on: 1 if it moved, 0 if not (not busy, or
/// standing still).
#[no_mangle]
pub extern "C" fn taaj_ui_progress_pulse(widget: *mut c_void) -> c_int {
    // Drawn again only when it moved: a still bar's pulses cost nothing.
    number(on_widget(widget, |state, handle| {
        let moved = match &mut state.object_mut(handle)?.kind {
            Kind::Progress(bar) => bar.frame(),
            _ => return Err(Error::Kind),
        };
        if moved {
            state.touch(handle);
        }
        Ok(i32::from(moved))
    }))
}

/// Thousandths done, or -1 while busy.
#[no_mangle]
pub extern "C" fn taaj_ui_progress_get(widget: *mut c_void) -> c_int {
    number(on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Progress(bar) if bar.is_busy() => Ok(-1),
        Kind::Progress(bar) => Ok(bar.permille() as i32),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_slider_new(app: *mut c_void, min: c_int, max: c_int, step: c_int, vertical: c_int) -> *mut c_void {
    make(app, || Ok(Kind::Slider(Slider::new(Rect::default(), min, max, step, vertical != 0))))
}

/// The value into `*value` (a value may be negative: it is not the
/// answer, which is 0 or an error).
///
/// # Safety
/// `value` is NULL or a writable int.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_slider_get(widget: *mut c_void, value: *mut c_int) -> c_int {
    if value.is_null() {
        return Error::Invalid.code();
    }
    let got = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Slider(slider) => Ok(slider.value()),
        _ => Err(Error::Kind),
    });
    match got {
        Ok(got) => {
            // Safety: not NULL, writable as the caller promises.
            unsafe { *value = got };
            0
        }
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_slider_set(widget: *mut c_void, value: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Slider(slider) => {
            slider.set_value(value);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_spin_new(app: *mut c_void, min: c_int, max: c_int, step: c_int) -> *mut c_void {
    make(app, || Ok(Kind::Spin(SpinBox::new(Rect::default(), min, max, step))))
}

/// The value into `*value` (a value may be negative: it is not the
/// answer, which is 0 or an error).
///
/// # Safety
/// `value` is NULL or a writable int.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_spin_get(widget: *mut c_void, value: *mut c_int) -> c_int {
    if value.is_null() {
        return Error::Invalid.code();
    }
    let got = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Spin(spin) => Ok(spin.value()),
        _ => Err(Error::Kind),
    });
    match got {
        Ok(got) => {
            // Safety: not NULL, writable as the caller promises.
            unsafe { *value = got };
            0
        }
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_spin_set(widget: *mut c_void, value: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Spin(spin) => {
            spin.set_value(value);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_toolbar_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::Toolbar(Toolbar::new(Rect::default(), &[]))))
}

/// A button at the toolbar's end: its index (CLICKED's event->index).
///
/// # Safety
/// `label` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_toolbar_append(widget: *mut c_void, label: *const c_char) -> c_int {
    // Safety: as the caller promises. A button's label: a word or two.
    let label = match unsafe { string(label, LABEL_MAX) } {
        Ok(label) => label,
        Err(error) => return error.code(),
    };
    number(on_kind(widget, |kind| match kind {
        Kind::Toolbar(bar) if bar.labels().len() >= TOOLBAR_MAX => Err(Error::Range),
        Kind::Toolbar(bar) => Ok(bar.push(&label) as i32),
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_statusbar_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::Status(StatusBar::new(Rect::default()))))
}

/// # Safety
/// `text` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_statusbar_set_text(widget: *mut c_void, text: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let text = match unsafe { string(text, TEXT_MAX) } {
        Ok(text) => text,
        Err(error) => return error.code(),
    };
    code(on_kind(widget, |kind| match kind {
        Kind::Status(bar) => {
            bar.set_text(&text);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

// ---- 1.4 (widgets-1): the date picker, the colour picker ----------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_datepicker_new(app: *mut c_void, year: c_int, month: c_int, day: c_int) -> *mut c_void {
    make(app, || Ok(Kind::Date(DatePicker::new(Rect::default(), year, month, day))))
}

/// The date chosen into `*year`, `*month` (1 to 12), `*day`.
///
/// # Safety
/// Each is NULL or a writable int.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_datepicker_get(widget: *mut c_void, year: *mut c_int, month: *mut c_int, day: *mut c_int) -> c_int {
    if year.is_null() || month.is_null() || day.is_null() {
        return Error::Invalid.code();
    }
    let got = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Date(date) => Ok(date.date()),
        _ => Err(Error::Kind),
    });
    match got {
        Ok((y, m, d)) => {
            // Safety: not NULL, writable as the caller promises.
            unsafe {
                *year = y;
                *month = c_int::from(m);
                *day = c_int::from(d);
            }
            0
        }
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_datepicker_set(widget: *mut c_void, year: c_int, month: c_int, day: c_int) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Date(date) => {
            date.set_date(year, month, day);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_colorpicker_new(app: *mut c_void, rgb: u32) -> *mut c_void {
    make(app, || Ok(Kind::Colour(ColourPicker::new(Rect::default(), rgb))))
}

/// The colour into `*rgb`, as 0xRRGGBB.
///
/// # Safety
/// `rgb` is NULL or a writable uint32_t.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_colorpicker_get(widget: *mut c_void, rgb: *mut u32) -> c_int {
    if rgb.is_null() {
        return Error::Invalid.code();
    }
    let got = on_widget(widget, |state, handle| match &state.object(handle)?.kind {
        Kind::Colour(colour) => Ok(colour.colour()),
        _ => Err(Error::Kind),
    });
    match got {
        Ok(got) => {
            // Safety: not NULL, writable as the caller promises.
            unsafe { *rgb = got };
            0
        }
        Err(error) => error.code(),
    }
}

#[no_mangle]
pub extern "C" fn taaj_ui_colorpicker_set(widget: *mut c_void, rgb: u32) -> c_int {
    code(on_kind(widget, |kind| match kind {
        Kind::Colour(colour) => {
            colour.set_colour(rgb);
            Ok(())
        }
        _ => Err(Error::Kind),
    }))
}

// ---- 1.4 (widgets-1): menus, the menu bar, dialogs ----------------------------------------

#[no_mangle]
pub extern "C" fn taaj_ui_menubar_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::MenuBar(MenuBar::new(Rect::default(), Rect::default(), &[]))))
}

/// # Safety
/// `title` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_menubar_add_menu(widget: *mut c_void, title: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let title = match unsafe { string(title, TEXT_MAX) } {
        Ok(title) => title,
        Err(error) => return error.code(),
    };
    number(on_kind(widget, |kind| {
        let Kind::MenuBar(bar) = kind else { return Err(Error::Kind) };
        if bar.titles().count() >= MENU_MAX {
            return Err(Error::Range);
        }
        Ok(bar.add_menu(&title) as i32)
    }))
}

/// # Safety
/// `label` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_menubar_add_item(widget: *mut c_void, menu: c_int, label: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let label = match unsafe { string(label, TEXT_MAX) } {
        Ok(label) => label,
        Err(error) => return error.code(),
    };
    number(on_kind(widget, |kind| {
        let Kind::MenuBar(bar) = kind else { return Err(Error::Kind) };
        let menu = index(menu, bar.titles().count())?;
        match bar.add_entry(menu, &label) {
            Some(at) if at < MENU_MAX => Ok(at as i32),
            _ => Err(Error::Range),
        }
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_menu_new(app: *mut c_void) -> *mut c_void {
    make(app, || Ok(Kind::Menu(MenuData { items: Vec::new(), open: None })))
}

/// # Safety
/// `label` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_menu_append(widget: *mut c_void, label: *const c_char) -> c_int {
    // Safety: as the caller promises.
    let label = match unsafe { string(label, TEXT_MAX) } {
        Ok(label) => label,
        Err(error) => return error.code(),
    };
    number(on_kind(widget, |kind| {
        let Kind::Menu(data) = kind else { return Err(Error::Kind) };
        if data.items.len() >= MENU_MAX {
            return Err(Error::Range);
        }
        data.items.push(label);
        Ok(data.items.len() as i32 - 1)
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_menu_popup(widget: *mut c_void, window: *mut c_void, x: c_int, y: c_int) -> c_int {
    let window = match handle(window) {
        Ok(window) => window,
        Err(error) => return error.code(),
    };
    code(on_widget(widget, |state, menu| state.menu_popup(menu, window, x, y)))
}

/// # Safety
/// `message` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_dialog_new(app: *mut c_void, message: *const c_char) -> *mut c_void {
    // Safety: as the caller promises.
    let message = match unsafe { string(message, TEXT_MAX) } {
        Ok(message) => message,
        Err(error) => return failed(error),
    };
    make(app, || Ok(Kind::Dialog(DialogData { message, buttons: Vec::new(), open: None })))
}

/// # Safety
/// `label` is NULL or a string ended by 0.
#[no_mangle]
pub unsafe extern "C" fn taaj_ui_dialog_add_button(widget: *mut c_void, label: *const c_char) -> c_int {
    // Safety: as the caller promises. A button's label: a word or two.
    let label = match unsafe { string(label, LABEL_MAX) } {
        Ok(label) => label,
        Err(error) => return error.code(),
    };
    number(on_widget(widget, |state, dialog| {
        if !matches!(state.object(dialog)?.kind, Kind::Dialog(_)) {
            return Err(Error::Kind);
        }
        let Kind::Dialog(data) = &state.object(dialog)?.kind else { return Err(Error::Kind) };
        if data.buttons.len() >= DIALOG_BUTTONS_MAX {
            return Err(Error::Range);
        }
        let kept = state.static_label(&label)?;
        let Kind::Dialog(data) = &mut state.object_mut(dialog)?.kind else { return Err(Error::Kind) };
        data.buttons.push(kept);
        Ok(data.buttons.len() as i32 - 1)
    }))
}

#[no_mangle]
pub extern "C" fn taaj_ui_dialog_show(widget: *mut c_void, window: *mut c_void) -> c_int {
    let window = match handle(window) {
        Ok(window) => window,
        Err(error) => return error.code(),
    };
    code(on_widget(widget, |state, dialog| state.dialog_show(dialog, window)))
}
