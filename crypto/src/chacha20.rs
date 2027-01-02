//! ChaCha20 (RFC 8439): a stream cipher. A 64-byte block of key stream
//! comes from the key, a 12-byte nonce and a 32-bit block counter,
//! mixed by 20 rounds of additions, rotations and xors (no tables, so
//! nothing to time); the data is xored with it. The kernel's random
//! generator is the same function (TheKernel's `chacha.rs`); this is the
//! library's own, for programs.
//!
//! Where the CPU has the vector registers for it (crate::hw:
//! AVX2, Neon), whole runs of 8 (4) blocks go through the vector routine,
//! which makes the same key stream; the rest, and every block when
//! `hw::set_portable(true)`, here a block at a time (crypto-fast-1).

const CONSTANTS: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]; // "expand 32-byte k"

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// A block's 16 input words: the constants, the key, the counter and
/// the nonce.
fn input(key: &[u8; 32], nonce: &[u8; 12], counter: u32) -> [u32; 16] {
    let mut input = [0u32; 16];
    input[..4].copy_from_slice(&CONSTANTS);
    for (word, bytes) in input[4..12].iter_mut().zip(key.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
    }
    input[12] = counter;
    for (word, bytes) in input[13..].iter_mut().zip(nonce.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
    }
    input
}

/// Xors the key stream of blocks `counter` on into the longest start of
/// `data` the vector routine takes - at most `limit` blocks - and says
/// how many blocks that was (0: none, or no routine on this CPU).
#[allow(unused_variables)]
fn vector_run(key: &[u8; 32], nonce: &[u8; 12], counter: u32, data: &mut [u8], limit: u64) -> usize {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    if crate::hw::chacha() {
        let step = crate::hw::CHACHA_BLOCKS;
        let blocks = ((data.len() / 64) as u64).min(limit) as usize / step * step;
        if blocks > 0 {
            let mut state = input(key, nonce, counter);
            crate::hw::chacha20_xor(&state, &mut data[..blocks * 64]);
            crate::ct::wipe_value(&mut state, [0; 16]);
        }
        return blocks;
    }
    0
}

/// One 64-byte block of key stream.
pub fn block(key: &[u8; 32], nonce: &[u8; 12], counter: u32) -> [u8; 64] {
    let mut out = [0u8; 64];
    block_into(key, nonce, counter, &mut out);
    out
}

/// The same, into `out`: no copy of it is returned through the stack,
/// and the working state - which holds the key - is wiped (K179).
pub fn block_into(key: &[u8; 32], nonce: &[u8; 12], counter: u32, out: &mut [u8; 64]) {
    let mut input = input(key, nonce, counter);
    let mut s = input;
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    for ((bytes, word), first) in out.chunks_exact_mut(4).zip(s).zip(input) {
        bytes.copy_from_slice(&word.wrapping_add(first).to_le_bytes());
    }
    crate::ct::wipe_value(&mut input, [0; 16]);
    crate::ct::wipe_value(&mut s, [0; 16]);
}

/// HChaCha20 (draft-irtf-cfrg-xchacha-03, 2.2; wireguard-1): a 32-byte
/// subkey from `key` and a 16-byte nonce - ChaCha20's 20 rounds over the
/// key and the nonce in words 12-15, and then words 0-3 and 12-15 of the
/// state *without* the final addition. It is how XChaCha20 makes its
/// 24-byte nonce (`chacha20poly1305::xseal`), which WireGuard's cookie
/// reply is sealed with. No new rounds: `quarter`, as the block's.
pub fn hchacha20(key: &[u8; 32], nonce: &[u8; 16]) -> [u8; 32] {
    let mut s = [0u32; 16];
    s[..4].copy_from_slice(&CONSTANTS);
    for (word, bytes) in s[4..12].iter_mut().zip(key.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
    }
    for (word, bytes) in s[12..].iter_mut().zip(nonce.chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("four bytes"));
    }
    for _ in 0..10 {
        quarter(&mut s, 0, 4, 8, 12);
        quarter(&mut s, 1, 5, 9, 13);
        quarter(&mut s, 2, 6, 10, 14);
        quarter(&mut s, 3, 7, 11, 15);
        quarter(&mut s, 0, 5, 10, 15);
        quarter(&mut s, 1, 6, 11, 12);
        quarter(&mut s, 2, 7, 8, 13);
        quarter(&mut s, 3, 4, 9, 14);
    }
    let mut out = [0u8; 32];
    for (bytes, word) in out.chunks_exact_mut(4).zip(s[..4].iter().chain(&s[12..])) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    crate::ct::wipe_value(&mut s, [0; 16]);
    out
}

/// Encrypts or decrypts `data` in place (the same thing: an xor), from
/// block `counter` on.
pub fn xor(key: &[u8; 32], nonce: &[u8; 12], counter: u32, data: &mut [u8]) {
    // The routine's counter wraps at 2^32 as this one's does.
    let done = vector_run(key, nonce, counter, data, u64::MAX);
    let (counter, data) = (counter.wrapping_add(done as u32), &mut data[done * 64..]);
    for (n, chunk) in data.chunks_mut(64).enumerate() {
        let mut stream = [0u8; 64];
        block_into(key, nonce, counter.wrapping_add(n as u32), &mut stream);
        for (byte, k) in chunk.iter_mut().zip(stream) {
            *byte ^= k;
        }
        crate::ct::wipe(&mut stream);
    }
}

/// The original ChaCha20 (Bernstein's, before RFC 8439): an 8-byte
/// nonce and a 64-bit block counter. SSH's chacha20-poly1305@openssh.com
/// (ssh-1) uses it with the packet's sequence number as the nonce. The
/// same state as RFC 8439's, but with words 12 and 13 a 64-bit counter,
/// so a block of it is RFC 8439's block with the counter's high half
/// leading the nonce - made so here, a block at a time, so the counter
/// carries from word 12 into word 13 as Bernstein's does.
pub fn xor_djb(key: &[u8; 32], nonce: &[u8; 8], counter: u64, data: &mut [u8]) {
    let mut wide = [0u8; 12];
    wide[4..].copy_from_slice(nonce);
    // The vector routine's counter does not carry into word 13: it runs
    // only up to where the low half would wrap; the rest is done here.
    wide[..4].copy_from_slice(&((counter >> 32) as u32).to_le_bytes());
    let until_wrap = (1u64 << 32) - u64::from(counter as u32);
    let done = vector_run(key, &wide, counter as u32, data, until_wrap);
    let (counter, data) = (counter.wrapping_add(done as u64), &mut data[done * 64..]);
    for (n, chunk) in data.chunks_mut(64).enumerate() {
        let at = counter.wrapping_add(n as u64);
        wide[..4].copy_from_slice(&((at >> 32) as u32).to_le_bytes());
        let mut stream = [0u8; 64];
        block_into(key, &wide, at as u32, &mut stream);
        for (byte, k) in chunk.iter_mut().zip(stream) {
            *byte ^= k;
        }
        crate::ct::wipe(&mut stream);
    }
}
