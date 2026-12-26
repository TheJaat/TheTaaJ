/* fenv.h - the floating-point environment: which rounding the hardware
 * does, and which exceptions (an invalid operation, a division by zero,
 * an overflow, an underflow, an inexact result) have happened since
 * they were last cleared. C99's 7.6. Exceptions never trap here: the
 * flags are only recorded, to be tested.
 *
 * The values are the hardware's own bits, as musl uses them: x86_64's
 * MXCSR and x87 status and control words; AArch64's FPSR and FPCR. Each
 * thread has its own environment (the kernel saves these registers with
 * its floating-point state). libc/c/fenv.c has the functions. */
#ifndef _FENV_H
#define _FENV_H

#ifdef __cplusplus
extern "C" {
#endif

/* i686 (K175) as x86_64: programs and libc are built for SSE2 there
 * too (targets/i686-unknown-none-hardfloat.json), with the x87 for long
 * double. */
#if defined(__x86_64__) || defined(__i386__)

#define FE_INVALID 1
#define FE_DIVBYZERO 4
#define FE_OVERFLOW 8
#define FE_UNDERFLOW 16
#define FE_INEXACT 32
#define FE_ALL_EXCEPT 61

#define FE_TONEAREST 0
#define FE_DOWNWARD 0x400
#define FE_UPWARD 0x800
#define FE_TOWARDZERO 0xc00

typedef unsigned short fexcept_t;

/* The x87 control and status words (long double is the x87's) and SSE's
 * MXCSR (float and double are SSE's). */
typedef struct {
    unsigned short __control;
    unsigned short __status;
    unsigned int __mxcsr;
} fenv_t;

#elif defined(__aarch64__)

#define FE_INVALID 1
#define FE_DIVBYZERO 2
#define FE_OVERFLOW 4
#define FE_UNDERFLOW 8
#define FE_INEXACT 16
#define FE_ALL_EXCEPT 31

#define FE_TONEAREST 0
#define FE_UPWARD 0x400000
#define FE_DOWNWARD 0x800000
#define FE_TOWARDZERO 0xc00000

typedef unsigned int fexcept_t;

/* FPCR (rounding, traps) and FPSR (the flags). */
typedef struct {
    unsigned int __fpcr;
    unsigned int __fpsr;
} fenv_t;

#elif defined(__riscv)

/* RISC-V (K169): fcsr - the flags in bits 0-4 (fflags), the rounding
 * mode in bits 5-7 (frm, read and written alone as its own CSR). The
 * values are musl's for this CPU. RISC-V has no FP traps at all. */
#define FE_INEXACT 1
#define FE_UNDERFLOW 2
#define FE_OVERFLOW 4
#define FE_DIVBYZERO 8
#define FE_INVALID 16
#define FE_ALL_EXCEPT 31

#define FE_TONEAREST 0
#define FE_TOWARDZERO 1
#define FE_DOWNWARD 2
#define FE_UPWARD 3

typedef unsigned int fexcept_t;

typedef struct {
    unsigned int __fcsr;
} fenv_t;

#else
#error "fenv.h: no floating-point environment for this CPU (docs/port-contract.md)"
#endif

/* The environment a program starts with: rounding to nearest, no flag
 * set, nothing trapping. */
#define FE_DFL_ENV ((const fenv_t *)-1)

int feclearexcept(int excepts);
int fegetexceptflag(fexcept_t *flags, int excepts);
int feraiseexcept(int excepts);
int fesetexceptflag(const fexcept_t *flags, int excepts);
int fetestexcept(int excepts);
int fegetround(void);
int fesetround(int round);
int fegetenv(fenv_t *env);
int feholdexcept(fenv_t *env);
int fesetenv(const fenv_t *env);
int feupdateenv(const fenv_t *env);

#ifdef __cplusplus
}
#endif

#endif
