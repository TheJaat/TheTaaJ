/*
 * mldsa_config.h - mldsa-native's configuration for TheTaaJ (mldsa-2),
 * in place of its own mldsa_native_config.h (crypto-c.sh passes
 * -DMLD_CONFIG_FILE). Options not set here keep mldsa-native's defaults:
 * among them, everything on the stack (68 KiB at most for a signature;
 * TheTaaJ's programs get 8 MiB unless they ask) and wiped there before
 * each function returns.
 */
#ifndef MLD_CONFIG_H
#define MLD_CONFIG_H

/* ML-DSA-65 only: the one crypto::mldsa implements. */
#define MLD_CONFIG_PARAMETER_SET 65

/* Its functions are taaj_mldsa_keypair and so on - or, in the build
 * for AVX2 (pq-avx2-1: crypto-c.sh compiles x86_64's twice, the second with
 * -mavx2 -DTAAJ_PQ_AVX2), taaj_mldsa_avx2_keypair and so on, so the two
 * link side by side and crypto::audited picks one at run time. */
#if defined(TAAJ_PQ_AVX2)
#define MLD_CONFIG_NAMESPACE_PREFIX taaj_mldsa_avx2
#else
#define MLD_CONFIG_NAMESPACE_PREFIX taaj_mldsa
#endif

/* Only the deterministic API: the caller gives the randomness (the
 * 32-byte seed of a key pair, the 32 bytes rnd of a signature), from the
 * kernel's generator as everything else in TheTaaJ - so mldsa-native
 * needs no randombytes() of its own, and keeps no state between calls.
 * Signing with a context string goes through signature_internal with
 * the prefix 0 || length || context (prepare_domain_separation_prefix);
 * verify keeps its context argument. */
#define MLD_CONFIG_NO_RANDOMIZED_API

/* AArch64: the native backends - Neon arithmetic and Keccak, the
 * assembly mldsa-native proves correct with HOL-Light. Neon is part of
 * every AArch64 CPU, and TheTaaJ lets programs use it (CPACR_EL1.FPEN)
 * and keeps its registers across switches. x86_64: the portable C in
 * the first build; in the second (TAAJ_PQ_AVX2, compiled with -mavx2),
 * the AVX2 backends - arithmetic and 4-way Keccak, also HOL-Light-proven.
 * That build is only entered on a CPU with AVX2 whose kernel saves the
 * YMM registers (crypto::audited checks CPUID and XCR0): with -mavx2 the
 * compiler may use AVX2 in its C too. mlkem-native's own capability
 * check is left as it is (it says yes to what was compiled in). */
#if defined(__aarch64__) || defined(TAAJ_PQ_AVX2)
#define MLD_CONFIG_USE_NATIVE_BACKEND_ARITH
#define MLD_CONFIG_USE_NATIVE_BACKEND_FIPS202
#define MLD_CONFIG_ARITH_BACKEND_FILE "native/meta.h"
#define MLD_CONFIG_FIPS202_BACKEND_FILE "fips202/native/auto.h"
#endif

#endif /* MLD_CONFIG_H */
