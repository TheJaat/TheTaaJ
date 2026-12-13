/* signal.c - signals: handlers, the mask, raise and kill, and the way
 * the kernel's signals come in (signals.rs has the system calls).
 *
 * The kernel delivers a signal only if this file told it the signal is
 * caught: then it starts a thread of the program at
 * __taaj_signal_entry (below) - wherever it was, at the end of a system
 * call or between two instructions - with the registers it had saved
 * on its stack. A signal not caught does what the kernel does by
 * default: nothing, for a few (SIGCHLD and its kin), or the end of the
 * program, which a shell then reports as ended by that signal.
 *
 * So what the kernel is told follows what the program asked:
 *   caught   signals with a handler - and signals blocked now, unless
 *            ignored: a blocked signal must wait (in `pending`) rather
 *            than end the program, so it comes here to be kept
 *   ignored  signals set to SIG_IGN
 * and it is told again whenever either changes (`tell_kernel`).
 *
 * The mask and the pending set are the process's, not each thread's:
 * pthread_sigmask is sigprocmask. Both are changed with atomic
 * operations, because a handler can run in the middle of anything -
 * including a change to them. */

#include <errno.h>
#include <limits.h>
#include <poll.h>
#include <setjmp.h>
#include <signal.h>
#include <stdatomic.h> /* TCC: __atomic_load_n, __atomic_store_n, __ATOMIC_SEQ_CST */
#include <stdint.h>
#include <stdlib.h>
#include <sys/select.h>
#include <time.h>
#include <unistd.h>

int __taaj_signal_setup(uint64_t entry, uint64_t caught, uint64_t ignored, uint64_t on_stack);
int __taaj_signal_self(int signal);
int __taaj_signal_child(int id, int signal);
int __taaj_signals_must_wait(void);
void __taaj_signal_entry(void);

static struct sigaction actions[NSIG];
/* How many handlers have run: sigsuspend, ppoll and pselect tell by it
 * that one ran as their mask let a pending signal through. */
static unsigned long handled;
static sigset_t blocked;
static sigset_t pending;

static int valid(int signal)
{
    return signal > 0 && signal < NSIG;
}

static sigset_t bit(int signal)
{
    return 1UL << signal;
}

/* What a signal does when nothing was said: most end the program;
 * these few are ignored, and SIGSTOP and its kin stop it (K45, job
 * control) until a SIGCONT. The kernel has the same lists
 * (abi::signal::IGNORED_BY_DEFAULT and STOPPED_BY_DEFAULT). SIGCONT
 * continues a stopped program whatever is said of it - the kernel's
 * doing - and is otherwise ignored. */
static int ignored_by_default(int signal)
{
    return signal == SIGCHLD || signal == SIGURG || signal == SIGWINCH || signal == SIGCONT;
}

static int stopped_by_default(int signal)
{
    return signal == SIGSTOP || signal == SIGTSTP || signal == SIGTTIN || signal == SIGTTOU;
}

/* Signals that mean a fault: the instruction that raised one will raise
 * it again if the handler returns to it. */
static int is_fault(int signal)
{
    return signal == SIGSEGV || signal == SIGBUS || signal == SIGILL || signal == SIGFPE;
}

static sigset_t load(sigset_t *set)
{
    return __atomic_load_n(set, __ATOMIC_SEQ_CST);
}

#if defined(__x86_64__)
/* The bytes __taaj_signal_entry saves the vector registers in: xsave's
 * block for the parts the kernel turned on (CPUID leaf 13's EBX), when
 * it saves them with xsave (leaf 1's ECX bit 27, OSXSAVE) - which, with
 * AVX, has the upper halves of the YMM registers that fxsave leaves
 * out: a handler using AVX would otherwise change them under the code
 * it interrupted. 0: fxsave's 512 bytes, all a CPU without XSAVE has.
 * A multiple of 64, as xsave's alignment. Found once, before the first
 * signal can come. CPUID is written as its bytes: TCC compiles this
 * file too. */
uint64_t __taaj_signal_xsave;

