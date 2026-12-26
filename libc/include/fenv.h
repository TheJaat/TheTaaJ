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

/* RISC-V (K169), 64 and 32 alike (K166): fcsr - the flags in bits 0-4 (fflags), the rounding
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

#elif defined(__loongarch64)

/* LoongArch64 (K166): fcsr0 - the enables in bits 0-4 (all off here),
 * the rounding mode in bits 8-9, the flags in bits 16-20, the causes in
 * 24-28. musl's values. */
#define FE_INEXACT 0x010000
#define FE_UNDERFLOW 0x020000
#define FE_OVERFLOW 0x040000
#define FE_DIVBYZERO 0x080000
#define FE_INVALID 0x100000
#define FE_ALL_EXCEPT 0x1f0000

#define FE_TONEAREST 0
#define FE_TOWARDZERO 0x100
#define FE_UPWARD 0x200
#define FE_DOWNWARD 0x300

typedef unsigned int fexcept_t;

typedef struct {
    unsigned int __fcsr;
} fenv_t;

#elif defined(__powerpc64__)

/* PowerPC64 (K166): the FPSCR's low word - the rounding mode in bits
 * 0-1, the enables in 3-7 (all off), the flags in 25-29 (FE_INVALID,
 * VX, is the summary of the invalid operation's own bits, 19-24 and
 * 8-10: raising it sets "by software", VXSOFT; clearing it clears them
 * all). musl's values. */
#define FE_INEXACT 0x02000000
#define FE_DIVBYZERO 0x04000000
#define FE_UNDERFLOW 0x08000000
#define FE_OVERFLOW 0x10000000
#define FE_INVALID 0x20000000
#define FE_ALL_EXCEPT 0x3e000000

#define FE_TONEAREST 0
#define FE_TOWARDZERO 1
#define FE_UPWARD 2
#define FE_DOWNWARD 3

typedef unsigned int fexcept_t;

typedef struct {
    unsigned int __fpscr;
} fenv_t;

#elif defined(__s390x__)

/* s390x (K166): the FPC register - the masks in bits 27-31 (all off),
 * the flags in 19-23, the rounding mode in bits 0-1 (IBM numbers the
 * bits from the other end). musl's values. */
#define FE_INEXACT 0x00080000
#define FE_UNDERFLOW 0x00100000
#define FE_OVERFLOW 0x00200000
#define FE_DIVBYZERO 0x00400000
#define FE_INVALID 0x00800000
#define FE_ALL_EXCEPT 0x00f80000

#define FE_TONEAREST 0
#define FE_TOWARDZERO 1
#define FE_UPWARD 2
#define FE_DOWNWARD 3

typedef unsigned int fexcept_t;

typedef struct {
    unsigned int __fpc;
} fenv_t;

#elif defined(__mips64)

/* MIPS64 (K166): FCSR ($31) - the rounding mode in bits 0-1, the flags
 * in 2-6, the enables in 7-11 (all off), the causes in 12-17. musl's
 * values. */
#define FE_INEXACT 4
#define FE_UNDERFLOW 8
#define FE_OVERFLOW 16
#define FE_DIVBYZERO 32
#define FE_INVALID 64
#define FE_ALL_EXCEPT 124

#define FE_TONEAREST 0
#define FE_TOWARDZERO 1
#define FE_UPWARD 2
#define FE_DOWNWARD 3

typedef unsigned short fexcept_t;

typedef struct {
    unsigned int __fcsr;
} fenv_t;

#elif defined(__sparc__) && defined(__arch64__)

/* SPARC64 (K166): the FSR - the accrued flags (aexc) in bits 5-9, the
 * current ones (cexc) in 0-4, the trap enables in 23-27 (all off), the
 * rounding direction in bits 30-31. The flags are glibc's values; the
 * rounding modes are 0-3, fenv.c shifting them into place (the
 * hardware's values do not fit an int's positive range). */
#define FE_INEXACT 0x20
#define FE_DIVBYZERO 0x40
#define FE_UNDERFLOW 0x80
#define FE_OVERFLOW 0x100
#define FE_INVALID 0x200
#define FE_ALL_EXCEPT 0x3e0

#define FE_TONEAREST 0
#define FE_TOWARDZERO 1
#define FE_UPWARD 2
#define FE_DOWNWARD 3

typedef unsigned int fexcept_t;

typedef struct {
    unsigned long __fsr;
} fenv_t;

#elif defined(__arm__)

/* ARMv7-A (K166), VFP: FPSCR - AArch64's FPCR and FPSR in one register,
 * with the same bits (flags 0-4, rounding 22-23). musl's values. */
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

typedef struct {
    unsigned int __fpscr;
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
