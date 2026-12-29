/*
 * memcpy, memmove, memset, memcmp, bcmp and strlen: the C library's own,
 * for libc.so to export (mailbox 145; TheJat-WSL 26) - and, on x86-64,
 * libc.a's too (mem-fast-1).
 *
 * Elsewhere libc.a's come from the Rust half's support library
 * (compiler_builtins), which Rust makes hidden: every program links its
 * own copy, from libc.a or from libc_nonshared.a. That is enough for a
 * program, but a library loaded later (dlopen) is linked with libc.so
 * alone, and found none of the six (shlib-8's bug). So libc.so carries
 * these, exported, and its copy of the support library has its own made
 * local (tools/build-libc-so.sh): the C library owns its ABI, whatever
 * the Rust toolchain does with its helpers.
 *
 * On x86-64 the support library's were slow where it counts (mem-fast-1,
 * the bench's memory rows): memcpy and memset were three `rep` string
 * instructions whatever the length - each with a start-up of tens of
 * cycles, so a 16-byte copy cost what a 1 KiB one should - and strlen a
 * byte at a time, 3.5 times musl's on Linux. So x86-64 has its own here,
 * built the way glibc's and the Linux kernel's are, and libc.a uses
 * them too (the Makefile's LIBC_MEM_X86):
 *
 *   - Short lengths (to 64 bytes) by a few loads that may overlap, all
 *     made before any store: no loop, no branch per byte, and right for
 *     memmove's overlaps too.
 *   - Longer ones 64 bytes a turn in SSE2 registers (every x86-64 has
 *     them), or AVX2's where the CPU and the kernel have them (CPUID, and
 *     XCR0 saying the kernel saves the upper halves); the last 64 bytes
 *     loaded first and stored last.
 *   - From REP_FROM bytes, `rep movsb` / `rep stosb` where the CPU says
 *     its string instructions are fast (ERMS): the CPU's own microcode
 *     moves whole cache lines. Only for regions that do not overlap.
 *   - strlen 16 bytes at a time (SSE2's compare and mask) from an aligned
 *     address, then 64 a turn: an aligned load never crosses into a page
 *     the string does not reach, so it cannot fault where a byte loop
 *     would not.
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

#if defined(__x86_64__)

#include <immintrin.h>

/* Unaligned loads and stores of 2, 4 and 8 bytes. */
typedef uint16_t __attribute__((may_alias, aligned(1))) u16_any;
typedef uint32_t __attribute__((may_alias, aligned(1))) u32_any;
typedef uint64_t __attribute__((may_alias, aligned(1))) u64_any;

/* From this many bytes, `rep movsb` and `rep stosb` where ERMS: glibc's
 * threshold too (x86_rep_movsb_threshold's default), below which the
 * instruction's start-up costs more than a loop. */
#define REP_FROM 2048

/* From this many bytes, stores that go around the caches (non-temporal):
 * a copy or fill this big would push everything else out of them, and
 * each line written is first read for nothing (RFO). glibc goes around
 * them past about three quarters of the shared cache's share of a
 * thread; 4 MiB is that on the PCs measured. Only for regions apart. */
#define AROUND_FROM (4u << 20)

/* What the CPU has, found once (`features`): 0 until then. */
enum { FOUND = 1, ERMS = 2, AVX2 = 4 };
static int found_features;

