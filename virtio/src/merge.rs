//! Frames received in merged buffers (virtio-net's MRG_RXBUF, K228
//! step 3).
//!
//! With MRG_RXBUF a network card may spread one frame over several of
//! the driver's receive buffers, so a frame longer than a buffer - a TCP
//! segment the host joined from many (GUEST_TSO4, as Linux's GRO does)
//! - fits in buffers of a frame's size. The first buffer starts with the
//! header, whose `num_buffers` (at NUM_BUFFERS, little-endian) says how
//! many buffers the frame takes, this one with them; the others hold
//! only the frame's bytes, and come next in the used ring, in order.
//!
//! `Joiner` follows that, one used buffer at a time, and copies a frame
//! of several buffers into one place. It trusts nothing the card says:
//! a count of more buffers than the driver offered is no frame (that
//! buffer is dropped, and the next taken as a first one), every length
//! is bounded by the buffer it came in and the room it goes into, and a
//! frame longer than that room is dropped whole, its buffers taken and
//! given back. Pure bookkeeping on slices, so it is tested on the host
//! and fuzzed (fuzz target `virtio_rx`).

/// Where `num_buffers` is in the header (a u16, little-endian): after
/// the ten bytes every header has.
pub const NUM_BUFFERS: usize = 10;
/// The longest header: the ten bytes and `num_buffers`.
pub const HEADER_MAX: usize = NUM_BUFFERS + 2;

/// What one buffer made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The buffer is a whole frame: its bytes after the header (the
    /// buffer is at least a header long).
    Single,
    /// Its bytes were kept; the frame goes on in the next buffer.
    More,
    /// The frame is whole, in the first `usize` bytes of the room it
    /// was joined in. Its header: `note`.
    Joined(usize),
    /// Nothing to pass on: a buffer too short for its header, one that
    /// counts more buffers than there are, or the last buffer of a
    /// frame longer than the room.
    Dropped,
}

pub struct Joiner {
    /// The header's length: HEADER_MAX with MRG_RXBUF and on a modern
    /// card, else ten bytes.
    header: usize,
    /// MRG_RXBUF was agreed: `num_buffers` is the card's. Without it,
    /// every frame is one buffer, whatever the field holds - a modern
    /// card has the field and need not write it (QEMU does not).
    merged: bool,
    /// The most buffers a frame may take: those the driver offered.
    most: u16,
    /// Buffers still to come of the frame being joined (0: none is).
    remaining: u16,
    /// Its bytes so far, and whether they outgrew the room.
    length: usize,
    too_long: bool,
    /// The first buffer's header.
    note: [u8; HEADER_MAX],
}

impl Joiner {
    /// For headers of `header` bytes (at most HEADER_MAX: more is taken
    /// as HEADER_MAX), merged buffers if `merged` (MRG_RXBUF agreed), and
    /// frames of at most `most` buffers.
    pub const fn new(header: usize, merged: bool, most: u16) -> Joiner {
        let header = if header > HEADER_MAX { HEADER_MAX } else { header };
        Joiner { header, merged, most, remaining: 0, length: 0, too_long: false, note: [0; HEADER_MAX] }
    }

    /// The header of the frame last begun: its flags, its checksum's
    /// place, its kind of segment.
    pub fn note(&self) -> &[u8] {
        &self.note[..self.header]
    }

    /// Whether a frame is half joined: more of its buffers to come.
    pub fn joining(&self) -> bool {
        self.remaining > 0
    }

    /// Forgets a frame half joined (the card was reset).
    pub fn reset(&mut self) {
        self.remaining = 0;
        self.length = 0;
        self.too_long = false;
    }

    /// One buffer the card filled, in the order it handed them back:
    /// `buffer` its bytes (no longer than it said it wrote, nor than the
    /// buffer), `into` the room a frame of several is joined in.
    pub fn feed(&mut self, buffer: &[u8], into: &mut [u8]) -> Step {
        if self.remaining == 0 {
            let Some(note) = buffer.get(..self.header) else { return Step::Dropped };
            self.note[..self.header].copy_from_slice(note);
            let count = match buffer.get(NUM_BUFFERS..HEADER_MAX) {
                Some(&[low, high]) if self.merged && self.header == HEADER_MAX => u16::from_le_bytes([low, high]),
                _ => 1,
            };
            // (0 is not allowed, and is read as 1: one buffer, whole.)
            if count <= 1 {
                return Step::Single;
            }
            if count > self.most {
                return Step::Dropped;
            }
            self.remaining = count - 1;
            self.length = 0;
            self.too_long = false;
            self.keep(&buffer[self.header..], into);
            return Step::More;
        }
        self.keep(buffer, into);
        self.remaining -= 1;
        if self.remaining > 0 {
            return Step::More;
        }
        if self.too_long {
            Step::Dropped
        } else {
            Step::Joined(self.length)
        }
    }

