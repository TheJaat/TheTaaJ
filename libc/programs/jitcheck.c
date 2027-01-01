/* jitcheck.c - code made at run time (jit-1, the user's option A for
 * llvmpipe, lavapipe and a browser's JavaScript): what a JIT does, and
 * what stays refused.
 *
 * With the jit handle (jitcheck.manifest says `uses jit`):
 *   - machine code for `return 42` written into an anonymous page,
 *     mprotect(PROT_READ | PROT_EXEC) straight from read-write (LLVM's
 *     way), called: 42; and `return 7` in a second page made read-only
 *     first, then code: 7. The code reads back as written.
 *   - one way: that page made writable again, read-only, or PROT_NONE:
 *     EACCES; a write to it faults (SIGSEGV), and it still returns 42.
 *   - never writable and executable: mprotect and mmap with
 *     PROT_WRITE | PROT_EXEC, EACCES.
 *   - only anonymous private memory: a file's mapping (mmap with
 *     PROT_EXEC, or mprotect of its mapping) and MAP_SHARED, EACCES.
 *   - data does not run: a jump into a read-write page faults; and a
 *     page made code before anything was written in it is zeros (a
 *     jump there faults too: SIGSEGV, or SIGILL where zeros are an
 *     undefined instruction).
 *   - frozen (webkit-1, taaj_freeze): a page frozen read-only is never
 *     made code - mprotect EACCES, the kernel asked directly with every
 *     handle below 256 (the jit handle among them) AccessDenied - and
 *     code is never frozen (EINVAL).
 * Without it (jitdeny: the same program, with no manifest): every
 * PROT_EXEC is EACCES, and the code never runs - and the kernel, asked
 * directly past libc with every handle number below 256, refuses each
 * (AccessDenied), as it refuses a file's mapping with any handle.
 *
 * Each line "jitcheck: ..." (or "jitdeny: ..."); at the end "N checks,
 * all passed" or a WRONG line for each that failed. */

#include <errno.h>
#include <fcntl.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

#ifndef JITCHECK_WITHOUT
#define NAME "jitcheck"
#else
#define NAME "jitdeny"
#endif

static int checks, failed;

static void check(int ok, const char *what)
{
    checks++;
    if (!ok) {
        failed++;
        printf(NAME ": WRONG: %s (errno %d)\n", what, errno);
    }
}

/* `return VALUE` (VALUE < 256) for this CPU, written at `at`; its
 * length. */
static size_t write_return(unsigned char *at, unsigned value)
{
#if defined(__x86_64__) || defined(__i386__)
    const unsigned char code[] = { 0xB8, (unsigned char)value, 0, 0, 0, 0xC3 }; /* mov eax, VALUE; ret */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__arm__)
    const unsigned code[] = { 0xE3A00000u | value, 0xE12FFF1Eu }; /* A32: mov r0, #VALUE; bx lr */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__aarch64__)
    const unsigned code[] = { 0x52800000u | (value << 5), 0xD65F03C0u }; /* mov w0, #VALUE; ret */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__riscv)
    const unsigned code[] = { 0x00000513u | (value << 20), 0x00008067u }; /* li a0, VALUE; ret */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__loongarch64)
    const unsigned code[] = { 0x02800004u | (value << 10), 0x4C000020u }; /* addi.w $a0, $zero, VALUE; jirl $zero, $ra, 0 */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__powerpc64__)
    const unsigned code[] = { 0x38600000u | value, 0x4E800020u }; /* li r3, VALUE; blr */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__s390x__)
    const unsigned char code[] = { 0xA7, 0x29, 0x00, (unsigned char)value, 0x07, 0xFE }; /* lghi %r2, VALUE; br %r14 */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__mips64)
    const unsigned code[] = { 0x03E00008u, 0x24020000u | value }; /* jr $ra; addiu $v0, $zero, VALUE (the delay slot) */
    memcpy(at, code, sizeof code);
    return sizeof code;
#elif defined(__sparc__) && defined(__arch64__)
    const unsigned code[] = { 0x81C3E008u, 0x90102000u | value }; /* retl; mov VALUE, %o0 (the delay slot) */
    memcpy(at, code, sizeof code);
    return sizeof code;
#else
#error "jitcheck: no machine code for this CPU"
#endif
}

/* MEMORY_PROTECT's READ_EXECUTE asked of the kernel itself, past libc's
 * checks, with `handle` as the jit handle: the kernel's answer (0, or
 * minus an abi::Error). Only where the program knows the system call
 * (x86_64, AArch64, and the 32-bit CPUs' argument block: i686, ARMv7,
 * RV32 - ports-32-jit-1); elsewhere -1000, and the checks that use it
 * are not made. */
