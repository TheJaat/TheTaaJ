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
 * Each thread has its own mask (sigprocmask and pthread_sigmask both
 * change the calling thread's, as on Linux; sigsuspend too), and its own
 * pending set, for signals sent to it (raise, pthread_kill) while it
 * blocks them. The process has one more pending set, for signals sent
 * to it while no thread could take them (sigmask-thread-1).
 *
 * The kernel keeps no mask: it gives a caught signal to whichever
 * thread of the process heads back to user mode first. A thread that
 * takes one it blocks hands it on, if another thread has it unblocked
 * or it was sent to another thread (`hand_off`): it refuses signals for
 * a moment (SIGNALS_REFUSE), sends it again, and waits until another
 * thread has taken it. A hand-off that cannot finish - the thread it
 * was meant for blocked it meanwhile, or ended - is not waited
 * through: the signal goes to the pending set it belongs in.
 *
 * Every set is changed with atomic operations, because a handler can
 * run in the middle of anything - including a change to them. */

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
int __taaj_signal_nocldstop(int on);
int __taaj_signal_self(int signal);
int __taaj_signal_child(int id, int signal);
int __taaj_signals_must_wait(void);
void __taaj_signal_entry(void);
/* signals.rs and threads.rs: this thread's slot below; refusing the
 * process's signals or not; a futex wait of at most `ns`, and a wake. */
int __taaj_signal_slot(void);
void __taaj_signal_refuse(int refuse);
void __taaj_signal_wait(uint32_t *word, uint32_t seen, uint64_t ns);
void __taaj_signal_wake(uint32_t *word);

/* One thread's signals. Slot 0 is the main thread's; pthread_create
 * takes one for each thread it makes (as many as the kernel lets a
 * process have, abi::THREADS_MAX). */
struct thread_signals {
    uint32_t used;     /* 0 free, 1 a thread's, 2 being made */
    uint32_t refusing; /* in a hand-off: the kernel gives it none */
    sigset_t blocked;  /* its mask */
    sigset_t pending;  /* sent to it while it blocked them */
    sigset_t directed; /* sent to it through the kernel, not yet taken */
    /* Taken from the kernel while it was where no handler may run
     * (wake-lost-1: inside libc's descriptor table's lock), not yet
     * seen to: `__taaj_signal_run_waiting` does, as it leaves. */
    sigset_t deferred;
    /* Handed off and not taken (`hand_off` gave up): when this thread
     * takes one back from the kernel, it goes to the pending set of
     * slot `retake_to` (-1: the process's) - if it is that one, which
     * `retake_seen` (taken[signal] when it gave up) tells. */
    sigset_t retake;
    int retake_to[NSIG];
    uint32_t retake_seen[NSIG];
    uint32_t handled; /* handlers run on it: sigsuspend's count */
};

#define SLOTS 64
static struct thread_signals slots[SLOTS] = {[0] = {.used = 1}};

static struct sigaction actions[NSIG];
/* Sent to the process while no thread could take them. */
static sigset_t pending;
/* Each signal's count of times a thread took it from the kernel: what a
 * thread handing one on waits on. */
static uint32_t taken[NSIG];
/* Signals the program is ending by (`die`): never caught again. */
static sigset_t dying;
/* Every change to what the kernel must be told (`tell_kernel`). */
static uint32_t changes;
/* Moved each time a signal is kept pending, for a thread's or the
 * process's set (`keep_for_thread`, `keep_for_process`): what sigwait
 * and its kin wait on (sigwait-1). */
static uint32_t kept;

/* How long a hand-off waits for another thread to take the signal: at
 * most HAND_OFF_TRIES waits of HAND_OFF_NS each. A thread running its
 * code takes it at its next tick (10 ms); one waiting, at once. */
#define HAND_OFF_TRIES 200
#define HAND_OFF_NS 1000000

/* SIGKILL and SIGSTOP are never blocked. */
#define UNBLOCKABLE ((1UL << SIGKILL) | (1UL << SIGSTOP))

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

/* The running thread's slot. */
static struct thread_signals *me(void)
{
    int slot = __taaj_signal_slot();
    return &slots[slot >= 0 && slot < SLOTS ? slot : 0];
}

static uint32_t load32(uint32_t *word)
{
    return __atomic_load_n(word, __ATOMIC_SEQ_CST);
}

/* Whether the thread in `slot` would take `signal` now: it is a thread,
 * not in a hand-off, and does not block it. */
static int takes(struct thread_signals *slot, int signal)
{
    return load32(&slot->used) == 1 && !load32(&slot->refusing) && !(load(&slot->blocked) & bit(signal));
}

/* Whether a thread other than `self` would take `signal` now. */
static int another_takes(struct thread_signals *self, int signal)
{
    for (int i = 0; i < SLOTS; i++)
        if (&slots[i] != self && takes(&slots[i], signal))
            return 1;
    return 0;
}

/* Tells the kernel which signals to deliver here and which to drop. A
 * signal with no handler is caught only while every thread blocks it:
 * then it must wait, here; while any thread does not, the kernel does
 * what it does by default - to the whole process, as POSIX has it.
 * Told again until no change came while it was told (another thread's,
 * or a handler's on this one), so the kernel is left with the last. */
static void tell_kernel(void)
{
#if defined(__x86_64__)
    find_xsave();
#endif
    __atomic_fetch_add(&changes, 1, __ATOMIC_SEQ_CST);
    uint32_t seen;
    do {
        seen = load32(&changes);
        sigset_t every = ~0UL;
        for (int i = 0; i < SLOTS; i++)
            if (load32(&slots[i].used) == 1)
                every &= load(&slots[i].blocked);
        every &= ~load(&dying);
        sigset_t caught = 0, ignored = 0, on_stack = 0;
        for (int signal = 1; signal < NSIG; signal++) {
            sighandler_t handler = actions[signal].sa_handler;
            if (handler == SIG_IGN)
                ignored |= bit(signal);
            else if (handler != SIG_DFL || (every & bit(signal)))
                caught |= bit(signal);
            /* On the thread's signal stack (sigaltstack), if it has one. */
            if (actions[signal].sa_flags & SA_ONSTACK)
                on_stack |= bit(signal);
        }
        __taaj_signal_setup((uint64_t)(uintptr_t)__taaj_signal_entry, caught, ignored, on_stack);
    } while (load32(&changes) != seen);
}

/* What a signal does to this program now, as write (descriptors.rs)
 * asks of SIGPIPE: 0 its default (the kernel's: the program ends), 1
 * ignored (SIG_IGN), 2 caught or blocked by the calling thread - then it
 * must be raised, to run or to wait (k264-1). */
int __taaj_signal_disposition(int signal)
{
    if (signal <= 0 || signal >= NSIG)
        return 0;
    sighandler_t handler = actions[signal].sa_handler;
    if (handler == SIG_IGN)
        return 1;
    if (handler != SIG_DFL || (load(&me()->blocked) & bit(signal)))
        return 2;
    return 0;
}

/* The running thread's mask now: what an exec gives the program after
 * (J57, spawn.rs) - the mask of the thread that called it. */
uint64_t __taaj_signal_blocked(void)
{
    return load(&me()->blocked);
}

/* The signals kept here, pending (blocked when they came): an exec hands
 * them to the kernel, which keeps them pending for the program after -
 * the process's and the calling thread's, as Linux keeps them. */
uint64_t __taaj_signal_kept(void)
{
    return load(&pending) | load(&me()->pending) | load(&me()->deferred);
}

/* A program started by an exec (J57, abi::startup::EXEC) learns the mask
 * and the ignored signals of the program before, as Unix's exec leaves
 * them - caught ones are back to their default, which the kernel did
 * already. The kernel has held the masked signals pending since the
 * swap; telling it where signals go ends that hold, and from then this
 * file keeps them (a blocked signal is caught, and waits in `pending`).
 * Called by _start (lib.rs) before the program's code runs, on the main
 * thread. */
void __taaj_signal_inherit(uint64_t mask, uint64_t ignored)
{
    for (int signal = 1; signal < NSIG; signal++)
        if (ignored & bit(signal))
            actions[signal].sa_handler = SIG_IGN;
    mask &= ~UNBLOCKABLE;
    __atomic_store_n(&slots[0].blocked, mask, __ATOMIC_SEQ_CST);
    if (mask || ignored)
        tell_kernel();
}

/* pthread_create, before the thread starts: a slot for it, with the
 * creating thread's mask (POSIX). -1 if every slot is taken.
 *
 * `hold` non-null: the thread starts at threads.rs's gate, waiting for
 * its creator to give it its scheduling policy (threads-sched-1). It
 * then starts with every signal blocked, and the creator's mask, read
 * now - at pthread_create, as POSIX has it - goes in *hold, which the
 * thread takes as its own once let go (`__taaj_signal_thread_go`).
 * With the creator's mask from the start, a signal sent to the process
 * could run a handler of the program's on the thread while it waits,
 * before its policy is set, or on a thread whose creation then fails
 * and which never was the program's (TheJat-WSL's review, mail 302;
 * threads-sched-2). Blocked, such a signal is handed to another thread
 * or kept pending for the process, as for any thread blocking it. */
int __taaj_signal_thread_new(sigset_t *hold)
{
    sigset_t mask = load(&me()->blocked);
    if (hold) {
        *hold = mask;
        mask = ~UNBLOCKABLE;
    }
    for (int i = 1; i < SLOTS; i++) {
        uint32_t free = 0;
        if (!__atomic_compare_exchange_n(&slots[i].used, &free, 2, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST))
            continue;
        struct thread_signals *slot = &slots[i];
        __atomic_store_n(&slot->refusing, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->blocked, mask, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->pending, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->directed, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->deferred, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->retake, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->handled, 0, __ATOMIC_SEQ_CST);
        __atomic_store_n(&slot->used, 1, __ATOMIC_SEQ_CST);
        return i;
    }
    return -1;
}

/* A thread let go at its gate (threads-sched-1): its creator's mask,
 * kept by `__taaj_signal_thread_new`, becomes its own, and what came
 * for it or the process while it held every signal and is not blocked
 * now runs here (sigprocmask's deliver_pending) - before the program's
 * start function, as a signal pending at a thread's start would. */
void __taaj_signal_thread_go(sigset_t mask)
{
    sigprocmask(SIG_SETMASK, &mask, 0);
}

/* A slot pthread_create took for a thread it could not start. */
void __taaj_signal_thread_free(int slot)
{
    if (slot > 0 && slot < SLOTS) {
        __atomic_store_n(&slots[slot].used, 0, __ATOMIC_SEQ_CST);
        tell_kernel();
    }
}

/* pthread_exit: the running thread takes no more signals, and its slot
 * is free - the main thread's too, when it ends before the others (its
 * slot, 0, is never given to another thread). What was pending for it
 * alone is gone with it. */
void __taaj_signal_thread_end(void)
{
    struct thread_signals *self = me();
    __taaj_signal_refuse(1);
    __atomic_store_n(&self->refusing, 1, __ATOMIC_SEQ_CST);
    __atomic_store_n(&self->used, 0, __ATOMIC_SEQ_CST);
    tell_kernel();
}

/* libc's own helper thread (timers.rs): every signal blocked, so no
 * signal is ever handed to it. It refuses them in the kernel too. */
void __taaj_signal_helper(void)
{
    __atomic_store_n(&me()->blocked, ~UNBLOCKABLE, __ATOMIC_SEQ_CST);
}

/* The program ends by `signal`, as if nothing had caught it: the kernel
 * is told it is not caught any more, and sent it. */
_Noreturn static void die(int signal)
{
    actions[signal].sa_handler = SIG_DFL;
    __atomic_fetch_or(&dying, bit(signal), __ATOMIC_SEQ_CST);
    __atomic_fetch_and(&me()->blocked, ~bit(signal), __ATOMIC_SEQ_CST);
    tell_kernel();
    __taaj_signal_self(signal);
    _exit(128 + signal); /* not reached: the kernel ends it on the way back */
}

static void deliver_pending(void);

/* What libc knows of a signal for its siginfo: the kernel says only its
 * number. si_code is SI_USER's 0 (sent by kill, raise or a thread);
 * si_pid this process's own - the sender of all but a child's SIGCHLD
 * as far as libc knows - and 0 for SIGCHLD, whose child it cannot tell
 * (waitid and waitpid can). */
static void info_for(int signal, siginfo_t *info)
{
    siginfo_t none = {0};
    *info = none;
    info->si_signo = signal;
    info->si_pid = signal == SIGCHLD ? 0 : getpid();
}

/* Runs what `signal` does now that it is not blocked, on this thread. */
static void deliver(int signal, void *context)
{
    struct thread_signals *self = me();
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
    sigset_t extra = action.sa_mask & ~UNBLOCKABLE;
    if (!(action.sa_flags & SA_NODEFER))
        extra |= bit(signal);
    sigset_t before = __atomic_fetch_or(&self->blocked, extra, __ATOMIC_SEQ_CST);
    if (extra & ~before)
        tell_kernel();
    __atomic_fetch_add(&self->handled, 1, __ATOMIC_SEQ_CST);
    /* A sigtimedwait on this thread that has looked at `handled` but not
     * yet slept must not sleep through this: its wait on `kept` then
     * returns at once. No wake: the waiter is this thread. */
    __atomic_fetch_add(&kept, 1, __ATOMIC_SEQ_CST);
    if (action.sa_flags & SA_SIGINFO) {
        siginfo_t info;
        info_for(signal, &info);
        action.sa_sigaction(signal, &info, context);
    } else {
        action.sa_handler(signal);
    }
    __atomic_store_n(&self->blocked, before, __ATOMIC_SEQ_CST);
    tell_kernel();
    deliver_pending();
}

/* Takes `signal` out of `set` and runs it, if it was there. */
static void deliver_from(sigset_t *set, int signal)
{
    sigset_t was = __atomic_fetch_and(set, ~bit(signal), __ATOMIC_SEQ_CST);
    if (was & bit(signal))
        deliver(signal, 0);
}

/* Delivers what waited while it was blocked and no longer is: sent to
 * this thread, or to the process. */
static void deliver_pending(void)
{
    struct thread_signals *self = me();
    for (int signal = 1; signal < NSIG; signal++) {
        if (load(&self->blocked) & bit(signal))
            continue;
        if (load(&self->pending) & bit(signal))
            deliver_from(&self->pending, signal);
        if (!(load(&self->blocked) & bit(signal)) && (load(&pending) & bit(signal)))
            deliver_from(&pending, signal);
    }
}

/* `signal`, pending for the process: kept, unless a thread unblocked it
 * while this one looked (its own look at `pending` may have come
 * first) - then it is taken back and handed on. */
static void keep_for_process(struct thread_signals *self, int signal);

/* `signal`, pending for thread `slot`: kept, unless that thread unblocked
 * it meanwhile - then it is taken back and sent to it again. */
static void keep_for_thread(int slot, int signal);

static void hand_off(struct thread_signals *self, int signal, int target);

/* Sends `signal` to thread `slot` through the kernel, marked for it. */
static int send_to(int slot, int signal)
{
    __atomic_fetch_or(&slots[slot].directed, bit(signal), __ATOMIC_SEQ_CST);
    return __taaj_signal_self(signal);
}

/* A signal was kept pending: a thread in sigwait may take it now. */
static void tell_waiters(void)
{
    __atomic_fetch_add(&kept, 1, __ATOMIC_SEQ_CST);
    __taaj_signal_wake(&kept);
}

static void keep_for_thread(int slot, int signal)
{
    struct thread_signals *to = &slots[slot];
    __atomic_fetch_or(&to->pending, bit(signal), __ATOMIC_SEQ_CST);
    tell_waiters();
    /* (One in a hand-off is left to find it there as the hand-off ends.) */
    if (load32(&to->used) == 1 && !load32(&to->refusing) && !(load(&to->blocked) & bit(signal))) {
        sigset_t was = __atomic_fetch_and(&to->pending, ~bit(signal), __ATOMIC_SEQ_CST);
        if (was & bit(signal)) {
            if (to == me())
                deliver(signal, 0);
            else
                send_to(slot, signal);
        }
    }
}

static void keep_for_process(struct thread_signals *self, int signal)
{
    __atomic_fetch_or(&pending, bit(signal), __ATOMIC_SEQ_CST);
    tell_waiters();
    if (another_takes(self, signal)) {
        sigset_t was = __atomic_fetch_and(&pending, ~bit(signal), __ATOMIC_SEQ_CST);
        if (was & bit(signal))
            hand_off(self, signal, -1);
    }
}

/* This thread took `signal` from the kernel and may not run it: another
 * thread should - `target`'s, or any that has it unblocked (-1). This
 * one refuses signals, sends it again, and waits until a thread has
 * taken it (`taken` moved). It waits no longer than HAND_OFF_TRIES
 * times HAND_OFF_NS, and not at all once no thread would take it: then
 * it takes the signal back from the kernel itself (on its way back from
 * SIGNALS_REFUSE), and keeps it pending where it belongs (`retake`). */
static void hand_off(struct thread_signals *self, int signal, int target)
{
    uint32_t seen = load32(&taken[signal]);
    __atomic_store_n(&self->refusing, 1, __ATOMIC_SEQ_CST);
    __taaj_signal_refuse(1);
    __taaj_signal_self(signal);
    int moved = 0;
    for (int i = 0; i < HAND_OFF_TRIES; i++) {
        if (load32(&taken[signal]) != seen) {
            moved = 1;
            break;
        }
        int would = target >= 0 ? takes(&slots[target], signal) : another_takes(self, signal);
        if (!would)
            break;
        __taaj_signal_wait(&taken[signal], seen, HAND_OFF_NS);
    }
    if (!moved && load32(&taken[signal]) == seen) {
        self->retake_to[signal] = target;
        __atomic_store_n(&self->retake_seen[signal], seen, __ATOMIC_SEQ_CST);
        __atomic_fetch_or(&self->retake, bit(signal), __ATOMIC_SEQ_CST);
    }
    __atomic_store_n(&self->refusing, 0, __ATOMIC_SEQ_CST);
    __taaj_signal_refuse(0);
    /* What was kept for this thread, or the process, while it refused. */
    deliver_pending();
}

/* Sees to `signal`, taken from the kernel by this thread - `count`
 * taken[signal] before it took it; `fresh` 0 if it was deferred, and
 * taken a while ago. */
static void route(struct thread_signals *self, int signal, void *context, uint32_t count, int fresh)
{
    sigset_t one = bit(signal);
    int is_blocked = (load(&self->blocked) & one) != 0;
    /* Taken back after a hand-off that gave up (and not someone else's
     * since): pending where it belongs. */
    if (__atomic_fetch_and(&self->retake, ~one, __ATOMIC_SEQ_CST) & one) {
        if (fresh && load32(&self->retake_seen[signal]) == count) {
            int to = self->retake_to[signal];
            if (to >= 0)
                keep_for_thread(to, signal);
            else
                keep_for_process(self, signal);
            return;
        }
    }
    /* Sent to this thread (raise, pthread_kill). */
    if (__atomic_fetch_and(&self->directed, ~one, __ATOMIC_SEQ_CST) & one) {
        if (is_blocked)
            keep_for_thread((int)(self - slots), signal);
        else
            deliver(signal, context);
        return;
    }
    /* Sent to another thread: handed on to it, or pending for it if it
     * blocks it now; nothing if it has ended. */
    for (int i = 0; i < SLOTS; i++) {
        if (&slots[i] == self || !(load(&slots[i].directed) & one))
            continue;
        if (takes(&slots[i], signal)) {
            hand_off(self, signal, i);
        } else if (__atomic_fetch_and(&slots[i].directed, ~one, __ATOMIC_SEQ_CST) & one) {
            if (load32(&slots[i].used) == 1)
                keep_for_thread(i, signal);
        }
        return;
    }
    /* Sent to the process. */
    if (!is_blocked) {
        deliver(signal, context);
        return;
    }
    if (another_takes(self, signal))
        hand_off(self, signal, -1);
    else
        keep_for_process(self, signal);
}

/* Where the entry below brings every signal the kernel delivers:
 * `context` is the abi::signal::Context of the code it interrupted. */
void __taaj_signal_dispatch(int signal, void *context)
{
    if (!valid(signal))
        return;
    struct thread_signals *self = me();
    sigset_t one = bit(signal);
    uint32_t count = __atomic_fetch_add(&taken[signal], 1, __ATOMIC_SEQ_CST);
    __taaj_signal_wake(&taken[signal]);
    int is_blocked = (load(&self->blocked) & one) != 0;
    /* A fault is this thread's own. One that cannot be handled -
     * blocked, or meant to end the program - must not return to its
     * instruction, which would only fault again: it ends the program
     * now. */
    if (is_fault(signal)) {
        if (is_blocked || actions[signal].sa_handler == SIG_DFL)
            die(signal);
        deliver(signal, context);
        return;
    }
    /* The thread is where no handler may run (libc's descriptor table's
     * lock held - threads.rs, `signals_wait`): the signal waits, this
     * thread's, and is seen to when that part ends
     * (`__taaj_signal_run_waiting`) - run, handed on, or kept pending,
     * as it would have been now. Run now, a handler calling write()
     * would wait for a lock its own thread holds, for ever (wake-lost-1:
     * ctest's hang, TheJat-WSL's mailbox 37); nor may a hand-off's wait
     * happen there. */
    if (__taaj_signals_must_wait()) {
        __atomic_fetch_or(&self->deferred, one, __ATOMIC_SEQ_CST);
        return;
    }
    route(self, signal, context, count, 1);
}

/* What waited while this thread was where no handler may run, seen to
 * now that it has left (descriptors.rs, `with`); and what was pending
 * for it and is not blocked. */
void __taaj_signal_run_waiting(void)
{
    struct thread_signals *self = me();
    /* Taken and cleared at once: a fetch-and with 0 (TCC, which compiles
     * this file too, has no __atomic_exchange_n). */
    sigset_t waiting = __atomic_fetch_and(&self->deferred, 0, __ATOMIC_SEQ_CST);
    for (int signal = 1; signal < NSIG; signal++)
        if (waiting & bit(signal))
            route(self, signal, 0, 0, 0);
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
        /* SA_NOCLDSTOP is the kernel's to keep (K45): it sends SIGCHLD
         * at a child's stop and continue unless told not to. Told at
         * every setting of SIGCHLD's action, its flag as given - so
         * signal(SIGCHLD, ...), whose flags are 0, puts stops back.
         * Told first: refused, nothing has changed. */
        if (signal == SIGCHLD && __taaj_signal_nocldstop((action->sa_flags & SA_NOCLDSTOP) != 0) != 0) {
            errno = EINVAL;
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

/* `signal` to thread `slot` (pthread_kill, raise): pending for it while
 * it blocks the signal; otherwise through the kernel, marked for it -
 * a handler runs on that thread, and on the calling one before this
 * returns, if it is the one. With no handler, what the signal does by
 * default is the process's, whichever thread takes it. 0 or EINVAL. */
int __taaj_signal_thread(int slot, int signal)
{
    if (!valid(signal) || slot < 0 || slot >= SLOTS)
        return EINVAL;
    struct thread_signals *to = &slots[slot];
    sigset_t one = bit(signal);
    sighandler_t handler = actions[signal].sa_handler;
    if (load(&to->blocked) & one) {
        keep_for_thread(slot, signal);
        return 0;
    }
    if (handler == SIG_IGN || handler == SIG_DFL)
        return __taaj_signal_self(signal) == 0 ? 0 : EINVAL;
    if (send_to(slot, signal) != 0) {
        __atomic_fetch_and(&to->directed, ~one, __ATOMIC_SEQ_CST);
        return EINVAL;
    }
    /* To this thread: the kernel delivers it on the way back from the
     * send - unless another thread took it first and hands it back,
     * which takes a moment more. Not waited for past the hand-off's
     * own limit, nor once the handler is gone. */
    if (to == me())
        for (int i = 0; i < HAND_OFF_TRIES && (load(&to->directed) & one); i++) {
            uint32_t seen = load32(&taken[signal]);
            if (!(load(&to->directed) & one) || actions[signal].sa_handler == SIG_DFL ||
                actions[signal].sa_handler == SIG_IGN)
                break;
            __taaj_signal_wait(&taken[signal], seen, HAND_OFF_NS);
        }
    return 0;
}

/* The calling thread's own (POSIX: pthread_kill(pthread_self(), signal)):
 * caught, its handler has run on this thread before this returns;
 * blocked, it waits for this thread; not caught, it ends the program. */
int raise(int signal)
{
    int error = __taaj_signal_thread((int)(me() - slots), signal);
    if (error) {
        errno = error;
        return -1;
    }
    return 0;
}

/* This program, or a child it started (signals.rs says why no other).
 * Signal 0 asks only "is it there?". */
int kill(pid_t process, int signal)
{
    if (signal < 0 || signal >= NSIG) {
        errno = EINVAL;
        return -1;
    }
    /* The process's: taken by any thread that does not block it. */
    if (process == 0 || process == getpid())
        return signal == 0 ? 0 : __taaj_signal_self(signal);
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

/* What waits for the calling thread: sent to it, or to the process. */
int sigpending(sigset_t *set)
{
    *set = load(&pending) | load(&me()->pending) | load(&me()->deferred);
    return 0;
}

/* The calling thread's mask (Linux's way: POSIX leaves it open for a
 * program with threads). */
int sigprocmask(int how, const sigset_t *set, sigset_t *old)
{
    struct thread_signals *self = me();
    sigset_t was = load(&self->blocked);
    if (set) {
        sigset_t now;
        switch (how) {
        case SIG_BLOCK: now = was | *set; break;
        case SIG_UNBLOCK: now = was & ~*set; break;
        case SIG_SETMASK: now = *set; break;
        default: errno = EINVAL; return -1;
        }
        now &= ~UNBLOCKABLE;
        __atomic_store_n(&self->blocked, now, __ATOMIC_SEQ_CST);
        tell_kernel();
        deliver_pending();
    }
    if (old)
        *old = was;
    return 0;
}

int pthread_sigmask(int how, const sigset_t *set, sigset_t *old)
{
    return sigprocmask(how, set, old) == 0 ? 0 : errno;
}

/* How long one wait with no timeout sleeps before looking again: not a
 * poll - it is woken when a signal is kept - only a bound on each wait. */
#define WAIT_FOREVER_STEP_NS (60LL * 1000000000LL)

/* Waits, with `mask` as the calling thread's mask, until a handler has
 * run on it; the mask is then as it was. Always -1 with EINTR. One that
 * was pending and is unblocked by `mask` runs at once. A signal this
 * thread took only to hand on wakes the wait but ran no handler here:
 * it waits on.
 *
 * The wait is a futex wait on `handled`, which the kernel compares with
 * `before` as it puts the thread to sleep: a handler that ran after the
 * look and before the sleep ends it at once (Changed), one during it by
 * its signal (Interrupted). It was pause(), and a handler in that gap -
 * a few instructions, an interrupt's return - left the thread asleep for
 * good: clib's child_signals hung on AArch64 (clib-chld-wait-1; found by
 * MaK-WSL, mailbox 378-379: 13 SIGCHLDs of 50 slept on with the gap
 * widened to 3 ms, none with this wait). */
int sigsuspend(const sigset_t *mask)
{
    struct thread_signals *self = me();
    uint32_t before = load32(&self->handled);
    sigset_t was;
    sigprocmask(SIG_SETMASK, mask, &was);
    while (load32(&self->handled) == before)
        __taaj_signal_wait(&self->handled, before, WAIT_FOREVER_STEP_NS);
    sigprocmask(SIG_SETMASK, &was, 0);
    errno = EINTR;
    return -1;
}

/* sigwait-1: a signal of `set` pending for this thread, or else for the
 * process, taken - its handler not run - and its number; 0 if there is
 * none. Taken with one atomic step, so two threads waiting for the
 * same signal never both take it. Lowest number first. */
static int take_waited(struct thread_signals *self, sigset_t set)
{
    for (int signal = 1; signal < NSIG; signal++)
        if ((set & bit(signal)) && (__atomic_fetch_and(&self->pending, ~bit(signal), __ATOMIC_SEQ_CST) & bit(signal)))
            return signal;
    for (int signal = 1; signal < NSIG; signal++)
        if ((set & bit(signal)) && (__atomic_fetch_and(&pending, ~bit(signal), __ATOMIC_SEQ_CST) & bit(signal)))
            return signal;
    return 0;
}

static long long monotonic_ns(void)
{
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (long long)now.tv_sec * 1000000000LL + now.tv_nsec;
}

/* `sigtimedwait(set, info, timeout)`: takes a signal of `set` that is
 * pending for this thread or the process, without running its handler,
 * and returns its number (and `info`, if not null: info_for's). None
 * pending: waits until one is - kept pending by whichever thread the
 * kernel gave it to (`tell_waiters`) - or `timeout` has passed (-1,
 * EAGAIN; null: no timeout), or a handler of a signal this thread does
 * not block has run on it (-1, EINTR). The signals of `set` should be
 * blocked in every thread (POSIX): one a thread does not block may run
 * its handler there instead. SIGKILL and SIGSTOP are left out. */
int sigtimedwait(const sigset_t *set, siginfo_t *info, const struct timespec *timeout)
{
    if (set == 0 || (timeout && (timeout->tv_sec < 0 || timeout->tv_nsec < 0 || timeout->tv_nsec >= 1000000000L))) {
        errno = EINVAL;
        return -1;
    }
    sigset_t wanted = *set & ~UNBLOCKABLE & ~1UL;
    struct thread_signals *self = me();
    uint32_t handled = load32(&self->handled);
    long long deadline = -1;
    if (timeout) {
        long long ns = (long long)timeout->tv_sec * 1000000000LL + timeout->tv_nsec;
        long long now = monotonic_ns();
        deadline = ns > LLONG_MAX - now ? LLONG_MAX : now + ns;
    }
    for (;;) {
        /* Read before looking: a signal kept after the look moves it,
         * and the wait below then does not sleep. */
        uint32_t seen = load32(&kept);
        int signal = take_waited(self, wanted);
        if (signal) {
            if (info)
                info_for(signal, info);
            return signal;
        }
        if (load32(&self->handled) != handled) {
            errno = EINTR;
            return -1;
        }
        long long left = WAIT_FOREVER_STEP_NS;
        if (deadline >= 0) {
            left = deadline - monotonic_ns();
            if (left <= 0) {
                errno = EAGAIN;
                return -1;
            }
        }
        /* Woken by tell_waiters, ended by a signal's delivery to this
         * thread (its handler, if any, runs first), or timed out. */
        __taaj_signal_wait(&kept, seen, (uint64_t)left);
    }
}

/* `sigwaitinfo(set, info)`: sigtimedwait with no timeout. */
int sigwaitinfo(const sigset_t *set, siginfo_t *info)
{
    return sigtimedwait(set, info, 0);
}

/* `sigwait(set, signal)`: a signal of `set` taken, its number in
 * `*signal`; 0, or an error number (never -1). A handler that runs
 * meanwhile does not end it (POSIX: no EINTR). A set with no signal that
 * can be waited for: EINVAL, as no signal could ever end the wait. */
int sigwait(const sigset_t *set, int *signal)
{
    if ((*set & ~UNBLOCKABLE & ~1UL) == 0)
        return EINVAL;
    for (;;) {
        int taken_one = sigtimedwait(set, 0, 0);
        if (taken_one > 0) {
            *signal = taken_one;
            return 0;
        }
        if (errno != EINTR)
            return errno;
    }
}

/* How many handlers have run on the calling thread: a wait that a
 * signal interrupts asks whether a handler ran here - then EINTR - or
 * only a blocked signal came, kept pending - then it waits on
 * (libc/src/descriptors.rs: a lock's wait, locks-2). The thread's own
 * count: a handler on another thread does not end this one's wait. */
unsigned long __taaj_handlers_run(void)
{
    return load32(&me()->handled);
}

/* Where that count is, for poll and select's waits (libc/src/poll.rs,
 * ppoll-1): OBJECT_WAIT_UNLESS compares it as the wait begins. */
const uint32_t *__taaj_handled_word(void)
{
    return &me()->handled;
}

/* ppoll and pselect's part: `mask` set (if not null) as the calling
 * thread's, and 1 with EINTR if a pending signal it lets through ran its
 * handler on this thread then - the wait then is not made; else 0, and
 * `was` the mask to put back, and `before` the thread's count of
 * handlers run as it was before the mask was set.
 *
 * The wait itself is libc/src/poll.rs's, given `before` and where the
 * count is (__taaj_poll_unless, __taaj_select_unless): each of its
 * waits is OBJECT_WAIT_UNLESS on the count (ppoll-1, MaK-WSL's
 * wait-unless-1), so a handler run after the look here and before the
 * wait begins ends it with EINTR. Plain poll and select after this look
 * waited such a handler through, to the deadline or for ever. */
static int mask_for_wait(const sigset_t *mask, sigset_t *was, uint32_t *before)
{
    if (mask == 0)
        return 0;
    struct thread_signals *self = me();
    *before = load32(&self->handled);
    sigprocmask(SIG_SETMASK, mask, was);
    if (load32(&self->handled) != *before) {
        sigprocmask(SIG_SETMASK, was, 0);
        errno = EINTR;
        return 1;
    }
    return 0;
}

/* libc/src/poll.rs: poll and select, EINTR also if the u32 at `word`
 * no longer holds `before` as a wait begins. */
int __taaj_poll_unless(struct pollfd *fds, nfds_t n, int timeout, const uint32_t *word, uint32_t before);
int __taaj_select_unless(int n, fd_set *read, fd_set *write, fd_set *except, struct timeval *timeout,
                         const uint32_t *word, uint32_t before);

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
    uint32_t before = 0;
    if (mask_for_wait(mask, &was, &before))
        return -1;
    int ready = mask == 0 ? poll(fds, n, milliseconds)
                          : __taaj_poll_unless(fds, n, milliseconds, &me()->handled, before);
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
    uint32_t before = 0;
    if (mask_for_wait(mask, &was, &before))
        return -1;
    int ready = mask == 0 ? select(n, read, write, except, limit)
                          : __taaj_select_unless(n, read, write, except, limit, &me()->handled, before);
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
