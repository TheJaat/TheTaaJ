//! Codebooks (specification section 3): how the setup header describes
//! them, the Huffman codes their codeword lengths imply, and reading an
//! entry from a packet - as a number (scalar context: floor 1's values,
//! residue classes) or as a vector of floats (VQ context: residues,
//! floor 0).
//!
//! # The codewords
//!
//! A codebook gives only each entry's codeword length; the codewords are
//! implied: each entry, in order, takes the lowest (as a bit string) code
//! of its length that neither starts with nor is the start of a codeword
//! already taken (section 3.2.1). This module finds them with a list of
//! the free subtrees of the code tree, at most one per depth (see
//! `assign_codewords` for why that holds), so each entry costs a scan of
//! 33 depths. A set of lengths that would need more codewords than there
//! are (over-specified) or that leaves codes unused (under-specified) is
//! refused, as libvorbis refuses them, except the single-entry book,
//! whose one entry is read by taking its length in bits.
//!
//! # Reading them
//!
//! A binary tree of the codewords, with a table of the first `FAST_BITS`
//! bits in front of it so that most codewords are found in one look.
//!
//! # Limits
//!
//! Every count from the stream is bounded before anything is allocated:
//! a codebook is refused when its entries times its dimensions reach
//! 2^24 (as libvorbis refuses it), when the entries of all codebooks
//! together pass `MAX_TOTAL_ENTRIES`, or when the packet is too short
//! for what it says follows. Vectors of floats are computed when read
//! unless the book is small, so a hostile book cannot make the decoder
//! allocate a table of 2^24 floats.

use alloc::vec;
use alloc::vec::Vec;

use crate::bits::{ilog, Bits};
use crate::Error;

/// Bits looked up at once.
const FAST_BITS: u32 = 10;

/// Entries of all codebooks of a stream together. libvorbisenc's
/// largest setups have a few tens of thousands; this is far beyond any
/// real stream and bounds the memory the codebooks take (a few bytes an
/// entry for the lengths and the tree).
pub const MAX_TOTAL_ENTRIES: usize = 1 << 20;

/// Floats of decoded VQ vectors kept for all codebooks together; books
/// past it have their vectors computed each time they are read.
pub const MAX_TOTAL_CACHE: usize = 1 << 20;

/// A child in the tree: 0 for none (the root, node 0, is nobody's
/// child), `LEAF | entry` for a leaf, else a node's index.
const LEAF: u32 = 0x8000_0000;

/// An entry of the fast table: a leaf found in `len` bits, or (len 0)
/// the node reached after `FAST_BITS` bits.
#[derive(Clone, Copy)]
struct Fast {
    value: u32,
    len: u8,
}

const DEAD: u8 = 0xff;

/// How a codebook's entries map to vectors (section 3.2.1, "lookup
/// type").
enum Lookup {
    None,
    /// Type 1 (a lattice: each dimension's value is a digit of the
    /// entry number in base `values`) and type 2 (a value for each
    /// dimension of each entry).
    Vq { lattice: bool, minimum: f32, delta: f32, sequence: bool, values: usize, multiplicands: Vec<u16> },
}

pub struct Codebook {
    pub dimensions: usize,
    pub entries: usize,
    /// The tree of codewords (empty for a book with no entries in use or
    /// one only).
    nodes: Vec<[u32; 2]>,
    fast: Vec<Fast>,
    /// A book of one entry in use: (entry, codeword length).
    single: Option<(u32, u32)>,
    lookup: Lookup,
    /// The vectors of all entries, `dimensions` floats each, when small.
    cache: Vec<f32>,
}

