/* u128.h - a 128-bit unsigned number, for format.c and float.c: printf's
 * %a and exact long double, strtod's hexadecimal and strtold's.
 *
 * clang and gcc have one (unsigned __int128) and it is that. tcc has
 * none, and the TCC test builds this library with it, so there it is two
 * 64-bit halves and these functions do by hand what the operators do.
 * -DTAAJ_NO_INT128 asks for the halves with any compiler: `make
 * libc-test` builds both files that way too, and checks them against the
 * host's printf and strtold as it checks the usual build.
 *
 * Shifts are by 0 to 127; u128_low(a, n) keeps the low n bits, n 0 to
 * 128; u128_top(a), a not 0, is the highest bit that is 1. */
#ifndef TAAJ_U128_H
#define TAAJ_U128_H

#include <stdint.h>

#if defined(__SIZEOF_INT128__) && !defined(TAAJ_NO_INT128)

typedef unsigned __int128 u128;

static inline u128 u128_make(uint64_t hi, uint64_t lo) { return (u128)hi << 64 | lo; }
static inline u128 u128_of(uint64_t value) { return value; }
static inline uint64_t u128_hi(u128 a) { return (uint64_t)(a >> 64); }
static inline uint64_t u128_lo(u128 a) { return (uint64_t)a; }
static inline u128 u128_shl(u128 a, int n) { return a << n; }
static inline u128 u128_shr(u128 a, int n) { return a >> n; }
static inline u128 u128_or(u128 a, u128 b) { return a | b; }
static inline int u128_is_zero(u128 a) { return a == 0; }
static inline int u128_cmp(u128 a, u128 b) { return a < b ? -1 : a > b; }
static inline u128 u128_add1(u128 a) { return a + 1; }
static inline int u128_bit(u128 a, int n) { return (int)(a >> n & 1); }
static inline u128 u128_low(u128 a, int n) { return n >= 128 ? a : a & (((u128)1 << n) - 1); }
static inline int u128_top(u128 a)
{
    int top = 127;
    while (!(a >> top & 1))
        top--;
    return top;
}
/* *a divided by `by`; the remainder returned. */
static inline uint32_t u128_divide(u128 *a, uint32_t by)
{
    uint32_t rest = (uint32_t)(*a % by);
    *a /= by;
    return rest;
}

#else

typedef struct {
    uint64_t hi, lo;
} u128;

static inline u128 u128_make(uint64_t hi, uint64_t lo)
{
    u128 r;
    r.hi = hi;
    r.lo = lo;
    return r;
}
static inline u128 u128_of(uint64_t value) { return u128_make(0, value); }
static inline uint64_t u128_hi(u128 a) { return a.hi; }
static inline uint64_t u128_lo(u128 a) { return a.lo; }
static inline u128 u128_shl(u128 a, int n)
{
    if (n == 0)
        return a;
    if (n < 64)
        return u128_make(a.hi << n | a.lo >> (64 - n), a.lo << n);
    return u128_make(a.lo << (n - 64), 0);
}
static inline u128 u128_shr(u128 a, int n)
{
    if (n == 0)
        return a;
    if (n < 64)
        return u128_make(a.hi >> n, a.lo >> n | a.hi << (64 - n));
    return u128_make(0, a.hi >> (n - 64));
}
static inline u128 u128_or(u128 a, u128 b) { return u128_make(a.hi | b.hi, a.lo | b.lo); }
static inline int u128_is_zero(u128 a) { return a.hi == 0 && a.lo == 0; }
static inline int u128_cmp(u128 a, u128 b)
{
    if (a.hi != b.hi)
        return a.hi < b.hi ? -1 : 1;
    return a.lo < b.lo ? -1 : a.lo > b.lo;
}
static inline u128 u128_add1(u128 a) { return u128_make(a.hi + (a.lo == UINT64_MAX), a.lo + 1); }
static inline int u128_bit(u128 a, int n) { return (int)((n < 64 ? a.lo >> n : a.hi >> (n - 64)) & 1); }
static inline uint64_t u128_mask(int n) { return n <= 0 ? 0 : n >= 64 ? UINT64_MAX : (UINT64_MAX >> (64 - n)); }
static inline u128 u128_low(u128 a, int n)
{
    if (n >= 128)
        return a;
    if (n >= 64)
        return u128_make(a.hi & u128_mask(n - 64), a.lo);
    return u128_make(0, a.lo & u128_mask(n));
}
static inline int u128_top(u128 a)
{
    int top = 127;
    while (!u128_bit(a, top))
        top--;
    return top;
}
/* *a divided by `by`: long division, 32 bits at a time, so each step's
 * number fits in 64. The remainder returned. */
static inline uint32_t u128_divide(u128 *a, uint32_t by)
{
    uint32_t part[4] = {(uint32_t)(a->hi >> 32), (uint32_t)a->hi, (uint32_t)(a->lo >> 32), (uint32_t)a->lo};
    uint64_t rest = 0;
    for (int i = 0; i < 4; i++) {
        uint64_t value = rest << 32 | part[i];
        part[i] = (uint32_t)(value / by);
        rest = value % by;
    }
    *a = u128_make((uint64_t)part[0] << 32 | part[1], (uint64_t)part[2] << 32 | part[3]);
    return (uint32_t)rest;
}

#endif

#endif
