//! Swap (E5): memory a program may have more of than the machine has
//! free. Asked of `swapd` (the "swap" service); what it hands out is a
//! paged object (K88) whose pager it is. Memory short, the kernel sends
//! its pages to swapd, which keeps them in a file on the disk, and drops
//! them; touched again, they come back. The memory lasts while the
//! `Swap` lives: dropping it (or the program ending) gives it back.

use protocols::swap;

use crate::{Error, Handle};

/// swapd's least piece (its PIECE_MIN): a smaller piece is refused.
const PIECE_MIN: u64 = 1 << 20;

/// Swap memory, mapped writable.
///
/// A heap's session with one piece (k289-1, K289): this program makes
/// the memory itself, on the session's pager channel, so its pages are
/// counted against this program - as its heap's are (K208) - and not
/// against swapd, as LiveMemory's were (swapd made those, 64 of them for
/// any program given "swap", past the asker's own limit). swapd refuses
/// LiveMemory since.
pub struct Swap {
    memory: Handle,
    /// The session's sending end: closed, swapd gives the piece back.
    session: Handle,
    /// The session's pager channel's sending end, the piece made on it.
    pager: Handle,
    base: *mut u8,
    size: u64,
}

impl Swap {
    /// `size` bytes of swap memory, zeroed, mapped writable - at least a
    /// piece's least, 1 MiB, is kept. NotFound if this program may not
    /// ask for swap; OutOfMemory if the swap file has no room, or swapd
    /// has no session left.
    pub fn new(size: u64) -> Result<Swap, Error> {
        if size == 0 || size > abi::MEMORY_MAX {
            return Err(Error::InvalidArgument);
        }
        let size = size.next_multiple_of(crate::page_size());
        let service = crate::services().and_then(|services| services.lookup(swap::NAME).ok()).ok_or(Error::NotFound)?;
        let mut message = [0u8; 8];
        let sent = crate::channel_create().and_then(|(answer, answer_theirs)| {
            let length = swap::HeapSession.encode(&mut message).ok_or(Error::InvalidArgument)?;
            match crate::send(service, &message[..length], &[answer_theirs]) {
                Ok(()) => Ok(answer),
                Err(error) => {
                    let _ = crate::close(answer);
                    let _ = crate::close(answer_theirs);
                    Err(error)
                }
            }
        });
        let _ = crate::close(service);
        // Kept's handles: the pager channel's end, then the session's.
        let (pager, session) = crate::allocator::kept(sent?)?;
        let made = Self::piece(session, pager, size.max(PIECE_MIN));
        match made {
            Ok((memory, base)) => Ok(Swap { memory, session, pager, base, size }),
            Err(error) => {
                // The session closed: swapd ends it, and anything of it.
                let _ = crate::close(session);
                let _ = crate::close(pager);
                Err(error)
            }
        }
    }

    /// The piece: made on `pager`, mapped, then registered on `session`
    /// (as the heap's `add_piece`: mapped first, so a stretch swapd keeps
    /// is never one this program cannot use; nothing touches it before).
    fn piece(session: Handle, pager: Handle, size: u64) -> Result<(Handle, *mut u8), Error> {
        // Zero-filled by the kernel (ZERO): a page never stored is not
        // asked of swapd. A kernel without the flag refuses it.
        let memory = match crate::memory_paged_flags(size, pager, 0, abi::pager::SWAP | abi::pager::ZERO) {
            Err(Error::InvalidArgument) => crate::memory_paged(size, pager, 0, true)?,
            made => made?,
        };
        let base = match crate::memory_map(memory, true) {
            Ok(base) => base,
            Err(error) => {
                let _ = crate::close(memory);
                return Err(error);
            }
        };
        let registered = crate::duplicate(memory, abi::rights::WRITE | abi::rights::TRANSFER).and_then(|theirs| {
            let (answer, answer_theirs) = match crate::channel_create() {
                Ok(ends) => ends,
                Err(error) => {
                    let _ = crate::close(theirs);
                    return Err(error);
                }
            };
            let mut message = [0u8; 24];
            let Some(length) = (swap::Piece { key: 0, size }).encode(&mut message) else {
                for handle in [answer, answer_theirs, theirs] {
                    let _ = crate::close(handle);
                }
                return Err(Error::InvalidArgument);
            };
            if let Err(error) = crate::send(session, &message[..length], &[answer_theirs, theirs]) {
                for handle in [answer, answer_theirs, theirs] {
                    let _ = crate::close(handle);
                }
                return Err(error);
            }
            crate::allocator::given(answer).map(|_| ())
        });
        match registered {
            Ok(()) => Ok((memory, base)),
            Err(error) => {
                let _ = crate::memory_unmap(base);
                let _ = crate::close(memory);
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
        // The session last: swapd then gives the piece's stretch back.
        let _ = crate::close(self.pager);
        let _ = crate::close(self.session);
    }
}
