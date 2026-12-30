//! The CPU's own cryptographic instructions (K181, aes-ni-1, k181-a64-1):
//! AES-NI for AES, PCLMULQDQ for GCM's GHASH, the SHA extensions for
//! SHA-256, and the SHA512 instructions for SHA-512 - on AArch64,
//! ARMv8's AES (AESE, AESD), PMULL, SHA256 and SHA512 (ARMv8.2) - and
//! the vector registers for ChaCha20 (crypto-fast-1: AVX2, eight blocks
//! at a time; AArch64's Neon, four) - used where the CPU has them, with
//! the same answers as the portable code, which stays as it is.
//!
//! **Chosen once.** The first call that asks (`features`) reads CPUID
//! (ID_AA64ISAR0_EL1 on AArch64) and keeps the answer; `set_portable(true)` - the knob, for tests and
//! for comparing - turns every one off from then on, and `false` asks the
//! CPU again. A choice between two correct implementations of the same
//! function, so a call made while the choice changes gets one or the
//! other and the same answer.
//!
//! **Assembly, not intrinsics.** TheTaaJ's Rust programs are built for
//! targets without the vector registers (x86_64-unknown-none is
//! soft-float, its programs and the kernel alike), and rustc refuses to
//! turn SSE on for one function there ("unsupported due to LLVM backend
//! issues"). So each routine is a whole function in `global_asm!`, called
//! with the System V convention: the vector registers are the callee's to
//! use, and each routine clears the ones it used before it returns, so
//! no key or message is left in one. The kernel saves the vector
//! registers of every program on a switch (XSAVE, sched-6). AArch64's
//! are written the same way, for the same promise (an intrinsic leaves
//! the registers to the compiler): AAPCS64, v0-v7 and v16-v31 the
//! callee's, v8-v15's low halves kept (SHA-512 needs all 32, and saves
//! them); the kernel saves q0-q31 on a switch.
//!
//! **Constant time.** AES-NI does a round in one instruction, with no
//! table: the point of it (the portable AES computes its S-box for the
//! same reason, slowly). PCLMULQDQ multiplies without branches or
//! tables. The routines' only branches count blocks and rounds.
//!
//! **AArch64: what the CPU has** is ID_AA64ISAR0_EL1, read with `mrs`
//! as on Linux. At EL0 the read traps and the kernel answers it -
//! TheTaaJ's since id-regs-1 (K181's kernel half, MaK-WSL's), with each
//! field the lowest of every CPU, Linux's since 4.11. On another system
//! the portable code runs.

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The features, as bits of `CHOSEN`; `DECIDED` once the CPU was asked.
const AES: u8 = 1;
const CLMUL: u8 = 2;
const SHA256: u8 = 4;
const SHA512: u8 = 8;
const CHACHA: u8 = 16;
const WIDE: u8 = 32;
const MULX: u8 = 64;
const DECIDED: u8 = 0x80;

static CHOSEN: AtomicU8 = AtomicU8::new(0);

/// The second knob, for tests: AES-GCM on the 128-bit routines (AES-NI,
/// PCLMULQDQ) even where the CPU has VAES and VPCLMULQDQ.
static NARROW: AtomicBool = AtomicBool::new(false);

/// Which of the CPU's instructions the crate uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Features {
    /// AES-NI (AArch64: AESE, AESD): AES's rounds.
    pub aes: bool,
    /// PCLMULQDQ (AArch64: PMULL): GCM's GHASH.
    pub clmul: bool,
    /// SHA-NI (AArch64: SHA256H): SHA-256's rounds.
    pub sha256: bool,
    /// The SHA512 instructions (x86 with AVX2; AArch64's SHA512H):
    /// SHA-512's rounds.
    pub sha512: bool,
    /// AVX2 (AArch64: Neon, which every AArch64 CPU has): ChaCha20,
    /// eight (four) blocks at a time (crypto-fast-1). Not in `describe`,
    /// whose names were fixed before it; `chacha_engine` names it.
    pub chacha: bool,
    /// VAES and VPCLMULQDQ with AVX2 (x86_64): AES-GCM two blocks an
    /// instruction (crypto-fast-1). Not in `describe` either:
    /// `gcm_engine` names it.
    pub wide: bool,
    /// BMI2 (MULX) and ADX (ADCX, ADOX), x86_64: X25519's field in four
    /// 64-bit words (crypto-fast-2). Named by `x25519_engine`.
    pub mulx: bool,
}

impl Features {
    fn from_bits(bits: u8) -> Features {
        Features { aes: bits & AES != 0, clmul: bits & CLMUL != 0, sha256: bits & SHA256 != 0, sha512: bits & SHA512 != 0, chacha: bits & CHACHA != 0, wide: bits & WIDE != 0, mulx: bits & MULX != 0 }
    }

    /// What ID_AA64ISAR0_EL1's value offers: its AES field (bits 7:4 - 1
    /// AESE and AESD, 2 PMULL too) and SHA2 field (bits 15:12 - 1
    /// SHA256H, 2 SHA512H too); a higher value has what the lower ones
    /// have. On any CPU, for tests (what a program on AArch64 reads,
    /// decoded anywhere). Neon, ChaCha20's, is not in this register:
    /// `chacha` is false here (`offered` adds it on AArch64).
    pub fn from_isar0(isar0: u64) -> Features {
        Features::from_bits(isar0_bits(isar0))
    }

    /// What ChaCha20 runs on, for a program to say.
    pub fn chacha_engine(&self) -> &'static str {
        match (self.chacha, cfg!(target_arch = "aarch64")) {
            (false, _) => "portable",
            (true, false) => "AVX2, 8 blocks",
            (true, true) => "Neon, 4 blocks",
        }
    }

    /// What X25519's field runs on, for a program to say.
    pub fn x25519_engine(&self) -> &'static str {
        if self.mulx {
            "MULX and ADX, 4 words"
        } else {
            "portable, 5 limbs"
        }
    }

    /// What AES-GCM's bulk runs on, for a program to say.
    pub fn gcm_engine(&self) -> &'static str {
        match (self.aes && self.clmul, self.wide, cfg!(target_arch = "aarch64")) {
            (false, _, _) => "portable",
            (true, true, false) => "VAES and VPCLMULQDQ, 16 and 8 blocks",
            (true, false, false) => "AES-NI and PCLMULQDQ, 8 blocks",
            (true, _, true) => "AES and PMULL, 4 and 8 blocks",
        }
    }

    /// What each algorithm runs on, for a program to say.
    pub fn describe(&self) -> &'static str {
        // The names are C strings (`taaj_crypto_engine` hands them out),
        // all ASCII.
        self.name().to_str().unwrap_or("some of the CPU's instructions")
    }

    /// `describe`, as a C string.
    pub(crate) fn name(&self) -> &'static core::ffi::CStr {
        let aarch64 = cfg!(target_arch = "aarch64");
        match (self.aes && self.clmul, self.sha256, self.sha512, aarch64) {
            (true, true, true, false) => c"AES-NI and PCLMULQDQ, SHA-NI, SHA512",
            (true, true, false, false) => c"AES-NI and PCLMULQDQ, SHA-NI, SHA-512 portable",
            (true, false, false, false) => c"AES-NI and PCLMULQDQ, SHA-256 and SHA-512 portable",
            (true, true, true, true) => c"AES and PMULL, SHA256, SHA512 (ARMv8)",
            (true, true, false, true) => c"AES and PMULL, SHA256 (ARMv8), SHA-512 portable",
            (true, false, false, true) => c"AES and PMULL (ARMv8), SHA-256 and SHA-512 portable",
            (false, false, false, _) => c"portable",
            // Odd mixes (a CPU or a hypervisor that offers some).
            _ => c"some of the CPU's instructions",
        }
    }
}

fn isar0_bits(isar0: u64) -> u8 {
    let (aes, sha2) = ((isar0 >> 4) & 0xF, (isar0 >> 12) & 0xF);
    let mut bits = 0;
    if aes >= 1 {
        bits |= AES;
    }
    if aes >= 2 {
        bits |= CLMUL;
    }
    if sha2 >= 1 {
        bits |= SHA256;
    }
    if sha2 >= 2 {
        bits |= SHA512;
    }
    bits
}

/// What the CPU offers, asked now: CPUID's AES (leaf 1 ECX 25), PCLMULQDQ
/// (ECX 1), SHA (leaf 7 EBX 29) and SHA512 (leaf 7.1 EAX 0) - each with
/// SSSE3 and SSE4.1, which the routines use too (ECX 9 and 19); SHA512's,
/// ChaCha20's and VAES and VPCLMULQDQ's (leaf 7 ECX 9 and 10) with AVX2
/// (leaf 7 EBX 5) and the kernel saving the YMM registers (OSXSAVE, ECX
/// 27, then XCR0's SSE and AVX bits).
#[cfg(target_arch = "x86_64")]
pub fn offered() -> Features {
    Features::from_bits(detect())
}

// Asked once: kept out of line, so every AES block does not carry it.
#[cfg(target_arch = "x86_64")]
#[cold]
#[inline(never)]
fn detect() -> u8 {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    // (CPUID is unsafe in older Rusts, safe in newer: hence the allow.)
    #[allow(unused_unsafe)]
    // SAFETY: every x86_64 CPU has CPUID, and leaves 0 and 1.
    let (highest, leaf1) = unsafe { (__cpuid(0).eax, __cpuid(1)) };
    let vector = (1 << 9) | (1 << 19);
    if leaf1.ecx & vector != vector {
        return 0;
    }
    let mut bits = 0;
    if leaf1.ecx & (1 << 25) != 0 {
        bits |= AES;
    }
    if leaf1.ecx & (1 << 1) != 0 {
        bits |= CLMUL;
    }
    if highest >= 7 {
        #[allow(unused_unsafe)]
        // SAFETY: leaf 7 is there: leaf 0 said so.
        let leaf7 = unsafe { __cpuid_count(7, 0) };
        if leaf7.ebx & (1 << 29) != 0 {
            bits |= SHA256;
        }
        // BMI2 (EBX 8) and ADX (EBX 19): general registers only, nothing
        // for the kernel to save.
        let mulx = (1 << 8) | (1 << 19);
        if leaf7.ebx & mulx == mulx {
            bits |= MULX;
        }
        let avx = (1 << 27) | (1 << 28);
        if leaf7.ebx & (1 << 5) != 0 && leaf1.ecx & avx == avx {
            let (xcr0, _high): (u32, u32);
            // SAFETY: OSXSAVE is set (above), so XGETBV with ECX = 0 is
            // allowed at any privilege; it reads, and changes nothing.
            unsafe { core::arch::asm!("xgetbv", in("ecx") 0u32, out("eax") xcr0, out("edx") _high, options(nomem, nostack, preserves_flags)) };
            if xcr0 & 0b110 == 0b110 {
                // AVX2, and the kernel saves the YMM registers.
                bits |= CHACHA;
                // VAES (ECX 9) and VPCLMULQDQ (ECX 10), with AES-NI and
                // PCLMULQDQ themselves.
                let wide = (1 << 9) | (1 << 10);
                if leaf7.ecx & wide == wide && bits & (AES | CLMUL) == AES | CLMUL {
                    bits |= WIDE;
                }
                if leaf7.eax >= 1 {
                    #[allow(unused_unsafe)]
                    // SAFETY: subleaf 1 is there: leaf 7's EAX says how
                    // many.
                    let leaf7_1 = unsafe { __cpuid_count(7, 1) };
                    if leaf7_1.eax & 1 != 0 {
                        bits |= SHA512;
                    }
                }
            }
        }
    }
    bits
}

/// What the CPU offers, asked now: ID_AA64ISAR0_EL1 (see the top) -
/// where the system answers a program's read of it: TheTaaJ (`none`)
/// and Linux.
#[cfg(all(target_arch = "aarch64", any(target_os = "none", target_os = "linux")))]
pub fn offered() -> Features {
    Features::from_bits(detect())
}

#[cfg(all(target_arch = "aarch64", any(target_os = "none", target_os = "linux")))]
#[cold]
#[inline(never)]
fn detect() -> u8 {
    let isar0: u64;
    // SAFETY: a read of an ID register, which changes nothing; at EL0
    // the kernel answers it (TheTaaJ's since id-regs-1, Linux's).
    unsafe { core::arch::asm!("mrs {0}, id_aa64isar0_el1", out(reg) isar0, options(nomem, nostack, preserves_flags)) };
    // Neon is in every AArch64 CPU (the targets assume it): ChaCha20's.
    isar0_bits(isar0) | CHACHA
}

/// Nothing on other CPUs and systems.
#[cfg(not(any(target_arch = "x86_64", all(target_arch = "aarch64", any(target_os = "none", target_os = "linux")))))]
pub fn offered() -> Features {
    Features::default()
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "aarch64", any(target_os = "none", target_os = "linux")))))]
fn detect() -> u8 {
    0
}

fn bits() -> u8 {
    let bits = CHOSEN.load(Ordering::Relaxed);
    if bits & DECIDED != 0 {
        return bits;
    }
    let bits = detect() | DECIDED;
    // Two first calls at once choose the same.
    CHOSEN.store(bits, Ordering::Relaxed);
    bits
}

/// What the crate uses now: what the CPU offers, unless `set_portable`
/// (or `set_narrow`, for `wide`).
pub fn features() -> Features {
    let narrow = if NARROW.load(Ordering::Relaxed) { WIDE } else { 0 };
    Features::from_bits(bits() & !narrow)
}

// (Only on x86_64, which has the wide routines.)
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
fn wide() -> bool {
    bits() & WIDE != 0 && !NARROW.load(Ordering::Relaxed)
}

/// The knob: `true` - the portable code for everything from now on;
/// `false` - the CPU's instructions again, where it has them.
pub fn set_portable(portable: bool) {
    CHOSEN.store(if portable { DECIDED } else { detect() | DECIDED }, Ordering::Relaxed);
}

/// The second knob (crypto-fast-1), for tests and comparing: `true` -
/// AES-GCM on the 128-bit routines even where VAES and VPCLMULQDQ are
/// (`features().wide` false); `false` - the wide ones again.
pub fn set_narrow(narrow: bool) {
    NARROW.store(narrow, Ordering::Relaxed);
}

// (Not used where there are no routines.)
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(dead_code))]
pub(crate) fn aes() -> bool {
    bits() & AES != 0
}

// (Not used where there are no routines.)
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(dead_code))]
pub(crate) fn ghash() -> bool {
    bits() & (AES | CLMUL) == AES | CLMUL
}

// (Not used where there are no routines.)
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(dead_code))]
pub(crate) fn sha256() -> bool {
    bits() & SHA256 != 0
}

// (Not used where there are no routines.)
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(dead_code))]
pub(crate) fn sha512() -> bool {
    bits() & SHA512 != 0
}

// (Not used where there are no routines.)
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64")), allow(dead_code))]
pub(crate) fn chacha() -> bool {
    bits() & CHACHA != 0
}

/// How many ChaCha20 blocks `chacha20_xor` does at a time.
#[cfg(target_arch = "x86_64")]
pub(crate) const CHACHA_BLOCKS: usize = 8;
#[cfg(target_arch = "aarch64")]
pub(crate) const CHACHA_BLOCKS: usize = 4;

/// The ChaCha20 routine's constants: pshufb's (tbl's) masks that rotate
/// each 32-bit word left by 16 and by 8 - twice on x86_64, once per
/// 128-bit half - then the blocks' counter steps, as 32-bit words.
#[cfg(target_arch = "x86_64")]
static CHACHA_CONSTANTS: [u8; 128] = {
    let mut c = [0u8; 128];
    let mut i = 0;
    while i < 32 {
        let word = i & !3;
        c[i] = (word + (i + 2) % 4) as u8;
        c[32 + i] = (word + (i + 3) % 4) as u8;
        i += 1;
    }
    let mut lane = 0;
    while lane < 8 {
        c[64 + 4 * lane] = lane as u8;
        c[96 + 4 * lane] = 8;
        lane += 1;
    }
    c
};
#[cfg(target_arch = "aarch64")]
static CHACHA_CONSTANTS: [u8; 48] = {
    let mut c = [0u8; 48];
    let mut i = 0;
    while i < 16 {
        c[i] = ((i & !3) + (i + 3) % 4) as u8;
        i += 1;
    }
    let mut lane = 0;
    while lane < 4 {
        c[16 + 4 * lane] = lane as u8;
        c[32 + 4 * lane] = 4;
        lane += 1;
    }
    c
};

/// Whether X25519 runs on the four-word field (crypto-fast-2).
#[cfg(target_arch = "x86_64")]
pub(crate) fn mulx() -> bool {
    bits() & MULX != 0
}

/// a * b mod 2^255 - 19, in four 64-bit words, not wholly reduced (any
/// 256-bit value in, any out). Only where `mulx()`.
#[cfg(target_arch = "x86_64")]
#[inline]
pub(crate) fn fe64_mul(a: &[u64; 4], b: &[u64; 4]) -> [u64; 4] {
    debug_assert!(mulx());
    let mut out = core::mem::MaybeUninit::<[u64; 4]>::uninit();
    // SAFETY: the CPU has BMI2 and ADX (`mulx`); a and b are four words
    // read, out's four written whole by the routine (so it is then
    // initialised); the routine keeps the callee-saved registers and
    // uses no stack beyond them.
    unsafe {
        taaj_hw_fe64_mul(out.as_mut_ptr().cast::<u64>(), a.as_ptr(), b.as_ptr());
        out.assume_init()
    }
}

/// a^2 mod 2^255 - 19, as `fe64_mul`.
#[cfg(target_arch = "x86_64")]
#[inline]
pub(crate) fn fe64_sqr(a: &[u64; 4]) -> [u64; 4] {
    debug_assert!(mulx());
    let mut out = core::mem::MaybeUninit::<[u64; 4]>::uninit();
    // SAFETY: as fe64_mul's; out is written whole by the routine.
    unsafe {
        taaj_hw_fe64_sqr(out.as_mut_ptr().cast::<u64>(), a.as_ptr());
        out.assume_init()
    }
}

/// Whether Poly1305 has a vector routine here (crypto-fast-2): AVX2's
/// four blocks at a time, on x86-64 only.
#[cfg(target_arch = "x86_64")]
pub(crate) fn poly1305() -> bool {
    chacha()
}

