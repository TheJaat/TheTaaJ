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
 * bits 5-7, and no traps to mask; RISC-V 32's is the same (K166).
 *
 * K166's CPUs (fenv.h has each register's bits): LoongArch64, s390x,
 * MIPS64, SPARC64 and ARMv7-A have one register each, PowerPC64 its
 * FPSCR with a summary bit for "invalid".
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

#elif defined(__loongarch64) || defined(__s390x__) || defined(__mips64) || (defined(__sparc__) && defined(__arch64__)) || \
    defined(__arm__)

/* K166's CPUs with one register for everything - the flags, the
 * rounding mode and the (masked) traps: read it, change it, write it
 * back. Each CPU's register and the place of its rounding mode:
 *   LoongArch64  fcsr0, rounding bits 8-9 (FE_* are in place)
 *   s390x        the FPC, rounding bits 0-1 (in place)
 *   MIPS64       FCSR, rounding bits 0-1 (in place); clearing a flag
 *                clears its cause too (bits 12-17, the flag's << 10)
 *   SPARC64      the FSR (64 bits), rounding bits 30-31 (FE_* are 0-3,
 *                shifted here); the accrued flags aexc
 *   ARMv7-A      FPSCR, rounding bits 22-23 (in place) */
typedef unsigned long fpreg_t;

#if defined(__loongarch64)
#define ROUND_SHIFT 0
#define ROUND_MASK 0x300UL
#elif defined(__s390x__) || defined(__mips64)
#define ROUND_SHIFT 0
#define ROUND_MASK 3UL
#elif defined(__sparc__)
#define ROUND_SHIFT 30
#define ROUND_MASK (3UL << 30)
#else
#define ROUND_SHIFT 0
#define ROUND_MASK 0xc00000UL
#endif

static fpreg_t get_reg(void)
{
    fpreg_t value;
#if defined(__loongarch64)
    __asm__ volatile("movfcsr2gr %0, $fcsr0" : "=r"(value));
#elif defined(__s390x__)
    unsigned int word;
    __asm__ volatile("efpc %0" : "=d"(word));
    value = word;
#elif defined(__mips64)
    unsigned int word;
    __asm__ volatile("cfc1 %0, $31" : "=r"(word));
    value = word;
#elif defined(__sparc__)
    __asm__ volatile("stx %%fsr, %0" : "=m"(value));
#else
    unsigned int word;
    __asm__ volatile("vmrs %0, fpscr" : "=r"(word));
    value = word;
#endif
    return value;
}

static void set_reg(fpreg_t value)
{
#if defined(__loongarch64)
    __asm__ volatile("movgr2fcsr $fcsr0, %0" : : "r"(value));
#elif defined(__s390x__)
    __asm__ volatile("sfpc %0" : : "d"((unsigned int)value));
#elif defined(__mips64)
    __asm__ volatile("ctc1 %0, $31" : : "r"((unsigned int)value));
#elif defined(__sparc__)
    __asm__ volatile("ldx %0, %%fsr" : : "m"(value));
#else
    __asm__ volatile("vmsr fpscr, %0" : : "r"((unsigned int)value));
#endif
}

/* The bits clearing `excepts` clears: the flags, and on MIPS their
 * causes (a cause left set with its trap enabled would trap at the next
 * ctc1; none is enabled, but a clean FCSR is what fesetenv puts). */
static fpreg_t clear_bits(int excepts)
{
    fpreg_t bits = (fpreg_t)(excepts & FE_ALL_EXCEPT);
#if defined(__mips64)
    bits |= bits << 10;
#endif
    return bits;
}

int feclearexcept(int excepts)
{
    set_reg(get_reg() & ~clear_bits(excepts));
    return 0;
}

int feraiseexcept(int excepts)
{
    set_reg(get_reg() | (fpreg_t)(excepts & FE_ALL_EXCEPT));
    return 0;
}

int fetestexcept(int excepts)
{
    return (int)(get_reg() & (fpreg_t)(excepts & FE_ALL_EXCEPT));
}

