/* signal.h - signals: the kernel interrupting a program, as on Unix.
 * Ctrl+C is SIGINT, a bad pointer SIGSEGV, an alarm SIGALRM.
 *
 *   signal, sigaction   set what a signal does: a handler, SIG_DFL or
 *                       SIG_IGN. A handler runs on the thread the kernel
 *                       interrupted, on its own stack, and the program
 *                       goes on where it was when it returns
 *   raise, kill         send one: to this program, or to a child it
 *                       started (another is EPERM: TheTaaJ gives a
 *                       program no way to reach a process it was not
 *                       handed). One not caught does what it does by
 *                       default - ends the program, which a shell then
 *                       reports as ended by that signal; or nothing,
 *                       for SIGCHLD and its kin
 *   sigprocmask         block signals: one that comes while blocked
 *                       waits, and is delivered when it is unblocked
 *   sigpending, sigsuspend, and sigset_t and its functions
 *   sigwait, sigwaitinfo, sigtimedwait
 *                       take a pending signal of a set without running
 *                       its handler, waiting for one if none is (the
 *                       set blocked in every thread, as POSIX asks)
 *   alarm, pause        (unistd.h)
 *
 * A call that waits - read and write of a pipe, a socket or the
 * keyboard, waitpid, accept, recv, sem_wait, a lock - and is interrupted
 * by a handler on its thread fails with EINTR (a write or a read that
 * moved bytes says how many), unless the handler was installed with
 * SA_RESTART: then it goes on waiting. signal() installs with
 * SA_RESTART, as glibc's does; siginterrupt changes it. poll, select,
 * nanosleep, sem_timedwait, sigtimedwait, pause and sigsuspend fail
 * with EINTR whatever SA_RESTART says. A signal ignored, or one whose
 * default does nothing (SIGCHLD, SIGWINCH, SIGURG, SIGCONT), never
 * interrupts. pthread_cond_wait is never interrupted (eintr-1). Each
 * thread has its own mask. The numbers are Linux's. */

#ifndef _SIGNAL_H
#define _SIGNAL_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SIGHUP 1
#define SIGINT 2
#define SIGQUIT 3
#define SIGILL 4
#define SIGTRAP 5
#define SIGABRT 6
#define SIGIOT SIGABRT
#define SIGBUS 7
#define SIGFPE 8
#define SIGKILL 9
#define SIGUSR1 10
#define SIGSEGV 11
#define SIGUSR2 12
#define SIGPIPE 13
#define SIGALRM 14
#define SIGTERM 15
#define SIGSTKFLT 16
#define SIGCHLD 17
#define SIGCONT 18
#define SIGSTOP 19
#define SIGTSTP 20
#define SIGTTIN 21
#define SIGTTOU 22
#define SIGURG 23
#define SIGXCPU 24
#define SIGXFSZ 25
#define SIGVTALRM 26
#define SIGPROF 27
#define SIGWINCH 28
#define SIGIO 29
#define SIGPWR 30
#define SIGSYS 31
/* The real-time signals (sigqueue-1): Linux's numbers from 34, as glibc
 * and musl give SIGRTMIN, to 63 - not Linux's 64: a sigset_t is 64 bits,
 * bit 0 none. Each one sent is queued and delivered on its own, the
 * lowest number first, with its sigqueue value; a standard signal sent
 * again while pending is one. Their default ends the program. */
#define SIGRTMIN 34
#define SIGRTMAX 63
#define NSIG 64
#define _NSIG NSIG

typedef int sig_atomic_t;
typedef void (*sighandler_t)(int);

#define SIG_DFL ((sighandler_t)0)
#define SIG_IGN ((sighandler_t)1)
#define SIG_ERR ((sighandler_t)-1)

/* A set of signals: bit n for signal n - 64 bits, for signals 1 to 63,
 * on every machine (unsigned long long on i686, K175). */
#if __SIZEOF_LONG__ == 4
typedef unsigned long long sigset_t;
#else
typedef unsigned long sigset_t;
#endif

/* A value sent with a signal (sigqueue), or given to a timer's. */
union sigval {
    int sival_int;
    void *sival_ptr;
};

/* What sigaction's handler with SA_SIGINFO is told, sigwaitinfo too,
 * and what waitid fills in: who sent the signal (si_pid, si_uid - the
 * kernel says, for one from another program) and how (si_code: SI_USER
 * for kill, SI_QUEUE for sigqueue with its si_value, SI_TKILL for
 * pthread_kill and raise, SI_KERNEL for the kernel's own); for SIGCHLD,
 * the child's number, how it ended or changed (a CLD_ value) and its
 * exit code or signal (si_status). */
