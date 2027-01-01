/* audited.c - the audited libraries (K177) under one flat interface, for
 * the crypto crate's `Audited` (src/audited.rs): pointers and lengths
 * in, 0 or -1 out - no library's structures cross into Rust, so their
 * layout is C's business alone.
 *
 * Monocypher (ports/monocypher): BLAKE2b, SHA-512, HMAC-SHA-512,
 * HKDF-SHA-512, ChaCha20-Poly1305, X25519, Ed25519, Argon2id.
 * BearSSL (ports/bearssl): SHA-256, HMAC-SHA-256, HKDF-SHA-256,
 * AES-GCM (aes_ct64 and ghash_ctmul64: constant time, 64-bit).
 * HACL* (ports/hacl-blake2s, k180-2): BLAKE2s, formally verified. */

#include <stddef.h>
#include <stdint.h>

#include "bearssl.h"
#include "monocypher-ed25519.h"
#include "monocypher.h"

/* ---- BearSSL ---- */

void __taaj_audited_sha256(uint8_t out[32], const uint8_t *data, size_t length)
{
    br_sha256_context context;
    br_sha256_init(&context);
    br_sha256_update(&context, data, length);
    br_sha256_out(&context, out);
}

void __taaj_audited_hmac_sha256(uint8_t out[32], const uint8_t *key, size_t key_length, const uint8_t *data, size_t length)
{
    br_hmac_key_context keyed;
    br_hmac_context context;
    br_hmac_key_init(&keyed, &br_sha256_vtable, key, key_length);
    br_hmac_init(&context, &keyed, 0);
    br_hmac_update(&context, data, length);
    br_hmac_out(&context, out);
    crypto_wipe(&keyed, sizeof keyed);
    crypto_wipe(&context, sizeof context);
}

/* -1 for more than 255 outputs of SHA-256, as RFC 5869 says. */
int __taaj_audited_hkdf_sha256(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length,
                             const uint8_t *info, size_t info_length)
{
    if (out_length > 255 * 32)
        return -1;
    br_hkdf_context context;
    br_hkdf_init(&context, &br_sha256_vtable, salt, salt_length);
    br_hkdf_inject(&context, ikm, ikm_length);
    br_hkdf_flip(&context);
    br_hkdf_produce(&context, info, info_length, out, out_length);
    crypto_wipe(&context, sizeof context);
    return 0;
}

static int gcm_start(br_aes_ct64_ctr_keys *keys, br_gcm_context *gcm, const uint8_t *key, size_t key_length, const uint8_t *nonce,
                     size_t nonce_length, const uint8_t *aad, size_t aad_length)
{
    if ((key_length != 16 && key_length != 24 && key_length != 32) || nonce_length == 0)
        return -1;
    br_aes_ct64_ctr_init(keys, key, key_length);
    br_gcm_init(gcm, &keys->vtable, br_ghash_ctmul64);
    br_gcm_reset(gcm, nonce, nonce_length);
    br_gcm_aad_inject(gcm, aad, aad_length);
    br_gcm_flip(gcm);
    return 0;
}

int __taaj_audited_aes_gcm_seal(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad,
                              size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16])
{
    br_aes_ct64_ctr_keys keys;
    br_gcm_context gcm;
    if (gcm_start(&keys, &gcm, key, key_length, nonce, nonce_length, aad, aad_length) != 0)
        return -1;
    br_gcm_run(&gcm, 1, data, length);
    br_gcm_get_tag(&gcm, tag);
    crypto_wipe(&keys, sizeof keys);
    crypto_wipe(&gcm, sizeof gcm);
    return 0;
}

/* BearSSL decrypts while it hashes, so the tag is known only after:
 * on a wrong one, the data is encrypted again - counter mode is its own
 * inverse - and given back as it came. */
int __taaj_audited_aes_gcm_open(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad,
                              size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16])
{
    br_aes_ct64_ctr_keys keys;
    br_gcm_context gcm;
    if (gcm_start(&keys, &gcm, key, key_length, nonce, nonce_length, aad, aad_length) != 0)
        return -1;
    br_gcm_run(&gcm, 0, data, length);
    int good = (int)br_gcm_check_tag(&gcm, tag);
    if (!good) {
        br_gcm_reset(&gcm, nonce, nonce_length);
        br_gcm_aad_inject(&gcm, aad, aad_length);
        br_gcm_flip(&gcm);
        br_gcm_run(&gcm, 1, data, length);
    }
    crypto_wipe(&keys, sizeof keys);
    crypto_wipe(&gcm, sizeof gcm);
    return good ? 0 : -1;
}

/* ---- Monocypher ---- */

