/* ccrypto.c - TheTaaJ's own cryptography (K176), from C, on TheTaaJ:
 * the crypto crate's C names (taaj/crypto.h), in libc, given the
 * standards' examples and checked against the answers OpenSSL gives for
 * them (crypto/tests/vectors/rfc.txt, host-argon2id.txt). The host tests
 * check every case; this checks that the library works where it runs -
 * compiled for x86_64 and AArch64, no_std, inside libc.a. Three times:
 * ours (taaj_*) on the CPU's own instructions where it has them (K181),
 * ours on the portable code, then the audited libraries beside it
 * (taaj_audited_*, Monocypher and BearSSL, K177), through the same table
 * of functions.
 *
 *   ccrypto      "crypto: ours runs on WHAT", "crypto: N checks, all passed" */

#include <stdio.h>
#include <string.h>
#include <taaj/crypto.h>

static int checks, failures;

/* One suite's functions: ours (taaj_*) or the audited libraries'
 * (taaj_audited_*), the same calls. */
struct suite {
    const char *name;
    void (*sha256)(const uint8_t *data, size_t length, uint8_t out[32]);
    void (*sha512)(const uint8_t *data, size_t length, uint8_t out[64]);
    int (*blake2b)(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length);
    int (*blake2s)(uint8_t *out, size_t out_length, const uint8_t *key, size_t key_length, const uint8_t *data, size_t length);
    void (*hmac_sha256)(const uint8_t *key, size_t key_length, const uint8_t *data, size_t length, uint8_t out[32]);
    void (*hmac_sha512)(const uint8_t *key, size_t key_length, const uint8_t *data, size_t length, uint8_t out[64]);
    int (*hkdf_sha256)(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length, const uint8_t *info, size_t info_length);
    int (*hkdf_sha512)(uint8_t *out, size_t out_length, const uint8_t *salt, size_t salt_length, const uint8_t *ikm, size_t ikm_length, const uint8_t *info, size_t info_length);
    void (*chacha20poly1305_seal)(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16]);
    int (*chacha20poly1305_open)(const uint8_t key[32], const uint8_t nonce[12], const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16]);
    int (*aes_gcm_seal)(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, uint8_t tag[16]);
    int (*aes_gcm_open)(const uint8_t *key, size_t key_length, const uint8_t *nonce, size_t nonce_length, const uint8_t *aad, size_t aad_length, uint8_t *data, size_t length, const uint8_t tag[16]);
    void (*x25519_public)(uint8_t public_key[32], const uint8_t secret[32]);
    int (*x25519)(uint8_t shared[32], const uint8_t secret[32], const uint8_t their_public[32]);
    void (*ed25519_public)(uint8_t public_key[32], const uint8_t seed[32]);
    void (*ed25519_sign)(uint8_t signature[64], const uint8_t seed[32], const uint8_t *message, size_t length);
    int (*ed25519_verify)(const uint8_t signature[64], const uint8_t public_key[32], const uint8_t *message, size_t length);
    int (*argon2id)(uint8_t *out, size_t out_length, const uint8_t *password, size_t password_length, const uint8_t *salt, size_t salt_length, uint32_t passes, uint32_t memory_kib, uint32_t lanes);
    void (*mldsa65_keypair)(uint8_t public_key[TAAJ_MLDSA65_PUBLIC], uint8_t secret[TAAJ_MLDSA65_SECRET], const uint8_t seed[32]);
    int (*mldsa65_sign)(uint8_t signature[TAAJ_MLDSA65_SIGNATURE], const uint8_t secret[TAAJ_MLDSA65_SECRET], const uint8_t *message, size_t length,
                        const uint8_t *context, size_t context_length, const uint8_t random[32]);
    int (*mldsa65_verify)(const uint8_t signature[TAAJ_MLDSA65_SIGNATURE], const uint8_t public_key[TAAJ_MLDSA65_PUBLIC], const uint8_t *message, size_t length,
                          const uint8_t *context, size_t context_length);
};

