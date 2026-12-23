/* hacl_config.h - included before each of HACL*'s files
 * (ports/hacl-blake2s) by tools/crypto-c.sh (-include), k180-2.
 *
 * KaRaMeL's host macros (include/krml/internal/target.h defines each only
 * if it is not defined yet), made inert: only BLAKE2s's streaming API
 * (Hacl_Hash_Blake2s_malloc and the rest) allocates, prints or exits,
 * and the crate calls only the one-shot Hacl_Hash_Blake2s_hash_with_key,
 * which does none of these. So the audited library refers to no
 * allocator, no stdio and no exit, as Monocypher's and BearSSL's parts
 * don't: it links where they do. An allocation "fails" (NULL), which the
 * streaming code handles; its "can't happen" exits trap.
 *
 * Lib_Memzero0.c wipes with explicit_bzero where it believes it is on
 * Linux, which TheTaaJ's libc has not - and on x86_64 crypto-c.sh compiles
 * this C as for the host (the target is x86_64-unknown-none-hardfloat,
 * which its match does not name), so __linux__ is defined there.
 * LINUX_NO_EXPLICIT_BZERO is Lib_Memzero0.c's own switch: its portable
 * wipe, a volatile loop, everywhere (it warns that it does so). */

#ifndef TAAJ_HACL_CONFIG_H
#define TAAJ_HACL_CONFIG_H

#define KRML_HOST_MALLOC(size) ((void *)0)
#define KRML_HOST_CALLOC(count, size) ((void *)0)
#define KRML_HOST_FREE(pointer) ((void)(pointer))
#define KRML_HOST_EXIT(status) __builtin_trap()
#define KRML_HOST_EPRINTF(...) ((void)0)

#define LINUX_NO_EXPLICIT_BZERO 1

#endif
