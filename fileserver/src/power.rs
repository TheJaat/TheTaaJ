//! The file service before a suspend (fs-suspend-1, K158 with
//! MaK-WSL's suspend-3): what it does when power says one is coming.
//!
//! The service holds suspends (`taaj::power_hold`, on its power.watch
//! channel): power waits for its Ready, 2 s at most, before the machine
//! sleeps. On "suspending" (`abi::power::EVENT_SUSPENDING`) the service:
//!   1. commits what it holds - files made by OPEN answered before their
//!      commit (smallfiles-3's etc/fs-defer), if any: every other change
//!      was on the disk before it was answered;
//!   2. flushes the device: a cache's held blocks, then the disk's own
//!      write cache (the block protocol's FLUSH);
//!   3. says Ready.
//! In that order, and Ready only after both: a power cut while asleep
//! (a battery that runs out) then loses nothing that was answered.
//!
//! After the wake there is nothing to redo: what was on the disk still
//! is. And requests that come after Ready are served as ever - a
//! suspend can be cancelled, and the machine may not stop at once; each
//! of them is committed before it is answered, as always.
//!
//! Apart from the channels, so the host tests it: the service gives a
//! `PowerChannel` that sends Ready.

use crate::{Status, Store};

/// Power's side, as the service needs it.
pub trait PowerChannel {
    /// Tells power this service is ready for the suspend.
    fn ready(&mut self);
}

/// Event kind `kind` from power: if a suspend is coming, `store`'s held
/// changes committed and its device flushed, then Ready. Returns what
/// it did: None for another kind of event; Some(Ok) when ready; Some of
/// the error if the disk failed - Ready is sent all the same (waiting
/// would not mend a disk, and power would only wait out its 2 s), and
/// the service ends, as on any failed commit, for init to start it
/// again from what the disk holds.
pub fn on_event(kind: u8, store: &mut impl Store, power: &mut impl PowerChannel) -> Option<Result<(), Status>> {
    if kind != abi::power::EVENT_SUSPENDING {
        return None;
    }
    let done = store.commit_held().and_then(|()| store.sync());
    power.ready();
    Some(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::APPEND;
    use crate::DiskStore;
    use alloc::rc::Rc;
    use alloc::vec::Vec;
    use core::cell::RefCell;
    use taajfs::device::{BlockDevice, DeviceError, MemDevice};
    use taajfs::format::Block;
    use taajfs::format_volume;

    /// What reached the disk, and power, in order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        Write,
        Flush,
        Ready,
    }

    struct Recording {
        inner: MemDevice,
        log: Rc<RefCell<Vec<Step>>>,
    }

    impl BlockDevice for Recording {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
            self.log.borrow_mut().push(Step::Write);
            self.inner.write_block(number, buffer)
        }
        fn flush(&mut self) -> Result<(), DeviceError> {
            self.log.borrow_mut().push(Step::Flush);
            self.inner.flush()
        }
    }

    struct Power {
        log: Rc<RefCell<Vec<Step>>>,
    }

    impl PowerChannel for Power {
        fn ready(&mut self) {
            self.log.borrow_mut().push(Step::Ready);
        }
    }

    fn store() -> (DiskStore<Recording>, Power, Rc<RefCell<Vec<Step>>>) {
        let mut inner = MemDevice::new(256);
        format_volume(&mut inner, 256).unwrap();
        let log = Rc::new(RefCell::new(Vec::new()));
        let store = DiskStore::mount(Recording { inner, log: log.clone() }).unwrap();
        (store, Power { log: log.clone() }, log)
    }

    /// "Suspending": what is held is committed, then the device flushed,
    /// then Ready - in that order, Ready last, nothing written after the
    /// last flush; and a remount of the disk (the machine that never
    /// woke) finds the file.
    #[test]
    fn a_suspend_commits_then_flushes_then_says_ready() {
        let (mut store, mut power, log) = store();
        // A file made and held, not yet committed (as smallfiles-3's
        // deferral leaves one).
        store.hold();
        store.write("made", APPEND, &[]).unwrap();
        assert!(store.holds_changes());
        log.borrow_mut().clear();
        assert_eq!(on_event(abi::power::EVENT_SUSPENDING, &mut store, &mut power), Some(Ok(())));
        let steps = log.borrow().clone();
        assert_eq!(steps.last(), Some(&Step::Ready), "Ready last: {steps:?}");
        let ready = steps.len() - 1;
        let last_flush = steps.iter().rposition(|&s| s == Step::Flush).expect("a flush");
        assert_eq!(last_flush, ready - 1, "flushed just before Ready: {steps:?}");
        assert!(steps[..last_flush].contains(&Step::Write), "the held file written first: {steps:?}");
        assert!(!store.holds_changes(), "nothing held");
        let mut device = store.into_device().inner;
        let mut after = DiskStore::mount(core::mem::replace(&mut device, MemDevice::new(1))).unwrap();
        assert!(after.stat("made").is_ok(), "on the disk before Ready");
    }

    /// Nothing held: still a flush, then Ready. Another kind of event:
    /// nothing at all.
    #[test]
    fn only_a_suspend_is_acted_on() {
        let (mut store, mut power, log) = store();
        log.borrow_mut().clear();
        assert_eq!(on_event(abi::power::EVENT_WOKE, &mut store, &mut power), None);
        assert_eq!(on_event(abi::power::EVENT_BATTERY, &mut store, &mut power), None);
        assert!(log.borrow().is_empty(), "no flush, no Ready for other events");
        assert_eq!(on_event(abi::power::EVENT_SUSPENDING, &mut store, &mut power), Some(Ok(())));
        assert_eq!(*log.borrow(), [Step::Flush, Step::Ready]);
    }

    /// Requests after Ready (a suspend cancelled, or not yet happening)
    /// are served as ever: each committed before its answer - nothing
    /// lost, and nothing waits for a wake.
    #[test]
    fn requests_after_ready_are_served_and_committed_as_ever() {
        let (mut store, mut power, log) = store();
        store.write("before", 0, b"one").unwrap();
        assert_eq!(on_event(abi::power::EVENT_SUSPENDING, &mut store, &mut power), Some(Ok(())));
        log.borrow_mut().clear();
        store.hold();
        store.write("after", 0, b"two").unwrap();
        store.commit_held().unwrap();
        assert!(log.borrow().contains(&Step::Flush), "committed: flushed as every commit is");
        let mut device = store.into_device().inner;
        let mut after = DiskStore::mount(core::mem::replace(&mut device, MemDevice::new(1))).unwrap();
        let mut data = [0u8; 8];
        assert_eq!((after.read("before", 0, &mut data), after.read("after", 0, &mut data)), (Ok(3), Ok(3)));
    }
}