static void find_xsave(void)
{
    static int found;
    if (found)
        return;
    found = 1;
    unsigned a, b, c, d;
    __asm__ volatile(".byte 0x0f, 0xa2" /* cpuid */ : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(1), "c"(0));
    if (!(c & (1u << 27)))
        return;
    __asm__ volatile(".byte 0x0f, 0xa2" /* cpuid */ : "=a"(a), "=b"(b), "=c"(c), "=d"(d) : "a"(13), "c"(0));
    if (b >= 576)
        __taaj_signal_xsave = ((uint64_t)b + 63) & ~(uint64_t)63;
}
#endif

/* Tells the kernel which signals to deliver here and which to drop. */
static void tell_kernel(void)
{
#if defined(__x86_64__)
    find_xsave();
#endif
    sigset_t caught = 0, ignored = 0, on_stack = 0;
    sigset_t now_blocked = load(&blocked);
    for (int signal = 1; signal < NSIG; signal++) {
        sighandler_t handler = actions[signal].sa_handler;
        if (handler == SIG_IGN)
            ignored |= bit(signal);
        else if (handler != SIG_DFL || (now_blocked & bit(signal)))
            caught |= bit(signal);
        /* On the thread's signal stack (sigaltstack), if it has one. */
        if (actions[signal].sa_flags & SA_ONSTACK)
            on_stack |= bit(signal);
    }
    __taaj_signal_setup((uint64_t)(uintptr_t)__taaj_signal_entry, caught, ignored, on_stack);
}

/* The mask now: what an exec gives the program after (J57, spawn.rs). */
uint64_t __taaj_signal_blocked(void)
{
    return load(&blocked);
}

/* The signals kept here, pending (blocked when they came): an exec hands
 * them to the kernel, which keeps them pending for the program after. */
uint64_t __taaj_signal_kept(void)
{
    return load(&pending);
}

/* A program started by an exec (J57, abi::startup::EXEC) learns the mask
 * and the ignored signals of the program before, as Unix's exec leaves
 * them - caught ones are back to their default, which the kernel did
 * already. The kernel has held the masked signals pending since the
 * swap; telling it where signals go ends that hold, and from then this
 * file keeps them (a blocked signal is caught, and waits in `pending`).
 * Called by _start (lib.rs) before the program's code runs. */
void __taaj_signal_inherit(uint64_t mask, uint64_t ignored)
{
    for (int signal = 1; signal < NSIG; signal++)
        if (ignored & bit(signal))
            actions[signal].sa_handler = SIG_IGN;
    mask &= ~(bit(SIGKILL) | bit(SIGSTOP)); /* these two cannot be blocked */
    __atomic_store_n(&blocked, mask, __ATOMIC_SEQ_CST);
    if (mask || ignored)
        tell_kernel();
}

/* The program ends by `signal`, as if nothing had caught it: the kernel
 * is told it is not caught any more, and sent it. */
_Noreturn static void die(int signal)
{
    actions[signal].sa_handler = SIG_DFL;
    __atomic_fetch_and(&blocked, ~bit(signal), __ATOMIC_SEQ_CST);
    tell_kernel();
    __taaj_signal_self(signal);
    _exit(128 + signal); /* not reached: the kernel ends it on the way back */
}

static void deliver_pending(void);

