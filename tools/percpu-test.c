/* percpu-test.c - libc's per-CPU C files (setjmp.c, fenv.c) run on a
 * CPU with nothing else under them (K166): built with them for one
 * CPU, booted by QEMU as a bare machine (no kernel, no firmware but
 * QEMU's own), the result printed on the machine's serial port.
 * tools/percpu-test.sh builds and runs it; `make percpu-test` for
 * every CPU QEMU is installed for here, and builds it for the others.
 *
 * What it checks:
 *   - setjmp returns 0, then longjmp's value; longjmp(b, 0) gives 1;
 *   - the registers a call preserves (integer and floating-point) have
 *     their values after the jump, though the function that jumped
 *     used every register it could;
 *   - each rounding mode is set, read back, and rounds as it should
 *     (2.5 and -2.5 to an integer, 1/3 up and down);
 *   - the exception flags: raised by arithmetic (1/0, 0/0, 1/3) and by
 *     feraiseexcept, tested, cleared; fesetround refuses a bad mode;
 *   - fegetenv and fesetenv (with FE_DFL_ENV too) put back the mode and
 *     the flags;
 *   - on MIPS64 and SPARC64 (K173, k173-7), long double: IEEE's 128 bits
 *     in software (libc/c/fp128.c, linked in for them) - the four
 *     operations, every comparison with a NaN and without, and the
 *     conversions to and from the other types; on SPARC64 through the
 *     V9 ABI's _Qp_* functions, which clang calls there.
 * The last line is "percpu-test: passed" or "percpu-test: FAILED (n)". */

#include <fenv.h>
#include <setjmp.h>

/* ---- The machine: a serial port, a way to stop, a start. ---- */

#if defined(__arm__)
#define UART_PL011 0x09000000UL /* QEMU's virt */
#elif defined(__aarch64__)
#define UART_PL011 0x09000000UL
#elif defined(__riscv)
#define UART_16550 0x10000000UL /* QEMU's virt */
#define SIFIVE_TEST 0x100000UL
#elif defined(__loongarch64)
#define UART_16550 0x1fe001e0UL /* QEMU's virt */
#elif defined(__mips64)
/* Malta's 16550 (k173-7): ISA port 0x3f8, physical 0x180003f8, seen
 * uncached through kseg1. */
#define UART_16550 0xffffffffb80003f8UL
#define MALTA_SOFTRES 0xffffffffbf000500UL
#elif defined(__sparc__) && defined(__arch64__)
/* sun4u's 16550 on the EBus (k173-7), at physical 0x1fe020003f8: reached
 * by stores with the physical, uncached ASI (0x15), no TLB. */
#define UART_SUN4U 0x1fe020003f8UL
#endif

static void put(char c)
{
#if defined(UART_PL011)
    volatile unsigned int *uart = (volatile unsigned int *)UART_PL011;
    while (uart[0x18 / 4] & (1u << 5)) /* FR.TXFF */
        ;
    uart[0] = (unsigned char)c;
#elif defined(UART_16550)
    volatile unsigned char *uart = (volatile unsigned char *)UART_16550;
    while (!(uart[5] & 0x20)) /* LSR.THRE */
        ;
    uart[0] = (unsigned char)c;
#elif defined(UART_SUN4U)
    unsigned char lsr;
    do
        __asm__ volatile("lduba [%1] 0x15, %0" : "=r"(lsr) : "r"(UART_SUN4U + 5) : "memory");
    while (!(lsr & 0x20)); /* LSR.THRE */
    __asm__ volatile("stba %0, [%1] 0x15" : : "r"(c), "r"(UART_SUN4U) : "memory");
#else
    (void)c; /* a CPU with no QEMU here: built, not run */
#endif
}

static void say(const char *s)
{
    while (*s) {
        if (*s == '\n')
            put('\r');
        put(*s++);
    }
}

static void say_number(unsigned long n)
{
    char digits[24];
    int i = 0;
    do {
        digits[i++] = (char)('0' + n % 10);
        n /= 10;
    } while (n);
    while (i)
        put(digits[--i]);
}

/* Stops the machine: QEMU's semihosting on Arm (the script turns it
 * on), SiFive's test device on RISC-V; elsewhere the script stops QEMU
 * once the last line is out. */
