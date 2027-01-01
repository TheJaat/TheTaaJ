//! `taaj::app_wait` (`user/src/app_wait.rs`): which handles
//! `App::next_or` waits on and what the kernel's ready index names
//! (app-wait-1), tested on the host: the user crate is built for TheTaaJ
//! only, and the file uses only `alloc`, so it is taken here as a module
//! of its own.

extern crate alloc;

#[path = "../../user/src/app_wait.rs"]
mod app_wait;

use app_wait::{extra_max, handles, woke, Woke};

#[test]
fn the_extra_handles_come_first_and_the_window_last() {
    assert_eq!(handles(&[], 9), [9]);
    assert_eq!(handles(&[4, 5, 6], 9), [4, 5, 6, 9]);
}

#[test]
fn a_ready_index_names_an_extra_handle_or_the_window() {
    assert_eq!(woke(Some(0), 3), Woke::Extra(0));
    assert_eq!(woke(Some(2), 3), Woke::Extra(2));
    assert_eq!(woke(Some(3), 3), Woke::Window);
    assert_eq!(woke(Some(0), 0), Woke::Window, "no extra handles: index 0 is the window");
}

#[test]
fn nothing_ready_by_the_deadline_is_a_timeout() {
    assert_eq!(woke(None, 0), Woke::Timeout);
    assert_eq!(woke(None, 5), Woke::Timeout);
}

#[test]
fn the_window_takes_one_of_the_kernels_places() {
    // abi::WAIT_HANDLES_MAX is 256.
    assert_eq!(extra_max(256), 255);
    let extra: Vec<u64> = (0..extra_max(256) as u64).collect();
    let all = handles(&extra, 1000);
    assert_eq!(all.len(), 256);
    assert_eq!(woke(Some(255), extra.len()), Woke::Window);
    assert_eq!(woke(Some(254), extra.len()), Woke::Extra(254));
}
