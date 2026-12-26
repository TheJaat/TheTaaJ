//! A keyboard reader's asking (k45-tty-1's second review): when it sends
//! the shell abi::stream::WANT and UNWANT, and what DATA and UNWANTED
//! do to it. The taaj crate's `Input` keeps one; kept here, apart from
//! the sending, so that the protocol is tested on the host against a
//! model of the shell (`tests`).
//!
//! The shell gives a reader one piece of input for each WANT. A WANT
//! taken back (UNWANT) is answered with UNWANTED, after any DATA the
//! shell already sent for it; until the answer comes the reader counts
//! its WANT as still asked and sends no other. Without the answer, an
//! UNWANT that crossed a DATA on the way left the shell holding a WANT
//! the reader did not know of: keys typed then went into the reader's
//! input unasked, lost when it ended or exec'd.

/// One reader's asking.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Asking {
    /// A WANT sent and not answered (by DATA or UNWANTED).
    asked: bool,
    /// An UNWANT sent and its UNWANTED not come yet.
    unwanting: bool,
    /// Answers given up on (`reset`, k45-tty-1's third review): still
    /// to come, late, and to be passed over when they do.
    owed: u32,
}

impl Asking {
    /// Whether a WANT is to be sent before waiting for input: not while
    /// one is asked, nor while one is being taken back (its UNWANTED
    /// comes first, and then this is asked again).
    pub fn should_ask(&self) -> bool {
        !self.asked && !self.unwanting
    }

    /// A WANT went.
    pub fn asked_now(&mut self) {
        self.asked = true;
    }

    /// Whether an UNWANT is to be sent to take the asking back: only an
    /// asking not already being taken back.
    pub fn should_unwant(&self) -> bool {
        self.asked && !self.unwanting
    }

    /// An UNWANT went: the asking stays counted until UNWANTED.
    pub fn unwanted_now(&mut self) {
        self.unwanting = true;
    }

    /// A DATA came: the WANT it answered is used up. While an answer
    /// given up on is still to come, a DATA answers the WANT that was
    /// being taken back, not one sent since the reset - the shell reads
    /// that one only after the UNWANT (the model's third test found it).
    pub fn on_data(&mut self) {
        if self.owed == 0 {
            self.asked = false;
        }
    }

    /// An UNWANTED came: nothing is asked any more. `answer`: the
    /// answer to this reader's UNWANT, which ends its taking back; else
    /// the shell's own (`bg`), which leaves an UNWANT on its way still
    /// to be answered - asking again before that answer would leave the
    /// shell holding a WANT the reader thinks taken back (the model
    /// below found it).
    pub fn on_unwanted(&mut self, answer: bool) {
        if self.owed > 0 {
            // While an UNWANT given up on (`reset`) is unanswered,
            // everything the shell sends is about the WANT it took back:
            // its answer, or `bg`'s taking back of that same WANT - a
            // WANT sent since is still asked.
            if answer {
                self.owed -= 1;
            }
            return;
        }
        self.asked = false;
        if answer {
            self.unwanting = false;
        }
    }

    /// An answer waited for too long (an exec's second), or an exec that
    /// failed after its asking was taken back (k45-tty-1's third
    /// review): the taking back given up, so that the next read asks
    /// again rather than wait for ever; the answer, when it comes, is
    /// passed over. The shell holds no WANT of this reader's after it
    /// read the UNWANT, so a new WANT is the only one.
    ///
    /// `owed` lives in this program image only: after a successful exec
    /// the next image starts with none, and the late answer comes to a
    /// reader not settling. Before its first WANT it clears what is
    /// clear already; after it, the reader counts that WANT answered and
    /// asks again - and the shell's WANT is one flag, so the two WANTs
    /// are one and the next DATA ends both. Harmless (traced in the
    /// fourth review).
    pub fn reset(&mut self) {
        if self.unwanting {
            self.unwanting = false;
            self.asked = false;
            self.owed += 1;
        }
    }

    /// Whether answers given up on are still to come.
    pub fn owed(&self) -> u32 {
        self.owed
    }

