//! libtaajui's C names driven from Rust, on windows in memory
//! (k275-capi-1): every check the header promises - NULL, stale and
//! wrong-kind handles, strings and buffers, ownership - and the widgets
//! given keys, clicks and the wheel as the display gives them.

use super::backend::RawEvent;
use super::c::*;
use super::*;
use core::ffi::{c_char, c_int, c_void};
use core::ptr::null_mut;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};

/// The state is one per process: the tests take turns.
static TURN: Mutex<()> = Mutex::new(());

/// A test's app, destroyed at its end however it ends.
struct Test {
    app: *mut c_void,
    _turn: MutexGuard<'static, ()>,
}

impl Drop for Test {
    fn drop(&mut self) {
        // A test that failed half way may leave the loop marked running.
        let _ = with_global(|state| *state = None);
    }
}

fn start() -> Test {
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let _ = with_global(|state| *state = None);
    let app = unsafe { taaj_ui_app_new(c"test".as_ptr()) };
    assert!(!app.is_null());
    Test { app, _turn: turn }
}

fn s(text: &str) -> std::ffi::CString {
    std::ffi::CString::new(text).unwrap()
}

/// The backend's window of a window handle.
fn backend_id(window: *mut c_void) -> usize {
    with(|state| match &state.object(Handle(window as u64))?.kind {
        Kind::Window(data) => Ok(data.id),
        _ => Err(Error::Kind),
    })
    .unwrap()
}

fn push(window: *mut c_void, event: RawEvent) {
    let id = backend_id(window);
    with(|state| {
        state.backend.windows[id].events.push_back(event);
        Ok(())
    })
    .unwrap();
}

fn pixel(window: *mut c_void, x: u32, y: u32) -> u32 {
    let id = backend_id(window);
    with(|state| {
        let w = &state.backend.windows[id];
        Ok(w.pixels[(y * w.width + x) as usize])
    })
    .unwrap()
}

/// Every event queued handled (and the window drawn).
fn settle(app: *mut c_void) {
    for _ in 0..200 {
        if taaj_ui_app_iterate(app, 0) != 1 {
            // One more, to draw what the last events changed.
            taaj_ui_app_iterate(app, 0);
            return;
        }
    }
    panic!("the loop never settled");
}

fn click(window: *mut c_void, x: i32, y: i32) {
    push(window, RawEvent::Pointer { x, y, buttons: 1 });
    push(window, RawEvent::Pointer { x, y, buttons: 0 });
}

fn typed(window: *mut c_void, text: &str) {
    push(window, RawEvent::Key(text.as_bytes().to_vec()));
}

fn rect(widget: *mut c_void) -> (i32, i32, u32, u32) {
    let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
    assert_eq!(unsafe { taaj_ui_widget_get_rect(widget, &mut x, &mut y, &mut w, &mut h) }, 0);
    (x, y, w, h)
}

fn centre(widget: *mut c_void) -> (i32, i32) {
    let (x, y, w, h) = rect(widget);
    (x + w as i32 / 2, y + h as i32 / 2)
}

/// What the handlers saw: (signal, index, checked, key, x, y, clicks).
type Seen = Vec<(i32, i32, i32, u32, i32, i32, i32)>;

extern "C" fn record(_widget: *mut c_void, event: *const CEvent, data: *mut c_void) {
    let event = unsafe { &*event };
    let seen = unsafe { &mut *(data as *mut Seen) };
    seen.push((event.signal, event.index, event.checked, event.key, event.x, event.y, event.clicks));
}

fn window(app: *mut c_void, width: u32, height: u32) -> *mut c_void {
    let w = unsafe { taaj_ui_window_new(app, c"w".as_ptr(), width, height) };
    assert!(!w.is_null());
    w
}

// ---- the checks ------------------------------------------------------------------

#[test]
fn the_event_is_laid_out_as_c_says() {
    assert_eq!(core::mem::offset_of!(CEvent, signal), 0);
    assert_eq!(core::mem::offset_of!(CEvent, index), 4);
    assert_eq!(core::mem::offset_of!(CEvent, key), 24);
    assert_eq!(core::mem::offset_of!(CEvent, width), 36);
    assert_eq!(core::mem::offset_of!(CEvent, canvas), 48);
    assert_eq!(core::mem::size_of::<CEvent>(), 56);
    // 1.1 since k275-capi-2 (the clipboard: an addition), 1.2 since
    // k275-chooser-1 (the file chooser: another), 1.3 since
    // k275-theme-1 (the theme: another), 1.4 since widgets-1 (more
    // widgets: another - and the event's layout unchanged).
    assert_eq!(taaj_ui_version(), 1 << 16 | 4);
}

#[test]
fn nulls_are_refused_everywhere() {
    let t = start();
    let n = null_mut();
    let e = Error::Invalid.code();
    unsafe {
        assert_eq!(taaj_ui_app_run(n), e);
        assert_eq!(taaj_ui_app_iterate(n, 0), e);
        assert_eq!(taaj_ui_app_quit(n), e);
        assert_eq!(taaj_ui_app_destroy(n), e);
        assert_eq!(taaj_ui_signal_connect(n, 1, Some(record), n), e);
        assert_eq!(taaj_ui_signal_disconnect(n, 1), e);
        assert_eq!(taaj_ui_timer_add(n, 10, Some(stop_timer), n), e);
        assert_eq!(taaj_ui_timer_remove(n, 1), e);
        assert_eq!(taaj_ui_widget_destroy(n), e);
        assert_eq!(taaj_ui_widget_set_size_request(n, 1, 1), e);
        assert_eq!(taaj_ui_widget_grab_focus(n), e);
        assert_eq!(taaj_ui_widget_has_focus(n), e);
        assert_eq!(taaj_ui_widget_get_rect(n, n.cast(), n.cast(), n.cast(), n.cast()), e);
        assert_eq!(taaj_ui_window_set_title(n, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_window_set_child(n, n), e);
        assert_eq!(taaj_ui_box_add(n, n, 0), e);
        assert_eq!(taaj_ui_scroll_set_child(n, n), e);
        assert_eq!(taaj_ui_label_set_text(n, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_button_set_label(n, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_entry_set_text(n, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_entry_get_text(n, n.cast(), 0), e);
        assert_eq!(taaj_ui_check_set(n, 1), e);
        assert_eq!(taaj_ui_check_get(n), e);
        assert_eq!(taaj_ui_list_append(n, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_list_set(n, 0, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_list_remove(n, 0), e);
        assert_eq!(taaj_ui_list_clear(n), e);
        assert_eq!(taaj_ui_list_count(n), e);
        assert_eq!(taaj_ui_list_selected(n), e);
        assert_eq!(taaj_ui_list_select(n, 0), e);
        assert_eq!(taaj_ui_list_get(n, 0, n.cast(), 0), e);
        assert_eq!(taaj_ui_text_set_text(n, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_text_get_text(n, n.cast(), 0), e);
        assert_eq!(taaj_ui_drawing_queue_draw(n), e);
        assert_eq!(taaj_ui_canvas_set_color(n, 0), e);
        assert_eq!(taaj_ui_canvas_set_theme_color(n, 0), e);
        let mut rgb = 7u32;
        assert_eq!(taaj_ui_theme_color(n, 0, &mut rgb), e);
        assert_eq!(rgb, 7, "nothing written on an error");
        assert_eq!(taaj_ui_theme_metric(n, 0), e);
        assert_eq!(taaj_ui_theme_flags(n), e);
        assert_eq!(taaj_ui_canvas_fill_rect(n, 0, 0, 1, 1), e);
        assert_eq!(taaj_ui_canvas_stroke_rect(n, 0, 0, 1, 1, 1), e);
        assert_eq!(taaj_ui_canvas_line(n, 0, 0, 1, 1), e);
        assert_eq!(taaj_ui_canvas_text(n, 0, 0, c"t".as_ptr()), e);
        assert_eq!(taaj_ui_canvas_image(n, 0, 0, 1, 1, [0u8; 4].as_ptr(), 4), e);
        // Makers with no app: NULL, and the reason kept.
        assert!(taaj_ui_label_new(n, c"t".as_ptr()).is_null());
        assert_eq!(taaj_ui_last_error(), e);
        assert!(taaj_ui_window_new(n, c"t".as_ptr(), 10, 10).is_null());
        assert!(taaj_ui_box_new(n, 1, 0, 0).is_null());
        assert!(taaj_ui_drawing_new(n, 1, 1, 0).is_null());
        // A NULL string where one is wanted.
        assert!(taaj_ui_label_new(t.app, null_mut()).is_null());
        assert_eq!(taaj_ui_last_error(), e);
        let label = taaj_ui_label_new(t.app, c"x".as_ptr());
        assert_eq!(taaj_ui_label_set_text(label, null_mut()), e);
        assert_eq!(taaj_ui_signal_connect(label, Signal::Destroy as c_int, None, n), e);
        assert_eq!(taaj_ui_timer_add(t.app, 10, None, n), e);
        assert_eq!(taaj_ui_text_size(null_mut(), null_mut(), null_mut()), e);
        // A NULL buffer with a size.
        let entry = taaj_ui_entry_new(t.app, 10);
        assert_eq!(taaj_ui_entry_get_text(entry, n.cast(), 5), e);
    }
}

extern "C" fn stop_timer(_data: *mut c_void) -> c_int {
    0
}

#[test]
fn stale_handles_are_found_out() {
    let t = start();
    unsafe {
        let label = taaj_ui_label_new(t.app, c"x".as_ptr());
        assert_eq!(taaj_ui_widget_destroy(label), 0);
        let stale = Error::Stale.code();
        assert_eq!(taaj_ui_label_set_text(label, c"y".as_ptr()), stale);
        assert_eq!(taaj_ui_widget_destroy(label), stale);
        // Its place used again: the old handle still does not reach it.
        let other = taaj_ui_label_new(t.app, c"z".as_ptr());
        assert_ne!(other, label);
        assert_eq!(taaj_ui_label_set_text(label, c"y".as_ptr()), stale);
        assert_eq!(taaj_ui_label_set_text(other, c"y".as_ptr()), 0);
        // Handles never made.
        assert_eq!(taaj_ui_label_set_text(0x1234_0000_0001usize as *mut c_void, c"y".as_ptr()), stale);
        assert_eq!(taaj_ui_label_set_text(0xFFFF_FFFFusize as *mut c_void, c"y".as_ptr()), stale);
        // The app's handle is not a widget's, nor the other way.
        assert_eq!(taaj_ui_label_set_text(t.app, c"y".as_ptr()), stale);
        assert_eq!(taaj_ui_app_quit(other), stale);
        // An app destroyed: its handles stay stale in the next app.
        assert_eq!(taaj_ui_app_destroy(t.app), 0);
        assert_eq!(taaj_ui_app_destroy(t.app), stale);
        assert_eq!(taaj_ui_label_set_text(other, c"y".as_ptr()), stale);
        let app = taaj_ui_app_new(c"again".as_ptr());
        assert!(!app.is_null());
        assert_ne!(app, t.app);
        let fresh = taaj_ui_label_new(app, c"f".as_ptr());
        assert_eq!(taaj_ui_label_set_text(other, c"y".as_ptr()), stale);
        assert_eq!(taaj_ui_app_iterate(t.app, 0), stale);
        assert_eq!(taaj_ui_label_set_text(fresh, c"y".as_ptr()), 0);
        // A canvas outside its DRAW handler: drawing_areas_draw.
    }
}

#[test]
fn one_app_at_a_time() {
    let _t = start();
    unsafe {
        assert!(taaj_ui_app_new(c"second".as_ptr()).is_null());
        assert_eq!(taaj_ui_last_error(), Error::Busy.code());
        assert!(taaj_ui_app_new(null_mut()).is_null());
        assert_eq!(taaj_ui_last_error(), Error::Invalid.code());
    }
}

#[test]
fn kinds_are_checked() {
    let t = start();
    let k = Error::Kind.code();
    unsafe {
        let label = taaj_ui_label_new(t.app, c"x".as_ptr());
        let button = taaj_ui_button_new(t.app, c"b".as_ptr());
        let w = window(t.app, 100, 100);
        assert_eq!(taaj_ui_button_set_label(label, c"y".as_ptr()), k);
        assert_eq!(taaj_ui_label_set_text(button, c"y".as_ptr()), k);
        assert_eq!(taaj_ui_list_append(button, c"y".as_ptr()), k);
        assert_eq!(taaj_ui_list_count(label), k);
        assert_eq!(taaj_ui_check_get(button), k);
        assert_eq!(taaj_ui_entry_get_text(label, null_mut(), 0), k);
        assert_eq!(taaj_ui_text_get_text(label, null_mut(), 0), k);
        assert_eq!(taaj_ui_box_add(label, button, 0), k);
        assert_eq!(taaj_ui_scroll_set_child(label, button), k);
        assert_eq!(taaj_ui_window_set_child(label, button), k);
        assert_eq!(taaj_ui_window_set_title(label, c"t".as_ptr()), k);
        assert_eq!(taaj_ui_drawing_queue_draw(label), k);
        assert_eq!(taaj_ui_canvas_fill_rect(label, 0, 0, 1, 1), k);
        // Signals a kind never sends.
        assert_eq!(taaj_ui_signal_connect(label, Signal::Clicked as c_int, Some(record), null_mut()), k);
        assert_eq!(taaj_ui_signal_connect(button, Signal::Toggled as c_int, Some(record), null_mut()), k);
        assert_eq!(taaj_ui_signal_connect(button, Signal::Close as c_int, Some(record), null_mut()), k);
        assert_eq!(taaj_ui_signal_connect(button, 0, Some(record), null_mut()), Error::Invalid.code());
        assert_eq!(taaj_ui_signal_connect(button, Signal::Theme as c_int, Some(record), null_mut()), k);
        assert_eq!(taaj_ui_signal_connect(button, 15, Some(record), null_mut()), Error::Invalid.code());
        // A window is no child; a label takes no focus.
        let b = taaj_ui_box_new(t.app, 1, 0, 0);
        assert_eq!(taaj_ui_box_add(b, w, 0), k);
        assert_eq!(taaj_ui_widget_grab_focus(label), k);
        assert_eq!(taaj_ui_widget_set_size_request(w, 1, 1), k);
    }
}

#[test]
fn strings_in_and_out() {
    let t = start();
    unsafe {
        // Broken UTF-8 reads as U+FFFD.
        let entry = taaj_ui_entry_new(t.app, 100);
        assert_eq!(taaj_ui_entry_set_text(entry, c"a\xffb".as_ptr()), 0);
        let mut out = [0 as c_char; 16];
        assert_eq!(taaj_ui_entry_get_text(entry, out.as_mut_ptr(), out.len()), 5);
        assert_eq!(std::ffi::CStr::from_ptr(out.as_ptr()).to_bytes(), "a\u{fffd}b".as_bytes());
        // snprintf's way: the length; cut at a character's edge, ended by 0.
        assert_eq!(taaj_ui_entry_get_text(entry, null_mut(), 0), 5);
        let mut small = [0x55 as c_char; 4];
        assert_eq!(taaj_ui_entry_get_text(entry, small.as_mut_ptr(), 4), 5);
        // "a" and not half of U+FFFD's three bytes.
        assert_eq!(small[0] as u8, b'a');
        assert_eq!(small[1], 0);
        assert_eq!(small[2] as u8, 0x55, "nothing written past the 0");
        let mut one = [0x55 as c_char; 1];
        assert_eq!(taaj_ui_entry_get_text(entry, one.as_mut_ptr(), 1), 5);
        assert_eq!(one[0], 0);
        // A string with no 0 within TEXT_MAX: refused, nothing read past.
        let long = vec![b'x'; TEXT_MAX + 1];
        assert_eq!(taaj_ui_entry_set_text(entry, long.as_ptr().cast()), Error::Range.code());
        let mut fits = vec![b'x'; TEXT_MAX];
        fits.push(0);
        assert_eq!(taaj_ui_label_set_text(taaj_ui_label_new(t.app, c"".as_ptr()), fits.as_ptr().cast()), 0);
        // An entry keeps at most its max characters.
        let short = taaj_ui_entry_new(t.app, 3);
        taaj_ui_entry_set_text(short, c"abcdef".as_ptr());
        assert_eq!(taaj_ui_entry_get_text(short, null_mut(), 0), 3);
        assert!(taaj_ui_entry_new(t.app, 0).is_null());
        assert!(taaj_ui_entry_new(t.app, TEXT_MAX as u32 + 1).is_null());
        let (mut w, mut h) = (0u32, 0u32);
        assert_eq!(taaj_ui_text_size(c"abc".as_ptr(), &mut w, &mut h), 0);
        assert_eq!((w, h), (3 * CELL_WIDTH, text_height()));
        assert!(std::ffi::CStr::from_ptr(taaj_ui_strerror(-2)).to_str().unwrap().contains("destroyed"));
        assert!(std::ffi::CStr::from_ptr(taaj_ui_strerror(99)).to_str().unwrap().contains("not an error"));
    }
}

#[test]
fn containers_own_what_is_put_in_them() {
    let t = start();
    let mut destroyed: Seen = Vec::new();
    let data = &mut destroyed as *mut Seen as *mut c_void;
    unsafe {
        let outer = taaj_ui_box_new(t.app, 1, 4, 0);
        let inner = taaj_ui_box_new(t.app, 0, 4, 0);
        let a = taaj_ui_label_new(t.app, c"a".as_ptr());
        let b = taaj_ui_button_new(t.app, c"b".as_ptr());
        for widget in [outer, inner, a, b] {
            assert!(taaj_ui_signal_connect(widget, Signal::Destroy as c_int, Some(record), data) > 0);
        }
        assert_eq!(taaj_ui_box_add(inner, a, 0), 0);
        assert_eq!(taaj_ui_box_add(inner, b, 1), 0);
        assert_eq!(taaj_ui_box_add(outer, inner, 1), 0);
        // In one container only; never in itself or in what it holds.
        assert_eq!(taaj_ui_box_add(outer, a, 0), Error::Busy.code());
        assert_eq!(taaj_ui_box_add(outer, outer, 0), Error::Invalid.code());
        let loose = taaj_ui_box_new(t.app, 1, 0, 0);
        assert_eq!(taaj_ui_box_add(loose, outer, 0), 0);
        let top = taaj_ui_box_new(t.app, 1, 0, 0);
        assert_eq!(taaj_ui_box_add(inner, loose, 0), Error::Invalid.code(), "a cycle");
        assert_eq!(taaj_ui_box_add(top, top, 0), Error::Invalid.code());
        // Destroying the outer box destroys everything in it, each
        // DESTROY handler once, its handle already stale.
        destroyed.clear();
        assert_eq!(taaj_ui_widget_destroy(outer), 0);
        assert_eq!(destroyed.len(), 4);
        assert!(destroyed.iter().all(|seen| seen.0 == Signal::Destroy as i32));
        for widget in [outer, inner, a, b] {
            assert_eq!(taaj_ui_widget_set_size_request(widget, 1, 1), Error::Stale.code());
        }
        // Taken out of its container: `loose` is empty again and usable.
        assert_eq!(taaj_ui_box_add(loose, taaj_ui_label_new(t.app, c"c".as_ptr()), 0), 0);
        // A window's child replaced: the old one destroyed.
        let w = window(t.app, 100, 50);
        let first = taaj_ui_label_new(t.app, c"1".as_ptr());
        let second = taaj_ui_label_new(t.app, c"2".as_ptr());
        assert_eq!(taaj_ui_window_set_child(w, first), 0);
        assert_eq!(taaj_ui_window_set_child(w, first), 0, "the same again is nothing");
        assert_eq!(taaj_ui_window_set_child(w, second), 0);
        assert_eq!(taaj_ui_label_set_text(first, c"x".as_ptr()), Error::Stale.code());
        // The app destroyed: everything left goes, every DESTROY called.
        let last = taaj_ui_label_new(t.app, c"l".as_ptr());
        assert!(taaj_ui_signal_connect(last, Signal::Destroy as c_int, Some(record), data) > 0);
        destroyed.clear();
        assert_eq!(taaj_ui_app_destroy(t.app), 0);
        assert_eq!(destroyed.len(), 1);
        assert!(with(|_| Ok(())).is_err(), "no app left");
    }
}

#[test]
fn a_window_the_display_refuses() {
    let t = start();
    with(|state| {
        state.backend.refuse = true;
        Ok(())
    })
    .unwrap();
    unsafe {
        assert!(taaj_ui_window_new(t.app, c"w".as_ptr(), 100, 100).is_null());
        assert_eq!(taaj_ui_last_error(), Error::NoWindow.code());
        with(|state| {
            state.backend.refuse = false;
            Ok(())
        })
        .unwrap();
        assert!(taaj_ui_window_new(t.app, c"w".as_ptr(), 0, 100).is_null());
        assert_eq!(taaj_ui_last_error(), Error::Invalid.code());
        assert!(taaj_ui_window_new(t.app, c"w".as_ptr(), 100, SIDE_MAX + 1).is_null());
        for _ in 0..WINDOWS_MAX {
            window(t.app, 10, 10);
        }
        assert!(taaj_ui_window_new(t.app, c"w".as_ptr(), 10, 10).is_null());
        assert_eq!(taaj_ui_last_error(), Error::Range.code());
    }
}

#[test]
fn boxes_share_out_the_room() {
    let t = start();
    unsafe {
        let w = window(t.app, 300, 200);
        let column = taaj_ui_box_new(t.app, 1, 10, 5);
        let top = taaj_ui_label_new(t.app, c"top".as_ptr());
        let middle = taaj_ui_drawing_new(t.app, 50, 20, 0);
        let bottom = taaj_ui_button_new(t.app, c"ok".as_ptr());
        taaj_ui_box_add(column, top, 0);
        taaj_ui_box_add(column, middle, 1);
        taaj_ui_box_add(column, bottom, 0);
        taaj_ui_window_set_child(w, column);
        settle(t.app);
        let line = text_height();
        assert_eq!(rect(top), (5, 5, 290, line + 8));
        assert_eq!(rect(bottom).3, line + 16);
        // The drawing area takes what the others leave.
        let (_, my, _, mh) = rect(middle);
        assert_eq!(my, 5 + (line + 8) as i32 + 10);
        assert_eq!(my + mh as i32 + 10, rect(bottom).1);
        assert_eq!(rect(bottom).1 + rect(bottom).3 as i32, 195);
        // A request makes a widget bigger, never smaller than its text.
        assert_eq!(taaj_ui_widget_set_size_request(top, 0, 60), 0);
        settle(t.app);
        assert_eq!(rect(top).3, 60);
        // A row: side by side.
        let row = taaj_ui_box_new(t.app, 0, 0, 0);
        let left = taaj_ui_button_new(t.app, c"L".as_ptr());
        let right = taaj_ui_button_new(t.app, c"R".as_ptr());
        taaj_ui_box_add(row, left, 1);
        taaj_ui_box_add(row, right, 1);
        taaj_ui_window_set_child(w, row);
        settle(t.app);
        assert_eq!(rect(left).2 + rect(right).2, 300);
        assert_eq!(rect(right).0, rect(left).2 as i32);
    }
}

#[test]
fn a_button_clicked_calls_its_handler() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 200, 100);
        let column = taaj_ui_box_new(t.app, 1, 0, 0);
        let button = taaj_ui_button_new(t.app, c"Press".as_ptr());
        let other = taaj_ui_button_new(t.app, c"Other".as_ptr());
        taaj_ui_box_add(column, button, 0);
        taaj_ui_box_add(column, other, 0);
        taaj_ui_window_set_child(w, column);
        let id = taaj_ui_signal_connect(button, Signal::Clicked as c_int, Some(record), data);
        assert!(id > 0);
        settle(t.app);
        let (x, y) = centre(button);
        click(w, x, y);
        settle(t.app);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, Signal::Clicked as i32);
        // Pressed on it, let go elsewhere: no click.
        let (ox, oy) = centre(other);
        push(w, RawEvent::Pointer { x, y, buttons: 1 });
        push(w, RawEvent::Pointer { x: ox, y: oy, buttons: 0 });
        settle(t.app);
        assert_eq!(seen.len(), 1);
        // Enter with the focus (a press gave it): a click.
        assert_eq!(taaj_ui_widget_has_focus(button), 1);
        typed(w, "\r");
        settle(t.app);
        assert_eq!(seen.len(), 2);
        // Disconnected: nothing.
        assert_eq!(taaj_ui_signal_disconnect(button, id), 0);
        assert_eq!(taaj_ui_signal_disconnect(button, id), Error::Invalid.code());
        click(w, x, y);
        settle(t.app);
        assert_eq!(seen.len(), 2);
    }
}

#[test]
fn an_entry_typed_into() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 200, 100);
        let entry = taaj_ui_entry_new(t.app, 20);
        taaj_ui_window_set_child(w, entry);
        taaj_ui_signal_connect(entry, Signal::Changed as c_int, Some(record), data);
        taaj_ui_signal_connect(entry, Signal::Activate as c_int, Some(record), data);
        // The first widget taking the focus has it.
        assert_eq!(taaj_ui_widget_has_focus(entry), 1);
        typed(w, "héllo");
        typed(w, "\x7f\r");
        settle(t.app);
        let signals: Vec<i32> = seen.iter().map(|s| s.0).collect();
        assert_eq!(signals, [3, 3, 3, 3, 3, 3, 4]);
        let mut out = [0 as c_char; 32];
        taaj_ui_entry_get_text(entry, out.as_mut_ptr(), out.len());
        assert_eq!(std::ffi::CStr::from_ptr(out.as_ptr()).to_str().unwrap(), "héll");
    }
}