#define MEMORY_PROTECT 43
#define READ_EXECUTE 3
#define ACCESS_DENIED (-5)
#define NO_RAW_CALL (-1000)
static long long raw_protect_code(void *start, size_t length, unsigned long long handle)
{
#if defined(__x86_64__)
    long long result;
    register unsigned long long r10 __asm__("r10") = handle;
    __asm__ volatile("syscall"
                     : "=a"(result)
                     : "a"((unsigned long long)MEMORY_PROTECT), "D"(start), "S"(length), "d"((unsigned long long)READ_EXECUTE), "r"(r10)
                     : "rcx", "r11", "memory");
    return result;
#elif defined(__aarch64__)
    register unsigned long long x8 __asm__("x8") = MEMORY_PROTECT;
    register unsigned long long x0 __asm__("x0") = (unsigned long long)start;
    register unsigned long long x1 __asm__("x1") = length;
    register unsigned long long x2 __asm__("x2") = READ_EXECUTE;
    register unsigned long long x3 __asm__("x3") = handle;
    __asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2), "r"(x3) : "memory");
    return (long long)x0;
#elif defined(__i386__) || defined(__arm__) || (defined(__riscv) && __riscv_xlen == 32)
    /* The six arguments as a block of u64s (abi::Arguments), its address
     * in ebx, r0 or a0; the answer in edx:eax, r1:r0 or a1:a0. */
    unsigned long long block[6] = { (unsigned long long)(unsigned long)start, length, READ_EXECUTE, handle, 0, 0 };
    unsigned low, high;
#if defined(__i386__)
    __asm__ volatile("int $0x80" : "=a"(low), "=d"(high) : "a"(MEMORY_PROTECT), "b"(block) : "memory");
#elif defined(__arm__)
    register unsigned r7 __asm__("r7") = MEMORY_PROTECT;
    register unsigned r0 __asm__("r0") = (unsigned)block;
    register unsigned r1 __asm__("r1");
    __asm__ volatile("svc #0" : "+r"(r0), "=r"(r1) : "r"(r7) : "memory");
    low = r0;
    high = r1;
#else
    register unsigned a7 __asm__("a7") = MEMORY_PROTECT;
    register unsigned a0 __asm__("a0") = (unsigned)block;
    register unsigned a1 __asm__("a1");
    __asm__ volatile("ecall" : "+r"(a0), "=r"(a1) : "r"(a7) : "memory");
    low = a0;
    high = a1;
#endif
    return (long long)((unsigned long long)high << 32 | low);
#else
    (void)start;
    (void)length;
    (void)handle;
    return NO_RAW_CALL;
#endif
}

/* The answers of raw_protect_code for every handle number below 256:
 * whether none was 0, and each was `refusal` (any refusal, if 0). */
static int no_handle_makes_code(void *start, size_t length, long long refusal)
{
    for (unsigned long long handle = 0; handle < 256; handle++) {
        long long answer = raw_protect_code(start, length, handle);
        if (answer == NO_RAW_CALL)
            return 1;
        if (answer == 0 || (refusal != 0 && answer != refusal)) {
            printf(NAME ": handle %llu: the kernel answered %lld\n", handle, answer);
            return 0;
        }
    }
    return 1;
}

typedef int (*function)(void);

/* `at` as a function: through memcpy, as C has no conversion from a
 * data pointer to a function pointer. */
static function as_function(void *at)
{
    function f;
    memcpy(&f, &at, sizeof f);
    return f;
}

static sigjmp_buf back;
static volatile sig_atomic_t faulted;

static void on_fault(int signal)
{
    (void)signal;
    faulted = 1;
    siglongjmp(back, 1);
}

/* Whether calling `at` faults; else its value in `*value`. */
static int call_faults(void *at, int *value)
{
    faulted = 0;
    if (sigsetjmp(back, 1) == 0)
        *value = as_function(at)();
    return faulted;
}

/* Whether writing a byte at `at` faults. */
static int write_faults(volatile unsigned char *at)
{
    faulted = 0;
    if (sigsetjmp(back, 1) == 0)
        *at = 0x90;
    return faulted;
}

