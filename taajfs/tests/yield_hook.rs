//! The locks' yield hook before readers (j78-cache-2): `taajfs::sync`'s
//! rule is that a program sets it before any thread but one can reach a
//! lock, and `Volume::view` - how readers come - asserts it.
//!
//! Its own test program (each file under tests/ is one), so the hook is
//! not set by anything else first, and the crate is built as a program
//! uses it: without `cfg(test)`, whose tests yield through std's own.

use taajfs::device::MemDevice;
use taajfs::volume::format;
use taajfs::{Cache, Volume};

#[test]
fn a_view_wants_the_yield_hook_and_has_it_once_set() {
    let mut device = MemDevice::new(512);
    format(&mut device, 512).unwrap();
    let mut volume = Volume::mount(Cache::new(device, 64)).unwrap();
    volume.put("f", b"read through a view").unwrap();
    assert!(!taajfs::sync::yield_set(), "a hook set before anyone set one");
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = volume.view();
    }));
    assert!(refused.is_err(), "a view made before the yield hook was set");
    taajfs::sync::set_yield(std::thread::yield_now);
    assert!(taajfs::sync::yield_set());
    assert_eq!(volume.view().read_all("f").unwrap(), b"read through a view");
}