#[test]
fn tab_moves_the_focus_and_space_toggles() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 200, 150);
        let column = taaj_ui_box_new(t.app, 1, 0, 0);
        let entry = taaj_ui_entry_new(t.app, 20);
        let label = taaj_ui_label_new(t.app, c"no focus".as_ptr());
        let check = taaj_ui_check_new(t.app, c"Bold".as_ptr(), 0);
        let button = taaj_ui_button_new(t.app, c"b".as_ptr());
        for widget in [entry, label, check, button] {
            taaj_ui_box_add(column, widget, 0);
        }
        taaj_ui_window_set_child(w, column);
        taaj_ui_signal_connect(check, Signal::Toggled as c_int, Some(record), data);
        typed(w, "\t");
        settle(t.app);
        assert_eq!(taaj_ui_widget_has_focus(check), 1, "the label passed over");
        typed(w, " ");
        settle(t.app);
        assert_eq!(seen.last().map(|s| (s.0, s.2)), Some((2, 1)));
        assert_eq!(taaj_ui_check_get(check), 1);
        // Shift+Tab back.
        push(w, RawEvent::KeyCode { code: 42, down: true, modifiers: crate::protocol::SHIFT });
        typed(w, "\t");
        push(w, RawEvent::KeyCode { code: 42, down: false, modifiers: 0 });
        settle(t.app);
        assert_eq!(taaj_ui_widget_has_focus(entry), 1);
        // Round from the last to the first.
        taaj_ui_widget_grab_focus(button);
        typed(w, "\t");
        settle(t.app);
        assert_eq!(taaj_ui_widget_has_focus(entry), 1);
        // A click on the check box toggles it; set says nothing.
        let (x, y) = centre(check);
        click(w, x, y);
        settle(t.app);
        assert_eq!(taaj_ui_check_get(check), 0);
        assert_eq!(seen.len(), 2);
        taaj_ui_check_set(check, 1);
        settle(t.app);
        assert_eq!(seen.len(), 2);
        // A widget in no window takes no focus.
        let loose = taaj_ui_button_new(t.app, c"loose".as_ptr());
        assert_eq!(taaj_ui_widget_grab_focus(loose), Error::Invalid.code());
        assert_eq!(taaj_ui_widget_has_focus(loose), 0);
    }
}

#[test]
fn a_list_of_rows() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 200, 200);
        let list = taaj_ui_list_new(t.app);
        taaj_ui_window_set_child(w, list);
        taaj_ui_signal_connect(list, Signal::Selected as c_int, Some(record), data);
        taaj_ui_signal_connect(list, Signal::Activate as c_int, Some(record), data);
        assert_eq!(taaj_ui_list_selected(list), -1);
        for (n, row) in ["one", "two", "three"].iter().enumerate() {
            assert_eq!(taaj_ui_list_append(list, s(row).as_ptr()), n as c_int);
        }
        assert_eq!(taaj_ui_list_count(list), 3);
        assert_eq!(taaj_ui_list_select(list, 2), 0);
        assert_eq!(taaj_ui_list_select(list, 3), Error::Range.code());
        assert_eq!(taaj_ui_list_select(list, -1), Error::Range.code());
        // Appending keeps the selection where it was.
        taaj_ui_list_append(list, c"four".as_ptr());
        assert_eq!(taaj_ui_list_selected(list), 2);
        // Removing a row before it moves it with its row.
        assert_eq!(taaj_ui_list_remove(list, 0), 0);
        assert_eq!(taaj_ui_list_selected(list), 1);
        let mut out = [0 as c_char; 16];
        assert_eq!(taaj_ui_list_get(list, 1, out.as_mut_ptr(), 16), 5);
        assert_eq!(std::ffi::CStr::from_ptr(out.as_ptr()).to_str().unwrap(), "three");
        assert_eq!(taaj_ui_list_get(list, 3, out.as_mut_ptr(), 16), Error::Range.code());
        assert_eq!(taaj_ui_list_set(list, 0, c"TWO".as_ptr()), 0);
        assert_eq!(taaj_ui_list_set(list, 9, c"x".as_ptr()), Error::Range.code());
        // Keys: Down selects, Enter activates.
        assert!(seen.is_empty(), "the program's own changes say nothing");
        taaj_ui_widget_grab_focus(list);
        typed(w, "\x1b[B");
        typed(w, "\r");
        settle(t.app);
        assert_eq!(seen.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(5, 2), (4, 2)]);
        // A click on a row selects it; on the selected one activates.
        let (x, y, _, _) = rect(list);
        click(w, x + 10, y + 5);
        click(w, x + 10, y + 5);
        settle(t.app);
        assert_eq!(seen[2..].iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(5, 0), (4, 0)]);
        // The last row removed: the selection on the new last.
        taaj_ui_list_select(list, 2);
        taaj_ui_list_remove(list, 2);
        assert_eq!(taaj_ui_list_selected(list), 1);
        assert_eq!(taaj_ui_list_clear(list), 0);
        assert_eq!(taaj_ui_list_selected(list), -1);
        assert_eq!(taaj_ui_list_remove(list, 0), Error::Range.code());
    }
}

#[test]
fn a_list_holds_at_most_items_max() {
    let t = start();
    unsafe {
        let list = taaj_ui_list_new(t.app);
        for _ in 0..ITEMS_MAX {
            assert!(taaj_ui_list_append(list, c"r".as_ptr()) >= 0);
        }
        assert_eq!(taaj_ui_list_append(list, c"r".as_ptr()), Error::Range.code());
        assert_eq!(taaj_ui_list_count(list), ITEMS_MAX as c_int);
    }
}

#[test]
fn a_text_view_edited() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 300, 200);
        let text = taaj_ui_text_new(t.app);
        taaj_ui_window_set_child(w, text);
        taaj_ui_signal_connect(text, Signal::Changed as c_int, Some(record), data);
        assert_eq!(taaj_ui_text_set_text(text, c"first\r\nsecond".as_ptr()), 0);
        assert!(seen.is_empty());
        // At the start: type, a new line, then to the end of the text.
        typed(w, "A\r");
        typed(w, "\x1b[B\x1b[F!");
        settle(t.app);
        let mut out = [0 as c_char; 64];
        let length = taaj_ui_text_get_text(text, out.as_mut_ptr(), out.len());
        assert_eq!(std::ffi::CStr::from_ptr(out.as_ptr()).to_str().unwrap(), "A\nfirst\nsecond!");
        assert_eq!(length, 15);
        assert_eq!(seen.len(), 3);
        // Backspace at a line's start joins it to the one before.
        typed(w, "\x1b[H\x7f");
        settle(t.app);
        taaj_ui_text_get_text(text, out.as_mut_ptr(), out.len());
        assert_eq!(std::ffi::CStr::from_ptr(out.as_ptr()).to_str().unwrap(), "A\nfirstsecond!");
        // Keys it does not take go to the window's KEY handlers.
        taaj_ui_signal_connect(w, Signal::Key as c_int, Some(record), data);
        typed(w, "\x13"); // Ctrl+S
        settle(t.app);
        assert_eq!(seen.last().map(|s| (s.0, s.3)), Some((Signal::Key as i32, 's' as u32)));
    }
}

#[test]
fn text_view_keys() {
    let mut view = TextView::new();
    view.set_rect(Rect::new(0, 0, 200, 100));
    view.set_text("ab\ncd");
    assert_eq!(view.key(Key::End, false), (true, false));
    assert_eq!(view.key(Key::Delete, false), (true, true));
    assert_eq!(view.text(), "abcd");
    view.key(Key::End, false);
    assert_eq!(view.key(Key::Delete, false), (true, false), "nothing after the last line's end");
    view.key(Key::Home, false);
    view.key(Key::Enter, false);
    assert_eq!((view.text().as_str(), view.cursor()), ("\nabcd", (1, 0)));
    view.key(Key::Left, false);
    assert_eq!(view.cursor(), (0, 0));
    view.key(Key::Right, false);
    view.key(Key::Right, false);
    assert_eq!(view.cursor(), (1, 1));
    assert_eq!(view.key(Key::Control(b's'), false), (false, false));
    // Many lines: the view follows the cursor down, and the wheel moves it.
    let lines: Vec<String> = (0..50).map(|n| n.to_string()).collect();
    view.set_text(&lines.join("\n"));
    view.key(Key::PageDown, false);
    view.key(Key::PageDown, false);
    assert!(view.top() > 0);
    view.wheel(100);
    assert_eq!(view.top(), 0);
    view.wheel(-100);
    assert!(view.top() > 40);
    // At most TEXT_MAX characters.
    view.set_text(&"x".repeat(TEXT_MAX + 10));
    assert_eq!(view.text().len(), TEXT_MAX);
    assert_eq!(view.key(Key::Char('y'), false), (true, false));
}

/// The DRAW handler's test: fills its area red, a white line, says what
/// it saw - and keeps the canvas to try after.
static LAST_CANVAS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn paint(_widget: *mut c_void, event: *const CEvent, data: *mut c_void) {
    let event = unsafe { &*event };
    let seen = unsafe { &mut *(data as *mut Seen) };
    seen.push((event.signal, event.index, 0, 0, event.width as i32, event.height as i32, 0));
    let canvas = event.canvas;
    unsafe {
        LAST_CANVAS.store(canvas as usize, Relaxed);
        assert_eq!(taaj_ui_canvas_set_color(canvas, 0xFF0000), 0);
        assert_eq!(taaj_ui_canvas_fill_rect(canvas, 0, 0, event.width, event.height), 0);
        taaj_ui_canvas_set_color(canvas, 0xFFFFFF);
        assert_eq!(taaj_ui_canvas_line(canvas, 0, 0, 9, 9), 0);
        // Far off the area: clipped, never a crash.
        assert_eq!(taaj_ui_canvas_line(canvas, i32::MIN, i32::MIN, i32::MAX, i32::MAX), 0);
        assert_eq!(taaj_ui_canvas_fill_rect(canvas, i32::MAX, i32::MIN, u32::MAX, u32::MAX), 0);
        assert_eq!(taaj_ui_canvas_stroke_rect(canvas, 20, 20, 10, 10, 0), Error::Invalid.code());
        assert_eq!(taaj_ui_canvas_stroke_rect(canvas, 20, 20, 10, 10, 2), 0);
        // Every role (k275-theme-1); one past them, or below, refused.
        assert_eq!(taaj_ui_canvas_set_theme_color(canvas, 14), Error::Invalid.code());
        assert_eq!(taaj_ui_canvas_set_theme_color(canvas, -1), Error::Invalid.code());
        assert_eq!(taaj_ui_canvas_set_theme_color(canvas, 13), 0);
        // A canvas is no widget: its theme is asked of the drawing area.
        let mut rgb = 0;
        assert_eq!(taaj_ui_theme_color(canvas.cast(), 1, &mut rgb), Error::Kind.code());
        assert_eq!(taaj_ui_canvas_set_theme_color(canvas, 1), 0);
        assert!(taaj_ui_canvas_text(canvas, 30, 2, c"Hi".as_ptr()) > 0);
        // A picture: one green pixel, opaque; one transparent.
        let pixels: [u8; 8] = [0, 255, 0, 255, 0, 0, 255, 0];
        assert_eq!(taaj_ui_canvas_image(canvas, 40, 40, 2, 1, pixels.as_ptr(), 8), 0);
        assert_eq!(taaj_ui_canvas_image(canvas, 40, 40, 2, 1, pixels.as_ptr(), 7), Error::Invalid.code(), "stride under width * 4");
        assert_eq!(taaj_ui_canvas_image(canvas, 40, 40, 2, 1, null_mut(), 8), Error::Invalid.code());
        assert_eq!(taaj_ui_canvas_image(canvas, -100, -100, 2, 1, pixels.as_ptr(), 8), 0);
    }
}