impl Codebook {
    /// Reads a codebook from the setup header. `budget` is what is left
    /// of `MAX_TOTAL_ENTRIES` and `cache_budget` of `MAX_TOTAL_CACHE`.
    pub fn read(b: &mut Bits, budget: &mut usize, cache_budget: &mut usize) -> Result<Codebook, Error> {
        let sync = b.read(24).ok_or(Error::Truncated)?;
        if sync != 0x56_43_42 {
            return Err(Error::Corrupt("a codebook without its sync pattern"));
        }
        let dimensions = b.read(16).ok_or(Error::Truncated)? as usize;
        let entries = b.read(24).ok_or(Error::Truncated)? as usize;
        if ilog(dimensions as u32) + ilog(entries as u32) > 24 {
            return Err(Error::Corrupt("a codebook of 2^24 or more values"));
        }
        if entries > *budget {
            return Err(Error::Unsupported("codebooks of more entries in all than this decoder takes"));
        }
        *budget -= entries;
        let mut lengths = vec![0u8; entries];
        let ordered = b.flag().ok_or(Error::Truncated)?;
        if !ordered {
            let sparse = b.flag().ok_or(Error::Truncated)?;
            // Each entry takes at least a bit (sparse) or five: refuse a
            // book the packet cannot hold before reading it.
            let least = if sparse { entries } else { entries * 5 };
            if b.remaining() < least {
                return Err(Error::Truncated);
            }
            for l in lengths.iter_mut() {
                let used = if sparse { b.flag().ok_or(Error::Truncated)? } else { true };
                if used {
                    *l = b.read(5).ok_or(Error::Truncated)? as u8 + 1;
                }
            }
        } else {
            let mut current = 0usize;
            let mut length = b.read(5).ok_or(Error::Truncated)? + 1;
            while current < entries {
                if length > 32 {
                    return Err(Error::Corrupt("a codeword longer than 32 bits"));
                }
                let number = b.read(ilog((entries - current) as u32)).ok_or(Error::Truncated)? as usize;
                if number > entries - current {
                    return Err(Error::Corrupt("an ordered codebook with too many entries"));
                }
                for l in &mut lengths[current..current + number] {
                    *l = length as u8;
                }
                current += number;
                length += 1;
            }
        }
        let lookup_type = b.read(4).ok_or(Error::Truncated)?;
        let lookup = match lookup_type {
            0 => Lookup::None,
            1 | 2 => {
                if dimensions == 0 {
                    return Err(Error::Corrupt("a vector codebook of no dimensions"));
                }
                let minimum = float32_unpack(b.read(32).ok_or(Error::Truncated)?);
                let delta = float32_unpack(b.read(32).ok_or(Error::Truncated)?);
                let value_bits = b.read(4).ok_or(Error::Truncated)? + 1;
                let sequence = b.flag().ok_or(Error::Truncated)?;
                let lattice = lookup_type == 1;
                let values = if lattice { lookup1_values(entries, dimensions) } else { entries * dimensions };
                if b.remaining() < values.saturating_mul(value_bits as usize) {
                    return Err(Error::Truncated);
                }
                let mut multiplicands = Vec::with_capacity(values);
                for _ in 0..values {
                    multiplicands.push(b.read(value_bits).ok_or(Error::Truncated)? as u16);
                }
                Lookup::Vq { lattice, minimum, delta, sequence, values, multiplicands }
            }
            _ => return Err(Error::Corrupt("a codebook lookup type other than 0, 1 and 2")),
        };
        let mut book = Codebook { dimensions, entries, nodes: Vec::new(), fast: Vec::new(), single: None, lookup, cache: Vec::new() };
        book.build_tree(&lengths)?;
        if let Lookup::Vq { .. } = book.lookup {
            let size = entries * dimensions;
            if size <= 65_536 && size <= *cache_budget {
                *cache_budget -= size;
                let mut cache = vec![0f32; size];
                for (e, v) in cache.chunks_exact_mut(dimensions.max(1)).enumerate() {
                    book.vector_into(e as u32, v);
                }
                book.cache = cache;
            }
        }
        Ok(book)
    }

    /// The codewords and the tree from the lengths (0: entry not used).
    fn build_tree(&mut self, lengths: &[u8]) -> Result<(), Error> {
        let used = lengths.iter().filter(|&&l| l > 0).count();
        if used == 0 {
            return Ok(());
        }
        if used == 1 {
            let (e, &l) = lengths.iter().enumerate().find(|(_, &l)| l > 0).unwrap_or((0, &1));
            self.single = Some((e as u32, u32::from(l)));
            return Ok(());
        }
        let codes = assign_codewords(lengths)?;
        // A complete code of `used` leaves has `used - 1` inner nodes.
        let mut nodes: Vec<[u32; 2]> = Vec::with_capacity(used - 1);
        nodes.push([0, 0]);
        for (entry, (&len, &code)) in lengths.iter().zip(codes.iter()).enumerate() {
            if len == 0 {
                continue;
            }
            let len = u32::from(len);
            let mut node = 0usize;
            for depth in (0..len).rev() {
                let bit = ((code >> depth) & 1) as usize;
                if depth == 0 {
                    if nodes[node][bit] != 0 {
                        return Err(Error::Corrupt("codeword lengths that do not make a code"));
                    }
                    nodes[node][bit] = LEAF | entry as u32;
                } else {
                    let child = nodes[node][bit];
                    if child & LEAF != 0 {
                        return Err(Error::Corrupt("codeword lengths that do not make a code"));
                    }
                    if child == 0 {
                        let next = nodes.len() as u32;
                        nodes.push([0, 0]);
                        nodes[node][bit] = next;
                        node = next as usize;
                    } else {
                        node = child as usize;
                    }
                }
            }
        }
        // The table of the first FAST_BITS bits: the first bit read is
        // the index's lowest.
        let mut fast = vec![Fast { value: 0, len: DEAD }; 1 << FAST_BITS];
        for (v, f) in fast.iter_mut().enumerate() {
            let mut node = 0usize;
            for depth in 0..FAST_BITS {
                let child = nodes[node][(v >> depth) & 1];
                if child == 0 {
                    break;
                }
                if child & LEAF != 0 {
                    *f = Fast { value: child & !LEAF, len: depth as u8 + 1 };
                    break;
                }
                node = child as usize;
                if depth + 1 == FAST_BITS {
                    *f = Fast { value: node as u32, len: 0 };
                }
            }
        }
        self.nodes = nodes;
        self.fast = fast;
        Ok(())
    }

