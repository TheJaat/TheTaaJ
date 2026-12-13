//! Wiping, checked (K179): after a function that held a secret returns,
//! is anything derived from the secret still in memory?
//!
//!   - **The stack.** 64 KiB below the caller is zeroed, the function
//!     runs, and the same 64 KiB is copied out (into a buffer allocated
//!     before) and searched for values only the secret gives: the
//!     clamped X25519 scalar, Ed25519's expanded key and nonce prefix,
//!     HMAC's padded key, HKDF's PRK, the one-time Poly1305 key,
//!     AES-GCM's hash key H. These are computed here, by the test, before
//!     the stack is cleaned - so a copy found was left by the function.
//!   - **The heap.** An allocator that, while watching, checks each freed
//!     block of 1 KiB or more is all zeros: Argon2id's memory.
//!
//! The function's own inputs (the key it was given) are its caller's to
//! wipe, so they are not looked for. Reading below the stack pointer is
//! outside what Rust defines; it is done with inline assembly and
//! volatile reads, in a test, on the host only, where that memory is the
//! thread's own stack.
//!
//! What it finds is the table in the K179 journal entry; the test fails
//! on any leftover not in KNOWN, and on a KNOWN one that is gone.

#![cfg(feature = "audited")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crypto::argon2::Params;
use crypto::{Audited, Ours, Suite};

/// How far below the caller the stack is looked at: 256 KiB, past the
/// deepest frames of the functions under test - mldsa-native's signing
/// uses up to 68 KiB of stack (its MLD_TOTAL_ALLOC_65_SIGN), and 64 KiB
/// missed its leftovers there (mldsa-2).
const DEPTH: usize = 256 * 1024;

/// The stack pointer, now.
#[inline(always)]
fn stack_pointer() -> usize {
    let sp: usize;
    // SAFETY: reads a register.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!("mov {}, rsp", out(reg) sp, options(nomem, nostack))
    };
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack))
    };
    sp
}

