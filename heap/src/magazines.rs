//! Each CPU's small free blocks (K200): a stack of them per size class,
//! so that most small allocations and frees take no shared lock.
//!
//! A small allocation is made a power of two from 16 to 512 bytes - its
//! class - aligned to that size, so that any block of a class can serve
//! any request of the class. The kernel keeps one `Magazines` per CPU;
//! a CPU takes from its own, fills it from the heap a few at a time when
//! it runs out, and gives half back when it is full.

/// The size classes: 16, 32, 64, 128, 256, 512.
pub const CLASSES: usize = 6;
/// The smallest class's size.
const SMALLEST: usize = 16;
/// Blocks a CPU keeps per class.
pub const MAGAZINE: usize = 16;

/// The class an allocation of `size` bytes aligned to `align` falls in,
/// if it is small enough to have one.
pub fn class_of(size: usize, align: usize) -> Option<usize> {
    let needed = size.max(align).max(SMALLEST).checked_next_power_of_two()?;
    let class = (needed / SMALLEST).trailing_zeros() as usize;
    (class < CLASSES).then_some(class)
}

/// A class's size, which is also its blocks' alignment.
pub fn class_size(class: usize) -> usize {
    SMALLEST << class
}

/// One CPU's free blocks, by class.
pub struct Magazines {
    blocks: [[usize; MAGAZINE]; CLASSES],
    counts: [usize; CLASSES],
}

impl Default for Magazines {
    fn default() -> Self {
        Self::new()
    }
}

impl Magazines {
    pub const fn new() -> Magazines {
        Magazines { blocks: [[0; MAGAZINE]; CLASSES], counts: [0; CLASSES] }
    }

    /// A free block of `class`, if there is one here.
    pub fn take(&mut self, class: usize) -> Option<usize> {
        let count = self.counts.get_mut(class)?;
        *count = count.checked_sub(1)?;
        Some(self.blocks[class][*count])
    }

    /// Keeps `block` of `class`; Err(block) if there is no room.
    pub fn keep(&mut self, class: usize, block: usize) -> Result<(), usize> {
        let Some(count) = self.counts.get_mut(class) else { return Err(block) };
        if *count == MAGAZINE {
            return Err(block);
        }
        self.blocks[class][*count] = block;
        *count += 1;
        Ok(())
    }

    /// Half of `class`'s blocks, to give back to the heap: how many were
    /// put in `out`.
    pub fn give_half(&mut self, class: usize, out: &mut [usize; MAGAZINE]) -> usize {
        let count = self.counts[class];
        let half = count / 2;
        out[..half].copy_from_slice(&self.blocks[class][count - half..count]);
        self.counts[class] = count - half;
        half
    }

    /// How many blocks of `class` are kept.
    pub fn count(&self, class: usize) -> usize {
        self.counts[class]
    }

    /// The bytes of every block kept.
    pub fn bytes(&self) -> usize {
        self.counts.iter().enumerate().map(|(class, &count)| count * class_size(class)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fall_in_classes_by_size_and_alignment() {
        assert_eq!(class_of(1, 1), Some(0));
        assert_eq!(class_of(16, 8), Some(0));
        assert_eq!(class_of(17, 8), Some(1));
        assert_eq!(class_of(24, 64), Some(2)); // aligned to 64: that class
        assert_eq!(class_of(512, 8), Some(5));
        assert_eq!(class_of(513, 8), None);
        assert_eq!(class_of(8, 1024), None);
        assert_eq!(class_of(usize::MAX, 1), None);
        assert_eq!((class_size(0), class_size(5)), (16, 512));
    }

    #[test]
    fn blocks_are_kept_taken_and_half_given_back() {
        let mut magazines = Magazines::new();
        assert_eq!(magazines.take(2), None);
        for n in 0..MAGAZINE {
            assert_eq!(magazines.keep(2, 1000 + n), Ok(()));
        }
        assert_eq!(magazines.keep(2, 7), Err(7));
        assert_eq!(magazines.take(2), Some(1000 + MAGAZINE - 1));
        let mut out = [0; MAGAZINE];
        let given = magazines.give_half(2, &mut out);
        assert_eq!(given, (MAGAZINE - 1) / 2);
        assert_eq!(magazines.count(2), MAGAZINE - 1 - given);
        assert_eq!(magazines.bytes(), (MAGAZINE - 1 - given) * 64);
        assert_eq!(magazines.keep(0, 5), Ok(()));
        assert_eq!(magazines.bytes(), (MAGAZINE - 1 - given) * 64 + 16);
        assert!(out[..given].iter().all(|&block| block >= 1000));
        assert_eq!(magazines.take(9), None);
        assert_eq!(magazines.keep(9, 1), Err(1));
        assert_eq!(Magazines::default().count(0), 0);
    }
}