    /// Reads an entry's number (scalar context). None: the packet ended
    /// (or the book has no entries), and the reader is at its end.
    pub fn decode(&self, b: &mut Bits) -> Option<u32> {
        if let Some((entry, len)) = self.single {
            b.read(len)?;
            return Some(entry);
        }
        if self.nodes.is_empty() {
            // No entry in use: libvorbis fails the read without taking
            // any bits.
            return None;
        }
        let (v, have) = b.peek(FAST_BITS);
        let f = self.fast[v as usize];
        if f.len == DEAD {
            b.end();
            return None;
        }
        if f.len > 0 {
            if u32::from(f.len) > have {
                b.end();
                return None;
            }
            b.skip(u32::from(f.len));
            return Some(f.value);
        }
        if have < FAST_BITS {
            b.end();
            return None;
        }
        b.skip(FAST_BITS);
        let mut node = f.value as usize;
        loop {
            let bit = b.read(1)? as usize;
            let child = self.nodes[node][bit];
            if child == 0 {
                b.end();
                return None;
            }
            if child & LEAF != 0 {
                return Some(child & !LEAF);
            }
            node = child as usize;
        }
    }

    /// No entry of the book is in use: it cannot be read from.
    pub fn is_empty(&self) -> bool {
        self.single.is_none() && self.nodes.is_empty()
    }

    /// The book maps entries to vectors (it may be used in VQ context).
    pub fn has_vectors(&self) -> bool {
        matches!(self.lookup, Lookup::Vq { .. })
    }

    /// Reads an entry and gives its vector (`dimensions` floats). None:
    /// the packet ended.
    pub fn decode_vector<'s>(&'s self, b: &mut Bits, scratch: &'s mut [f32]) -> Option<&'s [f32]> {
        let entry = self.decode(b)?;
        let d = self.dimensions;
        if !self.cache.is_empty() {
            let at = entry as usize * d;
            return self.cache.get(at..at + d);
        }
        let v = scratch.get_mut(..d)?;
        self.vector_into(entry, v);
        Some(v)
    }

    /// Entry `entry`'s vector (section 3.2.1, "VQ lookup table vector
    /// representation"), in single precision as libvorbis computes it.
    fn vector_into(&self, entry: u32, out: &mut [f32]) {
        let Lookup::Vq { lattice, minimum, delta, sequence, values, ref multiplicands } = self.lookup else {
            out.fill(0.0);
            return;
        };
        let mut last = 0f32;
        if lattice {
            let mut divisor = 1u64;
            for v in out.iter_mut() {
                let offset = ((u64::from(entry) / divisor) % values.max(1) as u64) as usize;
                let m = multiplicands.get(offset).copied().unwrap_or(0);
                let x = f32::from(m) * delta + minimum + last;
                *v = x;
                if sequence {
                    last = x;
                }
                divisor = divisor.saturating_mul(values as u64);
            }
        } else {
            let base = entry as usize * self.dimensions;
            for (i, v) in out.iter_mut().enumerate() {
                let m = multiplicands.get(base + i).copied().unwrap_or(0);
                let x = f32::from(m) * delta + minimum + last;
                *v = x;
                if sequence {
                    last = x;
                }
            }
        }
    }
}

