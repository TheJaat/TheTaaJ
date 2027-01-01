/* libgcrypt-test.c - libgcrypt's and libgpg-error's boot test on TheTaaJ
 * (webkit-1; ports/libgcrypt).
 *
 * 1. The build: the release, secure memory as WebKit starts it, the
 *    standard generator, the algorithms WebKit's Web Crypto asks for
 *    present and the ones left out refused.
 * 2. Known answers, published (FIPS 180, SP 800-38A, the GCM paper,
 *    RFC 3394, RFC 2202 and 4231, RFC 6070, RFC 8032, RFC 7748): SHA-1,
 *    SHA-256, SHA-384, SHA-512, AES-CBC, AES-CTR (the counter's wrap
 *    too), AES-GCM, AES-KW, HMAC, PBKDF2, Ed25519, X25519.
 * 3. Project Wycheproof's vectors (testdata/wycheproof.txt, made by
 *    ports/libgcrypt/wycheproof.py): AES-GCM, AES-KW, AES-CBC, ECDH,
 *    ECDSA and RSA (OAEP, PSS, PKCS #1 v1.5) on WebKit's curves and
 *    hashes, Ed25519, X25519, HMAC, PBKDF2 - valid ones must pass,
 *    invalid ones must be refused, and the counts are pinned.
 * 4. Keys made here: RSA, ECDSA and ECDH on P-256, P-384 and P-521,
 *    Ed25519; every operation both ways, with no two signatures or
 *    ciphertexts of one message alike (a nonce or salt used twice would
 *    be).
 * 5. The generator: getentropy its only source, bytes that differ and
 *    are spread, nonces.
 * 6. Hostile input: S-expressions broken and nested past reason, points
 *    not on their curves, signatures out of range, keys of the wrong
 *    size, tags cut short, ciphertexts garbled, and 3000 S-expressions
 *    changed at random (a fixed generator: the counts are pinned).
 * 7. Threads: four at once hashing, encrypting and drawing random
 *    bytes, each answer checked.
 * 8. Upstream's tests (tests/, built for TheTaaJ), each run on its own
 *    and required to exit 0. */
#define PORT_TEST "libgcrypt-test"
#include "port-test.h"

#include <errno.h>
#include <fcntl.h>
#include <gcrypt.h>
#include <pthread.h>
#include <spawn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

/* Pinned from the host's run of this program on the same release and
 * options (the vectors are Wycheproof's, the changed S-expressions
 * this program's own); checked on both machines. */
#define PINNED_VECTORS 5203
#define PINNED_ACCEPTABLE 290
#define PINNED_SKIPPED 1
#define PINNED_LENIENT 7
#define PINNED_CALLER 99
#define PINNED_SEXP_PARSED 724
#define PINNED_SEXP_REFUSED 2276
/* Hostile S-expressions per run: 3000 in the boots (pinned); the host's
 * fuzzing run gives many more (-DHOSTILE_ROUNDS=...). */
#ifndef HOSTILE_ROUNDS
#define HOSTILE_ROUNDS 3000
#endif

/* ---- helpers ---- */

static int unhex(const char *hex, unsigned char **out, size_t *length) {
    *out = NULL;
    *length = 0;
    if (strcmp(hex, "-") == 0) {
        *out = malloc(1);
        return *out != NULL;
    }
    size_t n = strlen(hex);
    if (n % 2)
        return 0;
    unsigned char *bytes = malloc(n / 2 + 1);
    if (!bytes)
        return 0;
    for (size_t i = 0; i < n / 2; i++) {
        unsigned value = 0;
        for (int j = 0; j < 2; j++) {
            char c = hex[2 * i + j];
            value <<= 4;
            if (c >= '0' && c <= '9')
                value |= (unsigned)(c - '0');
            else if (c >= 'a' && c <= 'f')
                value |= (unsigned)(c - 'a' + 10);
            else {
                free(bytes);
                return 0;
            }
        }
        bytes[i] = (unsigned char)value;
    }
    *out = bytes;
    *length = n / 2;
    return 1;
}

/* HEX as bytes, equal to BYTES of LENGTH. */
static int same_hex(const unsigned char *bytes, size_t length, const char *hex) {
    unsigned char *want = NULL;
    size_t n;
    if (!unhex(hex, &want, &n))
        return 0;
    int same = n == length && memcmp(want, bytes, n) == 0;
    free(want);
    return same;
}

static int md_named(const char *name) {
    if (strcmp(name, "sha1") == 0)
        return GCRY_MD_SHA1;
    if (strcmp(name, "sha256") == 0)
        return GCRY_MD_SHA256;
    if (strcmp(name, "sha384") == 0)
        return GCRY_MD_SHA384;
    if (strcmp(name, "sha512") == 0)
        return GCRY_MD_SHA512;
    return 0;
}

static int mac_named(const char *name) {
    if (strcmp(name, "sha1") == 0)
        return GCRY_MAC_HMAC_SHA1;
    if (strcmp(name, "sha256") == 0)
        return GCRY_MAC_HMAC_SHA256;
    if (strcmp(name, "sha384") == 0)
        return GCRY_MAC_HMAC_SHA384;
    if (strcmp(name, "sha512") == 0)
        return GCRY_MAC_HMAC_SHA512;
    return 0;
}

static const char *curve_named(const char *name) {
    if (strcmp(name, "p256") == 0)
        return "NIST P-256";
    if (strcmp(name, "p384") == 0)
        return "NIST P-384";
    if (strcmp(name, "p521") == 0)
        return "NIST P-521";
    return NULL;
}

static int aes_for(size_t key_length) {
    switch (key_length) {
    case 16:
        return GCRY_CIPHER_AES128;
    case 24:
        return GCRY_CIPHER_AES192;
    case 32:
        return GCRY_CIPHER_AES256;
    default:
        return 0;
    }
}

/* An MPI of SEXP's TOKEN, as unsigned big-endian bytes, left-padded
 * with zeros to WIDTH (or as long as it is, with WIDTH 0). */
static int token_bytes(gcry_sexp_t sexp, const char *token, size_t width, unsigned char *out, size_t *length) {
    gcry_sexp_t part = gcry_sexp_find_token(sexp, token, 0);
    if (!part)
        return 0;
    gcry_mpi_t mpi = gcry_sexp_nth_mpi(part, 1, GCRYMPI_FMT_USG);
    gcry_sexp_release(part);
    if (!mpi)
        return 0;
    size_t n = 0;
    int ok = gcry_mpi_print(GCRYMPI_FMT_USG, NULL, 0, &n, mpi) == 0;
    if (ok && width) {
        if (n > width)
            ok = 0;
        else {
            memset(out, 0, width - n);
            ok = gcry_mpi_print(GCRYMPI_FMT_USG, out + (width - n), n, NULL, mpi) == 0;
            *length = width;
        }
    } else if (ok) {
        ok = gcry_mpi_print(GCRYMPI_FMT_USG, out, n, &n, mpi) == 0;
        *length = n;
    }
    gcry_mpi_release(mpi);
    return ok;
}

/* ---- 1. the build ---- */

/* The page holding `p`. */
static void *page_of(const void *p)
{
    long size = sysconf(_SC_PAGESIZE);
    return (void *)((uintptr_t)p & ~((uintptr_t)(size > 0 ? size : 4096) - 1));
}

/* Whether the page holding `p` is reserved memory, which TheTaaJ never
 * swaps (only paged objects - the heap's swap pieces, files' pages - go
 * out): the kernel's MEMORY_PROTECT, under mprotect, takes reserved
 * memory only (TheKernel process.rs, protect_memory) and refuses the
 * rest. */
static int reserved_page(const void *p)
{
    return mprotect(page_of(p), (size_t)sysconf(_SC_PAGESIZE), PROT_READ | PROT_WRITE) == 0;
}

/* Whether the page holding `p` is in a mapping mmap made: TheTaaJ's
 * msync answers ENOMEM for anything else, the heap's blocks among them
 * (libc/c/mmap.c), as Linux does only for an address not mapped at all.
 * So a secure block in the heap - an overflow pool taken from malloc,
 * as upstream takes it - fails this on TheTaaJ. */
static int mmap_page(const void *p)
{
    return msync(page_of(p), (size_t)sysconf(_SC_PAGESIZE), MS_SYNC) == 0;
}

static void build(void) {
    /* As WebKit's PAL::GCrypt::initialize starts it. */
    const char *version = gcry_check_version(NULL);
    check(version && strcmp(version, "1.12.5") == 0);
    check(gcry_check_version("1.12.5") != NULL);
    check(gcry_check_version("1.13.0") == NULL);
    check(gcry_control(GCRYCTL_INIT_SECMEM, 16384, 0) == 0);
    check(gcry_control(GCRYCTL_INITIALIZATION_FINISHED, 0) == 0);
    check(gcry_control(GCRYCTL_INITIALIZATION_FINISHED_P) != 0);
    check(gcry_fips_mode_active() == 0);
    check(strcmp(gpg_error_check_version(NULL), "1.62") == 0);

    int type = -1;
    check(gcry_control(GCRYCTL_GET_CURRENT_RNG_TYPE, &type) == 0 && type == GCRY_RNG_TYPE_STANDARD);

    /* Secure memory: the pool WebKit asks for, on pages no swap takes
     * (mmap's reserved memory), and outside the ordinary heap. */
    void *secret = gcry_malloc_secure(256);
    check(secret != NULL && gcry_is_secure(secret));
    check(reserved_page(secret) && mmap_page(secret));
    void *plain = gcry_malloc(256);
    check(plain != NULL && !gcry_is_secure(plain));
    gcry_free(secret);
    gcry_free(plain);
    /* Past the 16 KiB pool, an overflow pool: on TheTaaJ mapped, as the
     * pool is, not taken from the heap (ports/libgcrypt/libgcrypt.patch),
     * and still secure memory (an overflow pool is 32 KiB: no block
     * larger). Twice, so a second pool is made. */
    void *big = gcry_xmalloc_secure(20000), *bigger = gcry_xmalloc_secure(30000);
    check(big != NULL && gcry_is_secure(big) && bigger != NULL && gcry_is_secure(bigger));
    check(reserved_page(big) && reserved_page((char *)big + 19999));
    check(reserved_page(bigger) && reserved_page((char *)bigger + 29999));
    check(mmap_page(big) && mmap_page((char *)big + 19999));
    check(mmap_page(bigger) && mmap_page((char *)bigger + 29999));
#ifndef __linux__
    /* The control, on TheTaaJ (whose target defines no __linux__; on
     * Linux msync takes the heap too): the heap's memory is not mmap's. */
    void *heap = malloc(4 * 4096 * 4);
    check(heap != NULL && !mmap_page((char *)heap + 4096 * 8) && errno == ENOMEM);
    free(heap);
#endif
    memset(big, 0x5a, 20000);
    memset(bigger, 0xa5, 30000);
    check(((unsigned char *)big)[19999] == 0x5a && ((unsigned char *)bigger)[29999] == 0xa5);
    gcry_free(big);
    gcry_free(bigger);
    gcry_cipher_hd_t secure_cipher;
    check(gcry_cipher_open(&secure_cipher, GCRY_CIPHER_AES256, GCRY_CIPHER_MODE_GCM, GCRY_CIPHER_SECURE) == 0);
    gcry_cipher_close(secure_cipher);

    /* What WebKit asks for is there. */
    static const int ciphers[] = {GCRY_CIPHER_AES128, GCRY_CIPHER_AES192, GCRY_CIPHER_AES256};
    for (size_t i = 0; i < sizeof ciphers / sizeof ciphers[0]; i++)
        check(gcry_cipher_test_algo(ciphers[i]) == 0);
    static const int digests[] = {GCRY_MD_SHA1, GCRY_MD_SHA256, GCRY_MD_SHA384, GCRY_MD_SHA512};
    for (size_t i = 0; i < sizeof digests / sizeof digests[0]; i++)
        check(gcry_md_test_algo(digests[i]) == 0);
    static const int macs[] = {GCRY_MAC_HMAC_SHA1, GCRY_MAC_HMAC_SHA256, GCRY_MAC_HMAC_SHA384, GCRY_MAC_HMAC_SHA512};
    for (size_t i = 0; i < sizeof macs / sizeof macs[0]; i++)
        check(gcry_mac_test_algo(macs[i]) == 0);
    check(gcry_pk_test_algo(GCRY_PK_RSA) == 0);
    check(gcry_pk_test_algo(GCRY_PK_ECC) == 0);
    static const char *const curves[] = {"NIST P-256", "NIST P-384", "NIST P-521", "Ed25519", "Curve25519"};
    for (size_t i = 0; i < sizeof curves / sizeof curves[0]; i++) {
        gcry_ctx_t context = NULL;
        check(gcry_mpi_ec_new(&context, NULL, curves[i]) == 0 && context != NULL);
        gcry_ctx_release(context);
    }

    /* And what this build leaves out is refused. */
    static const int no_ciphers[] = {GCRY_CIPHER_CHACHA20, GCRY_CIPHER_CAMELLIA128, GCRY_CIPHER_3DES, GCRY_CIPHER_ARCFOUR,
        GCRY_CIPHER_TWOFISH, GCRY_CIPHER_SM4};
    for (size_t i = 0; i < sizeof no_ciphers / sizeof no_ciphers[0]; i++)
        check(gcry_cipher_test_algo(no_ciphers[i]) != 0);
    static const int no_digests[] = {GCRY_MD_MD5, GCRY_MD_RMD160, GCRY_MD_MD4, GCRY_MD_WHIRLPOOL, GCRY_MD_SM3};
    for (size_t i = 0; i < sizeof no_digests / sizeof no_digests[0]; i++)
        check(gcry_md_test_algo(no_digests[i]) != 0);
    check(gcry_pk_test_algo(GCRY_PK_DSA) != 0);
    check(gcry_pk_test_algo(GCRY_PK_ELG) != 0);
    unsigned char key[32];
    check(gcry_kdf_derive("p", 1, GCRY_KDF_SCRYPT, 16, "salt", 4, 1, sizeof key, key) != 0);

    /* The configuration, for the log: which CPU features are used. */
    gcry_control(GCRYCTL_PRINT_CONFIG, stdout);
}