int fegetround(void)
{
    return (int)((get_reg() & ROUND_MASK) >> ROUND_SHIFT);
}

int fesetround(int round)
{
    if (round != FE_TONEAREST && round != FE_DOWNWARD && round != FE_UPWARD && round != FE_TOWARDZERO)
        return -1;
    set_reg((get_reg() & ~ROUND_MASK) | ((fpreg_t)round << ROUND_SHIFT));
    return 0;
}

int fegetenv(fenv_t *env)
{
#if defined(__loongarch64) || defined(__mips64)
    env->__fcsr = (unsigned int)get_reg();
#elif defined(__s390x__)
    env->__fpc = (unsigned int)get_reg();
#elif defined(__sparc__)
    env->__fsr = get_reg();
#else
    env->__fpscr = (unsigned int)get_reg();
#endif
    return 0;
}

int fesetenv(const fenv_t *env)
{
    fpreg_t value = 0;
    if (env != FE_DFL_ENV) {
#if defined(__loongarch64) || defined(__mips64)
        value = env->__fcsr;
#elif defined(__s390x__)
        value = env->__fpc;
#elif defined(__sparc__)
        value = env->__fsr;
#else
        value = env->__fpscr;
#endif
    }
#if defined(__sparc__)
    /* The FSR's version field (bits 17-19) and the condition codes are
     * not the environment's: keep the register's own. ldx %fsr ignores
     * the version, but a default environment of 0 should not say so. */
    else {
        value = get_reg() & ~((fpreg_t)FE_ALL_EXCEPT | 0x1fUL | ROUND_MASK | (0x1fUL << 23));
    }
#endif
    set_reg(value);
    return 0;
}

#elif defined(__powerpc64__)

/* PowerPC64 (K166): the FPSCR, read by mffs and written by mtfsf into
 * the low word of an FP register. FE_INVALID (VX) is a summary the CPU
 * computes from the invalid operation's own bits, and mtfsf does not
 * write it: raising it sets VXSOFT ("by software"), clearing it clears
 * every one of them, as musl does. */
#define FPSCR_VXSOFT 0x400U
#define FPSCR_INVALID_ALL 0x01f80700U

static unsigned int fpscr(void)
{
    union {
        double f;
        unsigned long long i;
    } u;
    __asm__ volatile("mffs %0" : "=d"(u.f));
    return (unsigned int)u.i;
}

static void set_fpscr(unsigned int value)
{
    union {
        double f;
        unsigned long long i;
    } u;
    u.i = value;
    __asm__ volatile("mtfsf 255, %0" : : "d"(u.f));
}

int feclearexcept(int excepts)
{
    unsigned int bits = (unsigned int)(excepts & FE_ALL_EXCEPT);
    if (bits & FE_INVALID)
        bits |= FPSCR_INVALID_ALL;
    set_fpscr(fpscr() & ~bits);
    return 0;
}

int feraiseexcept(int excepts)
{
    unsigned int bits = (unsigned int)(excepts & FE_ALL_EXCEPT);
    if (bits & FE_INVALID)
        bits |= FPSCR_VXSOFT;
    set_fpscr(fpscr() | bits);
    return 0;
}

int fetestexcept(int excepts)
{
    return (int)(fpscr() & (unsigned int)(excepts & FE_ALL_EXCEPT));
}

int fegetround(void)
{
    return (int)(fpscr() & 3);
}

int fesetround(int round)
{
    if (round != FE_TONEAREST && round != FE_DOWNWARD && round != FE_UPWARD && round != FE_TOWARDZERO)
        return -1;
    set_fpscr((fpscr() & ~3U) | (unsigned int)round);
    return 0;
}

int fegetenv(fenv_t *env)
{
    env->__fpscr = fpscr();
    return 0;
}

int fesetenv(const fenv_t *env)
{
    set_fpscr(env == FE_DFL_ENV ? 0 : env->__fpscr);
    return 0;
}

#else
#error "fenv.c: no floating-point environment for this CPU (docs/port-contract.md)"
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
