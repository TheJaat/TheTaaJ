/* float.c - text into floating-point numbers, and scaling by powers
 * of two, and the absolute value: strtod, strtof, strtold, atof;
 * ldexp, ldexpf, ldexpl; fabs, fabsf, fabsl.
 *
 * Finding the double nearest to some decimal text is done in the Rust
 * half (libc/src/system.rs), by Rust's own correctly rounded parser,
 * which hands back the number's bits as an integer. That is because
 * the Rust half is built without floating-point registers and would
 * return a double where C does not look for one; an integer comes back
 * the same way from both. Here the bits become a double again. */

#include <errno.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "u128.h"

uint64_t __taaj_parse_double(const char *text, char **end);
uint32_t __taaj_parse_float(const char *text, char **end);

/* Hexadecimal floating point (C99): "0x1.8p3" is 1.5 times 2^3, exactly
 * - binary digits written four at a time, so it can say any double to
 * the bit, which printf's %a prints (J33). Rust's parser, which does the
 * decimal ones, does not read them; this does.
 *
 * The digits go into a 128-bit integer (beyond that, only whether any
 * was not zero is kept: the sticky bit), then are rounded once - to
 * nearest, ties to even - to the type's precision, a subnormal's
 * included, and scaled by its power of two exactly. */
struct hex {
    int negative;
    u128 digits;
    long exponent; /* the value is digits * 2^exponent */
    int sticky;    /* a non-zero digit beyond what `digits` holds */
    const char *end;
};

static int hex_digit(char c)
{
    if (c >= '0' && c <= '9')
        return c - '0';
    if (c >= 'a' && c <= 'f')
        return c - 'a' + 10;
    if (c >= 'A' && c <= 'F')
        return c - 'A' + 10;
    return -1;
}

/* Whether `text` is a hexadecimal float, and if so what it says. */
static int read_hex(const char *text, struct hex *h)
{
    const char *at = text;
    while (*at == ' ' || (*at >= '\t' && *at <= '\r'))
        at++;
    h->negative = *at == '-';
    if (*at == '-' || *at == '+')
        at++;
    if (at[0] != '0' || (at[1] != 'x' && at[1] != 'X'))
        return 0;
    at += 2;
    h->digits = u128_of(0);
    h->exponent = 0;
    h->sticky = 0;
    int seen = 0, point = 0;
    for (;; at++) {
        if (*at == '.' && !point) {
            point = 1;
            continue;
        }
        int d = hex_digit(*at);
        if (d < 0)
            break;
        seen = 1;
        if (u128_is_zero(u128_shr(h->digits, 120))) {
            h->digits = u128_or(u128_shl(h->digits, 4), u128_of((unsigned)d));
            if (point)
                h->exponent -= 4;
        } else {
            h->sticky |= d != 0;
            if (!point)
                h->exponent += 4;
        }
    }
    if (!seen)
        return 0; /* "0x" alone: the 0 is the number, as the caller reads it */
    if (*at == 'p' || *at == 'P') {
        const char *p = at + 1;
        int minus = *p == '-';
        if (*p == '-' || *p == '+')
            p++;
        if (*p >= '0' && *p <= '9') {
            long e = 0;
            for (; *p >= '0' && *p <= '9'; p++)
                if (e < 100000)
                    e = e * 10 + (*p - '0');
            h->exponent += minus ? -e : e;
            at = p;
        }
    }
    h->end = at;
    return 1;
}

/* `h` rounded to `precision` bits, the last of them worth at least
 * 2^lowest (a subnormal's): *mantissa times 2^*exponent. 0 if it is 0. */
