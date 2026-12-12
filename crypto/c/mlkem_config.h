/*
 * mlkem_config.h - mlkem-native's configuration for TheTaaJ (mlkem-2),
 * in place of its own mlkem_native_config.h (build.rs passes
 * -DMLK_CONFIG_FILE). Options not set here keep mlkem-native's defaults.
 */
#ifndef MLK_CONFIG_H
#define MLK_CONFIG_H

/* ML-KEM-768 only: TLS's X25519MLKEM768. */
#define MLK_CONFIG_PARAMETER_SET 768

/* Its functions are taaj_mlkem_keypair_derand and so on. */
#define MLK_CONFIG_NAMESPACE_PREFIX taaj_mlkem

/* Only the deterministic API: the caller gives the randomness (64 bytes
 * for a key pair, 32 for an encapsulation), from the kernel's generator
 * as everything else in TheTaaJ - so mlkem-native needs no randombytes()
 * of its own, and keeps no state between calls. */
#define MLK_CONFIG_NO_RANDOMIZED_API

/* AArch64: the native backends - Neon arithmetic and Keccak, the
 * assembly mlkem-native proves correct with HOL-Light. Neon is part of
 * every AArch64 CPU, and TheTaaJ lets programs use it (CPACR_EL1.FPEN)
 * and keeps its registers across switches. x86_64: the portable C - the
 * AVX2 backend is chosen when the library is compiled, and QEMU's usual
 * CPU has no AVX. */
#if defined(__aarch64__)
#define MLK_CONFIG_USE_NATIVE_BACKEND_ARITH
#define MLK_CONFIG_USE_NATIVE_BACKEND_FIPS202
#define MLK_CONFIG_ARITH_BACKEND_FILE "native/meta.h"
#define MLK_CONFIG_FIPS202_BACKEND_FILE "fips202/native/auto.h"
#endif

#endif /* MLK_CONFIG_H */
