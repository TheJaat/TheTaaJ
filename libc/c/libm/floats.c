/* floats.c - the float versions of libm's functions (TheTaaJ's own; the
 * rest of this directory is musl's).
 *
 * Each is the double function, rounded once more to a float. The double
 * answer is within one ulp of a double of the true value, which is far
 * closer than a float can tell apart, so rounding it to a float gives
 * the nearest float, except when the true value lies almost exactly
 * halfway between two floats; then it can be the other of the two, one
 * ulp off. That is the accuracy musl's own float functions promise,
 * with a sixth of the code. They are slower; nothing on TheTaaJ needs
 * them fast yet. */

#include <math.h>

#define F1(name) float name##f(float x) { return (float)name((double)x); }
#define F2(name) float name##f(float x, float y) { return (float)name((double)x, (double)y); }

/* For these, f(x) is about x near 0, and never exact for an x that is not
 * 0 (the value of each is transcendental there). So a result too small
 * for a float's normal range is an underflow, and inexact - which C asks
 * to be said. The double function cannot say it: in a double the result
 * is not small, and musl returns x itself for the tiniest x, rightly
 * for a double, without a flag. (J34; libc-test found it.) */
static float tiny(float r)
{
    /* isless: a quiet comparison - a NaN result must raise nothing. */
    if (r != 0 && isless(fabsf(r), 0x1p-126f)) {
        volatile float small = 0x1p-100f;
        volatile float product = small * small; /* raises both */
        (void)product;
    }
    return r;
}

#define T1(name) float name##f(float x) { return tiny((float)name((double)x)); }
#define T2(name) float name##f(float x, float y) { return tiny((float)name((double)x, (double)y)); }

T1(sin) F1(cos) T1(tan) T1(asin) F1(acos) T1(atan) T2(atan2)
T1(sinh) F1(cosh) T1(tanh) T1(asinh) F1(acosh) T1(atanh)
F1(exp) F1(exp2) T1(expm1) F1(log) F1(log2) F1(log10) T1(log1p)
F2(pow) F1(cbrt)
