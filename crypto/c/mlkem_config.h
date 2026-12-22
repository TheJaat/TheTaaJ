/*
 * mlkem_config.h - mlkem-native's configuration for TheTaaJ (mlkem-2),
 * in place of its own mlkem_native_config.h (crypto-c.sh passes
 * -DMLK_CONFIG_FILE). Options not set here keep mlkem-native's defaults.
 */
#ifndef MLK_CONFIG_H
#define MLK_CONFIG_H

/* ML-KEM-768 only: TLS's X25519MLKEM768. */
#define MLK_CONFIG_PARAMETER_SET 768

/* Its functions are taaj_mlkem_keypair and so on - or, in the build
 * for AVX2 (pq-avx2-1: crypto-c.sh compiles x86_64's twice, the second with
 * -mavx2 -DTAAJ_PQ_AVX2), taaj_mlkem_avx2_keypair and so on, so the two
 * link side by side and crypto::audited picks one at run time. */
#if defined(TAAJ_PQ_AVX2)
#define MLK_CONFIG_NAMESPACE_PREFIX taaj_mlkem_avx2
#else
#define MLK_CONFIG_NAMESPACE_PREFIX taaj_mlkem
#endif

/* Only the deterministic API: the caller gives the randomness (64 bytes
 * for a key pair, 32 for an encapsulation), from the kernel's generator
 * as everything else in TheTaaJ - so mlkem-native needs no randombytes()
 * of its own, and keeps no state between calls. */
#define MLK_CONFIG_NO_RANDOMIZED_API

/* AArch64: the native backends - Neon arithmetic and Keccak, the
 * assembly mlkem-native proves correct with HOL-Light. Neon is part of
 * every AArch64 CPU, and TheTaaJ lets programs use it (CPACR_EL1.FPEN)
 * and keeps its registers across switches. x86_64: the portable C in
 * the first build; in the second (TAAJ_PQ_AVX2, compiled with -mavx2),
 * the AVX2 backends - arithmetic and 4-way Keccak, also HOL-Light-proven.
 * That build is only entered on a CPU with AVX2 whose kernel saves the
 * YMM registers (crypto::audited checks CPUID and XCR0): with -mavx2 the
 * compiler may use AVX2 in its C too. mlkem-native's own capability
 * check is left as it is (it says yes to what was compiled in). */
#if defined(__aarch64__) || defined(TAAJ_PQ_AVX2)
#define MLK_CONFIG_USE_NATIVE_BACKEND_ARITH
#define MLK_CONFIG_USE_NATIVE_BACKEND_FIPS202
#define MLK_CONFIG_ARITH_BACKEND_FILE "native/meta.h"
#define MLK_CONFIG_FIPS202_BACKEND_FILE "fips202/native/auto.h"
#endif

#endif /* MLK_CONFIG_H */
