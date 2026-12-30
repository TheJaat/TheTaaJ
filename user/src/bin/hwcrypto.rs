//! hwcrypto - the CPU's cryptographic instructions against the portable
//! code, on the machine itself (K181, k181-a64-1):
//!
//!   hwcrypto [SEED]
//!
//! What crypto::hw found the CPU offers (AES-NI, PCLMULQDQ, SHA-NI,
//! SHA512 on x86_64; AES, PMULL, SHA256, SHA512 on AArch64, read from
//! ID_AA64ISAR0_EL1), then each algorithm twice - forced portable, then
//! on the CPU's instructions - with the answers compared: AES's three
//! key sizes in runs of 0 to 12 blocks (the routines' four-at-a-time and
//! one-at-a-time paths) and back, AES-GCM at every length to 99 and
//! longer ones at every byte offset, SHA-256, SHA-384 and SHA-512 in
//! pieces, ChaCha20 on the vector registers (AVX2, Neon; crypto-fast-1)
//! and the AEAD on it, and HMAC, CMAC and the key wrap built on them. Known answers
//! (FIPS 197 and 180-2) too. Inputs from a SplitMix64 of SEED (random
//! if not given: said, so a failure can be run again).
//!
//! The host's crypto/tests/hardware.rs is the same comparison on the
//! host's CPU; this one runs where the kernel answers the ID register
//! and saves the vector registers.
//!
//! Prints "[hwcrypto] N checks, all passed" or "[hwcrypto] FAILED: ...".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use crypto::aes::Aes;
use crypto::gcm::AesGcm;
use crypto::hw::{features, offered, set_portable, Features};
use crypto::sha2::{Sha256, Sha512};
use crypto::Suite;
use taaj::println;

taaj::program!(main);

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

struct Checks {
    count: u32,
    failed: Option<&'static str>,
}

impl Checks {
    fn check(&mut self, held: bool, what: &'static str) {
        self.count += 1;
        if !held && self.failed.is_none() {
            self.failed = Some(what);
        }
    }

    /// `f` forced portable, then on the CPU's instructions where `has`
    /// says the CPU has them; the answers compared. False where it has
    /// none (only the portable code ran).
    fn both<T: PartialEq>(&mut self, what: &'static str, has: fn(Features) -> bool, mut f: impl FnMut(&mut Checks) -> T) -> bool {
        set_portable(true);
        self.check(!has(features()), "the knob did not force the portable code");
        let portable = f(self);
        set_portable(false);
        if !has(offered()) {
            return false;
        }
        self.check(has(features()), "the knob did not give the CPU's instructions back");
        let hardware = f(self);
        self.check(portable == hardware, what);
        true
    }
}

fn hex(text: &str) -> Vec<u8> {
    let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    text.as_bytes().chunks(2).map(|pair| digit(pair[0]) << 4 | digit(pair[1])).collect()
}

