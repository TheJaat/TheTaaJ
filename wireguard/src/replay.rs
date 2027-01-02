//! The replay window (the whitepaper's 5.4.6; RFC 6479's kind): which
//! of the last WINDOW counters were received, in a ring of 64-bit words
//! one of which is always being cleared ahead - Linux's sizes (8192
//! bits, 8128 of window) and Linux's arithmetic (`counter_validate` in
//! drivers/net/wireguard/receive.c), so that Linux's own self-test cases
//! (selftest/counter.c) run against it unchanged.
//!
//! Called only for a packet whose tag was right: a forged packet never
//! moves the window.

use crate::limits::REJECT_AFTER_MESSAGES;

const BITS_TOTAL: usize = 8192;
const WORD: usize = 64;
const WORDS: usize = BITS_TOTAL / WORD;
/// Counters this far behind the greatest seen are still taken.
pub const WINDOW: usize = BITS_TOTAL - WORD;

pub struct Replay {
    /// One more than the greatest counter taken (0: none yet).
    greatest: u64,
    bits: [u64; WORDS],
}

impl Default for Replay {
    fn default() -> Self {
        Replay::new()
    }
}

impl Replay {
    pub fn new() -> Replay {
        Replay { greatest: 0, bits: [0; WORDS] }
    }

    /// Whether `counter` is new and not too old - and if so, it is
    /// taken: the same counter is refused from then on.
    pub fn take(&mut self, counter: u64) -> bool {
        if self.greatest >= REJECT_AFTER_MESSAGES + 1 || counter >= REJECT_AFTER_MESSAGES {
            return false;
        }
        let counter = counter + 1;
        if WINDOW as u64 + counter < self.greatest {
            return false;
        }
        let index = counter / WORD as u64;
        if counter > self.greatest {
            let current = self.greatest / WORD as u64;
            let top = (index - current).min(WORDS as u64);
            for i in 1..=top {
                self.bits[((i + current) % WORDS as u64) as usize] = 0;
            }
            self.greatest = counter;
        }
        let word = (index % WORDS as u64) as usize;
        let bit = 1u64 << (counter % WORD as u64);
        let seen = self.bits[word] & bit != 0;
        self.bits[word] |= bit;
        !seen
    }

    /// The greatest counter taken, if any.
    pub fn greatest(&self) -> Option<u64> {
        self.greatest.checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linux's nonce counter self-test (drivers/net/wireguard/selftest/
    /// counter.c, v6.6): the same cases, in the same order, with the same
    /// expectations - T(n, v) is `take(n) == v`.
    #[test]
    fn linux_counter_selftest() {
        let lim = WINDOW as u64 + 1;
        let r = REJECT_AFTER_MESSAGES;
        let mut c = Replay::new();
        let cases: [(u64, bool); 34] = [
            (0, true),
            (1, true),
            (1, false),
            (9, true),
            (8, true),
            (7, true),
            (7, false),
            (lim, true),
            (lim - 1, true),
            (lim - 1, false),
            (lim - 2, true),
            (2, true),
            (2, false),
            (lim + 16, true),
            (3, false),
            (lim + 16, false),
            (lim * 4, true),
            (lim * 4 - (lim - 1), true),
            (10, false),
            (lim * 4 - lim, false),
            (lim * 4 - (lim + 1), false),
            (lim * 4 - (lim - 2), true),
            (lim * 4 + 1 - lim, false),
            (0, false),
            (r, false),
            (r - 1, true),
            (r, false),
            (r - 1, false),
            (r - 2, true),
            (r + 1, false),
            (r + 2, false),
            (r - 2, false),
            (r - 3, true),
            (0, false),
        ];
        for (n, (counter, expected)) in cases.iter().enumerate() {
            assert_eq!(c.take(*counter), *expected, "case {}", n + 1);
        }

        let w = WINDOW as u64;
        let mut c = Replay::new();
        for i in 1..=w {
            assert!(c.take(i));
        }
        assert!(c.take(0));
        assert!(!c.take(0));

        let mut c = Replay::new();
        for i in 2..=w + 1 {
            assert!(c.take(i));
        }
        assert!(c.take(1));
        assert!(!c.take(0));

        let mut c = Replay::new();
        for i in (0..=w).rev() {
            assert!(c.take(i), "{i}");
        }

        let mut c = Replay::new();
        for i in (1..=w + 1).rev() {
            assert!(c.take(i));
        }
        assert!(!c.take(0));

        let mut c = Replay::new();
        for i in (1..=w).rev() {
            assert!(c.take(i));
        }
        assert!(c.take(w + 1));
        assert!(!c.take(0));

        let mut c = Replay::new();
        for i in (1..=w).rev() {
            assert!(c.take(i));
        }
        assert!(c.take(0));
        assert!(c.take(w + 1));
    }

    /// Against a plain set, on a random walk of counters near the front:
    /// the same answer each time - a counter is taken when it was not
    /// seen and is no more than WINDOW behind the greatest.
    #[test]
    fn against_a_set() {
        let mut seen = std::collections::BTreeSet::new();
        let mut c = Replay::new();
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut front: Option<u64> = None;
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let jump = state % 100;
            let at = front.unwrap_or(0);
            let counter = if state & 0x100 != 0 { at + jump } else { at.saturating_sub(jump * 90) };
            let too_old = front.is_some_and(|front| counter + (WINDOW as u64) < front);
            let expected = !too_old && !seen.contains(&counter);
            assert_eq!(c.take(counter), expected, "counter {counter}, front {front:?}");
            if expected {
                seen.insert(counter);
                front = Some(front.map_or(counter, |f| f.max(counter)));
            }
        }
    }
}