static int features(void)
{
    int have = __atomic_load_n(&found_features, __ATOMIC_RELAXED);
    if (have)
        return have;
    have = FOUND;
    unsigned a, b, c, d;
    __asm__("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(0), "c"(0));
    if (a >= 7) {
        __asm__("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(1), "c"(0));
        /* OSXSAVE and AVX, then XCR0's SSE and AVX state: the kernel saves
         * the upper halves at every switch (K254), so they may be used. */
        int avx = (c & (1u << 27)) && (c & (1u << 28));
        if (avx) {
            unsigned lo, hi;
            __asm__("xgetbv" : "=a"(lo), "=d"(hi) : "c"(0));
            avx = (lo & 6) == 6;
        }
        __asm__("cpuid" : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(7), "c"(0));
        if (b & (1u << 9))
            have |= ERMS;
        if (avx && (b & (1u << 5)))
            have |= AVX2;
    }
    __atomic_store_n(&found_features, have, __ATOMIC_RELAXED);
    return have;
}

/* For mem_test.c: which ways to use, as `features` would find them
 * (FOUND with any of ERMS and AVX2), or 0 to look again - so that every
 * way is tested on the host, whatever its CPU has. Hidden: not libc.so's
 * to export. */
__attribute__((visibility("hidden"))) void __taaj_mem_ways(int ways);
void __taaj_mem_ways(int ways)
{
    __atomic_store_n(&found_features, ways, __ATOMIC_RELAXED);
}

/* Up to 64 bytes, every load made before any store: right whatever the
 * two regions share. */
static inline __attribute__((always_inline)) void move_short(unsigned char *d, const unsigned char *s, size_t n)
{
    if (n >= 16) {
        if (n > 32) {
            __m128i a = _mm_loadu_si128((const __m128i *)s);
            __m128i b = _mm_loadu_si128((const __m128i *)(s + 16));
            __m128i y = _mm_loadu_si128((const __m128i *)(s + n - 32));
            __m128i z = _mm_loadu_si128((const __m128i *)(s + n - 16));
            _mm_storeu_si128((__m128i *)d, a);
            _mm_storeu_si128((__m128i *)(d + 16), b);
            _mm_storeu_si128((__m128i *)(d + n - 32), y);
            _mm_storeu_si128((__m128i *)(d + n - 16), z);
        } else {
            __m128i a = _mm_loadu_si128((const __m128i *)s);
            __m128i z = _mm_loadu_si128((const __m128i *)(s + n - 16));
            _mm_storeu_si128((__m128i *)d, a);
            _mm_storeu_si128((__m128i *)(d + n - 16), z);
        }
    } else if (n >= 8) {
        uint64_t a = *(const u64_any *)s, z = *(const u64_any *)(s + n - 8);
        *(u64_any *)d = a;
        *(u64_any *)(d + n - 8) = z;
    } else if (n >= 4) {
        uint32_t a = *(const u32_any *)s, z = *(const u32_any *)(s + n - 4);
        *(u32_any *)d = a;
        *(u32_any *)(d + n - 4) = z;
    } else if (n >= 2) {
        uint16_t a = *(const u16_any *)s, z = *(const u16_any *)(s + n - 2);
        *(u16_any *)d = a;
        *(u16_any *)(d + n - 2) = z;
    } else if (n) {
        *d = *s;
    }
}

/* More than 64 bytes forwards, 64 a turn - four loads, then four stores -
 * and the last 64 loaded first, stored last. Right for memmove when the
 * destination starts below the source: a turn's stores land below the
 * next turn's loads. */
static void forward_sse2(unsigned char *d, const unsigned char *s, size_t n)
{
    __m128i t0 = _mm_loadu_si128((const __m128i *)(s + n - 64));
    __m128i t1 = _mm_loadu_si128((const __m128i *)(s + n - 48));
    __m128i t2 = _mm_loadu_si128((const __m128i *)(s + n - 32));
    __m128i t3 = _mm_loadu_si128((const __m128i *)(s + n - 16));
    unsigned char *end = d + n - 64;
    while (d < end) {
        __m128i a = _mm_loadu_si128((const __m128i *)s);
        __m128i b = _mm_loadu_si128((const __m128i *)(s + 16));
        __m128i c = _mm_loadu_si128((const __m128i *)(s + 32));
        __m128i e = _mm_loadu_si128((const __m128i *)(s + 48));
        _mm_storeu_si128((__m128i *)d, a);
        _mm_storeu_si128((__m128i *)(d + 16), b);
        _mm_storeu_si128((__m128i *)(d + 32), c);
        _mm_storeu_si128((__m128i *)(d + 48), e);
        d += 64;
        s += 64;
    }
    _mm_storeu_si128((__m128i *)end, t0);
    _mm_storeu_si128((__m128i *)(end + 16), t1);
    _mm_storeu_si128((__m128i *)(end + 32), t2);
    _mm_storeu_si128((__m128i *)(end + 48), t3);
}

/* The same in AVX2's 32-byte registers. */
__attribute__((target("avx2"))) static void forward_avx2(unsigned char *d, const unsigned char *s, size_t n)
{
    __m256i t0 = _mm256_loadu_si256((const __m256i *)(s + n - 64));
    __m256i t1 = _mm256_loadu_si256((const __m256i *)(s + n - 32));
    unsigned char *end = d + n - 64;
    while (d < end) {
        __m256i a = _mm256_loadu_si256((const __m256i *)s);
        __m256i b = _mm256_loadu_si256((const __m256i *)(s + 32));
        _mm256_storeu_si256((__m256i *)d, a);
        _mm256_storeu_si256((__m256i *)(d + 32), b);
        d += 64;
        s += 64;
    }
    _mm256_storeu_si256((__m256i *)end, t0);
    _mm256_storeu_si256((__m256i *)(end + 32), t1);
}

/* More than 64 bytes backwards: memmove's when the destination starts
 * inside the source. The first 64 loaded first, stored last; each turn's
 * stores land above the next turn's loads. */
static void backward_sse2(unsigned char *d, const unsigned char *s, size_t n)
{
    __m128i h0 = _mm_loadu_si128((const __m128i *)s);
    __m128i h1 = _mm_loadu_si128((const __m128i *)(s + 16));
    __m128i h2 = _mm_loadu_si128((const __m128i *)(s + 32));
    __m128i h3 = _mm_loadu_si128((const __m128i *)(s + 48));
    unsigned char *start = d;
    d += n;
    s += n;
    while (d > start + 64) {
        d -= 64;
        s -= 64;
        __m128i a = _mm_loadu_si128((const __m128i *)s);
        __m128i b = _mm_loadu_si128((const __m128i *)(s + 16));
        __m128i c = _mm_loadu_si128((const __m128i *)(s + 32));
        __m128i e = _mm_loadu_si128((const __m128i *)(s + 48));
        _mm_storeu_si128((__m128i *)d, a);
        _mm_storeu_si128((__m128i *)(d + 16), b);
        _mm_storeu_si128((__m128i *)(d + 32), c);
        _mm_storeu_si128((__m128i *)(d + 48), e);
    }
    _mm_storeu_si128((__m128i *)start, h0);
    _mm_storeu_si128((__m128i *)(start + 16), h1);
    _mm_storeu_si128((__m128i *)(start + 32), h2);
    _mm_storeu_si128((__m128i *)(start + 48), h3);
}

/* AROUND_FROM bytes or more, apart: the first 64 bytes and the last 64
 * stored plainly, everything between 64 a turn to 64-byte boundaries of
 * the destination with non-temporal stores, then a fence - so that the
 * stores, which are weakly ordered, are all seen before anything stored
 * after the copy returns. */
static void forward_around(unsigned char *d, const unsigned char *s, size_t n)
{
    move_short(d, s, 64);
    __m128i t0 = _mm_loadu_si128((const __m128i *)(s + n - 64));
    __m128i t1 = _mm_loadu_si128((const __m128i *)(s + n - 48));
    __m128i t2 = _mm_loadu_si128((const __m128i *)(s + n - 32));
    __m128i t3 = _mm_loadu_si128((const __m128i *)(s + n - 16));
    unsigned char *end = d + n - 64;
    size_t skip = 64 - ((uintptr_t)d & 63);
    d += skip;
    s += skip;
    while (d + 64 <= end) {
        __m128i a = _mm_loadu_si128((const __m128i *)s);
        __m128i b = _mm_loadu_si128((const __m128i *)(s + 16));
        __m128i c = _mm_loadu_si128((const __m128i *)(s + 32));
        __m128i e = _mm_loadu_si128((const __m128i *)(s + 48));
        _mm_stream_si128((__m128i *)d, a);
        _mm_stream_si128((__m128i *)(d + 16), b);
        _mm_stream_si128((__m128i *)(d + 32), c);
        _mm_stream_si128((__m128i *)(d + 48), e);
        d += 64;
        s += 64;
    }
    _mm_sfence();
    /* What is left before the last 64, under 64 bytes, then the last 64. */
    move_short(d, s, (size_t)(end - d));
    _mm_storeu_si128((__m128i *)end, t0);
    _mm_storeu_si128((__m128i *)(end + 16), t1);
    _mm_storeu_si128((__m128i *)(end + 32), t2);
    _mm_storeu_si128((__m128i *)(end + 48), t3);
}

/* More than 64 bytes forwards, by whichever way is fastest here; `apart`:
 * the regions do not overlap at all, so the string instruction may be
 * used (memcpy's always, memmove's when they do not meet). */
static void forward(unsigned char *d, const unsigned char *s, size_t n, int apart)
{
    int have = features();
    if (apart && n >= AROUND_FROM) {
        forward_around(d, s, n);
        return;
    }
    if (apart && n >= REP_FROM && (have & ERMS)) {
        __asm__ volatile("rep movsb" : "+D"(d), "+S"(s), "+c"(n) : : "memory");
        return;
    }
    if (have & AVX2)
        forward_avx2(d, s, n);
    else
        forward_sse2(d, s, n);
}

void *memcpy(void *restrict to, const void *restrict from, size_t n)
{
    if (n <= 64)
        move_short(to, from, n);
    else
        forward(to, from, n, 1);
    return to;
}

void *memmove(void *to, const void *from, size_t n)
{
    unsigned char *d = to;
    const unsigned char *s = from;
    if (n <= 64) {
        move_short(d, s, n);
    } else if ((uintptr_t)d - (uintptr_t)s >= n) {
        /* The destination below the source, or past its end: forwards;
         * apart if it ends before the source starts, too. */
        forward(d, s, n, (uintptr_t)s - (uintptr_t)d >= n);
    } else {
        backward_sse2(d, s, n);
    }
    return to;
}

/* More than 64 bytes of `all` (the byte in every byte), 64 a turn, the
 * last 64 stored over whatever the turns left. */
static void set_sse2(unsigned char *d, __m128i all, size_t n)
{
    unsigned char *end = d + n - 64;
    while (d < end) {
        _mm_storeu_si128((__m128i *)d, all);
        _mm_storeu_si128((__m128i *)(d + 16), all);
        _mm_storeu_si128((__m128i *)(d + 32), all);
        _mm_storeu_si128((__m128i *)(d + 48), all);
        d += 64;
    }
    _mm_storeu_si128((__m128i *)end, all);
    _mm_storeu_si128((__m128i *)(end + 16), all);
    _mm_storeu_si128((__m128i *)(end + 32), all);
    _mm_storeu_si128((__m128i *)(end + 48), all);
}

/* AROUND_FROM bytes or more of `all`, as forward_around stores. */
static void set_around(unsigned char *d, __m128i all, size_t n)
{
    unsigned char *end = d + n - 64;
    _mm_storeu_si128((__m128i *)d, all);
    _mm_storeu_si128((__m128i *)(d + 16), all);
    _mm_storeu_si128((__m128i *)(d + 32), all);
    _mm_storeu_si128((__m128i *)(d + 48), all);
    d += 64 - ((uintptr_t)d & 63);
    while (d + 64 <= end) {
        _mm_stream_si128((__m128i *)d, all);
        _mm_stream_si128((__m128i *)(d + 16), all);
        _mm_stream_si128((__m128i *)(d + 32), all);
        _mm_stream_si128((__m128i *)(d + 48), all);
        d += 64;
    }
    _mm_sfence();
    /* The rest, under 128 bytes: the last 64 cover what the turns left. */
    _mm_storeu_si128((__m128i *)d, all);
    _mm_storeu_si128((__m128i *)(d + 16), all);
    _mm_storeu_si128((__m128i *)(d + 32), all);
    _mm_storeu_si128((__m128i *)(d + 48), all);
    _mm_storeu_si128((__m128i *)end, all);
    _mm_storeu_si128((__m128i *)(end + 16), all);
    _mm_storeu_si128((__m128i *)(end + 32), all);
    _mm_storeu_si128((__m128i *)(end + 48), all);
}

__attribute__((target("avx2"))) static void set_avx2(unsigned char *d, unsigned char byte, size_t n)
{
    __m256i all = _mm256_set1_epi8((char)byte);
    unsigned char *end = d + n - 64;
    while (d < end) {
        _mm256_storeu_si256((__m256i *)d, all);
        _mm256_storeu_si256((__m256i *)(d + 32), all);
        d += 64;
    }
    _mm256_storeu_si256((__m256i *)end, all);
    _mm256_storeu_si256((__m256i *)(end + 32), all);
}

void *memset(void *to, int c, size_t n)
{
    unsigned char *d = to;
    unsigned char byte = (unsigned char)c;
    if (n <= 64) {
        if (n >= 16) {
            __m128i all = _mm_set1_epi8((char)byte);
            _mm_storeu_si128((__m128i *)d, all);
            _mm_storeu_si128((__m128i *)(d + n - 16), all);
            if (n > 32) {
                _mm_storeu_si128((__m128i *)(d + 16), all);
                _mm_storeu_si128((__m128i *)(d + n - 32), all);
            }
        } else if (n >= 8) {
            uint64_t all = 0x0101010101010101ull * byte;
            *(u64_any *)d = all;
            *(u64_any *)(d + n - 8) = all;
        } else if (n >= 4) {
            uint32_t all = 0x01010101u * byte;
            *(u32_any *)d = all;
            *(u32_any *)(d + n - 4) = all;
        } else if (n >= 2) {
            uint16_t all = (uint16_t)(0x0101u * byte);
            *(u16_any *)d = all;
            *(u16_any *)(d + n - 2) = all;
        } else if (n) {
            *d = byte;
        }
        return to;
    }
    int have = features();
    if (n >= AROUND_FROM)
        set_around(d, _mm_set1_epi8((char)byte), n);
    else if (n >= REP_FROM && (have & ERMS))
        __asm__ volatile("rep stosb" : "+D"(d), "+c"(n) : "a"(byte) : "memory");
    else if (have & AVX2)
        set_avx2(d, byte, n);
    else
        set_sse2(d, _mm_set1_epi8((char)byte), n);
    return to;
}

/* strlen's turns of 128 bytes in AVX2's registers, from `block` (on a
 * 64-byte boundary, the string's start before it and no zero between):
 * the length. A turn starts on a 128-byte boundary - 64 bytes looked at
 * first if need be - so it never reaches into another page. */
__attribute__((target("avx2"), no_sanitize("address"))) static size_t length_avx2(const char *s, const char *block)
{
    __m256i zero = _mm256_setzero_si256();
    if ((uintptr_t)block & 64) {
        uint64_t found = (uint64_t)(unsigned)_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_load_si256((const __m256i *)block), zero))
                         | (uint64_t)(unsigned)_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_load_si256((const __m256i *)(block + 32)), zero)) << 32;
        if (found)
            return (size_t)(block - s) + (size_t)__builtin_ctzll(found);
        block += 64;
    }
    for (;;) {
        __m256i a = _mm256_load_si256((const __m256i *)block);
        __m256i b = _mm256_load_si256((const __m256i *)(block + 32));
        __m256i c = _mm256_load_si256((const __m256i *)(block + 64));
        __m256i d = _mm256_load_si256((const __m256i *)(block + 96));
        __m256i least = _mm256_min_epu8(_mm256_min_epu8(a, b), _mm256_min_epu8(c, d));
        if (_mm256_movemask_epi8(_mm256_cmpeq_epi8(least, zero))) {
            uint64_t low = (uint64_t)(unsigned)_mm256_movemask_epi8(_mm256_cmpeq_epi8(a, zero))
                           | (uint64_t)(unsigned)_mm256_movemask_epi8(_mm256_cmpeq_epi8(b, zero)) << 32;
            if (low)
                return (size_t)(block - s) + (size_t)__builtin_ctzll(low);
            uint64_t high = (uint64_t)(unsigned)_mm256_movemask_epi8(_mm256_cmpeq_epi8(c, zero))
                            | (uint64_t)(unsigned)_mm256_movemask_epi8(_mm256_cmpeq_epi8(d, zero)) << 32;
            return (size_t)(block - s) + 64 + (size_t)__builtin_ctzll(high);
        }
        block += 128;
    }
}

