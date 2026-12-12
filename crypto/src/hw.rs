//! The CPU's own cryptographic instructions (K181, aes-ni-1): AES-NI for
//! AES, PCLMULQDQ for GCM's GHASH, the SHA extensions for SHA-256, and
//! the SHA512 instructions for SHA-512 - used where the CPU has them,
//! with the same answers as the portable code, which stays as it is.
//!
//! **Chosen once.** The first call that asks (`features`) reads CPUID
//! and keeps the answer; `set_portable(true)` - the knob, for tests and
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
//! registers of every program on a switch (XSAVE, sched-6).
//!
//! **Constant time.** AES-NI does a round in one instruction, with no
//! table: the point of it (the portable AES computes its S-box for the
//! same reason, slowly). PCLMULQDQ multiplies without branches or
//! tables. The routines' only branches count blocks and rounds.
//!
//! **AArch64** (ARMv8's AES, PMULL and SHA2/SHA512 instructions): not
//! yet. A program there cannot learn what the CPU has - reading
//! ID_AA64ISAR0_EL1 at EL0 traps, and TheTaaJ's kernel neither emulates
//! the read nor passes the CPU's features on - so the portable code runs
//! (the journal entry has the request).

use core::sync::atomic::{AtomicU8, Ordering};

/// The features, as bits of `CHOSEN`; `DECIDED` once the CPU was asked.
const AES: u8 = 1;
const CLMUL: u8 = 2;
const SHA256: u8 = 4;
const SHA512: u8 = 8;
const DECIDED: u8 = 0x80;

static CHOSEN: AtomicU8 = AtomicU8::new(0);

/// Which of the CPU's instructions the crate uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Features {
    /// AES-NI: AES's rounds.
    pub aes: bool,
    /// PCLMULQDQ: GCM's GHASH.
    pub clmul: bool,
    /// SHA-NI: SHA-256's rounds.
    pub sha256: bool,
    /// The SHA512 instructions (with AVX2): SHA-512's rounds.
    pub sha512: bool,
}

impl Features {
    fn from_bits(bits: u8) -> Features {
        Features { aes: bits & AES != 0, clmul: bits & CLMUL != 0, sha256: bits & SHA256 != 0, sha512: bits & SHA512 != 0 }
    }

    /// What each algorithm runs on, for a program to say.
    pub fn describe(&self) -> &'static str {
        match (self.aes && self.clmul, self.sha256, self.sha512) {
            (true, true, true) => "AES-NI and PCLMULQDQ, SHA-NI, SHA512",
            (true, true, false) => "AES-NI and PCLMULQDQ, SHA-NI, SHA-512 portable",
            (true, false, false) => "AES-NI and PCLMULQDQ, SHA-256 and SHA-512 portable",
            (false, false, false) => "portable",
            // Odd mixes (a CPU or a hypervisor that offers some).
            _ => "some of the CPU's instructions",
        }
    }
}

/// What the CPU offers, asked now: CPUID's AES (leaf 1 ECX 25), PCLMULQDQ
/// (ECX 1), SHA (leaf 7 EBX 29) and SHA512 (leaf 7.1 EAX 0) - each with
/// SSSE3 and SSE4.1, which the routines use too (ECX 9 and 19); SHA512's
/// with AVX2 (leaf 7 EBX 5) and the kernel saving the YMM registers
/// (OSXSAVE, ECX 27, then XCR0's SSE and AVX bits).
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
        let avx = (1 << 27) | (1 << 28);
        if leaf7.eax >= 1 && leaf7.ebx & (1 << 5) != 0 && leaf1.ecx & avx == avx {
            #[allow(unused_unsafe)]
            // SAFETY: subleaf 1 is there: leaf 7's EAX says how many.
            let leaf7_1 = unsafe { __cpuid_count(7, 1) };
            let (xcr0, _high): (u32, u32);
            // SAFETY: OSXSAVE is set (above), so XGETBV with ECX = 0 is
            // allowed at any privilege; it reads, and changes nothing.
            unsafe { core::arch::asm!("xgetbv", in("ecx") 0u32, out("eax") xcr0, out("edx") _high, options(nomem, nostack, preserves_flags)) };
            if leaf7_1.eax & 1 != 0 && xcr0 & 0b110 == 0b110 {
                bits |= SHA512;
            }
        }
    }
    bits
}

/// Nothing on other CPUs (AArch64: see the top).
#[cfg(not(target_arch = "x86_64"))]
pub fn offered() -> Features {
    Features::default()
}

#[cfg(not(target_arch = "x86_64"))]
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

/// What the crate uses now: what the CPU offers, unless `set_portable`.
pub fn features() -> Features {
    Features::from_bits(bits())
}

/// The knob: `true` - the portable code for everything from now on;
/// `false` - the CPU's instructions again, where it has them.
pub fn set_portable(portable: bool) {
    CHOSEN.store(if portable { DECIDED } else { detect() | DECIDED }, Ordering::Relaxed);
}

// (Used on x86_64 only, until AArch64's are written.)
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub(crate) fn aes() -> bool {
    bits() & AES != 0
}

