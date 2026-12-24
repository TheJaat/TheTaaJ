//! Message buffers off the stack (K295, files-heap-1): a message's room
//! - MESSAGE_MAX, 16 KiB - on the heap, taken from a few kept spares.
//!
//! The file client kept each request and reply on the stack,
//! `[0u8; MESSAGE_MAX]`, and one call nests two or three: frames of 16
//! and 33 KiB, one inside another. A thread with a small stack that
//! touched a file ran into its guard page - btd's keeper at 64 KiB
//! (bug 6 of bt-keyring-1), init's reader of /etc/init/enabled (bug 13
//! of m5-boot-1) - and each was given a bigger stack instead of the
//! cause being cured. With a `MessageBuffer` a call's frame holds a
//! pointer.
//!
//! **No allocation per call.** A buffer given back (dropped) is kept, up
//! to SPARES of them, and the next `take` has it: a program's calls go
//! on reusing the few it needed at once. The heap's blocks over 8 KiB
//! are its first-fit list's, O(n) in its free blocks (allocator.rs), so
//! one allocation and one free per request would have cost the busy
//! programs - fs's own clients, cp, a build - more than the stack did.
//! What is kept is at most what the stack would have kept: a stack's
//! pages, once touched, stay the program's too.
//!
//! **Threads and re-entry.** The spares are the process's, behind a
//! lock that is only ever *tried* (`Mutex::try_lock`): a thread that
//! finds it held - another thread in the same few instructions, or this
//! thread, interrupted there by a signal handler that reads a file -
//! never waits, but makes a fresh buffer (or, giving one back, frees
//! it). So two threads never share a buffer, a nested call (a closure
//! given to a read that itself reads, a symbolic link followed) takes
//! another, and nothing can wait on itself. The lock is never held
//! while the heap is: a buffer is taken out, or put in, and the lock
//! let go before anything is allocated, zeroed or freed.
//!
//! **Zeroed, as the stack's were** (`zeroed`): a few places read a
//! reply past what came - a Link refusal's payload is parsed from the
//! whole rest of the buffer (`Files::linked`), its length unknown to
//! the error - and a reused buffer holds the last call's bytes. Only a
//! buffer that is written before it is read, and read no further than
//! that - a request being encoded (`Request::encode` writes every byte
//! it sends), a message received and read to its length - is taken
//! `uncleared`: the 16 KiB memset saved where it proves nothing.
//!
//! **Not from inside the allocator.** Taking a buffer may allocate one:
//! code the heap itself runs (its lookup of swapd, K208) keeps its few
//! bytes on the stack (`Services::lookup_short`), and must go on doing
//! so.

use alloc::boxed::Box;
use core::ops::{Deref, DerefMut};

use crate::sync::Mutex;

/// A message's room: the kernel's largest message (abi::MESSAGE_MAX),
/// the file protocol's MESSAGE_MAX too.
pub const MESSAGE_MAX: usize = abi::MESSAGE_MAX as usize;

/// How many buffers given back are kept for the next `take`s. A thread
/// needs at most three at once (a request in place, its reply, and a
/// caller's data); 16 covers five threads at their deepest, or
/// sixteen threads each in a plain call, at 256 KiB at most - and only
/// what a program ever had out at once, since nothing is made ahead.
pub const SPARES: usize = 16;

type Bytes = Box<[u8; MESSAGE_MAX]>;

static KEPT: Mutex<[Option<Bytes>; SPARES]> = Mutex::new([const { None }; SPARES]);

/// MESSAGE_MAX bytes on the heap, given back to the spares when
/// dropped. Derefs to `[u8; MESSAGE_MAX]`, so `&mut buffer` goes
/// wherever `&mut [u8; MESSAGE_MAX]` did.
pub struct MessageBuffer {
    /// Always Some until `drop` moves it out.
    bytes: Option<Bytes>,
}

impl MessageBuffer {
    /// A buffer of zeros, as `[0u8; MESSAGE_MAX]` was: for anything read
    /// before (or further than) it is written - a reply above all.
    pub fn zeroed() -> MessageBuffer {
        match spare() {
            Some(mut bytes) => {
                bytes.fill(0);
                MessageBuffer { bytes: Some(bytes) }
            }
            None => MessageBuffer { bytes: Some(fresh()) },
        }
    }

    /// A buffer holding anything (the last user's bytes): only for one
    /// written before it is read, and read no further than written.
    pub fn uncleared() -> MessageBuffer {
        MessageBuffer { bytes: Some(spare().unwrap_or_else(fresh)) }
    }

    /// As `uncleared`, but None rather than a panic when the heap has no
    /// room: for the panic handler's way out (`write_to_stream_counted`),
    /// which must say its line even out of memory.
    pub fn try_uncleared() -> Option<MessageBuffer> {
        let bytes = match spare() {
            Some(bytes) => bytes,
            None => try_fresh()?,
        };
        Some(MessageBuffer { bytes: Some(bytes) })
    }
}

/// A new buffer, or None if the heap has no room (`try_reserve_exact`
/// does not panic).
fn try_fresh() -> Option<Bytes> {
    let mut bytes = alloc::vec::Vec::new();
    bytes.try_reserve_exact(MESSAGE_MAX).ok()?;
    bytes.resize(MESSAGE_MAX, 0);
    bytes.into_boxed_slice().try_into().ok()
}

/// A kept buffer, if one is free and the spares are not being looked at
/// this moment (see the top of this file: never waited for).
fn spare() -> Option<Bytes> {
    // The guard goes at the end of the statement: the lock is held only
    // for the look along the slots, never while the heap is used.
    KEPT.try_lock().and_then(|mut kept| kept.iter_mut().find_map(Option::take))
}

/// A new buffer, zeroed, made on the heap directly: `Box::new([0;
/// MESSAGE_MAX])` may build the array on the stack first, which is what
/// this is for not doing.
#[cold]
fn fresh() -> Bytes {
    alloc::vec![0u8; MESSAGE_MAX].into_boxed_slice().try_into().expect("a vector of MESSAGE_MAX bytes")
}

impl Deref for MessageBuffer {
    type Target = [u8; MESSAGE_MAX];
    fn deref(&self) -> &[u8; MESSAGE_MAX] {
        self.bytes.as_deref().expect("a buffer until dropped")
    }
}

impl DerefMut for MessageBuffer {
    fn deref_mut(&mut self) -> &mut [u8; MESSAGE_MAX] {
        self.bytes.as_deref_mut().expect("a buffer until dropped")
    }
}

impl Drop for MessageBuffer {
    fn drop(&mut self) {
        let Some(bytes) = self.bytes.take() else { return };
        // Kept if there is room and the spares are free this moment;
        // freed otherwise - after the lock is let go, `bytes` being
        // dropped at the end of the function, the guard at the end of
        // its `if let`.
        if let Some(mut kept) = KEPT.try_lock() {
            if let Some(slot) = kept.iter_mut().find(|slot| slot.is_none()) {
                *slot = Some(bytes);
            }
        }
    }
}

/// For the host's tests (fileserver/tests/message_buffer.rs, which takes
/// this file in as a module): how many buffers are kept now.
#[cfg(test)]
pub fn kept() -> usize {
    KEPT.try_lock().expect("the spares, free").iter().filter(|slot| slot.is_some()).count()
}

/// For the host's tests: `f` run with the spares' lock held, as when a
/// signal handler interrupts this thread inside `take` or `drop`.
#[cfg(test)]
pub fn with_spares_held<R>(f: impl FnOnce() -> R) -> R {
    let _held = KEPT.try_lock().expect("the spares, free");
    f()
}
