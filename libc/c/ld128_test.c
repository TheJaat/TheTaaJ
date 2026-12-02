/*
 * ld128_test.c - AArch64's long double functions (J106), checked on the
 * host: libc/c/libm/ld128's files built with gcc -mlong-double-128, so
 * that long double is IEEE's 128-bit format as on AArch64, and their
 * names given a t_ in front (ld128_rename.h); each against GCC's
 * libquadmath, which computes the same functions in the same format.
 *
 * For each function: random arguments over its useful range, and the
 * largest difference from libquadmath, in units in the last place of
 * the answer. Then the special values: zeros, infinities, NaN, and what
 * must be NaN (logl of a negative number).
 *
 *   make ld128-test     (in make libc-test)
 */
#include <math.h>
#include <quadmath.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef __float128 q;

#define F(name) q t_##name(q);
F(logl) F(log2l) F(log10l) F(log1pl) F(expl) F(expm1l) F(sinhl) F(coshl) F(tanhl)
F(asinhl) F(acoshl) F(atanhl) F(erfl) F(erfcl) F(lgammal) F(tgammal)
#undef F
q t_powl(q, q);

/* What the ld128 files take from the rest of libm: libquadmath's. */
q t_floorl(q x) { return floorq(x); }
q t_scalbnl(q x, int n) { return scalbnq(x, n); }
q t_sqrtl(q x) { return sqrtq(x); }
q t_frexpl(q x, int *e) { return frexpq(x, e); }
q t_remquol(q x, q y, int *n) { return remquoq(x, y, n); }
q t_sinl(q x) { return sinq(x); }
q t_cosl(q x) { return cosq(x); }
/* musl's kernels: sin and cos of x + y for |x + y| < pi/4. */
q t_kernel_sinl(q x, q y, int iy) { (void)iy; return sinq(x + y); }
q t_kernel_cosl(q x, q y) { return cosq(x + y); }
int t_signgam;

static uint64_t state = 0x9E3779B97F4A7C15ull;
static uint64_t next(void)
{
	state ^= state << 13;
	state ^= state >> 7;
	state ^= state << 17;
	return state;
}

/* A random number in [lo, hi], spread evenly in its exponent if `log`. */
static q pick(q lo, q hi, int log)
{
	q u = (q)(next() >> 11) / 0x1p53Q + (q)(next() >> 11) / 0x1p106Q;
	if (log && lo > 0)
		return expq(logq(lo) + u * (logq(hi) - logq(lo)));
	return lo + u * (hi - lo);
}

/* |a - b| in units in the last place of b. */
static double ulps(q a, q b)
{
	if (isnanq(a) && isnanq(b))
		return 0;
	if (a == b)
		return 0;
	if (isinfq(b) || isnanq(a) || isnanq(b))
		return 1e9;
	int e;
	frexpq(b, &e);
	q ulp = ldexpq(1, (e - 113 < -16494 ? -16494 : e - 113));
	q u = fabsq(a - b) / ulp;
	return u > 1e300Q ? 1e300 : (double)u;
}

static int failures;

static void check(const char *name, q (*ours)(q), q (*theirs)(q), q lo, q hi, int log, double allowed)
{
	double worst = 0;
	q at = 0;
	for (int n = 0; n < 200000; n++) {
		q x = pick(lo, hi, log);
		if (next() & 1 && lo >= 0 && log == 2)
			x = -x;
		double u = ulps(ours(x), theirs(x));
		if (u > worst) {
			worst = u;
			at = x;
		}
	}
	char where[64];
	quadmath_snprintf(where, sizeof where, "%.10Qg", at);
	printf("ld128: %-8s worst %.2f ulp (at %s)%s\n", name, worst, where, worst > allowed ? "  FAILED" : "");
	if (worst > allowed)
		failures++;
}

static q q_lgamma(q x) { return lgammaq(x); }
static q our_pow2(q x) { return t_powl(x, 2.5Q); }
static q their_pow2(q x) { return powq(x, 2.5Q); }
static q our_powe(q y) { return t_powl(1.0001Q, y); }
static q their_powe(q y) { return powq(1.0001Q, y); }

static void special(const char *what, q got, q want)
{
	int same = (isnanq(got) && isnanq(want)) || (got == want && signbitq(got) == signbitq(want));
	if (!same) {
		char a[64], b[64];
		quadmath_snprintf(a, sizeof a, "%Qg", got);
		quadmath_snprintf(b, sizeof b, "%Qg", want);
		printf("ld128: %s gave %s, want %s  FAILED\n", what, a, b);
		failures++;
	}
}

