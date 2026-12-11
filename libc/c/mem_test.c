/*
 * libc/c/mem.c (libc.so's own memcpy family) against the host's, for every
 * length up to 80 at every alignment of both ends, and memmove's overlaps
 * both ways. Built for the host with mem.c's names prefixed taaj_
 * (make libc-test).
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void *taaj_memcpy(void *restrict to, const void *restrict from, size_t n);
void *taaj_memmove(void *to, const void *from, size_t n);
void *taaj_memset(void *to, int c, size_t n);
int taaj_memcmp(const void *a, const void *b, size_t n);
int taaj_bcmp(const void *a, const void *b, size_t n);
size_t taaj_strlen(const char *s);

static int failures;

static void check(int ok, const char *what, size_t a, size_t b, size_t n)
{
    if (!ok) {
        failures++;
        if (failures < 20)
            printf("mem-test: %s wrong (%zu, %zu, %zu)\n", what, a, b, n);
    }
}

static int sign(int x)
{
    return (x > 0) - (x < 0);
}

int main(void)
{
    enum { SIZE = 160 };
    unsigned char source[SIZE], mine[SIZE], host[SIZE];
    for (size_t i = 0; i < SIZE; i++)
        source[i] = (unsigned char)(i * 7 + 3);
    for (size_t a = 0; a < 16; a++) {
        for (size_t b = 0; b < 16; b++) {
            for (size_t n = 0; n <= 80; n++) {
                memset(mine, 0xAA, SIZE);
                memset(host, 0xAA, SIZE);
                check(taaj_memcpy(mine + a, source + b, n) == mine + a, "memcpy's result", a, b, n);
                memcpy(host + a, source + b, n);
                check(memcmp(mine, host, SIZE) == 0, "memcpy", a, b, n);

                memset(mine, 0x55, SIZE);
                memset(host, 0x55, SIZE);
                check(taaj_memset(mine + a, (int)(b * 17 + 0x100), n) == mine + a, "memset's result", a, b, n);
                memset(host + a, (int)(b * 17 + 0x100), n);
                check(memcmp(mine, host, SIZE) == 0, "memset", a, b, n);

                /* Overlapping: the same buffer, both ways. */
                memcpy(mine, source, SIZE);
                memcpy(host, source, SIZE);
                check(taaj_memmove(mine + a, mine + b, n) == mine + a, "memmove's result", a, b, n);
                memmove(host + a, host + b, n);
                check(memcmp(mine, host, SIZE) == 0, "memmove", a, b, n);

                /* Compared: equal, then one byte apart at each place. */
                memcpy(mine, source + b, n);
                check(taaj_memcmp(mine, source + b, n) == 0 && taaj_bcmp(mine, source + b, n) == 0, "memcmp equal", a, b, n);
                if (n > 0) {
                    size_t at = a % n;
                    mine[at] ^= 0x80;
                    check(sign(taaj_memcmp(mine, source + b, n)) == sign(memcmp(mine, source + b, n)), "memcmp's sign", a, b, n);
                    check(taaj_bcmp(mine, source + b, n) != 0, "bcmp unequal", a, b, n);
                }
            }
        }
    }
    char text[100];
    for (size_t start = 0; start < 16; start++) {
        for (size_t length = 0; length < 70; length++) {
            memset(text, 'x', sizeof text);
            text[start + length] = 0;
            check(taaj_strlen(text + start) == length, "strlen", start, 0, length);
        }
    }
    if (failures) {
        printf("mem-test: %d wrong\n", failures);
        return 1;
    }
    printf("mem-test: memcpy, memmove, memset, memcmp, bcmp, strlen as the host's, every alignment\n");
    return 0;
}
