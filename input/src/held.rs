//! Keys a driver could not send yet, kept for the next try (K?-lost-key).
//!
//! A keyboard's driver sends each key on: its key code to the display
//! (K42), the bytes it makes to the shell or the display. A channel holds
//! 32 messages; one whose reader lags is full, and the send fails. The
//! drivers used to drop the key then - "a reader that lags loses keys".
//! A test typing under `make test64`'s load twice lost an Enter, a
//! command running into the next (`rm notescat notes`); a dropped key is
//! the likeliest way, though nothing then said where it went. A person
//! typing on a busy machine would lose keys the same way.
//!
//! So a key that does not fit is held here, in order, and sent before
//! anything newer; the driver tries again on its next turn, which comes
//! within a tick while something is held. Only when this is full too -
//! the reader has stopped, not lagged - is a key dropped, and counted, so
//! that the driver can say so.
//!
//! Pure logic, so it is tested on the host: the sending is the caller's
//! (`send`), which says whether there was room.

/// What a send did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sent {
    /// It went.
    Sent,
    /// The reader's queue is full: keep it, try again later.
    Full,
    /// It cannot go, and never will (the reader is gone): drop it.
    Failed,
}

/// Up to `N` messages of at most `M` bytes each, oldest first.
pub struct Held<const N: usize, const M: usize> {
    messages: [[u8; M]; N],
    lengths: [usize; N],
    /// Where the oldest is, and how many there are.
    head: usize,
    count: usize,
    /// Messages dropped because this was full, since the last `take_dropped`.
    dropped: u64,
}

impl<const N: usize, const M: usize> Held<N, M> {
    pub const fn new() -> Self {
        Held { messages: [[0; M]; N], lengths: [0; N], head: 0, count: 0, dropped: 0 }
    }

    /// Whether anything waits to be sent.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// How many wait.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Sends what is held, oldest first, until the reader is full again.
    /// True if nothing is held any more.
    pub fn flush(&mut self, mut send: impl FnMut(&[u8]) -> Sent) -> bool {
        while self.count > 0 {
            match send(&self.messages[self.head][..self.lengths[self.head]]) {
                Sent::Full => return false,
                // Sent, or never to be: either way, no longer held.
                Sent::Sent | Sent::Failed => {
                    self.head = (self.head + 1) % N;
                    self.count -= 1;
                }
            }
        }
        true
    }

    /// Sends `message` - after everything held, so that keys keep their
    /// order - or holds it if there is no room yet. A message longer than
    /// M bytes is the caller's mistake: it is cut to M.
    pub fn send(&mut self, message: &[u8], mut send: impl FnMut(&[u8]) -> Sent) {
        if self.flush(&mut send) && send(message) != Sent::Full {
            return;
        }
        if self.count == N {
            // The reader has stopped taking anything: the newest goes.
            self.dropped += 1;
            return;
        }
        let slot = (self.head + self.count) % N;
        let length = message.len().min(M);
        self.messages[slot][..length].copy_from_slice(&message[..length]);
        self.lengths[slot] = length;
        self.count += 1;
    }

    /// Messages dropped since the last call (this was full), now 0 again.
    pub fn take_dropped(&mut self) -> u64 {
        core::mem::take(&mut self.dropped)
    }
}

impl<const N: usize, const M: usize> Default for Held<N, M> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// A reader with room for `room` messages, that keeps what it got.
    struct Reader {
        room: usize,
        got: Vec<Vec<u8>>,
    }

    impl Reader {
        fn send(&mut self, message: &[u8]) -> Sent {
            if self.room == 0 {
                return Sent::Full;
            }
            self.room -= 1;
            self.got.push(message.to_vec());
            Sent::Sent
        }
    }

    #[test]
    fn with_room_a_message_goes_at_once() {
        let mut held = Held::<4, 8>::new();
        let mut reader = Reader { room: 10, got: Vec::new() };
        held.send(b"a", |m| reader.send(m));
        assert!(held.is_empty());
        assert_eq!(reader.got, [b"a".to_vec()]);
    }

    #[test]
    fn a_full_reader_gets_its_keys_later_in_order() {
        let mut held = Held::<4, 8>::new();
        let mut reader = Reader { room: 1, got: Vec::new() };
        for key in [b"a", b"b", b"c"] {
            held.send(key, |m| reader.send(m));
        }
        assert_eq!(held.len(), 2);
        // Room for one: b goes, c still waits.
        reader.room = 1;
        assert!(!held.flush(|m| reader.send(m)));
        // A new key while c waits goes after it, not before.
        reader.room = 0;
        held.send(b"d", |m| reader.send(m));
        reader.room = 10;
        assert!(held.flush(|m| reader.send(m)));
        assert_eq!(reader.got, [b"a".to_vec(), b"b".to_vec(), b"c".to_vec(), b"d".to_vec()]);
        assert_eq!(held.take_dropped(), 0);
    }

    #[test]
    fn a_key_sent_with_room_waits_behind_held_ones() {
        let mut held = Held::<4, 8>::new();
        let mut reader = Reader { room: 0, got: Vec::new() };
        held.send(b"a", |m| reader.send(m));
        // Room again: sending b first flushes a.
        reader.room = 10;
        held.send(b"b", |m| reader.send(m));
        assert!(held.is_empty());
        assert_eq!(reader.got, [b"a".to_vec(), b"b".to_vec()]);
    }

    #[test]
    fn a_stopped_reader_loses_the_newest_and_says_how_many() {
        let mut held = Held::<2, 8>::new();
        let mut reader = Reader { room: 0, got: Vec::new() };
        for key in [b"a", b"b", b"c", b"d"] {
            held.send(key, |m| reader.send(m));
        }
        assert_eq!(held.len(), 2);
        assert_eq!(held.take_dropped(), 2);
        assert_eq!(held.take_dropped(), 0);
        reader.room = 10;
        assert!(held.flush(|m| reader.send(m)));
        assert_eq!(reader.got, [b"a".to_vec(), b"b".to_vec()]);
    }

    #[test]
    fn a_gone_reader_is_not_waited_for() {
        let mut held = Held::<2, 8>::new();
        held.send(b"a", |_| Sent::Full);
        assert!(held.flush(|_| Sent::Failed));
        assert!(held.is_empty());
        held.send(b"b", |_| Sent::Failed);
        assert!(held.is_empty());
    }

    #[test]
    fn messages_keep_their_bytes_and_lengths() {
        let mut held = Held::<3, 4>::new();
        let mut reader = Reader { room: 0, got: Vec::new() };
        held.send(&[7, 0x1e, 0, 1], |m| reader.send(m));
        held.send(b"\x1b[A", |m| reader.send(m));
        held.send(b"toolong", |m| reader.send(m));
        reader.room = 10;
        held.flush(|m| reader.send(m));
        assert_eq!(reader.got, [vec![7, 0x1e, 0, 1], b"\x1b[A".to_vec(), b"tool".to_vec()]);
    }
}
