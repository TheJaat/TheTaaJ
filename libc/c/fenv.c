/* fenv.c - the floating-point environment (fenv.h): the hardware's
 * rounding mode and exception flags, read and written directly.
 *
 * x86_64 has two units, each with its own: SSE (float and double, MXCSR)
 * and the x87 (long double, its control and status words). The flags a
 * program tests are both units' together; a flag is raised, and a saved
 * set put back, in MXCSR alone - the x87's flags can only be cleared,
 * not set, without rewriting its whole environment - which fetestexcept,
 * reading both, cannot tell apart. Rounding is set in both.
 *
 * AArch64 has one: FPCR (rounding in bits 22-23, the traps, off) and
 * FPSR (the flags in bits 0-4).
 *
 * RISC-V has one too: fcsr, the flags in bits 0-4, the rounding mode in
 * bits 5-7, and no traps to mask.
 *
 * Nothing traps: every exception stays masked, as at a program's start,
 * so raising one only sets its flag. musl's fenv does the same, and the
 * constants are musl's for each CPU. */

#include <fenv.h>

/* i686 (K175): the same registers - SSE2 for float and double, the x87
 * for long double. */
#if defined(__x86_64__) || defined(__i386__)

static unsigned int mxcsr(void)
{
    unsigned int value;
    __asm__ volatile("stmxcsr %0" : "=m"(value));
    return value;
}

static void set_mxcsr(unsigned int value)
{
    __asm__ volatile("ldmxcsr %0" : : "m"(value));
}

static unsigned short x87_status(void)
{
    unsigned short value;
    __asm__ volatile("fnstsw %0" : "=m"(value));
    return value;
}

static unsigned short x87_control(void)
{
    unsigned short value;
    __asm__ volatile("fnstcw %0" : "=m"(value));
    return value;
}

static void set_x87_control(unsigned short value)
{
    __asm__ volatile("fldcw %0" : : "m"(value));
}

/* The x87's flags cleared (all of them: fnclex knows no other way), and
 * those not asked to be cleared kept, in MXCSR. */
static void clear_x87(int keep)
{
    __asm__ volatile("fnclex");
    if (keep)
        set_mxcsr(mxcsr() | (unsigned int)keep);
}

int feclearexcept(int excepts)
{
    excepts &= FE_ALL_EXCEPT;
    int x87 = x87_status() & FE_ALL_EXCEPT;
    if (x87 & excepts)
        clear_x87(x87 & ~excepts);
    set_mxcsr(mxcsr() & ~(unsigned int)excepts);
    return 0;
}