fn main() -> i64 {
    let line = taaj::command_line();
    let seed = match line.arguments.first() {
        Some(word) => match word.parse::<u64>() {
            Ok(seed) => seed,
            Err(_) => {
                taaj::eprintln!("usage: hwcrypto [SEED]");
                return 2;
            }
        },
        None => {
            let mut bytes = [0u8; 8];
            let _ = taaj::random(&mut bytes);
            u64::from_le_bytes(bytes)
        }
    };
    let offered = offered();
    println!(
        "[hwcrypto] the CPU offers: AES {}, carry-less multiply {}, SHA-256 {}, SHA-512 {} - {} (seed {seed})",
        offered.aes, offered.clmul, offered.sha256, offered.sha512, offered.describe()
    );
    let mut checks = Checks { count: 0, failed: None };
    let mut r = Random(seed);
    let mut ran = Vec::new();

    // Known answers, on whatever runs: FIPS 197 C.1, C.3 and 180-2's "abc".
    for portable in [true, false] {
        set_portable(portable);
        let aes = Aes::new(&hex("000102030405060708090a0b0c0d0e0f")).expect("a key");
        let mut block: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().expect("16");
        aes.encrypt(&mut block);
        checks.check(block[..] == hex("69c4e0d86a7b0430d8cdb78070b4c55a")[..], "AES-128's known answer");
        aes.decrypt(&mut block);
        checks.check(block[..] == hex("00112233445566778899aabbccddeeff")[..], "AES-128's known answer back");
        let aes = Aes::new(&hex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f")).expect("a key");
        let mut blocks = [<[u8; 16]>::try_from(hex("00112233445566778899aabbccddeeff")).expect("16"); 5];
        aes.encrypt_blocks(&mut blocks);
        checks.check(blocks.iter().all(|b| b[..] == hex("8ea2b7ca516745bfeafc49904b496089")[..]), "AES-256's known answer, five blocks");
        checks.check(crypto::sha2::sha256(b"abc")[..] == hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")[..], "SHA-256's known answer");
        checks.check(
            crypto::sha2::sha512(b"abc")[..]
                == hex("ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f")[..],
            "SHA-512's known answer",
        );
    }
    set_portable(false);

    for _ in 0..200 {
        let size = [16, 24, 32][r.below(3)];
        let key = r.bytes(size);
        let count = r.below(13);
        let blocks: Vec<[u8; 16]> = (0..count).map(|_| r.bytes(16).try_into().expect("16")).collect();
        let used = checks.both("AES: the CPU's answer differs", |f| f.aes, |checks| {
            let aes = Aes::new(&key).expect("a key");
            let mut many = blocks.clone();
            aes.encrypt_blocks(&mut many);
            let mut one_by_one = blocks.clone();
            for block in &mut one_by_one {
                aes.encrypt(block);
            }
            checks.check(many == one_by_one, "AES: blocks together and one by one differ");
            let mut back = many.clone();
            for block in &mut back {
                aes.decrypt(block);
            }
            checks.check(back == blocks, "AES: decrypting did not give the blocks back");
            many
        });
        ran.push(("AES", used));
    }

    for round in 0..150 {
        let size = [16, 24, 32][r.below(3)];
        let key = r.bytes(size);
        // Long nonces and AADs too: GHASH's eight-block routine over them
        // (crypto-fast-1).
        let nonce_length = match r.below(16) {
            0 => 1 + r.below(300),
            1 | 2 => 1 + r.below(40),
            _ => 12,
        };
        let nonce = r.bytes(nonce_length);
        let aad_length = if r.below(8) == 0 { r.below(600) } else { r.below(70) };
        let aad = r.bytes(aad_length);
        let length = if round < 100 { round } else { r.below(3000) };
        let offset = r.below(16);
        let buffer = r.bytes(offset + length);
        let flip = r.below(4) == 0 && length > 0;
        let at = r.below(length.max(1));
        let seal = |checks: &mut Checks| {
            let gcm = AesGcm::new(&key).expect("a key");
            let mut data = buffer.clone();
            let Ok(tag) = gcm.seal(&nonce, &aad, &mut data[offset..]) else {
                checks.check(false, "AES-GCM: could not seal");
                return (Vec::new(), [0u8; 16]);
            };
            let sealed = data[offset..].to_vec();
            if flip {
                data[offset + at] ^= 1;
                checks.check(gcm.open(&nonce, &aad, &mut data[offset..], &tag).is_err(), "AES-GCM: a changed byte was let through");
            } else {
                let opened = gcm.open(&nonce, &aad, &mut data[offset..], &tag).is_ok();
                checks.check(opened && data[offset..] == buffer[offset..], "AES-GCM: did not open what it sealed");
            }
            (sealed, tag)
        };
        let used = checks.both("AES-GCM: the CPU's answer differs", |f| f.aes && f.clmul, seal);
        // Where the CPU has VAES and VPCLMULQDQ, the 128-bit routines too
        // (crypto-fast-1).
        if used && offered.wide {
            crypto::hw::set_narrow(true);
            checks.check(!features().wide, "the narrow knob did not take the wide routines away");
            checks.both("AES-GCM, 128-bit routines: the CPU's answer differs", |f| f.aes && f.clmul, seal);
            crypto::hw::set_narrow(false);
        }
        ran.push(("AES-GCM", used));
    }

    // ChaCha20 on the vector registers (crypto-fast-1: AVX2's eight
    // blocks, Neon's four) against the portable code: every length to 600
    // (whole groups, then a tail), counters that wrap at 2^32 inside a
    // group, Bernstein's 64-bit counter across its low half's wrap, and
    // ChaCha20-Poly1305 with its tag.
    for round in 0..250 {
        let key: [u8; 32] = r.bytes(32).try_into().expect("32 bytes");
        let nonce: [u8; 12] = r.bytes(12).try_into().expect("12 bytes");
        let counter = match round % 3 {
            0 => r.next() as u32,
            1 => u32::MAX - r.below(9) as u32,
            _ => 1,
        };
        let length = if round < 200 { round * 3 } else { r.below(4000) };
        let offset = r.below(16);
        let buffer = r.bytes(offset + length);
        let wide_counter = (r.next() << 32) | u64::from(u32::MAX - r.below(20) as u32);
        let used = checks.both("ChaCha20: the CPU's answer differs", |f| f.chacha, |checks| {
            let mut data = buffer.clone();
            crypto::chacha20::xor(&key, &nonce, counter, &mut data[offset..]);
            let mut djb = buffer.clone();
            let short: [u8; 8] = nonce[..8].try_into().expect("8 bytes");
            crypto::Ours::chacha20_djb_xor(&key, &short, wide_counter, &mut djb[offset..]);
            let mut sealed = buffer[offset..].to_vec();
            let tag = crypto::Ours::chacha20poly1305_seal(&key, &nonce, &nonce[..length % 12], &mut sealed);
            let mut opened = sealed.clone();
            let ok = crypto::Ours::chacha20poly1305_open(&key, &nonce, &nonce[..length % 12], &mut opened, &tag).is_ok();
            checks.check(ok && opened[..] == buffer[offset..], "ChaCha20-Poly1305: did not open what it sealed");
            (data, djb, sealed, tag)
        });
        ran.push(("ChaCha20", used));
    }

    // Poly1305 four blocks at a time on AVX2 (crypto-fast-2) against the
    // portable code: long messages in pieces (runs that start after a
    // part block), and the extremes - key and message bytes all 0xff.
    for round in 0..150 {
        let (key, message): ([u8; 32], alloc::vec::Vec<u8>) = if round < 10 {
            ([0xff; 32], alloc::vec![0xff; 256 + 97 * round])
        } else {
            let length = r.below(6000);
            (r.bytes(32).try_into().expect("32 bytes"), r.bytes(length))
        };
        let cut = r.below(message.len().max(1));
        let used = checks.both("Poly1305: the CPU's answer differs", |f| f.chacha && cfg!(target_arch = "x86_64"), |_| {
            let mut mac = crypto::poly1305::Poly1305::new(&key);
            mac.update(&message[..cut]);
            mac.update(&message[cut..]);
            mac.finish()
        });
        ran.push(("Poly1305", used));
    }

    // X25519 on four 64-bit words (MULX, ADX; crypto-fast-2) against the
    // portable 51-bit limbs: random scalars on random points, and on the
    // edge points (0, 1, p - 1, p, p + 1, 2^255 - 1, the top bit set, and
    // two points of small order, which give 0).
    let edges: [[u8; 32]; 9] = {
        let mut p = [0xff; 32];
        p[0] = 0xed;
        p[31] = 0x7f;
        let mut below = p;
        below[0] = 0xec;
        let mut top = [0u8; 32];
        top[31] = 0x80;
        let mut one = [0u8; 32];
        one[0] = 1;
        let mut all = [0xff; 32];
        all[31] = 0x7f;
        let mut above = p;
        above[0] = 0xee;
        let small = |words: [u64; 4]| {
            let mut out = [0u8; 32];
            for (i, word) in words.iter().enumerate() {
                out[8 * i..8 * i + 8].copy_from_slice(&word.to_le_bytes());
            }
            out
        };
        [
            [0; 32],
            one,
            below,
            p,
            above,
            all,
            top,
            small([0xb8495f16056286e0, 0x00b1d0b1fd0ee05f, 0x15aeb5c7cdd3f3d3, 0x57119fd0dd4e3e75]),
            small([0x1fd59a6b1baf44c7, 0xb179be1a8a29e7e1, 0x9b41440bd832d7ea, 0x00c4fe6c829ec66b]),
        ]
    };
    for round in 0..120 {
        let scalar: [u8; 32] = r.bytes(32).try_into().expect("32 bytes");
        let point: [u8; 32] = if round < 18 { edges[round % 9] } else { r.bytes(32).try_into().expect("32 bytes") };
        let used = checks.both("X25519: the CPU's answer differs", |f| f.mulx, |_| crypto::x25519::x25519(&scalar, &point));
        ran.push(("X25519", used));
    }

    for round in 0..200 {
        let length = if round < 150 { round * 3 } else { r.below(6000) };
        let offset = r.below(16);
        let buffer = r.bytes(offset + length);
        let message = &buffer[offset..];
        let mut cuts: Vec<usize> = (0..r.below(4)).map(|_| r.below(length + 1)).collect();
        cuts.sort_unstable();
        let pieces = |message: &[u8], update: &mut dyn FnMut(&[u8])| {
            let mut last = 0;
            for &cut in &cuts {
                update(&message[last..cut]);
                last = cut;
            }
            update(&message[last..]);
        };
        let used = checks.both("SHA-256: the CPU's answer differs", |f| f.sha256, |checks| {
            let mut hash = Sha256::new();
            pieces(message, &mut |piece| hash.update(piece));
            let whole = crypto::sha2::sha256(message);
            checks.check(hash.finish() == whole, "SHA-256: in pieces and whole differ");
            whole
        });
        ran.push(("SHA-256", used));
        let used = checks.both("SHA-512: the CPU's answer differs", |f| f.sha512, |checks| {
            let mut hash = Sha512::new();
            pieces(message, &mut |piece| hash.update(piece));
            let whole = crypto::sha2::sha512(message);
            checks.check(hash.finish() == whole, "SHA-512: in pieces and whole differ");
            (whole, crypto::sha2::sha384(message))
        });
        ran.push(("SHA-512", used));
    }

    for _ in 0..30 {
        let key = r.bytes(16);
        let data_length = r.below(300);
        let data = r.bytes(data_length);
        let kek = r.bytes(16);
        let wrapped_length = 8 * (2 + r.below(4));
        let wrapped_key = r.bytes(wrapped_length);
        let used = checks.both("CMAC, the key wrap, HMAC: the CPU's answer differs", |f| f.aes && f.sha256, |checks| {
            let cmac = crypto::cmac::cmac(&Aes::new(&key).expect("a key"), &data);
            let kek = Aes::new(&kek).expect("a key");
            let mut wrapped = vec![0u8; wrapped_key.len() + 8];
            let mut unwrapped = vec![0u8; wrapped_key.len()];
            let round_trip = crypto::keywrap::wrap(&kek, &wrapped_key, &mut wrapped).is_ok()
                && crypto::keywrap::unwrap(&kek, &wrapped, &mut unwrapped).is_ok();
            checks.check(round_trip && unwrapped == wrapped_key, "the key wrap did not give the key back");
            (cmac, wrapped, crypto::hmac::hmac_sha256(&key, &data), crypto::hmac::hmac_sha512(&key, &data))
        });
        ran.push(("CMAC, the key wrap, HMAC", used));
    }

    println!("[hwcrypto] ChaCha20 on: {}", offered.chacha_engine());
    println!("[hwcrypto] X25519 on: {}", offered.x25519_engine());
    println!("[hwcrypto] AES-GCM on: {}", offered.gcm_engine());
    for name in ["AES", "AES-GCM", "ChaCha20", "Poly1305", "X25519", "SHA-256", "SHA-512", "CMAC, the key wrap, HMAC"] {
        let (cases, used) = ran.iter().filter(|(n, _)| *n == name).fold((0, 0), |(c, u), (_, used)| (c + 1, u + usize::from(*used)));
        if used == 0 {
            println!("[hwcrypto] {name}: {cases} cases, the portable code only (not on this CPU)");
        } else {
            println!("[hwcrypto] {name}: {cases} cases, the CPU's instructions and the portable code agree");
        }
    }
    match checks.failed {
        None => {
            println!("[hwcrypto] {} checks, all passed", checks.count);
            0
        }
        Some(what) => {
            println!("[hwcrypto] FAILED: {what} (seed {seed})");
            1
        }
    }
}
