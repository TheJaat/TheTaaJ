/*
 * kernel-sign - the kernel's signature, for TheTaaJBoot to check (K107).
 *
 * UEFI Secure Boot checks only the loader; the loader checks the kernel
 * it boots. The kernel file gets a detached Ed25519 signature (RFC 8032,
 * Monocypher's `crypto_ed25519_*`) in `FILE.sig`, and the loader has the
 * public key built in.
 *
 *   kernel-sign keygen KEY            a new key pair: KEY (the secret
 *                                     seed and the public key, 64 bytes)
 *                                     and KEY.pub (32), from /dev/urandom;
 *                                     an existing KEY is kept
 *   kernel-sign header KEY OUT.h      the public key as a C array, for
 *                                     the loader (`TaajKernelKey`)
 *   kernel-sign sign KEY FILE         writes FILE.sig
 *   kernel-sign check KEY.pub FILE    exit 0 if FILE.sig is FILE's, by KEY
 *
 * FILE.sig is 72 bytes: "TAAJSIG1", then the 64-byte signature. The
 * magic lets a later format be told apart.
 *
 * The key is made in the build directory and never committed (the
 * repositories are public). A real installation passes its own key:
 * `make ... KERNEL_KEY=/somewhere/safe/kernel.key`.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#include "monocypher.h"
#include "monocypher-ed25519.h"

#define MAGIC "TAAJSIG1"
#define MAGIC_SIZE 8

static int fail(const char *what, const char *name)
{
    fprintf(stderr, "kernel-sign: %s%s%s\n", what, name ? ": " : "", name ? name : "");
    return 1;
}

/* All of `name`, in memory (malloc'd); its size in *size. */
static unsigned char *slurp(const char *name, size_t *size)
{
    FILE *f = fopen(name, "rb");
    if (!f) return NULL;
    if (fseek(f, 0, SEEK_END) != 0) { fclose(f); return NULL; }
    long n = ftell(f);
    if (n < 0 || fseek(f, 0, SEEK_SET) != 0) { fclose(f); return NULL; }
    unsigned char *bytes = malloc((size_t)n + 1);
    if (!bytes || fread(bytes, 1, (size_t)n, f) != (size_t)n) { free(bytes); fclose(f); return NULL; }
    fclose(f);
    *size = (size_t)n;
    return bytes;
}

/* Writes `size` bytes to `name`, through a temporary file renamed into
 * place: a half-written key or signature is never left. Secret files
 * get mode 0600. */
static int spill(const char *name, const void *bytes, size_t size, int secret)
{
    char temporary[4096];
    if (snprintf(temporary, sizeof temporary, "%s.tmp", name) >= (int)sizeof temporary) return -1;
    FILE *f = fopen(temporary, "wb");
    if (!f) return -1;
    if (secret) chmod(temporary, 0600);
    int ok = fwrite(bytes, 1, size, f) == size;
    ok = (fclose(f) == 0) && ok;
    if (!ok || rename(temporary, name) != 0) { remove(temporary); return -1; }
    return 0;
}

static int keygen(const char *key)
{
    struct stat st;
    if (stat(key, &st) == 0) return 0; /* kept: the loader built with it must keep working */
    unsigned char seed[32], secret[64], public_key[32];
    FILE *random = fopen("/dev/urandom", "rb");
    if (!random || fread(seed, 1, sizeof seed, random) != sizeof seed) return fail("cannot read /dev/urandom", NULL);
    fclose(random);
    /* Monocypher wipes the seed; the secret key holds it and the public key. */
    crypto_ed25519_key_pair(secret, public_key, seed);
    char pub[4096];
    if (snprintf(pub, sizeof pub, "%s.pub", key) >= (int)sizeof pub) return fail("name too long", key);
    if (spill(key, secret, sizeof secret, 1) != 0) return fail("cannot write", key);
    if (spill(pub, public_key, sizeof public_key, 0) != 0) return fail("cannot write", pub);
    crypto_wipe(secret, sizeof secret);
    return 0;
}