/* ---- 2. known answers ---- */

static const char m448[] = "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
static const char m896[] = "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";

struct digest_answer {
    int algorithm;
    const char *abc, *m448, *m896, *million, *empty;
};

static const struct digest_answer digest_answers[] = {
    {GCRY_MD_SHA1, "a9993e364706816aba3e25717850c26c9cd0d89d", "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
        "a49b2446a02c645bf419f995b67091253a04a259", "34aa973cd4c4daa4f61eeb2bdbad27316534016f",
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"},
    {GCRY_MD_SHA256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"},
    {GCRY_MD_SHA384, "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
        "3391fdddfc8dc7393707a65b1b4709397cf8b1d162af05abfe8f450de5f36bc6b0455a8520bc4e6f5fe95b1fe3c8452b",
        "09330c33f71147e83d192fc782cd1b4753111b173b3b05d22fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039",
        "9d0e1809716474cb086e834e310a4a1ced149e9c00f248527972cec5704c2a5b07b8b3dc38ecc4ebae97ddd87f3d8985",
        "38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b"},
    {GCRY_MD_SHA512,
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
        "204a8fc6dda82f0a0ced7beb8e08a41657c16ef468b228a8279be331a703c33596fd15c13b1b07f9aa1d3bea57789ca031ad85c7a71dd70354ec631238ca3445",
        "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909",
        "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973ebde0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b",
        "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"},
};

static void digests(void) {
    static char million[1000000];
    memset(million, 'a', sizeof million);
    for (size_t i = 0; i < sizeof digest_answers / sizeof digest_answers[0]; i++) {
        const struct digest_answer *a = &digest_answers[i];
        unsigned length = gcry_md_get_algo_dlen(a->algorithm);
        unsigned char out[64];
        check(length > 0 && length <= sizeof out);
        gcry_md_hash_buffer(a->algorithm, out, "abc", 3);
        check(same_hex(out, length, a->abc));
        gcry_md_hash_buffer(a->algorithm, out, m448, strlen(m448));
        check(same_hex(out, length, a->m448));
        gcry_md_hash_buffer(a->algorithm, out, m896, strlen(m896));
        check(same_hex(out, length, a->m896));
        gcry_md_hash_buffer(a->algorithm, out, "", 0);
        check(same_hex(out, length, a->empty));
        /* The million as WebKit's CryptoDigest feeds it: open, write in
         * pieces of odd sizes, final, read, close. */
        gcry_md_hd_t md;
        check(gcry_md_open(&md, a->algorithm, 0) == 0);
        size_t done = 0, step = 1;
        while (done < sizeof million) {
            size_t n = step < sizeof million - done ? step : sizeof million - done;
            gcry_md_write(md, million + done, n);
            done += n;
            step = step * 3 + 1;
            if (step > 70000)
                step = 7;
        }
        gcry_md_final(md);
        unsigned char *read = gcry_md_read(md, 0);
        check(read != NULL && same_hex(read, length, a->million));
        gcry_md_close(md);
    }
}

struct mac_answer {
    int algorithm;
    const char *jefe, *long_key;
};

static const struct mac_answer mac_answers[] = {
    {GCRY_MAC_HMAC_SHA1, "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79", "90d0dace1c1bdc957339307803160335bde6df2b"},
    {GCRY_MAC_HMAC_SHA256, "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"},
    {GCRY_MAC_HMAC_SHA384, "af45d2e376484031617f78d2b58a6b1b9c7ef464f5a01b47e42ec3736322445e8e2240ca5e69e2c78b3239ecfab21649",
        "4ece084485813e9088d2c63a041bc5b44f9ef1012a2b588f3cd11f05033ac4c60c2ef6ab4030fe8296248df163f44952"},
    {GCRY_MAC_HMAC_SHA512,
        "164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737",
        "80b24263c7c1a3ebb71493c1dd7be8b49b46d1f41b4aeec1121b013783f8f3526b56d037e05f2598bd0fd2215d6a1e5295e64f73f63f0aec8b915a985d786598"},
};

static int hmac(int algorithm, const void *key, size_t key_length, const void *data, size_t length, unsigned char *out,
    size_t *out_length) {
    gcry_mac_hd_t mac;
    if (gcry_mac_open(&mac, algorithm, 0, NULL))
        return 0;
    int ok = gcry_mac_setkey(mac, key, key_length) == 0 && gcry_mac_write(mac, data, length) == 0 &&
        gcry_mac_read(mac, out, out_length) == 0;
    gcry_mac_close(mac);
    return ok;
}

static void macs(void) {
    unsigned char long_key[131];
    memset(long_key, 0xaa, sizeof long_key);
    static const char big[] = "Test Using Larger Than Block-Size Key - Hash Key First";
    for (size_t i = 0; i < sizeof mac_answers / sizeof mac_answers[0]; i++) {
        const struct mac_answer *a = &mac_answers[i];
        unsigned char out[64];
        size_t length = sizeof out;
        check(hmac(a->algorithm, "Jefe", 4, "what do ya want for nothing?", 28, out, &length) &&
            length == gcry_mac_get_algo_maclen(a->algorithm) && same_hex(out, length, a->jefe));
        length = sizeof out;
        check(hmac(a->algorithm, long_key, sizeof long_key, big, strlen(big), out, &length) &&
            same_hex(out, length, a->long_key));
        /* gcry_mac_verify: the tag, and one bit off. */
        gcry_mac_hd_t mac;
        check(gcry_mac_open(&mac, a->algorithm, 0, NULL) == 0);
        check(gcry_mac_setkey(mac, "Jefe", 4) == 0);
        check(gcry_mac_write(mac, "what do ya want for nothing?", 28) == 0);
        unsigned char *want = NULL;
        size_t want_length;
        check(unhex(a->jefe, &want, &want_length));
        check(gcry_mac_verify(mac, want, want_length) == 0);
        check(gcry_mac_reset(mac) == 0 && gcry_mac_write(mac, "what do ya want for nothing?", 28) == 0);
        want[want_length - 1] ^= 1;
        check(gpg_err_code(gcry_mac_verify(mac, want, want_length)) == GPG_ERR_CHECKSUM);
        free(want);
        gcry_mac_close(mac);
    }
}

static void pbkdf2(void) {
    static const struct {
        int hash;
        const char *password, *salt;
        unsigned long iterations;
        const char *dk;
    } answers[] = {
        {GCRY_MD_SHA1, "password", "salt", 1, "0c60c80f961f0e71f3a9b524af6012062fe037a6"},
        {GCRY_MD_SHA1, "password", "salt", 4096, "4b007901b765489abead49d926f721d065a429c1"},
        {GCRY_MD_SHA1, "passwordPASSWORDpassword", "saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096,
            "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"},
        {GCRY_MD_SHA256, "password", "salt", 1, "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"},
        {GCRY_MD_SHA384, "password", "salt", 2,
            "54f775c6d790f21930459162fc535dbf04a939185127016a04176a0730c6f1f4fb48832ad1261baadd2cedd50814b1c8"},
        {GCRY_MD_SHA512, "password", "salt", 1000,
            "afe6c5530785b6cc6b1c6453384731bd5ee432ee549fd42fb6695779ad8a1c5bf59de69c48f774efc4007d5298f9033c0241d5ab69305e7b64eceeb8d834cfec"},
    };
    for (size_t i = 0; i < sizeof answers / sizeof answers[0]; i++) {
        unsigned char out[64];
        size_t length = strlen(answers[i].dk) / 2;
        check(gcry_kdf_derive(answers[i].password, strlen(answers[i].password), GCRY_KDF_PBKDF2, answers[i].hash,
                  answers[i].salt, strlen(answers[i].salt), answers[i].iterations, length, out) == 0 &&
            same_hex(out, length, answers[i].dk));
    }
    /* No iterations is refused, not taken as one. */
    unsigned char out[20];
    check(gcry_kdf_derive("p", 1, GCRY_KDF_PBKDF2, GCRY_MD_SHA1, "s", 1, 0, sizeof out, out) != 0);
}

/* One AES operation: MODE with KEY and IV (or a counter), IN encrypted
 * (or decrypted) to OUT. */
static int aes(int mode, int encrypt, const char *key_hex, const char *iv_hex, const unsigned char *in, size_t length,
    unsigned char *out) {
    unsigned char *key = NULL, *iv = NULL;
    size_t key_length = 0, iv_length = 0;
    if (!unhex(key_hex, &key, &key_length) || !unhex(iv_hex, &iv, &iv_length))
        return 0;
    gcry_cipher_hd_t cipher;
    int ok = gcry_cipher_open(&cipher, aes_for(key_length), mode, 0) == 0;
    if (ok) {
        ok = gcry_cipher_setkey(cipher, key, key_length) == 0 &&
            (mode == GCRY_CIPHER_MODE_CTR ? gcry_cipher_setctr(cipher, iv, iv_length) : gcry_cipher_setiv(cipher, iv, iv_length)) == 0 &&
            (encrypt ? gcry_cipher_encrypt(cipher, out, length, in, length) : gcry_cipher_decrypt(cipher, out, length, in, length)) == 0;
        gcry_cipher_close(cipher);
    }
    free(key);
    free(iv);
    return ok;
}

static void ciphers(void) {
    static const char plain_hex[] = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";
    static const char k128[] = "2b7e151628aed2a6abf7158809cf4f3c";
    static const char k192[] = "8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b";
    static const char k256[] = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
    static const char iv[] = "000102030405060708090a0b0c0d0e0f";
    static const struct {
        int mode;
        const char *key, *iv, *out;
    } answers[] = {
        {GCRY_CIPHER_MODE_CBC, k128, iv,
            "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b273bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7"},
        {GCRY_CIPHER_MODE_CBC, k192, iv,
            "4f021db243bc633d7178183a9fa071e8b4d9ada9ad7dedf4e5e738763f69145a571b242012fb7ae07fa9baac3df102e008b0e27988598881d920a9e64f5615cd"},
        {GCRY_CIPHER_MODE_CBC, k256, iv,
            "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d39f23369a9d9bacfa530e26304231461b2eb05e2c39be9fcda6c19078c6a9d1b"},
        {GCRY_CIPHER_MODE_CTR, k128, "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff",
            "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff5ae4df3edbd5d35e5b4f09020db03eab1e031dda2fbe03d1792170a0f3009cee"},
        {GCRY_CIPHER_MODE_CTR, k256, "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff",
            "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c52b0930daa23de94ce87017ba2d84988ddfc9c58db67aada613c2dd08457941a6"},
        /* The counter wraps from all ones to zero (WebKit's AES-CTR
         * wraps its own counter bits before it gets here). */
        {GCRY_CIPHER_MODE_CTR, k128, "ffffffffffffffffffffffffffffffff",
            "e13338e36cb71962e00d020b4cedbd86d3dae15b04bb352fa0f59febfcb4da3e67da610697ed5aae4b0fa7a0dd783d2961a00ab697367915d23c754bd99e2899"},
    };
    unsigned char *plain = NULL;
    size_t length;
    check(unhex(plain_hex, &plain, &length) && length == 64);
    for (size_t i = 0; i < sizeof answers / sizeof answers[0]; i++) {
        unsigned char out[64], back[64];
        check(aes(answers[i].mode, 1, answers[i].key, answers[i].iv, plain, length, out) && same_hex(out, length, answers[i].out));
        check(aes(answers[i].mode, 0, answers[i].key, answers[i].iv, out, length, back) && memcmp(back, plain, length) == 0);
    }
    /* CBC wants whole blocks; an AES key is 16, 24 or 32 bytes. */
    unsigned char out[64];
    check(!aes(GCRY_CIPHER_MODE_CBC, 1, k128, iv, plain, 15, out));
    gcry_cipher_hd_t cipher;
    check(gcry_cipher_open(&cipher, GCRY_CIPHER_AES128, GCRY_CIPHER_MODE_CBC, 0) == 0);
    check(gcry_cipher_setkey(cipher, plain, 15) != 0);
    check(gcry_cipher_setkey(cipher, plain, 17) != 0);
    gcry_cipher_close(cipher);
    free(plain);

    /* GCM (the GCM paper's test cases 4 and 16, and 6 with a 60-byte IV),
     * as WebKit calls it: setiv, authenticate, encrypt with final, then
     * gettag; and decrypt, checktag. */
    static const char gcm_plain[] = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39";
    static const char gcm_aad[] = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
    static const struct {
        const char *key, *iv, *ct, *tag;
    } gcm[] = {
        {"feffe9928665731c6d6a8f9467308308", "cafebabefacedbaddecaf888",
            "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091",
            "5bc94fbc3221a5db94fae95ae7121a47"},
        {"feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308", "cafebabefacedbaddecaf888",
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662",
            "76fc6ece0f4e1768cddf8853bb2d551b"},
        {"feffe9928665731c6d6a8f9467308308",
            "9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b",
            "8ce24998625615b603a033aca13fb894be9112a5c3a211a8ba262a3cca7e2ca701e4a9a4fba43c90ccdcb281d48c7c6fd62875d2aca417034c34aee5",
            "619cc5aefffe0bfa462af43c1699d050"},
    };
    unsigned char *p = NULL, *a = NULL;
    size_t p_length = 0, a_length = 0;
    check(unhex(gcm_plain, &p, &p_length) && unhex(gcm_aad, &a, &a_length));
    for (size_t i = 0; i < sizeof gcm / sizeof gcm[0]; i++) {
        unsigned char *key = NULL, *nonce = NULL;
        size_t key_length = 0, nonce_length = 0;
        check(unhex(gcm[i].key, &key, &key_length) && unhex(gcm[i].iv, &nonce, &nonce_length));
        unsigned char ct[64], tag[16], back[64];
        check(gcry_cipher_open(&cipher, aes_for(key_length), GCRY_CIPHER_MODE_GCM, 0) == 0);
        check(gcry_cipher_setkey(cipher, key, key_length) == 0 && gcry_cipher_setiv(cipher, nonce, nonce_length) == 0);
        check(gcry_cipher_authenticate(cipher, a, a_length) == 0 && gcry_cipher_final(cipher) == 0);
        check(gcry_cipher_encrypt(cipher, ct, p_length, p, p_length) == 0 && gcry_cipher_gettag(cipher, tag, sizeof tag) == 0);
        check(same_hex(ct, p_length, gcm[i].ct) && same_hex(tag, sizeof tag, gcm[i].tag));
        /* Encrypting again under the same IV without a new setiv is
         * refused: GCM's one-time IV is not reused by accident. And a
         * refused encryption leaves no plaintext in its output: libgcrypt
         * fills it with 0x42. */
        unsigned char again[64];
        memcpy(again, p, p_length);
        check(gcry_cipher_encrypt(cipher, again, p_length, p, p_length) != 0);
        int filled = 1;
        for (size_t j = 0; j < p_length; j++)
            filled &= again[j] == 0x42;
        check(filled);
        check(gcry_cipher_reset(cipher) == 0 && gcry_cipher_setiv(cipher, nonce, nonce_length) == 0);
        check(gcry_cipher_authenticate(cipher, a, a_length) == 0 && gcry_cipher_final(cipher) == 0);
        check(gcry_cipher_decrypt(cipher, back, p_length, ct, p_length) == 0 && gcry_cipher_checktag(cipher, tag, sizeof tag) == 0);
        check(memcmp(back, p, p_length) == 0);
        /* One bit of the ciphertext off: the tag is refused. */
        ct[7] ^= 0x10;
        check(gcry_cipher_reset(cipher) == 0 && gcry_cipher_setiv(cipher, nonce, nonce_length) == 0);
        check(gcry_cipher_authenticate(cipher, a, a_length) == 0 && gcry_cipher_final(cipher) == 0);
        check(gcry_cipher_decrypt(cipher, back, p_length, ct, p_length) == 0);
        check(gpg_err_code(gcry_cipher_checktag(cipher, tag, sizeof tag)) == GPG_ERR_CHECKSUM);
        /* Tags cut short: 12 to 16 bytes, and 4 and 8, are GCM's; 3
         * and 17 are not. WebCrypto allows 32 to 128 bits. */
        check(gcry_cipher_reset(cipher) == 0 && gcry_cipher_setiv(cipher, nonce, nonce_length) == 0);
        check(gcry_cipher_authenticate(cipher, a, a_length) == 0 && gcry_cipher_final(cipher) == 0);
        check(gcry_cipher_encrypt(cipher, ct, p_length, p, p_length) == 0);
        unsigned char short_tag[17];
        check(gcry_cipher_gettag(cipher, short_tag, 12) == 0 && memcmp(short_tag, tag, 12) == 0);
        check(gcry_cipher_checktag(cipher, tag, 3) != 0);
        check(gcry_cipher_checktag(cipher, tag, 12) == 0);
        gcry_cipher_close(cipher);
        free(key);
        free(nonce);
    }
    free(p);
    free(a);

    /* AES-KW (RFC 3394 4.1 and 4.6): wrap, unwrap, and a wrapped key
     * changed by one bit refused. */
    static const struct {
        const char *kek, *key, *wrapped;
    } kw[] = {
        {"000102030405060708090a0b0c0d0e0f", "00112233445566778899aabbccddeeff", "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"},
        {"000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
            "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f",
            "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21"},
    };
    for (size_t i = 0; i < sizeof kw / sizeof kw[0]; i++) {
        unsigned char *kek = NULL, *key = NULL, *wrapped = NULL;
        size_t kek_length = 0, key_length = 0, wrapped_length = 0;
        check(unhex(kw[i].kek, &kek, &kek_length) && unhex(kw[i].key, &key, &key_length) &&
            unhex(kw[i].wrapped, &wrapped, &wrapped_length));
        unsigned char out[40];
        check(gcry_cipher_open(&cipher, aes_for(kek_length), GCRY_CIPHER_MODE_AESWRAP, 0) == 0);
        check(gcry_cipher_setkey(cipher, kek, kek_length) == 0);
        check(gcry_cipher_encrypt(cipher, out, key_length + 8, key, key_length) == 0 && same_hex(out, key_length + 8, kw[i].wrapped));
        check(gcry_cipher_decrypt(cipher, out, wrapped_length - 8, wrapped, wrapped_length) == 0 && memcmp(out, key, key_length) == 0);
        wrapped[3] ^= 1;
        check(gpg_err_code(gcry_cipher_decrypt(cipher, out, wrapped_length - 8, wrapped, wrapped_length)) == GPG_ERR_CHECKSUM);
        /* Not a multiple of 8, or shorter than two blocks: refused. */
        check(gcry_cipher_encrypt(cipher, out, 20, key, 12) != 0);
        check(gcry_cipher_encrypt(cipher, out, 16, key, 8) != 0);
        gcry_cipher_close(cipher);
        free(kek);
        free(key);
        free(wrapped);
    }
}

/* Ed25519 (RFC 8032 tests 1 and 3) with WebKit's S-expressions, and
 * X25519 (RFC 7748 6.1) through gcry_ecc_mul_point. */
static void curves25519(void) {
    static const struct {
        const char *secret, *public, *message, *signature;
    } ed[] = {
        {"9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "-",
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"},
        {"c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
            "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", "af82",
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"},
    };
    for (size_t i = 0; i < sizeof ed / sizeof ed[0]; i++) {
        unsigned char *d = NULL, *q = NULL, *m = NULL, *s = NULL;
        size_t d_length = 0, q_length = 0, m_length = 0, s_length = 0;
        check(unhex(ed[i].secret, &d, &d_length) && unhex(ed[i].public, &q, &q_length) &&
            unhex(ed[i].message, &m, &m_length) && unhex(ed[i].signature, &s, &s_length));
        gcry_sexp_t key = NULL, data = NULL, sig = NULL, pub = NULL, sig2 = NULL;
        check(gcry_sexp_build(&key, NULL, "(private-key(ecc(curve Ed25519)(flags eddsa)(d %b)))", (int)d_length, d) == 0);
        check(gcry_sexp_build(&data, NULL, "(data(flags eddsa)(hash-algo sha512) (value %b))", (int)m_length, m) == 0);
        check(gcry_pk_sign(&sig, data, key) == 0);
        unsigned char rs[64];
        size_t n;
        check(sig && token_bytes(sig, "r", 32, rs, &n) && token_bytes(sig, "s", 32, rs + 32, &n));
        check(same_hex(rs, 64, ed[i].signature));
        check(gcry_sexp_build(&pub, NULL, "(public-key(ecc(curve Ed25519)(q %b)))", (int)q_length, q) == 0);
        check(gcry_sexp_build(&sig2, NULL, "(sig-val(eddsa(r %b)(s %b)))", 32, s, 32, s + 32) == 0);
        check(gcry_pk_verify(sig2, data, pub) == 0);
        gcry_sexp_release(sig2);
        s[40] ^= 4;
        check(gcry_sexp_build(&sig2, NULL, "(sig-val(eddsa(r %b)(s %b)))", 32, s, 32, s + 32) == 0);
        check(gcry_pk_verify(sig2, data, pub) != 0);
        gcry_sexp_release(key);
        gcry_sexp_release(data);
        gcry_sexp_release(sig);
        gcry_sexp_release(pub);
        gcry_sexp_release(sig2);
        free(d);
        free(q);
        free(m);
        free(s);
    }

    static const char alice[] = "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a";
    static const char alice_public[] = "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a";
    static const char bob[] = "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb";
    static const char bob_public[] = "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f";
    static const char shared[] = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";
    unsigned char *a = NULL, *b = NULL, *ap = NULL, *bp = NULL;
    size_t n;
    check(unhex(alice, &a, &n) && unhex(bob, &b, &n) && unhex(alice_public, &ap, &n) && unhex(bob_public, &bp, &n));
    unsigned char out[32];
    check(gcry_ecc_mul_point(GCRY_ECC_CURVE25519, out, a, NULL) == 0 && same_hex(out, 32, alice_public));
    check(gcry_ecc_mul_point(GCRY_ECC_CURVE25519, out, b, NULL) == 0 && same_hex(out, 32, bob_public));
    check(gcry_ecc_mul_point(GCRY_ECC_CURVE25519, out, a, bp) == 0 && same_hex(out, 32, shared));
    check(gcry_ecc_mul_point(GCRY_ECC_CURVE25519, out, b, ap) == 0 && same_hex(out, 32, shared));
    /* A point of small order gives all zeros, and libgcrypt returns
     * them: refusing an all-zero secret is the caller's (WebKit's
     * CryptoAlgorithmX25519 does, for every platform). */
    static const unsigned char zero[32];
    memset(out, 0xff, sizeof out);
    check(gcry_ecc_mul_point(GCRY_ECC_CURVE25519, out, a, zero) == 0 && memcmp(out, zero, sizeof out) == 0);
    free(a);
    free(b);
    free(ap);
    free(bp);
}

/* ---- 3. Wycheproof ---- */

static int wp_vectors, wp_acceptable, wp_skipped, wp_lenient, wp_wrong, wp_caller;

/* What one vector came to. An invalid vector is right only if the
 * library refused it (WP_REFUSED), or if the caller's own check, as
 * WebKit makes it, refused it before the library was asked (WP_CALLER,
 * counted apart and pinned); a library that took it is wrong whatever
 * it gave (WP_DIFFERENT or WP_MATCHED). A valid vector is right only as
 * WP_MATCHED. */
enum { WP_CALLER = -1, WP_REFUSED = 0, WP_DIFFERENT = 1, WP_MATCHED = 2 };

/* Invalid vectors libgcrypt accepts by design: it reads an RSA
 * ciphertext or signature as a number, so leading zero bytes vanish
 * (OAEP 30, PSS 104: "prepended bytes/0's"), and it reduces a
 * ciphertext modulo n before decrypting (OAEP 27 "added n to c", 28
 * "ciphertext not reduced": the CVE-2013-4576 mitigation). RFC 8017 has
 * the caller refuse an input not exactly the modulus's length: WebKit's
 * gcrypt code does not (docs/design/webkit.md, WebKit patch list). Each
 * must be accepted with the vector's message, so a release that refuses
 * them is seen. */
static const struct {
    const char *kind, *id;
} wp_lenient_vectors[] = {{"oaep", "27"}, {"oaep", "28"}, {"oaep", "30"}, {"pss", "104"}};

static int wp_is_lenient(const char *kind, const char *id) {
    for (size_t i = 0; i < sizeof wp_lenient_vectors / sizeof wp_lenient_vectors[0]; i++)
        if (strcmp(kind, wp_lenient_vectors[i].kind) == 0 && strcmp(id, wp_lenient_vectors[i].id) == 0)
            return 1;
    return 0;
}

static void wp_outcome(const char *kind, const char *id, char result, int outcome) {
    static const char *const said[] = {"refused by the caller's check", "refused", "accepted, with other output",
        "accepted"};
    wp_vectors++;
    if (result == 'a') {
        wp_acceptable++;
        return;
    }
    int right;
    if (result == 'i' && wp_is_lenient(kind, id)) {
        right = outcome == WP_MATCHED;
        if (right)
            wp_lenient++;
    } else if (result == 'i') {
        right = outcome == WP_REFUSED || outcome == WP_CALLER;
        if (outcome == WP_CALLER)
            wp_caller++;
    } else
        right = result == 'v' && outcome == WP_MATCHED;
    if (!right) {
        wp_wrong++;
        printf("libgcrypt-test: Wycheproof %s %s: %s, expected %s\n", kind, id, said[outcome + 1],
            result == 'v' ? "valid" : wp_is_lenient(kind, id) ? "accepted (by design)" : "invalid");
    }
}

#define WP_FIELDS 12

/* Decrypting is what the library accepts or refuses: the tag's check.
 * Encrypting must then agree for a valid vector. An IV or tag length
 * the library refuses is a refusal. */
static int wp_gcm(char **f) {
    unsigned char *key = NULL, *iv = NULL, *aad = NULL, *msg = NULL, *ct = NULL, *tag = NULL;
    size_t kl = 0, il = 0, al = 0, ml = 0, cl = 0, tl = 0;
    int outcome = WP_CALLER;
    /* WebKit takes only AES keys of 16, 24 or 32 bytes. */
    if (unhex(f[0], &key, &kl) & unhex(f[1], &iv, &il) & unhex(f[2], &aad, &al) & unhex(f[3], &msg, &ml) &
            unhex(f[4], &ct, &cl) & unhex(f[5], &tag, &tl) && aes_for(kl) && ml == cl) {
        gcry_cipher_hd_t c;
        unsigned char *out = malloc(ml + 1);
        outcome = WP_REFUSED;
        if (out && gcry_cipher_open(&c, aes_for(kl), GCRY_CIPHER_MODE_GCM, 0) == 0) {
            int dec = gcry_cipher_setkey(c, key, kl) == 0 && gcry_cipher_setiv(c, iv, il) == 0 &&
                gcry_cipher_authenticate(c, aad, al) == 0 && gcry_cipher_final(c) == 0 &&
                gcry_cipher_decrypt(c, out, ml, ct, ml) == 0 && gcry_cipher_checktag(c, tag, tl) == 0;
            if (dec) {
                outcome = memcmp(out, msg, ml) == 0 ? WP_MATCHED : WP_DIFFERENT;
                unsigned char full[16];
                int enc = gcry_cipher_reset(c) == 0 && gcry_cipher_setiv(c, iv, il) == 0 &&
                    gcry_cipher_authenticate(c, aad, al) == 0 && gcry_cipher_final(c) == 0 &&
                    gcry_cipher_encrypt(c, out, ml, msg, ml) == 0 && gcry_cipher_gettag(c, full, sizeof full) == 0 &&
                    memcmp(out, ct, ml) == 0 && tl <= 16 && memcmp(full, tag, tl) == 0;
                if (outcome == WP_MATCHED && !enc)
                    outcome = WP_DIFFERENT;
            }
            gcry_cipher_close(c);
        }
        free(out);
    }
    free(key), free(iv), free(aad), free(msg), free(ct), free(tag);
    return outcome;
}

/* Unwrapping is what is accepted or refused; wrapping must then agree. */
static int wp_kw(char **f) {
    unsigned char *key = NULL, *msg = NULL, *ct = NULL;
    size_t kl = 0, ml = 0, cl = 0;
    int outcome = WP_CALLER;
    /* The caller's checks: an AES key's size, and at least 8 bytes to
     * unwrap. WebKit's CryptoAlgorithmAESKWGCrypt makes no such check
     * (data.size() - 8 wraps below 8: the WebKit patch list); the rest
     * is left to the library. */
    if (unhex(f[0], &key, &kl) && unhex(f[1], &msg, &ml) && unhex(f[2], &ct, &cl) && aes_for(kl) && cl >= 8) {
        gcry_cipher_hd_t c;
        unsigned char *out = malloc(cl + 8);
        outcome = WP_REFUSED;
        if (out && gcry_cipher_open(&c, aes_for(kl), GCRY_CIPHER_MODE_AESWRAP, 0) == 0) {
            if (gcry_cipher_setkey(c, key, kl) == 0 && gcry_cipher_decrypt(c, out, cl - 8, ct, cl) == 0) {
                outcome = cl - 8 == ml && memcmp(out, msg, ml) == 0 ? WP_MATCHED : WP_DIFFERENT;
                if (outcome == WP_MATCHED && !(gcry_cipher_encrypt(c, out, ml + 8, msg, ml) == 0 && memcmp(out, ct, cl) == 0))
                    outcome = WP_DIFFERENT;
            }
            gcry_cipher_close(c);
        }
        free(out);
    }
    free(key), free(msg), free(ct);
    return outcome;
}

/* Valid vectors only (wycheproof.py keeps no other): both ways. */
static int wp_cbc(char **f) {
    unsigned char *key = NULL, *iv = NULL, *msg = NULL, *ct = NULL;
    size_t kl = 0, il = 0, ml = 0, cl = 0;
    int outcome = WP_CALLER;
    if (unhex(f[0], &key, &kl) && unhex(f[1], &iv, &il) && unhex(f[2], &msg, &ml) && unhex(f[3], &ct, &cl) && ml == cl) {
        unsigned char *out = malloc(ml + 1);
        outcome = out && aes(GCRY_CIPHER_MODE_CBC, 1, f[0], f[1], msg, ml, out) && memcmp(out, ct, ml) == 0 &&
                aes(GCRY_CIPHER_MODE_CBC, 0, f[0], f[1], ct, ml, out) && memcmp(out, msg, ml) == 0
            ? WP_MATCHED
            : WP_REFUSED;
        free(out);
    }
    free(key), free(iv), free(msg), free(ct);
    return outcome;
}

/* ECDH as WebKit does it (CryptoAlgorithmECDHGCrypt): gcry_pk_encrypt
 * of the private scalar with the peer's key; the x of the point it
 * gives. Accepted means gcry_pk_encrypt took the peer's key. */
static int wp_ecdh(char **f) {
    const char *curve = curve_named(f[0]);
    unsigned char *pub = NULL, *priv = NULL, *shared = NULL;
    size_t pl = 0, dl = 0, sl = 0;
    int outcome = WP_CALLER;
    if (curve && unhex(f[1], &pub, &pl) && unhex(f[2], &priv, &dl) && unhex(f[3], &shared, &sl)) {
        gcry_sexp_t key = NULL, data = NULL, result = NULL;
        outcome = WP_REFUSED;
        if (gcry_sexp_build(&key, NULL, "(public-key(ecc(curve %s)(q %b)))", curve, (int)pl, pub) == 0 &&
            gcry_sexp_build(&data, NULL, "(data(flags raw)(value %b))", (int)dl, priv) == 0 &&
            gcry_pk_encrypt(&result, data, key) == 0) {
            outcome = WP_DIFFERENT;
            gcry_sexp_t s = gcry_sexp_find_token(result, "s", 0);
            gcry_mpi_t point = s ? gcry_sexp_nth_mpi(s, 1, GCRYMPI_FMT_USG) : NULL;
            gcry_mpi_point_t p = gcry_mpi_point_new(0);
            gcry_mpi_t x = gcry_mpi_new(0);
            if (point && p && x && gcry_mpi_ec_decode_point(p, point, NULL) == 0) {
                gcry_mpi_point_get(x, NULL, NULL, p);
                unsigned char out[80];
                size_t n = 0;
                if (gcry_mpi_print(GCRYMPI_FMT_USG, NULL, 0, &n, x) == 0 && n <= sl && sl <= sizeof out) {
                    memset(out, 0, sl - n);
                    if (gcry_mpi_print(GCRYMPI_FMT_USG, out + (sl - n), n, NULL, x) == 0 && memcmp(out, shared, sl) == 0)
                        outcome = WP_MATCHED;
                }
            }
            gcry_mpi_release(x);
            gcry_mpi_point_release(p);
            gcry_mpi_release(point);
            gcry_sexp_release(s);
        }
        gcry_sexp_release(key), gcry_sexp_release(data), gcry_sexp_release(result);
    }
    free(pub), free(priv), free(shared);
    return outcome;
}

/* The hash of MSG by HASH, for a signature's data. */
static int digest(const char *hash, const unsigned char *msg, size_t length, unsigned char *out, size_t *out_length) {
    int algorithm = md_named(hash);
    if (!algorithm)
        return 0;
    gcry_md_hash_buffer(algorithm, out, msg, length);
    *out_length = gcry_md_get_algo_dlen(algorithm);
    return 1;
}

/* A signature check has no output: accepted is WP_MATCHED. */
static int wp_verified(gcry_sexp_t s, gcry_sexp_t data, gcry_sexp_t key) {
    return gcry_pk_verify(s, data, key) == 0 ? WP_MATCHED : WP_REFUSED;
}

static int wp_ecdsa(char **f) {
    const char *curve = curve_named(f[0]);
    unsigned char *pub = NULL, *msg = NULL, *sig = NULL;
    size_t pl = 0, ml = 0, sl = 0;
    int outcome = WP_CALLER;
    if (curve && unhex(f[2], &pub, &pl) && unhex(f[3], &msg, &ml) && unhex(f[4], &sig, &sl)) {
        unsigned char h[64];
        size_t hl;
        size_t half = strcmp(f[0], "p521") == 0 ? 66 : strcmp(f[0], "p384") == 0 ? 48 : 32;
        gcry_sexp_t key = NULL, data = NULL, s = NULL;
        /* The caller's check: r || s, each the order's size, as WebKit's
         * CryptoAlgorithmECDSAGCrypt refuses any other length. */
        if (sl == 2 * half && digest(f[1], msg, ml, h, &hl)) {
            outcome = WP_REFUSED;
            if (gcry_sexp_build(&key, NULL, "(public-key(ecc(curve %s)(q %b)))", curve, (int)pl, pub) == 0 &&
                gcry_sexp_build(&data, NULL, "(data(flags raw)(hash %s %b))", f[1], (int)hl, h) == 0 &&
                gcry_sexp_build(&s, NULL, "(sig-val(ecdsa(r %b)(s %b)))", (int)half, sig, (int)half, sig + half) == 0)
                outcome = wp_verified(s, data, key);
        }
        gcry_sexp_release(key), gcry_sexp_release(data), gcry_sexp_release(s);
    }
    free(pub), free(msg), free(sig);
    return outcome;
}

static int wp_ed25519(char **f) {
    unsigned char *pub = NULL, *msg = NULL, *sig = NULL;
    size_t pl = 0, ml = 0, sl = 0;
    int outcome = WP_CALLER;
    /* The caller's check: 64 bytes (WebKit's CryptoAlgorithmEd25519GCrypt). */
    if (unhex(f[0], &pub, &pl) && unhex(f[1], &msg, &ml) && unhex(f[2], &sig, &sl) && sl == 64) {
        gcry_sexp_t key = NULL, data = NULL, s = NULL;
        outcome = WP_REFUSED;
        if (gcry_sexp_build(&key, NULL, "(public-key(ecc(curve Ed25519)(q %b)))", (int)pl, pub) == 0 &&
            gcry_sexp_build(&data, NULL, "(data(flags eddsa)(hash-algo sha512) (value %b))", (int)ml, msg) == 0 &&
            gcry_sexp_build(&s, NULL, "(sig-val(eddsa(r %b)(s %b)))", 32, sig, 32, sig + 32) == 0)
            outcome = wp_verified(s, data, key);
        gcry_sexp_release(key), gcry_sexp_release(data), gcry_sexp_release(s);
    }
    free(pub), free(msg), free(sig);
    return outcome;
}

/* X25519 as WebKit's GCryptRFC7748.cpp does it: k and u reversed into
 * MPIs, k clamped and u's top bit cleared, gcry_mpi_ec_mul on
 * "Curve25519", the affine x reversed back (zeros for the point at
 * infinity). 1 with OUT, 0 if a call failed. */
static int x25519_as_webkit(const unsigned char *k, const unsigned char *u, unsigned char out[32]) {
    gcry_ctx_t context = NULL;
    gcry_mpi_t k_mpi = NULL, u_mpi = NULL;
    gcry_mpi_point_t q = NULL, p = NULL;
    unsigned char reversed[32];
    int done = 0;
    if (gcry_mpi_ec_new(&context, NULL, "Curve25519") != 0)
        return 0;
    for (int i = 0; i < 32; i++)
        reversed[i] = k[31 - i];
    if (gcry_mpi_scan(&k_mpi, GCRYMPI_FMT_USG, reversed, 32, NULL) == 0) {
        gcry_mpi_clear_bit(k_mpi, 0);
        gcry_mpi_clear_bit(k_mpi, 1);
        gcry_mpi_clear_bit(k_mpi, 2);
        gcry_mpi_set_bit(k_mpi, 254);
        gcry_mpi_clear_bit(k_mpi, 255);
        for (int i = 0; i < 32; i++)
            reversed[i] = u[31 - i];
        if (gcry_mpi_scan(&u_mpi, GCRYMPI_FMT_USG, reversed, 32, NULL) == 0) {
            gcry_mpi_clear_bit(u_mpi, 255);
            q = gcry_mpi_point_new(0);
            p = gcry_mpi_point_set(NULL, u_mpi, NULL, GCRYMPI_CONST_ONE);
            gcry_mpi_ec_mul(q, k_mpi, p, context);
            memset(out, 0, 32);
            if (gcry_mpi_ec_get_affine(k_mpi, NULL, q, context) == 0) {
                unsigned char data[64];
                size_t n = 0;
                if (gcry_mpi_print(GCRYMPI_FMT_USG, data, sizeof data, &n, k_mpi) == 0) {
                    size_t take = n < 32 ? n : 32;
                    for (size_t i = 0; i < take; i++)
                        out[i] = data[n - 1 - i];
                    done = 1;
                }
            } else
                done = 1;
        }
    }
    gcry_mpi_point_release(q);
    gcry_mpi_point_release(p);
    gcry_mpi_release(k_mpi);
    gcry_mpi_release(u_mpi);
    gcry_ctx_release(context);
    return done;
}

static int wp_x25519(char **f) {
    unsigned char *pub = NULL, *priv = NULL, *shared = NULL;
    size_t pl = 0, dl = 0, sl = 0;
    int outcome = WP_CALLER;
    static const unsigned char zeros[32];
    /* The caller's checks: 32 bytes each (GCryptRFC7748), and an
     * all-zero secret refused (CryptoAlgorithmX25519, every platform). */
    if (unhex(f[0], &pub, &pl) && unhex(f[1], &priv, &dl) && unhex(f[2], &shared, &sl) && pl == 32 && dl == 32 && sl == 32) {
        unsigned char out[32];
        if (!x25519_as_webkit(priv, pub, out))
            outcome = WP_REFUSED;
        else if (memcmp(out, zeros, 32) != 0)
            outcome = memcmp(out, shared, 32) == 0 ? WP_MATCHED : WP_DIFFERENT;
    }
    free(pub), free(priv), free(shared);
    return outcome;
}

/* HMAC's verify is the comparison of tags, as WebKit's is. */
static int wp_hmac(char **f) {
    unsigned char *key = NULL, *msg = NULL, *tag = NULL;
    size_t kl = 0, ml = 0, tl = 0;
    int outcome = WP_CALLER;
    long bytes = atol(f[1]);
    if (unhex(f[2], &key, &kl) && unhex(f[3], &msg, &ml) && unhex(f[4], &tag, &tl) && mac_named(f[0])) {
        unsigned char out[64];
        size_t n = sizeof out;
        outcome = hmac(mac_named(f[0]), key, kl, msg, ml, out, &n) && bytes >= 0 && (size_t)bytes <= n &&
                tl == (size_t)bytes && memcmp(out, tag, tl) == 0
            ? WP_MATCHED
            : WP_REFUSED;
    }
    free(key), free(msg), free(tag);
    return outcome;
}

static int wp_pbkdf2(char **f, int *skip) {
    unsigned long iterations = strtoul(f[1], NULL, 10);
    size_t length = strtoul(f[2], NULL, 10);
    /* Upstream's one vector of 2^24 iterations would take minutes
     * emulated; skipped and counted (PINNED_SKIPPED). */
    if (iterations > 100000) {
        *skip = 1;
        return WP_CALLER;
    }
    unsigned char *password = NULL, *salt = NULL, *dk = NULL;
    size_t pl = 0, sl = 0, kl = 0;
    int outcome = WP_CALLER;
    if (unhex(f[3], &password, &pl) && unhex(f[4], &salt, &sl) && unhex(f[5], &dk, &kl) && kl == length && md_named(f[0])) {
        unsigned char *out = malloc(length + 1);
        outcome = WP_REFUSED;
        if (out && gcry_kdf_derive(password, pl, GCRY_KDF_PBKDF2, md_named(f[0]), salt, sl, iterations, length, out) == 0)
            outcome = memcmp(out, dk, length) == 0 ? WP_MATCHED : WP_DIFFERENT;
        free(out);
    }
    free(password), free(salt), free(dk);
    return outcome;
}

/* Accepted means gcry_pk_decrypt gave a message at all. */
static int wp_oaep(char **f) {
    unsigned char *n = NULL, *e = NULL, *d = NULL, *p = NULL, *q = NULL, *msg = NULL, *ct = NULL, *label = NULL;
    size_t nl = 0, el = 0, dl = 0, pl = 0, ql = 0, ml = 0, cl = 0, ll = 0;
    int outcome = WP_CALLER;
    if (unhex(f[1], &n, &nl) + unhex(f[2], &e, &el) + unhex(f[3], &d, &dl) + unhex(f[4], &p, &pl) + unhex(f[5], &q, &ql) +
            unhex(f[6], &msg, &ml) + unhex(f[7], &ct, &cl) + unhex(f[8], &label, &ll) == 8) {
        gcry_sexp_t key = NULL, data = NULL, plain = NULL;
        outcome = WP_REFUSED;
        /* WebKit's private key form without u (libgcrypt computes it
         * and orders p < q itself), and its enc-val. */
        if (gcry_sexp_build(&key, NULL, "(private-key(rsa(n %b)(e %b)(d %b)(p %b)(q %b)))", (int)nl, n, (int)el, e, (int)dl, d,
                (int)pl, p, (int)ql, q) == 0 &&
            gcry_sexp_build(&data, NULL, "(enc-val(flags oaep)(hash-algo %s)(label %b)(rsa(a %b)))", f[0], (int)ll, label,
                (int)cl, ct) == 0 &&
            gcry_pk_decrypt(&plain, data, key) == 0) {
            gcry_sexp_t value = gcry_sexp_find_token(plain, "value", 0);
            size_t length = 0;
            const char *bytes = value ? gcry_sexp_nth_data(value, 1, &length) : NULL;
            outcome = bytes && length == ml && memcmp(bytes, msg, ml) == 0 ? WP_MATCHED : WP_DIFFERENT;
            gcry_sexp_release(value);
        }
        gcry_sexp_release(key), gcry_sexp_release(data), gcry_sexp_release(plain);
    }
    free(n), free(e), free(d), free(p), free(q), free(msg), free(ct), free(label);
    return outcome;
}

static int wp_rsa_verify(char **f, int pss) {
    /* pss: hash saltlen n e msg sig; pkcs1: hash n e msg sig */
    int at = pss ? 2 : 1;
    unsigned char *n = NULL, *e = NULL, *msg = NULL, *sig = NULL;
    size_t nl = 0, el = 0, ml = 0, sl = 0;
    int outcome = WP_CALLER;
    if (unhex(f[at], &n, &nl) + unhex(f[at + 1], &e, &el) + unhex(f[at + 2], &msg, &ml) + unhex(f[at + 3], &sig, &sl) == 4) {
        unsigned char h[64];
        size_t hl;
        gcry_sexp_t key = NULL, data = NULL, s = NULL;
        outcome = WP_REFUSED;
        int built = digest(f[0], msg, ml, h, &hl) &&
            gcry_sexp_build(&key, NULL, "(public-key(rsa(n %b)(e %b)))", (int)nl, n, (int)el, e) == 0 &&
            gcry_sexp_build(&s, NULL, "(sig-val(rsa(s %b)))", (int)sl, sig) == 0;
        if (built && pss)
            built = gcry_sexp_build(&data, NULL, "(data(flags pss)(salt-length %u)(hash %s %b))", (unsigned)atoi(f[1]), f[0],
                        (int)hl, h) == 0;
        else if (built)
            built = gcry_sexp_build(&data, NULL, "(data(flags pkcs1)(hash %s %b))", f[0], (int)hl, h) == 0;
        if (built)
            outcome = wp_verified(s, data, key);
        gcry_sexp_release(key), gcry_sexp_release(data), gcry_sexp_release(s);
    }
    free(n), free(e), free(msg), free(sig);
    return outcome;
}

static void wycheproof(void) {
    FILE *file = fopen("wycheproof.txt", "r");
    check(file != NULL);
    if (!file)
        return;
    static char line[1 << 20];
    int end = -1;
    while (fgets(line, sizeof line, file)) {
        size_t length = strlen(line);
        if (!check(length > 0 && line[length - 1] == '\n'))
            break;
        line[length - 1] = 0;
        char *fields[3 + WP_FIELDS] = {0};
        int count = 0;
        for (char *word = strtok(line, " "); word && count < 3 + WP_FIELDS; word = strtok(NULL, " "))
            fields[count++] = word;
        if (count == 2 && strcmp(fields[0], "end") == 0) {
            end = atoi(fields[1]);
            break;
        }
        if (!check(count >= 4 && strlen(fields[2]) == 1))
            break;
        const char *kind = fields[0], *id = fields[1];
        char result = fields[2][0];
        char **f = fields + 3;
        int outcome, skip = 0;
        if (strcmp(kind, "gcm") == 0 && count == 9)
            outcome = wp_gcm(f);
        else if (strcmp(kind, "kw") == 0 && count == 6)
            outcome = wp_kw(f);
        else if (strcmp(kind, "cbc") == 0 && count == 7)
            outcome = wp_cbc(f);
        else if (strcmp(kind, "ecdh") == 0 && count == 7)
            outcome = wp_ecdh(f);
        else if (strcmp(kind, "ecdsa") == 0 && count == 8)
            outcome = wp_ecdsa(f);
        else if (strcmp(kind, "ed25519") == 0 && count == 6)
            outcome = wp_ed25519(f);
        else if (strcmp(kind, "x25519") == 0 && count == 6)
            outcome = wp_x25519(f);
        else if (strcmp(kind, "hmac") == 0 && count == 8)
            outcome = wp_hmac(f);
        else if (strcmp(kind, "pbkdf2") == 0 && count == 9)
            outcome = wp_pbkdf2(f, &skip);
        else if (strcmp(kind, "oaep") == 0 && count == 12)
            outcome = wp_oaep(f);
        else if (strcmp(kind, "pss") == 0 && count == 9)
            outcome = wp_rsa_verify(f, 1);
        else if (strcmp(kind, "pkcs1") == 0 && count == 8)
            outcome = wp_rsa_verify(f, 0);
        else {
            check(!"a Wycheproof line of a kind or length this program does not know");
            printf("libgcrypt-test: Wycheproof line %s %s\n", kind, id);
            break;
        }
        if (skip) {
            wp_vectors++;
            wp_skipped++;
            continue;
        }
        wp_outcome(kind, id, result, outcome);
    }
    fclose(file);
    printf("libgcrypt-test: Wycheproof: %d vectors, %d acceptable, %d skipped, %d accepted by design, %d refused by the "
           "caller's checks, %d wrong\n",
        wp_vectors, wp_acceptable, wp_skipped, wp_lenient, wp_caller, wp_wrong);
    check(end == wp_vectors);
    check(wp_wrong == 0);
    check(wp_vectors == PINNED_VECTORS);
    check(wp_acceptable == PINNED_ACCEPTABLE);
    check(wp_skipped == PINNED_SKIPPED);
    check(wp_lenient == PINNED_LENIENT);
    check(wp_caller == PINNED_CALLER);
}

/* ---- 4. keys made here ---- */

static gcry_sexp_t genkey(const char *spec) {
    gcry_sexp_t parameters = NULL, key = NULL;
    if (gcry_sexp_new(&parameters, spec, 0, 1) == 0)
        gcry_pk_genkey(&key, parameters);
    gcry_sexp_release(parameters);
    return key;
}

/* Whether two S-expressions are the same. Each must print (in 4 KiB):
 * one that does not fails the check, so "not the same" never comes of
 * a buffer too small. */
static int same_sexp(gcry_sexp_t a, gcry_sexp_t b) {
    char x[4096], y[4096];
    size_t xl = gcry_sexp_sprint(a, GCRYSEXP_FMT_CANON, x, sizeof x);
    size_t yl = gcry_sexp_sprint(b, GCRYSEXP_FMT_CANON, y, sizeof y);
    check(xl != 0 && yl != 0);
    return xl && xl == yl && memcmp(x, y, xl) == 0;
}

static void rsa(void) {
    /* WebKit's genkey for RSA (2048 bits, e 65537). */
    gcry_sexp_t pair = genkey("(genkey(rsa(nbits 4:2048)(rsa-use-e 5:65537)))");
    check(pair != NULL);
    if (!pair)
        return;
    gcry_sexp_t pub = gcry_sexp_find_token(pair, "public-key", 0);
    gcry_sexp_t priv = gcry_sexp_find_token(pair, "private-key", 0);
    check(pub && priv && gcry_pk_get_nbits(pub) == 2048);
    unsigned char e[8];
    size_t el;
    check(token_bytes(pub, "e", 0, e, &el) && el == 3 && e[0] == 1 && e[1] == 0 && e[2] == 1);
    check(gcry_pk_testkey(priv) == 0);

    /* OAEP with a label: two encryptions differ, both decrypt. */
    static const char message[] = "a key to wrap";
    gcry_sexp_t data = NULL, c1 = NULL, c2 = NULL, plain = NULL;
    check(gcry_sexp_build(&data, NULL, "(data(flags oaep)(hash-algo %s)(label %b)(value %b))", "sha256", 5, "label",
              (int)strlen(message), message) == 0);
    check(gcry_pk_encrypt(&c1, data, pub) == 0 && gcry_pk_encrypt(&c2, data, pub) == 0);
    check(c1 && c2 && !same_sexp(c1, c2));
    unsigned char a[256];
    size_t al;
    check(c1 && token_bytes(c1, "a", 256, a, &al));
    gcry_sexp_t enc = NULL;
    check(gcry_sexp_build(&enc, NULL, "(enc-val(flags oaep)(hash-algo %s)(label %b)(rsa(a %b)))", "sha256", 5, "label", 256, a) == 0);
    check(gcry_pk_decrypt(&plain, enc, priv) == 0);
    gcry_sexp_t value = plain ? gcry_sexp_find_token(plain, "value", 0) : NULL;
    size_t length = 0;
    const char *bytes = value ? gcry_sexp_nth_data(value, 1, &length) : NULL;
    check(bytes && length == strlen(message) && memcmp(bytes, message, length) == 0);
    gcry_sexp_release(value);
    gcry_sexp_release(plain);
    plain = NULL;
    gcry_sexp_release(enc);
    /* Another label, or one byte off: refused (no plaintext). */
    check(gcry_sexp_build(&enc, NULL, "(enc-val(flags oaep)(hash-algo %s)(label %b)(rsa(a %b)))", "sha256", 5, "lobel", 256, a) == 0);
    check(gcry_pk_decrypt(&plain, enc, priv) != 0);
    gcry_sexp_release(enc);
    a[100] ^= 1;
    check(gcry_sexp_build(&enc, NULL, "(enc-val(flags oaep)(hash-algo %s)(label %b)(rsa(a %b)))", "sha256", 5, "label", 256, a) == 0);
    check(gcry_pk_decrypt(&plain, enc, priv) != 0);
    gcry_sexp_release(enc);
    gcry_sexp_release(data);
    gcry_sexp_release(c1);
    gcry_sexp_release(c2);

    /* PSS (random salt: two signatures differ) and PKCS #1 v1.5
     * (deterministic: two are alike), each verified, and refused for
     * another message. */
    unsigned char h[32], other[32];
    gcry_md_hash_buffer(GCRY_MD_SHA256, h, "message", 7);
    gcry_md_hash_buffer(GCRY_MD_SHA256, other, "messagf", 7);
    static const char *const forms[] = {"(data(flags pss)(salt-length %u)(hash %s %b))", "(data(flags pkcs1)(hash %s %b))"};
    for (int pss = 1; pss >= 0; pss--) {
        gcry_sexp_t d = NULL, d2 = NULL, s1 = NULL, s2 = NULL;
        if (pss) {
            check(gcry_sexp_build(&d, NULL, forms[0], 32u, "sha256", 32, h) == 0);
            check(gcry_sexp_build(&d2, NULL, forms[0], 32u, "sha256", 32, other) == 0);
        } else {
            check(gcry_sexp_build(&d, NULL, forms[1], "sha256", 32, h) == 0);
            check(gcry_sexp_build(&d2, NULL, forms[1], "sha256", 32, other) == 0);
        }
        check(gcry_pk_sign(&s1, d, priv) == 0 && gcry_pk_sign(&s2, d, priv) == 0);
        check(s1 && s2 && (pss ? !same_sexp(s1, s2) : same_sexp(s1, s2)));
        check(gcry_pk_verify(s1, d, pub) == 0 && gcry_pk_verify(s2, d, pub) == 0);
        check(gcry_pk_verify(s1, d2, pub) != 0);
        gcry_sexp_release(d), gcry_sexp_release(d2), gcry_sexp_release(s1), gcry_sexp_release(s2);
    }

    /* A nonsense private key (n even, p and q of 1): testkey refuses it. */
    gcry_sexp_t bad = NULL;
    check(gcry_sexp_build(&bad, NULL, "(private-key(rsa(n %b)(e %b)(d %b)(p %b)(q %b)))", 2, "\x01\x00", 1, "\x01", 1, "\x01", 1,
              "\x01", 1, "\x01") == 0);
    check(gcry_pk_testkey(bad) != 0);
    gcry_sexp_release(bad);
    gcry_sexp_release(pub);
    gcry_sexp_release(priv);
    gcry_sexp_release(pair);
}

static void ecc(void) {
    static const struct {
        const char *curve, *hash;
        size_t size;
    } curves[] = {{"NIST P-256", "sha256", 32}, {"NIST P-384", "sha384", 48}, {"NIST P-521", "sha512", 66}};
    for (size_t i = 0; i < sizeof curves / sizeof curves[0]; i++) {
        char spec[64];
        snprintf(spec, sizeof spec, "(genkey(ecc(curve %zu:%s)))", strlen(curves[i].curve), curves[i].curve);
        gcry_sexp_t a = genkey(spec), b = genkey(spec);
        check(a && b);
        if (!a || !b) {
            gcry_sexp_release(a);
            gcry_sexp_release(b);
            continue;
        }
        gcry_sexp_t apub = gcry_sexp_find_token(a, "public-key", 0), apriv = gcry_sexp_find_token(a, "private-key", 0);
        gcry_sexp_t bpub = gcry_sexp_find_token(b, "public-key", 0), bpriv = gcry_sexp_find_token(b, "private-key", 0);
        check(apub && apriv && bpub && bpriv);
        check(gcry_pk_testkey(apriv) == 0);

        /* ECDSA: two signatures of one message have different r (the
         * nonce is new each time), both verify, another message's do
         * not. */
        unsigned char h[64];
        unsigned hl = gcry_md_get_algo_dlen(md_named(curves[i].hash));
        gcry_md_hash_buffer(md_named(curves[i].hash), h, "message", 7);
        gcry_sexp_t d = NULL, s1 = NULL, s2 = NULL;
        check(gcry_sexp_build(&d, NULL, "(data(flags raw)(hash %s %b))", curves[i].hash, (int)hl, h) == 0);
        check(gcry_pk_sign(&s1, d, apriv) == 0 && gcry_pk_sign(&s2, d, apriv) == 0);
        unsigned char r1[66], r2[66];
        size_t n;
        check(s1 && s2 && token_bytes(s1, "r", curves[i].size, r1, &n) && token_bytes(s2, "r", curves[i].size, r2, &n) &&
            memcmp(r1, r2, curves[i].size) != 0);
        check(gcry_pk_verify(s1, d, apub) == 0 && gcry_pk_verify(s2, d, apub) == 0);
        check(gcry_pk_verify(s1, d, bpub) != 0);
        gcry_sexp_release(d);
        h[0] ^= 1;
        check(gcry_sexp_build(&d, NULL, "(data(flags raw)(hash %s %b))", curves[i].hash, (int)hl, h) == 0);
        check(gcry_pk_verify(s1, d, apub) != 0);
        gcry_sexp_release(d), gcry_sexp_release(s1), gcry_sexp_release(s2);

        /* ECDH both ways (the public key's point times the other's d),
         * the same x. */
        unsigned char ad[66], bd[66], ax[133], bx[133];
        size_t adl = 0, bdl = 0, axl = 0, bxl = 0;
        check(token_bytes(apriv, "d", 0, ad, &adl) && token_bytes(bpriv, "d", 0, bd, &bdl));
        gcry_sexp_t da = NULL, db = NULL, ra = NULL, rb = NULL;
        check(gcry_sexp_build(&da, NULL, "(data(flags raw)(value %b))", (int)adl, ad) == 0 &&
            gcry_sexp_build(&db, NULL, "(data(flags raw)(value %b))", (int)bdl, bd) == 0);
        check(gcry_pk_encrypt(&ra, da, bpub) == 0 && gcry_pk_encrypt(&rb, db, apub) == 0);
        check(ra && rb && token_bytes(ra, "s", 0, ax, &axl) && token_bytes(rb, "s", 0, bx, &bxl) && axl == bxl &&
            axl == 2 * curves[i].size + 1 && memcmp(ax, bx, axl) == 0);
        gcry_sexp_release(da), gcry_sexp_release(db), gcry_sexp_release(ra), gcry_sexp_release(rb);
        gcry_sexp_release(apub), gcry_sexp_release(apriv), gcry_sexp_release(bpub), gcry_sexp_release(bpriv);
        gcry_sexp_release(a), gcry_sexp_release(b);
    }

    /* Ed25519 made here (WebKit's genkey form): sign, verify, and the
     * same signature each time (EdDSA is deterministic). */
    gcry_sexp_t pair = genkey("(genkey (ecdsa (curve Ed25519) (flags eddsa)))");
    check(pair != NULL);
    if (pair) {
        gcry_sexp_t pub = gcry_sexp_find_token(pair, "public-key", 0), priv = gcry_sexp_find_token(pair, "private-key", 0);
        gcry_sexp_t d = NULL, s1 = NULL, s2 = NULL;
        check(gcry_sexp_build(&d, NULL, "(data(flags eddsa)(hash-algo sha512) (value %b))", 7, "message") == 0);
        check(gcry_pk_sign(&s1, d, priv) == 0 && gcry_pk_sign(&s2, d, priv) == 0 && same_sexp(s1, s2));
        check(gcry_pk_verify(s1, d, pub) == 0);
        gcry_sexp_release(d), gcry_sexp_release(s1), gcry_sexp_release(s2), gcry_sexp_release(pub), gcry_sexp_release(priv);
        gcry_sexp_release(pair);
    }
}

/* ---- 5. the generator ---- */

static void generator(void) {
    unsigned char a[32], b[32], zero[32] = {0};
    gcry_randomize(a, sizeof a, GCRY_STRONG_RANDOM);
    gcry_randomize(b, sizeof b, GCRY_STRONG_RANDOM);
    check(memcmp(a, b, sizeof a) != 0 && memcmp(a, zero, sizeof a) != 0);
    gcry_randomize(a, sizeof a, GCRY_VERY_STRONG_RANDOM);
    check(memcmp(a, b, sizeof a) != 0 && memcmp(a, zero, sizeof a) != 0);
    gcry_create_nonce(a, sizeof a);
    gcry_create_nonce(b, sizeof b);
    check(memcmp(a, b, sizeof a) != 0);
    /* Spread: 256 KiB, each byte value within a wide band of its
     * expected 1024 (a broken generator - zeros, a short cycle - is far
     * outside it; a good one is outside with odds below 1e-30). */
    static unsigned char bytes[256 * 1024];
    gcry_randomize(bytes, sizeof bytes, GCRY_STRONG_RANDOM);
    unsigned counts[256] = {0};
    for (size_t i = 0; i < sizeof bytes; i++)
        counts[bytes[i]]++;
    unsigned low = ~0u, high = 0;
    for (int i = 0; i < 256; i++) {
        low = counts[i] < low ? counts[i] : low;
        high = counts[i] > high ? counts[i] : high;
    }
    check(low > 800 && high < 1250);
    /* WebKit's X25519 key: gcry_mpi_randomize of 256 bits. */
    gcry_mpi_t m = gcry_mpi_new(256);
    gcry_mpi_randomize(m, 256, GCRY_STRONG_RANDOM);
    check(gcry_mpi_get_nbits(m) > 200 && gcry_mpi_get_nbits(m) <= 256);
    gcry_mpi_release(m);
}

/* ---- 6. hostile input ---- */

/* A fixed generator: the same changes on every machine. */
static uint64_t lcg_state = 0x5eed1e55cafef00dULL;
static unsigned lcg(void) {
    lcg_state = lcg_state * 6364136223846793005ULL + 1442695040888963407ULL;
    return (unsigned)(lcg_state >> 33);
}

static void hostile(void) {
    gcry_sexp_t s = NULL;
    /* Broken S-expressions: refused, never read past their ends. */
    static const char *const broken[] = {"(", ")", "(a", "(a))", "(4294967295:x)", "(99999999999999999999:x)", "(3:ab)",
        "(#zz#)", "(#abc#)", "(|!!!|)", "(\"unterminated)", "((((((((", "(%s)", "(a\\"};
    for (size_t i = 0; i < sizeof broken / sizeof broken[0]; i++) {
        check(gcry_sexp_sscan(&s, NULL, broken[i], strlen(broken[i])) != 0);
        gcry_sexp_release(s);
        s = NULL;
    }
    /* Deep nesting: 100000 parentheses each way. libgcrypt's parser is
     * not recursive: it is parsed (and released), not a stack overrun. */
    size_t depth = 100000;
    char *deep = malloc(2 * depth + 2);
    check(deep != NULL);
    if (deep) {
        memset(deep, '(', depth);
        deep[depth] = 'x';
        memset(deep + depth + 1, ')', depth);
        check(gcry_sexp_sscan(&s, NULL, deep, 2 * depth + 1) == 0 && s != NULL);
        gcry_sexp_release(s);
        s = NULL;
        free(deep);
    }
    /* A format with a conversion build does not know (%z): refused. */
    check(gcry_sexp_build(&s, NULL, "(data(value %z))", 1) != 0);

    /* Public keys not on their curve, of the wrong size, the point at
     * infinity, and signatures 0 or past the order. */
    unsigned char q[65];
    memset(q, 0, sizeof q);
    q[0] = 4;
    q[64] = 1;
    unsigned char h[32];
    gcry_md_hash_buffer(GCRY_MD_SHA256, h, "m", 1);
    gcry_sexp_t key = NULL, data = NULL, sig = NULL, result = NULL;
    check(gcry_sexp_build(&data, NULL, "(data(flags raw)(hash sha256 %b))", 32, h) == 0);
    unsigned char rs[64];
    memset(rs, 1, sizeof rs);
    check(gcry_sexp_build(&sig, NULL, "(sig-val(ecdsa(r %b)(s %b)))", 32, rs, 32, rs + 32) == 0);
    check(gcry_sexp_build(&key, NULL, "(public-key(ecc(curve \"NIST P-256\")(q %b)))", 65, q) == 0);
    check(gcry_pk_verify(sig, data, key) != 0);
    gcry_sexp_release(key);
    check(gcry_sexp_build(&key, NULL, "(public-key(ecc(curve \"NIST P-256\")(q %b)))", 33, q) == 0);
    check(gcry_pk_verify(sig, data, key) != 0);
    gcry_sexp_release(key);
    check(gcry_sexp_build(&key, NULL, "(public-key(ecc(curve \"NIST P-256\")(q %b)))", 1, "\x00") == 0);
    check(gcry_pk_verify(sig, data, key) != 0);
    gcry_sexp_release(key);
    check(gcry_sexp_build(&key, NULL, "(public-key(ecc(curve \"NIST P-999\")(q %b)))", 65, q) == 0);
    check(gcry_pk_verify(sig, data, key) != 0);
    /* ECDH with a point not on the curve is refused (1.12.5 checks the
     * public key in encrypt; an invalid-curve attack needs it to). */
    gcry_sexp_t value = NULL;
    check(gcry_sexp_build(&value, NULL, "(data(flags raw)(value %b))", 32, h) == 0);
    gcry_sexp_release(key);
    check(gcry_sexp_build(&key, NULL, "(public-key(ecc(curve \"NIST P-256\")(q %b)))", 65, q) == 0);
    check(gcry_pk_encrypt(&result, value, key) != 0);
    gcry_sexp_release(result);
    result = NULL;
    gcry_sexp_release(value);
    gcry_sexp_release(key);
    gcry_sexp_release(sig);
    gcry_sexp_release(data);

    /* An ECC key with no curve and no parameters: refused by every call
     * (before ports/libgcrypt/libgcrypt.patch, a NULL read in ec_p_init). */
    unsigned char h2[32] = {0};
    check(gcry_sexp_build(&key, NULL, "(public-key(ecc(q %b)))", 65, q) == 0);
    check(gcry_sexp_build(&data, NULL, "(data(flags raw)(hash sha256 %b))", 32, h2) == 0);
    check(gcry_sexp_build(&sig, NULL, "(sig-val(ecdsa(r %b)(s %b)))", 32, rs, 32, rs + 32) == 0);
    check(gcry_sexp_build(&value, NULL, "(data(flags raw)(value %b))", 32, h2) == 0);
    check(gcry_pk_verify(sig, data, key) != 0);
    check(gcry_pk_encrypt(&result, value, key) != 0);
    check(gcry_pk_testkey(key) != 0);
    gcry_sexp_t none_sig = NULL;
    check(gcry_pk_sign(&none_sig, data, key) != 0);
    gcry_ctx_t context = NULL;
    check(gcry_mpi_ec_new(&context, key, NULL) != 0 && context == NULL);
    gcry_sexp_release(key), gcry_sexp_release(data), gcry_sexp_release(sig), gcry_sexp_release(value);
    gcry_sexp_release(result), gcry_sexp_release(none_sig);
    result = NULL;

    /* gcry_mpi_scan of nonsense, and of a length past the buffer's. */
    gcry_mpi_t m = NULL;
    check(gcry_mpi_scan(&m, GCRYMPI_FMT_HEX, "xyz", 0, NULL) != 0);
    gcry_mpi_release(m);
    m = NULL;
    unsigned char ssh[8] = {0x7f, 0xff, 0xff, 0xff, 1, 2, 3, 4};
    check(gcry_mpi_scan(&m, GCRYMPI_FMT_SSH, ssh, sizeof ssh, NULL) != 0);
    gcry_mpi_release(m);
    m = NULL;
    unsigned char pgp[4] = {0xff, 0xff, 1, 2};
    check(gcry_mpi_scan(&m, GCRYMPI_FMT_PGP, pgp, sizeof pgp, NULL) != 0);
    gcry_mpi_release(m);
    m = NULL;
    /* gcry_mpi_ec_decode_point of garbage. */
    gcry_mpi_point_t point = gcry_mpi_point_new(0);
    gcry_mpi_t garbage = gcry_mpi_set_ui(NULL, 0x0542);
    check(gcry_mpi_ec_decode_point(point, garbage, NULL) != 0);
    gcry_mpi_release(garbage);
    gcry_mpi_point_release(point);
    /* A cipher asked for a key it cannot use; a handle used before its
     * key. */
    gcry_cipher_hd_t cipher;
    check(gcry_cipher_open(&cipher, GCRY_CIPHER_AES256, GCRY_CIPHER_MODE_GCM, 0) == 0);
    unsigned char block[16] = {0};
    check(gcry_cipher_encrypt(cipher, block, sizeof block, block, sizeof block) != 0);
    gcry_cipher_close(cipher);
    check(gcry_cipher_open(&cipher, GCRY_CIPHER_AES256, 999, 0) != 0);

    /* 3000 valid S-expressions changed at random - bytes replaced,
     * inserted, cut - parsed, printed back and released. */
    static const char *const seeds[] = {
        "(public-key(ecc(curve \"NIST P-256\")(q #04a1b2c3#)))",
        "(private-key(rsa(n #00c1d2#)(e #010001#)(d #1234#)(p #11#)(q #13#)(u #05#)))",
        "(data(flags oaep)(hash-algo sha256)(label 5:label)(value 3:abc))",
        "(sig-val(eddsa(r 32:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa)(s 32:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb)))",
        "(genkey(rsa(nbits 4:2048)(rsa-use-e 5:65537)))",
        "(enc-val(flags oaep)(hash-algo %s)(label [text/plain]\"x\")(rsa(a |YWJj|)))",
    };
    static const char replace[] = "()[]{}#|\":0123456789abcdefxyz \\%";
    int parsed = 0, refused = 0;
    char buffer[256], printed[1024];
    for (int round = 0; round < HOSTILE_ROUNDS; round++) {
        const char *seed = seeds[lcg() % (sizeof seeds / sizeof seeds[0])];
        size_t length = strlen(seed);
        memcpy(buffer, seed, length);
        int changes = 1 + (int)(lcg() % 4);
        for (int c = 0; c < changes; c++) {
            size_t at = length ? lcg() % length : 0;
            switch (lcg() % 3) {
            case 0:
                if (length)
                    buffer[at] = replace[lcg() % (sizeof replace - 1)];
                break;
            case 1:
                if (length + 1 < sizeof buffer) {
                    memmove(buffer + at + 1, buffer + at, length - at);
                    buffer[at] = replace[lcg() % (sizeof replace - 1)];
                    length++;
                }
                break;
            default:
                if (length > 1) {
                    memmove(buffer + at, buffer + at + 1, length - at - 1);
                    length--;
                }
                break;
            }
        }
        gcry_sexp_t sexp = NULL;
        if (gcry_sexp_sscan(&sexp, NULL, buffer, length) == 0) {
            parsed++;
            size_t needed = gcry_sexp_sprint(sexp, GCRYSEXP_FMT_ADVANCED, NULL, 0);
            if (needed && needed <= sizeof printed)
                gcry_sexp_sprint(sexp, GCRYSEXP_FMT_ADVANCED, printed, sizeof printed);
            gcry_sexp_t token = gcry_sexp_find_token(sexp, "q", 0);
            gcry_mpi_t mpi = token ? gcry_sexp_nth_mpi(token, 1, GCRYMPI_FMT_USG) : NULL;
            gcry_mpi_release(mpi);
            gcry_sexp_release(token);
            /* As a key: every refusal an error, never a crash. */
            gcry_sexp_t d = NULL, out = NULL;
            if (gcry_sexp_build(&d, NULL, "(data(flags raw)(value %b))", 3, "abc") == 0) {
                gcry_pk_encrypt(&out, d, sexp);
                gcry_sexp_release(out);
            }
            gcry_sexp_release(d);
            gcry_sexp_release(sexp);
        } else {
            refused++;
        }
    }
    printf("libgcrypt-test: %d changed S-expressions parsed, %d refused\n", parsed, refused);
    check(parsed + refused == HOSTILE_ROUNDS);
#if HOSTILE_ROUNDS == 3000
    check(parsed == PINNED_SEXP_PARSED);
    check(refused == PINNED_SEXP_REFUSED);
#endif
}

/* ---- 7. threads ---- */

#define THREADS 4

struct work {
    int index;
    int ok;
};

static void *worker(void *argument) {
    struct work *w = argument;
    static const unsigned char key[32] = {1, 2, 3};
    unsigned char iv[12] = {0};
    unsigned char *buffer = malloc(1 << 16), *back = malloc(1 << 16);
    w->ok = buffer != NULL && back != NULL;
    for (int round = 0; w->ok && round < 50; round++) {
        memset(buffer, w->index + round, 1 << 16);
        unsigned char h1[32], h2[32];
        gcry_md_hash_buffer(GCRY_MD_SHA256, h1, buffer, 1 << 16);
        gcry_md_hd_t md;
        if (gcry_md_open(&md, GCRY_MD_SHA256, 0)) {
            w->ok = 0;
            break;
        }
        gcry_md_write(md, buffer, 1 << 15);
        gcry_md_write(md, buffer + (1 << 15), 1 << 15);
        memcpy(h2, gcry_md_read(md, GCRY_MD_SHA256), 32);
        gcry_md_close(md);
        w->ok &= memcmp(h1, h2, 32) == 0;
        iv[0] = (unsigned char)round;
        iv[1] = (unsigned char)w->index;
        gcry_cipher_hd_t c;
        unsigned char tag[16];
        if (gcry_cipher_open(&c, GCRY_CIPHER_AES256, GCRY_CIPHER_MODE_GCM, 0)) {
            w->ok = 0;
            break;
        }
        w->ok &= gcry_cipher_setkey(c, key, 32) == 0 && gcry_cipher_setiv(c, iv, 12) == 0 && gcry_cipher_final(c) == 0 &&
            gcry_cipher_encrypt(c, back, 1 << 16, buffer, 1 << 16) == 0 && gcry_cipher_gettag(c, tag, 16) == 0 &&
            gcry_cipher_reset(c) == 0 && gcry_cipher_setiv(c, iv, 12) == 0 && gcry_cipher_final(c) == 0 &&
            gcry_cipher_decrypt(c, back, 1 << 16, NULL, 0) == 0 && gcry_cipher_checktag(c, tag, 16) == 0 &&
            memcmp(back, buffer, 1 << 16) == 0;
        gcry_cipher_close(c);
        unsigned char r1[16], r2[16];
        gcry_randomize(r1, 16, GCRY_STRONG_RANDOM);
        gcry_randomize(r2, 16, GCRY_STRONG_RANDOM);
        w->ok &= memcmp(r1, r2, 16) != 0;
    }
    free(buffer);
    free(back);
    return NULL;
}

static void threads(void) {
    pthread_t thread[THREADS];
    struct work work[THREADS];
    for (int i = 0; i < THREADS; i++) {
        work[i].index = i;
        work[i].ok = 0;
        check(pthread_create(&thread[i], NULL, worker, &work[i]) == 0);
    }
    for (int i = 0; i < THREADS; i++) {
        check(pthread_join(thread[i], NULL) == 0);
        check(work[i].ok);
    }
}

/* ---- 8. upstream's tests ---- */

static const char *const upstream_tests[] = {"version", "t-secmem", "mpitests", "t-sexp", "t-convert", "t-mpi-bit",
    "t-mpi-point", "t-lock", "prime", "basic", "keygen", "pubkey", "hmac", "hashtest", "t-kdf", "keygrip", "aeswrap",
    "random", "t-kem", "t-thread-local", "t-fips-service-ind", "t-cipher-internal", "t-sntrup761", "pkcs1v2",
    "t-rsa-pss", "t-rsa-15", "t-rsa-testparm", "curves", "t-ecdsa", "t-ed25519", "t-cv25519", "t-x448", "t-ed448"};

/* TEST run with ARGUMENT (or none), its output in upstream.out, as
 * upstream's "make check" runs it (GCRYPT_IN_REGRESSION_TEST=1): its
 * exit status, or -1 if it did not start or did not exit. */
static int run(const char *test, const char *argument) {
    char path[64];
    snprintf(path, sizeof path, "./%s", test);
    posix_spawn_file_actions_t actions;
    posix_spawn_file_actions_init(&actions);
    posix_spawn_file_actions_addopen(&actions, 1, "upstream.out", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    posix_spawn_file_actions_adddup2(&actions, 1, 2);
    char *args[] = {(char *)test, (char *)argument, (char *)(argument ? "all" : NULL), NULL};
    char *env[] = {"GCRYPT_IN_REGRESSION_TEST=1", "srcdir=.", NULL};
    pid_t child;
    int started = posix_spawn(&child, path, &actions, NULL, args, env) == 0;
    posix_spawn_file_actions_destroy(&actions);
    if (!started)
        return -1;
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status))
        return -1;
    return WEXITSTATUS(status);
}

static void show_output(void) {
    FILE *f = fopen("upstream.out", "r");
    if (!f)
        return;
    char line[256];
    int lines = 0;
    while (fgets(line, sizeof line, f) && lines++ < 40)
        printf("  | %s", line);
    fclose(f);
}

/* Two of upstream's tests assume scrypt, which this build leaves out
 * (WebKit has no scrypt): each must fail with exactly these lines, and
 * nothing else of theirs may fail. */
static const struct {
    const char *test, *output;
} upstream_without_scrypt[] = {
    {"t-kdf", "t-kdf: scrypt test 0 failed: Unsupported algorithm\nt-kdf: scrypt test 1 failed: Unsupported algorithm\n"
              "t-kdf: scrypt test 2 failed: Unsupported algorithm\n"},
    {"t-fips-service-ind", "t-fips-service-ind: gcry_kdf_derive test 1 unexpectedly returned an error in FIPS mode: "
                           "Unsupported algorithm\n"},
};

/* upstream.out holds exactly TEXT. */
static int output_is(const char *text) {
    FILE *f = fopen("upstream.out", "r");
    if (!f)
        return 0;
    char buffer[1024];
    size_t n = fread(buffer, 1, sizeof buffer, f);
    fclose(f);
    return n == strlen(text) && memcmp(buffer, text, n) == 0;
}

static void upstream(void) {
    for (size_t i = 0; i < sizeof upstream_tests / sizeof upstream_tests[0]; i++) {
        int code = run(upstream_tests[i], NULL);
        printf("libgcrypt-test: upstream %s: %d\n", upstream_tests[i], code);
        const char *expected = NULL;
        for (size_t j = 0; j < sizeof upstream_without_scrypt / sizeof upstream_without_scrypt[0]; j++)
            if (strcmp(upstream_tests[i], upstream_without_scrypt[j].test) == 0)
                expected = upstream_without_scrypt[j].output;
        if (!check(expected ? code == 1 && output_is(expected) : code == 0))
            show_output();
    }
    /* basic-disable-all-hwf: the same with every CPU feature off, so the
     * generic C code is checked too. */
    int code = run("basic", "--disable-hwf");
    printf("libgcrypt-test: upstream basic --disable-hwf all: %d\n", code);
    if (!check(code == 0))
        show_output();
    unlink("upstream.out");
    /* A test that fails is seen failing: one not there does not start. */
    check(run("no-such-test", NULL) != 0);
}

int main(void) {
    port_start();
    build();
    digests();
    macs();
    pbkdf2();
    ciphers();
    curves25519();
    wycheproof();
    rsa();
    ecc();
    generator();
    hostile();
    threads();
    upstream();
    return port_done();
}