    /// Whether an UNWANTED is still to come: before an exec the reader
    /// waits for it, so that every DATA sent for its WANT is in hand.
    pub fn settling(&self) -> bool {
        self.unwanting
    }

    /// Whether a WANT is counted as asked.
    pub fn asked(&self) -> bool {
        self.asked
    }
}

/// The shell's UNWANTED answers for one input that its queue has not
/// taken yet (k45-tty-1's third review), in order. Repeats of a kind
/// are kept as one entry with a count (the fifth review): a program
/// that sends UNWANT again and again and never reads costs the shell no
/// more memory - and every answer still goes, in its order (merging them
/// into one answer would leave a reader that gave up waiting, `reset`,
/// waiting again: the model found it).
#[derive(Default, Debug)]
pub struct Answers {
    runs: alloc::collections::VecDeque<(u8, u32)>,
}

impl Answers {
    /// One more answer of kind `which`, after the others.
    pub fn push(&mut self, which: u8) {
        match self.runs.back_mut() {
            Some((kind, count)) if *kind == which => *count = count.saturating_add(1),
            _ => self.runs.push_back((which, 1)),
        }
    }

    /// The next answer to send, if any.
    pub fn front(&self) -> Option<u8> {
        self.runs.front().map(|&(which, _)| which)
    }

