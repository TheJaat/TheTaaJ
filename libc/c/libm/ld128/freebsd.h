/*
 * freebsd.h - what FreeBSD's msun ld128 files take from FreeBSD's own
 * headers (math_private.h, fpmath.h, aarch64's _fpmath.h), for IEEE's
 * 128-bit long double (J106, TheTaaJ libc-1). The macros are FreeBSD's,
 * as written there:
 *
 * ====================================================
 * Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
 *
 * Developed at SunPro, a Sun Microsystems, Inc. business.
 * Permission to use, copy, modify, and distribute this
 * software is freely granted, provided that this notice
 * is preserved.
 * ====================================================
 *
 * (aarch64's _fpmath.h: Copyright (c) 2002, 2003 David Schultz,
 * Copyright (c) 2014 Andrew Turner; BSD-2-Clause.)
 *
 * Built for AArch64 only, where long double is that format; and on the
 * host with gcc -mlong-double-128, where it is too, for the tests
 * (libc/c/ld128_test.c).
 */
#ifndef TAAJ_FREEBSD_LD128_H
#define TAAJ_FREEBSD_LD128_H

#include <float.h>
#include <math.h>
#include <stdint.h>

#if LDBL_MANT_DIG != 113
#error "these are the functions for the 128-bit long double"
#endif

/* Big-endian (s390x, TheTaaJ k172-4): the sign and exponent first, as
 * FreeBSD's sparc64 and powerpc64 _fpmath.h have them. */
#if __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
union IEEEl2bits {
	long double	e;
	struct {
		unsigned int		sign	:1;
		unsigned int		exp	:15;
		unsigned long long	manh	:48;
		unsigned long long	manl	:64;
	} bits;
	struct {
		unsigned int		expsign	:16;
		unsigned long long	manh	:48;
		unsigned long long	manl	:64;
	} xbits;
};
#else
union IEEEl2bits {
	long double	e;
	struct {
		unsigned long long	manl	:64;
		unsigned long long	manh	:48;
		unsigned int		exp	:15;
		unsigned int		sign	:1;
	} bits;
	struct {
		unsigned long long	manl	:64;
		unsigned long long	manh	:48;
		unsigned int		expsign	:16;
	} xbits;
};
#endif

#define	LDBL_NBIT	0
#define	LDBL_IMPLICIT_NBIT
#define	mask_nbit_l(u)	((void)0)
#define	LDBL_MANH_SIZE	48
#define	LDBL_MANL_SIZE	64

#define	EXTRACT_LDBL128_WORDS(ix0,ix1,ix2,d)			\
do {								\
  union IEEEl2bits ew_u;					\
  ew_u.e = (d);							\
  (ix0) = ew_u.xbits.expsign;					\
  (ix1) = ew_u.xbits.manh;					\
  (ix2) = ew_u.xbits.manl;					\
} while (0)

#define	INSERT_LDBL128_WORDS(d,ix0,ix1,ix2)			\
do {								\
  union IEEEl2bits iw_u;					\
  iw_u.xbits.expsign = (ix0);					\
  iw_u.xbits.manh = (ix1);					\
  iw_u.xbits.manl = (ix2);					\
  (d) = iw_u.e;							\
} while (0)

#define	GET_LDBL_EXPSIGN(i,d)					\
do {								\
  union IEEEl2bits ge_u;					\
  ge_u.e = (d);							\
  (i) = ge_u.xbits.expsign;					\
} while (0)

#define	SET_LDBL_EXPSIGN(d,v)					\
do {								\
  union IEEEl2bits se_u;					\
  se_u.e = (d);							\
  se_u.xbits.expsign = (v);					\
  (d) = se_u.e;							\
} while (0)

#define	STRICT_ASSIGN(type, lval, rval)	((lval) = (rval))

#define	_2sumF(a, b) do {	\
	__typeof(a) __w;	\
				\
	__w = (a) + (b);	\
	(b) = ((a) - __w) + (b); \
	(a) = __w;		\
} while (0)

#define	nan_mix(x, y)		(nan_mix_op((x), (y), +))
#define	nan_mix_op(x, y, op)	(((x) + 0.0L) op ((y) + 0))

/* No precision to set and restore: not an x87. */
#define	ENTERI()
#define	RETURNF(v)	return (v)
#define	RETURNI(x)	RETURNF(x)

/* Aliases to other names (logf128 and the like): none here. */
#define	__weak_reference(sym, alias)

#define	_3sumF(a, b, c) do {	\
	__typeof(a) __tmp;	\
				\
	__tmp = (c);		\
	_2sumF(__tmp, (a));	\
	(b) += (a);		\
	(a) = __tmp;		\
} while (0)

/* Rounds to the nearest integer, for |x| up to about 2**52. */
static inline double
rnint(double x)
{
	return ((double)(x + 0x1.8p52) - 0x1.8p52);
}

#define	irint(x)	((int)(x))
#define	i64rint(x)	((int64_t)(x))

typedef uint32_t u_int32_t;
typedef uint64_t u_int64_t;

/* A long double as four 32-bit or two 64-bit words, in memory's order:
 * the most significant first on a big-endian CPU (s390x, k172-4). */
typedef union
{
  long double value;
#if __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
  struct {
    u_int32_t mswhi;
    u_int32_t mswlo;
    u_int32_t lswhi;
    u_int32_t lswlo;
  } parts32;
  struct {
    u_int64_t msw;
    u_int64_t lsw;
  } parts64;
#else
  struct {
    u_int32_t lswlo;
    u_int32_t lswhi;
    u_int32_t mswlo;
    u_int32_t mswhi;
  } parts32;
  struct {
    u_int64_t lsw;
    u_int64_t msw;
  } parts64;
#endif
} ieee_quad_shape_type;

typedef union
{
  float value;
  unsigned int word;
} ieee_float_shape_type;

#define GET_FLOAT_WORD(i,d)					\
do {								\
  ieee_float_shape_type gf_u;					\
  gf_u.value = (d);						\
  (i) = gf_u.word;						\
} while (0)

#define SET_FLOAT_WORD(d,i)					\
do {								\
  ieee_float_shape_type sf_u;					\
  sf_u.word = (i);						\
  (d) = sf_u.value;						\
} while (0)

#define	RETURNSP(rp) do {		\
	if (!(rp)->lo_set)		\
		RETURNF((rp)->hi);	\
	RETURNF((rp)->hi + (rp)->lo);	\
} while (0)
#define	RETURNSPI(rp) do {		\
	if (!(rp)->lo_set)		\
		RETURNI((rp)->hi);	\
	RETURNI((rp)->hi + (rp)->lo);	\
} while (0)

#define	SUM2P(x, y) ({			\
	const __typeof (x) __x = (x);	\
	const __typeof (y) __y = (y);	\
	__x + __y;			\
})

#define	__always_inline	inline __attribute__((__always_inline__))
#define	__predict_false(x)	__builtin_expect(!!(x), 0)
#define	__predict_true(x)	__builtin_expect(!!(x), 1)

/*
 * musl's ld128 kernels, the same as FreeBSD's under other names. (The
 * host's own headers have functions called __sinl and __cosl: the host
 * test gives musl's its own names.)
 */
#ifdef TAAJ_LD128_HOST_TEST
#define	__kernel_sinl	t_kernel_sinl
#define	__kernel_cosl	t_kernel_cosl
#else
#define	__kernel_sinl	__sinl
#define	__kernel_cosl	__cosl
#endif
long double __kernel_sinl(long double, long double, int);
long double __kernel_cosl(long double, long double);

#endif
