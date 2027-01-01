//! `taaj::message_buffer` (`user/src/message_buffer.rs`): the file
//! client's requests and replies on the heap, from kept spares (K295,
//! files-heap-1), tested on the host. The user crate is built for
//! TheTaaJ only, so the file is taken here as a module of its own, with
//! `crate::sync::Mutex` standing in for the user crate's futex lock -
//! std's, whose `try_lock` likewise never waits, and refuses the thread
//! that holds it.
//!
//! The spares are one static, so the tests take turns (`ONE_AT_A_TIME`).

extern crate alloc;

#[path = "../../user/src/message_buffer.rs"]
mod message_buffer;

/// The user crate's `sync::Mutex`, as message_buffer.rs uses it.
mod sync {
    pub struct Mutex<T>(std::sync::Mutex<T>);

    impl<T> Mutex<T> {
        pub const fn new(value: T) -> Mutex<T> {
            Mutex(std::sync::Mutex::new(value))
        }

        pub fn try_lock(&self) -> Option<std::sync::MutexGuard<'_, T>> {
            self.0.try_lock().ok()
        }
    }
}

use message_buffer::{kept, with_spares_held, MessageBuffer, MESSAGE_MAX, SPARES};

static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn address(buffer: &MessageBuffer) -> usize {
    buffer.as_ptr() as usize
}

#[test]
fn a_buffer_is_a_message_s_room_and_given_back_is_taken_again() {
    let _turn = turn();
    assert_eq!(MESSAGE_MAX, 16 * 1024, "abi::MESSAGE_MAX");
    let first = MessageBuffer::zeroed();
    assert_eq!(first.len(), MESSAGE_MAX);
    let at = address(&first);
    drop(first);
    assert!(kept() >= 1, "given back: kept");
    // No allocation per call: the next call has the same memory.
    let again = MessageBuffer::zeroed();
    assert_eq!(address(&again), at, "the kept buffer taken again");
    let uncleared = {
        drop(again);
        MessageBuffer::uncleared()
    };
    assert_eq!(address(&uncleared), at, "uncleared: kept ones too");
}

#[test]
fn zeroed_is_zeros_after_a_dirty_buffer_was_given_back() {
    let _turn = turn();
    let mut dirty = MessageBuffer::zeroed();
    let at = address(&dirty);
    dirty.fill(0xA5);
    drop(dirty);
    let clean = MessageBuffer::zeroed();
    assert_eq!(address(&clean), at, "the dirty one, reused");
    assert!(clean.iter().all(|&byte| byte == 0), "zeroed, as [0u8; MESSAGE_MAX] was");
    drop(clean);
    // A fresh one - none kept - is zeros too, even taken uncleared.
    let drained: Vec<MessageBuffer> = (0..kept()).map(|_| MessageBuffer::uncleared()).collect();
    assert_eq!(kept(), 0, "{} kept ones taken", drained.len());
    let fresh = MessageBuffer::uncleared();
    assert!(fresh.iter().all(|&byte| byte == 0), "a fresh buffer");
}

#[test]
fn nested_takes_get_buffers_of_their_own() {
    let _turn = turn();
    let mut outer = MessageBuffer::zeroed();
    outer[0] = 1;
    let mut inner = MessageBuffer::zeroed();
    inner[0] = 2;
    let mut innermost = MessageBuffer::uncleared();
    innermost[0] = 3;
    assert_ne!(address(&outer), address(&inner));
    assert_ne!(address(&inner), address(&innermost));
    assert_ne!(address(&outer), address(&innermost));
    assert_eq!((outer[0], inner[0], innermost[0]), (1, 2, 3));
}

#[test]
fn at_most_spares_are_kept() {
    let _turn = turn();
    let many: Vec<MessageBuffer> = (0..SPARES * 2).map(|_| MessageBuffer::zeroed()).collect();
    assert_eq!(kept(), 0, "every kept one taken");
    drop(many);
    assert_eq!(kept(), SPARES, "the rest freed");
    let some: Vec<MessageBuffer> = (0..3).map(|_| MessageBuffer::zeroed()).collect();
    assert_eq!(kept(), SPARES - 3);
    drop(some);
    assert_eq!(kept(), SPARES);
}

#[test]
fn with_the_spares_held_a_take_makes_its_own_and_a_give_back_frees_it() {
    let _turn = turn();
    // Something kept, so a take that waited or looked would find it.
    drop(MessageBuffer::zeroed());
    let before = kept();
    assert!(before >= 1);
    // As a signal handler that interrupted `take` or `drop` on this
    // thread: the lock is this thread's. A wait would never end.
    let made = with_spares_held(|| {
        let mut buffer = MessageBuffer::zeroed();
        buffer[MESSAGE_MAX - 1] = 7;
        assert!(buffer[..MESSAGE_MAX - 1].iter().all(|&byte| byte == 0));
        address(&buffer)
        // dropped here, the lock still held: freed, not kept
    });
    assert_ne!(made, 0);
    assert_eq!(kept(), before, "neither taken from nor given to the held spares");
}

#[test]
fn threads_never_share_a_buffer() {
    let _turn = turn();
    let threads: Vec<_> = (1..=8u8)
        .map(|mark| {
            std::thread::spawn(move || {
                for round in 0..2000u32 {
                    let mut reply = MessageBuffer::zeroed();
                    assert!(reply.iter().all(|&byte| byte == 0), "thread {mark}, round {round}: not zeroed");
                    let mut request = MessageBuffer::uncleared();
                    reply.fill(mark);
                    request.fill(!mark);
                    std::thread::yield_now();
                    assert!(reply.iter().all(|&byte| byte == mark), "thread {mark}: its reply written by another");
                    assert!(request.iter().all(|&byte| byte == !mark), "thread {mark}: its request written by another");
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("no thread saw another's bytes");
    }
    assert!(kept() <= SPARES);
}

/// try_uncleared (the print path's, K295 review): a spare when there is
/// one, else a fresh buffer - never a panic. (The heap running out, its
/// None, is not made on the host: write_to_stream_counted's stack
/// fallback is checked by reading, and booted in the full test.)
#[test]
fn try_uncleared_takes_a_spare_or_makes_one() {
    let _turn = turn();
    let given = MessageBuffer::zeroed();
    let at = address(&given);
    drop(given);
    let taken = MessageBuffer::try_uncleared().expect("a spare");
    assert_eq!(address(&taken), at, "the spare given back, taken again");
    let held = with_spares_held(|| MessageBuffer::try_uncleared().expect("a fresh one while the spares are held"));
    assert_ne!(address(&held), at);
    assert_eq!(held.len(), MESSAGE_MAX);
}
