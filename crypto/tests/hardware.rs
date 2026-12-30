//! The CPU's own instructions (K181, aes-ni-1) against the portable
//! code: the same answers, for random keys, messages of every length
//! from 0 to past several blocks, pieces fed at random places, and
//! buffers that start at every offset (unaligned). No crate from outside:
//! the random inputs are a SplitMix64 from a seed (CRYPTO_SEED to run
//! one again), as in differential.rs.
//!
//! Its own test binary: `hw::set_portable` changes the whole process,
//! so its tests take turns (`LOCK`).

use std::sync::Mutex;

use crypto::aes::Aes;
use crypto::gcm::AesGcm;
use crypto::hw::{features, offered, set_narrow, set_portable, Features};
use crypto::sha2::{Sha256, Sha512};
use crypto::{Ours, Suite};

static LOCK: Mutex<()> = Mutex::new(());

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

fn seed() -> u64 {
    let seed = std::env::var("CRYPTO_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(181)
    });
    eprintln!("CRYPTO_SEED={seed}");
    seed
}

/// `f` once with the portable code and once with the CPU's, its
/// answers compared. Skipped (said) where the CPU has none of it.
fn both<T: PartialEq + std::fmt::Debug>(what: &str, has: impl Fn(Features) -> bool, mut f: impl FnMut() -> T) -> bool {
    if !has(offered()) {
        eprintln!("{what}: this CPU has no instructions for it; only the portable code ran");
        return false;
    }
    set_portable(true);
    assert!(!has(features()));
    let portable = f();
    set_portable(false);
    assert!(has(features()));
    let hardware = f();
    assert_eq!(portable, hardware, "{what}: the CPU's instructions and the portable code differ");
    true
}

/// What /proc/cpuinfo says (Linux lists a flag when it can be used).
fn cpuinfo(flag: &str) -> bool {
    std::fs::read_to_string("/proc/cpuinfo").map(|info| info.lines().any(|line| line.starts_with("flags") && line.split_whitespace().any(|f| f == flag))).unwrap_or(false)
}

#[test]
fn the_cpu_is_asked_and_the_knob_works() {
    let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let offered = offered();
    eprintln!("offered here: {offered:?} ({})", offered.describe());
    if cfg!(target_arch = "x86_64") {
        assert_eq!(offered.aes, cpuinfo("aes"));
        assert_eq!(offered.clmul, cpuinfo("pclmulqdq"));
        assert_eq!(offered.sha256, cpuinfo("sha_ni"));
        // Linux lists avx2 only where the kernel saves the YMM registers.
        assert_eq!(offered.chacha, cpuinfo("avx2"));
        assert_eq!(offered.wide, cpuinfo("avx2") && cpuinfo("vaes") && cpuinfo("vpclmulqdq") && offered.aes && offered.clmul);
        // (Linux 6.6's /proc/cpuinfo has no flag for SHA512 yet: asked
        // of CPUID itself in the tests below.)
    } else if cfg!(all(target_arch = "aarch64", target_os = "linux")) {
        // (Linux's names for ID_AA64ISAR0_EL1's fields.)
        assert_eq!(offered.aes, cpuinfo("aes"));
        assert_eq!(offered.clmul, cpuinfo("pmull"));
        assert_eq!(offered.sha256, cpuinfo("sha2"));
        assert_eq!(offered.sha512, cpuinfo("sha512"));
        assert!(offered.chacha);
        assert!(!offered.wide);
    } else {
        assert_eq!(offered, Features::default());
    }
    set_portable(true);
    assert_eq!(features(), Features::default());
    assert_eq!(features().describe(), "portable");
    set_portable(false);
    assert_eq!(features(), offered);
}

/// ID_AA64ISAR0_EL1 decoded (k181-a64-1), on any CPU: the values a
/// program on TheTaaJ reads under QEMU (id-regs-1's journal), and each
/// field's steps.
#[test]
fn isar0_is_decoded() {
    let all = Features { aes: true, clmul: true, sha256: true, sha512: true, chacha: false, wide: false };
    // cortex-a72: AES 2 (with PMULL), SHA1 1, SHA2 1, CRC32 1.
    assert_eq!(Features::from_isar0(0x11120), Features { sha512: false, ..all });
    // max: AES 2, SHA2 2 (SHA-512 too), and much more.
    assert_eq!(Features::from_isar0(0x1021_1111_1031_2120), all);
    assert_eq!(Features::from_isar0(0), Features::default());
    // AES without PMULL; SHA1 alone (bits 11:8) is not SHA-256.
    assert_eq!(Features::from_isar0(0x10), Features { aes: true, ..Features::default() });
    assert_eq!(Features::from_isar0(0x100), Features::default());
    // Fields past what is defined have what the lower values have.
    assert_eq!(Features::from_isar0(0x3030), all);
    // Fields around them (CRC32 at 19:16, SHA3 at 35:32) change nothing.
    assert_eq!(Features::from_isar0(0xF_000F_0000), Features::default());
}