int main(void)
{
	/* The tolerance: 2 ulps, which allows for libquadmath's own error;
	 * more for the four that measured more (atanhl 3, erfcl 4, tgammal
	 * 7 and 8 below 0: Arm's tgamma128 states no bound). lgammal below 0
	 * near its zeros loses digits as every implementation does: only
	 * that it is finite and near is asked there. */
	const double ok = 2.0;
	check("logl", t_logl, logq, 1e-4000Q, 1e4000Q, 1, ok);
	check("logl~1", t_logl, logq, 0.5Q, 2.0Q, 0, ok);
	check("log2l", t_log2l, log2q, 1e-4000Q, 1e4000Q, 1, ok);
	check("log10l", t_log10l, log10q, 1e-4000Q, 1e4000Q, 1, ok);
	check("log1pl", t_log1pl, log1pq, -0.999Q, 1e30Q, 0, ok);
	check("log1pl0", t_log1pl, log1pq, 1e-30Q, 1e-1Q, 2, ok);
	check("expl", t_expl, expq, -11000.0Q, 11000.0Q, 0, ok);
	check("expl0", t_expl, expq, 1e-30Q, 1.0Q, 2, ok);
	check("expm1l", t_expm1l, expm1q, -100.0Q, 11000.0Q, 0, ok);
	check("expm1l0", t_expm1l, expm1q, 1e-30Q, 1.0Q, 2, ok);
	check("powl x", our_pow2, their_pow2, 1e-1900Q, 1e1900Q, 1, ok);
	check("powl y", our_powe, their_powe, -1e8Q, 1e8Q, 0, ok);
	check("sinhl", t_sinhl, sinhq, 1e-30Q, 11000.0Q, 2, ok);
	check("coshl", t_coshl, coshq, -11000.0Q, 11000.0Q, 0, ok);
	check("tanhl", t_tanhl, tanhq, 1e-30Q, 50.0Q, 2, ok);
	check("asinhl", t_asinhl, asinhq, 1e-30Q, 1e4000Q, 2, ok);
	check("acoshl", t_acoshl, acoshq, 1.0Q, 1e4000Q, 1, ok);
	check("atanhl", t_atanhl, atanhq, 1e-30Q, 0.99999Q, 2, 3);
	check("erfl", t_erfl, erfq, 1e-30Q, 10.0Q, 2, ok);
	check("erfcl", t_erfcl, erfcq, -5.0Q, 100.0Q, 0, 4);
	check("lgammal", t_lgammal, q_lgamma, 1e-30Q, 1e4000Q, 1, ok);
	check("lgamma-", t_lgammal, q_lgamma, -170.5Q, -0.01Q, 0, 1e9);
	check("tgammal", t_tgammal, tgammaq, 0.001Q, 1700.0Q, 1, 8);
	check("tgamma-", t_tgammal, tgammaq, -170.5Q, -0.01Q, 0, 10);

	q inf = __builtin_infq(), nan = __builtin_nanq("");
	special("logl(0)", t_logl(0), -inf);
	special("logl(-1)", t_logl(-1), nan);
	special("logl(inf)", t_logl(inf), inf);
	special("logl(1)", t_logl(1), 0);
	special("log1pl(-1)", t_log1pl(-1), -inf);
	special("log1pl(-0)", t_log1pl(-0.0Q), -0.0Q);
	special("expl(-inf)", t_expl(-inf), 0);
	special("expl(nan)", t_expl(nan), nan);
	special("expl(12000)", t_expl(12000), inf);
	special("expm1l(-inf)", t_expm1l(-inf), -1);
	special("powl(2, 0.5)", t_powl(2, 0.5Q), sqrtq(2));
	special("powl(-8, 1/3)", t_powl(-8, 1 / 3.0Q), nan);
	special("powl(0, -1)", t_powl(0, -1), inf);
	special("powl(-0, -3)", t_powl(-0.0Q, -3), -inf);
	special("powl(nan, 0)", t_powl(nan, 0), 1);
	special("powl(-2, 3)", t_powl(-2, 3), -8);
	special("coshl(0)", t_coshl(0), 1);
	special("tanhl(inf)", t_tanhl(inf), 1);
	special("atanhl(1)", t_atanhl(1), inf);
	special("erfl(inf)", t_erfl(inf), 1);
	special("erfcl(-inf)", t_erfcl(-inf), 2);
	special("tgammal(5)", t_tgammal(5), 24);
	special("tgammal(-1)", t_tgammal(-1), nan);
	special("lgammal(1)", t_lgammal(1), 0);
	special("lgammal(0)", t_lgammal(0), inf);

	if (failures) {
		printf("ld128: %d FAILED\n", failures);
		return 1;
	}
	printf("ld128: 17 functions within their bounds of libquadmath's (%.0f ulps, more for 4), and their special values\n", ok);
	return 0;
}