#[test]
fn drawing_areas_draw() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 100, 100);
        let column = taaj_ui_box_new(t.app, 1, 0, 0);
        let label = taaj_ui_label_new(t.app, c"x".as_ptr());
        let area = taaj_ui_drawing_new(t.app, 60, 60, 1);
        taaj_ui_box_add(column, label, 0);
        taaj_ui_box_add(column, area, 1);
        taaj_ui_window_set_child(w, column);
        taaj_ui_signal_connect(area, Signal::Draw as c_int, Some(paint), data);
        taaj_ui_signal_connect(area, Signal::Pointer as c_int, Some(record), data);
        settle(t.app);
        assert_eq!(seen.len(), 1);
        let (ax, ay, aw, ah) = rect(area);
        assert_eq!((seen[0].4, seen[0].5), (aw as i32, ah as i32));
        let red = Format::XRGB8888.pixel(255, 0, 0);
        let white = Format::XRGB8888.pixel(255, 255, 255);
        assert_eq!(pixel(w, ax as u32 + 5, ay as u32 + 2), red);
        assert_eq!(pixel(w, ax as u32 + 5, ay as u32 + 5), white, "the line's middle");
        assert_eq!(pixel(w, ax as u32 + 40, ay as u32 + 40), Format::XRGB8888.pixel(0, 255, 0));
        assert_eq!(pixel(w, ax as u32 + 41, ay as u32 + 40), red, "a transparent pixel leaves what was there");
        assert_eq!(pixel(w, ax as u32 + 20, ay as u32 + 20), white, "the stroke");
        assert_eq!(pixel(w, ax as u32 + 24, ay as u32 + 26), red, "inside the stroke (off the diagonal)");
        // The canvas outside its handler: stale.
        assert_eq!(taaj_ui_canvas_fill_rect(LAST_CANVAS.load(Relaxed) as *mut c_void, 0, 0, 1, 1), Error::Stale.code());
        // Kept, not drawn again, until asked or resized.
        settle(t.app);
        assert_eq!(seen.len(), 1);
        taaj_ui_drawing_queue_draw(area);
        settle(t.app);
        assert_eq!(seen.len(), 2);
        push(w, RawEvent::Resize { width: 120, height: 130 });
        settle(t.app);
        assert_eq!(seen.len(), 3);
        assert_eq!(rect(area).2, 120);
        // The pointer, in the area's own place; a press gives it the focus.
        push(w, RawEvent::Pointer { x: ax + 7, y: ay + 9, buttons: 1 });
        push(w, RawEvent::Wheel { x: ax + 7, y: ay + 9, clicks: -2 });
        settle(t.app);
        let pointer: Vec<_> = seen.iter().filter(|s| s.0 == Signal::Pointer as i32).map(|s| (s.4, s.5, s.6)).collect();
        assert_eq!(pointer, [(7, 9, 0), (7, 9, -2)]);
        assert_eq!(taaj_ui_widget_has_focus(area), 1);
        // A new theme: drawn again in it.
        push(w, RawEvent::Contrast(true));
        settle(t.app);
        assert_eq!(seen.iter().filter(|s| s.0 == Signal::Draw as i32).count(), 4);
    }
}

extern "C" fn destroy_own(widget: *mut c_void, _event: *const CEvent, _data: *mut c_void) {
    assert_eq!(taaj_ui_widget_destroy(widget), 0);
}

#[test]
fn a_drawing_area_destroyed_in_its_own_handler() {
    let t = start();
    let w = window(t.app, 50, 50);
    let area = taaj_ui_drawing_new(t.app, 10, 10, 0);
    taaj_ui_window_set_child(w, area);
    taaj_ui_signal_connect(area, Signal::Draw as c_int, Some(destroy_own), null_mut());
    settle(t.app);
    assert_eq!(taaj_ui_drawing_queue_draw(area), Error::Stale.code());
    assert_eq!(with(|state| Ok(state.objects.live())).unwrap(), 1, "the window alone: no canvas left behind");
}

/// A handler that calls back in: what may be called and what not.
static REENTERED: [AtomicI32; 4] = [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0)];

extern "C" fn reenter(widget: *mut c_void, _event: *const CEvent, app: *mut c_void) {
    unsafe {
        REENTERED[0].store(taaj_ui_button_set_label(widget, c"Done".as_ptr()), Relaxed);
        REENTERED[1].store(taaj_ui_app_iterate(app, 0), Relaxed);
        REENTERED[2].store(taaj_ui_app_destroy(app), Relaxed);
        REENTERED[3].store(taaj_ui_app_run(app), Relaxed);
    }
}

#[test]
fn handlers_may_call_in_but_not_run_the_loop() {
    let t = start();
    unsafe {
        let w = window(t.app, 100, 50);
        let button = taaj_ui_button_new(t.app, c"Go".as_ptr());
        taaj_ui_window_set_child(w, button);
        taaj_ui_signal_connect(button, Signal::Clicked as c_int, Some(reenter), t.app);
        typed(w, " ");
        settle(t.app);
        assert_eq!(REENTERED.each_ref().map(|r| r.load(Relaxed)), [0, Error::Busy.code(), Error::Busy.code(), Error::Busy.code()]);
        let label = with(|state| match &state.object(Handle(button as u64))?.kind {
            Kind::Button(data) => Ok(data.label.clone()),
            _ => Err(Error::Kind),
        });
        assert_eq!(label.unwrap(), "Done");
    }
}

#[test]
fn the_state_is_never_taken_twice() {
    let t = start();
    // As another thread would find it, mid-call.
    let inner = with(|_| Ok(unsafe { taaj_ui_label_new(t.app, c"x".as_ptr()) } as usize));
    assert_eq!(inner.unwrap(), 0);
    assert_eq!(taaj_ui_last_error(), Error::Busy.code());
}

static TICKS: AtomicI32 = AtomicI32::new(0);

extern "C" fn tick(data: *mut c_void) -> c_int {
    let ticks = TICKS.fetch_add(1, Relaxed) + 1;
    // Again until the third.
    c_int::from(ticks < 3 && data.is_null())
}

#[test]
fn timers_run_when_due() {
    let t = start();
    {
        TICKS.store(0, Relaxed);
        let _w = window(t.app, 10, 10);
        assert_eq!(taaj_ui_timer_add(t.app, 0, Some(tick), null_mut()), Error::Invalid.code());
        let id = taaj_ui_timer_add(t.app, 100, Some(tick), null_mut());
        assert!(id > 0);
        // The fake clock moves by each wait: the loop waits for the timer.
        assert_eq!(taaj_ui_app_iterate(t.app, 50), 0);
        assert_eq!(TICKS.load(Relaxed), 0, "never early");
        assert_eq!(taaj_ui_app_iterate(t.app, -1), 1);
        assert_eq!(TICKS.load(Relaxed), 1);
        taaj_ui_app_iterate(t.app, -1);
        taaj_ui_app_iterate(t.app, -1);
        assert_eq!(TICKS.load(Relaxed), 3);
        // It said stop: gone.
        assert_eq!(taaj_ui_timer_remove(t.app, id), Error::Invalid.code());
        let id = taaj_ui_timer_add(t.app, 10, Some(tick), core::ptr::dangling_mut());
        assert_eq!(taaj_ui_timer_remove(t.app, id), 0);
        taaj_ui_app_iterate(t.app, 50);
        assert_eq!(TICKS.load(Relaxed), 3);
        for _ in 0..TIMERS_MAX {
            assert!(taaj_ui_timer_add(t.app, 1000, Some(tick), null_mut()) > 0);
        }
        assert_eq!(taaj_ui_timer_add(t.app, 1000, Some(tick), null_mut()), Error::Range.code());
    }
}

extern "C" fn keep_open(_widget: *mut c_void, event: *const CEvent, data: *mut c_void) {
    unsafe {
        assert_eq!((*event).signal, Signal::Close as i32);
        *(data as *mut c_int) += 1;
    }
}

#[test]
fn the_close_box() {
    let t = start();
    unsafe {
        // With a handler: it decides (here, stays open).
        let mut closes: c_int = 0;
        let kept = window(t.app, 10, 10);
        taaj_ui_signal_connect(kept, Signal::Close as c_int, Some(keep_open), &mut closes as *mut c_int as *mut c_void);
        push(kept, RawEvent::Close);
        settle(t.app);
        assert_eq!(closes, 1);
        assert_eq!(taaj_ui_window_set_title(kept, c"still".as_ptr()), 0);
        // Without: destroyed, and run returns when none is left.
        assert_eq!(taaj_ui_widget_destroy(kept), 0);
        let w = window(t.app, 10, 10);
        push(w, RawEvent::Close);
        assert_eq!(taaj_ui_app_run(t.app), 0);
        assert_eq!(taaj_ui_window_set_title(w, c"gone".as_ptr()), Error::Stale.code());
        // The display gone: the window too.
        let w = window(t.app, 10, 10);
        let id = backend_id(w);
        with(|state| {
            state.backend.windows[id].gone = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(taaj_ui_app_run(t.app), 0);
        assert_eq!(taaj_ui_window_set_title(w, c"gone".as_ptr()), Error::Stale.code());
        // Quit: run returns with the window still there.
        let w = window(t.app, 10, 10);
        taaj_ui_app_quit(t.app);
        assert_eq!(taaj_ui_app_run(t.app), 0);
        assert_eq!(taaj_ui_window_set_title(w, c"here".as_ptr()), 0);
    }
}

#[test]
fn a_scroll_area_scrolls_its_content() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 200, 100);
        let area = taaj_ui_scroll_new(t.app);
        let column = taaj_ui_box_new(t.app, 1, 0, 0);
        let mut buttons = Vec::new();
        for n in 0..10 {
            let b = taaj_ui_button_new(t.app, s(&format!("b{n}")).as_ptr());
            taaj_ui_box_add(column, b, 0);
            buttons.push(b);
        }
        assert_eq!(taaj_ui_scroll_set_child(area, column), 0);
        taaj_ui_window_set_child(w, area);
        let last = buttons[9];
        taaj_ui_signal_connect(last, Signal::Clicked as c_int, Some(record), data);
        settle(t.app);
        // The last button is below the area; the wheel brings it up.
        let (_, y, _, h) = rect(last);
        assert!(y >= 100);
        push(w, RawEvent::Wheel { x: 50, y: 50, clicks: -20 });
        settle(t.app);
        let (x, y, width, h2) = rect(last);
        assert_eq!(h2, h);
        assert!(y >= 0 && y + h as i32 <= 100, "in sight: {y}");
        assert!(width <= 200 - SCROLL_BAR, "room left for the bar");
        let offset = with(|state| Ok(scroll_offset(state.object(Handle(area as u64))?).unwrap())).unwrap();
        assert!(offset > 0);
        // A click where it now is reaches it.
        click(w, x + 5, y + 5);
        settle(t.app);
        assert_eq!(seen.len(), 1);
        // Scrolled back by a press on the bar's track above the thumb.
        let before = offset;
        click(w, 200 - 3, 2);
        settle(t.app);
        let after = with(|state| Ok(scroll_offset(state.object(Handle(area as u64))?).unwrap())).unwrap();
        assert!(after < before);
        assert_eq!(seen.len(), 1, "the bar is not the button");
    }
}

#[test]
fn objects_are_bounded() {
    let t = start();
    unsafe {
        let mut made = 0;
        loop {
            let label = taaj_ui_label_new(t.app, c"".as_ptr());
            if label.is_null() {
                break;
            }
            made += 1;
        }
        assert_eq!(made, OBJECTS_MAX);
        assert_eq!(taaj_ui_last_error(), Error::Range.code());
    }
}

#[test]
fn clipped_lines_stay_on_the_surface() {
    let mut pixels = vec![0u32; 20 * 10];
    {
        let mut surface = Surface::new(&mut pixels, 20, 10, 20).unwrap();
        line(&mut surface, 1, -100, 5, 100, 5);
        line(&mut surface, 1, i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        line(&mut surface, 1, 50, 50, 60, 60);
    }
    assert!((0..20).all(|x| pixels[5 * 20 + x] == 1), "the horizontal line across");
    assert_eq!(pixels[0], 1, "the diagonal through the corner");
}

/// The clip itself, before any pixel: a line from far outside is cut to
/// the surface's edges, so drawing it takes a surface's worth of steps,
/// not 2^32 (the test above would pass without the clip, only slowly -
/// mutation 13 in the journal).
#[test]
fn lines_are_clipped_before_they_are_drawn() {
    let bounds = Rect::new(0, 0, 20, 10);
    let inside = |(x0, y0, x1, y1): (i64, i64, i64, i64)| [x0, x1].iter().all(|x| (0..20).contains(x)) && [y0, y1].iter().all(|y| (0..10).contains(y));
    let far = clip_line(bounds, i64::from(i32::MAX), i64::from(i32::MAX), i64::from(i32::MIN), i64::from(i32::MIN)).expect("through the surface");
    assert!(inside(far), "{far:?}");
    let across = clip_line(bounds, -100, 5, 100, 5).expect("across");
    assert_eq!(across, (0, 5, 19, 5));
    assert_eq!(clip_line(bounds, 50, 50, 60, 60), None);
    assert_eq!(clip_line(bounds, 2, 3, 4, 5), Some((2, 3, 4, 5)));
}

/// notes.c's window, made as it makes it: where its sketch lands is
/// where gui-test.sh presses (taajui/c/notes.c says the same at start).
#[test]
fn the_notes_window_is_laid_out_where_the_boot_test_presses() {
    let t = start();
    unsafe {
        let a = t.app;
        let w = window(a, 520, 340);
        let row = taaj_ui_box_new(a, 0, 8, 8);
        let left = taaj_ui_box_new(a, 1, 6, 0);
        let right = taaj_ui_box_new(a, 1, 6, 0);
        let list = taaj_ui_list_new(a);
        let title = taaj_ui_entry_new(a, 32);
        let buttons = taaj_ui_box_new(a, 0, 6, 0);
        let text = taaj_ui_text_new(a);
        let under = taaj_ui_box_new(a, 0, 8, 0);
        let check = taaj_ui_check_new(a, c"Bars".as_ptr(), 1);
        let status = taaj_ui_label_new(a, c"".as_ptr());
        let sketch = taaj_ui_drawing_new(a, 0, 80, 0);
        taaj_ui_box_add(buttons, taaj_ui_button_new(a, c"New".as_ptr()), 1);
        taaj_ui_box_add(buttons, taaj_ui_button_new(a, c"Delete".as_ptr()), 1);
        taaj_ui_box_add(left, list, 1);
        taaj_ui_box_add(left, title, 0);
        taaj_ui_box_add(left, buttons, 0);
        taaj_ui_box_add(under, check, 0);
        taaj_ui_box_add(under, status, 1);
        taaj_ui_box_add(right, text, 1);
        taaj_ui_box_add(right, under, 0);
        taaj_ui_box_add(right, sketch, 0);
        taaj_ui_box_add(row, left, 0);
        taaj_ui_box_add(row, right, 1);
        taaj_ui_window_set_child(w, row);
        settle(a);
        assert_eq!(rect(sketch), (216, 252, 296, 80));
        assert_eq!(taaj_ui_widget_has_focus(list), 1, "the list first: Tab goes to the title next");
        typed(w, "\t");
        settle(a);
        assert_eq!(taaj_ui_widget_has_focus(title), 1);
    }
}

// ---- copy and paste (k275-capi-2) ----------------------------------------------------

/// What the backend offered the clipboard, as text.
fn offers() -> Vec<String> {
    with(|state| Ok(state.backend.offers.iter().map(|(_, text)| String::from_utf8_lossy(text).into_owned()).collect())).unwrap()
}

fn entry_text(entry: *mut c_void) -> String {
    let mut out = vec![0 as c_char; 70000];
    let length = unsafe { taaj_ui_entry_get_text(entry, out.as_mut_ptr(), out.len()) };
    assert!(length >= 0);
    unsafe { std::ffi::CStr::from_ptr(out.as_ptr()) }.to_str().unwrap().to_owned()
}

fn view_text(view: *mut c_void) -> String {
    let mut out = vec![0 as c_char; 70000];
    let length = unsafe { taaj_ui_text_get_text(view, out.as_mut_ptr(), out.len()) };
    assert!(length >= 0);
    unsafe { std::ffi::CStr::from_ptr(out.as_ptr()) }.to_str().unwrap().to_owned()
}

/// Shift held (as the display says it, with each key code).
fn shift(window: *mut c_void, held: bool) {
    push(window, RawEvent::KeyCode { code: 42, down: held, modifiers: if held { crate::protocol::SHIFT } else { 0 } });
}

#[test]
fn an_entry_copies_cuts_and_pastes() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 300, 60);
        let entry = taaj_ui_entry_new(t.app, 20);
        taaj_ui_window_set_child(w, entry);
        taaj_ui_signal_connect(entry, Signal::Changed as c_int, Some(record), data);
        // The window's own handlers are not asked while an entry answers.
        taaj_ui_signal_connect(w, Signal::Copy as c_int, Some(record), data);
        taaj_ui_signal_connect(w, Signal::Paste as c_int, Some(record), data);
        typed(w, "hello world");
        settle(t.app);
        seen.clear();
        // Nothing selected: no answer at all (the protocol's rule).
        push(w, RawEvent::Copy);
        settle(t.app);
        assert!(offers().is_empty());
        assert!(seen.is_empty(), "the window's COPY is not asked while the entry has the focus: {seen:?}");
        // Shift+Left five times: "world" selected, copied.
        shift(w, true);
        typed(w, "\x1b[D\x1b[D\x1b[D\x1b[D\x1b[D");
        shift(w, false);
        push(w, RawEvent::Copy);
        settle(t.app);
        assert_eq!(offers(), ["world"]);
        assert!(seen.is_empty(), "a copy changes nothing");
        // A cut: offered again, taken out, CHANGED once.
        push(w, RawEvent::Cut);
        settle(t.app);
        assert_eq!(offers(), ["world", "world"]);
        assert_eq!(entry_text(entry), "hello ");
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [Signal::Changed as i32]);
        // A paste: one line - a line end and a tab are spaces, other
        // control characters left out - cut to the entry's 20.
        seen.clear();
        push(w, RawEvent::Paste(b"one\ntwo\tthree\x01 and much more".to_vec()));
        settle(t.app);
        assert_eq!(entry_text(entry), "hello one two three ");
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [Signal::Changed as i32]);
        // Over a selection (Ctrl+A: all of it); broken UTF-8 as U+FFFD.
        typed(w, "\x01");
        push(w, RawEvent::Paste(b"ok\xFF".to_vec()));
        settle(t.app);
        assert_eq!(entry_text(entry), "ok\u{FFFD}");
        // A full entry and nothing selected: the paste changes nothing.
        seen.clear();
        taaj_ui_entry_set_text(entry, c"01234567890123456789".as_ptr());
        push(w, RawEvent::Paste(b"more".to_vec()));
        settle(t.app);
        assert_eq!(entry_text(entry), "01234567890123456789");
        assert!(seen.is_empty(), "no CHANGED for nothing changed");
        // The display gone: a cut takes nothing out.
        typed(w, "\x01");
        with(|state| {
            state.backend.refuse_offers = true;
            Ok(())
        })
        .unwrap();
        push(w, RawEvent::Cut);
        settle(t.app);
        assert_eq!(entry_text(entry), "01234567890123456789", "a cut the display did not take keeps the text");
    }
}

#[test]
fn a_text_view_copies_cuts_and_pastes() {
    let t = start();
    unsafe {
        let w = window(t.app, 300, 200);
        let view = taaj_ui_text_new(t.app);
        taaj_ui_window_set_child(w, view);
        taaj_ui_text_set_text(view, c"milk\neggs\nbread".as_ptr());
        // Ctrl+A, copy: every line.
        typed(w, "\x01");
        push(w, RawEvent::Copy);
        settle(t.app);
        assert_eq!(offers(), ["milk\neggs\nbread"]);
        // From "k" of milk to "e" of eggs, by Shift and the arrows: the
        // cursor to (0, 3), then Shift+Down.
        typed(w, "\x1b[H\x1b[A\x1b[A\x1b[A\x1b[C\x1b[C\x1b[C");
        shift(w, true);
        typed(w, "\x1b[B");
        shift(w, false);
        push(w, RawEvent::Cut);
        settle(t.app);
        assert_eq!(offers()[1], "k\negg");
        assert_eq!(view_text(view), "mils\nbread");
        // A paste of lines in the middle of one.
        push(w, RawEvent::Paste(b"A\r\nB\nC".to_vec()));
        settle(t.app);
        assert_eq!(view_text(view), "milA\nB\nCs\nbread");
        // Typing over a selection replaces it: Shift+Left twice from
        // "C|s" selects "\nC" (back over the line end).
        shift(w, true);
        typed(w, "\x1b[D\x1b[D");
        shift(w, false);
        typed(w, "x");
        settle(t.app);
        assert_eq!(view_text(view), "milA\nBxs\nbread");
    }
}

