//! Residues (specification section 8): the fine structure of the
//! spectrum, which the floor's curve is multiplied by.
//!
//! A residue covers [begin, end) of a channel's half block, cut into
//! partitions; each partition has a class, coded several to a "class
//! word" with the class book, and each class names up to 8 books, one a
//! pass, whose vectors are added into the partition: type 0 spreads a
//! vector's values across the partition (interleaved), type 1 lays them
//! side by side, and type 2 is type 1 over all the channels of a submap
//! interleaved into one vector (the usual for coupled stereo).
//!
//! Running out of packet stops the residue where it is: what was read
//! stays, the rest is zero (section 8.6.2, and libvorbis). A class word
//! larger than its classes can code stops it too, as in libvorbis.

use alloc::vec::Vec;

use crate::bits::Bits;
use crate::codebook::Codebook;
use crate::setup::Residue;

/// Scratch kept between packets, so decoding allocates only once.
#[derive(Default)]
pub struct Scratch {
    classes: Vec<u8>,
    interleaved: Vec<f32>,
    vector: Vec<f32>,
    entries: Vec<u32>,
}

/// Decodes residue `r` for the channels `channels` of a submap into
/// `out`, which holds every channel's `n` values one after another
/// (zero on entry). `skip[c]`: channel c is not decoded (its floor is
/// unused and no coupling needs it).
pub fn decode(r: &Residue, books: &[Codebook], b: &mut Bits, out: &mut [f32], n: usize, channels: &[usize], skip: &[bool], s: &mut Scratch) {
    if r.kind == 2 {
        if channels.iter().all(|&c| skip[c]) {
            return;
        }
        let ch = channels.len();
        let mut inter = core::mem::take(&mut s.interleaved);
        inter.clear();
        inter.resize(ch * n, 0.0);
        decode_vectors(r, books, b, &mut inter, ch * n, &[0], 1, s);
        for (j, &c) in channels.iter().enumerate() {
            let dest = &mut out[c * n..(c + 1) * n];
            for (i, d) in dest.iter_mut().enumerate() {
                *d = inter[i * ch + j];
            }
        }
        s.interleaved = inter;
    } else {
        let mut targets = [0usize; crate::setup::MAX_CHANNELS];
        let mut count = 0;
        for &c in channels {
            if !skip[c] {
                targets[count] = c * n;
                count += 1;
            }
        }
        if count > 0 {
            decode_vectors(r, books, b, out, n, &targets[..count], r.kind, s);
        }
    }
}

/// Residue formats 0 and 1 (section 8.6.2) on vectors of `len` values
/// starting at `targets` in `buf`.
#[allow(clippy::too_many_arguments)]
fn decode_vectors(r: &Residue, books: &[Codebook], b: &mut Bits, buf: &mut [f32], len: usize, targets: &[usize], kind: u16, s: &mut Scratch) {
    let begin = r.begin.min(len);
    let end = r.end.min(len);
    if end <= begin {
        return;
    }
    let psize = r.partition_size;
    let parts = (end - begin) / psize;
    if parts == 0 {
        return;
    }
    let classbook = &books[r.classbook];
    let per_word = classbook.dimensions;
    let classifications = r.classifications as u32;
    // Room for a whole last class word past the partitions.
    let stride = parts + per_word;
    s.classes.clear();
    s.classes.resize(targets.len() * stride, 0);
    for pass in 0..r.stages {
        let mut p = 0;
        while p < parts {
            if pass == 0 {
                for j in 0..targets.len() {
                    let Some(mut word) = classbook.decode(b) else { return };
                    if word as usize >= r.partvals {
                        return;
                    }
                    for i in (0..per_word).rev() {
                        s.classes[j * stride + p + i] = (word % classifications) as u8;
                        word /= classifications;
                    }
                }
            }
            let mut k = 0;
            while k < per_word && p < parts {
                for (j, &target) in targets.iter().enumerate() {
                    let class = s.classes[j * stride + p] as usize;
                    let Some(book) = r.books[class][pass] else { continue };
                    let book = &books[book];
                    let start = target + begin + p * psize;
                    let part = &mut buf[start..start + psize];
                    let ok = if kind == 0 { partition0(book, b, part, s) } else { partition1(book, b, part, s) };
                    if !ok {
                        return;
                    }
                }
                k += 1;
                p += 1;
            }
        }
    }
}

/// A partition of format 0: `dimensions` interleaved runs of
/// psize / dimensions values. As libvorbis, all of a partition's vectors
/// are read before any is added: a partition the packet cuts adds
/// nothing.
fn partition0(book: &Codebook, b: &mut Bits, part: &mut [f32], s: &mut Scratch) -> bool {
    if book.is_empty() {
        return true;
    }
    let d = book.dimensions;
    if s.vector.len() < d {
        s.vector.resize(d, 0.0);
    }
    let step = part.len() / d;
    s.entries.clear();
    for _ in 0..step {
        let Some(v) = book.decode_vector(b, &mut s.vector) else { return false };
        // Keep the vectors themselves: flatten them into `entries` as
        // bits of floats, `d` a vector.
        s.entries.extend(v.iter().map(|x| x.to_bits()));
    }
    for j in 0..step {
        for i in 0..d {
            if let Some(slot) = part.get_mut(i * step + j) {
                *slot += f32::from_bits(s.entries[j * d + i]);
            }
        }
    }
    true
}

/// A partition of format 1: vectors one after another; the last may be
/// cut at the partition's end.
fn partition1(book: &Codebook, b: &mut Bits, part: &mut [f32], s: &mut Scratch) -> bool {
    if book.is_empty() {
        return true;
    }
    if s.vector.len() < book.dimensions {
        s.vector.resize(book.dimensions, 0.0);
    }
    let mut i = 0;
    while i < part.len() {
        let Some(v) = book.decode_vector(b, &mut s.vector) else { return false };
        for &x in v {
            if i >= part.len() {
                break;
            }
            part[i] += x;
            i += 1;
        }
    }
    true
}