static void stop(int failed)
{
#if defined(__arm__) || defined(__aarch64__)
    /* SYS_EXIT with ADP_Stopped_ApplicationExit (0x20026) or
     * ADP_Stopped_RunTimeErrorUnknown (0x20023). */
#if defined(__aarch64__)
    static unsigned long block[2];
    block[0] = failed ? 0x20023 : 0x20026;
    block[1] = (unsigned long)failed;
    register unsigned long op __asm__("x0") = 0x18;
    register unsigned long arg __asm__("x1") = (unsigned long)block;
    __asm__ volatile("hlt #0xf000" : : "r"(op), "r"(arg) : "memory");
#else
    register unsigned long op __asm__("r0") = 0x18;
    register unsigned long arg __asm__("r1") = failed ? 0x20023 : 0x20026;
    __asm__ volatile("svc #0x123456" : : "r"(op), "r"(arg) : "memory");
#endif
#elif defined(__riscv)
    *(volatile unsigned int *)SIFIVE_TEST = failed ? (((unsigned int)failed << 16) | 0x3333) : 0x5555;
#elif defined(__mips64)
    /* Malta's software reset; with -no-reboot QEMU ends there. */
    (void)failed;
    *(volatile unsigned int *)MALTA_SOFTRES = 0x42;
#else
    (void)failed;
#endif
    for (;;)
        ;
}

/* ---- The checks. ---- */

static int failures;

static void check(int ok, const char *what)
{
    if (!ok) {
        failures++;
        say("  FAIL ");
        say(what);
        say("\n");
    }
}

static jmp_buf jump;

/* Uses as many registers as the compiler will give it - every value is
 * live to the end - then jumps. A longjmp that did not put back the
 * callee-saved registers would leave these in them. */
__attribute__((noinline)) static void clobber_and_jump(int value)
{
    volatile int seed = 7;
    long a = seed, b = a * 3, c = b + 5, d = c * 7, e = d - 11, f = e * 13, g = f + 17, h = g * 19;
    long i = h - 23, j = i * 29, k = j + 31, l = k * 37, m = l - 41, n = m * 43;
    double fa = seed * 1.5, fb = fa * 2.5, fc = fb + 3.5, fd = fc * 4.5, fe = fd - 5.5, ff = fe * 6.5;
    double fg = ff + 7.5, fh = fg * 8.5, fi = fh - 9.5, fj = fi * 10.5, fk = fj + 11.5, fl = fk * 12.5;
    volatile long sink = a + b + c + d + e + f + g + h + i + j + k + l + m + n;
    volatile double fsink = fa + fb + fc + fd + fe + ff + fg + fh + fi + fj + fk + fl;
    (void)sink;
    (void)fsink;
    /* And every callee-saved FP register overwritten outright: a
     * compiler that needed none of them above would leave them as they
     * were, and a longjmp that forgot them would not be seen. Declared
     * clobbered, so this function would put them back on its way out -
     * which it never takes. */
#if defined(__arm__)
    __asm__ volatile("vmov.f64 d8, #1.0\n vmov.f64 d9, #1.0\n vmov.f64 d10, #1.0\n vmov.f64 d11, #1.0\n"
                     "vmov.f64 d12, #1.0\n vmov.f64 d13, #1.0\n vmov.f64 d14, #1.0\n vmov.f64 d15, #1.0"
                     : : : "d8", "d9", "d10", "d11", "d12", "d13", "d14", "d15");
#elif defined(__aarch64__)
    __asm__ volatile("fmov d8, #1.0\n fmov d9, #1.0\n fmov d10, #1.0\n fmov d11, #1.0\n"
                     "fmov d12, #1.0\n fmov d13, #1.0\n fmov d14, #1.0\n fmov d15, #1.0"
                     : : : "d8", "d9", "d10", "d11", "d12", "d13", "d14", "d15");
#elif defined(__riscv)
    __asm__ volatile("fcvt.d.w fs0, zero\n fcvt.d.w fs1, zero\n fcvt.d.w fs2, zero\n fcvt.d.w fs3, zero\n"
                     "fcvt.d.w fs4, zero\n fcvt.d.w fs5, zero\n fcvt.d.w fs6, zero\n fcvt.d.w fs7, zero\n"
                     "fcvt.d.w fs8, zero\n fcvt.d.w fs9, zero\n fcvt.d.w fs10, zero\n fcvt.d.w fs11, zero"
                     : : : "fs0", "fs1", "fs2", "fs3", "fs4", "fs5", "fs6", "fs7", "fs8", "fs9", "fs10", "fs11");
#elif defined(__loongarch64)
    __asm__ volatile("movgr2fr.d $fs0, $zero\n movgr2fr.d $fs1, $zero\n movgr2fr.d $fs2, $zero\n movgr2fr.d $fs3, $zero\n"
                     "movgr2fr.d $fs4, $zero\n movgr2fr.d $fs5, $zero\n movgr2fr.d $fs6, $zero\n movgr2fr.d $fs7, $zero"
                     : : : "$fs0", "$fs1", "$fs2", "$fs3", "$fs4", "$fs5", "$fs6", "$fs7");
#endif
    longjmp(jump, value);
}