int __taaj_audited_blake2b(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length)
{
    if (out_length < 1 || out_length > 64 || key_length > 64)
        return -1;
    crypto_blake2b_keyed(out, out_length, key, key_length, data, length);
    return 0;
}

void __taaj_audited_sha512(uint8_t out[64], const uint8_t *data, size_t length)
{
    crypto_sha512(out, data, length);
}

void __taaj_audited_hmac_sha512(uint8_t out[64], const uint8_t *key, size_t key_length, const uint8_t *data, size_t length)
{
    crypto_sha512_hmac(out, key, key_length, data, length);
}

int __taaj_audited_hkdf_sha512(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length,
                             const uint8_t *info, size_t info_length)
{
    if (out_length > 255 * 64)
        return -1;
    crypto_sha512_hkdf(out, out_length, ikm, ikm_length, salt, salt_length, info, info_length);
    return 0;
}

void __taaj_audited_chacha20poly1305_seal(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data,
                                        size_t length, uint8_t tag[16])
{
    crypto_aead_ctx context;
    crypto_aead_init_ietf(&context, key, nonce);
    crypto_aead_write(&context, data, tag, aad, aad_length, data, length);
    crypto_wipe(&context, sizeof context);
}

int __taaj_audited_chacha20poly1305_open(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data,
                                       size_t length, const uint8_t tag[16])
{
    crypto_aead_ctx context;
    crypto_aead_init_ietf(&context, key, nonce);
    int mismatch = crypto_aead_read(&context, data, tag, aad, aad_length, data, length);
    crypto_wipe(&context, sizeof context);
    return mismatch ? -1 : 0;
}

/* Bernstein's ChaCha20 and bare Poly1305 (ssh-1: SSH's
   chacha20-poly1305@openssh.com is built from the two), in place. */
void __taaj_audited_chacha20_djb(const uint8_t key[32], const uint8_t nonce[8], uint64_t counter, uint8_t *data, size_t length)
{
    crypto_chacha20_djb(data, data, length, key, nonce, counter);
}

void __taaj_audited_poly1305(uint8_t tag[16], const uint8_t key[32], const uint8_t *data, size_t length)
{
    crypto_poly1305(tag, data, length, key);
}

void __taaj_audited_x25519_raw(uint8_t out[32], const uint8_t scalar[32], const uint8_t point[32])
{
    crypto_x25519(out, scalar, point);
}

/* P-256 (BearSSL's ec_p256_m31): the point 04 || x || y times the
   big-endian scalar, in place. 1 on success, 0 if the point is not on the
   curve; the identity comes back as all zeros (audited.rs refuses it). */
int __taaj_audited_p256_mul(uint8_t point[65], const uint8_t scalar[32])
{
    return (int)br_ec_p256_m31.mul(point, 65, scalar, 32, BR_EC_secp256r1);
}

/* RSA PKCS #1 v1.5 (BearSSL's i31): the signature checked and its hash
   written to hash_out; 1 if the padding and DigestInfo were right. hash:
   0 SHA-256, 1 SHA-384, 2 SHA-512. */
int __taaj_audited_rsa_pkcs1_vrfy(const uint8_t *n, size_t n_length, const uint8_t *e, size_t e_length,
    const uint8_t *signature, size_t length, int hash, uint8_t *hash_out, size_t hash_length)
{
    static const unsigned char *const oids[3] = { BR_HASH_OID_SHA256, BR_HASH_OID_SHA384, BR_HASH_OID_SHA512 };
    br_rsa_public_key key = { (unsigned char *)n, n_length, (unsigned char *)e, e_length };
    if (hash < 0 || hash > 2)
        return 0;
    return (int)br_rsa_i31_pkcs1_vrfy(signature, length, oids[hash], hash_length, &key, hash_out);
}

/* RSA's public operation, x = x^e mod n in place (BearSSL's i31); 1 on
   success, 0 if x is not below n or not n's length. */
int __taaj_audited_rsa_public(uint8_t *x, size_t length, const uint8_t *n, size_t n_length, const uint8_t *e, size_t e_length)
{
    br_rsa_public_key key = { (unsigned char *)n, n_length, (unsigned char *)e, e_length };
    return (int)br_rsa_i31_public(x, length, &key);
}

/* ECDSA on P-256 (BearSSL's i31 code over ec_p256_m31): the raw r || s
   signature by 04 || x || y over a hash; 1 if good. */
int __taaj_audited_ecdsa_p256_vrfy(const uint8_t *hash, size_t hash_length, const uint8_t point[65], const uint8_t signature[64])
{
    br_ec_public_key key = { BR_EC_secp256r1, (unsigned char *)point, 65 };
    return (int)br_ecdsa_i31_vrfy_raw(&br_ec_p256_m31, hash, hash_length, &key, signature, 64);
}