/* Runs what `signal` does now that it is not blocked. */
static void deliver(int signal, void *context)
{
    struct sigaction action = actions[signal];
    if (action.sa_handler == SIG_IGN)
        return;
    if (action.sa_handler == SIG_DFL) {
        if (ignored_by_default(signal))
            return;
        /* A stop signal that waited while blocked: the kernel stops the
         * program for one it does not hand here, and it hands this one
         * no more (it is not blocked now, and its action is the
         * default: tell_kernel has said so) - so it is sent again, to
         * be the kernel's. Back here after a SIGCONT. (Without this,
         * a SIGTSTP blocked across a critical section would be lost.) */
        if (stopped_by_default(signal)) {
            __taaj_signal_self(signal);
            return;
        }
        die(signal);
    }
    if (action.sa_flags & SA_RESETHAND)
        actions[signal].sa_handler = SIG_DFL;
    /* While the handler runs, its mask is blocked too - and the signal
     * itself, unless SA_NODEFER. */
    sigset_t extra = action.sa_mask;
    if (!(action.sa_flags & SA_NODEFER))
        extra |= bit(signal);
    sigset_t before = __atomic_fetch_or(&blocked, extra, __ATOMIC_SEQ_CST);
    if (extra & ~before)
        tell_kernel();
    __atomic_fetch_add(&handled, 1, __ATOMIC_SEQ_CST);
    if (action.sa_flags & SA_SIGINFO) {
        siginfo_t info = {0};
        info.si_signo = signal;
        info.si_pid = getpid();
        action.sa_sigaction(signal, &info, context);
    } else {
        action.sa_handler(signal);
    }
    __atomic_store_n(&blocked, before, __ATOMIC_SEQ_CST);
    tell_kernel();
    deliver_pending();
}

/* Delivers what waited while it was blocked and no longer is. */
static void deliver_pending(void)
{
    for (int signal = 1; signal < NSIG; signal++) {
        if ((load(&pending) & bit(signal)) && !(load(&blocked) & bit(signal))) {
            sigset_t was = __atomic_fetch_and(&pending, ~bit(signal), __ATOMIC_SEQ_CST);
            if (was & bit(signal))
                deliver(signal, 0);
        }
    }
}

/* Where the entry below brings every signal the kernel delivers:
 * `context` is the abi::signal::Context of the code it interrupted. */
void __taaj_signal_dispatch(int signal, void *context)
{
    if (!valid(signal))
        return;
    int is_blocked = (load(&blocked) & bit(signal)) != 0;
    /* A fault that cannot be handled - blocked, or meant to end the
     * program - must not return to its instruction, which would only
     * fault again: it ends the program now. */
    if (is_fault(signal) && (is_blocked || actions[signal].sa_handler == SIG_DFL))
        die(signal);
    /* Or the thread is where no handler may run (libc's descriptor
     * table's lock held - threads.rs, `signals_wait`): the signal waits,
     * as a blocked one does, and is delivered when that part ends
     * (`__taaj_signal_run_waiting`). Run now, a handler calling write()
     * would wait for a lock its own thread holds, for ever (wake-lost-1:
     * ctest's hang, TheJat-WSL's mailbox 37). Not a fault: its
     * instruction would only fault again. */
    if (is_blocked || (!is_fault(signal) && __taaj_signals_must_wait())) {
        __atomic_fetch_or(&pending, bit(signal), __ATOMIC_SEQ_CST);
        return;
    }
    deliver(signal, context);
}

/* What waited while the thread was where no handler may run: delivered
 * now that it has left (descriptors.rs, `with`). */
void __taaj_signal_run_waiting(void)
{
    if (load(&pending) & ~load(&blocked))
        deliver_pending();
}

/* The entry: started by the kernel with the signal in the first
 * argument register and the context in the second, the stack pointer
 * at the context (16-byte aligned). The kernel saved the general
 * registers; the floating-point ones are saved here, around the C
 * code, which may use them. Then signal_return (37) with the context:
 * the kernel puts everything back as it was, and never returns here.
 *
 * The instructions TCC's assemblers do not know - fxsave64, fxrstor64,
 * xsave64 and xrstor64; AArch64's q registers, FPSR/FPCR, svc and brk -
 * are written as their encodings (what clang assembles them to), each
 * named beside it: TheTaaJ compiles this file with TCC too.
 *
 * On x86_64 with XSAVE on (__taaj_signal_xsave not 0) the block is
 * xsave's, 64-byte aligned, every part the kernel turned on in it; its
 * whole 64-byte header is zeroed first - this is the program's stack,
 * with whatever was left on it, and xsave64 writes XSTATE_BV's bits
 * only for the parts it saves (keeping the others) and leaves the rest
 * of the header alone, while xrstor64 faults on a bit XCR0 lacks or on
 * anything but 0 after XSTATE_BV. */