__attribute__((noinline)) static void check_setjmp(void)
{
    volatile int seed = 3;
    /* Kept across the jump in callee-saved registers - not volatile,
     * and not changed after setjmp, so C promises their values. */
    long a = seed * 1000003L, b = seed * 2000029L, c = seed * 3000017L, d = seed * 4000037L;
    long e = seed * 5000011L, f = seed * 6000101L, g = seed * 7000003L, h = seed * 8000009L;
    /* Each from a volatile double of its own, read before setjmp: the
     * compiler cannot work them out again afterwards from an integer it
     * kept, as it would seed * 0.125, so they stay in FP registers. */
    volatile double v1 = 0.375, v2 = 3.1875, v3 = 10.5, v4 = 23.25, v5 = 1.5, v6 = 2.25, v7 = 6.125, v8 = 9.0625;
    double x = v1, y = v2, z = v3, w = v4, x2 = v5, y2 = v6, z2 = v7, w2 = v8;
    volatile int round = 0;
    int got = setjmp(jump);
    if (round == 0) {
        check(got == 0, "setjmp returns 0 the first time");
        round = 1;
        clobber_and_jump(42);
    }
    if (round == 1) {
        check(got == 42, "setjmp returns longjmp's value");
        round = 2;
        clobber_and_jump(0);
    }
    check(round == 2 && got == 1, "longjmp(b, 0) makes setjmp return 1");
    check(a == 3000009L && b == 6000087L && c == 9000051L && d == 12000111L, "integer registers kept (1)");
    check(e == 15000033L && f == 18000303L && g == 21000009L && h == 24000027L, "integer registers kept (2)");
    check(x == 0.375 && y == 3.1875 && z == 10.5 && w == 23.25, "floating-point registers kept (1)");
    check(x2 == 1.5 && y2 == 2.25 && z2 == 6.125 && w2 == 9.0625, "floating-point registers kept (2)");
}

/* x rounded to an integer by the current mode: 2^52 added (taken away
 * for a negative x, so that the sum keeps x's sign and rounding toward
 * zero truncates the right way), then taken away again, leaves no bits
 * below the point. volatile: not folded at compile time in the default
 * mode. */
static double round_now(double x)
{
    volatile double big = 4503599627370496.0, v = x;
    if (x < 0) {
        volatile double sum = v - big;
        return sum + big;
    }
    volatile double sum = v + big;
    return sum - big;
}

static void check_rounding(void)
{
    static const struct {
        int mode;
        const char *name;
        double up, down; /* 2.5 and -2.5 rounded */
    } modes[] = {
        {FE_TONEAREST, "to nearest", 2.0, -2.0},
        {FE_UPWARD, "upward", 3.0, -2.0},
        {FE_DOWNWARD, "downward", 2.0, -3.0},
        {FE_TOWARDZERO, "toward zero", 2.0, -2.0},
    };
    volatile double one = 1.0, three = 3.0;
    double third_up = 0, third_down = 0, third_zero = 0;
    for (unsigned int i = 0; i < sizeof modes / sizeof modes[0]; i++) {
        int set = fesetround(modes[i].mode);
        check(set == 0, "fesetround accepts each mode");
        check(fegetround() == modes[i].mode, "fegetround says the mode set");
        if (round_now(2.5) != modes[i].up || round_now(-2.5) != modes[i].down) {
            say("  (mode ");
            say(modes[i].name);
            say(")\n");
            check(0, "2.5 and -2.5 round as the mode says");
        }
        volatile double third = one / three;
        if (modes[i].mode == FE_UPWARD)
            third_up = third;
        if (modes[i].mode == FE_DOWNWARD)
            third_down = third;
        if (modes[i].mode == FE_TOWARDZERO)
            third_zero = third;
    }
    check(third_up > third_down, "1/3 upward is above 1/3 downward");
    check(third_zero == third_down, "1/3 toward zero is 1/3 downward");
    check(fesetround(12345) != 0, "fesetround refuses a mode that is none");
    check(fesetround(FE_TONEAREST) == 0 && fegetround() == FE_TONEAREST, "back to nearest");
}

