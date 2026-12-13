# sigwait, sigwaitinfo and sigtimedwait (sigwait-1)

*Journal entry #NNN · sigwait-1, on branch `sigwait-1` from `pipe-nonblock-1`. Written on TheJat-WSL, 2026-12-12. No kernel change: the kernel stays at TheKernel's c26aa1c (sigmask-thread-1's).*

## Why

sigmask-thread-1 gave each thread its own mask, and its journal left sigwait and sigtimedwait in Not done. A program with threads usually handles signals in one way: every thread blocks them and one thread takes them with `sigwait`, as ordinary code rather than in a handler. Servers, libuv-style loops and test drivers use this pattern, and libc-test's API list names all three functions. Until this branch, such a program did not link.

## What it is

Three POSIX calls in `libc/c/signal.c`, declared in `signal.h`:
- `sigtimedwait(set, info, timeout)` takes a signal of `set` that is pending for the calling thread or, after that, for the process. Its handler is not run. The call returns its number and fills `info` if `info` is not null. If none is pending, it waits until one of three things happens:
  - a signal of `set` is kept pending;
  - `timeout` passes (-1, EAGAIN);
  - a handler of a signal this thread does not block runs on it (-1, EINTR).

  A timeout that is not a time gives EINVAL. SIGKILL and SIGSTOP are dropped from the set.
- `sigwaitinfo(set, info)` is `sigtimedwait` with no timeout.
- `sigwait(set, &signal)` returns 0 or an error number. A handler running meanwhile does not end it: POSIX gives sigwait no EINTR.

**siginfo**: the kernel gives only the signal's number, so a taken signal's siginfo holds what libc knows. That is `si_signo`, `si_code` 0 (SI_USER) and `si_pid` this process's own. For SIGCHLD `si_pid` is 0, because libc cannot tell which child it was; `waitpid` and `waitid` can. SA_SIGINFO handlers now get the same siginfo through the same function, `info_for`. Their siginfo is unchanged, except that a SIGCHLD handler's `si_pid` is now 0 rather than the process's own pid, which was never the child.

## Design decisions

- **Where the signals are.** A signal blocked by every thread is still caught by libc: `tell_kernel` says "caught" for it, so the kernel delivers it. `route` then keeps it pending, either in the thread's set (for a signal sent to that thread) or in the process's. Those two sets are what `sigwait` looks in. No change to routing was needed. A process-directed signal that arrives while every thread blocks it reaches whichever thread is in `sigwait` through the process's set, and POSIX allows that thread to take it.
- **Taken once.** `take_waited` takes a signal with one `__atomic_fetch_and` that clears its bit and returns the old set. Of two threads waiting for the same signal, only the one whose fetch saw the bit takes it. The thread's own set is checked first, then the process's, lowest number first.
- **No busy wait.** The two places that keep a signal pending (`keep_for_thread` and `keep_for_process`) now also call `tell_waiters`. That moves a count, `kept`, and futex-wakes every waiter on it. A waiter reads `kept` before it looks, so a signal kept after the look moves the count, and the futex wait then returns at once instead of sleeping. Without a timeout, each wait sleeps at most 60 s before looking again. That bound is a safety net, not a poll.
- **EINTR.** A handler that runs on the waiting thread interrupts its futex wait, and the handler's run moves the thread's `handled` count, which the wait compares. The run also moves `kept`. This closes the window between "looked at `handled`" and "went to sleep" (Bugs, 1).
- **Nothing inside descriptors::with.** sigwait holds no lock and calls no descriptor code. Its only wait is the futex wait, which is bounded by the timeout or the 60 s step.
- **Lives with TCC.** signal.c is also built by TCC, so the new code uses only `fetch_and`, `fetch_add` and `load_n`.

## Bugs

1. **EINTR could come at the timeout instead of at once.** sigtimedwait reads `handled`, then sleeps on `kept`. A handler that ran between the two did not move `kept`, so the futex wait slept for the whole timeout, or for the 60 s step when there was none. Found by reading the code, not by a test: the window is a few instructions wide. Fixed by having a handler's run move `kept` too. No wake is needed, because the waiter is the thread that runs the handler.
2. **A build error** (`-Werror`) from an unused variable in the first version of the clib checks.

## How I checked it

