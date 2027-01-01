//! A virtio network card's merged receive buffers (virtio/src/merge.rs,
//! K228 step 3): whatever the card says in each buffer's header - how
//! many buffers its frame takes - and whatever lengths it hands them
//! back with. The first byte chooses how many buffers were offered and
//! the room a frame is joined in; the rest is the buffers, each a
//! length byte and its bytes (`fuzz::pieces`). Nothing may panic, and
//! every step is the one a plain model of the rule gives: a frame whole
//! only with all its buffers, in order, never past its room.
#![no_main]
use virtio::merge::{Joiner, Step, HEADER_MAX, NUM_BUFFERS};

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&first, data)) = data.split_first() else { return 0 };
    let most = 1 + u16::from(first & 0x1F);
    let room = [0, 12, 100, 300][usize::from(first >> 5) & 3];
    // (Merged buffers mostly; without, every frame is one buffer.)
    let merged = first & 0x80 == 0;
    let mut joiner = Joiner::new(HEADER_MAX, merged, most);
    let mut into = vec![0u8; room];
    // The model: what is left to come of the frame being joined, and its bytes.
    let mut left = 0u16;
    let mut kept: Vec<u8> = Vec::new();
    for buffer in fuzz::pieces(data) {
        let step = joiner.feed(buffer, &mut into);
        let was_first = left == 0;
        let expected = if was_first {
            if buffer.len() < HEADER_MAX {
                Step::Dropped
            } else {
                let count = if merged { u16::from_le_bytes([buffer[NUM_BUFFERS], buffer[NUM_BUFFERS + 1]]) } else { 1 };
                if count <= 1 {
                    Step::Single
                } else if count > most {
                    Step::Dropped
                } else {
                    left = count - 1;
                    kept = buffer[HEADER_MAX..].to_vec();
                    Step::More
                }
            }
        } else {
            kept.extend_from_slice(buffer);
            left -= 1;
            match (left, kept.len() <= room) {
                (0, true) => Step::Joined(kept.len()),
                (0, false) => Step::Dropped,
                _ => Step::More,
            }
        };
        assert_eq!(step, expected);
        if let Step::Joined(length) = step {
            assert_eq!(&into[..length], &kept[..]);
        }
        // A frame's first buffer: its header is the note.
        if was_first && matches!(step, Step::Single | Step::More) {
            assert_eq!(joiner.note(), &buffer[..HEADER_MAX]);
        }
        assert_eq!(joiner.joining(), left > 0);
    }
});