/// Poly1305's blocks, four at a time (crypto-fast-2): `data` a non-zero
/// multiple of 64 bytes of whole 16-byte blocks (each with its 2^128),
/// `h` the running value in five 26-bit limbs (each below 2^27), read
/// and written; `table` what poly1305.rs's `vector_table` made from r.
/// Only where `poly1305()`.
#[cfg(target_arch = "x86_64")]
pub(crate) fn poly1305_blocks(table: &[u64; 80], h: &mut [u64; 5], data: &[u8]) {
    let groups = data.len() / 64;
    debug_assert!(poly1305());
    assert!(data.len() % 64 == 0 && groups > 0);
    // SAFETY: the CPU has AVX2 and the kernel saves YMM (`poly1305`, as
    // `chacha`); `table` is 80 words (640 bytes) and `h` 5, read with
    // unaligned loads; `data` is `groups` 64-byte groups, read only.
    unsafe { taaj_hw_poly1305(table.as_ptr(), h.as_mut_ptr(), data.as_ptr(), groups) };
}

/// ChaCha20's key stream xored into `data`, CHACHA_BLOCKS blocks at a
/// time (its length a non-zero multiple of that many 64-byte blocks):
/// `state` is the first block's 16 input words; word 12, the counter,
/// goes up by one a block, wrapping at 2^32 (word 13 never changes).
/// Only where `chacha()` said so.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn chacha20_xor(state: &[u32; 16], data: &mut [u8]) {
    let blocks = data.len() / 64;
    debug_assert!(chacha());
    assert!(data.len() % (64 * CHACHA_BLOCKS) == 0 && blocks > 0);
    // SAFETY: the CPU has the vector instructions (`chacha`: AVX2 and the
    // kernel saving YMM, or AArch64's Neon); `state` is 16 words, `data`
    // `blocks` (a non-zero multiple of CHACHA_BLOCKS) 64-byte blocks,
    // read and written in place with unaligned loads and stores; the
    // constants are CHACHA_CONSTANTS, read only.
    unsafe { taaj_hw_chacha20(state.as_ptr(), data.as_mut_ptr(), blocks, CHACHA_CONSTANTS.as_ptr()) };
}

#[cfg(target_arch = "x86_64")]
extern "sysv64" {
    fn taaj_hw_aes_encrypt(keys: *const u8, rounds: usize, blocks: *mut u8, count: usize);
    fn taaj_hw_aes_decrypt(keys: *const u8, rounds: usize, block: *mut u8);
    fn taaj_hw_clmul(a: *const u128, b: *const u128, out: *mut [u128; 3]);
    fn taaj_hw_sha256(state: *mut u32, blocks: *const u8, count: usize, k: *const u32, mask: *const u8);
    fn taaj_hw_sha512(state: *mut u64, blocks: *const u8, count: usize, k: *const u64, mask: *const u8);
    fn taaj_hw_chacha20(state: *const u32, data: *mut u8, blocks: usize, constants: *const u8);
    fn taaj_hw_ghash(table: *const u128, y: *mut u128, blocks: *const u8, count: usize, mask: *const u8);
    fn taaj_hw_aes_ctr32(keys: *const u8, rounds: usize, counter: *const u8, data: *mut u8, count: usize);
    fn taaj_hw_ghash_wide(table: *const u128, y: *mut u128, blocks: *const u8, count: usize, mask: *const u8);
    fn taaj_hw_aes_ctr32_wide(keys: *const u8, rounds: usize, counter: *const u8, data: *mut u8, count: usize, constants: *const u8);
    fn taaj_hw_aes_subword(word: u32) -> u32;
    fn taaj_hw_poly1305(table: *const u64, h: *mut u64, blocks: *const u8, groups: usize);
    fn taaj_hw_fe64_mul(out: *mut u64, a: *const u64, b: *const u64);
    fn taaj_hw_fe64_sqr(out: *mut u64, a: *const u64);
}

/// pshufb's masks: each 32-bit (SHA-256) or 64-bit (SHA-512) word's
/// bytes reversed - the message is big-endian.
#[cfg(target_arch = "x86_64")]
static SWAP32: [u8; 16] = [3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12];
#[cfg(target_arch = "x86_64")]
static SWAP64: [u8; 32] = [7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8];

/// AES-encrypts `blocks` in place (four at a time) with the round keys
/// of an `Aes`. Only where `aes()` said so.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn aes_encrypt(keys: &[[u8; 16]; 15], rounds: usize, blocks: &mut [[u8; 16]]) {
    debug_assert!(aes() && matches!(rounds, 10 | 12 | 14));
    // SAFETY: the CPU has AES-NI (the caller asked `aes`); `keys` holds
    // rounds + 1 round keys of 16 bytes and `blocks` `len` blocks, read
    // and written in place, unaligned loads and stores only.
    unsafe { taaj_hw_aes_encrypt(keys.as_ptr().cast(), rounds, blocks.as_mut_ptr().cast(), blocks.len()) };
}

/// AES's S-box on each byte of `word` (the key schedule's SubWord,
/// crypto-fast-1): the word in all four columns of a block, then AESENCLAST
/// (AArch64: AESE) with a zero round key - ShiftRows moves nothing between
/// equal columns - and the first column back. Only where `aes()`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn aes_sub_word(word: [u8; 4]) -> [u8; 4] {
    debug_assert!(aes());
    // SAFETY: the CPU has AES-NI (AESE): `aes`. Registers only.
    unsafe { taaj_hw_aes_subword(u32::from_le_bytes(word)) }.to_le_bytes()
}

/// AES-decrypts one block: the equivalent inverse cipher, its round
/// keys made by AESIMC as it goes.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn aes_decrypt(keys: &[[u8; 16]; 15], rounds: usize, block: &mut [u8; 16]) {
    debug_assert!(aes() && matches!(rounds, 10 | 12 | 14));
    // SAFETY: as for `aes_encrypt`, one block.
    unsafe { taaj_hw_aes_decrypt(keys.as_ptr().cast(), rounds, block.as_mut_ptr()) };
}

/// x * y in GCM's GF(2^128), its bits reflected (gcm.rs's `multiply`):
/// PCLMULQDQ's (PMULL's) four 64-bit products, then the reduction here.
///
/// For reflected operands the carry-less product, shifted left by one,
/// is the 256-bit product reflected: its top half the terms x^0..x^127,
/// its bottom half x^128..x^255. Each x^(128+j) is x^j (1 + x + x^2 +
/// x^7); multiplying by x is a shift right. What that pushes past x^127
/// (from the shifts by 1, 2 and 7) is folded once more, and then there
/// is nothing left over (degree at most 6 + 7).
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn gf128_multiply(x: u128, y: u128) -> u128 {
    debug_assert!(ghash());
    let mut parts = [0u128; 3];
    // SAFETY: the CPU has PCLMULQDQ (the caller asked `ghash`); two
    // 16-byte inputs and 48 bytes out.
    unsafe { taaj_hw_clmul(&x, &y, &mut parts) };
    let [low, middle, high] = parts;
    let product_low = low ^ (middle << 64);
    let product_high = high ^ (middle >> 64);
    let top = (product_high << 1) | (product_low >> 127);
    let bottom = product_low << 1;
    let spill = (bottom << 127) ^ (bottom << 126) ^ (bottom << 121);
    let folded = bottom ^ (bottom >> 1) ^ (bottom >> 2) ^ (bottom >> 7);
    let result = top ^ folded ^ spill ^ (spill >> 1) ^ (spill >> 2) ^ (spill >> 7);
    result
}

/// The table `ghash_blocks` reads for the key's H (crypto-fast-1):
/// H^8, H^7, ... H - the order the eight blocks of a group meet them, and
/// the wide routine's pairs - then for each the xor of its two 64-bit
/// halves (Karatsuba's middle product). Made with `gf128_multiply`: only
/// where `ghash()`. Written into `table` in place: no copy of H's powers
/// is left on the stack by a return (K179's way).
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn ghash_table(h: u128, table: &mut [u128; 16]) {
    let mut power = h;
    for k in (0..8).rev() {
        table[k] = power;
        table[8 + k] = u128::from((power as u64) ^ ((power >> 64) as u64));
        power = gf128_multiply(power, h);
    }
    crate::ct::wipe_u128(&mut power);
}

/// pshufb's mask that reverses a block's 16 bytes, twice (for both of a
/// YMM register's halves): GCM's blocks are big-endian numbers, gcm.rs's
/// u128::from_be_bytes. Then the wide CTR routine's counter steps, in
/// each half's first 32-bit word: +0 and +1, then +2 and +2.
#[cfg(target_arch = "x86_64")]
static GCM_CONSTANTS: [u8; 96] = {
    let mut c = [0u8; 96];
    let mut i = 0;
    while i < 32 {
        c[i] = (15 - i % 16) as u8;
        i += 1;
    }
    c[32 + 16] = 1;
    c[64] = 2;
    c[64 + 16] = 2;
    c
};

/// GHASH of whole 16-byte `blocks` into `y`, with `ghash_table`'s
/// table of the same H: what gcm.rs's block-at-a-time loop gives.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn ghash_blocks(table: &[u128; 16], y: &mut u128, blocks: &[u8]) {
    debug_assert!(ghash());
    assert!(blocks.len() % 16 == 0);
    // SAFETY: the CPU has PCLMULQDQ (PMULL), SSSE3 and SSE4.1 (`ghash`);
    // the table is 16 values, `y` one, `blocks` whole blocks read with
    // unaligned loads, the mask 32 bytes (GCM_CONSTANTS' first 32).
    #[cfg(target_arch = "x86_64")]
    unsafe {
        if wide() {
            // (And VPCLMULQDQ, AVX2 and the kernel saving YMM: `wide`.)
            taaj_hw_ghash_wide(table.as_ptr(), y, blocks.as_ptr(), blocks.len() / 16, GCM_CONSTANTS.as_ptr())
        } else {
            taaj_hw_ghash(table.as_ptr(), y, blocks.as_ptr(), blocks.len() / 16, GCM_CONSTANTS.as_ptr())
        }
    };
    // SAFETY: as above, with ARMv8's PMULL; no mask.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        taaj_hw_ghash(table.as_ptr(), y, blocks.as_ptr(), blocks.len() / 16)
    };
}

/// AES-CTR over whole 16-byte blocks of `data`, in place: the key stream
/// of `first` and the blocks after it, the last four bytes (big-endian)
/// counting up and wrapping at 2^32, as GCM's do. Only where `aes()`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn aes_ctr32(keys: &[[u8; 16]; 15], rounds: usize, first: &[u8; 16], data: &mut [u8]) {
    debug_assert!(aes());
    assert!(matches!(rounds, 10 | 12 | 14) && data.len() % 16 == 0);
    #[cfg(target_arch = "x86_64")]
    if wide() {
        // SAFETY: as below, and the CPU has VAES and AVX2, and the kernel
        // saves YMM (`wide`); the constants are GCM_CONSTANTS, 96 bytes.
        unsafe { taaj_hw_aes_ctr32_wide(keys.as_ptr().cast(), rounds, first.as_ptr(), data.as_mut_ptr(), data.len() / 16, GCM_CONSTANTS.as_ptr()) };
        return;
    }
    // SAFETY: the CPU has AES-NI and SSE4.1 (`aes`; AArch64's AESE);
    // `keys` holds rounds + 1 round keys, `first` 16 bytes, `data` whole
    // blocks read and written in place, unaligned.
    unsafe { taaj_hw_aes_ctr32(keys.as_ptr().cast(), rounds, first.as_ptr(), data.as_mut_ptr(), data.len() / 16) };
}

/// SHA-256's compression of `blocks` (64 bytes each) into `state`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn sha256_compress(state: &mut [u32; 8], blocks: &[u8]) {
    debug_assert!(sha256() && blocks.len() % 64 == 0);
    // SAFETY: the CPU has SHA-NI, SSSE3 and SSE4.1 (`sha256`); `state`
    // is 32 bytes, `blocks` whole blocks, K256 64 words, the mask 16
    // bytes.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        taaj_hw_sha256(state.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 64, crate::sha2::K256.as_ptr(), SWAP32.as_ptr())
    };
    // SAFETY: the CPU has ARMv8's SHA256 (`sha256`); `state` is 32
    // bytes, `blocks` whole blocks, K256 64 words.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        taaj_hw_sha256(state.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 64, crate::sha2::K256.as_ptr())
    };
}

/// SHA-512's compression of `blocks` (128 bytes each) into `state`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn sha512_compress(state: &mut [u64; 8], blocks: &[u8]) {
    debug_assert!(sha512() && blocks.len() % 128 == 0);
    // SAFETY: the CPU has SHA512 and AVX2, and the kernel saves YMM
    // (`sha512`); `state` is 64 bytes, `blocks` whole blocks, K512 80
    // words, the mask 32 bytes.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        taaj_hw_sha512(state.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 128, crate::sha2::K512.as_ptr(), SWAP64.as_ptr())
    };
    // SAFETY: the CPU has ARMv8.2's SHA512 (`sha512`); `state` is 64
    // bytes, `blocks` whole blocks, K512 80 words.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        taaj_hw_sha512(state.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 128, crate::sha2::K512.as_ptr())
    };
}

