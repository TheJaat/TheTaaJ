//! The choice of mlkem-native's and mldsa-native's build (pq-avx2-1):
//! made once, by CPUID and XCR0; reported by `mlkem_backend` and
//! `mldsa_backend`; changed by `set_backend`, the knob for tests. Its
//! own test binary, so that changing the choice touches no other test.

#![cfg(feature = "audited")]

use crypto::audited::{avx2_usable, backend, mldsa_backend, mlkem_backend, set_backend, Backend};
use crypto::{Audited, Ours, Suite};

/// What this machine says: AVX2 in /proc/cpuinfo's flags, which Linux
/// lists only when it saves the YMM registers too.
fn cpuinfo_avx2() -> bool {
    std::fs::read_to_string("/proc/cpuinfo").map(|info| info.lines().any(|line| line.starts_with("flags") && line.split_whitespace().any(|flag| flag == "avx2"))).unwrap_or(false)
}

#[test]
fn the_choice_is_made_once_and_can_be_forced() {
    // The first call chooses: AVX2 where the CPU and the OS allow it.
    let first = backend();
    assert_eq!(avx2_usable(), cfg!(target_arch = "x86_64") && cpuinfo_avx2(), "CPUID and XCR0 against /proc/cpuinfo");
    assert_eq!(first, if avx2_usable() { Backend::Avx2 } else { Backend::Baseline });
    assert_eq!(backend(), first, "the same choice after");
    let (kem, dsa) = (mlkem_backend(), mldsa_backend());
    eprintln!("chosen here: {kem}; {dsa}");
    if first == Backend::Avx2 {
        assert_eq!((kem, dsa), ("mlkem-native, AVX2", "mldsa-native, AVX2"));
    } else if cfg!(target_arch = "aarch64") {
        assert_eq!((kem, dsa), ("mlkem-native, native AArch64 (Neon)", "mldsa-native, native AArch64 (Neon)"));
    } else {
        assert_eq!((kem, dsa), ("mlkem-native, portable C", "mldsa-native, portable C"));
    }

    // Forced to the baseline, and back: the same keys, ciphertexts and
    // signatures either way, and both as ours makes them.
    let run = || {
        let (dk, ek) = Audited::mlkem768_keypair(&[7; 64]);
        let (shared, ciphertext) = Audited::mlkem768_encapsulate(&ek, &[8; 32]).unwrap();
        assert_eq!(Audited::mlkem768_decapsulate(&dk, &ciphertext), shared);
        let (key, public) = Audited::mldsa65_keypair(&[9; 32]);
        let signature = Audited::mldsa65_sign(&key, b"message", b"context", &[10; 32]).unwrap();
        Audited::mldsa65_verify(&public, b"message", b"context", &signature).unwrap();
        (dk.as_bytes().to_vec(), ek.to_vec(), ciphertext.to_vec(), shared, public.to_vec(), signature.to_vec())
    };
    let ours = {
        let (dk, ek) = Ours::mlkem768_keypair(&[7; 64]);
        let (shared, ciphertext) = Ours::mlkem768_encapsulate(&ek, &[8; 32]).unwrap();
        let (key, public) = Ours::mldsa65_keypair(&[9; 32]);
        let signature = Ours::mldsa65_sign(&key, b"message", b"context", &[10; 32]).unwrap();
        (dk.as_bytes().to_vec(), ek.to_vec(), ciphertext.to_vec(), shared, public.to_vec(), signature.to_vec())
    };
    let chosen = run();
    set_backend(Backend::Baseline).unwrap();
    assert_eq!(backend(), Backend::Baseline);
    assert!(mlkem_backend() != "mlkem-native, AVX2" && mldsa_backend() != "mldsa-native, AVX2");
    assert_eq!(run(), chosen);
    assert_eq!(chosen, ours);
    match set_backend(Backend::Avx2) {
        Ok(()) => {
            assert!(avx2_usable());
            assert_eq!((mlkem_backend(), mldsa_backend()), ("mlkem-native, AVX2", "mldsa-native, AVX2"));
            assert_eq!(run(), chosen);
        }
        Err(error) => {
            assert!(!avx2_usable());
            assert_eq!(error, crypto::Error::Unsupported);
            assert_eq!(backend(), Backend::Baseline, "a refused change changes nothing");
        }
    }
}
