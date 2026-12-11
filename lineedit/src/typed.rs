//! Handing what was typed ahead to a program that asks for input -
//! the shell's `type_to` - kept here so that it is host-tested.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// What became of the pieces handed over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handed {
    /// Handed what it asked for (or nothing was typed yet): it goes on.
    Going,
    /// Ctrl+D alone: its input ends here. The Ctrl+D is used up.
    Ended,
    /// The program was no longer there to be sent to (it asked, then
    /// exited before the piece came). The piece is put back at the
    /// front: it was never read, so it is the shell's next line - not
    /// lost (the cat-stall: a line typed as `cat` ended vanished).
    Gone,
}

/// Gives the program the pieces typed ahead, one for each time it asks:
/// `wanted` is whether it has asked and not yet been given. `end` is
/// the piece that ends its input (Ctrl+D). `send` sends a piece, false
/// when the program cannot be sent to any more.
pub fn hand_over(typed: &mut VecDeque<Vec<u8>>, wanted: &mut bool, end: &[u8], mut send: impl FnMut(&[u8]) -> bool) -> Handed {
    while *wanted {
        let Some(piece) = typed.pop_front() else { break };
        if piece == end {
            return Handed::Ended;
        }
        *wanted = false;
        if !send(&piece) {
            typed.push_front(piece);
            return Handed::Gone;
        }
    }
    Handed::Going
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn queue(pieces: &[&[u8]]) -> VecDeque<Vec<u8>> {
        pieces.iter().map(|p| p.to_vec()).collect()
    }

    #[test]
    fn one_piece_each_time_it_asks() {
        let mut typed = queue(&[b"one\n", b"two\n"]);
        let mut sent = vec![];
        let mut wanted = true;
        assert_eq!(hand_over(&mut typed, &mut wanted, b"\x04", |p| { sent.push(p.to_vec()); true }), Handed::Going);
        assert_eq!((sent, wanted, typed.len()), (vec![b"one\n".to_vec()], false, 1));
        // Not asked again: nothing more is sent.
        assert_eq!(hand_over(&mut typed, &mut wanted, b"\x04", |_| unreachable!()), Handed::Going);
    }

    #[test]
    fn ctrl_d_alone_ends_the_input() {
        let mut typed = queue(&[b"\x04", b"next\n"]);
        let mut wanted = true;
        assert_eq!(hand_over(&mut typed, &mut wanted, b"\x04", |_| true), Handed::Ended);
        assert_eq!(typed, queue(&[b"next\n"]), "the Ctrl+D used up, the rest kept");
    }

    #[test]
    fn a_program_gone_before_its_line_leaves_the_line_for_the_shell() {
        // cat asked, then ended (its input closed by something else);
        // the line typed meanwhile must stay the shell's next.
        let mut typed = queue(&[b"echo after\n", b"ls\n"]);
        let mut wanted = true;
        assert_eq!(hand_over(&mut typed, &mut wanted, b"\x04", |_| false), Handed::Gone);
        assert_eq!(typed, queue(&[b"echo after\n", b"ls\n"]), "nothing lost, in order");
    }
}
