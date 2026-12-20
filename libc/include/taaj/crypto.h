/* taaj/crypto.h - TheTaaJ's own cryptography (K176): the crypto crate's
 * C names, in libc. Pointers and lengths; 0 for done and -1 for refused
 * (a length out of range, a tag or signature that does not match, a bad
 * public key) where an int is returned. NULL with a length of 0 is an
 * empty piece.
 *
 * Not yet for real secrets: until it has passed the differential tests
 * and the checks of constant time (K178, K179), secrets that matter use
 * the audited libraries (K177), the taaj_audited_ names below. */
#ifndef _TAAJ_CRYPTO_H
#define _TAAJ_CRYPTO_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Hashes (FIPS 180-4, RFC 7693). BLAKE2b's output is 1 to 64 bytes and
 * its key 0 to 64; BLAKE2s's 1 to 32 and 0 to 32. */
void taaj_sha256(const uint8_t *data, size_t length, uint8_t out[32]);
void taaj_sha512(const uint8_t *data, size_t length, uint8_t out[64]);
int taaj_blake2b(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length);
int taaj_blake2s(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length);

/* MACs and key derivation (RFC 2104, RFC 5869). HKDF gives at most 255
 * hash outputs. */
void taaj_hmac_sha256(const uint8_t *key, size_t key_length, const uint8_t *data, size_t length, uint8_t out[32]);
void taaj_hmac_sha512(const uint8_t *key, size_t key_length, const uint8_t *data, size_t length, uint8_t out[64]);
int taaj_hkdf_sha256(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length, const uint8_t *info, size_t info_length);
int taaj_hkdf_sha512(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length, const uint8_t *info, size_t info_length);

/* Authenticated encryption, in place (RFC 8439; NIST SP 800-38D with a
 * 16-, 24- or 32-byte key and any nonce but an empty one). open checks
 * the tag first: -1, and the data as it came, if it is wrong. Never use
 * a nonce twice with one key. */
void taaj_chacha20poly1305_seal(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16]);
int taaj_chacha20poly1305_open(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16]);
int taaj_aes_gcm_seal(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16]);
int taaj_aes_gcm_open(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16]);

/* Key agreement (RFC 7748). taaj_x25519 refuses an all-zero result: the
 * other side's key was a point of small order. */
void taaj_x25519_public(uint8_t public_key[32], const uint8_t secret[32]);
int taaj_x25519(uint8_t shared[32], const uint8_t secret[32], const uint8_t their_public[32]);

/* Signatures (RFC 8032): a 32-byte secret seed, a 32-byte public key, a
 * 64-byte signature. verify is strict: -1 for a non-canonical S or key. */
void taaj_ed25519_public(uint8_t public_key[32], const uint8_t seed[32]);
void taaj_ed25519_sign(uint8_t signature[64], const uint8_t seed[32], const uint8_t *message, size_t length);
int taaj_ed25519_verify(const uint8_t signature[64], const uint8_t public_key[32], const uint8_t *message, size_t length);

/* Post-quantum signatures (FIPS 204, mldsa-1): ML-DSA-65. A key pair
 * from 32 random bytes; a signature of a message in a context of at
 * most 255 bytes (-1 beyond, or for a secret key that is not one), with
 * 32 random bytes (the hedged signature) or 32 zeros (the deterministic
 * one); verify is 0 for a good signature, -1 otherwise. */
#define TAAJ_MLDSA65_PUBLIC 1952
#define TAAJ_MLDSA65_SECRET 4032
#define TAAJ_MLDSA65_SIGNATURE 3309
void taaj_mldsa65_keypair(uint8_t public_key[TAAJ_MLDSA65_PUBLIC], uint8_t secret[TAAJ_MLDSA65_SECRET], const uint8_t seed[32]);
int taaj_mldsa65_sign(uint8_t signature[TAAJ_MLDSA65_SIGNATURE], const uint8_t secret[TAAJ_MLDSA65_SECRET], const uint8_t *message, size_t length,
                      const uint8_t *context, size_t context_length, const uint8_t random[32]);
int taaj_mldsa65_verify(const uint8_t signature[TAAJ_MLDSA65_SIGNATURE], const uint8_t public_key[TAAJ_MLDSA65_PUBLIC], const uint8_t *message, size_t length,
                        const uint8_t *context, size_t context_length);

/* Passwords (RFC 9106): Argon2id, a tag of at least 4 bytes, a salt of at
 * least 8, at least 8 KiB of memory per lane. */