#[test]
fn text_view_selection_counts_its_characters() {
    let mut view = TextView::new();
    view.set_rect(Rect::new(0, 0, 200, 100));
    view.set_text("ab\ncd\nef");
    assert_eq!(view.selected_text(), None);
    view.key(Key::Control(b'a'), false);
    assert_eq!(view.selected_text().as_deref(), Some("ab\ncd\nef"));
    assert!(view.delete_selection());
    assert_eq!((view.text().as_str(), view.cursor()), ("", (0, 0)));
    assert!(!view.delete_selection(), "nothing left to take");
    // Its line ends counted out too: the whole TEXT_MAX fits again.
    assert!(view.insert(&"z".repeat(TEXT_MAX + 1)));
    assert_eq!(view.text().chars().count(), TEXT_MAX);
    // The count of characters kept right: TEXT_MAX is reached exactly.
    view.set_text(&"x".repeat(TEXT_MAX - 5));
    view.key(Key::Home, false);
    view.key(Key::Right, true);
    view.key(Key::Right, true);
    assert!(view.delete_selection());
    assert!(view.insert("1234567890"));
    assert_eq!(view.text().chars().count(), TEXT_MAX, "two out, seven in");
    assert!(view.text().starts_with("1234567x"));
    assert!(!view.insert("more"), "full: a paste changes nothing");
    // Backspace takes only the selection.
    view.set_text("abc");
    view.key(Key::End, false);
    view.key(Key::Left, true);
    assert_eq!(view.key(Key::Backspace, false), (true, true));
    assert_eq!(view.text(), "ab");
    // A move without Shift drops the selection.
    view.key(Key::Left, true);
    view.key(Key::Right, false);
    assert_eq!(view.selected_text(), None);
    // A selection across a line end, backwards: the same text.
    view.set_text("ab\ncd");
    view.key(Key::Down, false);
    view.key(Key::End, false);
    view.key(Key::Up, true);
    view.key(Key::Home, true);
    assert_eq!(view.selected_text().as_deref(), Some("ab\ncd"));
    // A big paste is linear: 64 KiB of lines into the middle of a line.
    view.set_text("ab");
    view.key(Key::Right, false);
    let big = "y\n".repeat(TEXT_MAX / 2);
    assert!(view.insert(&big));
    assert_eq!(view.text().chars().count(), TEXT_MAX);
}

/// What the clipboard handlers got back from the calls they made.
static ANSWERS: Mutex<Vec<c_int>> = Mutex::new(Vec::new());
static PASTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn answers() -> Vec<c_int> {
    std::mem::take(&mut *ANSWERS.lock().unwrap())
}

extern "C" fn offer_twice(window: *mut c_void, event: *const CEvent, _data: *mut c_void) {
    let event = unsafe { &*event };
    let mut answers = ANSWERS.lock().unwrap();
    answers.push(event.signal);
    answers.push(unsafe { taaj_ui_clipboard_offer_text(window, c"from C é".as_ptr()) });
    answers.push(unsafe { taaj_ui_clipboard_offer_text(window, c"again".as_ptr()) });
}

/// The display refuses the first offer; the ask stays open, so a
/// second try is taken.
extern "C" fn offer_refused_then_taken(window: *mut c_void, _event: *const CEvent, _data: *mut c_void) {
    let set = |refuse| {
        with(|state| {
            state.backend.refuse_offers = refuse;
            Ok(())
        })
        .unwrap()
    };
    set(true);
    let first = unsafe { taaj_ui_clipboard_offer_text(window, c"lost".as_ptr()) };
    set(false);
    let second = unsafe { taaj_ui_clipboard_offer_text(window, c"kept".as_ptr()) };
    ANSWERS.lock().unwrap().extend([first, second]);
}

extern "C" fn read_paste(window: *mut c_void, event: *const CEvent, _data: *mut c_void) {
    let event = unsafe { &*event };
    let length = unsafe { taaj_ui_clipboard_paste_text(window, null_mut(), 0) };
    let mut buffer = vec![0 as c_char; 6];
    let short = unsafe { taaj_ui_clipboard_paste_text(window, buffer.as_mut_ptr(), buffer.len()) };
    let short_text = unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) }.to_str().unwrap().to_owned();
    let mut whole = vec![0 as c_char; length.max(0) as usize + 1];
    unsafe { taaj_ui_clipboard_paste_text(window, whole.as_mut_ptr(), whole.len()) };
    let whole = unsafe { std::ffi::CStr::from_ptr(whole.as_ptr()) }.to_str().unwrap().to_owned();
    ANSWERS.lock().unwrap().extend([event.signal, length, short]);
    PASTED.lock().unwrap().extend([short_text, whole]);
}

extern "C" fn destroy_it(widget: *mut c_void, _event: *const CEvent, _data: *mut c_void) {
    ANSWERS.lock().unwrap().push(taaj_ui_widget_destroy(widget));
}

#[test]
fn the_window_answers_a_copy_when_no_text_has_the_focus() {
    let t = start();
    answers();
    unsafe {
        let w = window(t.app, 200, 60);
        let button = taaj_ui_button_new(t.app, c"B".as_ptr());
        taaj_ui_window_set_child(w, button);
        // COPY, CUT and PASTE are a window's alone.
        assert_eq!(taaj_ui_signal_connect(button, Signal::Copy as c_int, Some(offer_twice), null_mut()), Error::Kind.code());
        assert!(taaj_ui_signal_connect(w, Signal::Copy as c_int, Some(offer_twice), null_mut()) > 0);
        // Two handlers: the first answers, the second finds the ask taken.
        assert!(taaj_ui_signal_connect(w, Signal::Copy as c_int, Some(offer_twice), null_mut()) > 0);
        assert!(taaj_ui_signal_connect(w, Signal::Cut as c_int, Some(offer_refused_then_taken), null_mut()) > 0);
        // Not asked: no offer.
        assert_eq!(taaj_ui_clipboard_offer_text(w, c"unasked".as_ptr()), Error::Nothing.code());
        push(w, RawEvent::Copy);
        settle(t.app);
        let nothing = Error::Nothing.code();
        assert_eq!(answers(), [Signal::Copy as c_int, 9, nothing, Signal::Copy as c_int, nothing, nothing]);
        assert_eq!(offers(), ["from C é"]);
        // After the handlers: the ask is over.
        assert_eq!(taaj_ui_clipboard_offer_text(w, c"late".as_ptr()), nothing);
        // A refused offer leaves the ask open; the next is taken.
        push(w, RawEvent::Cut);
        settle(t.app);
        assert_eq!(answers(), [Error::NoWindow.code(), 4]);
        assert_eq!(offers(), ["from C é", "kept"]);
        // The checks: NULL, a button, a string with no end in 64 KiB.
        assert_eq!(taaj_ui_clipboard_offer_text(null_mut(), c"x".as_ptr()), Error::Invalid.code());
        assert_eq!(taaj_ui_clipboard_offer_text(w, std::ptr::null()), Error::Invalid.code());
        assert_eq!(taaj_ui_clipboard_offer_text(button, c"x".as_ptr()), Error::Kind.code());
        assert_eq!(taaj_ui_clipboard_paste_text(button, null_mut(), 0), Error::Kind.code());
        assert_eq!(taaj_ui_clipboard_paste_text(null_mut(), null_mut(), 0), Error::Invalid.code());
        let long = vec![b'x' as c_char; TEXT_MAX + 2];
        assert_eq!(taaj_ui_clipboard_offer_text(w, long.as_ptr()), Error::Range.code());
        // A stale window.
        taaj_ui_widget_destroy(w);
        assert_eq!(taaj_ui_clipboard_offer_text(w, c"x".as_ptr()), Error::Stale.code());
        assert_eq!(taaj_ui_clipboard_paste_text(w, null_mut(), 0), Error::Stale.code());
    }
}

#[test]
fn the_window_reads_a_paste_when_no_text_has_the_focus() {
    let t = start();
    answers();
    PASTED.lock().unwrap().clear();
    unsafe {
        let w = window(t.app, 200, 60);
        // Nothing has the focus (no widget takes it): the window's.
        assert!(taaj_ui_signal_connect(w, Signal::Paste as c_int, Some(read_paste), null_mut()) > 0);
        assert!(taaj_ui_signal_connect(w, Signal::Paste as c_int, Some(read_paste), null_mut()) > 0);
        assert_eq!(taaj_ui_clipboard_paste_text(w, null_mut(), 0), Error::Nothing.code());
        // "abcdé" and a 0 (left out): 6 bytes; 5 into 6 bytes cuts
        // before the é's two.
        push(w, RawEvent::Paste(b"abc\0d\xC3\xA9".to_vec()));
        settle(t.app);
        let paste = Signal::Paste as c_int;
        assert_eq!(answers(), [paste, 6, 6, paste, 6, 6], "both handlers read it whole");
        assert_eq!(*PASTED.lock().unwrap(), ["abcd", "abcdé", "abcd", "abcdé"]);
        // After the handlers it is gone.
        assert_eq!(taaj_ui_clipboard_paste_text(w, null_mut(), 0), Error::Nothing.code());
        // An empty paste is a paste of 0 bytes.
        push(w, RawEvent::Paste(Vec::new()));
        settle(t.app);
        assert_eq!(answers(), [paste, 0, 0, paste, 0, 0]);
    }
}

#[test]
fn an_unanswered_copy_is_over_after_its_handlers() {
    let t = start();
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    unsafe {
        let w = window(t.app, 200, 60);
        // A handler that does not answer (nothing selected).
        taaj_ui_signal_connect(w, Signal::Copy as c_int, Some(record), data);
        push(w, RawEvent::Copy);
        settle(t.app);
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [Signal::Copy as i32]);
        // The ask ended with the handlers: a later answer is refused,
        // never sent for the display to refuse.
        assert_eq!(taaj_ui_clipboard_offer_text(w, c"late".as_ptr()), Error::Nothing.code());
        assert!(offers().is_empty());
    }
}

#[test]
fn a_window_destroyed_by_its_own_clipboard_handler() {
    let t = start();
    answers();
    unsafe {
        let w = window(t.app, 200, 60);
        taaj_ui_signal_connect(w, Signal::Paste as c_int, Some(destroy_it), null_mut());
        taaj_ui_signal_connect(w, Signal::Copy as c_int, Some(destroy_it), null_mut());
        push(w, RawEvent::Copy);
        push(w, RawEvent::Paste(b"x".to_vec()));
        settle(t.app);
        // The copy destroyed it; the paste was never delivered.
        assert_eq!(answers(), [0]);
        assert_eq!(taaj_ui_clipboard_offer_text(w, c"x".as_ptr()), Error::Stale.code());
        assert_eq!(taaj_ui_app_iterate(t.app, 0), 0);
    }
}

#[test]
fn the_clipboard_signals_and_version() {
    assert_eq!(Signal::from_code(11), Some(Signal::Copy));
    assert_eq!(Signal::from_code(12), Some(Signal::Cut));
    assert_eq!(Signal::from_code(13), Some(Signal::Paste));
    assert_eq!(Signal::from_code(14), Some(Signal::Theme));
    assert_eq!(Signal::from_code(15), None);
    assert_eq!(taaj_ui_version(), 1 << 16 | 4, "1.4 since widgets-1");
    let words = unsafe { std::ffi::CStr::from_ptr(taaj_ui_strerror(Error::Nothing.code())) };
    assert!(words.to_str().unwrap().starts_with("nothing to answer"));
}

// ---- files the user picks (k275-chooser-1) ------------------------------------------

/// What one chosen callback was called with: (window, status, fd, name,
/// user data).
type Answer = (usize, i32, i32, String, usize);
static CHOSEN: Mutex<Vec<Answer>> = Mutex::new(Vec::new());

fn chosen_answers() -> Vec<Answer> {
    std::mem::take(&mut *CHOSEN.lock().unwrap())
}

extern "C" fn on_chosen(window: *mut c_void, status: c_int, fd: c_int, name: *const c_char, data: *mut c_void) {
    let name = unsafe { std::ffi::CStr::from_ptr(name) }.to_str().unwrap().to_owned();
    CHOSEN.lock().unwrap().push((window as usize, status, fd, name, data as usize));
}

/// Asks again from inside its own callback (the state is let go there).
extern "C" fn choose_again(window: *mut c_void, status: c_int, fd: c_int, name: *const c_char, data: *mut c_void) {
    on_chosen(window, status, fd, name, data);
    let again = unsafe { taaj_ui_choose_open(window, c"again".as_ptr(), Some(on_chosen), null_mut()) };
    ANSWERS.lock().unwrap().push(again);
}

extern "C" fn destroy_from_chosen(window: *mut c_void, status: c_int, fd: c_int, name: *const c_char, data: *mut c_void) {
    on_chosen(window, status, fd, name, data);
    ANSWERS.lock().unwrap().push(taaj_ui_widget_destroy(window));
}

fn choices() -> Vec<(usize, bool, String, String)> {
    with(|state| Ok(std::mem::take(&mut state.backend.choices))).unwrap()
}

fn dones() -> Vec<(usize, bool)> {
    with(|state| Ok(std::mem::take(&mut state.backend.dones))).unwrap()
}

fn closed_fds() -> Vec<i32> {
    with(|state| Ok(std::mem::take(&mut state.backend.closed))).unwrap()
}

fn picked(fd: i32, name: &str) -> RawEvent {
    RawEvent::Chosen { status: backend::PICKED, fd, name: name.to_owned() }
}

#[test]
fn an_open_is_answered_once() {
    let t = start();
    let w = window(t.app, 200, 100);
    let id = backend_id(w);
    chosen_answers();
    let data = 0x5eed as *mut c_void;
    unsafe {
        assert_eq!(taaj_ui_choose_open(w, c"Open a note".as_ptr(), Some(on_chosen), data), 0);
        assert_eq!(choices(), vec![(id, false, "Open a note".to_owned(), String::new())]);
        // One at a time: the second not sent.
        assert_eq!(taaj_ui_choose_open(w, c"b".as_ptr(), Some(on_chosen), data), Error::Busy.code());
        assert_eq!(taaj_ui_choose_save(w, c"b".as_ptr(), c"b.txt".as_ptr(), Some(on_chosen), data), Error::Busy.code());
        assert!(choices().is_empty());
    }
    settle(t.app);
    assert!(chosen_answers().is_empty(), "no answer before the chooser's");
    push(w, picked(7, "a.txt"));
    // A second answer for the same choice: dropped, its file closed.
    push(w, picked(8, "b.txt"));
    settle(t.app);
    assert_eq!(chosen_answers(), vec![(w as usize, 0, 7, "a.txt".to_owned(), 0x5eed)]);
    assert_eq!(closed_fds(), vec![8], "the descriptor nobody waits for is closed");
    // An open has no done; the next choice may be asked.
    assert_eq!(taaj_ui_choose_done(w, 1), Error::Nothing.code());
    assert!(dones().is_empty());
    assert_eq!(unsafe { taaj_ui_choose_open(w, null_mut(), Some(on_chosen), null_mut()) }, 0, "a NULL title is none");
    assert_eq!(choices(), vec![(id, false, String::new(), String::new())]);
}

#[test]
fn a_picked_save_is_open_until_done() {
    let t = start();
    let w = window(t.app, 200, 100);
    let id = backend_id(w);
    chosen_answers();
    unsafe {
        assert_eq!(taaj_ui_choose_save(w, c"Save the note".as_ptr(), c"note.txt".as_ptr(), Some(on_chosen), null_mut()), 0);
    }
    assert_eq!(choices(), vec![(id, true, "Save the note".to_owned(), "note.txt".to_owned())]);
    assert_eq!(taaj_ui_choose_done(w, 1), Error::Nothing.code(), "not before the pick");
    push(w, picked(5, "mine.txt"));
    settle(t.app);
    assert_eq!(chosen_answers(), vec![(w as usize, 0, 5, "mine.txt".to_owned(), 0)]);
    // Busy until done, as libc and the display are.
    assert_eq!(unsafe { taaj_ui_choose_open(w, c"x".as_ptr(), Some(on_chosen), null_mut()) }, Error::Busy.code());
    assert_eq!(taaj_ui_choose_done(w, 1), 0);
    assert_eq!(dones(), vec![(id, true)]);
    assert_eq!(taaj_ui_choose_done(w, 1), Error::Nothing.code(), "done once");
    assert!(dones().is_empty());
    // Given up, the next time.
    unsafe {
        assert_eq!(taaj_ui_choose_save(w, null_mut(), c"note.txt".as_ptr(), Some(on_chosen), null_mut()), 0);
    }
    push(w, picked(6, "note.txt"));
    settle(t.app);
    assert_eq!(chosen_answers().len(), 1);
    assert_eq!(taaj_ui_choose_done(w, 0), 0);
    assert_eq!(dones(), vec![(id, false)]);
}

#[test]
fn a_choice_not_picked_has_no_file() {
    let t = start();
    let w = window(t.app, 200, 100);
    chosen_answers();
    for (status, save) in [(backend::CANCELLED, true), (backend::FAILED, false), (backend::REFUSED, true)] {
        unsafe {
            let asked = if save {
                taaj_ui_choose_save(w, c"t".as_ptr(), c"n.txt".as_ptr(), Some(on_chosen), null_mut())
            } else {
                taaj_ui_choose_open(w, c"t".as_ptr(), Some(on_chosen), null_mut())
            };
            assert_eq!(asked, 0);
        }
        push(w, RawEvent::Chosen { status, fd: -1, name: String::new() });
        settle(t.app);
        assert_eq!(chosen_answers(), vec![(w as usize, i32::from(status), -1, String::new(), 0)]);
        assert_eq!(taaj_ui_choose_done(w, 1), Error::Nothing.code(), "no done for a save not picked ({status})");
    }
    assert!(closed_fds().is_empty());
}