#if defined(__x86_64__)
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, @function\n"
        "__taaj_signal_entry:\n"
        "    cld\n"                     /* C code expects the direction flag clear */
        "    mov %rsi, %rbx\n"          /* the context, across the call (rbx is saved in it) */
        "    mov __taaj_signal_xsave(%rip), %rcx\n"
        "    test %rcx, %rcx\n"
        "    jz __taaj_signal_fxsave\n"
        "    sub %rcx, %rsp\n"          /* xsave's block, 64-byte aligned */
        "    and $-64, %rsp\n"
        "    xor %eax, %eax\n"          /* its whole header: 0 */
        "    mov %rax, 512(%rsp)\n"
        "    mov %rax, 520(%rsp)\n"
        "    mov %rax, 528(%rsp)\n"
        "    mov %rax, 536(%rsp)\n"
        "    mov %rax, 544(%rsp)\n"
        "    mov %rax, 552(%rsp)\n"
        "    mov %rax, 560(%rsp)\n"
        "    mov %rax, 568(%rsp)\n"
        "    mov $-1, %eax\n"           /* every part the kernel turned on */
        "    mov $-1, %edx\n"
        "    .byte 0x48, 0x0f, 0xae, 0x24, 0x24\n" /* xsave64 (%rsp) */
        "    call __taaj_signal_dispatch\n"
        "    mov $-1, %eax\n"
        "    mov $-1, %edx\n"
        "    .byte 0x48, 0x0f, 0xae, 0x2c, 0x24\n" /* xrstor64 (%rsp) */
        "    jmp __taaj_signal_back\n"
        "__taaj_signal_fxsave:\n"
        "    sub $512, %rsp\n"          /* fxsave's 512 bytes, still 16-byte aligned */
        "    .byte 0x48, 0x0f, 0xae, 0x04, 0x24\n" /* fxsave64 (%rsp) */
        "    call __taaj_signal_dispatch\n"
        "    .byte 0x48, 0x0f, 0xae, 0x0c, 0x24\n" /* fxrstor64 (%rsp) */
        "__taaj_signal_back:\n"
        "    mov %rbx, %rdi\n"
        "    mov $37, %eax\n"
        "    syscall\n"
        "    ud2\n");