/// The implied codewords (section 3.2.1) of `lengths` (0: unused; at
/// least two used), each in its length's low bits.
///
/// The free parts of the code tree are kept as one free node per depth
/// at most: `free[d]` is the code of a free subtree whose root is at
/// depth `d`. That holds from the start (only the root, at depth 0, is
/// free) and stays true: the free subtrees, from left to right, are of
/// strictly decreasing depth. An entry of length L takes the leftmost
/// code of length L, which is the leftmost code under the leftmost free
/// subtree of depth at most L - the deepest one not deeper than L, since
/// deeper means further left. Taking the leftmost leaf under the subtree
/// at depth d frees the right-hand sibling of each node on the way down,
/// at depths d+1 to L, which lie (deepest first) between the free
/// subtrees on the left (deeper than L, else one of them would have been
/// taken) and those on the right (shallower than d): the order holds.
fn assign_codewords(lengths: &[u8]) -> Result<Vec<u32>, Error> {
    let mut free: [Option<u64>; 33] = [None; 33];
    free[0] = Some(0);
    let mut codes = vec![0u32; lengths.len()];
    for (i, &len) in lengths.iter().enumerate() {
        if len == 0 {
            continue;
        }
        let len = usize::from(len);
        let Some(d) = (0..=len).rev().find(|&d| free[d].is_some()) else {
            return Err(Error::Corrupt("codeword lengths that need more codewords than there are"));
        };
        let code = free[d].take().unwrap_or(0);
        for k in d + 1..=len {
            free[k] = Some((code << (k - d)) | 1);
        }
        codes[i] = (code << (len - d)) as u32;
    }
    if free.iter().any(|f| f.is_some()) {
        return Err(Error::Corrupt("codeword lengths that leave codewords unused"));
    }
    Ok(codes)
}

/// The largest r with r^dimensions <= entries (the specification's
/// `lookup1_values`, section 9.2.3).
pub fn lookup1_values(entries: usize, dimensions: usize) -> usize {
    let fits = |r: usize| -> bool {
        let mut acc = 1usize;
        for _ in 0..dimensions {
            acc = match acc.checked_mul(r) {
                Some(a) if a <= entries => a,
                _ => return false,
            };
            if acc == 0 || r == 1 {
                break;
            }
        }
        true
    };
    // fits() is true for 0 and 1 and falls from true to false once.
    let (mut lo, mut hi) = (0usize, entries.max(1));
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// A float as codebooks store it (section 9.2.2): a 21-bit mantissa, a
/// sign, and a 10-bit exponent biased by 788.
pub fn float32_unpack(x: u32) -> f32 {
    let mantissa = (x & 0x1f_ffff) as f64;
    let exponent = ((x & 0x7fe0_0000) >> 21) as i32 - 788;
    let m = if x & 0x8000_0000 != 0 { -mantissa } else { mantissa };
    // m * 2^exponent: exponent is in [-788, 235]; in two steps so that
    // neither factor leaves the range of f64.
    let half = exponent / 2;
    let p = |e: i32| f64::from_bits(((e + 1023) as u64) << 52);
    (m * p(half) * p(exponent - half)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_specification_s_example_codewords() {
        // Section 3.2.1's example.
        let lengths = [2u8, 4, 4, 4, 4, 2, 3, 3];
        let codes = assign_codewords(&lengths).unwrap();
        assert_eq!(codes, [0b00, 0b0100, 0b0101, 0b0110, 0b0111, 0b10, 0b110, 0b111]);
        assert!(assign_codewords(&[1, 1, 1]).is_err());
        assert!(assign_codewords(&[1, 2]).is_err());
        assert!(assign_codewords(&[1, 0, 2, 2]).is_ok());
    }

    #[test]
    fn lookup1_values_is_the_integer_root() {
        assert_eq!(lookup1_values(81, 4), 3);
        assert_eq!(lookup1_values(80, 4), 2);
        assert_eq!(lookup1_values(1, 1), 1);
        assert_eq!(lookup1_values(1 << 23, 1), 1 << 23);
        assert_eq!(lookup1_values(16, 65535), 1);
        assert_eq!(lookup1_values(0, 3), 0);
    }

    #[test]
    fn float32_unpack_matches_the_definition() {
        assert_eq!(float32_unpack(0), 0.0);
        // mantissa 1, exponent 788: 1.0
        assert_eq!(float32_unpack(1 | (788 << 21)), 1.0);
        assert_eq!(float32_unpack(3 | (787 << 21) | 0x8000_0000), -1.5);
        assert!(float32_unpack(0x7fff_ffff).is_infinite());
    }
}