// The routines. System V: arguments in rdi, rsi, rdx, rcx, r8; every
// vector register and rax, r8 free to use. Intel syntax.
//
// Not in a program with Rust's std for TheTaaJ (target_os "taaj", J15):
// that program links TheTaaJ's libc.a, which has this crate in it (the
// C names, feature `c`) and so these routines, global, from the same
// source. Defined here as well, the link failed: "duplicate symbol:
// taaj_hw_aes_encrypt" and the four others (tfstool and pkgtool built
// for TheTaaJ, selfbuild-5). The extern block above then names libc's.
#[cfg(all(target_arch = "x86_64", not(target_os = "taaj")))]
core::arch::global_asm!(
    // ---- AES: rdi round keys, rsi rounds (10, 12 or 14), rdx blocks,
    // rcx how many. Four blocks at a time (their rounds overlap in the
    // CPU), then one at a time.
    ".text",
    ".p2align 4",
    ".globl taaj_hw_aes_encrypt",
    ".hidden taaj_hw_aes_encrypt",
    "taaj_hw_aes_encrypt:",
    "    cmp rcx, 4",
    "    jb .Ltaaj_aes_one",
    ".Ltaaj_aes_four:",
    "    movdqu xmm0, [rdx]",
    "    movdqu xmm1, [rdx + 16]",
    "    movdqu xmm2, [rdx + 32]",
    "    movdqu xmm3, [rdx + 48]",
    "    movdqu xmm4, [rdi]",
    "    pxor xmm0, xmm4",
    "    pxor xmm1, xmm4",
    "    pxor xmm2, xmm4",
    "    pxor xmm3, xmm4",
    "    lea r8, [rdi + 16]",
    "    lea rax, [rsi - 1]",
    ".Ltaaj_aes_four_round:",
    "    movdqu xmm4, [r8]",
    "    aesenc xmm0, xmm4",
    "    aesenc xmm1, xmm4",
    "    aesenc xmm2, xmm4",
    "    aesenc xmm3, xmm4",
    "    add r8, 16",
    "    dec rax",
    "    jnz .Ltaaj_aes_four_round",
    "    movdqu xmm4, [r8]",
    "    aesenclast xmm0, xmm4",
    "    aesenclast xmm1, xmm4",
    "    aesenclast xmm2, xmm4",
    "    aesenclast xmm3, xmm4",
    "    movdqu [rdx], xmm0",
    "    movdqu [rdx + 16], xmm1",
    "    movdqu [rdx + 32], xmm2",
    "    movdqu [rdx + 48], xmm3",
    "    add rdx, 64",
    "    sub rcx, 4",
    "    cmp rcx, 4",
    "    jae .Ltaaj_aes_four",
    ".Ltaaj_aes_one:",
    "    test rcx, rcx",
    "    jz .Ltaaj_aes_done",
    ".Ltaaj_aes_block:",
    "    movdqu xmm0, [rdx]",
    "    movdqu xmm4, [rdi]",
    "    pxor xmm0, xmm4",
    "    lea r8, [rdi + 16]",
    "    lea rax, [rsi - 1]",
    ".Ltaaj_aes_round:",
    "    movdqu xmm4, [r8]",
    "    aesenc xmm0, xmm4",
    "    add r8, 16",
    "    dec rax",
    "    jnz .Ltaaj_aes_round",
    "    movdqu xmm4, [r8]",
    "    aesenclast xmm0, xmm4",
    "    movdqu [rdx], xmm0",
    "    add rdx, 16",
    "    dec rcx",
    "    jnz .Ltaaj_aes_block",
    ".Ltaaj_aes_done:",
    "    pxor xmm0, xmm0",
    "    pxor xmm1, xmm1",
    "    pxor xmm2, xmm2",
    "    pxor xmm3, xmm3",
    "    pxor xmm4, xmm4",
    "    ret",
    // ---- AES decryption of one block: rdi round keys, rsi rounds, rdx
    // the block. The last round key first, then AESIMC of each before
    // AESDEC, the first one last.
    ".p2align 4",
    ".globl taaj_hw_aes_decrypt",
    ".hidden taaj_hw_aes_decrypt",
    "taaj_hw_aes_decrypt:",
    "    mov rax, rsi",
    "    shl rax, 4",
    "    lea r8, [rdi + rax]",
    "    movdqu xmm0, [rdx]",
    "    movdqu xmm4, [r8]",
    "    pxor xmm0, xmm4",
    "    lea rax, [rsi - 1]",
    ".Ltaaj_aes_dec_round:",
    "    sub r8, 16",
    "    movdqu xmm4, [r8]",
    "    aesimc xmm4, xmm4",
    "    aesdec xmm0, xmm4",
    "    dec rax",
    "    jnz .Ltaaj_aes_dec_round",
    "    movdqu xmm4, [rdi]",
    "    aesdeclast xmm0, xmm4",
    "    movdqu [rdx], xmm0",
    "    pxor xmm0, xmm0",
    "    pxor xmm4, xmm4",
    "    ret",
    // ---- The four carry-less products of two 128-bit values: rdi a,
    // rsi b, rdx out: a0 b0, a0 b1 + a1 b0, a1 b1.
    ".p2align 4",
    ".globl taaj_hw_clmul",
    ".hidden taaj_hw_clmul",
    "taaj_hw_clmul:",
    "    movdqu xmm0, [rdi]",
    "    movdqu xmm1, [rsi]",
    "    movdqa xmm2, xmm0",
    "    pclmulqdq xmm2, xmm1, 0x00",
    "    movdqa xmm3, xmm0",
    "    pclmulqdq xmm3, xmm1, 0x11",
    "    movdqa xmm4, xmm0",
    "    pclmulqdq xmm4, xmm1, 0x10",
    "    pclmulqdq xmm0, xmm1, 0x01",
    "    pxor xmm4, xmm0",
    "    movdqu [rdx], xmm2",
    "    movdqu [rdx + 16], xmm4",
    "    movdqu [rdx + 32], xmm3",
    "    pxor xmm0, xmm0",
    "    pxor xmm1, xmm1",
    "    pxor xmm2, xmm2",
    "    pxor xmm3, xmm3",
    "    pxor xmm4, xmm4",
    "    ret",
    // ---- SHA-256: rdi state (a..h), rsi blocks, rdx how many, rcx K,
    // r8 the byte mask. The state as SHA-NI wants it: xmm1 = A B E F,
    // xmm2 = C D G H (A in the top lane). Four rounds use four message
    // words (xmm0, which SHA256RNDS2 reads without naming it); the
    // message's 16 words are four registers, xmm3-6, each replaced by the
    // next four once used.
    ".macro taaj_sha256_rounds msg, i",
    "    movdqa xmm0, \\msg",
    "    movdqu xmm7, [rcx + 16 * \\i]",
    "    paddd xmm0, xmm7",
    "    sha256rnds2 xmm2, xmm1, xmm0",
    "    pshufd xmm0, xmm0, 0x0e",
    "    sha256rnds2 xmm1, xmm2, xmm0",
    ".endm",
    // a = W[t-16..t-13] (replaced by W[t..t+3]), b the next four, c, d =
    // W[t-4..t-1].
    ".macro taaj_sha256_schedule a, b, c, d",
    "    sha256msg1 \\a, \\b",
    "    movdqa xmm7, \\d",
    "    palignr xmm7, \\c, 4",
    "    paddd \\a, xmm7",
    "    sha256msg2 \\a, \\d",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_sha256",
    ".hidden taaj_hw_sha256",
    "taaj_hw_sha256:",
    "    movdqu xmm1, [rdi]",
    "    movdqu xmm2, [rdi + 16]",
    "    movdqu xmm8, [r8]",
    "    pshufd xmm1, xmm1, 0xb1",
    "    pshufd xmm2, xmm2, 0x1b",
    "    movdqa xmm7, xmm1",
    "    palignr xmm1, xmm2, 8",
    "    pblendw xmm2, xmm7, 0xf0",
    ".Ltaaj_sha256_block:",
    "    movdqa xmm9, xmm1",
    "    movdqa xmm10, xmm2",
    "    movdqu xmm3, [rsi]",
    "    pshufb xmm3, xmm8",
    "    movdqu xmm4, [rsi + 16]",
    "    pshufb xmm4, xmm8",
    "    movdqu xmm5, [rsi + 32]",
    "    pshufb xmm5, xmm8",
    "    movdqu xmm6, [rsi + 48]",
    "    pshufb xmm6, xmm8",
    "    taaj_sha256_rounds xmm3, 0",
    "    taaj_sha256_rounds xmm4, 1",
    "    taaj_sha256_rounds xmm5, 2",
    "    taaj_sha256_rounds xmm6, 3",
    "    taaj_sha256_schedule xmm3, xmm4, xmm5, xmm6",
    "    taaj_sha256_rounds xmm3, 4",
    "    taaj_sha256_schedule xmm4, xmm5, xmm6, xmm3",
    "    taaj_sha256_rounds xmm4, 5",
    "    taaj_sha256_schedule xmm5, xmm6, xmm3, xmm4",
    "    taaj_sha256_rounds xmm5, 6",
    "    taaj_sha256_schedule xmm6, xmm3, xmm4, xmm5",
    "    taaj_sha256_rounds xmm6, 7",
    "    taaj_sha256_schedule xmm3, xmm4, xmm5, xmm6",
    "    taaj_sha256_rounds xmm3, 8",
    "    taaj_sha256_schedule xmm4, xmm5, xmm6, xmm3",
    "    taaj_sha256_rounds xmm4, 9",
    "    taaj_sha256_schedule xmm5, xmm6, xmm3, xmm4",
    "    taaj_sha256_rounds xmm5, 10",
    "    taaj_sha256_schedule xmm6, xmm3, xmm4, xmm5",
    "    taaj_sha256_rounds xmm6, 11",
    "    taaj_sha256_schedule xmm3, xmm4, xmm5, xmm6",
    "    taaj_sha256_rounds xmm3, 12",
    "    taaj_sha256_schedule xmm4, xmm5, xmm6, xmm3",
    "    taaj_sha256_rounds xmm4, 13",
    "    taaj_sha256_schedule xmm5, xmm6, xmm3, xmm4",
    "    taaj_sha256_rounds xmm5, 14",
    "    taaj_sha256_schedule xmm6, xmm3, xmm4, xmm5",
    "    taaj_sha256_rounds xmm6, 15",
    "    paddd xmm1, xmm9",
    "    paddd xmm2, xmm10",
    "    add rsi, 64",
    "    dec rdx",
    "    jnz .Ltaaj_sha256_block",
    "    pshufd xmm1, xmm1, 0x1b",
    "    pshufd xmm2, xmm2, 0xb1",
    "    movdqa xmm7, xmm1",
    "    pblendw xmm1, xmm2, 0xf0",
    "    palignr xmm2, xmm7, 8",
    "    movdqu [rdi], xmm1",
    "    movdqu [rdi + 16], xmm2",
    "    pxor xmm0, xmm0",
    "    pxor xmm1, xmm1",
    "    pxor xmm2, xmm2",
    "    pxor xmm3, xmm3",
    "    pxor xmm4, xmm4",
    "    pxor xmm5, xmm5",
    "    pxor xmm6, xmm6",
    "    pxor xmm7, xmm7",
    "    pxor xmm9, xmm9",
    "    pxor xmm10, xmm10",
    "    ret",
    // ---- SHA-512: the same machine at 64 bits, in YMM: ymm1 = A B E F,
    // ymm2 = C D G H, the message 16 words in ymm3-6, two rounds from
    // each half of ymm0. Its schedule's W[t-7..t-4] is c's last three
    // words and d's first: blended, then turned.
    ".macro taaj_sha512_rounds msg, i",
    "    vpaddq ymm0, \\msg, [rcx + 32 * \\i]",
    "    vsha512rnds2 ymm2, ymm1, xmm0",
    "    vperm2i128 ymm0, ymm0, ymm0, 0x01",
    "    vsha512rnds2 ymm1, ymm2, xmm0",
    ".endm",
    ".macro taaj_sha512_schedule a, b_low, c, d",
    "    vsha512msg1 \\a, \\b_low",
    "    vpblendd ymm7, \\c, \\d, 0x03",
    "    vpermq ymm7, ymm7, 0x39",
    "    vpaddq \\a, \\a, ymm7",
    "    vsha512msg2 \\a, \\d",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_sha512",
    ".hidden taaj_hw_sha512",
    "taaj_hw_sha512:",
    "    vmovdqu ymm1, [rdi]",
    "    vmovdqu ymm2, [rdi + 32]",
    "    vmovdqu ymm8, [r8]",
    "    vpermq ymm1, ymm1, 0x1b",
    "    vpermq ymm2, ymm2, 0x1b",
    "    vperm2i128 ymm7, ymm2, ymm1, 0x31",
    "    vperm2i128 ymm2, ymm2, ymm1, 0x20",
    "    vmovdqa ymm1, ymm7",
    ".Ltaaj_sha512_block:",
    "    vmovdqa ymm9, ymm1",
    "    vmovdqa ymm10, ymm2",
    "    vmovdqu ymm3, [rsi]",
    "    vpshufb ymm3, ymm3, ymm8",
    "    vmovdqu ymm4, [rsi + 32]",
    "    vpshufb ymm4, ymm4, ymm8",
    "    vmovdqu ymm5, [rsi + 64]",
    "    vpshufb ymm5, ymm5, ymm8",
    "    vmovdqu ymm6, [rsi + 96]",
    "    vpshufb ymm6, ymm6, ymm8",
    "    taaj_sha512_rounds ymm3, 0",
    "    taaj_sha512_rounds ymm4, 1",
    "    taaj_sha512_rounds ymm5, 2",
    "    taaj_sha512_rounds ymm6, 3",
    "    taaj_sha512_schedule ymm3, xmm4, ymm5, ymm6",
    "    taaj_sha512_rounds ymm3, 4",
    "    taaj_sha512_schedule ymm4, xmm5, ymm6, ymm3",
    "    taaj_sha512_rounds ymm4, 5",
    "    taaj_sha512_schedule ymm5, xmm6, ymm3, ymm4",
    "    taaj_sha512_rounds ymm5, 6",
    "    taaj_sha512_schedule ymm6, xmm3, ymm4, ymm5",
    "    taaj_sha512_rounds ymm6, 7",
    "    taaj_sha512_schedule ymm3, xmm4, ymm5, ymm6",
    "    taaj_sha512_rounds ymm3, 8",
    "    taaj_sha512_schedule ymm4, xmm5, ymm6, ymm3",
    "    taaj_sha512_rounds ymm4, 9",
    "    taaj_sha512_schedule ymm5, xmm6, ymm3, ymm4",
    "    taaj_sha512_rounds ymm5, 10",
    "    taaj_sha512_schedule ymm6, xmm3, ymm4, ymm5",
    "    taaj_sha512_rounds ymm6, 11",
    "    taaj_sha512_schedule ymm3, xmm4, ymm5, ymm6",
    "    taaj_sha512_rounds ymm3, 12",
    "    taaj_sha512_schedule ymm4, xmm5, ymm6, ymm3",
    "    taaj_sha512_rounds ymm4, 13",
    "    taaj_sha512_schedule ymm5, xmm6, ymm3, ymm4",
    "    taaj_sha512_rounds ymm5, 14",
    "    taaj_sha512_schedule ymm6, xmm3, ymm4, ymm5",
    "    taaj_sha512_rounds ymm6, 15",
    "    taaj_sha512_schedule ymm3, xmm4, ymm5, ymm6",
    "    taaj_sha512_rounds ymm3, 16",
    "    taaj_sha512_schedule ymm4, xmm5, ymm6, ymm3",
    "    taaj_sha512_rounds ymm4, 17",
    "    taaj_sha512_schedule ymm5, xmm6, ymm3, ymm4",
    "    taaj_sha512_rounds ymm5, 18",
    "    taaj_sha512_schedule ymm6, xmm3, ymm4, ymm5",
    "    taaj_sha512_rounds ymm6, 19",
    "    vpaddq ymm1, ymm1, ymm9",
    "    vpaddq ymm2, ymm2, ymm10",
    "    add rsi, 128",
    "    dec rdx",
    "    jnz .Ltaaj_sha512_block",
    "    vperm2i128 ymm7, ymm2, ymm1, 0x31",
    "    vperm2i128 ymm2, ymm2, ymm1, 0x20",
    "    vpermq ymm7, ymm7, 0x1b",
    "    vpermq ymm2, ymm2, 0x1b",
    "    vmovdqu [rdi], ymm7",
    "    vmovdqu [rdi + 32], ymm2",
    // Every vector register zeroed, the upper halves too.
    "    vzeroall",
    "    ret",
    // ---- The S-box on a word's four bytes (crypto-fast-1): edi the
    // word, eax the answer.
    ".p2align 4",
    ".globl taaj_hw_aes_subword",
    ".hidden taaj_hw_aes_subword",
    "taaj_hw_aes_subword:",
    "    movd xmm0, edi",
    "    pshufd xmm0, xmm0, 0",
    "    pxor xmm1, xmm1",
    "    aesenclast xmm0, xmm1",
    "    movd eax, xmm0",
    "    pxor xmm0, xmm0",
    "    ret",
    // ---- GHASH over whole blocks (crypto-fast-1): rdi the key's table
    // (H^8 down to H, then each one's halves xored, for Karatsuba's
    // middle product), rsi Y (in and out, gcm.rs's u128), rdx the blocks, rcx how
    // many, r8 the byte-reversing mask. Eight blocks at a time:
    // Y' = (Y + X1) H^8 + X2 H^7 + ... + X8 H, the eight products' three
    // parts summed and reduced once - the reduction gf128_multiply's (Rust,
    // above), in SSE: the 256-bit product shifted left by one, the low
    // half folded twice. Then a block at a time with H.
    // ---- AES-CTR with a 32-bit counter (crypto-fast-1): rdi round keys,
    // rsi rounds, rdx the first counter block (big-endian, its last four
    // bytes the counter, which wraps), rcx the data, r8 how many whole
    // blocks; the key stream xored in place. Eight blocks at a time, then
    // one at a time.
    // ---- The same two with VAES and VPCLMULQDQ (crypto-fast-1): each
    // YMM register two blocks. GHASH: the table's pairs (H^8 H^7, ...)
    // against two blocks a product, the halves summed before the one
    // reduction. CTR (r9 the constants: the byte-reversing mask twice,
    // +0/+1, +2/+2): the counter blocks kept byte-reversed, so that the
    // 32-bit counter is a lane's first word and VPADDD steps it, wrapping
    // as GCM's does; sixteen blocks at a time, then two, then one.
    ".p2align 4",
    ".globl taaj_hw_ghash",
    ".hidden taaj_hw_ghash",
    "taaj_hw_ghash:",
    "    movdqu xmm0, [rsi]",
    "    movdqu xmm15, [r8]",
    "    cmp rcx, 8",
    "    jb .Ltaaj_ghash_one",
    ".Ltaaj_ghash_eight:",
    "    pxor xmm8, xmm8",
    "    pxor xmm9, xmm9",
    "    pxor xmm10, xmm10",
    "    movdqu xmm1, [rdx + 0]",
    "    pshufb xmm1, xmm15",
    "    pxor xmm1, xmm0",
    "    movdqu xmm11, [rdi + 0]",
    "    movdqa xmm12, xmm1",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm1",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm1, 0x4e",
    "    pxor xmm14, xmm1",
    "    movdqu xmm11, [rdi + 128]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm2, [rdx + 16]",
    "    pshufb xmm2, xmm15",
    "    movdqu xmm11, [rdi + 16]",
    "    movdqa xmm12, xmm2",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm2",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm2, 0x4e",
    "    pxor xmm14, xmm2",
    "    movdqu xmm11, [rdi + 144]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm3, [rdx + 32]",
    "    pshufb xmm3, xmm15",
    "    movdqu xmm11, [rdi + 32]",
    "    movdqa xmm12, xmm3",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm3",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm3, 0x4e",
    "    pxor xmm14, xmm3",
    "    movdqu xmm11, [rdi + 160]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm4, [rdx + 48]",
    "    pshufb xmm4, xmm15",
    "    movdqu xmm11, [rdi + 48]",
    "    movdqa xmm12, xmm4",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm4",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm4, 0x4e",
    "    pxor xmm14, xmm4",
    "    movdqu xmm11, [rdi + 176]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm5, [rdx + 64]",
    "    pshufb xmm5, xmm15",
    "    movdqu xmm11, [rdi + 64]",
    "    movdqa xmm12, xmm5",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm5",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm5, 0x4e",
    "    pxor xmm14, xmm5",
    "    movdqu xmm11, [rdi + 192]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm6, [rdx + 80]",
    "    pshufb xmm6, xmm15",
    "    movdqu xmm11, [rdi + 80]",
    "    movdqa xmm12, xmm6",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm6",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm6, 0x4e",
    "    pxor xmm14, xmm6",
    "    movdqu xmm11, [rdi + 208]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm7, [rdx + 96]",
    "    pshufb xmm7, xmm15",
    "    movdqu xmm11, [rdi + 96]",
    "    movdqa xmm12, xmm7",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm7",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm7, 0x4e",
    "    pxor xmm14, xmm7",
    "    movdqu xmm11, [rdi + 224]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    movdqu xmm1, [rdx + 112]",
    "    pshufb xmm1, xmm15",
    "    movdqu xmm11, [rdi + 112]",
    "    movdqa xmm12, xmm1",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm1",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm1, 0x4e",
    "    pxor xmm14, xmm1",
    "    movdqu xmm11, [rdi + 240]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    pxor xmm10, xmm8",
    "    pxor xmm10, xmm9",
    "    movdqa xmm11, xmm10",
    "    pslldq xmm11, 8",
    "    psrldq xmm10, 8",
    "    pxor xmm8, xmm11",
    "    pxor xmm9, xmm10",
    "    movdqa xmm11, xmm8",
    "    psrlq xmm11, 63",
    "    movdqa xmm12, xmm9",
    "    psrlq xmm12, 63",
    "    psllq xmm8, 1",
    "    psllq xmm9, 1",
    "    movdqa xmm13, xmm11",
    "    pslldq xmm13, 8",
    "    por xmm8, xmm13",
    "    psrldq xmm11, 8",
    "    por xmm9, xmm11",
    "    pslldq xmm12, 8",
    "    por xmm9, xmm12",
    "    movdqa xmm11, xmm8",
    "    psllq xmm11, 63",
    "    movdqa xmm12, xmm8",
    "    psllq xmm12, 62",
    "    movdqa xmm13, xmm8",
    "    psllq xmm13, 57",
    "    pxor xmm11, xmm12",
    "    pxor xmm11, xmm13",
    "    pslldq xmm11, 8",
    "    pxor xmm8, xmm11",
    "    movdqa xmm11, xmm8",
    "    psrlq xmm11, 1",
    "    movdqa xmm12, xmm8",
    "    psrlq xmm12, 2",
    "    movdqa xmm13, xmm8",
    "    psrlq xmm13, 7",
    "    pxor xmm11, xmm12",
    "    pxor xmm11, xmm13",
    "    movdqa xmm12, xmm8",
    "    psllq xmm12, 63",
    "    movdqa xmm13, xmm8",
    "    psllq xmm13, 62",
    "    movdqa xmm14, xmm8",
    "    psllq xmm14, 57",
    "    pxor xmm12, xmm13",
    "    pxor xmm12, xmm14",
    "    psrldq xmm12, 8",
    "    pxor xmm11, xmm12",
    "    pxor xmm9, xmm8",
    "    pxor xmm9, xmm11",
    "    movdqa xmm0, xmm9",
    "    add rdx, 128",
    "    sub rcx, 8",
    "    cmp rcx, 8",
    "    jae .Ltaaj_ghash_eight",
    ".Ltaaj_ghash_one:",
    "    test rcx, rcx",
    "    jz .Ltaaj_ghash_done",
    ".Ltaaj_ghash_block:",
    "    pxor xmm8, xmm8",
    "    pxor xmm9, xmm9",
    "    pxor xmm10, xmm10",
    "    movdqu xmm1, [rdx]",
    "    pshufb xmm1, xmm15",
    "    pxor xmm1, xmm0",
    "    movdqu xmm11, [rdi + 112]",
    "    movdqa xmm12, xmm1",
    "    pclmulqdq xmm12, xmm11, 0x00",
    "    pxor xmm8, xmm12",
    "    movdqa xmm13, xmm1",
    "    pclmulqdq xmm13, xmm11, 0x11",
    "    pxor xmm9, xmm13",
    "    pshufd xmm14, xmm1, 0x4e",
    "    pxor xmm14, xmm1",
    "    movdqu xmm11, [rdi + 240]",
    "    pclmulqdq xmm14, xmm11, 0x00",
    "    pxor xmm10, xmm14",
    "    pxor xmm10, xmm8",
    "    pxor xmm10, xmm9",
    "    movdqa xmm11, xmm10",
    "    pslldq xmm11, 8",
    "    psrldq xmm10, 8",
    "    pxor xmm8, xmm11",
    "    pxor xmm9, xmm10",
    "    movdqa xmm11, xmm8",
    "    psrlq xmm11, 63",
    "    movdqa xmm12, xmm9",
    "    psrlq xmm12, 63",
    "    psllq xmm8, 1",
    "    psllq xmm9, 1",
    "    movdqa xmm13, xmm11",
    "    pslldq xmm13, 8",
    "    por xmm8, xmm13",
    "    psrldq xmm11, 8",
    "    por xmm9, xmm11",
    "    pslldq xmm12, 8",
    "    por xmm9, xmm12",
    "    movdqa xmm11, xmm8",
    "    psllq xmm11, 63",
    "    movdqa xmm12, xmm8",
    "    psllq xmm12, 62",
    "    movdqa xmm13, xmm8",
    "    psllq xmm13, 57",
    "    pxor xmm11, xmm12",
    "    pxor xmm11, xmm13",
    "    pslldq xmm11, 8",
    "    pxor xmm8, xmm11",
    "    movdqa xmm11, xmm8",
    "    psrlq xmm11, 1",
    "    movdqa xmm12, xmm8",
    "    psrlq xmm12, 2",
    "    movdqa xmm13, xmm8",
    "    psrlq xmm13, 7",
    "    pxor xmm11, xmm12",
    "    pxor xmm11, xmm13",
    "    movdqa xmm12, xmm8",
    "    psllq xmm12, 63",
    "    movdqa xmm13, xmm8",
    "    psllq xmm13, 62",
    "    movdqa xmm14, xmm8",
    "    psllq xmm14, 57",
    "    pxor xmm12, xmm13",
    "    pxor xmm12, xmm14",
    "    psrldq xmm12, 8",
    "    pxor xmm11, xmm12",
    "    pxor xmm9, xmm8",
    "    pxor xmm9, xmm11",
    "    movdqa xmm0, xmm9",
    "    add rdx, 16",
    "    dec rcx",
    "    jnz .Ltaaj_ghash_block",
    ".Ltaaj_ghash_done:",
    "    movdqu [rsi], xmm0",
    "    .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15",
    "    pxor xmm\\n, xmm\\n",
    "    .endr",
    "    ret",
    ".p2align 4",
    ".globl taaj_hw_aes_ctr32",
    ".hidden taaj_hw_aes_ctr32",
    "taaj_hw_aes_ctr32:",
    "    movdqu xmm15, [rdx]",
    "    mov eax, [rdx + 12]",
    "    bswap eax",
    "    cmp r8, 8",
    "    jb .Ltaaj_ctr_one",
    ".Ltaaj_ctr_eight:",
    "    movdqu xmm8, [rdi]",
    "    movdqa xmm0, xmm15",
    "    lea r9d, [rax + 0]",
    "    bswap r9d",
    "    pinsrd xmm0, r9d, 3",
    "    pxor xmm0, xmm8",
    "    movdqa xmm1, xmm15",
    "    lea r9d, [rax + 1]",
    "    bswap r9d",
    "    pinsrd xmm1, r9d, 3",
    "    pxor xmm1, xmm8",
    "    movdqa xmm2, xmm15",
    "    lea r9d, [rax + 2]",
    "    bswap r9d",
    "    pinsrd xmm2, r9d, 3",
    "    pxor xmm2, xmm8",
    "    movdqa xmm3, xmm15",
    "    lea r9d, [rax + 3]",
    "    bswap r9d",
    "    pinsrd xmm3, r9d, 3",
    "    pxor xmm3, xmm8",
    "    movdqa xmm4, xmm15",
    "    lea r9d, [rax + 4]",
    "    bswap r9d",
    "    pinsrd xmm4, r9d, 3",
    "    pxor xmm4, xmm8",
    "    movdqa xmm5, xmm15",
    "    lea r9d, [rax + 5]",
    "    bswap r9d",
    "    pinsrd xmm5, r9d, 3",
    "    pxor xmm5, xmm8",
    "    movdqa xmm6, xmm15",
    "    lea r9d, [rax + 6]",
    "    bswap r9d",
    "    pinsrd xmm6, r9d, 3",
    "    pxor xmm6, xmm8",
    "    movdqa xmm7, xmm15",
    "    lea r9d, [rax + 7]",
    "    bswap r9d",
    "    pinsrd xmm7, r9d, 3",
    "    pxor xmm7, xmm8",
    "    add eax, 8",
    "    lea r10, [rdi + 16]",
    "    lea r11, [rsi - 1]",
    ".Ltaaj_ctr_eight_round:",
    "    movdqu xmm8, [r10]",
    "    aesenc xmm0, xmm8",
    "    aesenc xmm1, xmm8",
    "    aesenc xmm2, xmm8",
    "    aesenc xmm3, xmm8",
    "    aesenc xmm4, xmm8",
    "    aesenc xmm5, xmm8",
    "    aesenc xmm6, xmm8",
    "    aesenc xmm7, xmm8",
    "    add r10, 16",
    "    dec r11",
    "    jnz .Ltaaj_ctr_eight_round",
    "    movdqu xmm8, [r10]",
    "    aesenclast xmm0, xmm8",
    "    aesenclast xmm1, xmm8",
    "    aesenclast xmm2, xmm8",
    "    aesenclast xmm3, xmm8",
    "    aesenclast xmm4, xmm8",
    "    aesenclast xmm5, xmm8",
    "    aesenclast xmm6, xmm8",
    "    aesenclast xmm7, xmm8",
    "    movdqu xmm9, [rcx + 0]",
    "    pxor xmm0, xmm9",
    "    movdqu [rcx + 0], xmm0",
    "    movdqu xmm9, [rcx + 16]",
    "    pxor xmm1, xmm9",
    "    movdqu [rcx + 16], xmm1",
    "    movdqu xmm9, [rcx + 32]",
    "    pxor xmm2, xmm9",
    "    movdqu [rcx + 32], xmm2",
    "    movdqu xmm9, [rcx + 48]",
    "    pxor xmm3, xmm9",
    "    movdqu [rcx + 48], xmm3",
    "    movdqu xmm9, [rcx + 64]",
    "    pxor xmm4, xmm9",
    "    movdqu [rcx + 64], xmm4",
    "    movdqu xmm9, [rcx + 80]",
    "    pxor xmm5, xmm9",
    "    movdqu [rcx + 80], xmm5",
    "    movdqu xmm9, [rcx + 96]",
    "    pxor xmm6, xmm9",
    "    movdqu [rcx + 96], xmm6",
    "    movdqu xmm9, [rcx + 112]",
    "    pxor xmm7, xmm9",
    "    movdqu [rcx + 112], xmm7",
    "    add rcx, 128",
    "    sub r8, 8",
    "    cmp r8, 8",
    "    jae .Ltaaj_ctr_eight",
    ".Ltaaj_ctr_one:",
    "    test r8, r8",
    "    jz .Ltaaj_ctr_done",
    ".Ltaaj_ctr_block:",
    "    movdqa xmm0, xmm15",
    "    mov r9d, eax",
    "    bswap r9d",
    "    pinsrd xmm0, r9d, 3",
    "    add eax, 1",
    "    movdqu xmm8, [rdi]",
    "    pxor xmm0, xmm8",
    "    lea r10, [rdi + 16]",
    "    lea r11, [rsi - 1]",
    ".Ltaaj_ctr_round:",
    "    movdqu xmm8, [r10]",
    "    aesenc xmm0, xmm8",
    "    add r10, 16",
    "    dec r11",
    "    jnz .Ltaaj_ctr_round",
    "    movdqu xmm8, [r10]",
    "    aesenclast xmm0, xmm8",
    "    movdqu xmm9, [rcx]",
    "    pxor xmm0, xmm9",
    "    movdqu [rcx], xmm0",
    "    add rcx, 16",
    "    dec r8",
    "    jnz .Ltaaj_ctr_block",
    ".Ltaaj_ctr_done:",
    "    .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15",
    "    pxor xmm\\n, xmm\\n",
    "    .endr",
    "    ret",
    ".p2align 4",
    ".globl taaj_hw_ghash_wide",
    ".hidden taaj_hw_ghash_wide",
    "taaj_hw_ghash_wide:",
    "    vmovdqu xmm0, [rsi]",
    "    vmovdqu ymm15, [r8]",
    "    cmp rcx, 8",
    "    jb .Ltaaj_ghash_wide_one",
    ".Ltaaj_ghash_wide_eight:",
    "    vpxor xmm8, xmm8, xmm8",
    "    vpxor xmm9, xmm9, xmm9",
    "    vpxor xmm10, xmm10, xmm10",
    "    vmovdqu ymm1, [rdx + 0]",
    "    vpshufb ymm1, ymm1, ymm15",
    "    vpxor ymm1, ymm1, ymm0",
    "    vmovdqu ymm11, [rdi + 0]",
    "    vpclmulqdq ymm12, ymm1, ymm11, 0x00",
    "    vpxor ymm8, ymm8, ymm12",
    "    vpclmulqdq ymm13, ymm1, ymm11, 0x11",
    "    vpxor ymm9, ymm9, ymm13",
    "    vpshufd ymm14, ymm1, 0x4e",
    "    vpxor ymm14, ymm14, ymm1",
    "    vmovdqu ymm11, [rdi + 128]",
    "    vpclmulqdq ymm14, ymm14, ymm11, 0x00",
    "    vpxor ymm10, ymm10, ymm14",
    "    vmovdqu ymm2, [rdx + 32]",
    "    vpshufb ymm2, ymm2, ymm15",
    "    vmovdqu ymm11, [rdi + 32]",
    "    vpclmulqdq ymm12, ymm2, ymm11, 0x00",
    "    vpxor ymm8, ymm8, ymm12",
    "    vpclmulqdq ymm13, ymm2, ymm11, 0x11",
    "    vpxor ymm9, ymm9, ymm13",
    "    vpshufd ymm14, ymm2, 0x4e",
    "    vpxor ymm14, ymm14, ymm2",
    "    vmovdqu ymm11, [rdi + 160]",
    "    vpclmulqdq ymm14, ymm14, ymm11, 0x00",
    "    vpxor ymm10, ymm10, ymm14",
    "    vmovdqu ymm3, [rdx + 64]",
    "    vpshufb ymm3, ymm3, ymm15",
    "    vmovdqu ymm11, [rdi + 64]",
    "    vpclmulqdq ymm12, ymm3, ymm11, 0x00",
    "    vpxor ymm8, ymm8, ymm12",
    "    vpclmulqdq ymm13, ymm3, ymm11, 0x11",
    "    vpxor ymm9, ymm9, ymm13",
    "    vpshufd ymm14, ymm3, 0x4e",
    "    vpxor ymm14, ymm14, ymm3",
    "    vmovdqu ymm11, [rdi + 192]",
    "    vpclmulqdq ymm14, ymm14, ymm11, 0x00",
    "    vpxor ymm10, ymm10, ymm14",
    "    vmovdqu ymm4, [rdx + 96]",
    "    vpshufb ymm4, ymm4, ymm15",
    "    vmovdqu ymm11, [rdi + 96]",
    "    vpclmulqdq ymm12, ymm4, ymm11, 0x00",
    "    vpxor ymm8, ymm8, ymm12",
    "    vpclmulqdq ymm13, ymm4, ymm11, 0x11",
    "    vpxor ymm9, ymm9, ymm13",
    "    vpshufd ymm14, ymm4, 0x4e",
    "    vpxor ymm14, ymm14, ymm4",
    "    vmovdqu ymm11, [rdi + 224]",
    "    vpclmulqdq ymm14, ymm14, ymm11, 0x00",
    "    vpxor ymm10, ymm10, ymm14",
    "    vextracti128 xmm12, ymm8, 1",
    "    vpxor xmm8, xmm8, xmm12",
    "    vextracti128 xmm12, ymm9, 1",
    "    vpxor xmm9, xmm9, xmm12",
    "    vextracti128 xmm12, ymm10, 1",
    "    vpxor xmm10, xmm10, xmm12",
    "    vpxor xmm10, xmm10, xmm8",
    "    vpxor xmm10, xmm10, xmm9",
    "    vpslldq xmm11, xmm10, 8",
    "    vpsrldq xmm10, xmm10, 8",
    "    vpxor xmm8, xmm8, xmm11",
    "    vpxor xmm9, xmm9, xmm10",
    "    vpsrlq xmm11, xmm8, 63",
    "    vpsrlq xmm12, xmm9, 63",
    "    vpsllq xmm8, xmm8, 1",
    "    vpsllq xmm9, xmm9, 1",
    "    vpslldq xmm13, xmm11, 8",
    "    vpor xmm8, xmm8, xmm13",
    "    vpsrldq xmm11, xmm11, 8",
    "    vpor xmm9, xmm9, xmm11",
    "    vpslldq xmm12, xmm12, 8",
    "    vpor xmm9, xmm9, xmm12",
    "    vpsllq xmm11, xmm8, 63",
    "    vpsllq xmm12, xmm8, 62",
    "    vpsllq xmm13, xmm8, 57",
    "    vpxor xmm11, xmm11, xmm12",
    "    vpxor xmm11, xmm11, xmm13",
    "    vpslldq xmm11, xmm11, 8",
    "    vpxor xmm8, xmm8, xmm11",
    "    vpsrlq xmm11, xmm8, 1",
    "    vpsrlq xmm12, xmm8, 2",
    "    vpsrlq xmm13, xmm8, 7",
    "    vpxor xmm11, xmm11, xmm12",
    "    vpxor xmm11, xmm11, xmm13",
    "    vpsllq xmm12, xmm8, 63",
    "    vpsllq xmm13, xmm8, 62",
    "    vpsllq xmm14, xmm8, 57",
    "    vpxor xmm12, xmm12, xmm13",
    "    vpxor xmm12, xmm12, xmm14",
    "    vpsrldq xmm12, xmm12, 8",
    "    vpxor xmm11, xmm11, xmm12",
    "    vpxor xmm9, xmm9, xmm8",
    "    vpxor xmm0, xmm9, xmm11",
    "    add rdx, 128",
    "    sub rcx, 8",
    "    cmp rcx, 8",
    "    jae .Ltaaj_ghash_wide_eight",
    ".Ltaaj_ghash_wide_one:",
    "    test rcx, rcx",
    "    jz .Ltaaj_ghash_wide_done",
    ".Ltaaj_ghash_wide_block:",
    "    vmovdqu xmm1, [rdx]",
    "    vpshufb xmm1, xmm1, xmm15",
    "    vpxor xmm1, xmm1, xmm0",
    "    vmovdqu xmm11, [rdi + 112]",
    "    vpclmulqdq xmm8, xmm1, xmm11, 0x00",
    "    vpclmulqdq xmm9, xmm1, xmm11, 0x11",
    "    vpshufd xmm14, xmm1, 0x4e",
    "    vpxor xmm14, xmm14, xmm1",
    "    vmovdqu xmm11, [rdi + 240]",
    "    vpclmulqdq xmm10, xmm14, xmm11, 0x00",
    "    vpxor xmm10, xmm10, xmm8",
    "    vpxor xmm10, xmm10, xmm9",
    "    vpslldq xmm11, xmm10, 8",
    "    vpsrldq xmm10, xmm10, 8",
    "    vpxor xmm8, xmm8, xmm11",
    "    vpxor xmm9, xmm9, xmm10",
    "    vpsrlq xmm11, xmm8, 63",
    "    vpsrlq xmm12, xmm9, 63",
    "    vpsllq xmm8, xmm8, 1",
    "    vpsllq xmm9, xmm9, 1",
    "    vpslldq xmm13, xmm11, 8",
    "    vpor xmm8, xmm8, xmm13",
    "    vpsrldq xmm11, xmm11, 8",
    "    vpor xmm9, xmm9, xmm11",
    "    vpslldq xmm12, xmm12, 8",
    "    vpor xmm9, xmm9, xmm12",
    "    vpsllq xmm11, xmm8, 63",
    "    vpsllq xmm12, xmm8, 62",
    "    vpsllq xmm13, xmm8, 57",
    "    vpxor xmm11, xmm11, xmm12",
    "    vpxor xmm11, xmm11, xmm13",
    "    vpslldq xmm11, xmm11, 8",
    "    vpxor xmm8, xmm8, xmm11",
    "    vpsrlq xmm11, xmm8, 1",
    "    vpsrlq xmm12, xmm8, 2",
    "    vpsrlq xmm13, xmm8, 7",
    "    vpxor xmm11, xmm11, xmm12",
    "    vpxor xmm11, xmm11, xmm13",
    "    vpsllq xmm12, xmm8, 63",
    "    vpsllq xmm13, xmm8, 62",
    "    vpsllq xmm14, xmm8, 57",
    "    vpxor xmm12, xmm12, xmm13",
    "    vpxor xmm12, xmm12, xmm14",
    "    vpsrldq xmm12, xmm12, 8",
    "    vpxor xmm11, xmm11, xmm12",
    "    vpxor xmm9, xmm9, xmm8",
    "    vpxor xmm0, xmm9, xmm11",
    "    add rdx, 16",
    "    dec rcx",
    "    jnz .Ltaaj_ghash_wide_block",
    ".Ltaaj_ghash_wide_done:",
    "    vmovdqu [rsi], xmm0",
    "    vzeroall",
    "    ret",
    ".p2align 4",
    ".globl taaj_hw_aes_ctr32_wide",
    ".hidden taaj_hw_aes_ctr32_wide",
    "taaj_hw_aes_ctr32_wide:",
    "    vbroadcasti128 ymm15, [rdx]",
    "    vmovdqu ymm14, [r9]",
    "    vpshufb ymm15, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, [r9 + 32]",
    "    vmovdqu ymm13, [r9 + 64]",
    "    cmp r8, 16",
    "    jb .Ltaaj_ctr_wide_two",
    ".Ltaaj_ctr_wide_sixteen:",
    "    vbroadcasti128 ymm8, [rdi]",
    "    vpshufb ymm0, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm0, ymm0, ymm8",
    "    vpshufb ymm1, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm1, ymm1, ymm8",
    "    vpshufb ymm2, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm2, ymm2, ymm8",
    "    vpshufb ymm3, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm3, ymm3, ymm8",
    "    vpshufb ymm4, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm4, ymm4, ymm8",
    "    vpshufb ymm5, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm5, ymm5, ymm8",
    "    vpshufb ymm6, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm6, ymm6, ymm8",
    "    vpshufb ymm7, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vpxor ymm7, ymm7, ymm8",
    "    lea r10, [rdi + 16]",
    "    lea r11, [rsi - 1]",
    ".Ltaaj_ctr_wide_sixteen_round:",
    "    vbroadcasti128 ymm8, [r10]",
    "    vaesenc ymm0, ymm0, ymm8",
    "    vaesenc ymm1, ymm1, ymm8",
    "    vaesenc ymm2, ymm2, ymm8",
    "    vaesenc ymm3, ymm3, ymm8",
    "    vaesenc ymm4, ymm4, ymm8",
    "    vaesenc ymm5, ymm5, ymm8",
    "    vaesenc ymm6, ymm6, ymm8",
    "    vaesenc ymm7, ymm7, ymm8",
    "    add r10, 16",
    "    dec r11",
    "    jnz .Ltaaj_ctr_wide_sixteen_round",
    "    vbroadcasti128 ymm8, [r10]",
    "    vaesenclast ymm0, ymm0, ymm8",
    "    vaesenclast ymm1, ymm1, ymm8",
    "    vaesenclast ymm2, ymm2, ymm8",
    "    vaesenclast ymm3, ymm3, ymm8",
    "    vaesenclast ymm4, ymm4, ymm8",
    "    vaesenclast ymm5, ymm5, ymm8",
    "    vaesenclast ymm6, ymm6, ymm8",
    "    vaesenclast ymm7, ymm7, ymm8",
    "    vpxor ymm0, ymm0, [rcx + 0]",
    "    vmovdqu [rcx + 0], ymm0",
    "    vpxor ymm1, ymm1, [rcx + 32]",
    "    vmovdqu [rcx + 32], ymm1",
    "    vpxor ymm2, ymm2, [rcx + 64]",
    "    vmovdqu [rcx + 64], ymm2",
    "    vpxor ymm3, ymm3, [rcx + 96]",
    "    vmovdqu [rcx + 96], ymm3",
    "    vpxor ymm4, ymm4, [rcx + 128]",
    "    vmovdqu [rcx + 128], ymm4",
    "    vpxor ymm5, ymm5, [rcx + 160]",
    "    vmovdqu [rcx + 160], ymm5",
    "    vpxor ymm6, ymm6, [rcx + 192]",
    "    vmovdqu [rcx + 192], ymm6",
    "    vpxor ymm7, ymm7, [rcx + 224]",
    "    vmovdqu [rcx + 224], ymm7",
    "    add rcx, 256",
    "    sub r8, 16",
    "    cmp r8, 16",
    "    jae .Ltaaj_ctr_wide_sixteen",
    ".Ltaaj_ctr_wide_two:",
    "    cmp r8, 2",
    "    jb .Ltaaj_ctr_wide_one",
    "    vpshufb ymm0, ymm15, ymm14",
    "    vpaddd ymm15, ymm15, ymm13",
    "    vbroadcasti128 ymm8, [rdi]",
    "    vpxor ymm0, ymm0, ymm8",
    "    lea r10, [rdi + 16]",
    "    lea r11, [rsi - 1]",
    ".Ltaaj_ctr_wide_two_round:",
    "    vbroadcasti128 ymm8, [r10]",
    "    vaesenc ymm0, ymm0, ymm8",
    "    add r10, 16",
    "    dec r11",
    "    jnz .Ltaaj_ctr_wide_two_round",
    "    vbroadcasti128 ymm8, [r10]",
    "    vaesenclast ymm0, ymm0, ymm8",
    "    vpxor ymm0, ymm0, [rcx]",
    "    vmovdqu [rcx], ymm0",
    "    add rcx, 32",
    "    sub r8, 2",
    "    jmp .Ltaaj_ctr_wide_two",
    ".Ltaaj_ctr_wide_one:",
    "    test r8, r8",
    "    jz .Ltaaj_ctr_wide_done",
    "    vpshufb xmm0, xmm15, xmm14",
    "    vpxor xmm0, xmm0, [rdi]",
    "    lea r10, [rdi + 16]",
    "    lea r11, [rsi - 1]",
    ".Ltaaj_ctr_wide_one_round:",
    "    vaesenc xmm0, xmm0, [r10]",
    "    add r10, 16",
    "    dec r11",
    "    jnz .Ltaaj_ctr_wide_one_round",
    "    vaesenclast xmm0, xmm0, [r10]",
    "    vpxor xmm0, xmm0, [rcx]",
    "    vmovdqu [rcx], xmm0",
    ".Ltaaj_ctr_wide_done:",
    "    vzeroall",
    "    ret",
    // ---- ChaCha20 (crypto-fast-1): rdi the first block's 16 input
    // words, rsi the data, rdx how many blocks (a multiple of 8, not 0),
    // rcx CHACHA_CONSTANTS. Eight blocks at a time, word i of all eight
    // in one YMM register: words 4-15 in ymm4-ymm15, words 0-3 (used
    // only by the additions) in the stack frame; ymm0 and ymm1 the
    // scratch, ymm2 and ymm3 the rotations' masks. After the rounds
    // each half of the words is transposed into eight blocks' 32 bytes
    // and xored into the data. The frame (key stream) is zeroed before
    // returning, and every vector register.
    // Frame: [rsp] words 0-3, [rsp + 128] the counters, [rsp + 160]
    // words 8-15 while the first half is written.
    ".macro taaj_chacha_quarter a, b, c, d",
    "    vpaddd ymm0, \\b, ymmword ptr [rsp + \\a]",
    "    vpxor \\d, \\d, ymm0",
    "    vpshufb \\d, \\d, ymm2",
    "    vpaddd \\c, \\c, \\d",
    "    vpxor \\b, \\b, \\c",
    "    vpsrld ymm1, \\b, 20",
    "    vpslld \\b, \\b, 12",
    "    vpor \\b, \\b, ymm1",
    "    vpaddd ymm0, ymm0, \\b",
    "    vmovdqa ymmword ptr [rsp + \\a], ymm0",
    "    vpxor \\d, \\d, ymm0",
    "    vpshufb \\d, \\d, ymm3",
    "    vpaddd \\c, \\c, \\d",
    "    vpxor \\b, \\b, \\c",
    "    vpsrld ymm1, \\b, 25",
    "    vpslld \\b, \\b, 7",
    "    vpor \\b, \\b, ymm1",
    ".endm",
    ".macro taaj_chacha_write off",
    "    vpunpckldq ymm8, ymm0, ymm1",
    "    vpunpckhdq ymm9, ymm0, ymm1",
    "    vpunpckldq ymm10, ymm2, ymm3",
    "    vpunpckhdq ymm11, ymm2, ymm3",
    "    vpunpckldq ymm12, ymm4, ymm5",
    "    vpunpckhdq ymm13, ymm4, ymm5",
    "    vpunpckldq ymm14, ymm6, ymm7",
    "    vpunpckhdq ymm15, ymm6, ymm7",
    "    vpunpcklqdq ymm0, ymm8, ymm10",
    "    vpunpckhqdq ymm1, ymm8, ymm10",
    "    vpunpcklqdq ymm2, ymm9, ymm11",
    "    vpunpckhqdq ymm3, ymm9, ymm11",
    "    vpunpcklqdq ymm4, ymm12, ymm14",
    "    vpunpckhqdq ymm5, ymm12, ymm14",
    "    vpunpcklqdq ymm6, ymm13, ymm15",
    "    vpunpckhqdq ymm7, ymm13, ymm15",
    "    vperm2i128 ymm8, ymm0, ymm4, 0x20",
    "    vperm2i128 ymm12, ymm0, ymm4, 0x31",
    "    vperm2i128 ymm9, ymm1, ymm5, 0x20",
    "    vperm2i128 ymm13, ymm1, ymm5, 0x31",
    "    vperm2i128 ymm10, ymm2, ymm6, 0x20",
    "    vperm2i128 ymm14, ymm2, ymm6, 0x31",
    "    vperm2i128 ymm11, ymm3, ymm7, 0x20",
    "    vperm2i128 ymm15, ymm3, ymm7, 0x31",
    "    vpxor ymm8, ymm8, ymmword ptr [rsi + 0 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 0 + \\off], ymm8",
    "    vpxor ymm9, ymm9, ymmword ptr [rsi + 64 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 64 + \\off], ymm9",
    "    vpxor ymm10, ymm10, ymmword ptr [rsi + 128 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 128 + \\off], ymm10",
    "    vpxor ymm11, ymm11, ymmword ptr [rsi + 192 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 192 + \\off], ymm11",
    "    vpxor ymm12, ymm12, ymmword ptr [rsi + 256 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 256 + \\off], ymm12",
    "    vpxor ymm13, ymm13, ymmword ptr [rsi + 320 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 320 + \\off], ymm13",
    "    vpxor ymm14, ymm14, ymmword ptr [rsi + 384 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 384 + \\off], ymm14",
    "    vpxor ymm15, ymm15, ymmword ptr [rsi + 448 + \\off]",
    "    vmovdqu ymmword ptr [rsi + 448 + \\off], ymm15",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_chacha20",
    ".hidden taaj_hw_chacha20",
    "taaj_hw_chacha20:",
    "    push rbp",
    "    mov rbp, rsp",
    "    sub rsp, 448",
    "    and rsp, -32",
    "    vpbroadcastd ymm0, dword ptr [rdi + 48]",
    "    vpaddd ymm0, ymm0, ymmword ptr [rcx + 64]",
    "    vmovdqa ymmword ptr [rsp + 128], ymm0",
    ".Ltaaj_chacha_eight:",
    "    vpbroadcastd ymm0, dword ptr [rdi + 0]",
    "    vmovdqa ymmword ptr [rsp + 0], ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 4]",
    "    vmovdqa ymmword ptr [rsp + 32], ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 8]",
    "    vmovdqa ymmword ptr [rsp + 64], ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 12]",
    "    vmovdqa ymmword ptr [rsp + 96], ymm0",
    "    vpbroadcastd ymm4, dword ptr [rdi + 16]",
    "    vpbroadcastd ymm5, dword ptr [rdi + 20]",
    "    vpbroadcastd ymm6, dword ptr [rdi + 24]",
    "    vpbroadcastd ymm7, dword ptr [rdi + 28]",
    "    vpbroadcastd ymm8, dword ptr [rdi + 32]",
    "    vpbroadcastd ymm9, dword ptr [rdi + 36]",
    "    vpbroadcastd ymm10, dword ptr [rdi + 40]",
    "    vpbroadcastd ymm11, dword ptr [rdi + 44]",
    "    vmovdqa ymm12, ymmword ptr [rsp + 128]",
    "    vpbroadcastd ymm13, dword ptr [rdi + 52]",
    "    vpbroadcastd ymm14, dword ptr [rdi + 56]",
    "    vpbroadcastd ymm15, dword ptr [rdi + 60]",
    "    vmovdqu ymm2, ymmword ptr [rcx]",
    "    vmovdqu ymm3, ymmword ptr [rcx + 32]",
    "    mov eax, 10",
    ".Ltaaj_chacha_round:",
    "    taaj_chacha_quarter 0, ymm4, ymm8, ymm12",
    "    taaj_chacha_quarter 32, ymm5, ymm9, ymm13",
    "    taaj_chacha_quarter 64, ymm6, ymm10, ymm14",
    "    taaj_chacha_quarter 96, ymm7, ymm11, ymm15",
    "    taaj_chacha_quarter 0, ymm5, ymm10, ymm15",
    "    taaj_chacha_quarter 32, ymm6, ymm11, ymm12",
    "    taaj_chacha_quarter 64, ymm7, ymm8, ymm13",
    "    taaj_chacha_quarter 96, ymm4, ymm9, ymm14",
    "    dec eax",
    "    jnz .Ltaaj_chacha_round",
    "    vpbroadcastd ymm0, dword ptr [rdi + 16]",
    "    vpaddd ymm4, ymm4, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 20]",
    "    vpaddd ymm5, ymm5, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 24]",
    "    vpaddd ymm6, ymm6, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 28]",
    "    vpaddd ymm7, ymm7, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 32]",
    "    vpaddd ymm8, ymm8, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 36]",
    "    vpaddd ymm9, ymm9, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 40]",
    "    vpaddd ymm10, ymm10, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 44]",
    "    vpaddd ymm11, ymm11, ymm0",
    "    vpaddd ymm12, ymm12, ymmword ptr [rsp + 128]",
    "    vpbroadcastd ymm0, dword ptr [rdi + 52]",
    "    vpaddd ymm13, ymm13, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 56]",
    "    vpaddd ymm14, ymm14, ymm0",
    "    vpbroadcastd ymm0, dword ptr [rdi + 60]",
    "    vpaddd ymm15, ymm15, ymm0",
    "    vmovdqa ymmword ptr [rsp + 160], ymm8",
    "    vmovdqa ymmword ptr [rsp + 192], ymm9",
    "    vmovdqa ymmword ptr [rsp + 224], ymm10",
    "    vmovdqa ymmword ptr [rsp + 256], ymm11",
    "    vmovdqa ymmword ptr [rsp + 288], ymm12",
    "    vmovdqa ymmword ptr [rsp + 320], ymm13",
    "    vmovdqa ymmword ptr [rsp + 352], ymm14",
    "    vmovdqa ymmword ptr [rsp + 384], ymm15",
    "    vpbroadcastd ymm8, dword ptr [rdi + 0]",
    "    vpaddd ymm0, ymm8, ymmword ptr [rsp + 0]",
    "    vpbroadcastd ymm8, dword ptr [rdi + 4]",
    "    vpaddd ymm1, ymm8, ymmword ptr [rsp + 32]",
    "    vpbroadcastd ymm8, dword ptr [rdi + 8]",
    "    vpaddd ymm2, ymm8, ymmword ptr [rsp + 64]",
    "    vpbroadcastd ymm8, dword ptr [rdi + 12]",
    "    vpaddd ymm3, ymm8, ymmword ptr [rsp + 96]",
    "    taaj_chacha_write 0",
    "    vmovdqa ymm0, ymmword ptr [rsp + 160]",
    "    vmovdqa ymm1, ymmword ptr [rsp + 192]",
    "    vmovdqa ymm2, ymmword ptr [rsp + 224]",
    "    vmovdqa ymm3, ymmword ptr [rsp + 256]",
    "    vmovdqa ymm4, ymmword ptr [rsp + 288]",
    "    vmovdqa ymm5, ymmword ptr [rsp + 320]",
    "    vmovdqa ymm6, ymmword ptr [rsp + 352]",
    "    vmovdqa ymm7, ymmword ptr [rsp + 384]",
    "    taaj_chacha_write 32",
    "    vmovdqa ymm0, ymmword ptr [rsp + 128]",
    "    vpaddd ymm0, ymm0, ymmword ptr [rcx + 96]",
    "    vmovdqa ymmword ptr [rsp + 128], ymm0",
    "    add rsi, 512",
    "    sub rdx, 8",
    "    jnz .Ltaaj_chacha_eight",
    "    vpxor ymm0, ymm0, ymm0",
    "    .irp at, 0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384",
    "    vmovdqa ymmword ptr [rsp + \\at], ymm0",
    "    .endr",
    "    vzeroall",
    "    mov rsp, rbp",
    "    pop rbp",
    "    ret",
    // ---- Field arithmetic mod 2^255 - 19 in four 64-bit words (crypto-fast-2),
    // for X25519 where the CPU has BMI2 (MULX) and ADX (ADCX, ADOX): the way
    // OpenSSL's x25519-x86_64 works. A number is any 256-bit value, reduced
    // mod p only at the end (2^256 = 38 mod p). rdi the result (4 words),
    // rsi a, rdx b (mul). The product's rows are added with two carry chains
    // at once (ADCX the low halves, ADOX the high); then the high 256 bits
    // times 38 into the low, the carry out times 38 again, and a last wrap
    // (at most 38) chosen with a mask. No branches; rbx, rbp, r12-r15 kept.
    ".p2align 4",
    ".globl taaj_hw_fe64_mul",
    ".hidden taaj_hw_fe64_mul",
    "taaj_hw_fe64_mul:",
    "    push rbx",
    "    push rbp",
    "    push r12",
    "    push r13",
    "    push r14",
    "    push r15",
    "    mov rcx, rdx",
    "    mov rdx, qword ptr [rcx]",
    "    mulx r9, r8, qword ptr [rsi]",
    "    mulx r10, rax, qword ptr [rsi + 8]",
    "    add r9, rax",
    "    mulx r11, rax, qword ptr [rsi + 16]",
    "    adc r10, rax",
    "    mulx r12, rax, qword ptr [rsi + 24]",
    "    adc r11, rax",
    "    adc r12, 0",
    "    mov rdx, qword ptr [rcx + 8]",
    "    xor ebp, ebp",
    "    mulx rbx, rax, qword ptr [rsi + 0]",
    "    adcx r9, rax",
    "    adox r10, rbx",
    "    mulx rbx, rax, qword ptr [rsi + 8]",
    "    adcx r10, rax",
    "    adox r11, rbx",
    "    mulx rbx, rax, qword ptr [rsi + 16]",
    "    adcx r11, rax",
    "    adox r12, rbx",
    "    mulx r13, rax, qword ptr [rsi + 24]",
    "    adcx r12, rax",
    "    adox r13, rbp",
    "    adcx r13, rbp",
    "    mov rdx, qword ptr [rcx + 16]",
    "    xor ebp, ebp",
    "    mulx rbx, rax, qword ptr [rsi + 0]",
    "    adcx r10, rax",
    "    adox r11, rbx",
    "    mulx rbx, rax, qword ptr [rsi + 8]",
    "    adcx r11, rax",
    "    adox r12, rbx",
    "    mulx rbx, rax, qword ptr [rsi + 16]",
    "    adcx r12, rax",
    "    adox r13, rbx",
    "    mulx r14, rax, qword ptr [rsi + 24]",
    "    adcx r13, rax",
    "    adox r14, rbp",
    "    adcx r14, rbp",
    "    mov rdx, qword ptr [rcx + 24]",
    "    xor ebp, ebp",
    "    mulx rbx, rax, qword ptr [rsi + 0]",
    "    adcx r11, rax",
    "    adox r12, rbx",
    "    mulx rbx, rax, qword ptr [rsi + 8]",
    "    adcx r12, rax",
    "    adox r13, rbx",
    "    mulx rbx, rax, qword ptr [rsi + 16]",
    "    adcx r13, rax",
    "    adox r14, rbx",
    "    mulx r15, rax, qword ptr [rsi + 24]",
    "    adcx r14, rax",
    "    adox r15, rbp",
    "    adcx r15, rbp",
    "    mov edx, 38",
    "    xor ebp, ebp",
    "    mulx rbx, rax, r12",
    "    adcx r8, rax",
    "    adox r9, rbx",
    "    mulx rbx, rax, r13",
    "    adcx r9, rax",
    "    adox r10, rbx",
    "    mulx rbx, rax, r14",
    "    adcx r10, rax",
    "    adox r11, rbx",
    "    mulx r12, rax, r15",
    "    adcx r11, rax",
    "    adox r12, rbp",
    "    adcx r12, rbp",
    "    imul r12, r12, 38",
    "    add r8, r12",
    "    adc r9, 0",
    "    adc r10, 0",
    "    adc r11, 0",
    "    sbb rax, rax",
    "    and eax, 38",
    "    add r8, rax",
    "    mov qword ptr [rdi + 0], r8",
    "    mov qword ptr [rdi + 8], r9",
    "    mov qword ptr [rdi + 16], r10",
    "    mov qword ptr [rdi + 24], r11",
    "    xor eax, eax",
    "    xor ebx, ebx",
    "    xor edx, edx",
    "    xor r8d, r8d",
    "    xor r9d, r9d",
    "    xor r10d, r10d",
    "    xor r11d, r11d",
    "    pop r15",
    "    pop r14",
    "    pop r13",
    "    pop r12",
    "    pop rbp",
    "    pop rbx",
    "    ret",
    // ---- The square: the cross products a_i a_j (i < j) once, doubled with
    // add-with-carry, then the four squares a_i^2 added; then reduced as the
    // product is. rdi the result, rsi a.
    ".p2align 4",
    ".globl taaj_hw_fe64_sqr",
    ".hidden taaj_hw_fe64_sqr",
    "taaj_hw_fe64_sqr:",
    "    push rbx",
    "    push rbp",
    "    push r12",
    "    push r13",
    "    push r14",
    "    push r15",
    "    mov rdx, qword ptr [rsi]",
    "    mulx r10, r9, qword ptr [rsi + 8]",
    "    mulx r11, rax, qword ptr [rsi + 16]",
    "    add r10, rax",
    "    mulx r12, rax, qword ptr [rsi + 24]",
    "    adc r11, rax",
    "    adc r12, 0",
    "    mov rdx, qword ptr [rsi + 8]",
    "    xor ebp, ebp",
    "    mulx rbx, rax, qword ptr [rsi + 16]",
    "    adcx r11, rax",
    "    adox r12, rbx",
    "    mulx r13, rax, qword ptr [rsi + 24]",
    "    adcx r12, rax",
    "    adox r13, rbp",
    "    adcx r13, rbp",
    "    mov rdx, qword ptr [rsi + 16]",
    "    mulx r14, rax, qword ptr [rsi + 24]",
    "    add r13, rax",
    "    adc r14, 0",
    "    xor r15d, r15d",
    "    add r9, r9",
    "    adc r10, r10",
    "    adc r11, r11",
    "    adc r12, r12",
    "    adc r13, r13",
    "    adc r14, r14",
    "    adc r15, 0",
    "    mov rdx, qword ptr [rsi]",
    "    mulx rbx, r8, rdx",
    "    add r9, rbx",
    "    mov rdx, qword ptr [rsi + 8]",
    "    mulx rbx, rax, rdx",
    "    adc r10, rax",
    "    adc r11, rbx",
    "    mov rdx, qword ptr [rsi + 16]",
    "    mulx rbx, rax, rdx",
    "    adc r12, rax",
    "    adc r13, rbx",
    "    mov rdx, qword ptr [rsi + 24]",
    "    mulx rbx, rax, rdx",
    "    adc r14, rax",
    "    adc r15, rbx",
    "    mov edx, 38",
    "    xor ebp, ebp",
    "    mulx rbx, rax, r12",
    "    adcx r8, rax",
    "    adox r9, rbx",
    "    mulx rbx, rax, r13",
    "    adcx r9, rax",
    "    adox r10, rbx",
    "    mulx rbx, rax, r14",
    "    adcx r10, rax",
    "    adox r11, rbx",
    "    mulx r12, rax, r15",
    "    adcx r11, rax",
    "    adox r12, rbp",
    "    adcx r12, rbp",
    "    imul r12, r12, 38",
    "    add r8, r12",
    "    adc r9, 0",
    "    adc r10, 0",
    "    adc r11, 0",
    "    sbb rax, rax",
    "    and eax, 38",
    "    add r8, rax",
    "    mov qword ptr [rdi + 0], r8",
    "    mov qword ptr [rdi + 8], r9",
    "    mov qword ptr [rdi + 16], r10",
    "    mov qword ptr [rdi + 24], r11",
    "    xor eax, eax",
    "    xor ebx, ebx",
    "    xor edx, edx",
    "    xor r8d, r8d",
    "    xor r9d, r9d",
    "    xor r10d, r10d",
    "    xor r11d, r11d",
    "    pop r15",
    "    pop r14",
    "    pop r13",
    "    pop r12",
    "    pop rbp",
    "    pop rbx",
    "    ret",
    // ---- Poly1305, four blocks at a time on AVX2 (crypto-fast-2): rdi
    // the table (`poly1305_table`), rsi h in five 26-bit limbs (u64s,
    // read and written), rdx the blocks, rcx how many groups of four
    // (at least 1). Each of the four 64-bit lanes is a Horner sum of
    // every fourth block, times r^4 a group; the last product is by
    // the lanes' own powers, then the lanes are added. h goes into the
    // first lane with the first block. Limbs of 26 bits, so that
    // vpmuludq (32x32->64) can multiply them: the way OpenSSL's and
    // BoringSSL's poly1305-x86_64 work. ymm15 the 26-bit mask, ymm14
    // 2^24 (the block's 2^128 in the top limb).
    ".macro taaj_poly_mul base",
    "    vpmuludq ymm5, ymm0, ymmword ptr [\\base + 0]",
    "    vpmuludq ymm6, ymm0, ymmword ptr [\\base + 32]",
    "    vpmuludq ymm7, ymm0, ymmword ptr [\\base + 64]",
    "    vpmuludq ymm8, ymm0, ymmword ptr [\\base + 96]",
    "    vpmuludq ymm9, ymm0, ymmword ptr [\\base + 128]",
    "    vpmuludq ymm10, ymm1, ymmword ptr [\\base + 256]",
    "    vpaddq ymm5, ymm5, ymm10",
    "    vpmuludq ymm10, ymm1, ymmword ptr [\\base + 0]",
    "    vpaddq ymm6, ymm6, ymm10",
    "    vpmuludq ymm10, ymm1, ymmword ptr [\\base + 32]",
    "    vpaddq ymm7, ymm7, ymm10",
    "    vpmuludq ymm10, ymm1, ymmword ptr [\\base + 64]",
    "    vpaddq ymm8, ymm8, ymm10",
    "    vpmuludq ymm10, ymm1, ymmword ptr [\\base + 96]",
    "    vpaddq ymm9, ymm9, ymm10",
    "    vpmuludq ymm10, ymm2, ymmword ptr [\\base + 224]",
    "    vpaddq ymm5, ymm5, ymm10",
    "    vpmuludq ymm10, ymm2, ymmword ptr [\\base + 256]",
    "    vpaddq ymm6, ymm6, ymm10",
    "    vpmuludq ymm10, ymm2, ymmword ptr [\\base + 0]",
    "    vpaddq ymm7, ymm7, ymm10",
    "    vpmuludq ymm10, ymm2, ymmword ptr [\\base + 32]",
    "    vpaddq ymm8, ymm8, ymm10",
    "    vpmuludq ymm10, ymm2, ymmword ptr [\\base + 64]",
    "    vpaddq ymm9, ymm9, ymm10",
    "    vpmuludq ymm10, ymm3, ymmword ptr [\\base + 192]",
    "    vpaddq ymm5, ymm5, ymm10",
    "    vpmuludq ymm10, ymm3, ymmword ptr [\\base + 224]",
    "    vpaddq ymm6, ymm6, ymm10",
    "    vpmuludq ymm10, ymm3, ymmword ptr [\\base + 256]",
    "    vpaddq ymm7, ymm7, ymm10",
    "    vpmuludq ymm10, ymm3, ymmword ptr [\\base + 0]",
    "    vpaddq ymm8, ymm8, ymm10",
    "    vpmuludq ymm10, ymm3, ymmword ptr [\\base + 32]",
    "    vpaddq ymm9, ymm9, ymm10",
    "    vpmuludq ymm10, ymm4, ymmword ptr [\\base + 160]",
    "    vpaddq ymm5, ymm5, ymm10",
    "    vpmuludq ymm10, ymm4, ymmword ptr [\\base + 192]",
    "    vpaddq ymm6, ymm6, ymm10",
    "    vpmuludq ymm10, ymm4, ymmword ptr [\\base + 224]",
    "    vpaddq ymm7, ymm7, ymm10",
    "    vpmuludq ymm10, ymm4, ymmword ptr [\\base + 256]",
    "    vpaddq ymm8, ymm8, ymm10",
    "    vpmuludq ymm10, ymm4, ymmword ptr [\\base + 0]",
    "    vpaddq ymm9, ymm9, ymm10",
    ".endm",
    ".macro taaj_poly_carry",
    "    vpsrlq ymm10, ymm8, 26",
    "    vpand ymm8, ymm8, ymm15",
    "    vpaddq ymm9, ymm9, ymm10",
    "    vpsrlq ymm10, ymm5, 26",
    "    vpand ymm5, ymm5, ymm15",
    "    vpaddq ymm6, ymm6, ymm10",
    "    vpsrlq ymm10, ymm9, 26",
    "    vpand ymm9, ymm9, ymm15",
    "    vpsllq ymm11, ymm10, 2",
    "    vpaddq ymm10, ymm10, ymm11",
    "    vpaddq ymm5, ymm5, ymm10",
    "    vpsrlq ymm10, ymm6, 26",
    "    vpand ymm6, ymm6, ymm15",
    "    vpaddq ymm7, ymm7, ymm10",
    "    vpsrlq ymm10, ymm7, 26",
    "    vpand ymm7, ymm7, ymm15",
    "    vpaddq ymm8, ymm8, ymm10",
    "    vpsrlq ymm10, ymm5, 26",
    "    vpand ymm5, ymm5, ymm15",
    "    vpaddq ymm6, ymm6, ymm10",
    "    vpsrlq ymm10, ymm8, 26",
    "    vpand ymm8, ymm8, ymm15",
    "    vpaddq ymm9, ymm9, ymm10",
    ".endm",
    ".macro taaj_poly_message",
    "    vmovdqu ymm12, ymmword ptr [rdx]",
    "    vmovdqu ymm13, ymmword ptr [rdx + 32]",
    "    vpunpckhqdq ymm11, ymm12, ymm13",
    "    vpunpcklqdq ymm12, ymm12, ymm13",
    "    vpand ymm5, ymm12, ymm15",
    "    vpsrlq ymm6, ymm12, 26",
    "    vpand ymm6, ymm6, ymm15",
    "    vpsrlq ymm7, ymm12, 52",
    "    vpsllq ymm8, ymm11, 12",
    "    vpor ymm7, ymm7, ymm8",
    "    vpand ymm7, ymm7, ymm15",
    "    vpsrlq ymm8, ymm11, 14",
    "    vpand ymm8, ymm8, ymm15",
    "    vpsrlq ymm9, ymm11, 40",
    "    vpor ymm9, ymm9, ymm14",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_poly1305",
    ".hidden taaj_hw_poly1305",
    "taaj_hw_poly1305:",
    "    vmovdqu ymm15, ymmword ptr [rdi + 576]",
    "    vmovdqu ymm14, ymmword ptr [rdi + 608]",
    "    vmovq xmm0, qword ptr [rsi + 0]",
    "    vmovq xmm1, qword ptr [rsi + 8]",
    "    vmovq xmm2, qword ptr [rsi + 16]",
    "    vmovq xmm3, qword ptr [rsi + 24]",
    "    vmovq xmm4, qword ptr [rsi + 32]",
    "    taaj_poly_message",
    "    vpaddq ymm0, ymm0, ymm5",
    "    vpaddq ymm1, ymm1, ymm6",
    "    vpaddq ymm2, ymm2, ymm7",
    "    vpaddq ymm3, ymm3, ymm8",
    "    vpaddq ymm4, ymm4, ymm9",
    "    dec rcx",
    "    jz .Ltaaj_poly_last",
    ".Ltaaj_poly_group:",
    "    add rdx, 64",
    "    taaj_poly_mul rdi",
    "    taaj_poly_carry",
    "    vmovdqa ymm0, ymm5",
    "    vmovdqa ymm1, ymm6",
    "    vmovdqa ymm2, ymm7",
    "    vmovdqa ymm3, ymm8",
    "    vmovdqa ymm4, ymm9",
    "    taaj_poly_message",
    "    vpaddq ymm0, ymm0, ymm5",
    "    vpaddq ymm1, ymm1, ymm6",
    "    vpaddq ymm2, ymm2, ymm7",
    "    vpaddq ymm3, ymm3, ymm8",
    "    vpaddq ymm4, ymm4, ymm9",
    "    dec rcx",
    "    jnz .Ltaaj_poly_group",
    ".Ltaaj_poly_last:",
    "    lea rax, [rdi + 288]",
    "    taaj_poly_mul rax",
    "    vextracti128 xmm10, ymm5, 1",
    "    vpaddq xmm5, xmm5, xmm10",
    "    vpshufd xmm10, xmm5, 0x4e",
    "    vpaddq xmm5, xmm5, xmm10",
    "    vextracti128 xmm10, ymm6, 1",
    "    vpaddq xmm6, xmm6, xmm10",
    "    vpshufd xmm10, xmm6, 0x4e",
    "    vpaddq xmm6, xmm6, xmm10",
    "    vextracti128 xmm10, ymm7, 1",
    "    vpaddq xmm7, xmm7, xmm10",
    "    vpshufd xmm10, xmm7, 0x4e",
    "    vpaddq xmm7, xmm7, xmm10",
    "    vextracti128 xmm10, ymm8, 1",
    "    vpaddq xmm8, xmm8, xmm10",
    "    vpshufd xmm10, xmm8, 0x4e",
    "    vpaddq xmm8, xmm8, xmm10",
    "    vextracti128 xmm10, ymm9, 1",
    "    vpaddq xmm9, xmm9, xmm10",
    "    vpshufd xmm10, xmm9, 0x4e",
    "    vpaddq xmm9, xmm9, xmm10",
    "    taaj_poly_carry",
    "    vmovq qword ptr [rsi + 0], xmm5",
    "    vmovq qword ptr [rsi + 8], xmm6",
    "    vmovq qword ptr [rsi + 16], xmm7",
    "    vmovq qword ptr [rsi + 24], xmm8",
    "    vmovq qword ptr [rsi + 32], xmm9",
    "    vzeroall",
    "    ret",
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn taaj_hw_aes_encrypt(keys: *const u8, rounds: usize, blocks: *mut u8, count: usize);
    fn taaj_hw_aes_decrypt(keys: *const u8, rounds: usize, block: *mut u8);
    fn taaj_hw_clmul(a: *const u128, b: *const u128, out: *mut [u128; 3]);
    fn taaj_hw_sha256(state: *mut u32, blocks: *const u8, count: usize, k: *const u32);
    fn taaj_hw_sha512(state: *mut u64, blocks: *const u8, count: usize, k: *const u64);
    fn taaj_hw_chacha20(state: *const u32, data: *mut u8, blocks: usize, constants: *const u8);
    fn taaj_hw_ghash(table: *const u128, y: *mut u128, blocks: *const u8, count: usize);
    fn taaj_hw_aes_ctr32(keys: *const u8, rounds: usize, counter: *const u8, data: *mut u8, count: usize);
    fn taaj_hw_aes_subword(word: u32) -> u32;
}