typedef struct {
    int si_signo;
    int si_errno;
    int si_code;
    pid_t si_pid;
    void *si_addr;
    uid_t si_uid;
    int si_status;
    union sigval si_value;
} siginfo_t;

#define si_int si_value.sival_int
#define si_ptr si_value.sival_ptr

/* si_code: who sent it. Linux's numbers. */
#define SI_USER 0
#define SI_KERNEL 0x80
#define SI_QUEUE (-1)
#define SI_TIMER (-2)
#define SI_TKILL (-6)
/* An asynchronous I/O request done (aio.h; aio.c). */
#define SI_ASYNCIO (-4)

/* si_code for SIGCHLD and waitid: the child exited, or a signal ended
 * it (CLD_DUMPED is never said: nothing is dumped); and, for waitid
 * with WSTOPPED or WCONTINUED (K45), a signal stopped it or SIGCONT
 * continued it. */
#define CLD_EXITED 1
#define CLD_KILLED 2
#define CLD_DUMPED 3
#define CLD_TRAPPED 4
#define CLD_STOPPED 5
#define CLD_CONTINUED 6

/* A signal stack (sigaltstack): where handlers installed with
 * SA_ONSTACK run - the only place one can when the thread's own stack
 * has overflowed. Each thread has its own. */
typedef struct {
    void *ss_sp;
    int ss_flags;
    size_t ss_size;
} stack_t;

#define SS_ONSTACK 1
#define SS_DISABLE 2
#define MINSIGSTKSZ 4096
/* Room for a handler that does I/O: one message is up to 16 KiB (K63),
 * and a printf in a handler keeps one on the stack, with the kernel's
 * frame on top. (read and write do not: on a short stack they use a
 * small message, or one from the heap - signal-safe-1.) */
#define SIGSTKSZ 65536

int sigaltstack(const stack_t *stack, stack_t *old);

struct sigaction {
    union {
        sighandler_t sa_handler;
        void (*sa_sigaction)(int, siginfo_t *, void *);
    };
    sigset_t sa_mask;  /* blocked while the handler runs */
    int sa_flags;
    void (*sa_restorer)(void);
};

#define SA_NOCLDSTOP 1
#define SA_NOCLDWAIT 2
#define SA_SIGINFO 4
#define SA_ONSTACK 0x08000000
#define SA_RESTART 0x10000000
#define SA_NODEFER 0x40000000
#define SA_RESETHAND 0x80000000

#define SIG_BLOCK 0
#define SIG_UNBLOCK 1
#define SIG_SETMASK 2

sighandler_t signal(int signal, sighandler_t handler);
int sigaction(int signal, const struct sigaction *action, struct sigaction *old);
int siginterrupt(int signal, int flag);
int raise(int signal);
int kill(pid_t process, int signal);
/* `signal` to every program of the process group `group` (k45-tty-1): a
 * group of this program's children, started by posix_spawn with
 * POSIX_SPAWN_SETPGROUP - kill(-group, signal). ESRCH for any other. */
int killpg(pid_t group, int signal);
/* `signal` to `process` (this one, or a child) with `value`: its handler
 * is told SI_QUEUE and the value. EAGAIN when a real-time signal has
 * too many waiting there already. */
int sigqueue(pid_t process, int signal, const union sigval value);

int sigemptyset(sigset_t *set);
int sigfillset(sigset_t *set);
int sigaddset(sigset_t *set, int signal);
int sigdelset(sigset_t *set, int signal);
int sigismember(const sigset_t *set, int signal);
int sigprocmask(int how, const sigset_t *set, sigset_t *old);
int sigpending(sigset_t *set);
int sigsuspend(const sigset_t *mask);
/* Waits until one of the signals in set - which the caller has blocked
 * - is pending, takes it (it is no longer pending, and no handler runs
 * for it) and says which in *signal. 0, or an error number: EINVAL for
 * an empty set. */
int sigwait(const sigset_t *set, int *signal);
int pthread_sigmask(int how, const sigset_t *set, sigset_t *old);
int pthread_kill(unsigned long thread, int signal); /* J59: see pthread.h */
struct timespec;
int sigwait(const sigset_t *set, int *signal);
int sigwaitinfo(const sigset_t *set, siginfo_t *info);
int sigtimedwait(const sigset_t *set, siginfo_t *info, const struct timespec *timeout);

/* What a timer does when it runs out (timer_create, time.h): signal
 * the process, call a function, or nothing. Linux's layout. */
#define SIGEV_SIGNAL 0
#define SIGEV_NONE   1
#define SIGEV_THREAD 2
struct sigevent {
    union sigval sigev_value;
    int sigev_signo;
    int sigev_notify;
    void (*sigev_notify_function)(union sigval);
    void *sigev_notify_attributes;
    char _rest[32];
};

#ifdef __cplusplus
}
#endif

#endif
