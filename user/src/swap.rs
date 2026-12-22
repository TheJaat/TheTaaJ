//! Swap (E5): memory a program may have more of than the machine has
//! free. Asked of `swapd` (the "swap" service); what it hands out is a
//! paged object (K88) whose pager it is. Memory short, the kernel sends
//! its pages to swapd, which keeps them in a file on the disk, and drops
//! them; touched again, they come back. The memory lasts while the
//! `Swap` lives: dropping it (or the program ending) gives it back.

use protocols::swap;

use crate::{Error, Handle};

/// Swap memory, mapped writable.
pub struct Swap {
    memory: Handle,
    /// The sending end of the channel swapd keeps (its life): closed,
    /// the memory goes.
    life: Handle,
    base: *mut u8,
    size: u64,
}

impl Swap {
    /// `size` bytes of swap memory, zeroed, mapped writable. NotFound
    /// if this program may not ask for swap; OutOfMemory if the swap
    /// file has no room.
    pub fn new(size: u64) -> Result<Swap, Error> {
        let service = crate::services().and_then(|services| services.lookup(swap::NAME).ok()).ok_or(Error::NotFound)?;
        let (answer_ours, answer_theirs) = crate::channel_create()?;
        let mut message = [0u8; 16];
        // LiveMemory (swap 2): swapd makes the life channel and gives
        // this program its sending end; it never reads an end of ours
        // (swapd-hostile-1).
        let length = swap::LiveMemory { size }.encode(&mut message).ok_or(Error::InvalidArgument)?;
        let sent = crate::send(service, &message[..length], &[answer_theirs]);
        let _ = crate::close(service);
        if let Err(error) = sent {
            let _ = crate::close(answer_ours);
            return Err(error);
        }
        let mut reply = [0u8; 8];
        let mut handles = [0u64; 2];
        let got = crate::receive(answer_ours, &mut reply, &mut handles);
        let _ = crate::close(answer_ours);
        let given = match got {
            Ok((n, 2)) => swap::Kept::decode(&reply[..n]).filter(|kept| kept.status == 0).map(|_| (handles[0], handles[1])),
            Ok((_, count)) => {
                // Not an answer of two: whatever came, closed.
                for &handle in &handles[..count.min(2)] {
                    let _ = crate::close(handle);
                }
                None
            }
            Err(_) => None,
        };
        let Some((memory, life)) = given else {
            return Err(if matches!(got, Ok((n, _)) if reply[..n].first() == Some(&1)) { Error::OutOfMemory } else { Error::InvalidArgument });
        };
        match crate::memory_map(memory, true) {
            Ok(base) => Ok(Swap { memory, life, base, size: size.next_multiple_of(crate::page_size()) }),
            Err(error) => {
                let _ = crate::close(memory);
                let _ = crate::close(life);
                Err(error)
            }
        }
    }

    /// Where it is mapped, and how many bytes.
    pub fn as_ptr(&self) -> *mut u8 {
        self.base
    }

    pub fn len(&self) -> u64 {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }
}

impl Drop for Swap {
    fn drop(&mut self) {
        let _ = crate::memory_unmap(self.base);
        let _ = crate::close(self.memory);
        let _ = crate::close(self.life);
    }
}