int taaj_argon2id(uint8_t *out, size_t out_length, const uint8_t *password, size_t password_length, const uint8_t *salt, size_t salt_length, uint32_t passes, uint32_t memory_kib, uint32_t lanes);

/* The same, from the audited libraries beside ours (K177): Monocypher
 * 4.0.3 (BLAKE2b, SHA-512 and its HMAC and HKDF, ChaCha20-Poly1305,
 * X25519, Ed25519, Argon2id) and BearSSL 0.6 (SHA-256 and its HMAC and
 * HKDF, AES-GCM), in ports/, and HACL*'s formally verified BLAKE2s
 * (ports/hacl-blake2s, k180-2: neither of the two has BLAKE2s). Each
 * refuses what ours refuses (taaj_audited_blake2s also more than 4 GiB
 * of data: HACL*'s lengths are 32-bit). One
 * known difference: taaj_audited_ed25519_verify accepts an R that
 * encodes x = 0 with the sign bit set, which ours refuses. Until K180,
 * secrets that matter use these. */
void taaj_audited_sha256(const uint8_t *data, size_t length, uint8_t out[32]);
void taaj_audited_sha512(const uint8_t *data, size_t length, uint8_t out[64]);
int taaj_audited_blake2b(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length);
int taaj_audited_blake2s(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length);
void taaj_audited_hmac_sha256(const uint8_t *key, size_t key_length, const uint8_t *data, size_t length, uint8_t out[32]);
void taaj_audited_hmac_sha512(const uint8_t *key, size_t key_length, const uint8_t *data, size_t length, uint8_t out[64]);
int taaj_audited_hkdf_sha256(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length, const uint8_t *info, size_t info_length);
int taaj_audited_hkdf_sha512(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length, const uint8_t *info, size_t info_length);
void taaj_audited_chacha20poly1305_seal(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16]);
int taaj_audited_chacha20poly1305_open(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16]);
int taaj_audited_aes_gcm_seal(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16]);
int taaj_audited_aes_gcm_open(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16]);
void taaj_audited_x25519_public(uint8_t public_key[32], const uint8_t secret[32]);
int taaj_audited_x25519(uint8_t shared[32], const uint8_t secret[32], const uint8_t their_public[32]);
void taaj_audited_ed25519_public(uint8_t public_key[32], const uint8_t seed[32]);
void taaj_audited_ed25519_sign(uint8_t signature[64], const uint8_t seed[32], const uint8_t *message, size_t length);
int taaj_audited_ed25519_verify(const uint8_t signature[64], const uint8_t public_key[32], const uint8_t *message, size_t length);
int taaj_audited_argon2id(uint8_t *out, size_t out_length, const uint8_t *password, size_t password_length, const uint8_t *salt, size_t salt_length, uint32_t passes, uint32_t memory_kib, uint32_t lanes);
/* ML-DSA-65: mldsa-native (mldsa-2). */
void taaj_audited_mldsa65_keypair(uint8_t public_key[TAAJ_MLDSA65_PUBLIC], uint8_t secret[TAAJ_MLDSA65_SECRET], const uint8_t seed[32]);
int taaj_audited_mldsa65_sign(uint8_t signature[TAAJ_MLDSA65_SIGNATURE], const uint8_t secret[TAAJ_MLDSA65_SECRET], const uint8_t *message, size_t length,
                              const uint8_t *context, size_t context_length, const uint8_t random[32]);
int taaj_audited_mldsa65_verify(const uint8_t signature[TAAJ_MLDSA65_SIGNATURE], const uint8_t public_key[TAAJ_MLDSA65_PUBLIC], const uint8_t *message,
                                size_t length, const uint8_t *context, size_t context_length);

/* Comparing secrets in a time that does not depend on where they differ
 * (1 if equal), and wiping them so the compiler cannot skip it. */
int taaj_equal(const uint8_t *a, const uint8_t *b, size_t length);
void taaj_wipe(uint8_t *secret, size_t length);

/* The CPU's own instructions (K181): what ours runs on - "portable", or
 * e.g. "AES-NI and PCLMULQDQ, SHA-NI, SHA512" - and the knob: nonzero
 * for the portable code from now on, 0 for the CPU's again. */
const char *taaj_crypto_engine(void);
void taaj_crypto_portable(int portable);

#ifdef __cplusplus
}
#endif

#endif