/* The 64-byte secret key in `key`; its public half is its last 32 bytes. */
static int read_secret(const char *key, unsigned char secret[64])
{
    size_t size;
    unsigned char *bytes = slurp(key, &size);
    if (!bytes || size != 64) { free(bytes); return fail("not a key made by `kernel-sign keygen`", key); }
    memcpy(secret, bytes, 64);
    crypto_wipe(bytes, size);
    free(bytes);
    return 0;
}

static int header(const char *key, const char *out)
{
    unsigned char secret[64];
    if (read_secret(key, secret) != 0) return 1;
    char text[1024];
    int n = snprintf(text, sizeof text,
                     "/* The kernel's public key (K107), written by tools/kernel-sign.c from the\n"
                     " * build's key: TheTaaJBoot checks each kernel's signature with it. */\n"
                     "static const unsigned char TaajKernelKey[32] = {");
    for (int i = 0; i < 32; i++)
        n += snprintf(text + n, sizeof text - (size_t)n, "%s0x%02x", i == 0 ? "\n    " : i % 8 ? ", " : ",\n    ", secret[32 + i]);
    n += snprintf(text + n, sizeof text - (size_t)n, "\n};\n");
    crypto_wipe(secret, sizeof secret);
    /* Unchanged: not written, so the loader is not rebuilt for nothing. */
    size_t old_size;
    unsigned char *old = slurp(out, &old_size);
    int same = old && old_size == (size_t)n && memcmp(old, text, (size_t)n) == 0;
    free(old);
    if (same) return 0;
    return spill(out, text, (size_t)n, 0) == 0 ? 0 : fail("cannot write", out);
}

static int sign(const char *key, const char *file)
{
    unsigned char secret[64], signature[MAGIC_SIZE + 64];
    if (read_secret(key, secret) != 0) return 1;
    size_t size;
    unsigned char *bytes = slurp(file, &size);
    if (!bytes) return fail("cannot read", file);
    memcpy(signature, MAGIC, MAGIC_SIZE);
    crypto_ed25519_sign(signature + MAGIC_SIZE, secret, bytes, size);
    /* Checked at once with the public half: a signature that would not
     * pass is never written. Then the secret is wiped. */
    int good = crypto_ed25519_check(signature + MAGIC_SIZE, secret + 32, bytes, size) == 0;
    crypto_wipe(secret, sizeof secret);
    free(bytes);
    if (!good) return fail("the signature made does not check", file);
    char sig[4096];
    if (snprintf(sig, sizeof sig, "%s.sig", file) >= (int)sizeof sig) return fail("name too long", file);
    return spill(sig, signature, sizeof signature, 0) == 0 ? 0 : fail("cannot write", sig);
}

static int check(const char *pub, const char *file)
{
    size_t key_size, size, sig_size;
    char sig[4096];
    if (snprintf(sig, sizeof sig, "%s.sig", file) >= (int)sizeof sig) return fail("name too long", file);
    unsigned char *public_key = slurp(pub, &key_size);
    unsigned char *bytes = slurp(file, &size);
    unsigned char *signature = slurp(sig, &sig_size);
    int good = public_key && key_size == 32 && bytes && signature && sig_size == MAGIC_SIZE + 64
               && memcmp(signature, MAGIC, MAGIC_SIZE) == 0
               && crypto_ed25519_check(signature + MAGIC_SIZE, public_key, bytes, size) == 0;
    free(public_key);
    free(bytes);
    free(signature);
    if (!good) return fail("no good signature", file);
    return 0;
}

int main(int argc, char **argv)
{
    if (argc == 3 && strcmp(argv[1], "keygen") == 0) return keygen(argv[2]);
    if (argc == 4 && strcmp(argv[1], "header") == 0) return header(argv[2], argv[3]);
    if (argc == 4 && strcmp(argv[1], "sign") == 0) return sign(argv[2], argv[3]);
    if (argc == 4 && strcmp(argv[1], "check") == 0) return check(argv[2], argv[3]);
    fprintf(stderr, "usage: kernel-sign keygen KEY | header KEY OUT.h | sign KEY FILE | check KEY.pub FILE\n");
    return 2;
}