int feraiseexcept(int excepts)
{
    set_mxcsr(mxcsr() | (unsigned int)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int fetestexcept(int excepts)
{
    return (int)((x87_status() | mxcsr()) & (unsigned int)(excepts & FE_ALL_EXCEPT));
}

int fegetround(void)
{
    /* MXCSR's rounding bits are 13-14; the x87's, 10-11 - the values. */
    return (int)((mxcsr() >> 3) & FE_TOWARDZERO);
}

int fesetround(int round)
{
    if (round != FE_TONEAREST && round != FE_DOWNWARD && round != FE_UPWARD && round != FE_TOWARDZERO)
        return -1;
    set_x87_control((unsigned short)((x87_control() & ~FE_TOWARDZERO) | round));
    set_mxcsr((mxcsr() & ~(FE_TOWARDZERO << 3)) | ((unsigned int)round << 3));
    return 0;
}

int fegetenv(fenv_t *env)
{
    env->__control = x87_control();
    env->__status = x87_status();
    env->__mxcsr = mxcsr();
    return 0;
}

int fesetenv(const fenv_t *env)
{
    /* The default: every exception masked, the x87 at extended precision,
     * rounding to nearest, no flag set. */
    unsigned short control = 0x37f;
    unsigned int sse = 0x1f80;
    if (env != FE_DFL_ENV) {
        control = env->__control;
        /* The x87's saved flags go to MXCSR: see the top of the file. */
        sse = env->__mxcsr | (env->__status & FE_ALL_EXCEPT);
    }
    __asm__ volatile("fnclex");
    set_x87_control(control);
    set_mxcsr(sse);
    return 0;
}

#elif defined(__aarch64__)

static unsigned long fpcr(void)
{
    unsigned long value;
    __asm__ volatile("mrs %0, fpcr" : "=r"(value));
    return value;
}

static void set_fpcr(unsigned long value)
{
    __asm__ volatile("msr fpcr, %0" : : "r"(value));
}

static unsigned long fpsr(void)
{
    unsigned long value;
    __asm__ volatile("mrs %0, fpsr" : "=r"(value));
    return value;
}

static void set_fpsr(unsigned long value)
{
    __asm__ volatile("msr fpsr, %0" : : "r"(value));
}

int feclearexcept(int excepts)
{
    set_fpsr(fpsr() & ~(unsigned long)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int feraiseexcept(int excepts)
{
    set_fpsr(fpsr() | (unsigned long)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int fetestexcept(int excepts)
{
    return (int)(fpsr() & (unsigned long)(excepts & FE_ALL_EXCEPT));
}

int fegetround(void)
{
    return (int)(fpcr() & FE_TOWARDZERO);
}

int fesetround(int round)
{
    if (round != FE_TONEAREST && round != FE_DOWNWARD && round != FE_UPWARD && round != FE_TOWARDZERO)
        return -1;
    set_fpcr((fpcr() & ~(unsigned long)FE_TOWARDZERO) | (unsigned long)round);
    return 0;
}

int fegetenv(fenv_t *env)
{
    env->__fpcr = (unsigned int)fpcr();
    env->__fpsr = (unsigned int)fpsr();
    return 0;
}

int fesetenv(const fenv_t *env)
{
    set_fpcr(env == FE_DFL_ENV ? 0 : env->__fpcr);
    set_fpsr(env == FE_DFL_ENV ? 0 : env->__fpsr);
    return 0;
}

#elif defined(__riscv)

static unsigned long fflags(void)
{
    unsigned long value;
    __asm__ volatile("frflags %0" : "=r"(value));
    return value;
}

static void set_fflags(unsigned long value)
{
    __asm__ volatile("fsflags %0" : : "r"(value));
}

int feclearexcept(int excepts)
{
    set_fflags(fflags() & ~(unsigned long)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int feraiseexcept(int excepts)
{
    set_fflags(fflags() | (unsigned long)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int fetestexcept(int excepts)
{
    return (int)(fflags() & (unsigned long)(excepts & FE_ALL_EXCEPT));
}

int fegetround(void)
{
    unsigned long value;
    __asm__ volatile("frrm %0" : "=r"(value));
    return (int)value;
}

int fesetround(int round)
{
    if (round != FE_TONEAREST && round != FE_DOWNWARD && round != FE_UPWARD && round != FE_TOWARDZERO)
        return -1;
    __asm__ volatile("fsrm %0" : : "r"((unsigned long)round));
    return 0;
}

int fegetenv(fenv_t *env)
{
    unsigned long value;
    __asm__ volatile("frcsr %0" : "=r"(value));
    env->__fcsr = (unsigned int)value;
    return 0;
}

int fesetenv(const fenv_t *env)
{
    unsigned long value = env == FE_DFL_ENV ? 0 : env->__fcsr;
    __asm__ volatile("fscsr %0" : : "r"(value));
    return 0;
}

#endif

/* The rest is the same on every CPU, built on the above. */

int fegetexceptflag(fexcept_t *flags, int excepts)
{
    *flags = (fexcept_t)fetestexcept(excepts);
    return 0;
}

int fesetexceptflag(const fexcept_t *flags, int excepts)
{
    excepts &= FE_ALL_EXCEPT;
    feclearexcept(excepts);
    feraiseexcept(*flags & excepts);
    return 0;
}

int feholdexcept(fenv_t *env)
{
    fegetenv(env);
    feclearexcept(FE_ALL_EXCEPT);
    return 0;
}

int feupdateenv(const fenv_t *env)
{
    int raised = fetestexcept(FE_ALL_EXCEPT);
    fesetenv(env);
    feraiseexcept(raised);
    return 0;
}
