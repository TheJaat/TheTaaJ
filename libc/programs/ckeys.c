/* ckeys.c - taaj/keys.h checked on the machine (kernel-keyring-1, M4):
 * the kernel signing key kept by keyd, as kernel-sign's --keyring form
 * uses it. keyring-test's second boot runs it with the ring unlocked:
 *
 *   ckeys    makes kernel.ckeys in keyd (or opens it), signs 1 MiB with
 *            it, checks the signature with libc's own Ed25519, and says
 *            "ckeys: N checks, all passed"
 *
 * Its manifest gives it keyring.admin alone. */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <taaj/crypto.h>
#include <taaj/keys.h>

static int failed, checks;

static void check(int good, const char *what)
{
    checks++;
    if (!good) {
        failed++;
        printf("ckeys: FAILED: %s\n", what);
    }
}

int main(void)
{
    enum { SIZE = 1 << 20 };
    uint8_t public_key[32], again[32], signature[64], other[64];
    unsigned char *data = malloc(SIZE);
    if (!data) {
        printf("ckeys: no memory\n");
        return 1;
    }
    for (size_t i = 0; i < SIZE; i++)
        data[i] = (unsigned char)(i * 13 % 251);

    check(taaj_kernel_key("kernel.ckeys", 1, public_key) == 0, "the kernel key made (or opened) in keyd");
    check(taaj_kernel_key("kernel.ckeys", 0, again) == 0 && memcmp(public_key, again, 32) == 0, "opened again: the same public key");
    check(taaj_kernel_sign("kernel.ckeys", data, SIZE, signature) == 0, "1 MiB signed by keyd");
    check(taaj_ed25519_verify(signature, public_key, data, SIZE) == 0, "and the signature checks with the public key");
    check(taaj_kernel_sign("kernel.ckeys", data, SIZE, other) == 0 && memcmp(signature, other, 64) == 0,
          "signed again: the same bytes (Ed25519, plain)");
    data[SIZE / 2] ^= 1;
    check(taaj_ed25519_verify(signature, public_key, data, SIZE) != 0, "one bit changed: it no longer checks");

    errno = 0;
    check(taaj_kernel_key("kernel.ckeys-none", 0, again) == -1 && errno == ENOENT, "a kernel key that is not there: ENOENT");
    errno = 0;
    check(taaj_kernel_key("ckeys", 1, again) == -1 && errno == EINVAL, "a name not kernel.*: EINVAL");
    errno = 0;
    check(taaj_kernel_sign("kernel.ckeys", data, 0, other) == -1 && errno == EINVAL, "0 bytes: EINVAL");
    errno = 0;
    check(taaj_kernel_sign(NULL, data, 1, other) == -1 && errno == EINVAL, "no name: EINVAL");

    free(data);
    if (failed) {
        printf("ckeys: %d of %d checks failed\n", failed, checks);
        return 1;
    }
    printf("ckeys: %d checks, all passed\n", checks);
    return 0;
}
