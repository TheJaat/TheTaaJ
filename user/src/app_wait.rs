//! The arithmetic of `App::next_or` (app-wait-1): which handles one wait
//! watches, in which order, and what the ready index it gives back
//! names. Nothing here calls the kernel, so the host tests it from
//! `gui/tests/app_wait.rs`, as `latest_write` is tested.
//!
//! The program's extra handles come first and the window's channel
//! last. The kernel gives back the lowest index that is ready, so a
//! window kept busy (a drag sends a pointer report per move) cannot
//! starve an answer the program waits for; a ready extra handle is the
//! program's to take, after which it is no longer ready.

use alloc::vec::Vec;

/// What one wait found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Woke {
    /// A message (or a closed peer) on the window's channel.
    Window,
    /// The program's extra handle at this index of its list.
    Extra(usize),
    /// Nothing by the deadline.
    Timeout,
}

/// The most extra handles a wait may take beside the window's channel,
/// where the kernel watches at most `wait_max` (abi::WAIT_HANDLES_MAX).
pub const fn extra_max(wait_max: usize) -> usize {
    wait_max - 1
}

/// The handles to wait on: `extra`, then `window`.
pub fn handles(extra: &[u64], window: u64) -> Vec<u64> {
    let mut all = Vec::with_capacity(extra.len() + 1);
    all.extend_from_slice(extra);
    all.push(window);
    all
}

/// What the wait's answer names, `extra` handles having come first.
pub fn woke(ready: Option<usize>, extra: usize) -> Woke {
    match ready {
        None => Woke::Timeout,
        Some(index) if index < extra => Woke::Extra(index),
        // The window's channel is the last; an index past it is not one
        // the kernel gives, and is taken as the window, whose read then
        // says what is there.
        Some(_) => Woke::Window,
    }
}
