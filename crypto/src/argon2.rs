//! Argon2id (RFC 9106): a password hash that costs memory, so that
//! guessing passwords on many cores at once - GPUs, chips made for it -
//! is no cheaper than on one. It fills `memory` KiB with blocks of 1 KiB,
//! each made from the one before and one chosen from those already
//! made, `passes` times over, in `lanes` that can be filled side by
//! side; the tag is a hash of the last blocks.
//!
//! "id": the first half of the first pass chooses its blocks by a
//! counter (as Argon2i, so the choice tells nothing about the password
//! to someone watching the cache), the rest by the data (as Argon2d,
//! harder for special hardware). The RFC recommends it.
//!
//! The memory is a `Vec`: this module is the crate's one use of `alloc`.

use alloc::vec::Vec;

use crate::blake2::Blake2b;
use crate::Error;

/// A block: 1 KiB, as 128 words.
type Block = [u64; 128];

const VERSION: u32 = 0x13;
/// Argon2id's number among the three.
const TYPE_ID: u32 = 2;
/// Slices of a pass: lanes meet at each slice's end.
const SLICES: usize = 4;

/// How much work: `passes` (at least 1), `memory` in KiB (at least 8
/// per lane), `lanes` (1 to 2^24 - 1).
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub passes: u32,
    pub memory: u32,
    pub lanes: u32,
}

/// H' (the RFC's 3.3): a hash of any length, from BLAKE2b's up to 64.
fn long_hash(out: &mut [u8], pieces: &[&[u8]]) {
    let length = (out.len() as u32).to_le_bytes();
    if out.len() <= 64 {
        let mut hash = Blake2b::new(out.len(), &[]).expect("1 to 64 bytes");
        hash.update(&length);
        for piece in pieces {
            hash.update(piece);
        }
        hash.finish_into(out);
        return;
    }
    // Longer: 32 bytes from each of a chain of 64-byte hashes, and the
    // last one whole.
    let mut v = [0u8; 64];
    let mut hash = Blake2b::new(64, &[]).expect("64 bytes");
    hash.update(&length);
    for piece in pieces {
        hash.update(piece);
    }
    hash.finish_into(&mut v);
    let mut at = 0;
    while out.len() - at > 64 {
        out[at..at + 32].copy_from_slice(&v[..32]);
        at += 32;
        let previous = v;
        let mut next = Blake2b::new(64.min(out.len() - at), &[]).expect("1 to 64 bytes");
        next.update(&previous);
        v = [0u8; 64];
        let rest = 64.min(out.len() - at);
        next.finish_into(&mut v[..rest]);
    }
    let rest = out.len() - at;
    out[at..].copy_from_slice(&v[..rest]);
}

/// BLAKE2b's G, with a multiplication added: BlaMka.
fn gb(v: &mut Block, a: usize, b: usize, c: usize, d: usize) {
    let mul = |x: u64, y: u64| 2u64.wrapping_mul(x & 0xffff_ffff).wrapping_mul(y & 0xffff_ffff);
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(mul(v[a], v[b]));
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = v[c].wrapping_add(v[d]).wrapping_add(mul(v[c], v[d]));
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = v[a].wrapping_add(v[b]).wrapping_add(mul(v[a], v[b]));
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = v[c].wrapping_add(v[d]).wrapping_add(mul(v[c], v[d]));
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

/// The permutation P on the 16 words at `at`.
fn permute(v: &mut Block, at: [usize; 16]) {
    gb(v, at[0], at[4], at[8], at[12]);
    gb(v, at[1], at[5], at[9], at[13]);
    gb(v, at[2], at[6], at[10], at[14]);
    gb(v, at[3], at[7], at[11], at[15]);
    gb(v, at[0], at[5], at[10], at[15]);
    gb(v, at[1], at[6], at[11], at[12]);
    gb(v, at[2], at[7], at[8], at[13]);
    gb(v, at[3], at[4], at[9], at[14]);
}

/// The compression G(x, y): R = x ^ y, P on each row of 16 words then
/// on each column (two words wide), xored with R. With `into`'s old
/// value xored in too, as passes after the first do.
fn compress(x: &Block, y: &Block, into: &mut Block, xor_old: bool) {
    let mut r = [0u64; 128];
    for i in 0..128 {
        r[i] = x[i] ^ y[i];
    }
    let mut z = r;
    for row in 0..8 {
        permute(&mut z, core::array::from_fn(|i| 16 * row + i));
    }
    for column in 0..8 {
        permute(&mut z, core::array::from_fn(|i| 2 * column + (i % 2) + 16 * (i / 2)));
    }
    for i in 0..128 {
        let new = z[i] ^ r[i];
        into[i] = if xor_old { into[i] ^ new } else { new };
    }
}

fn block_from_bytes(bytes: &[u8; 1024]) -> Block {
    core::array::from_fn(|i| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("eight bytes")))
}