#[test]
fn choices_are_checked() {
    let t = start();
    let w = window(t.app, 200, 100);
    let b = unsafe { taaj_ui_button_new(t.app, c"b".as_ptr()) };
    unsafe {
        assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), None, null_mut()), Error::Invalid.code());
        assert_eq!(taaj_ui_choose_open(null_mut(), c"t".as_ptr(), Some(on_chosen), null_mut()), Error::Invalid.code());
        assert_eq!(taaj_ui_choose_open(b, c"t".as_ptr(), Some(on_chosen), null_mut()), Error::Kind.code());
        assert_eq!(taaj_ui_choose_save(w, c"t".as_ptr(), null_mut(), Some(on_chosen), null_mut()), Error::Invalid.code());
        // Never a path, never empty, never the chooser's own names.
        for name in ["", "a/b", "../x", ".", "..", "x.saving", "tab\there"] {
            let name = s(name);
            assert_eq!(taaj_ui_choose_save(w, c"t".as_ptr(), name.as_ptr(), Some(on_chosen), null_mut()), Error::Invalid.code(), "{name:?}");
        }
        // 64 bytes is a name; 65 is not, and is not cut into one.
        let longest = s(&"n".repeat(64));
        assert_eq!(taaj_ui_choose_save(w, c"t".as_ptr(), longest.as_ptr(), Some(on_chosen), null_mut()), 0);
        push(w, RawEvent::Chosen { status: backend::CANCELLED, fd: -1, name: String::new() });
        settle(t.app);
        let over = s(&"n".repeat(65));
        assert_eq!(taaj_ui_choose_save(w, c"t".as_ptr(), over.as_ptr(), Some(on_chosen), null_mut()), Error::Invalid.code());
        // A title over the chooser's 48 bytes is cut at a character's edge.
        let title = s(&format!("{}é", "t".repeat(47)));
        assert_eq!(taaj_ui_choose_open(w, title.as_ptr(), Some(on_chosen), null_mut()), 0);
        push(w, RawEvent::Chosen { status: backend::CANCELLED, fd: -1, name: String::new() });
        settle(t.app);
        // The display gone: said, and nothing left waiting.
        with(|state| {
            state.backend.refuse_choose = Some(Error::NoWindow);
            Ok(())
        })
        .unwrap();
        assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), Some(on_chosen), null_mut()), Error::NoWindow.code());
        with(|state| {
            state.backend.refuse_choose = None;
            Ok(())
        })
        .unwrap();
        assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), Some(on_chosen), null_mut()), 0, "the refused one left nothing waiting");
    }
    let titles: Vec<String> = choices().into_iter().map(|(_, _, title, _)| title).collect();
    assert_eq!(titles, vec!["t".to_owned(), "t".repeat(47), "t".to_owned()]);
    chosen_answers();
    assert_eq!(taaj_ui_choose_done(null_mut(), 1), Error::Invalid.code());
    assert_eq!(taaj_ui_choose_done(b, 1), Error::Kind.code());
    // Stale.
    assert_eq!(taaj_ui_widget_destroy(w), 0);
    assert_eq!(unsafe { taaj_ui_choose_open(w, c"t".as_ptr(), Some(on_chosen), null_mut()) }, Error::Stale.code());
    assert_eq!(taaj_ui_choose_done(w, 1), Error::Stale.code());
    // The one left waiting was answered at the destroy.
    assert_eq!(chosen_answers(), vec![(w as usize, i32::from(backend::CANCELLED), -1, String::new(), 0)]);
}

#[test]
fn a_window_gone_answers_its_choice_once() {
    let t = start();
    chosen_answers();
    // Destroyed by the program.
    let w = window(t.app, 200, 100);
    unsafe { assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), Some(on_chosen), 0x77 as *mut c_void), 0) };
    assert_eq!(taaj_ui_widget_destroy(w), 0);
    assert_eq!(chosen_answers(), vec![(w as usize, i32::from(backend::CANCELLED), -1, String::new(), 0x77)]);
    // The display gone.
    let w = window(t.app, 200, 100);
    unsafe { assert_eq!(taaj_ui_choose_save(w, c"t".as_ptr(), c"n.txt".as_ptr(), Some(on_chosen), null_mut()), 0) };
    push(w, RawEvent::Gone);
    settle(t.app);
    assert_eq!(chosen_answers(), vec![(w as usize, i32::from(backend::CANCELLED), -1, String::new(), 0)]);
    // The app destroyed with one waiting.
    let w = window(t.app, 200, 100);
    unsafe { assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), Some(on_chosen), null_mut()), 0) };
    assert_eq!(taaj_ui_app_destroy(t.app), 0);
    assert_eq!(chosen_answers(), vec![(w as usize, i32::from(backend::CANCELLED), -1, String::new(), 0)]);
}

#[test]
fn a_chosen_callback_may_call_in() {
    let t = start();
    let w = window(t.app, 200, 100);
    chosen_answers();
    answers();
    // It asks again from inside: allowed, and its own answer comes later.
    unsafe { assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), Some(choose_again), null_mut()), 0) };
    push(w, picked(3, "one.txt"));
    settle(t.app);
    assert_eq!(answers(), vec![0]);
    push(w, picked(4, "two.txt"));
    settle(t.app);
    let got: Vec<(i32, String)> = chosen_answers().into_iter().map(|(_, _, fd, name, _)| (fd, name)).collect();
    assert_eq!(got, vec![(3, "one.txt".to_owned()), (4, "two.txt".to_owned())]);
    // It destroys its window: called once, not again by the destroy.
    unsafe { assert_eq!(taaj_ui_choose_open(w, c"t".as_ptr(), Some(destroy_from_chosen), null_mut()), 0) };
    push(w, RawEvent::Chosen { status: backend::CANCELLED, fd: -1, name: String::new() });
    settle(t.app);
    assert_eq!(answers(), vec![0]);
    assert_eq!(chosen_answers().len(), 1);
    assert_eq!(taaj_ui_app_iterate(t.app, 0), 0);
}

/// The version libtaajui says (`VERSION`, taaj_ui_version) is the one
/// taaj/ui.h promises (k275-chooser-1's review): the shared library's
/// SONAME is made from the header's major (tools/build-taajui-so.sh), so
/// the two must never part.
#[test]
fn the_header_s_version_is_the_library_s() {
    let header = include_str!("../../../libc/include/taaj/ui.h");
    let number = |name: &str| header.lines().find_map(|line| line.strip_prefix(name)).and_then(|rest| rest.split_whitespace().next()).and_then(|n| n.parse::<u16>().ok());
    assert_eq!(number("#define TAAJ_UI_VERSION_MAJOR "), Some(VERSION.0));
    assert_eq!(number("#define TAAJ_UI_VERSION_MINOR "), Some(VERSION.1));
    assert_eq!(taaj_ui_version(), (u32::from(VERSION.0) << 16) | u32::from(VERSION.1));
}

// ---- the theme (k275-theme-1) --------------------------------------------------------

fn colour(widget: *mut c_void, role: c_int) -> Result<u32, c_int> {
    let mut rgb = 0;
    match unsafe { taaj_ui_theme_color(widget, role, &mut rgb) } {
        0 => Ok(rgb),
        error => Err(error),
    }
}

#[test]
fn the_theme_is_read_by_role_from_any_widget_in_the_window() {
    use crate::toolkit::{Looks, Metric, Role, Theme};
    let t = start();
    let w = window(t.app, 200, 100);
    let column = taaj_ui_box_new(t.app, 1, 0, 0);
    let label = unsafe { taaj_ui_label_new(t.app, c"x".as_ptr()) };
    let alone = unsafe { taaj_ui_label_new(t.app, c"y".as_ptr()) };
    assert_eq!(taaj_ui_box_add(column, label, 0), 0);
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    let f = Format::XRGB8888;
    let check = |theme: Theme, flags: c_int| {
        for role in Role::ALL {
            let want = theme.role(role);
            assert_eq!(colour(w, role.code() as c_int), Ok(want), "{role:?} of the window");
            assert_eq!(colour(label, role.code() as c_int), Ok(want), "{role:?} of a widget in it");
        }
        assert_eq!(taaj_ui_theme_flags(w), flags);
        assert_eq!(taaj_ui_theme_flags(label), flags);
    };
    check(Theme::new(f), 0);
    // The named fields behind a few roles, so a role cannot drift.
    let dark = Theme::new(f);
    assert_eq!(colour(w, 0), Ok(dark.panel));
    assert_eq!(colour(w, 1), Ok(dark.text));
    assert_eq!(colour(w, 7), Ok(dark.title_focused));
    assert_eq!(colour(w, 13), Ok(dark.close));
    // Roles this library does not know: ERANGE, nothing written.
    for role in [-1, 14, 99, c_int::MIN, c_int::MAX] {
        let mut rgb = 7;
        assert_eq!(unsafe { taaj_ui_theme_color(w, role, &mut rgb) }, Error::Range.code(), "{role}");
        assert_eq!(rgb, 7);
    }
    assert_eq!(taaj_ui_theme_colors(), 14);
    // A NULL out pointer; a widget in no window; a stale one.
    assert_eq!(unsafe { taaj_ui_theme_color(w, 0, null_mut()) }, Error::Invalid.code());
    assert_eq!(colour(alone, 0), Err(Error::Invalid.code()));
    assert_eq!(taaj_ui_theme_metric(alone, 0), Error::Invalid.code());
    assert_eq!(taaj_ui_theme_flags(alone), Error::Invalid.code());
    assert_eq!(taaj_ui_widget_destroy(alone), 0);
    assert_eq!(colour(alone, 0), Err(Error::Stale.code()));
    assert_eq!(taaj_ui_theme_flags(alone), Error::Stale.code());
    assert_eq!(colour(0x1234 as *mut c_void, 0), Err(Error::Stale.code()), "never one of ours");
    // Metrics: the theme's, and what the widgets really use.
    for metric in Metric::ALL {
        assert_eq!(taaj_ui_theme_metric(label, metric.code() as c_int), Theme::new(f).metric(metric) as c_int);
    }
    assert_eq!(taaj_ui_theme_metric(w, 2), textview::ROW_HEIGHT as c_int);
    assert_eq!(taaj_ui_theme_metric(w, 3), List::new(Rect::new(0, 0, 10, 10)).row_height as c_int);
    assert_eq!(taaj_ui_theme_metric(w, 4), SCROLL_BAR as c_int);
    assert_eq!(taaj_ui_theme_metric(w, 1), CELL_WIDTH as c_int);
    assert_eq!(taaj_ui_theme_metric(w, 0), text_height() as c_int);
    for metric in [-1, 5, c_int::MAX] {
        assert_eq!(taaj_ui_theme_metric(w, metric), Error::Range.code());
    }
    // The user switches: light, then high contrast over it, then off.
    push(w, RawEvent::Light(true));
    settle(t.app);
    check(Theme::light(f), 1);
    push(w, RawEvent::Contrast(true));
    settle(t.app);
    check(Theme::high_contrast(f), 3);
    push(w, RawEvent::Contrast(false));
    settle(t.app);
    check(Theme::of(f, Looks { contrast: false, light: true }), 1);
    // An accent (look-1): the accented roles answer it, the flags stay;
    // high contrast still wins over it; the amber gives the theme back.
    let blue = 0x2B6CB0;
    push(w, RawEvent::Accent(blue));
    settle(t.app);
    check(Theme::chosen_accented(f, false, true, blue), 1);
    assert_eq!(colour(w, 2), Ok(blue), "Accent");
    assert_eq!(colour(w, 7), Ok(blue), "Focus");
    push(w, RawEvent::Contrast(true));
    settle(t.app);
    check(Theme::high_contrast(f), 3);
    push(w, RawEvent::Contrast(false));
    push(w, RawEvent::Accent(crate::accent::DEFAULT));
    settle(t.app);
    check(Theme::light(f), 1);
}

/// What THEME handlers saw: the flags read from inside the handler.
static THEME_SEEN: Mutex<Vec<c_int>> = Mutex::new(Vec::new());

extern "C" fn theme_changed(widget: *mut c_void, event: *const CEvent, _data: *mut c_void) {
    let event = unsafe { &*event };
    assert_eq!(event.signal, Signal::Theme as i32);
    // The theme may be read from the handler: nothing is held.
    let flags = taaj_ui_theme_flags(widget);
    let mut rgb = 0;
    assert_eq!(unsafe { taaj_ui_theme_color(widget, 1, &mut rgb) }, 0);
    THEME_SEEN.lock().unwrap().push(flags);
}

#[test]
fn the_theme_signal_comes_once_per_real_change() {
    let t = start();
    THEME_SEEN.lock().unwrap().clear();
    let w = window(t.app, 100, 60);
    let other = window(t.app, 100, 60);
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    assert!(taaj_ui_signal_connect(w, Signal::Theme as c_int, Some(theme_changed), null_mut()) > 0);
    assert!(taaj_ui_signal_connect(other, Signal::Theme as c_int, Some(record), data) > 0);
    settle(t.app);
    assert!(THEME_SEEN.lock().unwrap().is_empty(), "not at the start");
    // The display's repeats of the state it is in: nothing.
    push(w, RawEvent::Light(false));
    push(w, RawEvent::Contrast(false));
    settle(t.app);
    assert!(THEME_SEEN.lock().unwrap().is_empty());
    push(w, RawEvent::Light(true));
    settle(t.app);
    push(w, RawEvent::Light(true));
    settle(t.app);
    assert_eq!(*THEME_SEEN.lock().unwrap(), vec![1]);
    push(w, RawEvent::Contrast(true));
    push(w, RawEvent::Light(false));
    settle(t.app);
    assert_eq!(*THEME_SEEN.lock().unwrap(), vec![1, 3, 2], "each change, in order");
    // The accent (look-1): told once per change, not for a repeat.
    push(w, RawEvent::Accent(0x2B6CB0));
    push(w, RawEvent::Accent(0x2B6CB0));
    settle(t.app);
    assert_eq!(*THEME_SEEN.lock().unwrap(), vec![1, 3, 2, 2], "an accent's change");
    // Each window its own: the other was told nothing.
    assert!(seen.is_empty());
    push(other, RawEvent::Contrast(true));
    settle(t.app);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, Signal::Theme as i32);
    // And this window's handler nothing more: the four above (look-2:
    // the count was left at 3 when look-1 added the accent's).
    assert_eq!(THEME_SEEN.lock().unwrap().len(), 4);
}

/// taaj/ui.h's role and metric numbers are the toolkit's (k275-theme-1):
/// a role renumbered in Rust fails the toolkit's lock
/// (gui/tests/toolkit_api.rs), one renumbered or missing in the header
/// fails here.
#[test]
fn the_header_s_theme_numbers_are_the_toolkit_s() {
    use crate::toolkit::{Metric, Role};
    let header = include_str!("../../../libc/include/taaj/ui.h");
    let defines = |prefix: &str| -> Vec<(String, u32)> {
        header
            .lines()
            .filter_map(|line| line.strip_prefix("#define ")?.strip_prefix(prefix))
            .filter_map(|rest| {
                let mut words = rest.split_whitespace();
                Some((words.next()?.to_owned(), words.next()?.parse().ok()?))
            })
            .collect()
    };
    // CamelCase to the header's NAME: SelectionUnfocused -> SELECTION_UNFOCUSED.
    let upper = |name: String| {
        let mut out = String::new();
        for (i, c) in name.chars().enumerate() {
            if c.is_ascii_uppercase() && i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_uppercase());
        }
        out
    };
    let colours = defines("TAAJ_UI_COLOR_");
    for (name, number) in &colours {
        match name.as_str() {
            "COUNT" => assert_eq!(*number as usize, THEME_COLORS),
            "PANEL" => assert_eq!(*number, Role::Window.code(), "1.0's name for WINDOW"),
            _ => {
                let role = Role::from_code(*number).unwrap_or_else(|| panic!("TAAJ_UI_COLOR_{name} {number}: no such role"));
                assert_eq!(upper(format!("{role:?}")), *name, "TAAJ_UI_COLOR_{name} is {number}, the toolkit's {role:?}");
            }
        }
    }
    for role in Role::ALL {
        assert!(colours.iter().any(|(name, number)| *number == role.code() && *name == upper(format!("{role:?}"))), "{role:?} has no TAAJ_UI_COLOR_ in the header");
    }
    let metrics = defines("TAAJ_UI_METRIC_");
    for (name, number) in &metrics {
        if name == "COUNT" {
            assert_eq!(*number as usize, THEME_METRICS);
            continue;
        }
        let metric = Metric::from_code(*number).unwrap_or_else(|| panic!("TAAJ_UI_METRIC_{name} {number}: no such metric"));
        assert_eq!(upper(format!("{metric:?}")), *name);
    }
    assert_eq!(metrics.len(), Metric::ALL.len() + 1);
    let flags = defines("TAAJ_UI_THEME_");
    assert!(flags.contains(&("LIGHT".to_owned(), THEME_LIGHT as u32)) && flags.contains(&("CONTRAST".to_owned(), THEME_CONTRAST as u32)));
    assert!(header.contains(&format!("TAAJ_UI_SIGNAL_THEME = {},", Signal::Theme as i32)));
}

// ---- 1.4 (widgets-1): the drop-down, its popup, tooltips ------------------------------

fn spoken(widget: *mut c_void) -> String {
    let mut buffer = [0 as c_char; 128];
    let n = unsafe { taaj_ui_widget_get_spoken(widget, buffer.as_mut_ptr(), buffer.len()) };
    assert!(n >= 0, "{n}");
    unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned()
}

/// The popups of the backend's window of `window`: (backend id, kind,
/// anchor), the open ones.
fn popups(window: *mut c_void) -> Vec<(usize, i32, Rect)> {
    let parent = backend_id(window);
    with(|state| Ok(state.backend.windows.iter().enumerate().filter(|(_, w)| w.open).filter_map(|(id, w)| w.popup.filter(|&(p, _, _)| p == parent).map(|(_, kind, anchor)| (id, kind, anchor))).collect())).unwrap()
}

fn push_to(id: usize, event: RawEvent) {
    with(|state| {
        state.backend.windows[id].events.push_back(event);
        Ok(())
    })
    .unwrap();
}

fn popup_pixel(id: usize, x: u32, y: u32) -> u32 {
    with(|state| {
        let w = &state.backend.windows[id];
        Ok(w.pixels[(y * w.width + x) as usize])
    })
    .unwrap()
}

fn key_code(window: *mut c_void, code: u16, modifiers: u8) {
    push(window, RawEvent::KeyCode { code, down: true, modifiers });
}

/// A window with a box: a drop-down of three colours, a button.
fn combo_window(app: *mut c_void) -> (*mut c_void, *mut c_void, *mut c_void) {
    let w = window(app, 240, 200);
    let column = taaj_ui_box_new(app, 1, 8, 8);
    let combo = taaj_ui_combo_new(app);
    for colour in ["red", "green", "blue"] {
        unsafe { taaj_ui_combo_append(combo, s(colour).as_ptr()) };
    }
    let button = unsafe { taaj_ui_button_new(app, c"OK".as_ptr()) };
    assert_eq!(taaj_ui_box_add(column, combo, 0), 0);
    assert_eq!(taaj_ui_box_add(column, button, 0), 0);
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    (w, combo, button)
}