/* ECDSA on P-384 (BearSSL's i31 code over ec_prime_i31): the raw r || s
   signature by 04 || x || y over a hash; 1 if good. */
int __taaj_audited_ecdsa_p384_vrfy(const uint8_t *hash, size_t hash_length, const uint8_t point[97], const uint8_t signature[96])
{
    br_ec_public_key key = { BR_EC_secp384r1, (unsigned char *)point, 97 };
    return (int)br_ecdsa_i31_vrfy_raw(&br_ec_prime_i31, hash, hash_length, &key, signature, 96);
}

/* ECDSA on P-256, signed (BearSSL's i31 code over ec_p256_m31, its nonce
   RFC 6979's under the message's own hash): r || s into signature; its
   length (64), or 0 if the key is not one. hash: 0 SHA-256, 1 SHA-384,
   2 SHA-512. */
size_t __taaj_audited_ecdsa_p256_sign(uint8_t signature[64], const uint8_t key[32], const uint8_t *hash_value, int hash)
{
    static const br_hash_class *const classes[3] = { &br_sha256_vtable, &br_sha384_vtable, &br_sha512_vtable };
    br_ec_private_key private_key = { BR_EC_secp256r1, (unsigned char *)key, 32 };
    if (hash < 0 || hash > 2)
        return 0;
    return br_ecdsa_i31_sign_raw(&br_ec_p256_m31, classes[hash], hash_value, &private_key, signature);
}

void __taaj_audited_x25519_public(uint8_t public_key[32], const uint8_t secret[32])
{
    crypto_x25519_public_key(public_key, secret);
}

void __taaj_audited_ed25519_public(uint8_t public_key[32], const uint8_t seed[32])
{
    uint8_t copy[32], secret[64];
    for (int i = 0; i < 32; i++)
        copy[i] = seed[i];
    crypto_ed25519_key_pair(secret, public_key, copy); /* wipes `copy` */
    crypto_wipe(secret, sizeof secret);
}

void __taaj_audited_ed25519_sign(uint8_t signature[64], const uint8_t seed[32], const uint8_t *message, size_t length)
{
    uint8_t copy[32], secret[64], public_key[32];
    for (int i = 0; i < 32; i++)
        copy[i] = seed[i];
    crypto_ed25519_key_pair(secret, public_key, copy);
    crypto_ed25519_sign(signature, secret, message, length);
    crypto_wipe(secret, sizeof secret);
}

int __taaj_audited_ed25519_verify(const uint8_t signature[64], const uint8_t public_key[32], const uint8_t *message, size_t length)
{
    return crypto_ed25519_check(signature, public_key, message, length) == 0 ? 0 : -1;
}

/* `work` must be `memory_kib` KiB, 8-byte aligned: the caller's, as
 * Monocypher asks (it allocates nothing). */
void __taaj_audited_argon2id(uint8_t *out, uint32_t out_length, void *work, uint32_t passes, uint32_t memory_kib, uint32_t lanes,
                           const uint8_t *password, uint32_t password_length, const uint8_t *salt, uint32_t salt_length,
                           const uint8_t *secret, uint32_t secret_length, const uint8_t *ad, uint32_t ad_length)
{
    crypto_argon2_config config = {CRYPTO_ARGON2_ID, memory_kib, passes, lanes};
    crypto_argon2_inputs inputs = {password, salt, password_length, salt_length};
    crypto_argon2_extras extras = {secret, ad, secret_length, ad_length};
    crypto_argon2(out, out_length, work, config, inputs, extras);
}

/* ---- HACL* ---- */

/* Hacl_Hash_Blake2s.h's, under crypto/c/hacl/python_hacl_namespaces.h's
 * name; declared here so that this file needs none of HACL*'s headers. */
void taaj_hacl_Hacl_Hash_Blake2s_hash_with_key(uint8_t *output, uint32_t output_len, uint8_t *input, uint32_t input_len,
                                               uint8_t *key, uint32_t key_len);

int __taaj_audited_blake2s(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length)
{
    /* HACL*'s lengths are 32-bit. It reads key and data only. */
    if (out_length < 1 || out_length > 32 || key_length > 32 || length > UINT32_MAX)
        return -1;
    taaj_hacl_Hacl_Hash_Blake2s_hash_with_key(out, (uint32_t)out_length, (uint8_t *)data, (uint32_t)length, (uint8_t *)key,
                                              (uint32_t)key_length);
    return 0;
}
