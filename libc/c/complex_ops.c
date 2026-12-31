/* complex_ops.c - what clang calls for `z * w` and `z / w` of complex
 * numbers when no instruction does it (J86, for complex.h):
 *
 *   __mulsc3 __muldc3   float and double multiplication, both CPUs
 *   __divsc3 __divdc3   float and double division, both CPUs
 *   __mulxc3 __divxc3   the x87's 80-bit long double, on the PC
 *   __multc3 __divtc3   IEEE's 128-bit long double, on AArch64
 *
 * The Rust half's support library has float's and double's
 * multiplication, and nothing else of these: until J86 a C program
 * dividing two complex numbers did not link. Its multiplication is here
 * too, so that the library does not keep the member of it that has them
 * (tools/thin-archive.py): that member has AArch64's quad multiplication
 * as well, which needs helpers the PC does not have, and the TCC test,
 * which links the Rust half whole, could not link it.
 *
 * Each is the C standard's own (C11 Annex G.5.1, _Cmultd and _Cdivd), as
 * compiler-rt and libgcc have them: the plain formula, and only when
 * both parts of it come out NaN, a second look for an infinity that the
 * formula turned into NaN - an infinite operand makes an infinite result,
 * and dividing by zero or by infinity does what C says. Division scales
 * the divisor by a power of two first, so its square neither overflows
 * nor underflows. One template, for each type. */

#include <math.h>

/* Multiplication: T the type, S the suffix of its math.h functions. */
#define MULTIPLY(NAME, T, S)                                                            \
    T _Complex NAME(T a, T b, T c, T d)                                                 \
    {                                                                                   \
        T ac = a * c, bd = b * d, ad = a * d, bc = b * c;                               \
        T x = ac - bd, y = ad + bc;                                                     \
        if (isnan(x) && isnan(y)) {                                                     \
            int again = 0;                                                              \
            if (isinf(a) || isinf(b)) {                                                 \
                a = copysign##S(isinf(a) ? (T)1 : (T)0, a);                             \
                b = copysign##S(isinf(b) ? (T)1 : (T)0, b);                             \
                if (isnan(c))                                                           \
                    c = copysign##S((T)0, c);                                           \
                if (isnan(d))                                                           \
                    d = copysign##S((T)0, d);                                           \
                again = 1;                                                              \
            }                                                                           \
            if (isinf(c) || isinf(d)) {                                                 \
                c = copysign##S(isinf(c) ? (T)1 : (T)0, c);                             \
                d = copysign##S(isinf(d) ? (T)1 : (T)0, d);                             \
                if (isnan(a))                                                           \
                    a = copysign##S((T)0, a);                                           \
                if (isnan(b))                                                           \
                    b = copysign##S((T)0, b);                                           \
                again = 1;                                                              \
            }                                                                           \
            if (!again && (isinf(ac) || isinf(bd) || isinf(ad) || isinf(bc))) {         \
                /* A product overflowed: the answer is infinite. */                     \
                if (isnan(a))                                                           \
                    a = copysign##S((T)0, a);                                           \
                if (isnan(b))                                                           \
                    b = copysign##S((T)0, b);                                           \
                if (isnan(c))                                                           \
                    c = copysign##S((T)0, c);                                           \
                if (isnan(d))                                                           \
                    d = copysign##S((T)0, d);                                           \
                again = 1;                                                              \
            }                                                                           \
            if (again) {                                                                \
                x = (T)INFINITY * (a * c - b * d);                                      \
                y = (T)INFINITY * (a * d + b * c);                                      \
            }                                                                           \
        }                                                                               \
        union {                                                                         \
            T _Complex z;                                                               \
            T part[2];                                                                  \
        } result = {.part = {x, y}};                                                    \
        return result.z;                                                                \
    }

#define DIVIDE(NAME, T, S)                                                              \
    T _Complex NAME(T a, T b, T c, T d)                                                 \
    {                                                                                   \
        int scale = 0;                                                                  \
        T logbw = logb##S(fmax##S(fabs##S(c), fabs##S(d)));                             \
        if (isfinite(logbw)) {                                                          \
            scale = (int)logbw;                                                         \
            c = scalbn##S(c, -scale);                                                   \
            d = scalbn##S(d, -scale);                                                   \
        }                                                                               \
        T denominator = c * c + d * d;                                                  \
        T x = scalbn##S((a * c + b * d) / denominator, -scale);                         \
        T y = scalbn##S((b * c - a * d) / denominator, -scale);                         \
        if (isnan(x) && isnan(y)) {                                                     \
            if (denominator == (T)0 && (!isnan(a) || !isnan(b))) {                      \
                x = copysign##S((T)INFINITY, c) * a;                                    \
                y = copysign##S((T)INFINITY, c) * b;                                    \
            } else if ((isinf(a) || isinf(b)) && isfinite(c) && isfinite(d)) {         \
                a = copysign##S(isinf(a) ? (T)1 : (T)0, a);                             \
                b = copysign##S(isinf(b) ? (T)1 : (T)0, b);                             \
                x = (T)INFINITY * (a * c + b * d);                                      \
                y = (T)INFINITY * (b * c - a * d);                                      \
            } else if (isinf(logbw) && logbw > (T)0 && isfinite(a) && isfinite(b)) {    \
                c = copysign##S(isinf(c) ? (T)1 : (T)0, c);                             \
                d = copysign##S(isinf(d) ? (T)1 : (T)0, d);                             \
                x = (T)0 * (a * c + b * d);                                             \
                y = (T)0 * (b * c - a * d);                                             \
            }                                                                           \
        }                                                                               \
        union {                                                                         \
            T _Complex z;                                                               \
            T part[2];                                                                  \
        } result = {.part = {x, y}};                                                    \
        return result.z;                                                                \
    }

MULTIPLY(__mulsc3, float, f)
MULTIPLY(__muldc3, double, )
DIVIDE(__divsc3, float, f)
DIVIDE(__divdc3, double, )

#if defined(__x86_64__) || defined(__i386__)
MULTIPLY(__mulxc3, long double, l)
DIVIDE(__divxc3, long double, l)
#elif defined(__aarch64__) || defined(__riscv) || defined(__loongarch64) || defined(__s390x__) || defined(__mips64) || (defined(__sparc__) && defined(__arch64__))
MULTIPLY(__multc3, long double, l)
DIVIDE(__divtc3, long double, l)
#elif __LDBL_MANT_DIG__ == 53 && __SIZEOF_LONG_DOUBLE__ == 8
/* PowerPC64 (k171-2) and ARMv7 (k175-armv7-2): long double is double -
 * its complex numbers are double's, multiplied and divided by __muldc3
 * and __divdc3 above. */
#else
#error "complex_ops.c: which long double? (docs/port-contract.md)"
#endif