#elif defined(__aarch64__)
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, %function\n"
        "__taaj_signal_entry:\n"
        "    mov x19, x1\n"             /* the context, across the call (x19 is saved in it) */
        "    sub sp, sp, #528\n"        /* FPSR and FPCR, then q0-q31 */
        "    .int 0xad0087e0\n" /* stp q0, q1, [sp, #16] */
        "    .int 0xad018fe2\n" /* stp q2, q3, [sp, #48] */
        "    .int 0xad0297e4\n" /* stp q4, q5, [sp, #80] */
        "    .int 0xad039fe6\n" /* stp q6, q7, [sp, #112] */
        "    .int 0xad04a7e8\n" /* stp q8, q9, [sp, #144] */
        "    .int 0xad05afea\n" /* stp q10, q11, [sp, #176] */
        "    .int 0xad06b7ec\n" /* stp q12, q13, [sp, #208] */
        "    .int 0xad07bfee\n" /* stp q14, q15, [sp, #240] */
        "    .int 0xad08c7f0\n" /* stp q16, q17, [sp, #272] */
        "    .int 0xad09cff2\n" /* stp q18, q19, [sp, #304] */
        "    .int 0xad0ad7f4\n" /* stp q20, q21, [sp, #336] */
        "    .int 0xad0bdff6\n" /* stp q22, q23, [sp, #368] */
        "    .int 0xad0ce7f8\n" /* stp q24, q25, [sp, #400] */
        "    .int 0xad0deffa\n" /* stp q26, q27, [sp, #432] */
        "    .int 0xad0ef7fc\n" /* stp q28, q29, [sp, #464] */
        "    .int 0xad0ffffe\n" /* stp q30, q31, [sp, #496] */
        "    .int 0xd53b4429\n" /* mrs x9, fpsr */
        "    .int 0xd53b440a\n" /* mrs x10, fpcr */
        "    stp x9, x10, [sp, #0]\n"
        "    bl __taaj_signal_dispatch\n"
        "    ldp x9, x10, [sp, #0]\n"
        "    .int 0xd51b4429\n" /* msr fpsr, x9 */
        "    .int 0xd51b440a\n" /* msr fpcr, x10 */
        "    .int 0xad4087e0\n" /* ldp q0, q1, [sp, #16] */
        "    .int 0xad418fe2\n" /* ldp q2, q3, [sp, #48] */
        "    .int 0xad4297e4\n" /* ldp q4, q5, [sp, #80] */
        "    .int 0xad439fe6\n" /* ldp q6, q7, [sp, #112] */
        "    .int 0xad44a7e8\n" /* ldp q8, q9, [sp, #144] */
        "    .int 0xad45afea\n" /* ldp q10, q11, [sp, #176] */
        "    .int 0xad46b7ec\n" /* ldp q12, q13, [sp, #208] */
        "    .int 0xad47bfee\n" /* ldp q14, q15, [sp, #240] */
        "    .int 0xad48c7f0\n" /* ldp q16, q17, [sp, #272] */
        "    .int 0xad49cff2\n" /* ldp q18, q19, [sp, #304] */
        "    .int 0xad4ad7f4\n" /* ldp q20, q21, [sp, #336] */
        "    .int 0xad4bdff6\n" /* ldp q22, q23, [sp, #368] */
        "    .int 0xad4ce7f8\n" /* ldp q24, q25, [sp, #400] */
        "    .int 0xad4deffa\n" /* ldp q26, q27, [sp, #432] */
        "    .int 0xad4ef7fc\n" /* ldp q28, q29, [sp, #464] */
        "    .int 0xad4ffffe\n" /* ldp q30, q31, [sp, #496] */
        "    mov x0, x19\n"
        "    mov x8, #37\n"
        "    .int 0xd4000001\n" /* svc #0 */
        "    .int 0xd4200000\n" /* brk #0 */);
#elif defined(__riscv)
/* RISC-V 64 (K169): the kernel enters with a0 the signal and a1 the
 * context, as the other two. f0-f31 and fcsr are kept around the
 * handler, as q0-q31 and FPSR/FPCR are on AArch64: the kernel's context
 * holds no FP registers, and a handler using them would otherwise
 * change the interrupted code's. If this thread never used FP before
 * (sstatus.FS off), the first fsd traps and the kernel turns the
 * registers on, zeroed - one trap, and nothing else changes. 272
 * bytes: fcsr, the 32 registers, and 8 to keep sp a multiple of 16. */