#[test]
fn a_drop_down_chooses_by_keys_and_says_so() {
    let t = start();
    let (w, combo, _) = combo_window(t.app);
    assert_eq!(taaj_ui_combo_count(combo), 3);
    assert_eq!(taaj_ui_combo_selected(combo), 0);
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    assert!(taaj_ui_signal_connect(combo, Signal::Selected as c_int, Some(record), data) > 0);
    assert_eq!(taaj_ui_signal_connect(combo, Signal::Clicked as c_int, Some(record), data), Error::Kind.code());
    settle(t.app);
    assert_eq!(taaj_ui_widget_grab_focus(combo), 0);
    assert_eq!(spoken(combo), "red, combo box, 1 of 3");
    typed(w, "\x1b[B");
    settle(t.app);
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].0, seen[0].1), (Signal::Selected as i32, 1));
    assert_eq!(taaj_ui_combo_selected(combo), 1);
    typed(w, "b");
    settle(t.app);
    assert_eq!(taaj_ui_combo_selected(combo), 2);
    // The program's own choice sends nothing.
    assert_eq!(taaj_ui_combo_select(combo, 0), 0);
    assert_eq!(taaj_ui_combo_select(combo, 3), Error::Range.code());
    settle(t.app);
    assert_eq!(seen.len(), 2);
    let mut buffer = [0 as c_char; 16];
    assert_eq!(unsafe { taaj_ui_combo_get(combo, 2, buffer.as_mut_ptr(), buffer.len()) }, 4);
    assert_eq!(unsafe { taaj_ui_combo_get(combo, 3, buffer.as_mut_ptr(), buffer.len()) }, Error::Range.code());
    let button = unsafe { taaj_ui_button_new(t.app, c"x".as_ptr()) };
    assert_eq!(taaj_ui_combo_count(button), Error::Kind.code());
    assert_eq!(taaj_ui_combo_selected(null_mut()), Error::Invalid.code());
    assert_eq!(unsafe { taaj_ui_combo_append(combo, null_mut()) }, Error::Invalid.code());
    // The box's ring in the accent, with the focus.
    let (x, y, _, _) = rect(combo);
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    assert_eq!(pixel(w, x as u32, y as u32), theme.focus);
}

#[test]
fn a_drop_down_s_list_is_a_popup_driven_by_keys_and_the_pointer() {
    let t = start();
    let (w, combo, ok) = combo_window(t.app);
    let mut seen: Seen = Vec::new();
    let data = &mut seen as *mut Seen as *mut c_void;
    taaj_ui_signal_connect(combo, Signal::Selected as c_int, Some(record), data);
    let mut keys_seen: Seen = Vec::new();
    taaj_ui_signal_connect(w, Signal::Key as c_int, Some(record), &mut keys_seen as *mut Seen as *mut c_void);
    settle(t.app);
    let (cx, cy) = centre(combo);
    click(w, cx, cy);
    settle(t.app);
    let open = popups(w);
    assert_eq!(open.len(), 1, "the list opened as a popup");
    let (list, kind, anchor) = open[0];
    assert_eq!(kind, 1, "a MENU");
    let (x, y, width, height) = rect(combo);
    assert_eq!(anchor, Rect::new(x, y, width, height), "hung from the box");
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    assert_eq!(popup_pixel(list, 0, 0), theme.border, "drawn in it: its edge");
    // Keys come to the popup (the display sends them there): Down, Enter.
    push_to(list, RawEvent::Key(b"\x1b[B".to_vec()));
    push_to(list, RawEvent::Key(b"\n".to_vec()));
    settle(t.app);
    assert_eq!(taaj_ui_combo_selected(combo), 1);
    assert!(popups(w).is_empty(), "closed with the choice");
    // Open again; a press on the third row of the popup chooses it.
    click(w, cx, cy);
    settle(t.app);
    let list = popups(w)[0].0;
    let row = (text_height() + 8) as i32;
    push_to(list, RawEvent::Pointer { x: 5, y: 1 + 2 * row + 3, buttons: 1 });
    push_to(list, RawEvent::Pointer { x: 5, y: 1 + 2 * row + 3, buttons: 0 });
    settle(t.app);
    assert_eq!(taaj_ui_combo_selected(combo), 2);
    assert!(popups(w).is_empty());
    // Open again; the display ends it (a press outside): closed, as it was.
    click(w, cx, cy);
    settle(t.app);
    let list = popups(w)[0].0;
    push_to(list, RawEvent::PopupDone(1));
    settle(t.app);
    assert!(popups(w).is_empty());
    assert_eq!(taaj_ui_combo_selected(combo), 2);
    // Open again; Escape closes it, and is not the window's.
    click(w, cx, cy);
    settle(t.app);
    let list = popups(w)[0].0;
    push_to(list, RawEvent::KeyCode { code: 1, down: true, modifiers: 0 });
    settle(t.app);
    assert!(popups(w).is_empty());
    assert!(keys_seen.is_empty(), "Escape taken by the list: {keys_seen:?}");
    let chosen: Vec<i32> = seen.iter().map(|e| e.1).collect();
    assert_eq!(chosen, vec![1, 2]);
    // Open, then the program moves the focus: the list closes.
    click(w, cx, cy);
    settle(t.app);
    assert_eq!(popups(w).len(), 1);
    assert_eq!(taaj_ui_widget_grab_focus(ok), 0);
    settle(t.app);
    assert!(popups(w).is_empty(), "closed when the focus went");
    assert_eq!(spoken(combo), "blue, combo box, 3 of 3", "closed as it was, not expanded");
    // Escape with nothing open is the window's.
    key_code(w, 1, 0);
    settle(t.app);
    assert_eq!(keys_seen.len(), 1);
}

#[test]
fn a_refused_popup_s_list_is_drawn_over_the_window_and_takes_the_pointer() {
    let t = start();
    let (w, combo, button) = combo_window(t.app);
    let mut clicked: Seen = Vec::new();
    taaj_ui_signal_connect(button, Signal::Clicked as c_int, Some(record), &mut clicked as *mut Seen as *mut c_void);
    settle(t.app);
    with(|state| {
        state.backend.refuse_popups = true;
        Ok(())
    })
    .unwrap();
    let (cx, cy) = centre(combo);
    click(w, cx, cy);
    settle(t.app);
    assert!(popups(w).is_empty());
    let (x, y, _, h) = rect(combo);
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    assert_eq!(pixel(w, x as u32, (y + h as i32) as u32), theme.border, "the list's edge under the box");
    // Asked once per opening: drawn again while open, it is not asked
    // again (the display would now say yes).
    with(|state| {
        state.backend.refuse_popups = false;
        state.touch(Handle(combo as u64));
        Ok(())
    })
    .unwrap();
    settle(t.app);
    assert!(popups(w).is_empty(), "a redraw did not ask again");
    assert_eq!(pixel(w, x as u32, (y + h as i32) as u32), theme.border, "still over the window");
    // The button lies under the list's second row: a press there picks
    // the row, and is no click.
    let (bx, _) = centre(button);
    let (_, button_y, _, button_h) = rect(button);
    let row_y = y + h as i32 + 1 + (text_height() + 8) as i32 + 5;
    assert!(row_y > button_y && row_y < button_y + button_h as i32, "the row is over the button");
    click(w, bx, row_y);
    settle(t.app);
    assert!(clicked.is_empty(), "no click of the button under the list");
    assert_eq!(taaj_ui_combo_selected(combo), 1);
    assert_eq!(pixel(w, x as u32, (y + h as i32) as u32), theme.panel, "closed");
    click(w, cx, cy);
    settle(t.app);
    assert_eq!(popups(w).len(), 1, "a new opening asks again");
}

#[test]
fn a_tooltip_shows_after_a_rest_and_goes_with_a_press_or_escape() {
    let t = start();
    let (w, combo, button) = combo_window(t.app);
    assert_eq!(unsafe { taaj_ui_widget_set_tooltip(button, c"Keep the colour".as_ptr()) }, 0);
    assert_eq!(unsafe { taaj_ui_widget_set_tooltip(w, c"x".as_ptr()) }, Error::Kind.code());
    settle(t.app);
    let id = backend_id(w);
    assert_eq!(with(|state| Ok(state.backend.motions.clone())).unwrap(), vec![(id, true)], "every move asked for");
    let (bx, by) = centre(button);
    push(w, RawEvent::Pointer { x: bx, y: by, buttons: 0 });
    settle(t.app);
    assert!(popups(w).is_empty(), "not yet");
    // The loop waits for it: 600 ms later it shows.
    taaj_ui_app_iterate(t.app, 1000);
    let tips = popups(w);
    assert_eq!(tips.len(), 1);
    let (tip, kind, anchor) = tips[0];
    assert_eq!(kind, 2, "a TOOLTIP");
    let (x, y, width, height) = rect(button);
    assert_eq!(anchor, Rect::new(x, y, width, height));
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    assert_eq!(popup_pixel(tip, 0, 0), theme.border);
    assert_eq!(popup_pixel(tip, 2, 2), theme.button);
    // Escape takes it away, and is not the window's.
    let mut keys_seen: Seen = Vec::new();
    taaj_ui_signal_connect(w, Signal::Key as c_int, Some(record), &mut keys_seen as *mut Seen as *mut c_void);
    key_code(w, 1, 0);
    settle(t.app);
    assert!(popups(w).is_empty());
    assert!(keys_seen.is_empty());
    // Onto the drop-down (none) and back: again; the display ends it.
    let (cx, cy) = centre(combo);
    push(w, RawEvent::Pointer { x: cx, y: cy, buttons: 0 });
    push(w, RawEvent::Pointer { x: bx, y: by, buttons: 0 });
    settle(t.app);
    taaj_ui_app_iterate(t.app, 1000);
    let tip = popups(w)[0].0;
    push_to(tip, RawEvent::PopupDone(1));
    settle(t.app);
    assert!(popups(w).is_empty());
    // Tab onto it: shown for the focus too.
    assert_eq!(taaj_ui_widget_grab_focus(combo), 0);
    settle(t.app);
    typed(w, "\t");
    settle(t.app);
    taaj_ui_app_iterate(t.app, 1000);
    assert_eq!(popups(w).len(), 1, "the focus's tooltip");
    typed(w, " ");
    settle(t.app);
    assert!(popups(w).is_empty(), "a key sends it away");
    // A click focuses the button: no tooltip for that focus (only the
    // keys' focus shows one), and the press sent the hover's away.
    click(w, bx, by);
    settle(t.app);
    taaj_ui_app_iterate(t.app, 1000);
    assert!(popups(w).is_empty(), "a click's focus shows no tooltip");
    // No tooltips left: moves no longer asked.
    assert_eq!(unsafe { taaj_ui_widget_set_tooltip(button, null_mut()) }, 0);
    settle(t.app);
    assert_eq!(with(|state| Ok(state.backend.motions.clone())).unwrap(), vec![(id, true), (id, false)]);
    // A widget destroyed with its tooltip: counted out too.
    assert_eq!(unsafe { taaj_ui_widget_set_tooltip(button, c"again".as_ptr()) }, 0);
    settle(t.app);
    taaj_ui_widget_destroy(button);
    settle(t.app);
    assert_eq!(with(|state| Ok(state.backend.motions.clone())).unwrap(), vec![(id, true), (id, false), (id, true), (id, false)]);
}

#[test]
fn every_widget_says_what_it_is() {
    let t = start();
    let label = unsafe { taaj_ui_label_new(t.app, c"Name".as_ptr()) };
    let button = unsafe { taaj_ui_button_new(t.app, c"OK".as_ptr()) };
    let check = unsafe { taaj_ui_check_new(t.app, c"Loud".as_ptr(), 1) };
    let entry = taaj_ui_entry_new(t.app, 10);
    unsafe { taaj_ui_entry_set_text(entry, c"Ada".as_ptr()) };
    let list = taaj_ui_list_new(t.app);
    let text = taaj_ui_text_new(t.app);
    let column = taaj_ui_box_new(t.app, 1, 0, 0);
    assert_eq!(spoken(label), "Name");
    assert_eq!(spoken(button), "OK, button");
    assert_eq!(spoken(check), "Loud, check box, checked");
    assert_eq!(spoken(entry), "Ada, edit");
    assert_eq!(spoken(list), "list, 0 items");
    unsafe { taaj_ui_list_append(list, c"one".as_ptr()) };
    assert_eq!(spoken(list), "one, 1 of 1");
    assert_eq!(spoken(text), "text, edit");
    assert_eq!(unsafe { taaj_ui_widget_get_spoken(column, null_mut(), 0) }, Error::Kind.code());
    assert_eq!(unsafe { taaj_ui_widget_get_spoken(button, null_mut(), 0) }, 10, "its length asked");
}

// ---- 1.4 (widgets-1): radio buttons and tabs --------------------------------------------

#[test]
fn radio_buttons_choose_by_arrows_and_clicks() {
    let t = start();
    let w = window(t.app, 240, 200);
    let radio = taaj_ui_radio_new(t.app, 1);
    for size in ["Small", "Medium", "Large"] {
        unsafe { taaj_ui_radio_append(radio, s(size).as_ptr()) };
    }
    assert_eq!(taaj_ui_window_set_child(w, radio), 0);
    let mut seen: Seen = Vec::new();
    assert!(taaj_ui_signal_connect(radio, Signal::Selected as c_int, Some(record), &mut seen as *mut Seen as *mut c_void) > 0);
    settle(t.app);
    assert_eq!(taaj_ui_radio_selected(radio), 0);
    assert_eq!(spoken(radio), "Small, radio button, checked, 1 of 3");
    typed(w, "\x1b[A");
    settle(t.app);
    assert_eq!(taaj_ui_radio_selected(radio), 2, "Up from the first: round to the last");
    typed(w, "\x1b[H");
    settle(t.app);
    assert_eq!(taaj_ui_radio_selected(radio), 0);
    // A click on the second option.
    let (x, y, _, _) = rect(radio);
    let row = (text_height() + 8) as i32;
    click(w, x + 30, y + row + 5);
    settle(t.app);
    assert_eq!(taaj_ui_radio_selected(radio), 1);
    let chosen: Vec<i32> = seen.iter().map(|e| e.1).collect();
    assert_eq!(chosen, vec![2, 0, 1]);
    // The program's own choice: no signal; out of range refused.
    assert_eq!(taaj_ui_radio_select(radio, 2), 0);
    assert_eq!(taaj_ui_radio_select(radio, 3), Error::Range.code());
    settle(t.app);
    assert_eq!(seen.len(), 3);
    // The chosen dot in the accent.
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    let dot = (x + 2 + 8, y + 2 * row + row / 2);
    assert_eq!(pixel(w, dot.0 as u32, dot.1 as u32), theme.focus);
    assert_eq!(taaj_ui_radio_selected(w), Error::Kind.code());
}

#[test]
fn tabs_show_one_page_and_ctrl_turns_them() {
    let t = start();
    let w = window(t.app, 300, 240);
    let tabs = taaj_ui_tabs_new(t.app);
    let entry = taaj_ui_entry_new(t.app, 10);
    let page2 = taaj_ui_box_new(t.app, 1, 4, 4);
    let check = unsafe { taaj_ui_check_new(t.app, c"Loud".as_ptr(), 0) };
    assert_eq!(taaj_ui_box_add(page2, check, 0), 0);
    assert_eq!(unsafe { taaj_ui_tabs_append(tabs, c"Text".as_ptr(), entry) }, 0);
    assert_eq!(unsafe { taaj_ui_tabs_append(tabs, c"Sound".as_ptr(), page2) }, 1);
    assert_eq!(unsafe { taaj_ui_tabs_append(tabs, c"x".as_ptr(), null_mut()) }, Error::Invalid.code());
    assert_eq!(taaj_ui_window_set_child(w, tabs), 0);
    let mut seen: Seen = Vec::new();
    taaj_ui_signal_connect(tabs, Signal::Selected as c_int, Some(record), &mut seen as *mut Seen as *mut c_void);
    settle(t.app);
    assert_eq!(taaj_ui_tabs_selected(tabs), 0);
    // The first page laid out under the bar.
    let (_, ey, _, _) = rect(entry);
    assert_eq!(ey, Tabs::height() as i32);
    // Focus: the tabs first, then the entry; the hidden check box not in
    // the Tab order.
    assert_eq!(taaj_ui_widget_grab_focus(entry), 0);
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(tabs), 1, "round past the hidden check box");
    assert_eq!(spoken(tabs), "Text, tab, selected, 1 of 2");
    // Ctrl+Tab from inside the first page: the second shows, the entry
    // hides and the focus goes to the tabs.
    assert_eq!(taaj_ui_widget_grab_focus(entry), 0);
    key_code(w, 15, 2);
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_tabs_selected(tabs), 1);
    assert_eq!(taaj_ui_widget_has_focus(tabs), 1);
    key_code(w, 15, 0);
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(check), 1, "the second page's check box now in the Tab order");
    // Ctrl+Page Up: back to the first.
    key_code(w, 0x49, 2);
    typed(w, "\x1b[5~");
    settle(t.app);
    assert_eq!(taaj_ui_tabs_selected(tabs), 0);
    key_code(w, 0x49, 0);
    // A click on the second title.
    let (tx, ty, _, _) = rect(tabs);
    let sound_x = tx + (4 * CELL_WIDTH + 24) as i32 + 4;
    click(w, sound_x, ty + 6);
    settle(t.app);
    assert_eq!(taaj_ui_tabs_selected(tabs), 1);
    let pages: Vec<i32> = seen.iter().map(|e| e.1).collect();
    assert_eq!(pages, vec![1, 0, 1]);
    // The hidden entry: not given the focus, by the program or a click
    // where it would be (page 1's empty room there: the focus stays).
    assert_eq!(taaj_ui_widget_grab_focus(entry), Error::Invalid.code());
    assert_eq!(taaj_ui_widget_grab_focus(check), 0);
    let (ex, ey, ew, eh) = rect(entry);
    click(w, ex + ew as i32 - 4, ey + eh as i32 - 4);
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(entry), 0);
    assert_eq!(taaj_ui_widget_has_focus(check), 1, "no focus to the bar from the page's room");
    assert_eq!(taaj_ui_tabs_select(tabs, 0), 0);
    assert_eq!(taaj_ui_tabs_select(tabs, 2), Error::Range.code());
    settle(t.app);
    assert_eq!(seen.len(), 3, "the program's own choice sends nothing");
    // A page destroyed: its title goes with it.
    taaj_ui_widget_destroy(entry);
    settle(t.app);
    assert_eq!(taaj_ui_tabs_selected(tabs), 0);
    assert_eq!(spoken(tabs), "Sound, tab, selected, 1 of 1");
}

// ---- 1.4 (widgets-1): menus, the menu bar, dialogs ----------------------------------------