    fn keep(&mut self, piece: &[u8], into: &mut [u8]) {
        if self.too_long {
            return;
        }
        match into.get_mut(self.length..self.length + piece.len()) {
            Some(room) => {
                room.copy_from_slice(piece);
                self.length += piece.len();
            }
            None => self.too_long = true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(count: u16, bytes: &[u8]) -> Vec<u8> {
        let mut buffer = vec![0u8; HEADER_MAX];
        buffer[0] = 1; // a flag, kept in the note
        buffer[NUM_BUFFERS..].copy_from_slice(&count.to_le_bytes());
        buffer.extend_from_slice(bytes);
        buffer
    }

    #[test]
    fn one_buffer_is_a_frame_as_it_is() {
        let mut joiner = Joiner::new(HEADER_MAX, true, 8);
        let mut into = [0u8; 64];
        assert_eq!(joiner.feed(&first(1, b"frame"), &mut into), Step::Single);
        assert_eq!(joiner.note()[0], 1);
        assert!(!joiner.joining());
        // 0 buffers is read as one.
        assert_eq!(joiner.feed(&first(0, b"frame"), &mut into), Step::Single);
    }

    #[test]
    fn several_buffers_are_joined_in_order() {
        let mut joiner = Joiner::new(HEADER_MAX, true, 8);
        let mut into = [0u8; 64];
        assert_eq!(joiner.feed(&first(3, b"one "), &mut into), Step::More);
        assert!(joiner.joining());
        assert_eq!(joiner.feed(b"two ", &mut into), Step::More);
        assert_eq!(joiner.feed(b"three", &mut into), Step::Joined(13));
        assert_eq!(&into[..13], b"one two three");
        assert_eq!(joiner.note()[NUM_BUFFERS..], 3u16.to_le_bytes());
        // And the next buffer begins a frame of its own.
        assert_eq!(joiner.feed(&first(1, b"next"), &mut into), Step::Single);
    }

    #[test]
    fn a_frame_longer_than_the_room_is_dropped_whole_and_the_next_kept() {
        let mut joiner = Joiner::new(HEADER_MAX, true, 8);
        let mut into = [0u8; 10];
        assert_eq!(joiner.feed(&first(3, b"123456"), &mut into), Step::More);
        assert_eq!(joiner.feed(b"789012", &mut into), Step::More);
        // The third is taken too (it is the frame's), and the whole dropped.
        assert_eq!(joiner.feed(b"x", &mut into), Step::Dropped);
        assert!(!joiner.joining());
        assert_eq!(joiner.feed(&first(2, b"ab"), &mut into), Step::More);
        assert_eq!(joiner.feed(b"cd", &mut into), Step::Joined(4));
        assert_eq!(&into[..4], b"abcd");
        // Exactly the room: kept.
        assert_eq!(joiner.feed(&first(2, b"12345"), &mut into), Step::More);
        assert_eq!(joiner.feed(b"67890", &mut into), Step::Joined(10));
    }

    #[test]
    fn more_buffers_than_were_offered_is_no_frame() {
        let mut joiner = Joiner::new(HEADER_MAX, true, 4);
        let mut into = [0u8; 64];
        assert_eq!(joiner.feed(&first(5, b"x"), &mut into), Step::Dropped);
        assert!(!joiner.joining(), "the next buffer is a first one");
        assert_eq!(joiner.feed(&first(4, b"a"), &mut into), Step::More);
        for _ in 0..2 {
            assert_eq!(joiner.feed(b"b", &mut into), Step::More);
        }
        assert_eq!(joiner.feed(b"c", &mut into), Step::Joined(4));
    }

    #[test]
    fn a_buffer_shorter_than_its_header_is_dropped() {
        let mut joiner = Joiner::new(HEADER_MAX, true, 4);
        let mut into = [0u8; 64];
        assert_eq!(joiner.feed(&[0u8; HEADER_MAX - 1], &mut into), Step::Dropped);
        assert_eq!(joiner.feed(&[], &mut into), Step::Dropped);
        // Only a header: a frame of nothing (the service drops it).
        assert_eq!(joiner.feed(&first(1, b""), &mut into), Step::Single);
        // A continuation may be empty.
        assert_eq!(joiner.feed(&first(2, b"a"), &mut into), Step::More);
        assert_eq!(joiner.feed(&[], &mut into), Step::Joined(1));
    }

    #[test]
    fn a_short_header_has_no_count() {
        // A legacy card without MRG_RXBUF: ten bytes, every frame one buffer.
        let mut joiner = Joiner::new(10, true, 4);
        let mut into = [0u8; 64];
        let mut buffer = [0u8; 20];
        buffer[NUM_BUFFERS] = 3; // a frame's byte, not a count
        assert_eq!(joiner.feed(&buffer, &mut into), Step::Single);
        assert_eq!(joiner.note().len(), 10);
        assert_eq!(Joiner::new(99, true, 4).note().len(), HEADER_MAX);
        // A modern card without MRG_RXBUF: the field is there, and not
        // the card's to fill - whatever an earlier frame left in it.
        let mut modern = Joiner::new(HEADER_MAX, false, 4);
        assert_eq!(modern.feed(&first(3, b"stale"), &mut into), Step::Single);
        assert!(!modern.joining());
    }

    #[test]
    fn a_reset_forgets_a_frame_half_joined() {
        let mut joiner = Joiner::new(HEADER_MAX, true, 4);
        let mut into = [0u8; 64];
        assert_eq!(joiner.feed(&first(3, b"a"), &mut into), Step::More);
        joiner.reset();
        assert!(!joiner.joining());
        assert_eq!(joiner.feed(&first(1, b"b"), &mut into), Step::Single);
    }
}
