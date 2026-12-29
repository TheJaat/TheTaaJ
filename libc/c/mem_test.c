/*
 * libc/c/mem.c (libc.so's own memcpy family, and libc.a's on x86-64)
 * against the host's, for every length up to 80 at every alignment of
 * both ends, and memmove's overlaps both ways - then, on x86-64, longer
 * lengths either side of each of its ways' edges (64, REP_FROM), by each
 * way the host can run (mem-fast-1): SSE2, AVX2, the string
 * instructions. Built for the host with mem.c's names prefixed taaj_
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

#if defined(__x86_64__)
void __taaj_mem_ways(int ways);

/* Lengths about the edges of mem.c's ways (64 bytes, a turn of 64,
 * REP_FROM's 2048), at a few alignments of both ends. */
static void longer(void)
{
    enum { BIG = 3 * 4096 };
    static unsigned char source[BIG], mine[BIG], host[BIG];
    static const size_t lengths[] = { 65, 96, 127, 128, 129, 191, 255, 256, 1000, 2047, 2048, 2049, 4095, 4096, 5000, 8000 };
    static const size_t places[] = { 0, 1, 7, 15, 16, 33, 63 };
    for (size_t i = 0; i < BIG; i++)
        source[i] = (unsigned char)(i * 13 + i / 251);
    for (size_t l = 0; l < sizeof lengths / sizeof lengths[0]; l++) {
        size_t n = lengths[l];
        for (size_t x = 0; x < sizeof places / sizeof places[0]; x++) {
            for (size_t y = 0; y < sizeof places / sizeof places[0]; y++) {
                size_t a = places[x], b = places[y];
                memset(mine, 0xAA, BIG);
                memset(host, 0xAA, BIG);
                taaj_memcpy(mine + a, source + b, n);
                memcpy(host + a, source + b, n);
                check(memcmp(mine, host, BIG) == 0, "long memcpy", a, b, n);

                taaj_memset(mine + a, (int)b + 1, n);
                memset(host + a, (int)b + 1, n);
                check(memcmp(mine, host, BIG) == 0, "long memset", a, b, n);

                /* Overlapping both ways, by a little and by a lot, and
                 * apart. */
                size_t gaps[] = { a, b, 64 + a, n / 2 + b, n + a };
                for (size_t g = 0; g < sizeof gaps / sizeof gaps[0]; g++) {
                    size_t gap = gaps[g];
                    if (gap + n + 64 > BIG)
                        continue;
                    memcpy(mine, source, BIG);
                    memcpy(host, source, BIG);
                    check(taaj_memmove(mine + 32 + gap, mine + 32, n) == mine + 32 + gap, "long memmove's result", gap, 0, n);
                    memmove(host + 32 + gap, host + 32, n);
                    check(memcmp(mine, host, BIG) == 0, "long memmove up", gap, b, n);
                    taaj_memmove(mine + 32, mine + 32 + gap, n);
                    memmove(host + 32, host + 32 + gap, n);
                    check(memcmp(mine, host, BIG) == 0, "long memmove down", gap, b, n);
                }
            }
        }
    }
    /* strlen: every start in a 64-byte line, lengths across the 16- and
     * 64-byte turns, a string ending at a page's end. */
    static char text[BIG];
    for (size_t start = 0; start < 64; start++) {
        for (size_t length = 0; length < 400; length += (length < 140 ? 1 : 37)) {
            memset(text, 'x', BIG);
            text[start + length] = 0;
            check(taaj_strlen(text + start) == length, "long strlen", start, 0, length);
        }
    }
    memset(text, 'y', BIG);
    text[8191] = 0;
    check(taaj_strlen(text + 4096 + 3) == 4092, "strlen to a page's end", 3, 0, 4092);
    for (size_t start = 0; start < 130; start += 7) {
        for (size_t length = 1000; length < 1300; length += 13) {
            memset(text, 'z', BIG);
            text[start + length] = 0;
            check(taaj_strlen(text + start) == length, "longer strlen", start, 0, length);
        }
    }
}

/* AROUND_FROM's copies and fills (4 MiB and more), the ends unaligned. */
static void huge(void)
{
    enum { HUGE = (4 << 20) + 4096 };
    unsigned char *source = malloc(HUGE), *mine = malloc(HUGE + 128), *host = malloc(HUGE + 128);
    if (!source || !mine || !host) {
        check(0, "huge's buffers", 0, 0, 0);
        return;
    }
    for (size_t i = 0; i < HUGE; i++)
        source[i] = (unsigned char)(i * 29 + i / 4093);
    static const size_t lengths[] = { 4 << 20, (4 << 20) + 1, (4 << 20) + 63, (4 << 20) + 64, (4 << 20) + 4000 };
    static const size_t places[] = { 0, 1, 31, 63 };
    for (size_t l = 0; l < sizeof lengths / sizeof lengths[0]; l++) {
        for (size_t x = 0; x < sizeof places / sizeof places[0]; x++) {
            size_t n = lengths[l], a = places[x], b = places[(x + 1) % 4];
            if (n + b > HUGE)
                continue;
            memset(mine, 0xAA, HUGE + 128);
            memset(host, 0xAA, HUGE + 128);
            check(taaj_memcpy(mine + a, source + b, n) == mine + a, "huge memcpy's result", a, b, n);
            memcpy(host + a, source + b, n);
            check(memcmp(mine, host, HUGE + 128) == 0, "huge memcpy", a, b, n);
            check(taaj_memset(mine + a, (int)a + 5, n) == mine + a, "huge memset's result", a, b, n);
            memset(host + a, (int)a + 5, n);
            check(memcmp(mine, host, HUGE + 128) == 0, "huge memset", a, b, n);
            /* memmove that big, overlapping by a little and apart: only
             * apart may take the non-temporal way. */
            size_t gaps[] = { 1 + a, 100, 4096 };
            for (size_t g = 0; g < sizeof gaps / sizeof gaps[0]; g++) {
                size_t m = n - 4096;
                memcpy(mine, source, HUGE);
                memcpy(host, source, HUGE);
                taaj_memmove(mine + gaps[g], mine, m);
                memmove(host + gaps[g], host, m);
                check(memcmp(mine, host, HUGE + 128) == 0, "huge memmove up", gaps[g], 0, m);
                taaj_memmove(mine, mine + gaps[g], m);
                memmove(host, host + gaps[g], m);
                check(memcmp(mine, host, HUGE + 128) == 0, "huge memmove down", gaps[g], 0, m);
            }
        }
    }
    free(source);
    free(mine);
    free(host);
}
#endif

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
#if defined(__x86_64__)
    /* Each way the host can run: SSE2 alone, the string instructions,
     * AVX2 (FOUND 1, ERMS 2, AVX2 4: mem.c's), then as found. */
    int ways[] = { 1, 1 | 2, 1 | 4, 1 | 2 | 4 };
    for (size_t w = 0; w < sizeof ways / sizeof ways[0]; w++) {
        if ((ways[w] & 4) && !__builtin_cpu_supports("avx2"))
            continue;
        __taaj_mem_ways(ways[w]);
        longer();
        huge();
    }
    __taaj_mem_ways(0);
    longer();
#endif
    if (failures) {
        printf("mem-test: %d wrong\n", failures);
        return 1;
    }
    printf("mem-test: memcpy, memmove, memset, memcmp, bcmp, strlen as the host's, every alignment and way\n");
    return 0;
}
