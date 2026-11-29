/* complex_test.c - complex_ops.c against compiler-rt, on the host (J86).
 *
 * compiler-rt's __divdc3 and the rest are the same C11 Annex G
 * algorithm, so every answer must be the same to the bit: the host's
 * clang brings them (libclang_rt.builtins, which the Makefile links
 * before libgcc, whose division is another method). complex_ops.c is
 * built with its names prefixed taaj_. Every mix of zeros, ones,
 * infinities, NaN, subnormals and huge numbers in all four operands, and
 * random ones. */

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

float _Complex __mulsc3(float, float, float, float);
double _Complex __muldc3(double, double, double, double);
float _Complex taaj___mulsc3(float, float, float, float);
double _Complex taaj___muldc3(double, double, double, double);
float _Complex __divsc3(float, float, float, float);
double _Complex __divdc3(double, double, double, double);
long double _Complex __mulxc3(long double, long double, long double, long double);
long double _Complex __divxc3(long double, long double, long double, long double);
float _Complex taaj___divsc3(float, float, float, float);
double _Complex taaj___divdc3(double, double, double, double);
long double _Complex taaj___mulxc3(long double, long double, long double, long double);
long double _Complex taaj___divxc3(long double, long double, long double, long double);

static long checks, failures;

/* The same number: both NaN, or the same bits (a zero's sign counts). */
#define SAME_PART(x, y, bytes) ((isnan(x) && isnan(y)) || memcmp(&(x), &(y), bytes) == 0)

#define COMPARE(T, BYTES, OURS, THEIRS, NAME, a, b, c, d)                                                       \
    do {                                                                                                     \
        T _Complex ours = OURS(a, b, c, d), theirs = THEIRS(a, b, c, d);                                    \
        T o[2], t[2];                                                                                       \
        memcpy(o, &ours, sizeof o);                                                                         \
        memcpy(t, &theirs, sizeof t);                                                                       \
        checks++;                                                                                           \
        if (!SAME_PART(o[0], t[0], BYTES) || !SAME_PART(o[1], t[1], BYTES)) {                              \
            if (failures++ < 20)                                                                            \
                printf("%s(%La, %La, %La, %La): ours (%La, %La), compiler-rt's (%La, %La)\n", NAME,         \
                       (long double)(a), (long double)(b), (long double)(c), (long double)(d),               \
                       (long double)o[0], (long double)o[1], (long double)t[0], (long double)t[1]);         \
        }                                                                                                   \
    } while (0)

static uint64_t seed = 0x853c49e6748fea9bull;
static uint64_t next(void)
{
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    return seed;
}

int main(void)
{
    const double special[] = {0.0, -0.0, 1.0, -1.0, 2.5, -3.75, INFINITY, -INFINITY, NAN, 1e-310, -4e-320, 1e308, -1.7e308};
    const int n = sizeof special / sizeof special[0];
    for (int i = 0; i < n; i++)
        for (int j = 0; j < n; j++)
            for (int k = 0; k < n; k++)
                for (int l = 0; l < n; l++) {
                    double a = special[i], b = special[j], c = special[k], d = special[l];
                    COMPARE(double, 8, taaj___divdc3, __divdc3, "__divdc3", a, b, c, d);
                    COMPARE(double, 8, taaj___muldc3, __muldc3, "__muldc3", a, b, c, d);
                    COMPARE(float, 4, taaj___mulsc3, __mulsc3, "__mulsc3", (float)a, (float)b, (float)c, (float)d);
                    COMPARE(float, 4, taaj___divsc3, __divsc3, "__divsc3", (float)a, (float)b, (float)c, (float)d);
                    long double la = a, lb = b, lc = c, ld = d;
                    if (fabs(a) == 1e308 || fabs(a) == 1.7e308)
                        la *= 0x1p16000L; /* huge for the x87, too */
                    COMPARE(long double, 10, taaj___mulxc3, __mulxc3, "__mulxc3", la, lb, lc, ld);
                    COMPARE(long double, 10, taaj___divxc3, __divxc3, "__divxc3", la, lb, lc, ld);
                }
    /* Random bits: every exponent. */
    for (int round = 0; round < 200000; round++) {
        double v[4];
        for (int i = 0; i < 4; i++) {
            uint64_t bits = next();
            memcpy(&v[i], &bits, 8);
        }
        COMPARE(double, 8, taaj___divdc3, __divdc3, "__divdc3", v[0], v[1], v[2], v[3]);
        COMPARE(double, 8, taaj___muldc3, __muldc3, "__muldc3", v[0], v[1], v[2], v[3]);
        COMPARE(float, 4, taaj___mulsc3, __mulsc3, "__mulsc3", (float)v[0], (float)v[1], (float)v[2], (float)v[3]);
        COMPARE(float, 4, taaj___divsc3, __divsc3, "__divsc3", (float)v[0], (float)v[1], (float)v[2], (float)v[3]);
        COMPARE(long double, 10, taaj___mulxc3, __mulxc3, "__mulxc3", (long double)v[0], (long double)v[1], (long double)v[2], (long double)v[3]);
        COMPARE(long double, 10, taaj___divxc3, __divxc3, "__divxc3", (long double)v[0], (long double)v[1], (long double)v[2], (long double)v[3]);
    }
    if (failures) {
        printf("complex: %ld of %ld checks differ from compiler-rt's\n", failures, checks);
        return 1;
    }
    printf("complex: %ld checks, all the same as compiler-rt's\n", checks);
    return 0;
}