// (Used on x86_64 only, until AArch64's are written.)
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub(crate) fn ghash() -> bool {
    bits() & (AES | CLMUL) == AES | CLMUL
}

// (Used on x86_64 only, until AArch64's are written.)
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub(crate) fn sha256() -> bool {
    bits() & SHA256 != 0
}

// (Used on x86_64 only, until AArch64's are written.)
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
pub(crate) fn sha512() -> bool {
    bits() & SHA512 != 0
}

#[cfg(target_arch = "x86_64")]
extern "sysv64" {
    fn taaj_hw_aes_encrypt(keys: *const u8, rounds: usize, blocks: *mut u8, count: usize);
    fn taaj_hw_aes_decrypt(keys: *const u8, rounds: usize, block: *mut u8);
    fn taaj_hw_clmul(a: *const u128, b: *const u128, out: *mut [u128; 3]);
    fn taaj_hw_sha256(state: *mut u32, blocks: *const u8, count: usize, k: *const u32, mask: *const u8);
    fn taaj_hw_sha512(state: *mut u64, blocks: *const u8, count: usize, k: *const u64, mask: *const u8);
}

/// pshufb's masks: each 32-bit (SHA-256) or 64-bit (SHA-512) word's
/// bytes reversed - the message is big-endian.
#[cfg(target_arch = "x86_64")]
static SWAP32: [u8; 16] = [3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12];
#[cfg(target_arch = "x86_64")]
static SWAP64: [u8; 32] = [7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8];

/// AES-encrypts `blocks` in place (four at a time) with the round keys
/// of an `Aes`. Only where `aes()` said so.
#[cfg(target_arch = "x86_64")]
pub(crate) fn aes_encrypt(keys: &[[u8; 16]; 15], rounds: usize, blocks: &mut [[u8; 16]]) {
    debug_assert!(aes() && matches!(rounds, 10 | 12 | 14));
    // SAFETY: the CPU has AES-NI (the caller asked `aes`); `keys` holds
    // rounds + 1 round keys of 16 bytes and `blocks` `len` blocks, read
    // and written in place, unaligned loads and stores only.
    unsafe { taaj_hw_aes_encrypt(keys.as_ptr().cast(), rounds, blocks.as_mut_ptr().cast(), blocks.len()) };
}

/// AES-decrypts one block: the equivalent inverse cipher, its round
/// keys made by AESIMC as it goes.
#[cfg(target_arch = "x86_64")]
pub(crate) fn aes_decrypt(keys: &[[u8; 16]; 15], rounds: usize, block: &mut [u8; 16]) {
    debug_assert!(aes() && matches!(rounds, 10 | 12 | 14));
    // SAFETY: as for `aes_encrypt`, one block.
    unsafe { taaj_hw_aes_decrypt(keys.as_ptr().cast(), rounds, block.as_mut_ptr()) };
}

/// x * y in GCM's GF(2^128), its bits reflected (gcm.rs's `multiply`):
/// PCLMULQDQ's four 64-bit products, then the reduction here.
///
/// For reflected operands the carry-less product, shifted left by one,
/// is the 256-bit product reflected: its top half the terms x^0..x^127,
/// its bottom half x^128..x^255. Each x^(128+j) is x^j (1 + x + x^2 +
/// x^7); multiplying by x is a shift right. What that pushes past x^127
/// (from the shifts by 1, 2 and 7) is folded once more, and then there
/// is nothing left over (degree at most 6 + 7).
#[cfg(target_arch = "x86_64")]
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

/// SHA-256's compression of `blocks` (64 bytes each) into `state`.
#[cfg(target_arch = "x86_64")]
pub(crate) fn sha256_compress(state: &mut [u32; 8], blocks: &[u8]) {
    debug_assert!(sha256() && blocks.len() % 64 == 0);
    // SAFETY: the CPU has SHA-NI, SSSE3 and SSE4.1 (`sha256`); `state`
    // is 32 bytes, `blocks` whole blocks, K256 64 words, the mask 16
    // bytes.
    unsafe { taaj_hw_sha256(state.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 64, crate::sha2::K256.as_ptr(), SWAP32.as_ptr()) };
}

/// SHA-512's compression of `blocks` (128 bytes each) into `state`.
#[cfg(target_arch = "x86_64")]
pub(crate) fn sha512_compress(state: &mut [u64; 8], blocks: &[u8]) {
    debug_assert!(sha512() && blocks.len() % 128 == 0);
    // SAFETY: the CPU has SHA512 and AVX2, and the kernel saves YMM
    // (`sha512`); `state` is 64 bytes, `blocks` whole blocks, K512 80
    // words, the mask 32 bytes.
    unsafe { taaj_hw_sha512(state.as_mut_ptr(), blocks.as_ptr(), blocks.len() / 128, crate::sha2::K512.as_ptr(), SWAP64.as_ptr()) };
}

// The routines. System V: arguments in rdi, rsi, rdx, rcx, r8; every
// vector register and rax, r8 free to use. Intel syntax.
#[cfg(target_arch = "x86_64")]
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
);
