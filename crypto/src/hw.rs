//! The CPU's own cryptographic instructions (K181, aes-ni-1, k181-a64-1):
//! AES-NI for AES, PCLMULQDQ for GCM's GHASH, the SHA extensions for
//! SHA-256, and the SHA512 instructions for SHA-512 - on AArch64,
//! ARMv8's AES (AESE, AESD), PMULL, SHA256 and SHA512 (ARMv8.2) - used
//! where the CPU has them, with the same answers as the portable code,
//! which stays as it is.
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
    /// AES-NI (AArch64: AESE, AESD): AES's rounds.
    pub aes: bool,
    /// PCLMULQDQ (AArch64: PMULL): GCM's GHASH.
    pub clmul: bool,
    /// SHA-NI (AArch64: SHA256H): SHA-256's rounds.
    pub sha256: bool,
    /// The SHA512 instructions (x86 with AVX2; AArch64's SHA512H):
    /// SHA-512's rounds.
    pub sha512: bool,
}

impl Features {
    fn from_bits(bits: u8) -> Features {
        Features { aes: bits & AES != 0, clmul: bits & CLMUL != 0, sha256: bits & SHA256 != 0, sha512: bits & SHA512 != 0 }
    }

    /// What ID_AA64ISAR0_EL1's value offers: its AES field (bits 7:4 - 1
    /// AESE and AESD, 2 PMULL too) and SHA2 field (bits 15:12 - 1
    /// SHA256H, 2 SHA512H too); a higher value has what the lower ones
    /// have. On any CPU, for tests (what a program on AArch64 reads,
    /// decoded anywhere).
    pub fn from_isar0(isar0: u64) -> Features {
        Features::from_bits(isar0_bits(isar0))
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
    isar0_bits(isar0)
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

/// What the crate uses now: what the CPU offers, unless `set_portable`.
pub fn features() -> Features {
    Features::from_bits(bits())
}

/// The knob: `true` - the portable code for everything from now on;
/// `false` - the CPU's instructions again, where it has them.
pub fn set_portable(portable: bool) {
    CHOSEN.store(if portable { DECIDED } else { detect() | DECIDED }, Ordering::Relaxed);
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
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn aes_encrypt(keys: &[[u8; 16]; 15], rounds: usize, blocks: &mut [[u8; 16]]) {
    debug_assert!(aes() && matches!(rounds, 10 | 12 | 14));
    // SAFETY: the CPU has AES-NI (the caller asked `aes`); `keys` holds
    // rounds + 1 round keys of 16 bytes and `blocks` `len` blocks, read
    // and written in place, unaligned loads and stores only.
    unsafe { taaj_hw_aes_encrypt(keys.as_ptr().cast(), rounds, blocks.as_mut_ptr().cast(), blocks.len()) };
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
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn taaj_hw_aes_encrypt(keys: *const u8, rounds: usize, blocks: *mut u8, count: usize);
    fn taaj_hw_aes_decrypt(keys: *const u8, rounds: usize, block: *mut u8);
    fn taaj_hw_clmul(a: *const u128, b: *const u128, out: *mut [u128; 3]);
    fn taaj_hw_sha256(state: *mut u32, blocks: *const u8, count: usize, k: *const u32);
    fn taaj_hw_sha512(state: *mut u64, blocks: *const u8, count: usize, k: *const u64);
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
);