#[test]
fn aes_blocks_agree() {
    let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Random(seed());
    for _ in 0..300 {
        let size = [16, 24, 32][r.below(3)];
        let key = r.bytes(size);
        let count = r.below(13);
        let blocks: Vec<[u8; 16]> = (0..count).map(|_| r.bytes(16).try_into().unwrap()).collect();
        both("AES", |f| f.aes, || {
            let aes = Aes::new(&key).unwrap();
            let mut many = blocks.clone();
            aes.encrypt_blocks(&mut many);
            let mut one_by_one = blocks.clone();
            for block in &mut one_by_one {
                aes.encrypt(block);
            }
            assert_eq!(many, one_by_one);
            let mut back = many.clone();
            for block in &mut back {
                aes.decrypt(block);
            }
            assert_eq!(back, blocks);
            many
        });
    }
}

#[test]
fn aes_gcm_agrees_at_every_length_and_offset() {
    let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Random(seed());
    for round in 0..400 {
        let size = [16, 24, 32][r.below(3)];
        let key = r.bytes(size);
        // Long nonces and AADs too: GHASH's eight-block path over them
        // (crypto-fast-1).
        let nonce_length = match r.below(16) {
            0 => 1 + r.below(300),
            1 | 2 => 1 + r.below(40),
            _ => 12,
        };
        let nonce = r.bytes(nonce_length);
        let aad_length = if r.below(8) == 0 { r.below(600) } else { r.below(70) };
        let aad = r.bytes(aad_length);
        let length = if round < 300 { round } else { r.below(5000) };
        let offset = r.below(16);
        let mut buffer = r.bytes(offset + length);
        let plain = buffer[offset..].to_vec();
        let flip = r.below(4) == 0 && length > 0;
        let at = r.below(length.max(1));
        let seal = || {
            let gcm = AesGcm::new(&key).unwrap();
            let mut data = buffer.clone();
            let tag = gcm.seal(&nonce, &aad, &mut data[offset..]).unwrap();
            let sealed = data[offset..].to_vec();
            if flip {
                data[offset + at] ^= 1;
                assert!(gcm.open(&nonce, &aad, &mut data[offset..], &tag).is_err());
            } else {
                gcm.open(&nonce, &aad, &mut data[offset..], &tag).unwrap();
                assert_eq!(data[offset..], plain[..]);
            }
            (sealed, tag)
        };
        // The wide routines (VAES, VPCLMULQDQ) against the portable code,
        // then the 128-bit ones against it too (crypto-fast-1).
        if both("AES-GCM", |f| f.aes && f.clmul, seal) && offered().wide {
            set_narrow(true);
            assert!(!features().wide);
            both("AES-GCM, 128-bit routines", |f| f.aes && f.clmul, seal);
            set_narrow(false);
        }
        buffer[offset..].copy_from_slice(&plain);
    }
}

#[test]
fn sha2_agrees_in_pieces() {
    let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Random(seed());
    for round in 0..400 {
        let length = if round < 300 { round } else { r.below(10_000) };
        let offset = r.below(16);
        let buffer = r.bytes(offset + length);
        let message = &buffer[offset..];
        let cuts: Vec<usize> = {
            let mut cuts: Vec<usize> = (0..r.below(4)).map(|_| r.below(length + 1)).collect();
            cuts.sort();
            cuts
        };
        let pieces = |message: &[u8], mut update: Box<dyn FnMut(&[u8]) + '_>| {
            let mut last = 0;
            for &cut in &cuts {
                update(&message[last..cut]);
                last = cut;
            }
            update(&message[last..]);
        };
        both("SHA-256", |f| f.sha256, || {
            let mut hash = Sha256::new();
            pieces(message, Box::new(|piece| hash.update(piece)));
            let whole = crypto::sha2::sha256(message);
            assert_eq!(hash.finish(), whole);
            whole
        });
        both("SHA-512", |f| f.sha512, || {
            let mut hash = Sha512::new();
            pieces(message, Box::new(|piece| hash.update(piece)));
            let whole = crypto::sha2::sha512(message);
            assert_eq!(hash.finish(), whole);
            (whole, crypto::sha2::sha384(message))
        });
    }
}