static int round_hex(const struct hex *h, int precision, long lowest, u128 *mantissa, long *exponent)
{
    u128 m = h->digits;
    if (u128_is_zero(m))
        return 0;
    int length = u128_top(m) + 1;
    long e = h->exponent;
    long drop = length - precision;
    if (e + drop < lowest)
        drop = lowest - e;
    if (drop > 0) {
        int sticky = h->sticky;
        int half;
        u128 kept;
        if (drop >= 128) {
            /* m is not 0: past 128, all of it is below the half. */
            sticky |= drop > 128 ? 1 : !u128_is_zero(u128_low(m, 127));
            half = drop == 128 ? u128_bit(m, 127) : 0;
            kept = u128_of(0);
        } else {
            kept = u128_shr(m, (int)drop);
            half = u128_bit(m, (int)drop - 1);
            sticky |= !u128_is_zero(u128_low(m, (int)drop - 1));
        }
        if (half && (sticky || u128_bit(kept, 0)))
            kept = u128_add1(kept);
        m = kept;
        e += drop;
    }
    *mantissa = m;
    *exponent = e;
    return 1;
}

static double hex_double(const struct hex *h)
{
    u128 m;
    long e;
    double value = 0;
    if (round_hex(h, 53, -1074, &m, &e)) {
        value = ldexp((double)u128_lo(m), e > 5000 ? 5000 : (int)e);
        if (value == 0 || value - value != 0 || value < 0x1p-1022)
            errno = ERANGE; /* overflowed, or below the normal range */
    }
    return h->negative ? -value : value;
}

double strtod(const char *text, char **end)
{
    struct hex h;
    if (read_hex(text, &h)) {
        if (end)
            *end = (char *)h.end;
        return hex_double(&h);
    }
    uint64_t bits = __taaj_parse_double(text, end);
    double value;
    memcpy(&value, &bits, sizeof value);
    return value;
}

float strtof(const char *text, char **end)
{
    struct hex h;
    if (read_hex(text, &h)) {
        if (end)
            *end = (char *)h.end;
        u128 m;
        long e;
        float value = 0;
        if (round_hex(&h, 24, -149, &m, &e)) {
            value = (float)ldexp((double)u128_lo(m), e > 5000 ? 5000 : (int)e);
            if (value == 0 || value - value != 0 || value < 0x1p-126f)
                errno = ERANGE;
        }
        return h.negative ? -value : value;
    }
    uint32_t bits = __taaj_parse_float(text, end);
    float value;
    memcpy(&value, &bits, sizeof value);
    return value;
}

/* Decimal text to the nearest long double (J33's second half). Rust's
 * parser stops at double, so this reads the digits itself, exactly:
 *
 *   - the digits become one big integer D, in 32-bit limbs; the text says
 *     D times 10^k. Past the first 12000 significant digits only whether
 *     any was not zero is kept (sticky): a number exactly halfway between
 *     two long doubles never has more digits than that (the longest, a
 *     subnormal's, has about 11 500), so the rest can only say which side
 *     of it the text is - and sticky says that;
 *   - k >= 0: D times 10^k, exactly;
 *   - k < 0: D, shifted left until the quotient will have more bits than
 *     the long double keeps, divided by 10^-k - by 10^9 at a time, each
 *     remainder that is not 0 making sticky;
 *   - the top 128 bits of that and sticky go to round_hex, as hexadecimal
 *     text does: rounded once, to nearest, ties to even, a subnormal's
 *     precision included. */
#define DECIMAL_DIGITS_KEPT 12000
#define BIG_LIMBS 1900

struct big {
    uint32_t limb[BIG_LIMBS]; /* the least significant first */
    int used;
};

/* b = b * factor + add (a b of 0 becomes add). */
static void big_multiply_add(struct big *b, uint32_t factor, uint32_t add)
{
    uint64_t carry = add;
    for (int i = 0; i < b->used; i++) {
        uint64_t value = (uint64_t)b->limb[i] * factor + carry;
        b->limb[i] = (uint32_t)value;
        carry = value >> 32;
    }
    if (carry && b->used < BIG_LIMBS)
        b->limb[b->used++] = (uint32_t)carry;
}