#[test]
fn a_menu_bar_opens_by_f10_and_a_press_and_chooses() {
    let t = start();
    let w = window(t.app, 300, 200);
    let column = taaj_ui_box_new(t.app, 1, 0, 0);
    let bar = taaj_ui_menubar_new(t.app);
    let button = unsafe { taaj_ui_button_new(t.app, c"Go".as_ptr()) };
    assert_eq!(taaj_ui_box_add(column, bar, 0), 0);
    assert_eq!(taaj_ui_box_add(column, button, 0), 0);
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    assert_eq!(unsafe { taaj_ui_menubar_add_menu(bar, c"File".as_ptr()) }, 0);
    assert_eq!(unsafe { taaj_ui_menubar_add_menu(bar, c"Edit".as_ptr()) }, 1);
    for (menu, item) in [(0, "Open"), (0, "Quit"), (1, "Copy")] {
        assert!(unsafe { taaj_ui_menubar_add_item(bar, menu, s(item).as_ptr()) } >= 0);
    }
    assert_eq!(unsafe { taaj_ui_menubar_add_item(bar, 2, c"x".as_ptr()) }, Error::Range.code());
    let mut seen: Seen = Vec::new();
    assert!(taaj_ui_signal_connect(bar, Signal::Activate as c_int, Some(record), &mut seen as *mut Seen as *mut c_void) > 0);
    let mut keys: Seen = Vec::new();
    taaj_ui_signal_connect(w, Signal::Key as c_int, Some(record), &mut keys as *mut Seen as *mut c_void);
    settle(t.app);
    assert_eq!(spoken(bar), "menu bar");
    let (_, _, _, bar_height) = rect(bar);
    assert_eq!(bar_height, MenuBar::height());
    // F10: File opens; Down, Enter: Quit.
    key_code(w, 68, 0);
    settle(t.app);
    assert_eq!(spoken(bar), "File, menu, Open, menu item, 1 of 2");
    // The menu lies over the button: drawn in the focus shade's edge.
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    let (bx, by, _, _) = rect(button);
    assert_ne!(pixel(w, (bx + 4) as u32, (by + 4) as u32), theme.button, "the open menu over the button's face");
    typed(w, "\x1b[B\r");
    settle(t.app);
    assert_eq!(seen.iter().map(|e| e.1).collect::<Vec<_>>(), vec![1], "TAAJ_UI_MENU_ITEM(0, 1)");
    assert_eq!(spoken(bar), "menu bar");
    assert!(keys.is_empty(), "the open menu had the keys");
    // A press on Edit's title; Right wraps to File; Escape closes.
    let (x, y, _, _) = rect(bar);
    click(w, x + (6 * CELL_WIDTH) as i32 + 4, y + 4);
    settle(t.app);
    assert_eq!(spoken(bar), "Edit, menu, Copy, menu item, 1 of 1");
    typed(w, "\x1b[C");
    settle(t.app);
    assert_eq!(spoken(bar), "File, menu, Open, menu item, 1 of 2");
    key_code(w, 1, 0);
    settle(t.app);
    assert_eq!(spoken(bar), "menu bar");
    // Closed, keys are the window's again; F10 twice opens and closes.
    typed(w, "q");
    settle(t.app);
    assert_eq!(keys.len(), 1);
    key_code(w, 68, 0);
    key_code(w, 68, 0);
    settle(t.app);
    assert_eq!(spoken(bar), "menu bar");
    // A press on an entry chooses it: Edit, Copy.
    click(w, x + (6 * CELL_WIDTH) as i32 + 4, y + 4);
    settle(t.app);
    let row = (text_height() + 8) as i32;
    click(w, x + (6 * CELL_WIDTH) as i32 + 8, y + MenuBar::height() as i32 + 1 + row / 2);
    settle(t.app);
    assert_eq!(seen.iter().map(|e| e.1).collect::<Vec<_>>(), vec![1, 1 << 16]);
}

#[test]
fn a_menu_opens_at_a_place_and_a_dialog_asks() {
    let t = start();
    let w = window(t.app, 320, 240);
    let button = unsafe { taaj_ui_button_new(t.app, c"Go".as_ptr()) };
    assert_eq!(taaj_ui_window_set_child(w, button), 0);
    let menu = taaj_ui_menu_new(t.app);
    assert_eq!(taaj_ui_menu_popup(menu, w, 10, 10), Error::Range.code(), "no entries");
    for item in ["Cut", "Copy", "Paste"] {
        unsafe { taaj_ui_menu_append(menu, s(item).as_ptr()) };
    }
    let mut seen: Seen = Vec::new();
    assert!(taaj_ui_signal_connect(menu, Signal::Activate as c_int, Some(record), &mut seen as *mut Seen as *mut c_void) > 0);
    let mut clicks: Seen = Vec::new();
    taaj_ui_signal_connect(button, Signal::Clicked as c_int, Some(record), &mut clicks as *mut Seen as *mut c_void);
    settle(t.app);
    assert_eq!(taaj_ui_menu_popup(menu, w, 20, 30), 0);
    assert_eq!(taaj_ui_menu_popup(menu, w, 20, 30), Error::Busy.code(), "one over a window");
    settle(t.app);
    assert_eq!(spoken(menu), "Cut, menu item, 1 of 3");
    typed(w, "\x1b[B\x1b[B\r");
    settle(t.app);
    assert_eq!(seen.iter().map(|e| e.1).collect::<Vec<_>>(), vec![2]);
    // Kept inside the window at its corner; a press outside closes it
    // and reaches nothing under it.
    assert_eq!(taaj_ui_menu_popup(menu, w, 1000, 1000), 0);
    settle(t.app);
    click(w, 5, 5);
    settle(t.app);
    assert!(clicks.is_empty(), "the press that closed the menu is no click");
    assert_eq!(seen.len(), 1);
    click(w, 5, 5);
    settle(t.app);
    assert_eq!(clicks.len(), 1, "closed: the window's again");
    // A dialog: the message and two buttons in the middle; Tab to the
    // second, Enter; Escape is the last.
    let dialog = unsafe { taaj_ui_dialog_new(t.app, c"Save the changes?".as_ptr()) };
    assert_eq!(taaj_ui_dialog_show(dialog, w), Error::Range.code(), "no buttons");
    assert_eq!(unsafe { taaj_ui_dialog_add_button(dialog, c"Save".as_ptr()) }, 0);
    assert_eq!(unsafe { taaj_ui_dialog_add_button(dialog, c"Cancel".as_ptr()) }, 1);
    let mut answers: Seen = Vec::new();
    taaj_ui_signal_connect(dialog, Signal::Activate as c_int, Some(record), &mut answers as *mut Seen as *mut c_void);
    assert_eq!(taaj_ui_dialog_show(dialog, w), 0);
    settle(t.app);
    assert_eq!(spoken(dialog), "dialog, Save the changes?, Save, button");
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    // Its edge in the accent's shade, its panel inside, in the middle:
    // as wide as the message or the buttons, at least 240.
    let wide = (17 * CELL_WIDTH + 48).max(2 * 104 + 24).max(240).min(320 - 16);
    let left = (320 - wide) / 2;
    assert_eq!(pixel(w, left, 120), theme.focus);
    assert_eq!(pixel(w, left + 3, 120), theme.panel);
    assert_eq!(pixel(w, left + wide - 1, 120), theme.focus);
    typed(w, "\t\r");
    settle(t.app);
    assert_eq!(taaj_ui_dialog_show(dialog, w), 0);
    settle(t.app);
    key_code(w, 1, 0);
    settle(t.app);
    assert_eq!(answers.iter().map(|e| e.1).collect::<Vec<_>>(), vec![1, 1]);
    // The same labels again keep nothing more; a destroyed dialog frees
    // its window.
    let again = unsafe { taaj_ui_dialog_new(t.app, c"Again?".as_ptr()) };
    unsafe { taaj_ui_dialog_add_button(again, c"Save".as_ptr()) };
    assert_eq!(with(|state| Ok::<_, Error>(state.labels.len())).unwrap(), 2);
    assert_eq!(taaj_ui_dialog_show(again, w), 0);
    taaj_ui_widget_destroy(again);
    settle(t.app);
    assert_eq!(taaj_ui_menu_popup(menu, w, 0, 0), 0, "the window free again");
    assert_eq!(unsafe { taaj_ui_menubar_add_menu(menu, c"x".as_ptr()) }, Error::Kind.code());
}

#[test]
fn an_open_menu_keeps_the_window_s_wheel_and_goes_with_its_window() {
    let t = start();
    let w = window(t.app, 300, 200);
    let list = taaj_ui_list_new(t.app);
    for n in 0..40 {
        unsafe { taaj_ui_list_append(list, s(&format!("row {n}")).as_ptr()) };
    }
    assert_eq!(taaj_ui_window_set_child(w, list), 0);
    let menu = taaj_ui_menu_new(t.app);
    unsafe { taaj_ui_menu_append(menu, c"One".as_ptr()) };
    let hc = crate::toolkit::Theme::high_contrast(Format::XRGB8888);
    settle(t.app);
    assert_eq!(taaj_ui_menu_popup(menu, w, 20, 20), 0);
    settle(t.app);
    // The menu's edge in the accent's shade, exactly, one pixel outside
    // its list at (20, 20).
    let theme = crate::toolkit::Theme::new(Format::XRGB8888);
    assert_eq!(pixel(w, 19, 19), theme.focus);
    // The wheel over the list under it scrolls nothing.
    let before = pixel(w, 100, 150);
    push(w, RawEvent::Wheel { x: 100, y: 150, clicks: -3 });
    settle(t.app);
    assert_eq!(pixel(w, 100, 150), before, "the list under the menu did not scroll");
    // The same menu over a second window at once: refused.
    let w2 = window(t.app, 200, 100);
    settle(t.app);
    assert_eq!(taaj_ui_menu_popup(menu, w2, 0, 0), Error::Busy.code());
    // In a container: refused.
    let column = taaj_ui_box_new(t.app, 1, 0, 0);
    assert_eq!(taaj_ui_box_add(column, menu, 0), Error::Kind.code());
    // Its window destroyed: closed, free to open over the other.
    taaj_ui_widget_destroy(w);
    settle(t.app);
    assert_eq!(spoken(menu), "menu");
    assert_eq!(taaj_ui_menu_popup(menu, w2, 0, 0), 0);
    // In high contrast, the same roles.
    with(|state| {
        state.window_mut(Handle(w2 as u64))?.theme = hc;
        state.window_mut(Handle(w2 as u64))?.dirty = true;
        Ok(())
    })
    .unwrap();
    settle(t.app);
    assert_eq!(pixel(w2, 3, 1 + (text_height() + 8) / 2), hc.title_focused, "the lit entry");
    assert_eq!(pixel(w2, 0, 0), hc.focus, "the edge");
    // A dialog label too long is refused; a fifth button keeps nothing.
    let dialog = unsafe { taaj_ui_dialog_new(t.app, c"?".as_ptr()) };
    assert_eq!(unsafe { taaj_ui_dialog_add_button(dialog, s(&"x".repeat(65)).as_ptr()) }, Error::Range.code());
    for label in ["a", "b", "c", "d"] {
        assert!(unsafe { taaj_ui_dialog_add_button(dialog, s(label).as_ptr()) } >= 0);
    }
    let kept = with(|state| Ok::<_, Error>(state.labels.len())).unwrap();
    assert_eq!(unsafe { taaj_ui_dialog_add_button(dialog, c"e".as_ptr()) }, Error::Range.code());
    assert_eq!(with(|state| Ok::<_, Error>(state.labels.len())).unwrap(), kept);
}

#[test]
fn a_password_entry_shows_dots_and_tells_no_one() {
    let t = start();
    let w = window(t.app, 200, 120);
    let column = taaj_ui_box_new(t.app, 1, 4, 4);
    let secret = taaj_ui_entry_new(t.app, 16);
    let plain = taaj_ui_entry_new(t.app, 16);
    assert_eq!(taaj_ui_box_add(column, secret, 0), 0);
    assert_eq!(taaj_ui_box_add(column, plain, 0), 0);
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    assert_eq!(taaj_ui_entry_set_password(secret, 1), 0);
    assert_eq!(taaj_ui_entry_set_password(column, 1), Error::Kind.code());
    assert_eq!(spoken(secret), "password field, empty");
    assert_eq!(taaj_ui_widget_grab_focus(secret), 0);
    typed(w, "s3cr");
    settle(t.app);
    assert_eq!(entry_text(secret), "s3cr", "the program reads it");
    assert_eq!(spoken(secret), "password field, 4 characters");
    // Drawn as four dots - squares in the text's colour - and, shown, as
    // the plain entry draws the same text.
    let theme = Theme::new(Format::XRGB8888);
    let (sx, sy, sw, sh) = rect(secret);
    let text_pixels = |w: *mut c_void| (0..sh).flat_map(|dy| (1..sw - 1).map(move |dx| (dx, dy))).filter(|&(dx, dy)| pixel(w, sx as u32 + dx, sy as u32 + dy) == theme.text).count();
    let dot = (crate::toolkit::text_height() / 3).clamp(3, CELL_WIDTH.saturating_sub(2).max(3));
    assert_eq!(taaj_ui_widget_grab_focus(plain), 0);
    settle(t.app);
    assert_eq!(text_pixels(w) as u32, 4 * dot * dot, "four dots, nothing of the letters");
    assert_eq!(unsafe { taaj_ui_entry_set_text(plain, c"s3cr".as_ptr()) }, 0);
    assert_eq!(taaj_ui_entry_show_password(secret, 1), 0);
    assert_eq!(taaj_ui_entry_show_password(column, 1), Error::Kind.code());
    settle(t.app);
    let (px, py, _, _) = rect(plain);
    // The text's pixels, where they are in each (the focus's ring and
    // cursor are another colour).
    let letters = |x0: i32, y0: i32| (0..sh).flat_map(|dy| (1..sw - 1).map(move |dx| (dx, dy))).filter(|&(dx, dy)| pixel(w, x0 as u32 + dx, y0 as u32 + dy) == theme.text).collect::<Vec<(u32, u32)>>();
    assert!(!letters(px, py).is_empty());
    assert_eq!(letters(sx, sy), letters(px, py), "shown: the text, as a plain entry's");
    assert_eq!(spoken(secret), "password field, 4 characters", "shown, still not said");
    assert_eq!(taaj_ui_entry_show_password(secret, 0), 0);
    // Selected all and copied: with the password off, the text is
    // offered (the selection is there); on, nothing.
    assert_eq!(taaj_ui_widget_grab_focus(secret), 0);
    assert_eq!(taaj_ui_entry_set_password(secret, 0), 0);
    typed(w, "\x01");
    push(w, RawEvent::Copy);
    settle(t.app);
    assert_eq!(offers(), vec![String::from("s3cr")], "a plain entry's selection is copied");
    with(|state| {
        state.backend.offers.clear();
        Ok(())
    })
    .unwrap();
    assert_eq!(taaj_ui_entry_set_password(secret, 1), 0);
    typed(w, "\x01");
    push(w, RawEvent::Copy);
    push(w, RawEvent::Cut);
    settle(t.app);
    assert!(offers().is_empty(), "a password is never copied");
    assert_eq!(entry_text(secret), "s3cr", "nor cut");
    // Plain again: said as it is.
    assert_eq!(taaj_ui_entry_set_password(secret, 0), 0);
    assert_eq!(spoken(secret), "s3cr, edit");
}

#[test]
fn a_split_pane_lays_out_two_sides_and_moves() {
    let t = start();
    let w = window(t.app, 306, 100);
    let split = taaj_ui_split_new(t.app, 1);
    let left = unsafe { taaj_ui_button_new(t.app, c"Left".as_ptr()) };
    let right = taaj_ui_entry_new(t.app, 8);
    assert_eq!(taaj_ui_split_add(split, left), 0);
    assert_eq!(taaj_ui_split_add(split, right), 0);
    let third = taaj_ui_entry_new(t.app, 8);
    assert_eq!(taaj_ui_split_add(split, third), Error::Range.code());
    assert_eq!(taaj_ui_split_add(left, third), Error::Kind.code());
    assert_eq!(taaj_ui_window_set_child(w, split), 0);
    let mut seen: Seen = Vec::new();
    taaj_ui_signal_connect(split, Signal::Changed as c_int, Some(record), &mut seen as *mut Seen as *mut c_void);
    settle(t.app);
    // In the middle: 150 each side of a 6-pixel divider.
    assert_eq!(taaj_ui_split_get_position(split), 150);
    assert_eq!(rect(left), (0, 0, 150, 100));
    assert_eq!(rect(right), (156, 0, 150, 100));
    assert_eq!(taaj_ui_widget_has_focus(left), 1, "the first side's widget takes the first focus");
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(split), 1, "then the divider");
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(right), 1, "then the second side");
    assert_eq!(taaj_ui_widget_grab_focus(left), 0);
    settle(t.app);
    assert_eq!(pixel(w, 150, 2), Theme::new(Format::XRGB8888).button_edge);
    assert_eq!(spoken(split), "left and right, split, 50 percent");
    // The focus on the divider: it is lit, the arrows move it.
    assert_eq!(taaj_ui_widget_grab_focus(split), 0);
    settle(t.app);
    assert_eq!(pixel(w, 150, 2), Theme::new(Format::XRGB8888).focus, "the divider lit");
    typed(w, "\x1b[C");
    settle(t.app);
    assert_eq!(taaj_ui_split_get_position(split), 158);
    assert_eq!(rect(right), (164, 0, 142, 100));
    typed(w, "\x1b[F");
    settle(t.app);
    assert_eq!(taaj_ui_split_get_position(split), 306 - 6 - 16, "the right side keeps 16");
    // Dragged: pressed 2 pixels into the divider, moved, let go.
    push(w, RawEvent::Pointer { x: 286, y: 50, buttons: 1 });
    push(w, RawEvent::Pointer { x: 102, y: 50, buttons: 1 });
    push(w, RawEvent::Pointer { x: 102, y: 50, buttons: 0 });
    settle(t.app);
    assert_eq!(taaj_ui_split_get_position(split), 100);
    assert_eq!(rect(left), (0, 0, 100, 100));
    assert_eq!(seen.len(), 3, "each move said once");
    assert!(seen.iter().all(|e| e.0 == Signal::Changed as i32));
    // A press on a side: its widget, not the divider.
    click(w, 200, 50);
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(right), 1);
    // The program's own place: kept in the room (and wanted for a larger
    // one), nothing sent.
    assert_eq!(taaj_ui_split_set_position(split, 1000), 0);
    assert_eq!(taaj_ui_split_set_position(split, -1), Error::Range.code());
    settle(t.app);
    assert_eq!(taaj_ui_split_get_position(split), 284);
    assert_eq!(seen.len(), 3);
    // The user's move wins over the place asked (kept for a larger room).
    assert_eq!(taaj_ui_widget_grab_focus(split), 0);
    typed(w, "\x1b[D");
    settle(t.app);
    assert_eq!(taaj_ui_split_get_position(split), 276, "moved, and not put back by the next layout");
    assert_eq!(seen.len(), 4);
    // A side destroyed: the other stays where it was.
    taaj_ui_widget_destroy(left);
    settle(t.app);
    assert_eq!(rect(right), (282, 0, 24, 100));
    // In high contrast: the divider in its edge colour.
    let hc = Theme::high_contrast(Format::XRGB8888);
    with(|state| {
        state.window_mut(Handle(w as u64))?.theme = hc;
        state.window_mut(Handle(w as u64))?.dirty = true;
        Ok(())
    })
    .unwrap();
    settle(t.app);
    assert_eq!(pixel(w, 277, 2), hc.focus, "focused: the accent's shade");
    assert_eq!(taaj_ui_widget_grab_focus(right), 0);
    settle(t.app);
    assert_eq!(pixel(w, 277, 2), hc.button_edge);
    // One over the other.
    let w2 = window(t.app, 100, 206);
    let over = taaj_ui_split_new(t.app, 0);
    let top = unsafe { taaj_ui_label_new(t.app, c"top".as_ptr()) };
    assert_eq!(taaj_ui_split_add(over, top), 0);
    assert_eq!(taaj_ui_split_set_position(over, 40), 0);
    assert_eq!(taaj_ui_window_set_child(w2, over), 0);
    settle(t.app);
    assert_eq!(rect(top), (0, 0, 100, 40));
    assert_eq!(spoken(over), "top and bottom, split, 20 percent", "40 of 200");
    // A place the first layout cannot hold is kept for a larger one.
    let w3 = window(t.app, 100, 50);
    let wide = taaj_ui_split_new(t.app, 1);
    assert_eq!(taaj_ui_split_get_position(wide), -1, "the middle, not known yet");
    assert_eq!(taaj_ui_split_set_position(wide, 150), 0);
    assert_eq!(taaj_ui_window_set_child(w3, wide), 0);
    settle(t.app);
    assert_eq!(taaj_ui_split_get_position(wide), 100 - 6 - 16, "as far as the room goes");
    with(|state| {
        let handle = Handle(wide as u64);
        state.layout(handle, Rect::new(0, 0, 300, 50));
        Ok(())
    })
    .unwrap();
    assert_eq!(taaj_ui_split_get_position(wide), 150, "placed once the room held it");
    with(|state| match &state.object(Handle(wide as u64))?.kind {
        Kind::Split(data) => {
            assert_eq!(data.wanted, None);
            assert_eq!(data.pane.position(), 150);
            Ok(())
        }
        _ => Err(Error::Kind),
    })
    .unwrap();
}

