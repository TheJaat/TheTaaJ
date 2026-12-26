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

/// What a program gave back before an exec (abi::stream::GIVE_BACK,
/// k45-tty-1's third review), as the pieces to hand its next WANT - or
/// None if `bytes` is not the end of what the shell sent it. `sent`: the
/// pieces the shell sent that input, oldest first, as they were typed
/// (a LITERAL key with its mark); `delivered` gives a piece as the
/// program had it (the mark off). Whole pieces come back as they were
/// typed, so a literal Ctrl+D is never the end of the input; the first
/// may be the tail of a piece, as its bytes - `mark` wraps a tail that
/// would be taken for one of the shell's words alone.
pub fn given_back(
    sent: &VecDeque<Vec<u8>>,
    bytes: &[u8],
    delivered: impl Fn(&[u8]) -> &[u8],
    mark: impl Fn(&[u8]) -> Vec<u8>,
) -> Option<VecDeque<Vec<u8>>> {
    let mut pieces = VecDeque::new();
    let mut left = bytes.len();
    for piece in sent.iter().rev() {
        if left == 0 {
            break;
        }
        let had = delivered(piece);
        if left >= had.len() {
            if bytes[left - had.len()..left] != *had {
                return None;
            }
            pieces.push_front(piece.clone());
            left -= had.len();
        } else {
            let tail = &had[had.len() - left..];
            if bytes[..left] != *tail {
                return None;
            }
            pieces.push_front(mark(tail));
            left = 0;
        }
    }
    (left == 0).then_some(pieces)
}

/// One keyboard input's give-backs (abi::stream::GIVE_BACK, k45-tty-1's
/// third and fourth reviews): what was sent it, a give-back coming in,
/// and what it gave back, for its next WANT. The shell's Feed holds one.
#[derive(Default, Debug)]
pub struct GiveBack {
    /// What was sent it, as typed, at most `max` bytes: what a give-back
    /// must be the end of.
    sent: VecDeque<Vec<u8>>,
    /// A give-back coming in, and whether it already went wrong (too
    /// long).
    giving: Vec<u8>,
    giving_bad: bool,
    /// What it gave back, for its own next WANT only.
    pub given_back: VecDeque<Vec<u8>>,
}

/// What a give-back's end came to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GaveBack {
    /// Its bytes (this many) kept for the next WANT.
    Kept(usize),
    /// Not the end of what was sent (this many bytes): refused.
    NotSent(usize),
    /// More than the most: refused.
    TooLong,
}

impl GiveBack {
    /// A piece sent it, remembered as typed - the last `max` bytes.
    pub fn sent(&mut self, piece: Vec<u8>, max: usize) {
        self.sent.push_back(piece);
        while self.sent.iter().map(Vec::len).sum::<usize>() > max {
            self.sent.pop_front();
        }
    }

    /// A WANT or an UNWANT came: a give-back half taken in (its sender
    /// gone before its end) is dropped.
    pub fn boundary(&mut self) {
        self.giving.clear();
        self.giving_bad = false;
    }

    /// A signal key (Ctrl+C, Ctrl+Z, Ctrl+\): what was given back goes,
    /// as what was typed ahead does - and with it what was sent and a
    /// give-back half come (k45-tty-1's fifth review), so that one
    /// arriving after the key is refused, as POSIX's flush would lose it.
    pub fn forget(&mut self) {
        self.given_back.clear();
        self.sent.clear();
        self.boundary();
    }

