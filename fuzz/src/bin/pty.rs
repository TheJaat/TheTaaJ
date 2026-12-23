//! The SSH session's terminal (input::pty, pty-1): the client's bytes -
//! anyone logged in may send any - and the shell's screen messages, in
//! any order and any mix, with the caller's other calls between. Each
//! step's first byte says what it is and how long; the rest is its
//! bytes. What must hold: no panic, the output within OUTPUT_MAX, no
//! piece for the shell empty or longer than a line, and the pieces
//! waiting few.
#![no_main]
use input::pty::{Pty, OUTPUT_MAX, PIECES_MAX};

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&size, mut rest)) = data.split_first() else { return 0 };
    let mut pty = Pty::new(u32::from(size) * 3, u32::from(size >> 4));
    while let Some((&step, after)) = rest.split_first() {
        let length = usize::from(step >> 3).min(after.len());
        let (bytes, after) = after.split_at(length);
        rest = after;
        match step & 7 {
            0 | 1 => {
                assert!(pty.input(bytes) <= bytes.len());
            }
            2 => {
                // A screen message: its first byte the kind (TEXT, MODE,
                // READ, SIZE, or any), with 0-2 handles.
                let handles = usize::from(bytes.first().copied().unwrap_or(0) & 3);
                let _ = pty.screen(bytes.get(1..).unwrap_or(&[]), handles);
            }
            3 => {
                let mut message = vec![abi::display::TEXT];
                message.extend_from_slice(bytes);
                if pty.screen_room() {
                    let _ = pty.screen(&message, 0);
                }
            }
            4 => pty.flush(),
            5 => {
                let n = bytes.first().map_or(usize::MAX, |&b| usize::from(b) * 97);
                pty.output_taken(n);
                pty.piece_sent();
            }
            6 => {
                let number = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
                pty.resize(number(0), number(4));
            }
            _ => match bytes.first() {
                Some(0) => pty.hang_up(),
                Some(1) => pty.screen_closed(),
                _ => {
                    let _ = pty.take_dropped();
                    let _ = pty.take_output_dropped();
                }
            },
        }
        assert!(pty.output_len() <= OUTPUT_MAX);
        assert!(pty.pieces_waiting() <= PIECES_MAX + input::discipline::KEPT_MAX / 2);
        if let Some(piece) = pty.piece() {
            assert!(!piece.is_empty() && piece.len() <= input::discipline::PIECE_MAX);
        }
        let (columns, rows) = pty.size();
        assert!(columns > 0 && rows > 0);
    }
});