/* b = b / by; the remainder returned. */
static uint32_t big_divide(struct big *b, uint32_t by)
{
    uint64_t rest = 0;
    for (int i = b->used - 1; i >= 0; i--) {
        uint64_t value = rest << 32 | b->limb[i];
        b->limb[i] = (uint32_t)(value / by);
        rest = value % by;
    }
    while (b->used > 0 && b->limb[b->used - 1] == 0)
        b->used--;
    return (uint32_t)rest;
}

/* b = b * 2^shift. */
static void big_shift_left(struct big *b, long shift)
{
    int whole = (int)(shift / 32), part = (int)(shift % 32);
    if (b->used == 0)
        return;
    if (b->used + whole + 1 > BIG_LIMBS)
        whole = BIG_LIMBS - b->used - 1; /* cannot happen: the bounds below */
    memmove(b->limb + whole, b->limb, (size_t)b->used * sizeof b->limb[0]);
    memset(b->limb, 0, (size_t)whole * sizeof b->limb[0]);
    b->used += whole;
    if (part) {
        uint32_t carry = 0;
        for (int i = whole; i < b->used; i++) {
            uint32_t next = b->limb[i] >> (32 - part);
            b->limb[i] = b->limb[i] << part | carry;
            carry = next;
        }
        if (carry)
            b->limb[b->used++] = carry;
    }
}

static long big_bits(const struct big *b)
{
    if (b->used == 0)
        return 0;
    return (long)(b->used - 1) * 32 + (32 - __builtin_clz(b->limb[b->used - 1]));
}

/* The top 128 bits of b into h->digits, and h->exponent += the bits
 * below them, which make sticky if any is 1. */
static void big_top(const struct big *b, struct hex *h)
{
    long bits = big_bits(b);
    long below = bits > 128 ? bits - 128 : 0;
    u128 top = u128_of(0);
    for (long bit = bits - 1; bit >= below; bit--)
        top = u128_or(u128_shl(top, 1), u128_of(b->limb[bit / 32] >> (bit % 32) & 1));
    for (long i = 0; i < below / 32 && !h->sticky; i++)
        h->sticky = b->limb[i] != 0;
    if (below % 32 && (b->limb[below / 32] & ((UINT32_C(1) << (below % 32)) - 1)))
        h->sticky = 1;
    h->digits = top;
    h->exponent += below;
}

/* Whether `text` is a decimal number; if so its value as top bits,
 * exponent and sticky in h, or 0 with *huge 1 (too big) or -1 (too small
 * to be anything but 0). */
