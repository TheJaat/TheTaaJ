/* taaj/keys.h - the kernel's signing key, kept by keyd, for C programs
 * (kernel-keyring-1, M4): kernel-sign's `--keyring` form, so that a
 * TheTaaJ that builds its own kernel signs it with a key that is never
 * on a disk. In libc (libc/src/keys.rs), over taaj::keyring.
 *
 * The key is kept in the system ring under a name starting "kernel."
 * (as "kernel.sign"), and reached through "keyring.admin": a program
 * must be given that name, and the ring must be unlocked.
 *
 * Errors: -1, with errno - ENOENT (no keyring.admin given, or no such
 * key and `make` 0), EAGAIN (the ring is locked), EINVAL (a NULL
 * pointer, 0 bytes or more than TAAJ_KERNEL_SIGN_MAX, a name that is no
 * kernel key's), EACCES (keyd said no: not a kernel signing key, or not
 * a signing key), ENOMEM, EIO (keyd did not answer, or another system
 * call failed). */
#ifndef _TAAJ_KEYS_H
#define _TAAJ_KEYS_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The most taaj_kernel_sign signs: keyring::SIGN_MEMORY_MAX, 64 MiB. */
#define TAAJ_KERNEL_SIGN_MAX ((size_t)64 << 20)

/* The kernel signing key `name` ("kernel." and more) opened - or, if
 * `make` is not 0 and there is none, made: a new Ed25519 key, kept in
 * the system ring, made by keyd and never seen here. Its public key in
 * `public_key`, for the loader (kernel-sign header). 0 if done. */
int taaj_kernel_key(const char *name, int make, uint8_t public_key[32]);

/* The Ed25519 signature (RFC 8032, plain: what kernel-sign writes with
 * the key's seed) of `size` bytes at `data`, by the kernel signing key
 * `name`, in `signature`. The bytes are given to keyd in a memory object
 * of their own, which keyd copies before it signs; the object is closed
 * (not zeroed: the bytes are not secret) before this returns. 0 if done. */
int taaj_kernel_sign(const char *name, const void *data, size_t size, uint8_t signature[64]);

#ifdef __cplusplus
}
#endif

#endif