static const struct suite OURS = {"ours", taaj_sha256, taaj_sha512, taaj_blake2b, taaj_blake2s, taaj_hmac_sha256, taaj_hmac_sha512, taaj_hkdf_sha256, taaj_hkdf_sha512, taaj_chacha20poly1305_seal, taaj_chacha20poly1305_open, taaj_aes_gcm_seal, taaj_aes_gcm_open, taaj_x25519_public, taaj_x25519, taaj_ed25519_public, taaj_ed25519_sign, taaj_ed25519_verify, taaj_argon2id, taaj_mldsa65_keypair, taaj_mldsa65_sign, taaj_mldsa65_verify};
static const struct suite AUDITED = {"audited", taaj_audited_sha256, taaj_audited_sha512, taaj_audited_blake2b, taaj_audited_blake2s, taaj_audited_hmac_sha256, taaj_audited_hmac_sha512, taaj_audited_hkdf_sha256, taaj_audited_hkdf_sha512, taaj_audited_chacha20poly1305_seal, taaj_audited_chacha20poly1305_open, taaj_audited_aes_gcm_seal, taaj_audited_aes_gcm_open, taaj_audited_x25519_public, taaj_audited_x25519, taaj_audited_ed25519_public, taaj_audited_ed25519_sign, taaj_audited_ed25519_verify, taaj_audited_argon2id, taaj_audited_mldsa65_keypair, taaj_audited_mldsa65_sign, taaj_audited_mldsa65_verify};

/* The suite being checked. */
static const struct suite *S;


static void check(int held, const char *what)
{
    checks++;
    if (!held) {
        failures++;
        printf("crypto: failed (%s): %s\n", S->name, what);
    }
}

static int nibble(char c)
{
    return c <= '9' ? c - '0' : c - 'a' + 10;
}

/* `text`'s bytes, from hex, into `out`; how many. */
static size_t bytes(const char *text, uint8_t *out)
{
    size_t n = 0;
    for (; text[0] && text[1]; text += 2)
        out[n++] = (uint8_t)(nibble(text[0]) << 4 | nibble(text[1]));
    return n;
}

/* Whether `data` is `hex`. */
static int is(const uint8_t *data, size_t length, const char *hex)
{
    char text[2 * 256 + 1];
    for (size_t i = 0; i < length; i++)
        snprintf(text + 2 * i, 3, "%02x", data[i]);
    text[2 * length] = 0;
    return strcmp(text, hex) == 0;
}