    /// A GIVE_BACK message's `body` taken in: None while bytes come, at
    /// the end (no body) what became of the give-back (`given_back`).
    pub fn take(&mut self, body: &[u8], max: usize, delivered: impl Fn(&[u8]) -> &[u8], mark: impl Fn(&[u8]) -> Vec<u8>) -> Option<GaveBack> {
        if !body.is_empty() {
            if self.giving.len() + body.len() > max {
                self.giving_bad = true;
                self.giving.clear();
            } else if !self.giving_bad {
                self.giving.extend_from_slice(body);
            }
            return None;
        }
        let bytes = core::mem::take(&mut self.giving);
        if core::mem::replace(&mut self.giving_bad, false) {
            self.sent.clear(); // as below: one try
            return Some(GaveBack::TooLong);
        }
        // Checked once: whatever comes of it, nothing sent before it can
        // be given back after it (k45-tty-1's fourth review) - else a
        // program could guess at older keys a try at a time, and learn
        // from what comes back. What it gives back is sent again later,
        // and remembered again then.
        let checked = given_back(&self.sent, &bytes, delivered, mark);
        self.sent.clear();
        match checked {
            Some(mut pieces) => {
                // In front of what still waits (the fourth review: it was
                // overwritten, and those keys lost).
                pieces.extend(self.given_back.drain(..));
                self.given_back = pieces;
                Some(GaveBack::Kept(bytes.len()))
            }
            None => Some(GaveBack::NotSent(bytes.len())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn queue(pieces: &[&[u8]]) -> VecDeque<Vec<u8>> {
        pieces.iter().map(|p| p.to_vec()).collect()
    }

    const LITERAL: &[u8] = b"\0key\0";
    fn delivered(piece: &[u8]) -> &[u8] {
        match piece.strip_prefix(LITERAL) {
            Some(key) if key.len() == 1 => key,
            _ => piece,
        }
    }
    fn mark(tail: &[u8]) -> Vec<u8> {
        if tail.len() == 1 && matches!(tail[0], 3 | 4 | 0x1a | 0x1c) {
            [LITERAL, tail].concat()
        } else {
            tail.to_vec()
        }
    }

    /// k45-tty-1's third review: only the end of what the shell sent
    /// comes back - anything else (a program typing for the shell) is
    /// refused.
    #[test]
    fn only_what_was_sent_comes_back() {
        let sent = queue(&[b"ls\n", b"xyz\n"]);
        assert_eq!(given_back(&sent, b"yz\n", delivered, mark), Some(queue(&[b"yz\n"])));
        assert_eq!(given_back(&sent, b"s\nxyz\n", delivered, mark), Some(queue(&[b"s\n", b"xyz\n"])));
        assert_eq!(given_back(&sent, b"", delivered, mark), Some(queue(&[])));
        assert_eq!(given_back(&sent, b"rm -rf ~\n", delivered, mark), None, "never typed: refused");
        assert_eq!(given_back(&sent, b"xyz", delivered, mark), None, "not the end of it");
        assert_eq!(given_back(&sent, b"rm!\n", delivered, mark), None, "a whole piece's length, not its bytes");
        assert_eq!(given_back(&sent, b"ls\nls\nxyz\n", delivered, mark), None, "more than was sent");
        assert_eq!(given_back(&queue(&[]), b"a", delivered, mark), None, "nothing sent");
    }

    /// A literal Ctrl+D given back stays literal: handed on it is a key,
    /// not the end of the input.
    #[test]
    fn a_literal_key_comes_back_literal() {
        let literal = [LITERAL, b"\x04"].concat();
        let sent: VecDeque<Vec<u8>> = [b"a".to_vec(), literal.clone()].into_iter().collect();
        let back = given_back(&sent, b"a\x04", delivered, mark).unwrap();
        assert_eq!(back, [b"a".to_vec(), literal.clone()].into_iter().collect::<VecDeque<_>>());
        let mut back = back;
        let mut wanted = true;
        let mut got = vec![];
        assert_eq!(hand_over(&mut back, &mut wanted, b"\x04", |p| { got.push(p.to_vec()); true }), Handed::Going);
        wanted = true;
        assert_eq!(hand_over(&mut back, &mut wanted, b"\x04", |p| { got.push(p.to_vec()); true }), Handed::Going, "not the end");
        // A tail that is a word alone comes marked too.
        let sent = queue(&[b"ab\x04"]);
        assert_eq!(given_back(&sent, b"\x04", delivered, mark), Some([literal].into_iter().collect()));
    }

    fn give(record: &mut GiveBack, bytes: &[u8]) -> Option<GaveBack> {
        if !bytes.is_empty() {
            assert_eq!(record.take(bytes, 4096, delivered, mark), None);
        }
        record.take(b"", 4096, delivered, mark)
    }

    /// k45-tty-1's fourth review: a second give-back while the first
    /// still waits for a WANT goes in front of it - the first is not
    /// lost.
    #[test]
    fn a_second_give_back_goes_in_front_of_the_first() {
        let mut record = GiveBack::default();
        record.sent(b"abc\n".to_vec(), 4096);
        assert_eq!(give(&mut record, b"c\n"), Some(GaveBack::Kept(2)));
        record.sent(b"de\n".to_vec(), 4096);
        assert_eq!(give(&mut record, b"e\n"), Some(GaveBack::Kept(2)));
        assert_eq!(record.given_back, queue(&[b"e\n", b"c\n"]));
    }

    /// The fourth review: the record is no oracle - after a give-back,
    /// kept or refused, nothing sent before it can be given back, so a
    /// later program cannot guess at older keys one try at a time.
    #[test]
    fn a_guess_at_older_bytes_is_refused() {
        let mut record = GiveBack::default();
        record.sent(b"secret\n".to_vec(), 4096);
        assert_eq!(give(&mut record, b"x\n"), Some(GaveBack::NotSent(2)), "a wrong guess");
        assert_eq!(give(&mut record, b"t\n"), Some(GaveBack::NotSent(2)), "the right one, after a wrong one");
        let mut record = GiveBack::default();
        record.sent(b"ls\n".to_vec(), 4096);
        record.sent(b"xyz\n".to_vec(), 4096);
        assert_eq!(give(&mut record, b"yz\n"), Some(GaveBack::Kept(3)));
        assert_eq!(give(&mut record, b"s\n"), Some(GaveBack::NotSent(2)), "older than the give-back kept");
        let mut record = GiveBack::default();
        record.sent(b"secret\n".to_vec(), 4096);
        assert_eq!(give(&mut record, &[b'q'; 5000]), Some(GaveBack::TooLong));
        assert_eq!(give(&mut record, b"t\n"), Some(GaveBack::NotSent(2)), "the right one, after one too long");
    }

    /// The fourth review: a give-back whose end never came (its sender
    /// gone) does not spoil the next program's.
    #[test]
    fn a_half_give_back_is_dropped_at_the_next_want() {
        let mut record = GiveBack::default();
        record.sent(b"xyz\n".to_vec(), 4096);
        assert_eq!(record.take(b"zzzz", 4096, delivered, mark), None);
        record.boundary();
        assert_eq!(give(&mut record, b"z\n"), Some(GaveBack::Kept(2)));
        assert_eq!(record.take(&[b'q'; 5000], 4096, delivered, mark), None);
        record.boundary();
        assert_eq!(give(&mut record, b""), Some(GaveBack::Kept(0)), "too long no more");
    }

    /// k45-tty-1's fifth review: after a signal key nothing sent before
    /// it comes back, and a give-back half come is gone too.
    #[test]
    fn a_signal_key_forgets_everything() {
        let mut record = GiveBack::default();
        record.sent(b"abc\n".to_vec(), 4096);
        assert_eq!(give(&mut record, b"c\n"), Some(GaveBack::Kept(2)));
        record.sent(b"de\n".to_vec(), 4096);
        assert_eq!(record.take(b"e", 4096, delivered, mark), None);
        record.forget();
        assert!(record.given_back.is_empty());
        assert_eq!(give(&mut record, b"\n"), Some(GaveBack::NotSent(1)), "sent before the key");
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