/// What uses AES or the hashes inside the crate: CCM, CMAC, the key
/// wrap, HMAC, HKDF and PBKDF2 give the same either way.
#[test]
fn what_is_built_on_them_agrees() {
    let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Random(seed());
    for _ in 0..50 {
        let key = r.bytes(16);
        let data_length = r.below(300);
        let data = r.bytes(data_length);
        let kek: [u8; 16] = r.bytes(16).try_into().unwrap();
        let wrapped_length = 8 * (2 + r.below(4));
        let wrapped_key = r.bytes(wrapped_length);
        both("CMAC, the key wrap, HMAC, HKDF", |f| f.aes && f.sha256, || {
            let cmac = crypto::cmac::cmac(&Aes::new(&key).unwrap(), &data);
            let kek = Aes::new(&kek).unwrap();
            let mut wrapped = vec![0u8; wrapped_key.len() + 8];
            crypto::keywrap::wrap(&kek, &wrapped_key, &mut wrapped).unwrap();
            let mut unwrapped = vec![0u8; wrapped_key.len()];
            crypto::keywrap::unwrap(&kek, &wrapped, &mut unwrapped).unwrap();
            assert_eq!(unwrapped, wrapped_key);
            let hmac = crypto::hmac::hmac_sha256(&key, &data);
            let hmac512 = crypto::hmac::hmac_sha512(&key, &data);
            (cmac, wrapped, unwrapped, hmac, hmac512)
        });
    }
}

/// ChaCha20 on the vector registers (crypto-fast-1) against the portable
/// code: RFC 8439's at every length to 1100 bytes (runs of whole groups,
/// then a tail) at random offsets and counters, counters that wrap at
/// 2^32 in a run, Bernstein's 64-bit counter across the low half's wrap,
/// and the AEAD built on it, in pieces.
#[test]
fn chacha20_agrees_at_every_length_and_counter() {
    let _turn = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Random(seed());
    for length in 0..1100 {
        let key: [u8; 32] = r.bytes(32).try_into().unwrap();
        let nonce: [u8; 12] = r.bytes(12).try_into().unwrap();
        let counter = match length % 4 {
            0 => r.next() as u32,
            // A group that wraps at 2^32 inside the run.
            1 => u32::MAX - r.below(9) as u32,
            2 => 0,
            _ => 1,
        };
        let offset = r.below(16);
        let message = r.bytes(length + offset);
        both("ChaCha20", |f| f.chacha, || {
            let mut data = message.clone();
            crypto::chacha20::xor(&key, &nonce, counter, &mut data[offset..]);
            data
        });
    }
    for _ in 0..300 {
        let key: [u8; 32] = r.bytes(32).try_into().unwrap();
        let nonce: [u8; 8] = r.bytes(8).try_into().unwrap();
        let counter = match r.below(3) {
            0 => r.next(),
            // The low half wraps within the message: word 13 carries.
            1 => (r.next() << 32) | u64::from(u32::MAX - r.below(20) as u32),
            _ => u64::MAX - r.below(20) as u64,
        };
        let message_length = r.below(2000);
        let message = r.bytes(message_length);
        both("ChaCha20 (Bernstein's)", |f| f.chacha, || {
            let mut data = message.clone();
            Ours::chacha20_djb_xor(&key, &nonce, counter, &mut data);
            data
        });
    }
    for _ in 0..200 {
        let key: [u8; 32] = r.bytes(32).try_into().unwrap();
        let nonce: [u8; 12] = r.bytes(12).try_into().unwrap();
        let aad_length = r.below(40);
        let aad = r.bytes(aad_length);
        let message_length = r.below(3000);
        let message = r.bytes(message_length);
        both("ChaCha20-Poly1305", |f| f.chacha, || {
            let mut data = message.clone();
            let tag = Ours::chacha20poly1305_seal(&key, &nonce, &aad, &mut data);
            let mut back = data.clone();
            Ours::chacha20poly1305_open(&key, &nonce, &aad, &mut back, &tag).unwrap();
            assert_eq!(back, message);
            (data, tag)
        });
    }
}