/* strlen reads whole aligned 16-byte blocks, some bytes past the
 * string's end within its block - never into another page. A checker of
 * every byte read (the host test's AddressSanitizer) would call that an
 * overflow, so it is told not to look. */
__attribute__((no_sanitize("address"))) size_t strlen(const char *s)
{
    const char *block = (const char *)((uintptr_t)s & ~(uintptr_t)15);
    __m128i zero = _mm_setzero_si128();
    /* The first block, the bytes before the string's start shifted out. */
    unsigned mask = (unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_load_si128((const __m128i *)block), zero));
    mask >>= (uintptr_t)s & 15;
    if (mask)
        return (size_t)__builtin_ctz(mask);
    block += 16;
    /* To a 64-byte boundary, a block at a time. */
    while ((uintptr_t)block & 63) {
        mask = (unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(_mm_load_si128((const __m128i *)block), zero));
        if (mask)
            return (size_t)(block - s) + (size_t)__builtin_ctz(mask);
        block += 16;
    }
    /* Then 64 bytes a turn - 128 in AVX2's registers where there are
     * some: the smallest byte of the blocks is zero if any of theirs is. */
    if (features() & AVX2)
        return length_avx2(s, block);
    for (;;) {
        __m128i a = _mm_load_si128((const __m128i *)block);
        __m128i b = _mm_load_si128((const __m128i *)(block + 16));
        __m128i c = _mm_load_si128((const __m128i *)(block + 32));
        __m128i d = _mm_load_si128((const __m128i *)(block + 48));
        __m128i least = _mm_min_epu8(_mm_min_epu8(a, b), _mm_min_epu8(c, d));
        if (_mm_movemask_epi8(_mm_cmpeq_epi8(least, zero))) {
            uint64_t found = (uint64_t)(unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(a, zero))
                             | (uint64_t)(unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(b, zero)) << 16
                             | (uint64_t)(unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(c, zero)) << 32
                             | (uint64_t)(unsigned)_mm_movemask_epi8(_mm_cmpeq_epi8(d, zero)) << 48;
            return (size_t)(block - s) + (size_t)__builtin_ctzll(found);
        }
        block += 64;
    }
}

#else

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

size_t strlen(const char *s)
{
    const char *at = s;
    while (*at)
        at++;
    return (size_t)(at - s);
}

#endif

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