// AArch64's routines (k181-a64-1). AAPCS64: arguments in x0-x3; x4, x5,
// v0-v7 and v16-v31 free to use; v8-v15's low halves the caller's, so
// SHA-512, which needs every register, keeps them on the stack. Bytes
// are loaded as bytes (`.16b`): a block may start anywhere. (In
// `global_asm!`, `{{` and `}}` are a brace.) Not with TheTaaJ's std,
// whose libc.a has them (as x86_64's above).
#[cfg(all(target_arch = "aarch64", not(target_os = "taaj")))]
core::arch::global_asm!(
    ".arch_extension aes",
    ".arch_extension sha2",
    ".arch_extension sha3",
    // ---- AES: x0 round keys, x1 rounds (10, 12 or 14), x2 blocks, x3
    // how many. AESE is AddRoundKey, SubBytes and ShiftRows, AESMC
    // MixColumns: rounds - 1 of both, AESE with the next to last key, an
    // EOR with the last. Four blocks at a time, then one at a time.
    ".text",
    ".p2align 4",
    ".globl taaj_hw_aes_encrypt",
    ".hidden taaj_hw_aes_encrypt",
    "taaj_hw_aes_encrypt:",
    "    cbz x3, .Ltaaj_a64_aes_done",
    "    cmp x3, #4",
    "    b.lo .Ltaaj_a64_aes_block",
    ".Ltaaj_a64_aes_four:",
    "    ld1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x2]",
    "    mov x4, x0",
    "    sub x5, x1, #1",
    ".Ltaaj_a64_aes_four_round:",
    "    ld1 {{v4.16b}}, [x4], #16",
    "    aese v0.16b, v4.16b",
    "    aesmc v0.16b, v0.16b",
    "    aese v1.16b, v4.16b",
    "    aesmc v1.16b, v1.16b",
    "    aese v2.16b, v4.16b",
    "    aesmc v2.16b, v2.16b",
    "    aese v3.16b, v4.16b",
    "    aesmc v3.16b, v3.16b",
    "    subs x5, x5, #1",
    "    b.ne .Ltaaj_a64_aes_four_round",
    "    ld1 {{v4.16b, v5.16b}}, [x4]",
    "    aese v0.16b, v4.16b",
    "    eor v0.16b, v0.16b, v5.16b",
    "    aese v1.16b, v4.16b",
    "    eor v1.16b, v1.16b, v5.16b",
    "    aese v2.16b, v4.16b",
    "    eor v2.16b, v2.16b, v5.16b",
    "    aese v3.16b, v4.16b",
    "    eor v3.16b, v3.16b, v5.16b",
    "    st1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x2], #64",
    "    sub x3, x3, #4",
    "    cmp x3, #4",
    "    b.hs .Ltaaj_a64_aes_four",
    "    cbz x3, .Ltaaj_a64_aes_done",
    ".Ltaaj_a64_aes_block:",
    "    ld1 {{v0.16b}}, [x2]",
    "    mov x4, x0",
    "    sub x5, x1, #1",
    ".Ltaaj_a64_aes_round:",
    "    ld1 {{v4.16b}}, [x4], #16",
    "    aese v0.16b, v4.16b",
    "    aesmc v0.16b, v0.16b",
    "    subs x5, x5, #1",
    "    b.ne .Ltaaj_a64_aes_round",
    "    ld1 {{v4.16b, v5.16b}}, [x4]",
    "    aese v0.16b, v4.16b",
    "    eor v0.16b, v0.16b, v5.16b",
    "    st1 {{v0.16b}}, [x2], #16",
    "    subs x3, x3, #1",
    "    b.ne .Ltaaj_a64_aes_block",
    ".Ltaaj_a64_aes_done:",
    "    movi v0.16b, #0",
    "    movi v1.16b, #0",
    "    movi v2.16b, #0",
    "    movi v3.16b, #0",
    "    movi v4.16b, #0",
    "    movi v5.16b, #0",
    "    ret",
    // ---- AES decryption of one block: x0 round keys, x1 rounds, x2 the
    // block. AESD is AddRoundKey, InvSubBytes and InvShiftRows, AESIMC
    // InvMixColumns: AESD with the last key; then for each key back to
    // the second, InvMixColumns of the state and AESD with that key's
    // InvMixColumns (the equivalent inverse cipher); an EOR with the
    // first.
    ".p2align 4",
    ".globl taaj_hw_aes_decrypt",
    ".hidden taaj_hw_aes_decrypt",
    "taaj_hw_aes_decrypt:",
    "    add x4, x0, x1, lsl #4",
    "    ld1 {{v0.16b}}, [x2]",
    "    ld1 {{v4.16b}}, [x4]",
    "    aesd v0.16b, v4.16b",
    "    sub x5, x1, #1",
    ".Ltaaj_a64_aes_dec_round:",
    "    sub x4, x4, #16",
    "    ld1 {{v4.16b}}, [x4]",
    "    aesimc v4.16b, v4.16b",
    "    aesimc v0.16b, v0.16b",
    "    aesd v0.16b, v4.16b",
    "    subs x5, x5, #1",
    "    b.ne .Ltaaj_a64_aes_dec_round",
    "    ld1 {{v4.16b}}, [x0]",
    "    eor v0.16b, v0.16b, v4.16b",
    "    st1 {{v0.16b}}, [x2]",
    "    movi v0.16b, #0",
    "    movi v4.16b, #0",
    "    ret",
    // ---- The four carry-less products of two 128-bit values: x0 a, x1
    // b, x2 out: a0 b0, a0 b1 + a1 b0, a1 b1 (each value's low half in
    // lane 0, as it is in memory).
    ".p2align 4",
    ".globl taaj_hw_clmul",
    ".hidden taaj_hw_clmul",
    "taaj_hw_clmul:",
    "    ld1 {{v0.16b}}, [x0]",
    "    ld1 {{v1.16b}}, [x1]",
    "    ext v2.16b, v1.16b, v1.16b, #8",
    "    pmull v16.1q, v0.1d, v1.1d",
    "    pmull2 v18.1q, v0.2d, v1.2d",
    "    pmull v3.1q, v0.1d, v2.1d",
    "    pmull2 v17.1q, v0.2d, v2.2d",
    "    eor v17.16b, v17.16b, v3.16b",
    "    st1 {{v16.16b, v17.16b, v18.16b}}, [x2]",
    "    movi v0.16b, #0",
    "    movi v1.16b, #0",
    "    movi v2.16b, #0",
    "    movi v3.16b, #0",
    "    movi v16.16b, #0",
    "    movi v17.16b, #0",
    "    movi v18.16b, #0",
    "    ret",
    // ---- SHA-256: x0 state (a..h), x1 blocks, x2 how many, x3 K. v0 =
    // a b c d, v1 = e f g h, as they are in memory; v2, v3 the state the
    // block began with. Four rounds use four message words plus their
    // constants (v7) and the state's first half as it was (v6); the
    // message's 16 words are v16-v19, each replaced by the next four
    // once used: SHA256SU0 with the four after it, SHA256SU1 with the
    // last eight.
    ".macro taaj_a64_sha256_rounds m",
    "    ld1 {{v7.4s}}, [x4], #16",
    "    add v7.4s, v\\m\\().4s, v7.4s",
    "    mov v6.16b, v0.16b",
    "    sha256h q0, q1, v7.4s",
    "    sha256h2 q1, q6, v7.4s",
    ".endm",
    ".macro taaj_a64_sha256_schedule a, b, c, d",
    "    sha256su0 v\\a\\().4s, v\\b\\().4s",
    "    sha256su1 v\\a\\().4s, v\\c\\().4s, v\\d\\().4s",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_sha256",
    ".hidden taaj_hw_sha256",
    "taaj_hw_sha256:",
    "    cbz x2, .Ltaaj_a64_sha256_none",
    "    ld1 {{v0.4s, v1.4s}}, [x0]",
    ".Ltaaj_a64_sha256_block:",
    "    ld1 {{v16.16b, v17.16b, v18.16b, v19.16b}}, [x1], #64",
    "    rev32 v16.16b, v16.16b",
    "    rev32 v17.16b, v17.16b",
    "    rev32 v18.16b, v18.16b",
    "    rev32 v19.16b, v19.16b",
    "    mov v2.16b, v0.16b",
    "    mov v3.16b, v1.16b",
    "    mov x4, x3",
    "    taaj_a64_sha256_rounds 16",
    "    taaj_a64_sha256_rounds 17",
    "    taaj_a64_sha256_rounds 18",
    "    taaj_a64_sha256_rounds 19",
    "    .rept 3",
    "    taaj_a64_sha256_schedule 16, 17, 18, 19",
    "    taaj_a64_sha256_rounds 16",
    "    taaj_a64_sha256_schedule 17, 18, 19, 16",
    "    taaj_a64_sha256_rounds 17",
    "    taaj_a64_sha256_schedule 18, 19, 16, 17",
    "    taaj_a64_sha256_rounds 18",
    "    taaj_a64_sha256_schedule 19, 16, 17, 18",
    "    taaj_a64_sha256_rounds 19",
    "    .endr",
    "    add v0.4s, v0.4s, v2.4s",
    "    add v1.4s, v1.4s, v3.4s",
    "    subs x2, x2, #1",
    "    b.ne .Ltaaj_a64_sha256_block",
    "    st1 {{v0.4s, v1.4s}}, [x0]",
    "    movi v0.16b, #0",
    "    movi v1.16b, #0",
    "    movi v2.16b, #0",
    "    movi v3.16b, #0",
    "    movi v6.16b, #0",
    "    movi v7.16b, #0",
    "    movi v16.16b, #0",
    "    movi v17.16b, #0",
    "    movi v18.16b, #0",
    "    movi v19.16b, #0",
    ".Ltaaj_a64_sha256_none:",
    "    ret",
    // ---- SHA-512: x0 state (a..h), x1 blocks, x2 how many, x3 K. Two
    // rounds at a time: SHA512H and SHA512H2 on the state in pairs (ab,
    // cd, ef, gh), which move one place through five registers, v0-v4,
    // each two rounds - back where they began after 80 (the plan of
    // Linux's sha512-ce-core.S). v8-v11 the state the block began
    // with; the message's 16 words v12-v19 in pairs; the constants'
    // pairs in v20-v31, the first four loaded once, the rest as the
    // rounds go. i0-i4: the five state registers this time; rc0 this
    // pair's constants, rc1 the register to load four pairs ahead (none
    // near the end); in0 this pair's message words, replaced by the
    // pair eight on (SHA512SU0 with in1, SHA512SU1 with in2 and W[t-7]
    // W[t-6] from in3 and in4) - none for the last 16 rounds.
    ".macro taaj_a64_sha512_dround i0, i1, i2, i3, i4, rc0, rc1, in0, in1, in2, in3, in4",
    "    .ifnb \\rc1",
    "    ld1 {{v\\rc1\\().2d}}, [x4], #16",
    "    .endif",
    "    add v5.2d, v\\rc0\\().2d, v\\in0\\().2d",
    "    ext v6.16b, v\\i2\\().16b, v\\i3\\().16b, #8",
    "    ext v5.16b, v5.16b, v5.16b, #8",
    "    ext v7.16b, v\\i1\\().16b, v\\i2\\().16b, #8",
    "    add v\\i3\\().2d, v\\i3\\().2d, v5.2d",
    "    .ifnb \\in1",
    "    ext v5.16b, v\\in3\\().16b, v\\in4\\().16b, #8",
    "    sha512su0 v\\in0\\().2d, v\\in1\\().2d",
    "    .endif",
    "    sha512h q\\i3, q6, v7.2d",
    "    .ifnb \\in1",
    "    sha512su1 v\\in0\\().2d, v\\in2\\().2d, v5.2d",
    "    .endif",
    "    add v\\i4\\().2d, v\\i1\\().2d, v\\i3\\().2d",
    "    sha512h2 q\\i3, q\\i1, v\\i0\\().2d",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_sha512",
    ".hidden taaj_hw_sha512",
    "taaj_hw_sha512:",
    "    cbz x2, .Ltaaj_a64_sha512_none",
    "    stp d8, d9, [sp, #-64]!",
    "    stp d10, d11, [sp, #16]",
    "    stp d12, d13, [sp, #32]",
    "    stp d14, d15, [sp, #48]",
    "    ld1 {{v8.2d, v9.2d, v10.2d, v11.2d}}, [x0]",
    "    ld1 {{v20.2d, v21.2d, v22.2d, v23.2d}}, [x3], #64",
    ".Ltaaj_a64_sha512_block:",
    "    ld1 {{v12.16b, v13.16b, v14.16b, v15.16b}}, [x1], #64",
    "    ld1 {{v16.16b, v17.16b, v18.16b, v19.16b}}, [x1], #64",
    "    rev64 v12.16b, v12.16b",
    "    rev64 v13.16b, v13.16b",
    "    rev64 v14.16b, v14.16b",
    "    rev64 v15.16b, v15.16b",
    "    rev64 v16.16b, v16.16b",
    "    rev64 v17.16b, v17.16b",
    "    rev64 v18.16b, v18.16b",
    "    rev64 v19.16b, v19.16b",
    "    mov x4, x3",
    "    mov v0.16b, v8.16b",
    "    mov v1.16b, v9.16b",
    "    mov v2.16b, v10.16b",
    "    mov v3.16b, v11.16b",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 20, 24, 12, 13, 19, 16, 17",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 21, 25, 13, 14, 12, 17, 18",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 22, 26, 14, 15, 13, 18, 19",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 23, 27, 15, 16, 14, 19, 12",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 24, 28, 16, 17, 15, 12, 13",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 25, 29, 17, 18, 16, 13, 14",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 26, 30, 18, 19, 17, 14, 15",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 27, 31, 19, 12, 18, 15, 16",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 28, 24, 12, 13, 19, 16, 17",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 29, 25, 13, 14, 12, 17, 18",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 30, 26, 14, 15, 13, 18, 19",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 31, 27, 15, 16, 14, 19, 12",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 24, 28, 16, 17, 15, 12, 13",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 25, 29, 17, 18, 16, 13, 14",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 26, 30, 18, 19, 17, 14, 15",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 27, 31, 19, 12, 18, 15, 16",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 28, 24, 12, 13, 19, 16, 17",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 29, 25, 13, 14, 12, 17, 18",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 30, 26, 14, 15, 13, 18, 19",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 31, 27, 15, 16, 14, 19, 12",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 24, 28, 16, 17, 15, 12, 13",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 25, 29, 17, 18, 16, 13, 14",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 26, 30, 18, 19, 17, 14, 15",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 27, 31, 19, 12, 18, 15, 16",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 28, 24, 12, 13, 19, 16, 17",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 29, 25, 13, 14, 12, 17, 18",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 30, 26, 14, 15, 13, 18, 19",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 31, 27, 15, 16, 14, 19, 12",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 24, 28, 16, 17, 15, 12, 13",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 25, 29, 17, 18, 16, 13, 14",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 26, 30, 18, 19, 17, 14, 15",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 27, 31, 19, 12, 18, 15, 16",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 28, 24, 12",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 29, 25, 13",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 30, 26, 14",
    "    taaj_a64_sha512_dround 0, 1, 2, 3, 4, 31, 27, 15",
    "    taaj_a64_sha512_dround 3, 0, 4, 2, 1, 24, , 16",
    "    taaj_a64_sha512_dround 2, 3, 1, 4, 0, 25, , 17",
    "    taaj_a64_sha512_dround 4, 2, 0, 1, 3, 26, , 18",
    "    taaj_a64_sha512_dround 1, 4, 3, 0, 2, 27, , 19",
    "    add v8.2d, v8.2d, v0.2d",
    "    add v9.2d, v9.2d, v1.2d",
    "    add v10.2d, v10.2d, v2.2d",
    "    add v11.2d, v11.2d, v3.2d",
    "    subs x2, x2, #1",
    "    b.ne .Ltaaj_a64_sha512_block",
    "    st1 {{v8.2d, v9.2d, v10.2d, v11.2d}}, [x0]",
    // Every register used cleared (v8-v15 whole), then v8-v15's low
    // halves given back.
    "    .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31",
    "    movi v\\n\\().16b, #0",
    "    .endr",
    "    ldp d14, d15, [sp, #48]",
    "    ldp d12, d13, [sp, #32]",
    "    ldp d10, d11, [sp, #16]",
    "    ldp d8, d9, [sp], #64",
    ".Ltaaj_a64_sha512_none:",
    "    ret",
    // ---- The S-box on a word's four bytes (crypto-fast-1): w0 the word
    // and the answer.
    ".p2align 4",
    ".globl taaj_hw_aes_subword",
    ".hidden taaj_hw_aes_subword",
    "taaj_hw_aes_subword:",
    "    dup v0.4s, w0",
    "    movi v1.16b, #0",
    "    aese v0.16b, v1.16b",
    "    umov w0, v0.s[0]",
    "    movi v0.16b, #0",
    "    ret",
    // ---- GHASH over whole blocks (crypto-fast-1): x0 the key's table,
    // x1 Y, x2 the blocks, x3 how many - x86_64's taaj_hw_ghash, with
    // PMULL and PMULL2, EXT for the 64-bit moves; v31 is zero.
    // ---- AES-CTR with a 32-bit counter (crypto-fast-1): x0 round keys,
    // x1 rounds, x2 the first counter block, x3 the data, x4 how many
    // whole blocks - x86_64's taaj_hw_aes_ctr32, four blocks at a time.
    ".p2align 4",
    ".globl taaj_hw_ghash",
    ".hidden taaj_hw_ghash",
    "taaj_hw_ghash:",
    "    ldr q0, [x1]",
    "    movi v31.16b, #0",
    "    cmp x3, #8",
    "    b.lo .Ltaaj_a64_ghash_one",
    ".Ltaaj_a64_ghash_eight:",
    "    movi v20.16b, #0",
    "    movi v21.16b, #0",
    "    movi v22.16b, #0",
    "    ldr q1, [x2, #0]",
    "    rev64 v1.16b, v1.16b",
    "    ext v1.16b, v1.16b, v1.16b, #8",
    "    eor v1.16b, v1.16b, v0.16b",
    "    ldr q17, [x0, #0]",
    "    ldr q18, [x0, #128]",
    "    pmull v19.1q, v1.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v1.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v1.16b, v1.16b, #8",
    "    eor v19.16b, v19.16b, v1.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q2, [x2, #16]",
    "    rev64 v2.16b, v2.16b",
    "    ext v2.16b, v2.16b, v2.16b, #8",
    "    ldr q17, [x0, #16]",
    "    ldr q18, [x0, #144]",
    "    pmull v19.1q, v2.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v2.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v2.16b, v2.16b, #8",
    "    eor v19.16b, v19.16b, v2.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q3, [x2, #32]",
    "    rev64 v3.16b, v3.16b",
    "    ext v3.16b, v3.16b, v3.16b, #8",
    "    ldr q17, [x0, #32]",
    "    ldr q18, [x0, #160]",
    "    pmull v19.1q, v3.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v3.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v3.16b, v3.16b, #8",
    "    eor v19.16b, v19.16b, v3.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q4, [x2, #48]",
    "    rev64 v4.16b, v4.16b",
    "    ext v4.16b, v4.16b, v4.16b, #8",
    "    ldr q17, [x0, #48]",
    "    ldr q18, [x0, #176]",
    "    pmull v19.1q, v4.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v4.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v4.16b, v4.16b, #8",
    "    eor v19.16b, v19.16b, v4.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q5, [x2, #64]",
    "    rev64 v5.16b, v5.16b",
    "    ext v5.16b, v5.16b, v5.16b, #8",
    "    ldr q17, [x0, #64]",
    "    ldr q18, [x0, #192]",
    "    pmull v19.1q, v5.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v5.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v5.16b, v5.16b, #8",
    "    eor v19.16b, v19.16b, v5.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q6, [x2, #80]",
    "    rev64 v6.16b, v6.16b",
    "    ext v6.16b, v6.16b, v6.16b, #8",
    "    ldr q17, [x0, #80]",
    "    ldr q18, [x0, #208]",
    "    pmull v19.1q, v6.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v6.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v6.16b, v6.16b, #8",
    "    eor v19.16b, v19.16b, v6.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q7, [x2, #96]",
    "    rev64 v7.16b, v7.16b",
    "    ext v7.16b, v7.16b, v7.16b, #8",
    "    ldr q17, [x0, #96]",
    "    ldr q18, [x0, #224]",
    "    pmull v19.1q, v7.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v7.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v7.16b, v7.16b, #8",
    "    eor v19.16b, v19.16b, v7.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    ldr q27, [x2, #112]",
    "    rev64 v27.16b, v27.16b",
    "    ext v27.16b, v27.16b, v27.16b, #8",
    "    ldr q17, [x0, #112]",
    "    ldr q18, [x0, #240]",
    "    pmull v19.1q, v27.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v27.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v27.16b, v27.16b, #8",
    "    eor v19.16b, v19.16b, v27.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    eor v22.16b, v22.16b, v20.16b",
    "    eor v22.16b, v22.16b, v21.16b",
    "    ext v23.16b, v31.16b, v22.16b, #8",
    "    ext v24.16b, v22.16b, v31.16b, #8",
    "    eor v20.16b, v20.16b, v23.16b",
    "    eor v21.16b, v21.16b, v24.16b",
    "    ushr v23.2d, v20.2d, #63",
    "    ushr v24.2d, v21.2d, #63",
    "    shl v20.2d, v20.2d, #1",
    "    shl v21.2d, v21.2d, #1",
    "    ext v25.16b, v31.16b, v23.16b, #8",
    "    orr v20.16b, v20.16b, v25.16b",
    "    ext v25.16b, v23.16b, v31.16b, #8",
    "    orr v21.16b, v21.16b, v25.16b",
    "    ext v25.16b, v31.16b, v24.16b, #8",
    "    orr v21.16b, v21.16b, v25.16b",
    "    shl v23.2d, v20.2d, #63",
    "    shl v24.2d, v20.2d, #62",
    "    shl v25.2d, v20.2d, #57",
    "    eor v23.16b, v23.16b, v24.16b",
    "    eor v23.16b, v23.16b, v25.16b",
    "    ext v23.16b, v31.16b, v23.16b, #8",
    "    eor v20.16b, v20.16b, v23.16b",
    "    ushr v23.2d, v20.2d, #1",
    "    ushr v24.2d, v20.2d, #2",
    "    ushr v25.2d, v20.2d, #7",
    "    eor v23.16b, v23.16b, v24.16b",
    "    eor v23.16b, v23.16b, v25.16b",
    "    shl v24.2d, v20.2d, #63",
    "    shl v25.2d, v20.2d, #62",
    "    shl v26.2d, v20.2d, #57",
    "    eor v24.16b, v24.16b, v25.16b",
    "    eor v24.16b, v24.16b, v26.16b",
    "    ext v24.16b, v24.16b, v31.16b, #8",
    "    eor v23.16b, v23.16b, v24.16b",
    "    eor v21.16b, v21.16b, v20.16b",
    "    eor v0.16b, v21.16b, v23.16b",
    "    add x2, x2, #128",
    "    sub x3, x3, #8",
    "    cmp x3, #8",
    "    b.hs .Ltaaj_a64_ghash_eight",
    ".Ltaaj_a64_ghash_one:",
    "    cbz x3, .Ltaaj_a64_ghash_done",
    ".Ltaaj_a64_ghash_block:",
    "    movi v20.16b, #0",
    "    movi v21.16b, #0",
    "    movi v22.16b, #0",
    "    ldr q1, [x2, #0]",
    "    rev64 v1.16b, v1.16b",
    "    ext v1.16b, v1.16b, v1.16b, #8",
    "    eor v1.16b, v1.16b, v0.16b",
    "    ldr q17, [x0, #112]",
    "    ldr q18, [x0, #240]",
    "    pmull v19.1q, v1.1d, v17.1d",
    "    eor v20.16b, v20.16b, v19.16b",
    "    pmull2 v19.1q, v1.2d, v17.2d",
    "    eor v21.16b, v21.16b, v19.16b",
    "    ext v19.16b, v1.16b, v1.16b, #8",
    "    eor v19.16b, v19.16b, v1.16b",
    "    pmull v19.1q, v19.1d, v18.1d",
    "    eor v22.16b, v22.16b, v19.16b",
    "    eor v22.16b, v22.16b, v20.16b",
    "    eor v22.16b, v22.16b, v21.16b",
    "    ext v23.16b, v31.16b, v22.16b, #8",
    "    ext v24.16b, v22.16b, v31.16b, #8",
    "    eor v20.16b, v20.16b, v23.16b",
    "    eor v21.16b, v21.16b, v24.16b",
    "    ushr v23.2d, v20.2d, #63",
    "    ushr v24.2d, v21.2d, #63",
    "    shl v20.2d, v20.2d, #1",
    "    shl v21.2d, v21.2d, #1",
    "    ext v25.16b, v31.16b, v23.16b, #8",
    "    orr v20.16b, v20.16b, v25.16b",
    "    ext v25.16b, v23.16b, v31.16b, #8",
    "    orr v21.16b, v21.16b, v25.16b",
    "    ext v25.16b, v31.16b, v24.16b, #8",
    "    orr v21.16b, v21.16b, v25.16b",
    "    shl v23.2d, v20.2d, #63",
    "    shl v24.2d, v20.2d, #62",
    "    shl v25.2d, v20.2d, #57",
    "    eor v23.16b, v23.16b, v24.16b",
    "    eor v23.16b, v23.16b, v25.16b",
    "    ext v23.16b, v31.16b, v23.16b, #8",
    "    eor v20.16b, v20.16b, v23.16b",
    "    ushr v23.2d, v20.2d, #1",
    "    ushr v24.2d, v20.2d, #2",
    "    ushr v25.2d, v20.2d, #7",
    "    eor v23.16b, v23.16b, v24.16b",
    "    eor v23.16b, v23.16b, v25.16b",
    "    shl v24.2d, v20.2d, #63",
    "    shl v25.2d, v20.2d, #62",
    "    shl v26.2d, v20.2d, #57",
    "    eor v24.16b, v24.16b, v25.16b",
    "    eor v24.16b, v24.16b, v26.16b",
    "    ext v24.16b, v24.16b, v31.16b, #8",
    "    eor v23.16b, v23.16b, v24.16b",
    "    eor v21.16b, v21.16b, v20.16b",
    "    eor v0.16b, v21.16b, v23.16b",
    "    add x2, x2, #16",
    "    subs x3, x3, #1",
    "    b.ne .Ltaaj_a64_ghash_block",
    ".Ltaaj_a64_ghash_done:",
    "    str q0, [x1]",
    "    .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31",
    "    movi v\\n\\().16b, #0",
    "    .endr",
    "    ret",
    ".p2align 4",
    ".globl taaj_hw_aes_ctr32",
    ".hidden taaj_hw_aes_ctr32",
    "taaj_hw_aes_ctr32:",
    "    cbz x4, .Ltaaj_a64_ctr_done",
    "    ldr q30, [x2]",
    "    ldr w5, [x2, #12]",
    "    rev w5, w5",
    "    cmp x4, #4",
    "    b.lo .Ltaaj_a64_ctr_block",
    ".Ltaaj_a64_ctr_four:",
    "    mov v0.16b, v30.16b",
    "    add w6, w5, #0",
    "    rev w6, w6",
    "    mov v0.s[3], w6",
    "    mov v1.16b, v30.16b",
    "    add w6, w5, #1",
    "    rev w6, w6",
    "    mov v1.s[3], w6",
    "    mov v2.16b, v30.16b",
    "    add w6, w5, #2",
    "    rev w6, w6",
    "    mov v2.s[3], w6",
    "    mov v3.16b, v30.16b",
    "    add w6, w5, #3",
    "    rev w6, w6",
    "    mov v3.s[3], w6",
    "    add w5, w5, #4",
    "    mov x6, x0",
    "    sub x7, x1, #1",
    ".Ltaaj_a64_ctr_four_round:",
    "    ld1 {{v4.16b}}, [x6], #16",
    "    aese v0.16b, v4.16b",
    "    aesmc v0.16b, v0.16b",
    "    aese v1.16b, v4.16b",
    "    aesmc v1.16b, v1.16b",
    "    aese v2.16b, v4.16b",
    "    aesmc v2.16b, v2.16b",
    "    aese v3.16b, v4.16b",
    "    aesmc v3.16b, v3.16b",
    "    subs x7, x7, #1",
    "    b.ne .Ltaaj_a64_ctr_four_round",
    "    ld1 {{v4.16b, v5.16b}}, [x6]",
    "    aese v0.16b, v4.16b",
    "    eor v0.16b, v0.16b, v5.16b",
    "    aese v1.16b, v4.16b",
    "    eor v1.16b, v1.16b, v5.16b",
    "    aese v2.16b, v4.16b",
    "    eor v2.16b, v2.16b, v5.16b",
    "    aese v3.16b, v4.16b",
    "    eor v3.16b, v3.16b, v5.16b",
    "    ld1 {{v16.16b, v17.16b, v18.16b, v19.16b}}, [x3]",
    "    eor v0.16b, v0.16b, v16.16b",
    "    eor v1.16b, v1.16b, v17.16b",
    "    eor v2.16b, v2.16b, v18.16b",
    "    eor v3.16b, v3.16b, v19.16b",
    "    st1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x3], #64",
    "    sub x4, x4, #4",
    "    cmp x4, #4",
    "    b.hs .Ltaaj_a64_ctr_four",
    "    cbz x4, .Ltaaj_a64_ctr_done",
    ".Ltaaj_a64_ctr_block:",
    "    mov v0.16b, v30.16b",
    "    rev w6, w5",
    "    mov v0.s[3], w6",
    "    add w5, w5, #1",
    "    mov x6, x0",
    "    sub x7, x1, #1",
    ".Ltaaj_a64_ctr_round:",
    "    ld1 {{v4.16b}}, [x6], #16",
    "    aese v0.16b, v4.16b",
    "    aesmc v0.16b, v0.16b",
    "    subs x7, x7, #1",
    "    b.ne .Ltaaj_a64_ctr_round",
    "    ld1 {{v4.16b, v5.16b}}, [x6]",
    "    aese v0.16b, v4.16b",
    "    eor v0.16b, v0.16b, v5.16b",
    "    ld1 {{v16.16b}}, [x3]",
    "    eor v0.16b, v0.16b, v16.16b",
    "    st1 {{v0.16b}}, [x3], #16",
    "    subs x4, x4, #1",
    "    b.ne .Ltaaj_a64_ctr_block",
    ".Ltaaj_a64_ctr_done:",
    "    .irp n, 0, 1, 2, 3, 4, 5, 16, 17, 18, 19, 30",
    "    movi v\\n\\().16b, #0",
    "    .endr",
    "    ret",
    // ---- ChaCha20 (crypto-fast-1): x0 the first block's 16 input words,
    // x1 the data, x2 how many blocks (a multiple of 4, not 0), x3
    // CHACHA_CONSTANTS. Four blocks at a time, word i of all four in
    // v(16 + i); v0-v3 scratch, v4 the counters' step, v5 the counters,
    // v7 tbl's mask (rotate by 8). Rotating by 16 is REV32 on halves, by
    // 12 and 7 SHL then SRI. v8-v15 are not touched.
    ".macro taaj_a64_chacha_quarter a, b, c, d, t",
    "    add v\\a\\().4s, v\\a\\().4s, v\\b\\().4s",
    "    eor v\\d\\().16b, v\\d\\().16b, v\\a\\().16b",
    "    rev32 v\\d\\().8h, v\\d\\().8h",
    "    add v\\c\\().4s, v\\c\\().4s, v\\d\\().4s",
    "    eor v\\t\\().16b, v\\b\\().16b, v\\c\\().16b",
    "    shl v\\b\\().4s, v\\t\\().4s, #12",
    "    sri v\\b\\().4s, v\\t\\().4s, #20",
    "    add v\\a\\().4s, v\\a\\().4s, v\\b\\().4s",
    "    eor v\\d\\().16b, v\\d\\().16b, v\\a\\().16b",
    "    tbl v\\d\\().16b, {{v\\d\\().16b}}, v7.16b",
    "    add v\\c\\().4s, v\\c\\().4s, v\\d\\().4s",
    "    eor v\\t\\().16b, v\\b\\().16b, v\\c\\().16b",
    "    shl v\\b\\().4s, v\\t\\().4s, #7",
    "    sri v\\b\\().4s, v\\t\\().4s, #25",
    ".endm",
    ".p2align 4",
    ".globl taaj_hw_chacha20",
    ".hidden taaj_hw_chacha20",
    "taaj_hw_chacha20:",
    "    ldr q7, [x3]",
    "    ldr q6, [x3, #16]",
    "    ldr q4, [x3, #32]",
    "    add x5, x0, #48",
    "    ld1r {{v5.4s}}, [x5]",
    "    add v5.4s, v5.4s, v6.4s",
    ".Ltaaj_a64_chacha_four:",
    "    mov x4, x0",
    "    ld1r {{v16.4s}}, [x4], #4",
    "    ld1r {{v17.4s}}, [x4], #4",
    "    ld1r {{v18.4s}}, [x4], #4",
    "    ld1r {{v19.4s}}, [x4], #4",
    "    ld1r {{v20.4s}}, [x4], #4",
    "    ld1r {{v21.4s}}, [x4], #4",
    "    ld1r {{v22.4s}}, [x4], #4",
    "    ld1r {{v23.4s}}, [x4], #4",
    "    ld1r {{v24.4s}}, [x4], #4",
    "    ld1r {{v25.4s}}, [x4], #4",
    "    ld1r {{v26.4s}}, [x4], #4",
    "    ld1r {{v27.4s}}, [x4], #4",
    "    ld1r {{v28.4s}}, [x4], #4",
    "    ld1r {{v29.4s}}, [x4], #4",
    "    ld1r {{v30.4s}}, [x4], #4",
    "    ld1r {{v31.4s}}, [x4], #4",
    "    mov v28.16b, v5.16b",
    "    mov w6, #10",
    ".Ltaaj_a64_chacha_round:",
    "    taaj_a64_chacha_quarter 16, 20, 24, 28, 0",
    "    taaj_a64_chacha_quarter 17, 21, 25, 29, 1",
    "    taaj_a64_chacha_quarter 18, 22, 26, 30, 2",
    "    taaj_a64_chacha_quarter 19, 23, 27, 31, 3",
    "    taaj_a64_chacha_quarter 16, 21, 26, 31, 0",
    "    taaj_a64_chacha_quarter 17, 22, 27, 28, 1",
    "    taaj_a64_chacha_quarter 18, 23, 24, 29, 2",
    "    taaj_a64_chacha_quarter 19, 20, 25, 30, 3",
    "    subs w6, w6, #1",
    "    b.ne .Ltaaj_a64_chacha_round",
    "    mov x4, x0",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v16.4s, v16.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v17.4s, v17.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v18.4s, v18.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v19.4s, v19.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v20.4s, v20.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v21.4s, v21.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v22.4s, v22.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v23.4s, v23.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v24.4s, v24.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v25.4s, v25.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v26.4s, v26.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v27.4s, v27.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v28.4s, v28.4s, v5.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v29.4s, v29.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v30.4s, v30.4s, v0.4s",
    "    ld1r {{v0.4s}}, [x4], #4",
    "    add v31.4s, v31.4s, v0.4s",
    "    trn1 v0.4s, v16.4s, v17.4s",
    "    trn2 v1.4s, v16.4s, v17.4s",
    "    trn1 v2.4s, v18.4s, v19.4s",
    "    trn2 v3.4s, v18.4s, v19.4s",
    "    trn1 v16.2d, v0.2d, v2.2d",
    "    trn1 v17.2d, v1.2d, v3.2d",
    "    trn2 v18.2d, v0.2d, v2.2d",
    "    trn2 v19.2d, v1.2d, v3.2d",
    "    trn1 v0.4s, v20.4s, v21.4s",
    "    trn2 v1.4s, v20.4s, v21.4s",
    "    trn1 v2.4s, v22.4s, v23.4s",
    "    trn2 v3.4s, v22.4s, v23.4s",
    "    trn1 v20.2d, v0.2d, v2.2d",
    "    trn1 v21.2d, v1.2d, v3.2d",
    "    trn2 v22.2d, v0.2d, v2.2d",
    "    trn2 v23.2d, v1.2d, v3.2d",
    "    trn1 v0.4s, v24.4s, v25.4s",
    "    trn2 v1.4s, v24.4s, v25.4s",
    "    trn1 v2.4s, v26.4s, v27.4s",
    "    trn2 v3.4s, v26.4s, v27.4s",
    "    trn1 v24.2d, v0.2d, v2.2d",
    "    trn1 v25.2d, v1.2d, v3.2d",
    "    trn2 v26.2d, v0.2d, v2.2d",
    "    trn2 v27.2d, v1.2d, v3.2d",
    "    trn1 v0.4s, v28.4s, v29.4s",
    "    trn2 v1.4s, v28.4s, v29.4s",
    "    trn1 v2.4s, v30.4s, v31.4s",
    "    trn2 v3.4s, v30.4s, v31.4s",
    "    trn1 v28.2d, v0.2d, v2.2d",
    "    trn1 v29.2d, v1.2d, v3.2d",
    "    trn2 v30.2d, v0.2d, v2.2d",
    "    trn2 v31.2d, v1.2d, v3.2d",
    "    ld1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1]",
    "    eor v0.16b, v0.16b, v16.16b",
    "    eor v1.16b, v1.16b, v20.16b",
    "    eor v2.16b, v2.16b, v24.16b",
    "    eor v3.16b, v3.16b, v28.16b",
    "    st1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1], #64",
    "    ld1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1]",
    "    eor v0.16b, v0.16b, v17.16b",
    "    eor v1.16b, v1.16b, v21.16b",
    "    eor v2.16b, v2.16b, v25.16b",
    "    eor v3.16b, v3.16b, v29.16b",
    "    st1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1], #64",
    "    ld1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1]",
    "    eor v0.16b, v0.16b, v18.16b",
    "    eor v1.16b, v1.16b, v22.16b",
    "    eor v2.16b, v2.16b, v26.16b",
    "    eor v3.16b, v3.16b, v30.16b",
    "    st1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1], #64",
    "    ld1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1]",
    "    eor v0.16b, v0.16b, v19.16b",
    "    eor v1.16b, v1.16b, v23.16b",
    "    eor v2.16b, v2.16b, v27.16b",
    "    eor v3.16b, v3.16b, v31.16b",
    "    st1 {{v0.16b, v1.16b, v2.16b, v3.16b}}, [x1], #64",
    "    add v5.4s, v5.4s, v4.4s",
    "    subs x2, x2, #4",
    "    b.ne .Ltaaj_a64_chacha_four",
    "    .irp n, 0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31",
    "    movi v\\n\\().16b, #0",
    "    .endr",
    "    ret",
);