int main(void)
{
    size_t page = (size_t)getpagesize();
    struct sigaction fault = { 0 };
    fault.sa_handler = on_fault;
    sigemptyset(&fault.sa_mask);
    sigaction(SIGSEGV, &fault, NULL);
    sigaction(SIGBUS, &fault, NULL);
    /* Zeros run are a fault too, of another kind: since ports-64-jit-1
     * an untouched page made code gets a zeroed frame of its own,
     * runnable (the shared zero page with NO_EXECUTE faulted for ever),
     * and a jump there runs zeros - x86's `add [rax], al`, a SIGSEGV on
     * the code page, but AArch64's `udf`, an undefined instruction:
     * SIGILL, which killed jitcheck (stack-night-1's aarch64-jit). */
    sigaction(SIGILL, &fault, NULL);

    unsigned char *pages = mmap(NULL, 4 * page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (pages == MAP_FAILED) {
        printf(NAME ": WRONG: no memory to start with\n");
        return 1;
    }
    unsigned char *first = pages, *second = pages + page, *third = pages + 2 * page, *untouched = pages + 3 * page;
    size_t length = write_return(first, 42);
    write_return(second, 7);
    write_return(third, 9);
    int value = 0;
    (void)untouched;
    (void)length;

    /* Data does not run, with or without the handle. */
    check(call_faults(third, &value), "a jump into a read-write page did not fault");

#ifndef JITCHECK_WITHOUT
    /* Read-write straight to code (LLVM's SectionMemoryManager). */
    check(mprotect(first, page, PROT_READ | PROT_EXEC) == 0, "mprotect from read-write to read-and-run");
    value = 0;
    check(!call_faults(first, &value) && value == 42, "the code written did not return 42");
    unsigned char expected[16];
    write_return(expected, 42);
    check(memcmp(first, expected, length) == 0, "the code does not read back as written");
    /* Read-only first, then code. */
    check(mprotect(second, page, PROT_READ) == 0 && mprotect(second, page, PROT_READ | PROT_EXEC) == 0,
          "mprotect from read-only to read-and-run");
    value = 0;
    check(!call_faults(second, &value) && value == 7, "the second page's code did not return 7");
    printf(NAME ": code written at run time ran: %d and %d\n", as_function(first)(), as_function(second)());

    /* One way. */
    errno = 0;
    check(mprotect(first, page, PROT_READ | PROT_WRITE) == -1 && errno == EACCES, "code made writable again");
    errno = 0;
    check(mprotect(first, page, PROT_READ) == -1 && errno == EACCES, "code made read-only (then writable)");
    errno = 0;
    check(mprotect(first, page, PROT_NONE) == -1 && errno == EACCES, "code put out of reach");
    errno = 0;
    check(mprotect(first, 2 * page, PROT_READ | PROT_WRITE) == -1 && errno == EACCES, "two pages of code made writable");
    check(write_faults(first), "a write to code did not fault");
    value = 0;
    check(!call_faults(first, &value) && value == 42, "the code changed after the refusals");
    check(mprotect(first, page, PROT_READ | PROT_EXEC) == 0, "code made code again (nothing changes)");
    printf(NAME ": code stays code: writable, read-only and none refused, a write faults\n");

    /* Never writable and executable at once. */
    errno = 0;
    check(mprotect(third, page, PROT_READ | PROT_WRITE | PROT_EXEC) == -1 && errno == EACCES, "mprotect to write and run");
    errno = 0;
    check(mprotect(third, page, PROT_WRITE | PROT_EXEC) == -1 && errno == EACCES, "mprotect to write and run (no read)");
    errno = 0;
    check(mmap(NULL, page, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == MAP_FAILED
              && errno == EACCES,
          "mmap to write and run");
    check(write_faults(third) == 0, "the page refused write-and-run did not stay as it was (writable)");

    /* Only anonymous private memory. */
    errno = 0;
    check(mmap(NULL, page, PROT_READ | PROT_EXEC, MAP_SHARED | MAP_ANONYMOUS, -1, 0) == MAP_FAILED && errno == EACCES,
          "shared memory made code");
    int fd = open("welcome", O_RDONLY);
    check(fd >= 0, "the test disk's welcome file opened");
    if (fd >= 0) {
        errno = 0;
        check(mmap(NULL, page, PROT_READ | PROT_EXEC, MAP_PRIVATE, fd, 0) == MAP_FAILED && errno == EACCES,
              "a file mapped to run");
        void *file = mmap(NULL, page, PROT_READ, MAP_PRIVATE, fd, 0);
        check(file != MAP_FAILED, "the file mapped to read");
        if (file != MAP_FAILED) {
            errno = 0;
            check(mprotect(file, page, PROT_READ | PROT_EXEC) == -1 && errno == EACCES, "a file's mapping made code");
            /* The kernel refuses it too, past libc, whichever handle is
             * shown: AccessDenied for any but the jit handle, BadAddress
             * for that one - a memory object is never reserved memory. */
            check(no_handle_makes_code(file, page, 0), "the kernel made a file's mapping code");
            munmap(file, page);
        }
        void *written = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
        check(written != MAP_FAILED, "the file mapped privately to write");
        if (written != MAP_FAILED) {
            errno = 0;
            check(mprotect(written, page, PROT_READ | PROT_EXEC) == -1 && errno == EACCES, "a file's private writable mapping made code");
            munmap(written, page);
        }
        close(fd);
    }
    printf(NAME ": write-and-run, shared memory and files refused\n");

    /* A page made code before anything was written in it: zeros; a jump
     * there faults (SIGSEGV or SIGILL, as the CPU takes zeros). */
    check(mprotect(untouched, page, PROT_READ | PROT_EXEC) == 0, "an untouched page made code");
    check(untouched[0] == 0 && untouched[page - 1] == 0, "an untouched page made code reads zeros");
    check(call_faults(untouched, &value), "a jump into an untouched page made code did not fault");

    /* mmap with PROT_EXEC: anonymous private memory, zeros. */
    unsigned char *mapped = mmap(NULL, page, PROT_READ | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(mapped != MAP_FAILED && mapped[0] == 0, "mmap of read-and-run anonymous memory");
    if (mapped != MAP_FAILED) {
        errno = 0;
        check(mprotect(mapped, page, PROT_READ | PROT_WRITE) == -1 && errno == EACCES, "mmap's code made writable");
        check(munmap(mapped, page) == 0, "code unmapped");
    }

    /* Frozen (webkit-1): a page frozen read-only is never made code,
     * with the jit handle or without, by libc or by the kernel asked
     * directly - and code is never frozen. */
    unsigned char *frozen = mmap(NULL, page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(frozen != MAP_FAILED && write_return(frozen, 5) > 0 && taaj_freeze(frozen, page, PROT_READ) == 0,
          "a page with code written in it not frozen");
    errno = 0;
    check(frozen != MAP_FAILED && mprotect(frozen, page, PROT_READ | PROT_EXEC) == -1 && errno == EACCES,
          "a frozen page made code, with the jit handle");
    check(frozen != MAP_FAILED && no_handle_makes_code(frozen, page, ACCESS_DENIED),
          "the kernel made a frozen page code, with some handle - the jit handle among them");
    check(frozen != MAP_FAILED && call_faults(frozen, &value), "a frozen page's bytes ran");
    errno = 0;
    check(taaj_freeze(second, page, PROT_READ) == -1 && errno == EINVAL && !call_faults(second, &value) && value == 7,
          "code frozen, or changed by the refusal");
    printf(NAME ": frozen pages never become code, and code is never frozen\n");
#else
    /* No jit handle: every PROT_EXEC refused, and nothing runs. */
    errno = 0;
    check(mprotect(first, page, PROT_READ | PROT_EXEC) == -1 && errno == EACCES, "mprotect to read-and-run without the jit handle");
    errno = 0;
    check(mprotect(second, page, PROT_READ) == 0 && mprotect(second, page, PROT_READ | PROT_EXEC) == -1 && errno == EACCES,
          "mprotect from read-only to read-and-run without the jit handle");
    errno = 0;
    check(mmap(NULL, page, PROT_READ | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == MAP_FAILED && errno == EACCES,
          "mmap to read-and-run without the jit handle");
    errno = 0;
    check(mprotect(third, page, PROT_READ | PROT_WRITE | PROT_EXEC) == -1 && errno == EACCES, "mprotect to write and run");
    /* The kernel itself, past libc: no handle number this program has
     * - it has no jit handle - makes code. */
    check(no_handle_makes_code(first, page, ACCESS_DENIED), "the kernel made code for a handle that is not the jit handle");
    check(call_faults(first, &value), "code ran without the jit handle");
    check(mprotect(first, page, PROT_READ | PROT_WRITE) == 0 && !write_faults(first), "the page refused is still the program's to write");
    printf(NAME ": without the jit handle every PROT_EXEC is refused, and nothing runs\n");
#endif
    munmap(pages, 4 * page);
    if (failed == 0)
        printf(NAME ": %d checks, all passed\n", checks);
    else
        printf(NAME ": %d of %d checks WRONG\n", failed, checks);
    return failed != 0;
}
