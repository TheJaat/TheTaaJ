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
    unsigned __int128 digits;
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
    h->digits = 0;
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
        if (h->digits >> 120 == 0) {
            h->digits = h->digits << 4 | (unsigned)d;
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
static int round_hex(const struct hex *h, int precision, long lowest, unsigned __int128 *mantissa, long *exponent)
{
    unsigned __int128 m = h->digits;
    if (m == 0)
        return 0;
    int length = 128;
    while (!(m >> (length - 1) & 1))
        length--;
    long e = h->exponent;
    long drop = length - precision;
    if (e + drop < lowest)
        drop = lowest - e;
    if (drop > 0) {
        int sticky = h->sticky;
        unsigned __int128 half, rest, kept;
        if (drop >= 128) {
            sticky |= drop > 128 ? m != 0 : (m & (((unsigned __int128)1 << 127) - 1)) != 0;
            half = drop == 128 ? m >> 127 & 1 : 0;
            kept = 0;
            rest = 0;
        } else {
            kept = m >> drop;
            half = m >> (drop - 1) & 1;
            rest = m & ((((unsigned __int128)1) << (drop - 1)) - 1);
        }
        sticky |= rest != 0;
        if (half && (sticky || (kept & 1)))
            kept++;
        m = kept;
        e += drop;
    }
    *mantissa = m;
    *exponent = e;
    return 1;
}

static double hex_double(const struct hex *h)
{
    unsigned __int128 m;
    long e;
    double value = 0;
    if (round_hex(h, 53, -1074, &m, &e)) {
        value = ldexp((double)(uint64_t)m, e > 5000 ? 5000 : (int)e);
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
        unsigned __int128 m;
        long e;
        float value = 0;
        if (round_hex(&h, 24, -149, &m, &e)) {
            value = (float)ldexp((double)(uint64_t)m, e > 5000 ? 5000 : (int)e);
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

/* Hexadecimal text exactly, to the long double's precision. Decimal text
 * still through the nearest double: exact for anything a double holds,
 * but not the nearest long double to text with more digits than a double
 * keeps (17) - the other half of J33, which needs big-number arithmetic. */
long double strtold(const char *text, char **end)
{
    /* Hexadecimal: to the long double's own precision - the x87's 64 bits
     * on the PC, 113 on AArch64. */
    struct hex h;
    if (read_hex(text, &h)) {
        if (end)
            *end = (char *)h.end;
#if defined(__x86_64__)
        const int precision = 64;
        const long lowest = -16445;
#else
        const int precision = 113;
        const long lowest = -16494;
#endif
        unsigned __int128 m;
        long e;
        long double value = 0;
        if (round_hex(&h, precision, lowest, &m, &e)) {
            /* m has at most `precision` bits: exact as a long double. */
            long double mantissa = (long double)(uint64_t)(m >> 64) * 0x1p64L + (long double)(uint64_t)m;
            value = ldexpl(mantissa, e > 40000 ? 40000 : (int)e);
            if (value == 0 || value - value != 0)
                errno = ERANGE;
        }
        return h.negative ? -value : value;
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
 * top bit of byte 9 (the rest of the 16 bytes are padding), and a
 * 128-bit number on AArch64, its sign in the top bit of byte 15. */
#if defined(__x86_64__)
#define LONG_DOUBLE_SIGN_BYTE 9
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
