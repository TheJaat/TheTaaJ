/*
 * memcpy, memmove, memset, memcmp, bcmp and strlen: the C library's own,
 * for libc.so to export (mailbox 145; TheJat-WSL 26).
 *
 * In libc.a these come from the Rust half's support library
 * (compiler_builtins), which Rust makes hidden: every program links its
 * own copy, from libc.a or from libc_nonshared.a. That is enough for a
 * program, but a library loaded later (dlopen) is linked with libc.so
 * alone, and found none of the six (shlib-8's bug). So libc.so carries
 * these, exported, and its copy of the support library has its own made
 * local (tools/build-libc-so.sh): the C library owns its ABI, whatever
 * the Rust toolchain does with its helpers.
 *
 * Built with -fno-builtin: the compiler must not turn these loops back
 * into calls to themselves.
 */
#include <stddef.h>
#include <stdint.h>

typedef uintptr_t word;
#define WORD sizeof(word)

/* A word read or written through a pointer of any alignment's type: the
 * may_alias attribute tells the compiler this aliases anything. */
typedef word __attribute__((may_alias)) aliased_word;

void *memcpy(void *restrict to, const void *restrict from, size_t n)
{
    unsigned char *d = to;
    const unsigned char *s = from;
    /* Words at a time when both are aligned alike. */
    if ((((uintptr_t)d ^ (uintptr_t)s) & (WORD - 1)) == 0) {
        while (n && ((uintptr_t)d & (WORD - 1))) {
            *d++ = *s++;
            n--;
        }
        for (; n >= WORD; n -= WORD, d += WORD, s += WORD)
            *(aliased_word *)d = *(const aliased_word *)s;
    }
    while (n--)
        *d++ = *s++;
    return to;
}

void *memmove(void *to, const void *from, size_t n)
{
    unsigned char *d = to;
    const unsigned char *s = from;
    if (d == s || n == 0)
        return to;
    /* Forwards unless the destination starts inside the source. */
    if (d < s || d >= s + n)
        return memcpy(to, from, n);
    d += n;
    s += n;
    if ((((uintptr_t)d ^ (uintptr_t)s) & (WORD - 1)) == 0) {
        while (n && ((uintptr_t)d & (WORD - 1))) {
            *--d = *--s;
            n--;
        }
        for (; n >= WORD; n -= WORD) {
            d -= WORD;
            s -= WORD;
            *(aliased_word *)d = *(const aliased_word *)s;
        }
    }
    while (n--)
        *--d = *--s;
    return to;
}

void *memset(void *to, int c, size_t n)
{
    unsigned char *d = to;
    unsigned char byte = (unsigned char)c;
    while (n && ((uintptr_t)d & (WORD - 1))) {
        *d++ = byte;
        n--;
    }
    word all = (word)-1 / 0xFF * byte; /* the byte in every byte of a word */
    for (; n >= WORD; n -= WORD, d += WORD)
        *(aliased_word *)d = all;
    while (n--)
        *d++ = byte;
    return to;
}

int memcmp(const void *a, const void *b, size_t n)
{
    const unsigned char *x = a, *y = b;
    for (; n; n--, x++, y++)
        if (*x != *y)
            return *x - *y;
    return 0;
}

int bcmp(const void *a, const void *b, size_t n)
{
    return memcmp(a, b, n);
}

size_t strlen(const char *s)
{
    const char *at = s;
    while (*at)
        at++;
    return (size_t)(at - s);
}