static int read_decimal(const char *text, struct hex *h, int *huge, struct big *b)
{
    const char *at = text;
    while (*at == ' ' || (*at >= '\t' && *at <= '\r'))
        at++;
    h->negative = *at == '-';
    if (*at == '-' || *at == '+')
        at++;
    if (!(*at >= '0' && *at <= '9') && !(at[0] == '.' && at[1] >= '0' && at[1] <= '9'))
        return 0;
    b->used = 0;
    h->digits = u128_of(0);
    h->exponent = 0;
    h->sticky = 0;
    *huge = 0;
    long k = 0;          /* the value is D * 10^k */
    long significant = 0; /* digits in D, from its first that is not 0 */
    uint32_t chunk = 0, scale = 1;
    int point = 0;
    for (;; at++) {
        if (*at == '.' && !point) {
            point = 1;
            continue;
        }
        if (!(*at >= '0' && *at <= '9'))
            break;
        int digit = *at - '0';
        if (significant == 0 && digit == 0) {
            if (point)
                k--;
            continue;
        }
        if (significant < DECIMAL_DIGITS_KEPT) {
            chunk = chunk * 10 + (uint32_t)digit;
            scale *= 10;
            if (scale == 1000000000) {
                big_multiply_add(b, scale, chunk);
                chunk = 0;
                scale = 1;
            }
            significant++;
            if (point)
                k--;
        } else {
            h->sticky |= digit != 0;
            if (!point)
                k++;
        }
    }
    if (scale > 1) {
        big_multiply_add(b, scale, chunk);
    }
    if (*at == 'e' || *at == 'E') {
        const char *e = at + 1;
        int minus = *e == '-';
        if (*e == '-' || *e == '+')
            e++;
        if (*e >= '0' && *e <= '9') {
            long exponent = 0;
            for (; *e >= '0' && *e <= '9'; e++)
                if (exponent < 1000000)
                    exponent = exponent * 10 + (*e - '0');
            k += minus ? -exponent : exponent;
            at = e;
        }
    }
    h->end = at;
    if (b->used == 0)
        return 1; /* 0 */
    /* The value is between 10^(significant + k - 1) and 10^(significant
     * + k). The largest long double is below 1.2 * 10^4932 and the
     * smallest above 3.6 * 10^-4951 (x87) or 6.4 * 10^-4966 (AArch64):
     * past these bounds there is nothing to compute. */
    long magnitude = significant + k;
    if (magnitude > 4934) {
        *huge = 1;
        return 1;
    }
    if (magnitude < -4970) {
        *huge = -1;
        return 1;
    }
    if (k >= 0) {
        for (; k >= 9; k -= 9)
            big_multiply_add(b, 1000000000, 0);
        for (; k > 0; k--)
            big_multiply_add(b, 10, 0);
        big_top(b, h);
        return 1;
    }
    /* 10^-k has at most -k * log2(10) + 1 bits: shift D so that the
     * quotient has at least 116 - more than any long double's 113 and
     * the two bits rounding looks at. 3.3219 > log2(10). */
    long divisions = -k;
    long shift = 116 + 1 + divisions * 33220 / 10000 + 1 - big_bits(b);
    if (shift < 0)
        shift = 0;
    big_shift_left(b, shift);
    for (; divisions >= 9; divisions -= 9)
        h->sticky |= big_divide(b, 1000000000) != 0;
    uint32_t last = 1;
    for (; divisions > 0; divisions--)
        last *= 10;
    if (last > 1)
        h->sticky |= big_divide(b, last) != 0;
    h->exponent = -shift;
    big_top(b, h);
    return 1;
}

#if defined(__x86_64__) || defined(__i386__)
#define LONG_DOUBLE_PRECISION 64
#define LONG_DOUBLE_LOWEST (-16445L)
#elif __LDBL_MANT_DIG__ == 53 && __SIZEOF_LONG_DOUBLE__ == 8
/* PowerPC64 (k171-2) and ARMv7 (k175-armv7-2): long double is double -
 * strtod's limits. */
#define LONG_DOUBLE_PRECISION 53
#define LONG_DOUBLE_LOWEST (-1074L)
#else
#define LONG_DOUBLE_PRECISION 113
#define LONG_DOUBLE_LOWEST (-16494L)
#endif

/* h, rounded to the long double's own precision - the x87's 64 bits on
 * the PC, 113 on AArch64 - with errno ERANGE if that is 0 or infinite. */
static long double hex_long_double(const struct hex *h)
{
    u128 m;
    long e;
    long double value = 0;
    if (round_hex(h, LONG_DOUBLE_PRECISION, LONG_DOUBLE_LOWEST, &m, &e)) {
        /* m has at most the precision's bits: exact as a long double. */
        long double mantissa = (long double)u128_hi(m) * 0x1p64L + (long double)u128_lo(m);
        value = ldexpl(mantissa, e > 40000 ? 40000 : (int)e);
        if (value == 0 || value - value != 0)
            errno = ERANGE;
    }
    return h->negative ? -value : value;
}

/* Hexadecimal and decimal text exactly, to the long double's precision;
 * infinities and NaNs as strtod reads them. */