__asm__(".text\n"
        ".global __taaj_signal_entry\n"
        ".type __taaj_signal_entry, %function\n"
        "__taaj_signal_entry:\n"
        "    mv s1, a1\n"              /* the context, across the call (s1 is saved in it) */
        "    addi sp, sp, -272\n"
        "    fsd f0, 8(sp)\n"
        "    fsd f1, 16(sp)\n"
        "    fsd f2, 24(sp)\n"
        "    fsd f3, 32(sp)\n"
        "    fsd f4, 40(sp)\n"
        "    fsd f5, 48(sp)\n"
        "    fsd f6, 56(sp)\n"
        "    fsd f7, 64(sp)\n"
        "    fsd f8, 72(sp)\n"
        "    fsd f9, 80(sp)\n"
        "    fsd f10, 88(sp)\n"
        "    fsd f11, 96(sp)\n"
        "    fsd f12, 104(sp)\n"
        "    fsd f13, 112(sp)\n"
        "    fsd f14, 120(sp)\n"
        "    fsd f15, 128(sp)\n"
        "    fsd f16, 136(sp)\n"
        "    fsd f17, 144(sp)\n"
        "    fsd f18, 152(sp)\n"
        "    fsd f19, 160(sp)\n"
        "    fsd f20, 168(sp)\n"
        "    fsd f21, 176(sp)\n"
        "    fsd f22, 184(sp)\n"
        "    fsd f23, 192(sp)\n"
        "    fsd f24, 200(sp)\n"
        "    fsd f25, 208(sp)\n"
        "    fsd f26, 216(sp)\n"
        "    fsd f27, 224(sp)\n"
        "    fsd f28, 232(sp)\n"
        "    fsd f29, 240(sp)\n"
        "    fsd f30, 248(sp)\n"
        "    fsd f31, 256(sp)\n"
        "    frcsr t0\n"
        "    sd t0, 0(sp)\n"
        "    call __taaj_signal_dispatch\n"
        "    ld t0, 0(sp)\n"
        "    fscsr t0\n"
        "    fld f0, 8(sp)\n"
        "    fld f1, 16(sp)\n"
        "    fld f2, 24(sp)\n"
        "    fld f3, 32(sp)\n"
        "    fld f4, 40(sp)\n"
        "    fld f5, 48(sp)\n"
        "    fld f6, 56(sp)\n"
        "    fld f7, 64(sp)\n"
        "    fld f8, 72(sp)\n"
        "    fld f9, 80(sp)\n"
        "    fld f10, 88(sp)\n"
        "    fld f11, 96(sp)\n"
        "    fld f12, 104(sp)\n"
        "    fld f13, 112(sp)\n"
        "    fld f14, 120(sp)\n"
        "    fld f15, 128(sp)\n"
        "    fld f16, 136(sp)\n"
        "    fld f17, 144(sp)\n"
        "    fld f18, 152(sp)\n"
        "    fld f19, 160(sp)\n"
        "    fld f20, 168(sp)\n"
        "    fld f21, 176(sp)\n"
        "    fld f22, 184(sp)\n"
        "    fld f23, 192(sp)\n"
        "    fld f24, 200(sp)\n"
        "    fld f25, 208(sp)\n"
        "    fld f26, 216(sp)\n"
        "    fld f27, 224(sp)\n"
        "    fld f28, 232(sp)\n"
        "    fld f29, 240(sp)\n"
        "    fld f30, 248(sp)\n"
        "    fld f31, 256(sp)\n"
        "    mv a0, s1\n"
        "    li a7, 37\n"
        "    ecall\n"
        "    ebreak\n");
#else
#error "signal.c: no signal entry for this CPU"
#endif

int sigaction(int signal, const struct sigaction *action, struct sigaction *old)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    if (old)
        *old = actions[signal];
    if (action) {
        if (signal == SIGKILL || signal == SIGSTOP) {
            errno = EINVAL; /* POSIX: these two cannot be caught or ignored */
            return -1;
        }
        actions[signal] = *action;
        tell_kernel();
    }
    return 0;
}

sighandler_t signal(int signal, sighandler_t handler)
{
    struct sigaction action = {0}, old;
    action.sa_handler = handler;
    if (sigaction(signal, &action, &old) != 0)
        return SIG_ERR;
    return old.sa_handler;
}

/* Through the kernel, like any other signal: caught, it is delivered -
 * its handler run - before the call returns; blocked, it waits; not
 * caught, it ends the program. */
int raise(int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    return __taaj_signal_self(signal);
}

/* This program, or a child it started (signals.rs says why no other).
 * Signal 0 asks only "is it there?". */