/// Zeros DEPTH bytes below the caller's frame.
#[inline(never)]
fn clean_stack() {
    let mut area = [0u8; DEPTH + 4096];
    for byte in area.iter_mut() {
        // SAFETY: a byte of our own array.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    core::hint::black_box(&area);
}

/// Copies DEPTH bytes below this function's frame into `into` - no call
/// in between, so nothing new is written there first.
#[inline(never)]
fn copy_stack(into: &mut [u8]) {
    let top = stack_pointer() - 256; // past the red zone
    for (n, byte) in into.iter_mut().enumerate() {
        // SAFETY: the thread's stack, mapped, just used by the function
        // under test; read, never written.
        *byte = unsafe { core::ptr::read_volatile((top - DEPTH + n) as *const u8) };
    }
}

/// Runs `work` under a pad of 4 KiB of stack, so that its frames lie
/// below what `copy_stack`'s own frame will write over: a function with
/// a small frame would otherwise leave its secret just where the
/// copying writes first.
#[inline(never)]
fn padded(work: &mut dyn FnMut()) {
    let pad = [0u8; 4096];
    core::hint::black_box(&pad);
    work();
    core::hint::black_box(&pad);
}

/// Runs `secret_work` and says which `needles` it left on the stack.
fn left_on_stack(needles: &[(&'static str, Vec<u8>)], secret_work: impl FnOnce()) -> Vec<&'static str> {
    let mut seen = vec![0u8; DEPTH];
    clean_stack();
    let mut once = Some(secret_work);
    padded(&mut || {
        if let Some(work) = once.take() {
            work();
        }
    });
    copy_stack(&mut seen);
    needles.iter().filter(|(_, needle)| seen.windows(needle.len()).any(|w| w == needle.as_slice())).map(|(name, _)| *name).collect()
}

// ---- the heap ----

struct Checking;

thread_local! {
    /// Watching this thread's frees only: the tests run side by side.
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}
static FREED_DIRTY: AtomicUsize = AtomicUsize::new(0);
static FREED_CHECKED: AtomicUsize = AtomicUsize::new(0);

// SAFETY: System's, with a look at what is freed first.
unsafe impl GlobalAlloc for Checking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's promise, passed on.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if WATCHING.with(Cell::get) && layout.size() >= 1024 {
            // SAFETY: the block is the caller's, still allocated.
            let bytes = unsafe { core::slice::from_raw_parts(block, layout.size()) };
            FREED_CHECKED.fetch_add(1, Ordering::Relaxed);
            if bytes.iter().any(|&b| b != 0) {
                FREED_DIRTY.fetch_add(1, Ordering::Relaxed);
            }
        }
        // SAFETY: the caller's promise, passed on.
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Checking = Checking;

// ---- the cases ----

fn clamp(scalar: [u8; 32]) -> [u8; 32] {
    let mut k = scalar;
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;
    k
}

/// Each case: (what, suite, the leftovers found).
fn cases<S: Suite>() -> Vec<(String, Vec<&'static str>)> {
    let mut results = Vec::new();
    let secret: [u8; 32] = core::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11));
    let message = [0x42u8; 100];

    let needles = [("the clamped scalar", clamp(secret).to_vec())];
    let found = left_on_stack(&needles, || {
        core::hint::black_box(S::x25519(core::hint::black_box(&secret), &[9; 32]));
    });
    results.push(("X25519".to_string(), found));

    let expanded = crypto::sha2::sha512(&secret);
    let needles = [("the expanded key a", clamp(expanded[..32].try_into().unwrap()).to_vec()), ("the nonce prefix", expanded[32..].to_vec())];
    let found = left_on_stack(&needles, || {
        core::hint::black_box(S::ed25519_sign(core::hint::black_box(&secret), &message));
    });
    results.push(("Ed25519 sign".to_string(), found));

    let padded: Vec<u8> = secret.iter().map(|b| b ^ 0x36).collect();
    let needles = [("HMAC's padded key", padded)];
    let found = left_on_stack(&needles, || {
        core::hint::black_box(S::hmac_sha256(core::hint::black_box(&secret), &message));
    });
    results.push(("HMAC-SHA-256".to_string(), found));

    let prk = crypto::hmac::hmac_sha256(b"salt", &secret).to_vec();
    let needles = [("the PRK", prk)];
    let found = left_on_stack(&needles, || {
        let mut okm = [0u8; 42];
        core::hint::black_box(S::hkdf_sha256(b"salt", core::hint::black_box(&secret), b"info", &mut okm)).ok();
    });
    results.push(("HKDF-SHA-256".to_string(), found));

    let nonce = [7u8; 12];
    let one_time = crypto::chacha20::block(&secret, &nonce, 0)[..32].to_vec();
    let needles = [("the one-time Poly1305 key", one_time)];
    let found = left_on_stack(&needles, || {
        let mut data = message;
        core::hint::black_box(S::chacha20poly1305_seal(core::hint::black_box(&secret), &nonce, b"", &mut data));
    });
    results.push(("ChaCha20-Poly1305 seal".to_string(), found));

    let mut h = [0u8; 16];
    crypto::aes::Aes::new(&secret).unwrap().encrypt(&mut h);
    let needles = [("GHASH's key H", h.to_vec())];
    let found = left_on_stack(&needles, || {
        let mut data = message;
        core::hint::black_box(S::aes_gcm_seal(core::hint::black_box(&secret), &nonce, b"", &mut data)).ok();
    });
    results.push(("AES-256-GCM seal".to_string(), found));

    // ML-KEM-768 (mlkem-1). Key generation: σ, and the first noise
    // polynomial's PRF bytes, SHAKE256(σ || 0).
    let seed: [u8; 64] = core::array::from_fn(|i| (i as u8).wrapping_mul(29).wrapping_add(5));
    let mut d = seed[..32].to_vec();
    d.push(3);
    let sigma = crypto::sha3::sha3_512(&[&d])[32..].to_vec();
    let mut noise = [0u8; 128];
    crypto::sha3::shake256(&[&sigma, &[0]], &mut noise);
    let needles = [("ML-KEM's σ", sigma), ("ML-KEM's noise bytes", noise.to_vec())];
    let mut keys = None;
    let found = left_on_stack(&needles, || {
        keys = Some(S::mlkem768_keypair(core::hint::black_box(&seed)));
    });
    results.push(("ML-KEM-768 keypair".to_string(), found));
    let (dk, ek) = keys.unwrap();
    // Encapsulation: r, from G(m || H(ek)), and y's PRF bytes.
    let m = secret;
    let r = crypto::sha3::sha3_512(&[&m, &crypto::sha3::sha3_256(&[&ek])])[32..].to_vec();
    crypto::sha3::shake256(&[&r, &[0]], &mut noise);
    let needles = [("ML-KEM's r", r.clone()), ("ML-KEM's y noise", noise.to_vec())];
    let mut ciphertext = None;
    let found = left_on_stack(&needles, || {
        ciphertext = Some(S::mlkem768_encapsulate(&ek, core::hint::black_box(&m)).unwrap().1);
    });
    results.push(("ML-KEM-768 encapsulate".to_string(), found));
    // Decapsulation: the message it decrypts, r again, and the implicit
    // rejection's key J(z || c).
    let c = ciphertext.unwrap();
    let mut rejection = [0u8; 32];
    crypto::sha3::shake256(&[&seed[32..], &c], &mut rejection);
    let needles = [("ML-KEM's message", m.to_vec()), ("ML-KEM's r", r), ("ML-KEM's rejection key", rejection.to_vec())];
    let found = left_on_stack(&needles, || {
        core::hint::black_box(S::mlkem768_decapsulate(&dk, core::hint::black_box(&c)));
    });
    results.push(("ML-KEM-768 decapsulate".to_string(), found));

    // ML-DSA-65 (mldsa-1). Key generation: ρ' and K from H(ξ || k || l),
    // and the first bytes of s1's sampling, SHAKE256(ρ' || 0).
    let xi = secret;
    let mut seeds = [0u8; 128];
    crypto::sha3::shake256(&[&xi, &[6, 5]], &mut seeds);
    let mut prf = [0u8; 64];
    crypto::sha3::shake256(&[&seeds[32..96], &[0, 0]], &mut prf);
    let needles = [("ML-DSA's ρ'", seeds[32..96].to_vec()), ("ML-DSA's s1 bytes", prf.to_vec())];
    let mut keys = None;
    let found = left_on_stack(&needles, || {
        keys = Some(S::mldsa65_keypair(core::hint::black_box(&xi)));
    });
    results.push(("ML-DSA-65 keypair".to_string(), found));
    // Signing: ρ'' = H(K || rnd || μ), and the first attempt's y bytes,
    // SHAKE256(ρ'' || 0). (K itself is in the key, the caller's.)
    let (key, _) = keys.unwrap();
    let sk = key.as_bytes();
    let mut mu = [0u8; 64];
    crypto::sha3::shake256(&[&sk[64..128], &[0, 0], b"message"], &mut mu);
    let rnd = [13u8; 32];
    let mut rho2 = [0u8; 64];
    crypto::sha3::shake256(&[&sk[32..64], &rnd, &mu], &mut rho2);
    crypto::sha3::shake256(&[&rho2, &[0, 0]], &mut prf);
    let needles = [("ML-DSA's ρ''", rho2.to_vec()), ("ML-DSA's y bytes", prf.to_vec())];
    let found = left_on_stack(&needles, || {
        core::hint::black_box(S::mldsa65_sign(&key, b"message", b"", core::hint::black_box(&rnd)).unwrap());
    });
    results.push(("ML-DSA-65 sign".to_string(), found));
    results
}

/// The blocks of 1 KiB or more that `work` frees: how many, and how
/// many not all zeros.
fn heap(work: impl FnOnce()) -> (usize, usize) {
    FREED_DIRTY.store(0, Ordering::Relaxed);
    FREED_CHECKED.store(0, Ordering::Relaxed);
    WATCHING.with(|w| w.set(true));
    work();
    WATCHING.with(|w| w.set(false));
    (FREED_CHECKED.load(Ordering::Relaxed), FREED_DIRTY.load(Ordering::Relaxed))
}

/// The heap's cases: Argon2id's memory, and ML-DSA's expanded key and
/// workspace (mldsa-1) - ours only: mldsa-native keeps all of its on the
/// stack (mldsa-2), where the stack's cases look for it. The flag says
/// whether the suite must free a block there.
fn heaps<S: Suite>() -> Vec<(&'static str, (usize, usize), bool)> {
    let mut tag = [0u8; 32];
    let argon2 = heap(|| S::argon2id(Params { passes: 2, memory: 64, lanes: 2 }, b"password", b"saltsaltsalt", b"", b"", &mut tag).unwrap());
    let mut keys = None;
    let keypair = heap(|| keys = Some(S::mldsa65_keypair(&[11; 32])));
    let (key, _) = keys.unwrap();
    let sign = heap(|| {
        S::mldsa65_sign(&key, b"message", b"", &[12; 32]).unwrap();
    });
    let ours = S::NAME == Ours::NAME;
    vec![("Argon2id's memory", argon2, true), ("ML-DSA-65 keypair's vectors", keypair, ours), ("ML-DSA-65 sign's key and workspace", sign, ours)]
}

/// Leftovers known and written down, by suite, case and secret - each
/// one a thing to fix, kept here so that the test fails on a new one.
const KNOWN: &[(&str, &str, &str)] = &[];

#[test]
fn secrets_are_wiped() {
    let mut table = Vec::new();
    for (suite, results) in [(Ours::NAME, cases::<Ours>()), (Audited::NAME, cases::<Audited>())] {
        for (what, found) in results {
            table.push((suite, what, found));
        }
    }
    let mut report = String::from("\n| Function | Suite | Left on the stack |\n|---|---|---|\n");
    let mut unexpected = Vec::new();
    for (suite, what, found) in &table {
        report += &format!("| {what} | {suite} | {} |\n", if found.is_empty() { "nothing".to_string() } else { found.join(", ") });
        for needle in found {
            if !KNOWN.contains(&(suite, what.as_str(), needle)) {
                unexpected.push(format!("{suite} {what}: {needle}"));
            }
        }
    }
    for (suite, what, needle) in KNOWN {
        let still = table.iter().any(|(s, w, f)| s == suite && w == what && f.contains(needle));
        assert!(still, "{suite} {what}: {needle} is wiped now - take it out of KNOWN");
    }
    for (name, cases) in [(Ours::NAME, heaps::<Ours>()), (Audited::NAME, heaps::<Audited>())] {
        for (what, (checked, dirty), on_heap) in cases {
            report += &format!("| {what} | {name} | {dirty} of {checked} freed blocks not zeroed |\n");
            if dirty > 0 {
                unexpected.push(format!("{name} {what}: {dirty} of {checked} blocks freed unwiped"));
            }
            assert_eq!(checked > 0, on_heap, "{name}: {what}: {checked} blocks freed");
        }
    }
    println!("{report}");
    assert!(unexpected.is_empty(), "secrets left behind:{report}\nnot known: {unexpected:?}");
}

/// The method sees a leftover when there is one: a function that leaves
/// its secret on the stack on purpose.
#[test]
fn the_method_sees_a_leftover() {
    #[inline(never)]
    fn careless(secret: &[u8; 32]) -> u8 {
        let mut copy = [0u8; 64];
        copy[..32].copy_from_slice(secret);
        copy[32..].copy_from_slice(secret);
        core::hint::black_box(&copy);
        copy[5]
    }
    let secret = [0xa7u8; 32];
    let needles = [("the copy", secret.to_vec())];
    assert_eq!(left_on_stack(&needles, || {
        core::hint::black_box(careless(core::hint::black_box(&secret)));
    }), vec!["the copy"]);
    // And not when there is none.
    #[inline(never)]
    fn careful(secret: &[u8; 32]) -> u8 {
        let mut copy = *secret;
        let first = copy[5];
        crypto::ct::wipe(&mut copy);
        first
    }
    assert!(left_on_stack(&needles, || {
        core::hint::black_box(careful(core::hint::black_box(&secret)));
    })
    .is_empty());
}