clib's `sigwait_checks` adds 10 checks, with alarm(120) as a guard:
- a pending SIGUSR1 is taken by sigtimedwait without its handler, with siginfo's number, SI_USER and pid, and is then no longer pending;
- sigwaitinfo takes a signal sent to the process with `kill`;
- a zero timeout gives EAGAIN, a 50 ms timeout gives EAGAIN after at least 50 ms, and a bad timeout gives EINVAL;
- EINTR: another thread sends SIGUSR2 (unblocked here, handled) while this thread waits 5 s for SIGUSR1. The result is EINTR, the handler ran once, and the wait ended long before 5 s;
- **a signal thread**: all threads block SIGUSR1 and SIGUSR2, and one thread loops in `sigwait`. 100 SIGUSR1 are sent to the process one at a time; each is taken by the signal thread and no handler runs. SIGUSR2 ends the thread;
- **two racers** in sigtimedwait (100 ms steps) for SIGUSR1: 200 sent to the process, 200 taken, none twice and none lost;
- **SIGCHLD**, blocked, is taken by sigtimedwait as a started child exits, and `waitpid` then reaps the child.

The boot tests ran on this branch's head, one at a time under the test lock (`TAAJ_ACCEL=kvm`):

- **boot64-test** (smp64 run on its own below): clib 373 checks, all passed (363 before, plus these 10). The FPU self-test passes. The only FAIL is `cexec`, the base failure from j57-5 (MaK-WSL's), fixed by cexec-path-1 and offered to MaK-WSL.
- **aarch64-keys-test**: clib 379 checks, all passed. The only FAIL is `cexec`, the same base failure.
- **aarch64-test, smp64-test, wake64-test, pipe64-test, basics64-test, tcc64-test and aarch64-tcc-test**: passed. The two TCC tests matter because TCC builds signal.c too.

`tools/touched-parts.py origin/pipe-nonblock-1` lists boot64-test and aarch64-test, which every branch runs.

## The book (chapter 12)

doc-check found 14 quotes in `documentation/12-the-c-library.md` that no longer matched libc's files. 13 had only moved, and their line numbers are now right: fenv.c (3), stdio.c (3), stdlib.c, time.c, sh_system.rs, spawn.rs's waitpid, and descriptors.rs (3). The 14th, spawn.rs's exec family, had changed in substance. j57-5 (MaK-WSL's J57) made exec keep the pid. The book's "exec without exec" paragraph, from entry 100, said exec starts a new process and waits for it. That paragraph's opening sentence and its quote now describe J57's exec, quoting J57's own comment. J57's design is not explained further there; that is MaK-WSL's to write if they want. doc-check is clean for the chapter (65 quotes, 0 problems).

None of those files has a J90 commit. J90 (a shared libc) moved to MaK-WSL's `sched` lane with K216 on 2026-12-09 (U9) and has no code in libc yet.

## Not done

- **sigqueue and pthread_sigqueue.** These are not possible in libc alone. The kernel carries only a signal's number, and it keeps one pending bit per signal, so two of the same signal become one. libc could carry `si_value` only for a signal a process sends to itself, and even then a plain `kill` of the same signal racing it would take the value. A value sent to another process cannot be carried at all. **The kernel request (for MaK-WSL):**
  1. A send that carries a 64-bit value and a code (SI_QUEUE), e.g. a SIGNAL_SEND variant: `(process or thread, signal, value)`.
  2. The kernel fills the sender's pid and the code (SI_USER, SI_QUEUE, CLD_EXITED and its kin for a child's SIGCHLD with the child's pid and status), and gives them to the handler's frame and to the call that takes a pending signal.
  3. Queued, not merged, for at least the real-time range, which needs SIGRTMIN..SIGRTMAX and NSIG above 32. Every signal sent with a value is one entry, up to a per-process limit (RLIMIT_SIGPENDING's role; EAGAIN past it).
  4. The send to one thread that sigmask-thread-1's journal already asked for.

  With those, libc's `info_for` would read the real siginfo, and SIGCHLD's `si_pid` would be the child's.
- **siginfo** remains libc's guess beyond `si_signo` (above).
- **No real-time signals** (SIGRTMIN and up): NSIG is 32 and none are queued.
- **RISC-V** C was not built here, as before (night-b2).

## What I learned

The futex pattern "read the count, look, then wait on the count you read" only holds if everything that should end the wait moves that count. A handler is one more such thing. Here it was easy to forget, because the handler runs on the waiting thread itself.

## Testing note

boot64-test on this branch shows `cexec` failing, as on every branch from wake-lost-1. That is the base failure from j57-5 (MaK-WSL's), which cexec-path-1 fixes and which has been offered to MaK-WSL.