int kill(pid_t process, int signal)
{
    if (signal < 0 || signal >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    if (process == 0 || process == getpid())
        return signal == 0 ? 0 : raise(signal);
    int error = __taaj_signal_child(process, signal);
    if (error) {
        errno = error;
        return -1;
    }
    return 0;
}

int sigemptyset(sigset_t *set)
{
    *set = 0;
    return 0;
}

int sigfillset(sigset_t *set)
{
    *set = ~0UL;
    return 0;
}

int sigaddset(sigset_t *set, int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    *set |= bit(signal);
    return 0;
}

int sigdelset(sigset_t *set, int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    *set &= ~bit(signal);
    return 0;
}

int sigismember(const sigset_t *set, int signal)
{
    if (!valid(signal)) {
        errno = EINVAL;
        return -1;
    }
    return (*set & bit(signal)) != 0;
}

int sigpending(sigset_t *set)
{
    *set = load(&pending);
    return 0;
}

int sigprocmask(int how, const sigset_t *set, sigset_t *old)
{
    sigset_t was = load(&blocked);
    if (set) {
        sigset_t now;
        switch (how) {
        case SIG_BLOCK: now = was | *set; break;
        case SIG_UNBLOCK: now = was & ~*set; break;
        case SIG_SETMASK: now = *set; break;
        default: errno = EINVAL; return -1;
        }
        now &= ~(bit(SIGKILL) | bit(SIGSTOP)); /* these two cannot be blocked */
        __atomic_store_n(&blocked, now, __ATOMIC_SEQ_CST);
        tell_kernel();
        deliver_pending();
    }
    if (old)
        *old = was;
    return 0;
}

/* With the mask the process's, a thread's mask is the process's. */
int pthread_sigmask(int how, const sigset_t *set, sigset_t *old)
{
    return sigprocmask(how, set, old) == 0 ? 0 : errno;
}

/* Waits, with `mask` as the mask, until a handler has run; the mask is
 * then as it was. Always -1 with EINTR. One that was pending and is
 * unblocked by `mask` runs at once - and is the handler waited for: no
 * waiting after it. */
int sigsuspend(const sigset_t *mask)
{
    sigset_t was;
    unsigned long before = __atomic_load_n(&handled, __ATOMIC_SEQ_CST);
    sigprocmask(SIG_SETMASK, mask, &was);
    if (__atomic_load_n(&handled, __ATOMIC_SEQ_CST) == before)
        pause();
    sigprocmask(SIG_SETMASK, &was, 0);
    errno = EINTR;
    return -1;
}

/* Takes a pending signal in `set` (the lowest), or waits for one: the
 * kernel brings a blocked signal here too, and the dispatch above keeps
 * it in `pending`. The wait is a sleep a signal cuts short (nanosleep's
 * EINTR) - in steps of 10 ms, so that one that came just before the
 * sleep began is still found. */
int sigwait(const sigset_t *set, int *signal)
{
    sigset_t wanted = *set & ~(bit(SIGKILL) | bit(SIGSTOP));
    if (wanted == 0)
        return EINVAL;
    for (;;) {
        sigset_t ready = load(&pending) & wanted;
        if (ready != 0) {
            int which = 1;
            while (!(ready & bit(which)))
                which++;
            sigset_t was = __atomic_fetch_and(&pending, ~bit(which), __ATOMIC_SEQ_CST);
            if (was & bit(which)) {
                *signal = which;
                return 0;
            }
            continue;
        }
        struct timespec step = {0, 10000000};
        int saved = errno;
        nanosleep(&step, 0);
        errno = saved;
    }
}

/* How many handlers have run: a wait that a signal interrupts asks
 * whether a handler ran - then EINTR - or only a blocked signal came,
 * kept pending - then it waits on (libc/src/descriptors.rs: a lock's
 * wait, locks-2). */
unsigned long __taaj_handlers_run(void)
{
    return __atomic_load_n(&handled, __ATOMIC_SEQ_CST);
}

/* ppoll and pselect's part: `mask` set (if not null), and 1 with EINTR
 * if a pending signal it lets through ran its handler then - the wait
 * then is not made; else 0, and `was` the mask to put back. */
static int mask_for_wait(const sigset_t *mask, sigset_t *was)
{
    if (mask == 0)
        return 0;
    unsigned long before = __atomic_load_n(&handled, __ATOMIC_SEQ_CST);
    sigprocmask(SIG_SETMASK, mask, was);
    if (__atomic_load_n(&handled, __ATOMIC_SEQ_CST) != before) {
        sigprocmask(SIG_SETMASK, was, 0);
        errno = EINTR;
        return 1;
    }
    return 0;
}

static void unmask_after_wait(const sigset_t *mask, const sigset_t *was)
{
    if (mask == 0)
        return;
    int saved = errno;
    sigprocmask(SIG_SETMASK, was, 0);
    errno = saved;
}

/* A timespec as poll's milliseconds, rounded up; -1 for none; -2 for
 * one that is not a time. */
static int milliseconds_of(const struct timespec *timeout)
{
    if (timeout == 0)
        return -1;
    if (timeout->tv_sec < 0 || timeout->tv_nsec < 0 || timeout->tv_nsec >= 1000000000L)
        return -2;
    if (timeout->tv_sec > (INT_MAX - 1000) / 1000)
        return INT_MAX;
    return (int)(timeout->tv_sec * 1000 + (timeout->tv_nsec + 999999) / 1000000);
}

int ppoll(struct pollfd *fds, nfds_t n, const struct timespec *timeout, const sigset_t *mask)
{
    int milliseconds = milliseconds_of(timeout);
    if (milliseconds == -2) {
        errno = EINVAL;
        return -1;
    }
    sigset_t was;
    if (mask_for_wait(mask, &was))
        return -1;
    int ready = poll(fds, n, milliseconds);
    unmask_after_wait(mask, &was);
    return ready;
}

int pselect(int n, fd_set *read, fd_set *write, fd_set *except, const struct timespec *timeout, const sigset_t *mask)
{
    struct timeval tv, *limit = 0;
    if (timeout != 0) {
        if (timeout->tv_sec < 0 || timeout->tv_nsec < 0 || timeout->tv_nsec >= 1000000000L) {
            errno = EINVAL;
            return -1;
        }
        tv.tv_sec = timeout->tv_sec;
        tv.tv_usec = (timeout->tv_nsec + 999) / 1000;
        if (tv.tv_usec == 1000000) {
            tv.tv_sec++;
            tv.tv_usec = 0;
        }
        limit = &tv;
    }
    sigset_t was;
    if (mask_for_wait(mask, &was))
        return -1;
    int ready = select(n, read, write, except, limit);
    unmask_after_wait(mask, &was);
    return ready;
}

/* strsignal: each signal's name, in words. */
char *strsignal(int signal)
{
    static const char *const names[NSIG] = {
        [SIGHUP] = "hang up", [SIGINT] = "interrupted", [SIGQUIT] = "quit",
        [SIGILL] = "illegal instruction", [SIGTRAP] = "trap", [SIGABRT] = "aborted",
        [SIGBUS] = "bus error", [SIGFPE] = "arithmetic exception", [SIGKILL] = "killed",
        [SIGUSR1] = "user signal 1", [SIGSEGV] = "bad memory access", [SIGUSR2] = "user signal 2",
        [SIGPIPE] = "broken pipe", [SIGALRM] = "alarm clock", [SIGTERM] = "terminated",
        [SIGSTKFLT] = "stack fault", [SIGCHLD] = "child ended", [SIGCONT] = "continued",
        [SIGSTOP] = "stopped (signal)", [SIGTSTP] = "stopped", [SIGTTIN] = "stopped (terminal input)",
        [SIGTTOU] = "stopped (terminal output)", [SIGURG] = "urgent data", [SIGXCPU] = "processor time used up",
        [SIGXFSZ] = "file too big", [SIGVTALRM] = "virtual alarm clock", [SIGPROF] = "profiling alarm clock",
        [SIGWINCH] = "window changed", [SIGIO] = "input or output possible", [SIGPWR] = "power failure",
        [SIGSYS] = "bad system call",
    };
    if (signal > 0 && signal < NSIG && names[signal])
        return (char *)names[signal];
    return (char *)"unknown signal";
}

/* sigsetjmp's other half (setjmp.h): the blocked signals, kept... */
void __taaj_sigjmp_save(unsigned long *mask)
{
    sigprocmask(SIG_SETMASK, NULL, mask);
}

/* ...and put back, before the jump. */
_Noreturn void siglongjmp(sigjmp_buf buffer, int value)
{
    if (buffer->saved)
        sigprocmask(SIG_SETMASK, &buffer->mask, NULL);
    longjmp(buffer->jump, value);
}
