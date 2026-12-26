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

    /// A DATA came: the WANT it answered is used up.
    pub fn on_data(&mut self) {
        self.asked = false;
    }

    /// An UNWANTED came: nothing is asked any more. `answer`: the
    /// answer to this reader's UNWANT, which ends its taking back; else
    /// the shell's own (`bg`), which leaves an UNWANT on its way still
    /// to be answered - asking again before that answer would leave the
    /// shell holding a WANT the reader thinks taken back (the model
    /// below found it).
    pub fn on_unwanted(&mut self, answer: bool) {
        self.asked = false;
        if answer {
            self.unwanting = false;
        }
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
            // A key is typed: sent if asked for, else kept by the shell.
            if self.keys > 0 {
                let mut world = self.clone();
                world.keys -= 1;
                if world.wanted {
                    world.wanted = false;
                    world.down.push_back(Down::Data);
                }
                next.push(world);
            }
            // `bg`: the shell takes a WANT it holds back.
            if self.bgs > 0 && self.wanted {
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
            self.up.is_empty() && self.down.is_empty()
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
        };
        let mut quiet_seen = 0;
        explore(&start, 14, &mut quiet_seen);
        assert!(quiet_seen > 1000, "the model explored only {quiet_seen} quiet states");
    }

    /// The crossing the second review found: WANT, then UNWANT, and a key
    /// typed as the shell has the WANT but not yet the UNWANT. The reader
    /// sends no second WANT before the UNWANTED, so the shell holds none.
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