static void check_flags(void)
{
    volatile double zero = 0.0, one = 1.0, three = 3.0, r;
    feclearexcept(FE_ALL_EXCEPT);
    check(fetestexcept(FE_ALL_EXCEPT) == 0, "no flag after feclearexcept");
    r = one / zero;
    check(fetestexcept(FE_DIVBYZERO) == FE_DIVBYZERO, "1/0 raises FE_DIVBYZERO");
    check(fetestexcept(FE_INVALID | FE_INEXACT) == 0, "1/0 raises nothing else");
    feclearexcept(FE_DIVBYZERO);
    check(fetestexcept(FE_ALL_EXCEPT) == 0, "feclearexcept clears FE_DIVBYZERO");
    r = zero / zero;
    check(fetestexcept(FE_INVALID) == FE_INVALID, "0/0 raises FE_INVALID");
    feclearexcept(FE_INVALID);
    check(fetestexcept(FE_INVALID) == 0, "feclearexcept clears FE_INVALID");
    r = one / three;
    check(fetestexcept(FE_INEXACT) == FE_INEXACT, "1/3 raises FE_INEXACT");
    feclearexcept(FE_ALL_EXCEPT);
    feraiseexcept(FE_OVERFLOW | FE_UNDERFLOW);
    check(fetestexcept(FE_ALL_EXCEPT) == (FE_OVERFLOW | FE_UNDERFLOW), "feraiseexcept raises those and no other");
    feraiseexcept(FE_INVALID);
    check(fetestexcept(FE_INVALID) == FE_INVALID, "feraiseexcept raises FE_INVALID");
    fexcept_t saved;
    fegetexceptflag(&saved, FE_ALL_EXCEPT);
    feclearexcept(FE_ALL_EXCEPT);
    fesetexceptflag(&saved, FE_OVERFLOW);
    check(fetestexcept(FE_ALL_EXCEPT) == FE_OVERFLOW, "fesetexceptflag puts back the one asked for");
    feclearexcept(FE_ALL_EXCEPT);
    (void)r;
}

static void check_environment(void)
{
    fenv_t saved;
    feclearexcept(FE_ALL_EXCEPT);
    fesetround(FE_UPWARD);
    feraiseexcept(FE_DIVBYZERO);
    fegetenv(&saved);
    fesetenv(FE_DFL_ENV);
    check(fegetround() == FE_TONEAREST, "FE_DFL_ENV rounds to nearest");
    check(fetestexcept(FE_ALL_EXCEPT) == 0, "FE_DFL_ENV has no flag");
    check(round_now(2.5) == 2.0, "FE_DFL_ENV rounds 2.5 to 2");
    fesetenv(&saved);
    check(fegetround() == FE_UPWARD, "fesetenv puts the mode back");
    check(fetestexcept(FE_ALL_EXCEPT) == FE_DIVBYZERO, "fesetenv puts the flags back");
    check(round_now(2.5) == 3.0, "fesetenv's mode rounds");
    feholdexcept(&saved);
    check(fetestexcept(FE_ALL_EXCEPT) == 0, "feholdexcept clears the flags");
    feraiseexcept(FE_INEXACT);
    feupdateenv(&saved);
    check(fetestexcept(FE_ALL_EXCEPT) == (FE_DIVBYZERO | FE_INEXACT), "feupdateenv keeps both");
    fesetenv(FE_DFL_ENV);
}

