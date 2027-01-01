//! The harness's lying device (docs/design/ddk.md, "The must-pass
//! harness"): what `taaj-sdk driver test` makes a device say, told here
//! - at the device's boundary, in the library - because a real QEMU
//! device cannot be made to lie.
//!
//! After each wake of the driver's interrupt ([`crate::Interrupt::wait`])
//! the used ring of every queue set up through [`crate::virtio`] gets
//! the lie asked for, written where the device writes, once per new
//! entry - before the driver looks:
//! - `index`: the newest entry names a descriptor past the queue;
//! - `length`: its length is 0xffffffff;
//! - `jump`: the used index moves more than a ring ahead.
//!
//! (`storm` and `gone` are told by `Interrupt` and `Registers`.) A lie is
//! on only when `drivers.admin` asked for it, which no package's program
//! has. It is a robustness check of the driver, never the system's
//! security.

use abi::ddk;
#[cfg(feature = "rt")]
use alloc::vec::Vec;
#[cfg(feature = "rt")]
use taaj::sync::Mutex;

#[cfg(feature = "rt")]
/// One queue's used ring: where it is in this process, its size, and the
/// used index the last lie was told at.
struct Ring {
    used: usize,
    size: u16,
    told_at: u16,
}

#[cfg(feature = "rt")]
static RINGS: Mutex<Vec<Ring>> = Mutex::new(Vec::new());

#[cfg(feature = "rt")]
/// A queue's used ring at `used` (`size` entries), to lie in. One set up
/// again at the same place replaces the last.
///
/// # Safety
/// `used` must stay valid for 4 + 8 x `size` bytes while the driver runs.
pub(crate) unsafe fn ring(used: *mut u8, size: u16) {
    let mut rings = RINGS.lock();
    rings.retain(|ring| ring.used != used as usize);
    // SAFETY: the caller's promise.
    let index = unsafe { read16(used, 2) };
    rings.push(Ring { used: used as usize, size, told_at: index });
}

#[cfg(feature = "rt")]
/// Tells `lie` in every ring whose device wrote a new entry since the
/// last.
pub(crate) fn tell(lie: u8) {
    if !matches!(lie, ddk::LIES_INDEX | ddk::LIES_LENGTH | ddk::LIES_JUMP) {
        return;
    }
    for ring in RINGS.lock().iter_mut() {
        // SAFETY: `ring`'s promise.
        unsafe { told(lie, ring.used as *mut u8, ring.size, &mut ring.told_at) };
    }
}

/// Tells `lie` in the used ring at `used` if its index moved since
/// `told_at`. Whether it did.
///
/// # Safety
/// `used` valid for 4 + 8 x `size` bytes.
pub unsafe fn told(lie: u8, used: *mut u8, size: u16, told_at: &mut u16) -> bool {
    // SAFETY: the caller's promise, for every access below.
    unsafe {
        let index = read16(used, 2);
        if index == *told_at || size == 0 {
            return false;
        }
        let newest = 4 + 8 * usize::from(index.wrapping_sub(1) % size);
        match lie {
            ddk::LIES_INDEX => write32(used, newest, u32::from(size) + 7),
            ddk::LIES_LENGTH => write32(used, newest + 4, u32::MAX),
            ddk::LIES_JUMP => {
                let jumped = index.wrapping_add(size).wrapping_add(1);
                write16(used, 2, jumped);
                *told_at = jumped;
                return true;
            }
            _ => return false,
        }
        *told_at = index;
        true
    }
}

unsafe fn read16(base: *mut u8, offset: usize) -> u16 {
    // SAFETY: the caller's.
    u16::from_le(unsafe { base.add(offset).cast::<u16>().read_volatile() })
}

unsafe fn write16(base: *mut u8, offset: usize, value: u16) {
    // SAFETY: the caller's.
    unsafe { base.add(offset).cast::<u16>().write_volatile(value.to_le()) }
}

unsafe fn write32(base: *mut u8, offset: usize, value: u32) {
    // SAFETY: the caller's.
    unsafe { base.add(offset).cast::<u32>().write_volatile(value.to_le()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A used ring of 4 entries, index `index`, entry n = (n, 16).
    fn ring(index: u16) -> [u32; 9] {
        let mut words = [0u32; 9];
        words[0] = u32::from(index) << 16;
        for n in 0..4 {
            words[1 + 2 * n] = n as u32;
            words[2 + 2 * n] = 16;
        }
        words
    }

    #[test]
    fn each_lie_once_per_new_entry() {
        let mut words = ring(1);
        let used = words.as_mut_ptr().cast::<u8>();
        let mut told_at = 0;
        assert!(unsafe { told(ddk::LIES_INDEX, used, 4, &mut told_at) });
        assert_eq!((words[1], told_at), (11, 1), "entry 0 names descriptor 11, past the queue");
        assert!(!unsafe { told(ddk::LIES_INDEX, used, 4, &mut told_at) }, "told once");

        let mut words = ring(6);
        let used = words.as_mut_ptr().cast::<u8>();
        let mut told_at = 5;
        assert!(unsafe { told(ddk::LIES_LENGTH, used, 4, &mut told_at) });
        assert_eq!(words[2 + 2], u32::MAX, "entry (6 - 1) % 4 = 1's length");

        let mut words = ring(2);
        let used = words.as_mut_ptr().cast::<u8>();
        let mut told_at = 1;
        assert!(unsafe { told(ddk::LIES_JUMP, used, 4, &mut told_at) });
        assert_eq!(((words[0] >> 16) as u16, told_at), (7, 7), "more than a ring ahead");

        let mut words = ring(3);
        let mut told_at = 0;
        assert!(!unsafe { told(ddk::LIES_STORM, words.as_mut_ptr().cast(), 4, &mut told_at) });
        assert!(!unsafe { told(ddk::LIES_INDEX, words.as_mut_ptr().cast(), 0, &mut told_at) });
    }

    /// What `virtio::Queue` makes of each ring lie: skipped, cut, broken -
    /// never a descriptor it did not give, never more than it let the
    /// device write.
    #[test]
    fn the_library_s_queue_survives_each_lie() {
        for lie in [ddk::LIES_INDEX, ddk::LIES_LENGTH, ddk::LIES_JUMP] {
            let layout = ::virtio::Layout::legacy(4);
            let mut memory = alloc::vec![0u64; layout.total / 8 + 1];
            let base = memory.as_mut_ptr().cast::<u8>();
            // SAFETY: the memory is the queue's, aligned for its fields.
            let mut queue = unsafe { ::virtio::Queue::modern(base, layout) };
            let head = queue.submit(&[::virtio::Buffer { physical: 0x1000, length: 32, device_writes: true }]).unwrap();
            // The device: its entry, then the index.
            // SAFETY: inside the queue's memory.
            unsafe {
                let used = base.add(layout.used);
                write32(used, 4, u32::from(head));
                write32(used, 8, 32);
                write16(used, 2, 1);
                let mut told_at = 0;
                assert!(told(lie, used, 4, &mut told_at));
            }
            let taken = queue.take_used();
            match lie {
                ddk::LIES_INDEX => assert_eq!(taken, None, "a descriptor never given: skipped"),
                ddk::LIES_LENGTH => assert_eq!(taken, Some((head, 32)), "cut to what the buffer holds"),
                _ => assert!(taken.is_none() && queue.broken(), "a ring ahead: broken"),
            }
            assert!(queue.lies() >= 1);
        }
    }
}
