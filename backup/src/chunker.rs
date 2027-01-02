//! Content-defined chunking: where a file is cut into chunks depends on
//! its bytes, not on their offsets, so a byte put in near a file's start
//! changes one chunk or two, and the rest keep their ids (and are not
//! stored again).
//!
//! The gear hash (FastCDC's, Xia et al. 2016, without its normalised
//! masks): from the chunk's `min`-th byte on, `h = (h << 1) + gear[byte]`
//! - each byte's influence shifted out after 64 - and a cut after the
//! byte where `h`'s HIGH `mask_bits` bits are all 0, or at `max`. The
//! high bits, not the low: the low 20 depend only on the last 20 bytes,
//! the high ones on the last 64 (design review, finding 18; FastCDC's
//! masks spread their bits for the same reason). The
//! gear table comes from the repository's key (format::Keys), so where a
//! known file is cut - which the objects' sizes show - cannot be worked
//! out without it.
//!
//! Only writers cut; readers take the chunks as the trees list them.

use alloc::vec::Vec;

pub struct Chunker<'a> {
    gear: &'a [u64; 256],
    min: usize,
    max: usize,
    shift: u32,
    held: Vec<u8>,
    hash: u64,
}

impl<'a> Chunker<'a> {
    pub fn new(gear: &'a [u64; 256], min: u32, mask_bits: u32, max: u32) -> Chunker<'a> {
        Chunker { gear, min: min as usize, max: max as usize, shift: 64 - mask_bits, held: Vec::new(), hash: 0 }
    }

    /// More of the file: each chunk it completes handed to `chunk`, in
    /// order. An error from `chunk` stops it and is returned.
    pub fn feed<E>(&mut self, mut data: &[u8], chunk: &mut dyn FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        while !data.is_empty() {
            match self.cut_in(data) {
                Some(at) => {
                    self.held.extend_from_slice(&data[..at]);
                    let result = chunk(&self.held);
                    self.held.clear();
                    self.hash = 0;
                    result?;
                    data = &data[at..];
                }
                None => {
                    self.held.extend_from_slice(data);
                    data = &[];
                }
            }
        }
        Ok(())
    }

    /// The end of the file: what is held is the last chunk (none for an
    /// empty file, or one that ended at a cut).
    pub fn finish<E>(&mut self, chunk: &mut dyn FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        let result = if self.held.is_empty() { Ok(()) } else { chunk(&self.held) };
        self.held.clear();
        self.hash = 0;
        result
    }

    /// Where in `data` the chunk being held ends (the count of `data`'s
    /// bytes in it), if it does; the hash carried on otherwise.
    fn cut_in(&mut self, data: &[u8]) -> Option<usize> {
        let mut length = self.held.len();
        for (i, &byte) in data.iter().enumerate() {
            length += 1;
            if length > self.min {
                self.hash = (self.hash << 1).wrapping_add(self.gear[byte as usize]);
                if self.hash >> self.shift == 0 {
                    return Some(i + 1);
                }
            }
            if length >= self.max {
                return Some(i + 1);
            }
        }
        None
    }
}