#if defined(__mips64) || (defined(__sparc__) && defined(__arch64__))
/* long double (k173-7): IEEE's 128 bits, done in software. Every value
 * passes through a volatile, so nothing is folded at compile time. */
static void check_long_double(void)
{
    volatile long double a = 1.5L, b = 2.25L, zero = 0.0L, tiny = 1e-30L, one = 1.0L;
    volatile long double r;
    r = a + b;
    check(r == 3.75L, "long double: 1.5 + 2.25 is 3.75");
    r = b - a;
    check(r == 0.75L, "long double: 2.25 - 1.5 is 0.75");
    r = a * b;
    check(r == 3.375L, "long double: 1.5 * 2.25 is 3.375");
    r = b / a;
    check(r == 1.5L, "long double: 2.25 / 1.5 is 1.5");
    r = one + tiny;
    check(r != one, "long double: 1 + 1e-30 is not 1 (113 bits, not a double's 53)");
    r = -b;
    check(r == -2.25L, "long double: -2.25");
    /* Each comparison, both ways round, and with a NaN: false but for !=. */
    check(a < b && !(b < a) && !(a < a), "long double: <");
    check(a <= b && !(b <= a) && a <= a, "long double: <=");
    check(b > a && !(a > b) && !(a > a), "long double: >");
    check(b >= a && !(a >= b) && a >= a, "long double: >=");
    check(a == a && !(a == b), "long double: ==");
    check(a != b && !(a != a), "long double: !=");
    volatile long double nan = zero / zero;
    check(!(nan == nan) && nan != nan, "long double: a NaN is not itself");
    check(!(nan < a) && !(nan <= a) && !(nan > a) && !(nan >= a), "long double: a NaN is unordered");
    check(!(a < nan) && !(a <= nan) && !(a > nan) && !(a >= nan), "long double: unordered the other way");
    check(__builtin_isunordered(nan, a) && !__builtin_isunordered(a, b), "long double: isunordered");
    /* Conversions to the other types... */
    volatile long double big = 1e19L, minus = -2.75L, million = 4000000000.0L;
    check((double)b == 2.25 && (float)b == 2.25f, "long double: to double and float");
    check((int)minus == -2 && (unsigned)million == 4000000000u, "long double: to int and unsigned");
    check((long)minus == -2 && (unsigned long)big == 10000000000000000000UL, "long double: to long and unsigned long");
    /* ... and from them. */
    volatile int i = -7;
    volatile unsigned u = 4000000000u;
    volatile long l = -9000000000000000000L;
    volatile unsigned long ul = 18000000000000000000UL;
    volatile float f = 0.5f;
    volatile double d = 0.1;
    r = i;
    check(r == -7.0L, "long double: from int");
    r = u;
    check(r == 4000000000.0L, "long double: from unsigned");
    r = l;
    check(r == -9e18L, "long double: from long");
    r = ul;
    check(r == 1.8e19L, "long double: from unsigned long");
    r = f;
    check(r == 0.5L, "long double: from float");
    r = d;
    check((double)r == 0.1 && r != 0.1L, "long double: from double, exactly the double");
}
#endif

void percpu_main(void)
{
    say("percpu-test: setjmp, longjmp and fenv on " PERCPU_NAME "\n");
    check_setjmp();
    check_rounding();
    check_flags();
    check_environment();
#if defined(__mips64) || (defined(__sparc__) && defined(__arch64__))
    check_long_double();
#endif
    if (failures) {
        say("percpu-test: FAILED (");
        say_number((unsigned long)failures);
        say(")\n");
    } else {
        say("percpu-test: passed\n");
    }
    stop(failures);
}

/* The start: a stack, the FP unit on, then percpu_main. Each machine
 * starts in its most privileged mode at the ELF's entry. */