/// Argon2id: a tag of `out.len()` bytes (at least 4) for `password`,
/// with `salt` (at least 8 bytes), and the optional `secret` (a key the
/// server keeps apart, a "pepper") and associated data `ad`.
pub fn argon2id(params: Params, password: &[u8], salt: &[u8], secret: &[u8], ad: &[u8], out: &mut [u8]) -> Result<(), Error> {
    let Params { passes, memory, lanes } = params;
    if passes == 0 || lanes == 0 || lanes >= 1 << 24 || memory < 8 * lanes || out.len() < 4 || salt.len() < 8 {
        return Err(Error::Parameters);
    }
    let lanes_n = lanes as usize;
    // The memory, rounded down to 4 slices in each lane.
    let segment = memory as usize / (SLICES * lanes_n);
    let lane_length = segment * SLICES;
    let blocks = lane_length * lanes_n;

    let mut h0 = [0u8; 72];
    let le = |n: usize| (n as u32).to_le_bytes();
    let mut first = Blake2b::new(64, &[]).expect("64 bytes");
    for piece in [lanes.to_le_bytes(), (out.len() as u32).to_le_bytes(), memory.to_le_bytes(), passes.to_le_bytes(), VERSION.to_le_bytes(), TYPE_ID.to_le_bytes()] {
        first.update(&piece);
    }
    for piece in [password, salt, secret, ad] {
        first.update(&le(piece.len()));
        first.update(piece);
    }
    first.finish_into(&mut h0[..64]);

    // Taken, not assumed: a program short of memory (the file service
    // at a log-in, k109-repair-1) is told so, and does not abort.
    let mut memory_blocks: Vec<Block> = Vec::new();
    memory_blocks.try_reserve_exact(blocks).map_err(|_| Error::Memory)?;
    memory_blocks.resize(blocks, [0u64; 128]);
    let mut bytes = [0u8; 1024];
    for lane in 0..lanes_n {
        for column in 0..2 {
            h0[64..68].copy_from_slice(&le(column));
            h0[68..72].copy_from_slice(&le(lane));
            long_hash(&mut bytes, &[&h0]);
            memory_blocks[lane * lane_length + column] = block_from_bytes(&bytes);
        }
    }

    let zero: Block = [0; 128];
    for pass in 0..passes as usize {
        for slice in 0..SLICES {
            for lane in 0..lanes_n {
                let independent = pass == 0 && slice < SLICES / 2;
                let mut input: Block = [0; 128];
                let mut addresses: Block = [0; 128];
                if independent {
                    input[..6].copy_from_slice(&[pass as u64, lane as u64, slice as u64, blocks as u64, u64::from(passes), u64::from(TYPE_ID)]);
                }
                let next_addresses = |input: &mut Block, addresses: &mut Block| {
                    input[6] += 1;
                    let mut once = [0u64; 128];
                    compress(&zero, input, &mut once, false);
                    compress(&zero, &once, addresses, false);
                };
                let start = if pass == 0 && slice == 0 {
                    if independent {
                        next_addresses(&mut input, &mut addresses);
                    }
                    2
                } else {
                    0
                };
                for index in start..segment {
                    let current = lane * lane_length + slice * segment + index;
                    let previous = if current % lane_length == 0 { current + lane_length - 1 } else { current - 1 };
                    let random = if independent {
                        if index % 128 == 0 {
                            next_addresses(&mut input, &mut addresses);
                        }
                        addresses[index % 128]
                    } else {
                        memory_blocks[previous][0]
                    };
                    let reference_lane = if pass == 0 && slice == 0 { lane } else { ((random >> 32) % u64::from(lanes)) as usize };
                    let same_lane = reference_lane == lane;
                    // How many blocks may be referred to (the RFC's 3.4.1.2).
                    let area = if pass == 0 {
                        if slice == 0 {
                            index - 1
                        } else if same_lane {
                            slice * segment + index - 1
                        } else {
                            slice * segment - usize::from(index == 0)
                        }
                    } else if same_lane {
                        lane_length - segment + index - 1
                    } else {
                        lane_length - segment - usize::from(index == 0)
                    };
                    let x = (random & 0xffff_ffff) as u128;
                    let y = (x * x) >> 32;
                    let z = (area as u128 * y) >> 32;
                    let relative = area - 1 - z as usize;
                    let start_at = if pass == 0 || slice == SLICES - 1 { 0 } else { (slice + 1) * segment };
                    let reference = reference_lane * lane_length + (start_at + relative) % lane_length;
                    let (prev_block, ref_block) = (memory_blocks[previous], memory_blocks[reference]);
                    compress(&prev_block, &ref_block, &mut memory_blocks[current], pass > 0);
                }
            }
        }
    }

    // The last block of each lane, xored, hashed to the tag.
    let mut last = memory_blocks[lane_length - 1];
    for lane in 1..lanes_n {
        for (word, other) in last.iter_mut().zip(memory_blocks[lane * lane_length + lane_length - 1]) {
            *word ^= other;
        }
    }
    for (chunk, word) in bytes.chunks_exact_mut(8).zip(last) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    long_hash(out, &[&bytes]);
    crate::ct::wipe(&mut bytes);
    crate::ct::wipe(&mut h0);
    // Volatile: a plain fill before the memory is freed is a store the
    // compiler may drop, and with one lane the last block alone gives the
    // tag - a passphrase's key (K182's review).
    crate::ct::wipe_words(&mut last);
    for block in memory_blocks.iter_mut() {
        crate::ct::wipe_words(block);
    }
    Ok(())
}
