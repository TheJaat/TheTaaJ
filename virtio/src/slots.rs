//! A driver's buffers as slots of one contiguous area (K228 step 2).
//!
//! A network card's transmit buffers are `count` slots of the same size,
//! side by side in the driver's DMA memory, so slots next to each other
//! are one piece of physical memory: a frame that takes several slots
//! goes to the card as one descriptor if its slots are a run, not one
//! descriptor a slot. A 64 KiB segment for the card to cut up (TSO) is
//! 33 slots of 2 KiB; as a run it is one descriptor where a chain of
//! slots is 33 - the queue holds more frames, and the card reads one
//! buffer.
//!
//! `take` looks for one run first, from where the last frame ended (the
//! card hands buffers back in about the order they were given, so the
//! slots after the last frame are the ones most likely free); only if no
//! free run is long enough does it give the free runs in order, as a
//! chain. It never fails for want of a run: only for want of slots, or
//! of room for the chain's pieces.
//!
//! Pure bookkeeping - no memory is touched - so it is tested on the host.

/// Words of the bitmap: SLOTS_MAX slots at most.
pub const WORDS: usize = 4;
pub const SLOTS_MAX: usize = 64 * WORDS;

/// A set of slots, a bit each: what a frame holds, to be given back
/// when the card is done with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mask(pub [u64; WORDS]);

impl Mask {
    pub const EMPTY: Mask = Mask([0; WORDS]);

    fn has(&self, slot: usize) -> bool {
        self.0[slot / 64] & (1 << (slot % 64)) != 0
    }

    fn set(&mut self, slot: usize) {
        self.0[slot / 64] |= 1 << (slot % 64);
    }

    pub fn count(&self) -> usize {
        self.0.iter().map(|word| word.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|&word| word == 0)
    }
}

/// Slots `first` to `first + count - 1`, side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub first: usize,
    pub count: usize,
}

pub struct Slots {
    /// The free slots; never a bit at or past `count`.
    free: Mask,
    count: usize,
    /// Where the last frame's slots ended: the next look starts here.
    cursor: usize,
}

impl Slots {
    /// `count` slots, all free. At most SLOTS_MAX (more are not kept).
    pub fn new(count: usize) -> Slots {
        let count = count.min(SLOTS_MAX);
        let mut free = Mask::EMPTY;
        for slot in 0..count {
            free.set(slot);
        }
        Slots { free, count, cursor: 0 }
    }

    /// How many slots are free.
    pub fn free(&self) -> usize {
        self.free.count()
    }

    /// How long the free run starting at `slot` is (0 if it is taken).
    fn run_at(&self, slot: usize) -> usize {
        (slot..self.count).take_while(|&s| self.free.has(s)).count()
    }

    /// Where the first free run of at least `needed` slots begins, as a
    /// look from the cursor meets them: the runs from the cursor to the
    /// end, then those that begin before it. (A run that spans the
    /// cursor is met first as its part from the cursor on, then whole.)
    fn first_run_of(&self, needed: usize) -> Option<usize> {
        for (from, to) in [(self.cursor, self.count), (0, self.cursor)] {
            let mut slot = from;
            while slot < to {
                let length = self.run_at(slot);
                if length >= needed {
                    return Some(slot);
                }
                // Past the run, and the taken slot after it.
                slot += length + 1;
            }
        }
        None
    }

    /// Takes `needed` slots (at least one) for a frame. Into `runs`: the
    /// one run that holds them all, if there is one, else the free runs
    /// from the cursor on, in order, until there are enough (the last
    /// one cut short). How many runs, and the slots taken. None - and
    /// nothing taken - if fewer than `needed` are free, or the chain
    /// would need more runs than `runs` has room for.
    pub fn take(&mut self, needed: usize, runs: &mut [Run]) -> Option<(usize, Mask)> {
        if needed == 0 || needed > self.free() || runs.is_empty() {
            return None;
        }
        if let Some(first) = self.first_run_of(needed) {
            runs[0] = Run { first, count: needed };
            return Some((1, self.mark(&runs[..1])));
        }
        // No run is long enough: a chain of the runs there are.
        let mut found = 0;
        let mut gathered = 0;
        let order = (self.cursor..self.count).chain(0..self.cursor);
        let mut previous: Option<usize> = None;
        for slot in order {
            if gathered == needed {
                break;
            }
            if !self.free.has(slot) {
                previous = None;
                continue;
            }
            match previous {
                // The next slot of the run being gathered.
                Some(last) if last + 1 == slot => runs[found - 1].count += 1,
                _ => {
                    if found == runs.len() {
                        return None;
                    }
                    runs[found] = Run { first: slot, count: 1 };
                    found += 1;
                }
            }
            previous = Some(slot);
            gathered += 1;
        }
        (gathered == needed).then(|| (found, self.mark(&runs[..found])))
    }