    /// The next answer went.
    pub fn pop(&mut self) {
        if let Some(run) = self.runs.front_mut() {
            run.1 -= 1;
            if run.1 == 0 {
                self.runs.pop_front();
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn clear(&mut self) {
        self.runs.clear();
    }

    /// How many entries are kept (for the tests).
    pub fn entries(&self) -> usize {
        self.runs.len()
    }
}

/// The messages of a give-back before an exec (abi::stream::GIVE_BACK):
/// `rest`, what is held and not read, in pieces of
/// discipline::PIECE_MAX, then GIVE_BACK alone to end it. More than
/// GIVE_BACK_MAX bytes the shell would refuse: none go. The end always
/// goes, with nothing before it too (k45-tty-1's fifth review): it is
/// what clears the shell's record of what was sent this input.
pub fn give_back_messages(rest: &[u8]) -> alloc::vec::Vec<alloc::vec::Vec<u8>> {
    let mut messages = alloc::vec::Vec::new();
    let rest = if rest.len() > abi::stream::GIVE_BACK_MAX { &[][..] } else { rest };
    for piece in rest.chunks(crate::discipline::PIECE_MAX) {
        let mut message = alloc::vec![abi::stream::GIVE_BACK];
        message.extend_from_slice(piece);
        messages.push(message);
    }
    messages.push(alloc::vec![abi::stream::GIVE_BACK]);
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::VecDeque;
    use alloc::vec::Vec;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Up {
        Want,
        Unwant,
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Down {
        Data,
        Unwanted(bool),
    }

    /// The reader, the shell (shell.rs's rules: WANT sets `wanted`; a key
    /// with `wanted` goes as DATA and clears it; UNWANT clears it and is
    /// answered; `bg` clears it and says so), and the two directions of
    /// the channel between them.
    #[derive(Clone, Debug)]
    struct World {
        reader: Asking,
        wanted: bool,
        up: VecDeque<Up>,
        down: VecDeque<Down>,
        keys: usize,
        unwants: usize,
        bgs: usize,
        datas_read: usize,
        /// Answers the shell could not send yet (a full queue): sent
        /// later, in order (shell.rs's pending resend).
        pending: usize,
        /// Times the reader may give up waiting (an exec's timeout, or a
        /// failed exec): `reset`.
        resets: usize,
    }

    impl World {
        /// Every step that can happen next, each giving a new world.
        fn steps(&self) -> Vec<World> {
            let mut next = Vec::new();
            // The reader asks, if it would (a read).
            if self.reader.should_ask() {
                let mut world = self.clone();
                world.reader.asked_now();
                world.up.push_back(Up::Want);
                next.push(world);
            }
            // The reader takes its asking back (a mode change, an exec).
            if self.unwants > 0 && self.reader.should_unwant() {
                let mut world = self.clone();
                world.unwants -= 1;
                world.reader.unwanted_now();
                world.up.push_back(Up::Unwant);
                next.push(world);
            }
            // The reader takes in what came.
            if let Some(&message) = self.down.front() {
                let mut world = self.clone();
                world.down.pop_front();
                match message {
                    Down::Data => {
                        world.reader.on_data();
                        world.datas_read += 1;
                    }
                    Down::Unwanted(answer) => world.reader.on_unwanted(answer),
                }
                next.push(world);
            }
            // The shell takes in what came.
            if let Some(&message) = self.up.front() {
                let mut world = self.clone();
                world.up.pop_front();
                match message {
                    Up::Want => world.wanted = true,
                    Up::Unwant => {
                        world.wanted = false;
                        world.down.push_back(Down::Unwanted(true));
                    }
                }
                next.push(world);
            }
            // The same, its answer kept back by a full queue.
            if let Some(&Up::Unwant) = self.up.front() {
                let mut world = self.clone();
                world.up.pop_front();
                world.wanted = false;
                world.pending += 1;
                next.push(world);
            }
            // A kept answer sent at last - before any DATA (see the keys).
            if self.pending > 0 {
                let mut world = self.clone();
                world.pending -= 1;
                world.down.push_back(Down::Unwanted(true));
                next.push(world);
            }
            // The reader gives up waiting for its answer.
            if self.resets > 0 && self.reader.settling() {
                let mut world = self.clone();
                world.resets -= 1;
                world.reader.reset();
                next.push(world);
            }
            // A key is typed: sent if asked for, else kept by the shell -
            // and kept while an answer waits to go, which goes first
            // (shell.rs sends nothing to a feed with an answer pending).
            if self.keys > 0 {
                let mut world = self.clone();
                world.keys -= 1;
                if world.wanted && world.pending == 0 {
                    world.wanted = false;
                    world.down.push_back(Down::Data);
                }
                next.push(world);
            }
            // `bg`: the shell takes a WANT it holds back (after a pending
            // answer, as everything else).
            if self.bgs > 0 && self.wanted && self.pending == 0 {
                let mut world = self.clone();
                world.bgs -= 1;
                world.wanted = false;
                world.down.push_back(Down::Unwanted(false));
                next.push(world);
            }
            next
        }

        /// Quiet: nothing on the way, and nothing left that would move.
        fn quiet(&self) -> bool {
            self.up.is_empty() && self.down.is_empty() && self.pending == 0
        }
    }

    /// Every order the steps can come in, to a depth: whenever the
    /// channel is quiet, the shell holds a WANT exactly when the reader
    /// counts one asked, and no reader is left waiting for an UNWANTED.
    fn explore(world: &World, depth: usize, quiet_seen: &mut usize) {
        if world.quiet() {
            *quiet_seen += 1;
            assert_eq!(world.wanted, world.reader.asked(), "the shell's WANT and the reader's apart: {world:?}");
            assert!(!world.reader.settling(), "an UNWANTED never came: {world:?}");
            assert_eq!(world.reader.owed(), 0, "an answer given up on never came: {world:?}");
        }
        if depth == 0 {
            return;
        }
        for next in world.steps() {
            explore(&next, depth - 1, quiet_seen);
        }
    }

    #[test]
    fn the_shell_and_the_reader_never_part() {
        let start = World {
            reader: Asking::default(),
            wanted: false,
            up: VecDeque::new(),
            down: VecDeque::new(),
            keys: 3,
            unwants: 2,
            bgs: 1,
            datas_read: 0,
            pending: 0,
            resets: 0,
        };
        let mut quiet_seen = 0;
        explore(&start, 14, &mut quiet_seen);
        assert!(quiet_seen > 1000, "the model explored only {quiet_seen} quiet states");
    }

    /// k45-tty-1's third review: an answer kept back by a full queue and
    /// sent late, and a reader that gave up waiting for it (an exec's
    /// timeout, a failed exec) - still never apart once quiet.
    #[test]
    fn a_late_answer_and_a_reader_that_gave_up() {
        let start = World {
            reader: Asking::default(),
            wanted: false,
            up: VecDeque::new(),
            down: VecDeque::new(),
            keys: 2,
            unwants: 2,
            bgs: 1,
            datas_read: 0,
            pending: 0,
            resets: 2,
        };
        let mut quiet_seen = 0;
        explore(&start, 14, &mut quiet_seen);
        assert!(quiet_seen > 1000, "the model explored only {quiet_seen} quiet states");
    }

    /// A reset reader asks again at once; the late answer is passed over
    /// and leaves its new WANT asked.
    #[test]
    fn a_reset_reader_asks_again() {
        let mut reader = Asking::default();
        reader.asked_now();
        reader.unwanted_now();
        assert!(!reader.should_ask());
        reader.reset();
        assert!(reader.should_ask() && !reader.settling());
        reader.asked_now();
        reader.on_unwanted(true); // the late answer
        assert!(reader.asked() && !reader.should_ask() && reader.owed() == 0);
    }

    /// k45-tty-1's fifth review: answers that never go cost one entry
    /// per change of kind, and all go, in order.
    #[test]
    fn repeated_answers_are_one_entry_and_all_go() {
        let mut answers = Answers::default();
        for _ in 0..1000 {
            answers.push(abi::stream::UNWANTED_ANSWER);
        }
        answers.push(abi::stream::UNWANTED_BG);
        answers.push(abi::stream::UNWANTED_ANSWER);
        assert_eq!(answers.entries(), 3);
        let mut sent = alloc::vec::Vec::new();
        while let Some(which) = answers.front() {
            sent.push(which);
            answers.pop();
        }
        assert_eq!(sent.len(), 1002);
        assert!(sent[..1000].iter().all(|&w| w == abi::stream::UNWANTED_ANSWER));
        assert_eq!(&sent[1000..], &[abi::stream::UNWANTED_BG, abi::stream::UNWANTED_ANSWER]);
        assert!(answers.is_empty());
    }

    /// k45-tty-1's fifth review: an exec always ends a give-back, with
    /// nothing held or too much too - the end is what clears the shell's
    /// record of what was sent, so that the next image cannot confirm a
    /// guess at what this one read.
    #[test]
    fn an_exec_always_ends_a_give_back() {
        let end = alloc::vec![abi::stream::GIVE_BACK];
        assert_eq!(give_back_messages(b""), alloc::vec![end.clone()], "nothing held");
        let big = alloc::vec![b'a'; abi::stream::GIVE_BACK_MAX + 1];
        assert_eq!(give_back_messages(&big), alloc::vec![end.clone()], "too much");
        let some = give_back_messages(&alloc::vec![b'b'; crate::discipline::PIECE_MAX + 1]);
        assert_eq!(some.len(), 3);
        assert_eq!(some[0].len(), 1 + crate::discipline::PIECE_MAX);
        assert_eq!(some[1], alloc::vec![abi::stream::GIVE_BACK, b'b']);
        assert_eq!(some[2], end);
    }

    /// `bg`'s UNWANTED while the reader's own UNWANT is on its way: no
    /// WANT until the answer to that UNWANT.
    #[test]
    fn bg_crossing_an_unwant() {
        let mut reader = Asking::default();
        reader.asked_now();
        reader.unwanted_now();
        reader.on_unwanted(false); // bg's
        assert!(!reader.should_ask() && reader.settling());
        reader.on_unwanted(true); // the answer
        assert!(reader.should_ask() && !reader.settling());
    }

    /// The crossing the second review found: WANT, then UNWANT, and a key
    /// typed as the shell has the WANT but not yet the UNWANT. The reader
    /// sends no second WANT before the UNWANTED, so the shell holds none.
    #[test]
    fn an_unwant_crossing_a_data() {
        let mut reader = Asking::default();
        assert!(reader.should_ask());
        reader.asked_now(); // WANT
        assert!(reader.should_unwant());
        reader.unwanted_now(); // UNWANT, while the shell sends DATA
        reader.on_data(); // the DATA comes first
        assert!(!reader.should_ask(), "no WANT before the UNWANTED");
        assert!(reader.settling());
        reader.on_unwanted(true);
        assert!(reader.should_ask() && !reader.settling() && !reader.asked());
    }
}