__asm__(".text\n"
        ".global _start\n"
#if defined(__arm__)
        ".arm\n"
        "_start:\n"
        "    ldr sp, =percpu_stack_top\n"
        "    mrc p15, 0, r0, c1, c0, 2\n" /* CPACR: cp10 and cp11, full access */
        "    orr r0, r0, #(0xf << 20)\n"
        "    mcr p15, 0, r0, c1, c0, 2\n"
        "    isb\n"
        "    mov r0, #0x40000000\n" /* FPEXC.EN */
        "    vmsr fpexc, r0\n"
        "    bl percpu_main\n"
        "1:  b 1b\n"
#elif defined(__aarch64__)
        "_start:\n"
        "    ldr x0, =percpu_stack_top\n"
        "    mov sp, x0\n"
        "    mov x0, #(3 << 20)\n" /* CPACR_EL1.FPEN */
        "    msr cpacr_el1, x0\n"
        "    isb\n"
        "    bl percpu_main\n"
        "1:  b 1b\n"
#elif defined(__riscv)
        "_start:\n"
        "    la sp, percpu_stack_top\n"
        "    li t0, 0x2000\n" /* mstatus.FS: initial */
        "    csrs mstatus, t0\n"
        "    csrwi fcsr, 0\n"
        "    call percpu_main\n"
        "1:  j 1b\n"
#elif defined(__loongarch64)
        "_start:\n"
        "    la.pcrel $sp, percpu_stack_top\n"
        "    li.w $t0, 1\n" /* EUEN.FPE */
        "    csrwr $t0, 0x2\n"
        "    movgr2fcsr $fcsr0, $zero\n"
        "    bl percpu_main\n"
        "1:  b 1b\n"
#elif defined(__mips64)
        /* Malta (k173-7): QEMU's boot code jumps here in kernel mode.
         * Status.CU1 (bit 29) lets the FPU in, FR (bit 26) makes it 32
         * registers of 64 bits, as n64 wants. */
        ".set push\n"
        ".set noreorder\n"
        "_start:\n"
        "    dla $sp, percpu_stack_top\n"
        "    mfc0 $12, $12\n"
        "    lui $13, 0x2400\n"
        "    or $12, $12, $13\n"
        "    mtc0 $12, $12\n"
        "    ehb\n"
        "    ctc1 $0, $31\n"
        "    jal percpu_main\n"
        "    nop\n"
        "1:  b 1b\n"
        "    nop\n"
        ".set pop\n"
#elif defined(__sparc__) && defined(__arch64__)
        /* sun4u (k173-7): OpenBIOS loads the image at physical 0x404000
         * and jumps to its first byte at its own virtual address for it,
         * 0x40004000 (TheKernel's arch/sparc64/entry.rs), mapping no more
         * than the start of it for instructions. So, as the kernel does,
         * a locked 4 MiB TTE, data and instruction - VA 0x400000 to PA
         * 0x400000: valid, 4 MiB, locked, cacheable, privileged, writable
         * - and a jump to where the image is linked. Interrupts off, the
         * FPU on (PSTATE.PEF, FPRS.FEF), privileged; OpenBIOS's trap
         * table still takes the windows' spills and fills. A stack of
         * our own, biased by 2047 below a minimal frame. */
        "_start:\n"
        "    wrpr %g0, 0x14, %pstate\n"
        "    mov 7, %g2\n"
        "    sllx %g2, 61, %g2\n"
        "    sethi %hi(0x400000), %g3\n"
        "    or %g3, 0x76, %g3\n"
        "    or %g2, %g3, %g2\n"
        "    sethi %hi(0x400000), %g4\n"
        "    mov 0x30, %g1\n"
        "    stxa %g4, [%g1] 0x58\n"
        "    stxa %g2, [%g0] 0x5c\n"
        "    membar #Sync\n"
        "    stxa %g4, [%g1] 0x50\n"
        "    stxa %g2, [%g0] 0x54\n"
        "    rd %pc, %g5\n"
        "    flush %g5\n"
        "    sethi %hi(2f), %g1\n"
        "    jmpl %g1 + %lo(2f), %g0\n"
        "    nop\n"
        "2:  sethi %hi(percpu_stack_top), %g1\n"
        "    or %g1, %lo(percpu_stack_top), %g1\n"
        "    sub %g1, 2239, %sp\n"
        "    wr %g0, 4, %fprs\n"
        "    call percpu_main\n"
        "    nop\n"
        "1:  ba 1b\n"
        "    nop\n"
#else
        /* Built only (no QEMU here): the entry is never run. */
        "_start:\n"
#endif
);

__attribute__((aligned(16))) char percpu_stack[16384];
__asm__(".data\n"
        ".global percpu_stack_top\n"
        ".set percpu_stack_top, percpu_stack + 16384\n");