    /// Marks `runs` taken; their mask. The cursor goes past the last.
    fn mark(&mut self, runs: &[Run]) -> Mask {
        let mut taken = Mask::EMPTY;
        for run in runs {
            for slot in run.first..run.first + run.count {
                taken.set(slot);
            }
        }
        for (free, taken) in self.free.0.iter_mut().zip(taken.0) {
            *free &= !taken;
        }
        if let Some(last) = runs.last() {
            self.cursor = (last.first + last.count) % self.count.max(1);
        }
        taken
    }

    /// The slots of `mask` free again: the card is done with them. A
    /// bit past `count` is ignored, as is one already free.
    pub fn give(&mut self, mask: Mask) {
        for slot in 0..self.count {
            if mask.has(slot) {
                self.free.set(slot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(slots: &mut Slots, needed: usize) -> Option<(Vec<Run>, Mask)> {
        let mut runs = [Run::default(); 64];
        slots.take(needed, &mut runs).map(|(found, mask)| (runs[..found].to_vec(), mask))
    }

    fn runs(list: &[(usize, usize)]) -> Vec<Run> {
        list.iter().map(|&(first, count)| Run { first, count }).collect()
    }

    #[test]
    fn a_frame_is_one_run_and_the_next_follows_it() {
        let mut slots = Slots::new(256);
        assert_eq!(slots.free(), 256);
        let (first, mask) = take(&mut slots, 33).unwrap();
        assert_eq!(first, runs(&[(0, 33)]));
        assert_eq!(mask.count(), 33);
        let (second, _) = take(&mut slots, 1).unwrap();
        assert_eq!(second, runs(&[(33, 1)]));
        assert_eq!(slots.free(), 256 - 34);
    }

    #[test]
    fn slots_given_back_are_taken_again() {
        let mut slots = Slots::new(64);
        let (_, a) = take(&mut slots, 40).unwrap();
        let (_, b) = take(&mut slots, 24).unwrap();
        assert_eq!(slots.free(), 0);
        assert!(take(&mut slots, 1).is_none());
        slots.give(a);
        assert_eq!(slots.free(), 40);
        // The cursor is at the end (wrapped to 0): the run from the start.
        let (again, _) = take(&mut slots, 40).unwrap();
        assert_eq!(again, runs(&[(0, 40)]));
        slots.give(b);
        assert_eq!(slots.free(), 24);
    }

    #[test]
    fn a_run_after_the_cursor_is_preferred_then_one_before_it() {
        let mut slots = Slots::new(100);
        let (_, a) = take(&mut slots, 10).unwrap(); // 0-9
        let (_, _b) = take(&mut slots, 10).unwrap(); // 10-19
        slots.give(a);
        // From the cursor (20) on: 20-99 is free, before 0-9.
        assert_eq!(take(&mut slots, 5).unwrap().0, runs(&[(20, 5)]));
        // A run before the cursor when none after it is long enough.
        let mut fresh = Slots::new(100);
        let (_, a) = take(&mut fresh, 50).unwrap(); // 0-49
        let _ = take(&mut fresh, 40).unwrap(); // 50-89; the cursor at 90
        fresh.give(a);
        assert_eq!(take(&mut fresh, 30).unwrap().0, runs(&[(0, 30)]));
        // Then 25-99 is 75 long and 0-9 10: 76 is a chain of both, from
        // the cursor (25) round.
        assert_eq!(take(&mut slots, 76).unwrap().0, runs(&[(25, 75), (0, 1)]));
    }

    #[test]
    fn with_no_run_long_enough_the_free_runs_are_chained_in_order() {
        let mut slots = Slots::new(16);
        let masks: Vec<Mask> = (0..8).map(|_| take(&mut slots, 2).unwrap().1).collect();
        assert_eq!(slots.free(), 0);
        // Free 2-3, 6-7, 10-11: no run of 5; a chain from the cursor (0).
        for n in [1, 3, 5] {
            slots.give(masks[n]);
        }
        let (chain, mask) = take(&mut slots, 5).unwrap();
        assert_eq!(chain, runs(&[(2, 2), (6, 2), (10, 1)]));
        assert_eq!(mask.count(), 5);
        assert_eq!(slots.free(), 1);
        // Too few runs' room: refused, and nothing taken.
        slots.give(mask);
        let mut two = [Run::default(); 2];
        assert!(slots.take(5, &mut two).is_none());
        assert_eq!(slots.free(), 6);
        // But a run of two fits two's room.
        assert_eq!(slots.take(2, &mut two).map(|(n, _)| n), Some(1));
    }

    #[test]
    fn nothing_is_taken_for_nothing_nor_past_what_is_free() {
        let mut slots = Slots::new(8);
        assert!(take(&mut slots, 0).is_none());
        assert!(take(&mut slots, 9).is_none());
        assert_eq!(slots.free(), 8);
        let mut none: [Run; 0] = [];
        assert!(slots.take(1, &mut none).is_none());
        assert_eq!(slots.free(), 8);
    }

    #[test]
    fn a_bit_past_the_count_is_never_free() {
        let mut slots = Slots::new(70);
        assert_eq!(slots.free(), 70);
        slots.give(Mask([u64::MAX; WORDS]));
        assert_eq!(slots.free(), 70);
        let (all, mask) = take(&mut slots, 70).unwrap();
        assert_eq!(all, runs(&[(0, 70)]));
        assert_eq!(mask.0[1], (1 << 6) - 1);
        assert_eq!(Slots::new(SLOTS_MAX + 5).free(), SLOTS_MAX);
    }

    /// Random takes and gives against a plain model: every take is free
    /// slots only, side by side within each run, exactly what was asked,
    /// one run when one long enough was free - and refused only when too
    /// few are free (or the chain's room is short).
    #[test]
    fn random_takes_and_gives_match_a_model() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for count in [1, 7, 64, 65, 200, 256] {
            let mut slots = Slots::new(count);
            let mut model = vec![true; count];
            let mut held: Vec<Mask> = Vec::new();
            for _ in 0..4000 {
                if next() % 3 == 0 && !held.is_empty() {
                    let n = (next() as usize) % held.len();
                    let mask = held.swap_remove(n);
                    for (slot, free) in model.iter_mut().enumerate() {
                        if mask.has(slot) {
                            assert!(!*free, "given back twice");
                            *free = true;
                        }
                    }
                    slots.give(mask);
                    continue;
                }
                let needed = 1 + (next() as usize) % 40;
                let room = 1 + (next() as usize) % 40;
                let mut runs = vec![Run::default(); room];
                let free: usize = model.iter().filter(|&&f| f).count();
                let longest = model.split(|&f| !f).map(<[bool]>::len).max().unwrap_or(0);
                match slots.take(needed, &mut runs) {
                    Some((found, mask)) => {
                        assert!(found >= 1 && found <= room);
                        if longest >= needed {
                            assert_eq!(found, 1, "a run was free and a chain was given");
                        }
                        let mut total = 0;
                        for run in &runs[..found] {
                            assert!(run.count >= 1 && run.first + run.count <= count);
                            for (slot, free) in model.iter_mut().enumerate().skip(run.first).take(run.count) {
                                assert!(*free, "slot {slot} taken twice");
                                assert!(mask.has(slot));
                                *free = false;
                            }
                            total += run.count;
                        }
                        assert_eq!(total, needed);
                        assert_eq!(mask.count(), needed);
                        held.push(mask);
                    }
                    None => assert!(needed > free || room < needed, "refused with {free} free for {needed} in {room} runs"),
                }
                assert_eq!(slots.free(), model.iter().filter(|&&f| f).count());
            }
        }
    }
}