long double strtold(const char *text, char **end)
{
    struct hex h;
    if (read_hex(text, &h)) {
        if (end)
            *end = (char *)h.end;
        return hex_long_double(&h);
    }
    /* 7.6 KiB of limbs: on the stack, so two threads can read numbers
     * at once. */
    struct big b;
    int huge;
    if (read_decimal(text, &h, &huge, &b)) {
        if (end)
            *end = (char *)h.end;
        if (huge) {
            errno = ERANGE;
            long double value = huge > 0 ? (long double)INFINITY : 0.0L;
            return h.negative ? -value : value;
        }
        return hex_long_double(&h);
    }
    return strtod(text, end);
}

double atof(const char *text)
{
    return strtod(text, NULL);
}

/* x times 2 to the power n. Multiplying by a power of two only changes
 * the exponent, so it is exact - until the result is too big (it
 * becomes infinite) or so small that bits fall off the bottom. The
 * power is applied in steps that each fit in the type, so that 2^n
 * itself never overflows on the way: ldexp(0x1p-1074, 2000) is 2^926,
 * though 2^2000 is not a double. */
long double ldexpl(long double x, int n)
{
    while (n > 1000) {
        x *= 0x1p1000L;
        n -= 1000;
        if (x == 0 || isnan(x) || isinf(x))
            return x; /* 0, NaN or infinite: scaling changes nothing more
                       * (asked without arithmetic: inf - inf is "invalid") */
    }
    while (n < -1000) {
        x *= 0x1p-1000L;
        n += 1000;
        if (x == 0 || isnan(x) || isinf(x))
            return x;
    }
    long double power = 1;
    long double step = n < 0 ? 0.5L : 2.0L;
    for (int k = n < 0 ? -n : n; k > 0; k >>= 1) {
        if (k & 1)
            power *= step;
        step *= step;
    }
    return x * power;
}

double ldexp(double x, int n)
{
    if (n > 2200)
        n = 2200; /* enough to make anything but 0 infinite */
    if (n < -2200)
        n = -2200;
    return (double)ldexpl(x, n);
}

float ldexpf(float x, int n)
{
    return (float)ldexp(x, n);
}

/* The absolute value: the number with its sign bit cleared - which is
 * also right for -0.0 (it gives 0.0) and keeps a NaN a NaN, where
 * "x < 0 ? -x : x" gets both wrong. Clang never calls these (math.h
 * turns them into its built-ins); TCC does. The parentheses round the
 * names keep math.h's macros from expanding here. */
double (fabs)(double x)
{
    uint64_t b;
    memcpy(&b, &x, sizeof b);
    b &= ~(UINT64_C(1) << 63);
    memcpy(&x, &b, sizeof b);
    return x;
}

float (fabsf)(float x)
{
    uint32_t b;
    memcpy(&b, &x, sizeof b);
    b &= ~(UINT32_C(1) << 31);
    memcpy(&x, &b, sizeof b);
    return x;
}

/* A long double is the x87's 80-bit number on the PC, its sign in the
 * top bit of byte 9 (the rest of the 16 bytes - 12 on i686 - are
 * padding), and a 128-bit number on AArch64, its sign in the top bit of
 * byte 15 - of byte 0 on a big-endian CPU (s390x, K172). */
#if defined(__x86_64__) || defined(__i386__)
#define LONG_DOUBLE_SIGN_BYTE 9
#elif __LDBL_MANT_DIG__ == 53 && __SIZEOF_LONG_DOUBLE__ == 8 && __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
/* PowerPC64 little-endian (k171-2) and ARMv7 (k175-armv7-2): a
 * double's 8 bytes. */
#define LONG_DOUBLE_SIGN_BYTE 7
#elif __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
#define LONG_DOUBLE_SIGN_BYTE 0
#else
#define LONG_DOUBLE_SIGN_BYTE 15
#endif

long double (fabsl)(long double x)
{
    unsigned char b[sizeof x];
    memcpy(b, &x, sizeof x);
    b[LONG_DOUBLE_SIGN_BYTE] &= 0x7f;
    memcpy(&x, b, sizeof x);
    return x;
}