#[test]
fn a_progress_bar_fills_and_its_busy_band_stands_still_when_asked() {
    let t = start();
    let w = window(t.app, 220, 60);
    let bar = taaj_ui_progress_new(t.app);
    assert_eq!(taaj_ui_window_set_child(w, bar), 0);
    settle(t.app);
    assert_eq!(taaj_ui_progress_get(bar), 0);
    assert_eq!(spoken(bar), "progress bar, 0 %");
    assert_eq!(taaj_ui_progress_set(bar, 1, 4), 0);
    settle(t.app);
    assert_eq!(taaj_ui_progress_get(bar), 250);
    assert_eq!(spoken(bar), "progress bar, 25 %");
    let theme = Theme::new(Format::XRGB8888);
    let (_, _, width, _) = rect(bar);
    assert_eq!(pixel(w, 2, 2), theme.focus, "the part done, in the accent's shade");
    assert_eq!(pixel(w, width - 3, 2), theme.panel, "the rest");
    assert_eq!(taaj_ui_widget_grab_focus(bar), Error::Kind.code(), "never focused");
    // Busy: each pulse moves the band.
    assert_eq!(taaj_ui_progress_set_busy(bar, 1), 0);
    assert_eq!(taaj_ui_progress_get(bar), -1);
    assert_eq!(spoken(bar), "progress bar, busy");
    settle(t.app);
    let mut seen = Vec::new();
    for _ in 0..30 {
        assert_eq!(taaj_ui_progress_pulse(bar), 1);
        settle(t.app);
        seen.push((1..width - 1).find(|&x| pixel(w, x, 2) == theme.focus));
    }
    assert!(seen.windows(2).any(|pair| pair[0] != pair[1]), "it moved: {seen:?}");
    // Reduce motion: still, striped; pulses move nothing.
    push(w, RawEvent::ReduceMotion(true));
    settle(t.app);
    assert_eq!(taaj_ui_progress_pulse(bar), 0);
    settle(t.app);
    assert_eq!(pixel(w, 1, 2), theme.focus, "the first stripe");
    assert_eq!(pixel(w, 9, 2), theme.panel, "a gap");
    push(w, RawEvent::ReduceMotion(false));
    settle(t.app);
    assert_eq!(taaj_ui_progress_pulse(bar), 1, "moving again");
    // High contrast: still too.
    push(w, RawEvent::Contrast(true));
    settle(t.app);
    assert_eq!(taaj_ui_progress_pulse(bar), 0);
    let hc = Theme::high_contrast(Format::XRGB8888);
    assert_eq!(pixel(w, 1, 2), hc.focus);
    // An amount ends busy.
    assert_eq!(taaj_ui_progress_set(bar, 3, 3), 0);
    assert_eq!(taaj_ui_progress_get(bar), 1000);
    assert_eq!(taaj_ui_progress_pulse(bar), 0);
    assert_eq!(taaj_ui_progress_set(w, 1, 2), Error::Kind.code());
}

#[test]
fn a_slider_and_a_spin_box_take_keys_the_pointer_and_the_wheel() {
    let t = start();
    let w = window(t.app, 240, 120);
    let column = taaj_ui_box_new(t.app, 1, 4, 4);
    let slider = taaj_ui_slider_new(t.app, 0, 100, 5, 0);
    let spin = taaj_ui_spin_new(t.app, -10, 99, 3);
    let after = taaj_ui_entry_new(t.app, 4);
    for widget in [slider, spin, after] {
        assert_eq!(taaj_ui_box_add(column, widget, 0), 0);
    }
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    let mut seen: Seen = Vec::new();
    for widget in [slider, spin] {
        taaj_ui_signal_connect(widget, Signal::Changed as c_int, Some(record), &mut seen as *mut Seen as *mut c_void);
    }
    settle(t.app);
    let get = |widget: *mut c_void, spin: bool| {
        let mut value = -999;
        let answer = unsafe { if spin { taaj_ui_spin_get(widget, &mut value) } else { taaj_ui_slider_get(widget, &mut value) } };
        assert_eq!(answer, 0);
        value
    };
    assert_eq!(get(slider, false), 0);
    assert_eq!(get(spin, true), 0, "0 is in the range");
    assert_eq!(unsafe { taaj_ui_slider_get(slider, null_mut()) }, Error::Invalid.code());
    assert_eq!(unsafe { taaj_ui_spin_get(slider, &mut 0) }, Error::Kind.code());
    // The slider has the first focus: Right, Page Up, End.
    assert_eq!(taaj_ui_widget_has_focus(slider), 1);
    assert_eq!(spoken(slider), "0, slider, 0 to 100");
    typed(w, "\x1b[C\x1b[5~");
    settle(t.app);
    assert_eq!(get(slider, false), 15);
    assert_eq!(seen.len(), 2);
    let theme = Theme::new(Format::XRGB8888);
    let (sx, sy, sw, sh) = rect(slider);
    assert_eq!(pixel(w, (sx + 2) as u32, (sy + sh as i32 / 2) as u32), theme.focus, "the part up to the knob");
    assert_eq!(pixel(w, (sx + sw as i32 - 3) as u32, (sy + sh as i32 / 2) as u32), theme.button_edge, "the rest of the track");
    // A press at the end: the most.
    click(w, sx + sw as i32 - 1, sy + sh as i32 / 2);
    settle(t.app);
    assert_eq!(get(slider, false), 100);
    // The wheel over it: a step less.
    push(w, RawEvent::Wheel { x: sx + 10, y: sy + 5, clicks: -1 });
    settle(t.app);
    assert_eq!(get(slider, false), 95);
    assert_eq!(taaj_ui_slider_set(slider, 43), 0);
    assert_eq!(get(slider, false), 45, "on a step");
    let changes = seen.len();
    // The spin box: Tab, typed, Tab away takes it.
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(spin), 1);
    assert_eq!(spoken(spin), "0, spin box, -10 to 99");
    typed(w, "\x7f42x\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(after), 1);
    assert_eq!(get(spin, true), 42, "taken as the focus left");
    assert_eq!(seen.len(), changes + 1);
    // Left by the program's grab_focus: taken too, CHANGED.
    assert_eq!(taaj_ui_widget_grab_focus(spin), 0);
    settle(t.app);
    typed(w, "\x7f\x7f7");
    settle(t.app);
    assert_eq!(taaj_ui_widget_grab_focus(after), 0);
    settle(t.app);
    assert_eq!(get(spin, true), 7);
    assert_eq!(seen.len(), changes + 2);
    let changes = seen.len() - 1;
    // The cursor stays where the keys put it across a layout: a digit
    // typed after Home goes first.
    assert_eq!(taaj_ui_widget_grab_focus(spin), 0);
    typed(w, "\x1b[H");
    settle(t.app);
    typed(w, "4\r");
    settle(t.app);
    assert_eq!(get(spin, true), 47);
    let changes = changes + 1;
    assert_eq!(taaj_ui_spin_set(spin, 42), 0);
    // Its up button, a press; the wheel.
    let (px, py, pw, _) = rect(spin);
    click(w, px + pw as i32 - 4, py + 3);
    settle(t.app);
    assert_eq!(get(spin, true), 45);
    push(w, RawEvent::Wheel { x: px + 4, y: py + 4, clicks: 1 });
    settle(t.app);
    assert_eq!(get(spin, true), 48);
    assert_eq!(taaj_ui_spin_set(spin, 1000), 0);
    assert_eq!(get(spin, true), 99);
    assert_eq!(seen.len(), changes + 3, "the program's own set sends nothing");
    // Vertical: up is more.
    let w2 = window(t.app, 40, 140);
    let upright = taaj_ui_slider_new(t.app, 0, 10, 1, 1);
    assert_eq!(taaj_ui_window_set_child(w2, upright), 0);
    settle(t.app);
    typed(w2, "\x1b[A");
    settle(t.app);
    assert_eq!(get(upright, false), 1);
}

#[test]
fn a_toolbar_clicks_by_keys_and_pointer_and_a_status_bar_is_said() {
    let t = start();
    let w = window(t.app, 300, 120);
    let column = taaj_ui_box_new(t.app, 1, 0, 0);
    let tools = taaj_ui_toolbar_new(t.app);
    let middle = taaj_ui_entry_new(t.app, 4);
    let status = taaj_ui_statusbar_new(t.app);
    assert_eq!(taaj_ui_widget_grab_focus(tools), Error::Kind.code(), "empty: no stop");
    for (n, label) in [c"New", c"Open", c"Save"].iter().enumerate() {
        assert_eq!(unsafe { taaj_ui_toolbar_append(tools, label.as_ptr()) }, n as i32);
    }
    assert_eq!(unsafe { taaj_ui_toolbar_append(status, c"X".as_ptr()) }, Error::Kind.code());
    assert_eq!(unsafe { taaj_ui_toolbar_append(tools, null_mut()) }, Error::Invalid.code());
    assert_eq!(taaj_ui_box_add(column, tools, 0), 0);
    assert_eq!(taaj_ui_box_add(column, middle, 1), 0);
    assert_eq!(taaj_ui_box_add(column, status, 0), 0);
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    let mut seen: Seen = Vec::new();
    taaj_ui_signal_connect(tools, Signal::Clicked as c_int, Some(record), &mut seen as *mut Seen as *mut c_void);
    assert_eq!(taaj_ui_signal_connect(status, Signal::Clicked as c_int, Some(record), null_mut()), Error::Kind.code());
    settle(t.app);
    // The toolbar is the first stop: Right, Enter.
    assert_eq!(taaj_ui_widget_has_focus(tools), 1);
    assert_eq!(spoken(tools), "New, toolbar button, 1 of 3");
    typed(w, "\x1b[C\r");
    settle(t.app);
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].0, seen[0].1), (Signal::Clicked as i32, 1));
    // The lit button in the accent's focus shade; the status bar's line
    // in the border colour, along the window's foot.
    let theme = Theme::new(Format::XRGB8888);
    let (_, ty, _, th) = rect(tools);
    assert!((0..300).any(|x| pixel(w, x, (ty + 3) as u32) == theme.focus), "the lit button's ring");
    let (sx, sy, sw, sh) = rect(status);
    assert_eq!((sx, sw), (0, 300));
    assert_eq!(sy as u32 + sh, 120, "at the foot");
    assert_eq!(pixel(w, 10, sy as u32), theme.border);
    assert!(th >= 20);
    // A press on Save, let go there: clicked 2.
    // Save's place: after New's and Open's buttons (their labels, 10
    // pixels each side, 4 between).
    let save_x = (4 + (3 * CELL_WIDTH + 24) + (4 * CELL_WIDTH + 24) + 5) as i32;
    click(w, save_x, ty + 8);
    settle(t.app);
    assert_eq!(seen.len(), 2);
    assert_eq!((seen[1].0, seen[1].1), (Signal::Clicked as i32, 2));
    // Tab: the entry, then round past the status bar to the toolbar.
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(middle), 1);
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(tools), 1, "the status bar is no stop");
    // The status bar's text: drawn and said.
    assert_eq!(unsafe { taaj_ui_statusbar_set_text(status, c"Saved".as_ptr()) }, 0);
    assert_eq!(unsafe { taaj_ui_statusbar_set_text(tools, c"x".as_ptr()) }, Error::Kind.code());
    settle(t.app);
    assert_eq!(spoken(status), "status: Saved");
    let text = (0..300).flat_map(|x| (sy as u32 + 1..120).map(move |y| (x, y))).filter(|&(x, y)| pixel(w, x, y) == theme.text).count();
    assert!(text > 10, "its text drawn");
    // High contrast: the ring in its focus shade.
    push(w, RawEvent::Contrast(true));
    settle(t.app);
    let hc = Theme::high_contrast(Format::XRGB8888);
    assert!((0..300).any(|x| pixel(w, x, (ty + 3) as u32) == hc.focus));
    // Too narrow for its first button: no stop, the focus moved on.
    let w2 = window(t.app, 30, 80);
    let row = taaj_ui_box_new(t.app, 1, 0, 0);
    let narrow = taaj_ui_toolbar_new(t.app);
    let entry = taaj_ui_entry_new(t.app, 4);
    assert_eq!(unsafe { taaj_ui_toolbar_append(narrow, c"Settings".as_ptr()) }, 0);
    assert_eq!(taaj_ui_box_add(row, narrow, 0), 0);
    assert_eq!(taaj_ui_box_add(row, entry, 0), 0);
    assert_eq!(taaj_ui_window_set_child(w2, row), 0);
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(narrow), 0);
    assert_eq!(taaj_ui_widget_has_focus(entry), 1);
    assert_eq!(taaj_ui_widget_grab_focus(narrow), Error::Kind.code());
}

#[test]
fn a_date_picker_and_a_colour_picker_take_keys_presses_and_typing() {
    let t = start();
    let w = window(t.app, 320, 360);
    let column = taaj_ui_box_new(t.app, 1, 4, 4);
    let date = taaj_ui_datepicker_new(t.app, 2027, 2, 30);
    let colour = taaj_ui_colorpicker_new(t.app, 0xFF12_3456);
    let after = taaj_ui_entry_new(t.app, 4);
    for widget in [date, colour, after] {
        assert_eq!(taaj_ui_box_add(column, widget, 0), 0);
    }
    assert_eq!(taaj_ui_window_set_child(w, column), 0);
    let mut seen: Seen = Vec::new();
    for widget in [date, colour] {
        taaj_ui_signal_connect(widget, Signal::Changed as c_int, Some(record), &mut seen as *mut Seen as *mut c_void);
    }
    settle(t.app);
    let day = |widget: *mut c_void| {
        let (mut y, mut m, mut d) = (0, 0, 0);
        assert_eq!(unsafe { taaj_ui_datepicker_get(widget, &mut y, &mut m, &mut d) }, 0);
        (y, m, d)
    };
    let rgb = |widget: *mut c_void| {
        let mut rgb = 0u32;
        assert_eq!(unsafe { taaj_ui_colorpicker_get(widget, &mut rgb) }, 0);
        rgb
    };
    assert_eq!(day(date), (2027, 2, 28), "fitted");
    assert_eq!(rgb(colour), 0x12_3456, "higher bits dropped");
    assert_eq!(unsafe { taaj_ui_datepicker_get(date, null_mut(), &mut 0, &mut 0) }, Error::Invalid.code());
    assert_eq!(unsafe { taaj_ui_colorpicker_get(colour, null_mut()) }, Error::Invalid.code());
    assert_eq!(unsafe { taaj_ui_colorpicker_get(date, &mut 0) }, Error::Kind.code());
    assert_eq!(taaj_ui_datepicker_set(colour, 1, 1, 1), Error::Kind.code());
    // The date picker has the first focus: Right, Down, Page Down.
    assert_eq!(taaj_ui_widget_has_focus(date), 1);
    assert_eq!(spoken(date), "2027-02-28, Sunday, date picker");
    typed(w, "\x1b[C");
    settle(t.app);
    assert_eq!(day(date), (2027, 3, 1));
    typed(w, "\x1b[B\x1b[6~");
    settle(t.app);
    assert_eq!(day(date), (2027, 4, 8));
    assert_eq!(seen.len(), 3);
    let theme = Theme::new(Format::XRGB8888);
    let hc = Theme::high_contrast(Format::XRGB8888);
    // The chosen day ringed: April 2027 starts on a Thursday, so the 8th
    // is the second week's Thursday. Found as the ring's colour in the
    // grid, under the top two rows.
    let (dx, dy, dw, _) = rect(date);
    let (cw, week) = (dw / 7, text_height() + 8);
    let (cell_x, cell_y) = (dx + (dw - 7 * cw) as i32 / 2 + 3 * cw as i32, dy + (2 * text_height() + 18) as i32 + week as i32);
    let ring = |theme: &Theme| {
        pixel(w, cell_x as u32, cell_y as u32) == theme.focus
            && pixel(w, cell_x as u32 + 2, cell_y as u32 + 2) == theme.panel
            && pixel(w, cell_x as u32 + 3, cell_y as u32 + 3) == theme.title_focused
    };
    assert!(ring(&theme), "the 8th ringed, a gap, the selection");
    // A press on the arrow after: the month turns, the day kept.
    click(w, dx + dw as i32 - 8, dy + 6);
    settle(t.app);
    assert_eq!(day(date), (2027, 5, 8));
    // The wheel over it: the month before.
    push(w, RawEvent::Wheel { x: dx + 20, y: dy + 60, clicks: 1 });
    settle(t.app);
    assert_eq!(day(date), (2027, 4, 8));
    assert_eq!(seen.len(), 5);
    assert_eq!(taaj_ui_datepicker_set(date, 2024, 2, 29), 0);
    assert_eq!(day(date), (2024, 2, 29));
    assert_eq!(seen.len(), 5, "the program's own set sends nothing");
    // The colour picker: Tab, Right (the first swatch), typed and taken
    // as the focus leaves.
    typed(w, "\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(colour), 1);
    assert_eq!(spoken(colour), "#123456, colour picker");
    typed(w, "\x1b[C\x1b[C");
    settle(t.app);
    assert_eq!(rgb(colour), 0x2B6CB0);
    assert_eq!(spoken(colour), "#2b6cb0, blue, colour picker");
    // Typed at once: in place of the colour shown.
    typed(w, "80ff00\t");
    settle(t.app);
    assert_eq!(taaj_ui_widget_has_focus(after), 1);
    assert_eq!(rgb(colour), 0x80FF00, "taken as the focus left");
    assert_eq!(seen.len(), 8);
    // A press on a swatch: the last, graphite.
    let (cx, cy, _, _) = rect(colour);
    let side = text_height() + 10;
    click(w, cx + 3 + 7 * (side as i32 + 8) + 4, cy + 3 + 4);
    settle(t.app);
    assert_eq!(rgb(colour), 0x5A6478);
    assert_eq!(seen.len(), 9);
    // Drawn: the swatch ringed in the accent's shade, the patch the colour.
    assert_eq!(pixel(w, (cx + 7 * (side as i32 + 8)) as u32, cy as u32), theme.focus);
    assert_eq!(taaj_ui_colorpicker_set(colour, 0xC0392B), 0);
    assert_eq!(seen.len(), 9);
    assert_eq!(spoken(colour), "#c0392b, red, colour picker");
    // High contrast: the rings in its focus colour (the 8th of April
    // chosen again).
    assert_eq!(taaj_ui_datepicker_set(date, 2027, 4, 8), 0);
    assert_eq!(taaj_ui_widget_grab_focus(date), 0);
    push(w, RawEvent::Contrast(true));
    settle(t.app);
    assert!(ring(&hc), "the 8th ringed in high contrast");
}