static void hashes(void)
{
    uint8_t out[64];
    S->sha256((const uint8_t *)"abc", 3, out);
    check(is(out, 32, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"), "SHA-256 of abc (FIPS 180-4)");
    S->sha512((const uint8_t *)"abc", 3, out);
    check(is(out, 64, "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"), "SHA-512 of abc");
    check(S->blake2b(out, 64, NULL, 0, (const uint8_t *)"abc", 3) == 0 &&
              is(out, 64, "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923"),
          "BLAKE2b-512 of abc (RFC 7693)");
    if (S == &AUDITED)
        check(S->blake2s(out, 32, NULL, 0, (const uint8_t *)"abc", 3) == -1, "no BLAKE2s in the audited libraries: -1");
    else
        check(S->blake2s(out, 32, NULL, 0, (const uint8_t *)"abc", 3) == 0 && is(out, 32, "508c5e8c327c14e2e1a72ba34eeb452f37458b209ed63a294d999b4c86675982"), "BLAKE2s-256 of abc");
    check(S->blake2s(out, 33, NULL, 0, NULL, 0) == -1, "BLAKE2s refuses 33 bytes out");
    const char *jefe = "what do ya want for nothing?";
    S->hmac_sha256((const uint8_t *)"Jefe", 4, (const uint8_t *)jefe, strlen(jefe), out);
    check(is(out, 32, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"), "HMAC-SHA-256 (RFC 4231, case 2)");
    uint8_t ikm[22], salt[13], info[10];
    memset(ikm, 0x0b, sizeof ikm);
    for (int i = 0; i < 13; i++)
        salt[i] = (uint8_t)i;
    for (int i = 0; i < 10; i++)
        info[i] = (uint8_t)(0xf0 + i);
    check(S->hkdf_sha256(out, 42, salt, sizeof salt, ikm, sizeof ikm, info, sizeof info) == 0 &&
              is(out, 42, "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"),
          "HKDF-SHA-256 (RFC 5869, case 1)");
}

static void aeads(void)
{
    uint8_t key[32], nonce[12], aad[12], data[256], tag[16];
    for (int i = 0; i < 32; i++)
        key[i] = (uint8_t)(0x80 + i);
    bytes("070000004041424344454647", nonce);
    bytes("50515253c0c1c2c3c4c5c6c7", aad);
    const char *text = "Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    size_t length = strlen(text);
    memcpy(data, text, length);
    S->chacha20poly1305_seal(key, nonce, aad, sizeof aad, data, length, tag);
    check(is(data, length,
             "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b6116") &&
              is(tag, 16, "1ae10b594f09e26a7e902ecbd0600691"),
          "ChaCha20-Poly1305 seals (RFC 8439, 2.8.2)");
    tag[0] ^= 1;
    check(S->chacha20poly1305_open(key, nonce, aad, sizeof aad, data, length, tag) == -1 && data[0] == 0xd3, "a changed tag is refused, the data left as it was");
    tag[0] ^= 1;
    check(S->chacha20poly1305_open(key, nonce, aad, sizeof aad, data, length, tag) == 0 && memcmp(data, text, length) == 0, "and opens");

    memcpy(data, text, length);
    check(S->aes_gcm_seal(key, 24, nonce, sizeof nonce, aad, sizeof aad, data, length, tag) == 0 && memcmp(data, text, length) != 0, "AES-192-GCM seals");
    data[5] ^= 1;
    check(S->aes_gcm_open(key, 24, nonce, sizeof nonce, aad, sizeof aad, data, length, tag) == -1, "a changed ciphertext is refused");
    data[5] ^= 1;
    check(S->aes_gcm_open(key, 24, nonce, sizeof nonce, aad, sizeof aad, data, length, tag) == 0 && memcmp(data, text, length) == 0, "and opens");
    check(S->aes_gcm_seal(key, 20, nonce, sizeof nonce, NULL, 0, data, length, tag) == -1, "a 20-byte AES key is refused");
}

static void curves(void)
{
    uint8_t scalar[32], u[32], out[64], seed[32], public_key[32], signature[64];
    bytes("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4", scalar);
    bytes("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c", u);
    check(S->x25519(out, scalar, u) == 0 && is(out, 32, "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552"), "X25519 (RFC 7748, 5.2)");
    bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a", scalar);
    S->x25519_public(out, scalar);
    check(is(out, 32, "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"), "X25519's public key (RFC 7748, 6.1: Alice's)");
    uint8_t bob[32], bob_public[32], ours[32], theirs[32];
    memset(bob, 0x5b, sizeof bob);
    S->x25519_public(bob_public, bob);
    check(S->x25519(ours, scalar, bob_public) == 0 && S->x25519(theirs, bob, out) == 0 && taaj_equal(ours, theirs, 32), "both sides get the same secret");
    memset(u, 0, sizeof u);
    check(S->x25519(out, scalar, u) == -1, "a point of small order is refused");

    bytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60", seed);
    S->ed25519_public(public_key, seed);
    check(is(public_key, 32, "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"), "Ed25519's public key (RFC 8032, 7.1, test 1)");
    S->ed25519_sign(signature, seed, NULL, 0);
    check(is(signature, 64, "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"), "and its signature");
    check(S->ed25519_verify(signature, public_key, NULL, 0) == 0, "which verifies");
    check(S->ed25519_verify(signature, public_key, (const uint8_t *)"x", 1) == -1, "but not for another message");
}

/* ML-DSA-65 (mldsa-1): Wycheproof's signing cases from the seed of 42s
 * (mldsa_65_sign_seed_test), deterministic: the signatures' SHA-256. */
static uint8_t mldsa_public[TAAJ_MLDSA65_PUBLIC], mldsa_secret[TAAJ_MLDSA65_SECRET], mldsa_signature[TAAJ_MLDSA65_SIGNATURE];

static void post_quantum(void)
{
    uint8_t seed[32], zeros[32] = {0}, random[32], digest[32];
    const uint8_t *message = (const uint8_t *)"Hello world", *context = (const uint8_t *)"Context";
    memset(seed, 0x2a, sizeof seed);
    S->mldsa65_keypair(mldsa_public, mldsa_secret, seed);
    check(S->mldsa65_sign(mldsa_signature, mldsa_secret, message, 11, NULL, 0, zeros) == 0, "ML-DSA-65 signs");
    S->sha256(mldsa_signature, sizeof mldsa_signature, digest);
    check(is(digest, 32, "39fbbb0d97a52c79844213b325af823a7f16a174e00a5b3daeb3e6e6d1c89681"), "its deterministic signature (Wycheproof)");
    check(S->mldsa65_sign(mldsa_signature, mldsa_secret, message, 11, context, 7, zeros) == 0, "and in a context");
    S->sha256(mldsa_signature, sizeof mldsa_signature, digest);
    check(is(digest, 32, "c32dd9c1fdb53c049ebb75d98604d27593e32f5da2b1201c9289692de6ebea2e"), "that signature too (Wycheproof)");
    check(S->mldsa65_verify(mldsa_signature, mldsa_public, message, 11, context, 7) == 0, "which verifies");
    check(S->mldsa65_verify(mldsa_signature, mldsa_public, message, 11, NULL, 0) == -1, "but not without its context");
    check(S->mldsa65_verify(mldsa_signature, mldsa_public, (const uint8_t *)"Hello World", 11, context, 7) == -1, "nor for another message");
    mldsa_signature[1000] ^= 4;
    check(S->mldsa65_verify(mldsa_signature, mldsa_public, message, 11, context, 7) == -1, "nor changed");
    memset(random, 7, sizeof random);
    check(S->mldsa65_sign(mldsa_signature, mldsa_secret, message, 11, context, 7, random) == 0
              && S->mldsa65_verify(mldsa_signature, mldsa_public, message, 11, context, 7) == 0, "a hedged signature verifies");
    uint8_t long_context[256] = {0};
    check(S->mldsa65_sign(mldsa_signature, mldsa_secret, message, 11, long_context, 256, zeros) == -1, "a context of 256 bytes is refused");
    mldsa_secret[128] = 0xff;
    check(S->mldsa65_sign(mldsa_signature, mldsa_secret, message, 11, NULL, 0, zeros) == -1, "and a secret key that is none");
}

/* ML-DSA-65 across the suites (mldsa-2): ours and mldsa-native sign
 * alike from the same seed and rnd, and each verifies the other's. */
static void across(void)
{
    static uint8_t public_key[TAAJ_MLDSA65_PUBLIC], secret[TAAJ_MLDSA65_SECRET], ours[TAAJ_MLDSA65_SIGNATURE], audited[TAAJ_MLDSA65_SIGNATURE];
    uint8_t seed[32], random[32];
    const uint8_t *message = (const uint8_t *)"a package", *context = (const uint8_t *)"taaj-pkg";
    memset(seed, 0x2a, sizeof seed);
    memset(random, 7, sizeof random);
    taaj_mldsa65_keypair(public_key, secret, seed);
    check(taaj_mldsa65_sign(ours, secret, message, 9, context, 8, random) == 0
              && taaj_audited_mldsa65_sign(audited, secret, message, 9, context, 8, random) == 0
              && memcmp(ours, audited, sizeof ours) == 0, "ML-DSA-65: ours and mldsa-native sign alike");
    check(taaj_audited_mldsa65_verify(ours, public_key, message, 9, context, 8) == 0, "mldsa-native verifies ours");
    check(taaj_mldsa65_verify(audited, public_key, message, 9, context, 8) == 0, "and ours mldsa-native's");
}

static void passwords(void)
{
    uint8_t password[64], salt[16], tag[32];
    size_t length = bytes("6b87574c0614d4e7bea1893bdddc4f12591d87b49ffd0b3fc69628e0a7", password);
    bytes("54d509ea528bee83bf42e85985f26919", salt);
    check(S->argon2id(tag, sizeof tag, password, length, salt, sizeof salt, 1, 8, 1) == 0 && is(tag, 32, "a95c9ac88c301695967cfe7547d0c86865dfe272d79ad972fd8b79d3d3e6bd25"), "Argon2id, 1 pass, 8 KiB");
    check(S->argon2id(tag, sizeof tag, password, length, salt, 4, 1, 8, 1) == -1, "a 4-byte salt is refused");
    uint8_t secret[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    taaj_wipe(secret, sizeof secret);
    check(secret[0] == 0 && secret[7] == 0 && taaj_equal(secret, (const uint8_t[8]){0}, 8) == 1, "wipe and equal");
}

int main(void)
{
    /* Ours twice (K181): on what the CPU offers - its AES, GHASH and
     * SHA instructions, where it has them - and then on the portable
     * code, forced; the same checks both times. Then the audited. */
    printf("crypto: ours runs on %s\n", taaj_crypto_engine());
    const struct suite *suites[] = {&OURS, &OURS, &AUDITED};
    for (int i = 0; i < 3; i++) {
        S = suites[i];
        taaj_crypto_portable(i == 1);
        hashes();
        aeads();
        curves();
        post_quantum();
        passwords();
    }
    taaj_crypto_portable(0);
    across();
    if (failures == 0)
        printf("crypto: %d checks, all passed\n", checks);
    else
        printf("crypto: %d of %d checks failed\n", failures, checks);
    return failures != 0;
}
