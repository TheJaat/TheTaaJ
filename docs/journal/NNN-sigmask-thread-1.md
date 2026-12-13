# Each thread its own signal mask, and _start's stack end found again (sigmask-thread-1)

*Journal entry #NNN · sigmask-thread-1, on branch `sigmask-thread-1` from `waitpid-events-2` (cmake-3 was not pushed then), with `wake-lost-1` merged in twice. Written on TheJat-WSL, 2026-12-12.*

## Why

libc kept one signal mask for the whole process. `pthread_sigmask` in one thread changed it for every thread. libuv blocks every signal around some of its calls and puts the old mask back after, so two threads doing that at once could each save the other's "all blocked" and put it back: every signal blocked in every thread, for good. CMake runs on libuv, and a blocked SIGCHLD is one way for ctest to wait for ever.

POSIX gives each thread its own mask. Signals sent to the process go to any thread that does not block them; signals sent to one thread (`pthread_kill`, `raise`) wait for that thread.

## What it is

**The masks are libc's.** TheKernel keeps no mask: it gives a caught signal to whichever thread of the process heads back to user mode first. libc already decided what a blocked signal does (keeps it pending), so the per-thread mask is all libc (`libc/c/signal.c`), with no kernel change:

- **A slot per thread** (`struct thread_signals`, 64 of them, as many as `THREADS_MAX`): its mask, its own pending set, the signals sent to it (`directed`), the ones deferred while it holds the descriptor table's lock (`deferred`, from wake-lost-1), and a count of handlers run. `pthread_create` takes a slot and copies the creating thread's mask (POSIX), before the thread starts; `pthread_exit` gives it back. Slot 0 is the main thread's. The slot's number lives in the Rust thread record (`threads.rs`, `signal_slot`).
- **`sigprocmask` and `pthread_sigmask` change the calling thread's mask**, as on Linux. `sigsuspend`, `ppoll` and `pselect` swap the calling thread's mask and count its handlers.
- **What the kernel is told** (`tell_kernel`): a signal with a handler is caught. A signal with no handler is caught only while every thread blocks it, so it must wait here; while any thread does not block it, the kernel does its default to the whole process, as POSIX says. That rule needs the masks of all threads at once, so a change by one thread is told again until no other change came while it was telling (`changes`).
- **The hand-off.** A thread that takes a signal it blocks, or one sent to another thread, hands it on (`hand_off`): it refuses signals for a moment (SIGNALS_REFUSE), sends the signal again, and waits on a futex until some thread has taken it (`taken[signal]` moved). The wait is bounded: at most 200 waits of 1 ms, and none at all once no thread would take it. If it can't finish (the thread it was meant for blocked it meanwhile, or ended), the signal goes back to the pending set where it belongs, the process's or that thread's (`retake`), never lost and never waited through.
- **Directed signals.** `pthread_kill` and `raise` mark the signal for the target slot and send it to the process. Whichever thread takes it passes it on to that thread, or keeps it pending for that thread if that thread now blocks it. `raise` returns after its handler has run (bounded by the same limit), as POSIX asks.
- **exec** gives the new program the mask of the thread that called it (`__taaj_signal_blocked` is the calling thread's), and the signals it keeps pending.
- **The deferral from wake-lost-1, per thread.** A signal taken inside `descriptors::with` waits in that thread's `deferred` set. `__taaj_signal_run_waiting`, as `with` ends, routes each one as it would have been routed at once: run, handed on, or pending. No hand-off wait happens inside `with`.

**`_start` finds its stack's end from the stack pointer the kernel gave it** (`libc/src/lib.rs`, its own commit). `_start` is now two instructions of assembly on each of x86_64, AArch64 and RISC-V: they pass the entry stack pointer as a third argument to `start`, the Rust code. TheKernel puts nothing above that pointer but the entry gap (8 bytes on x86_64, 16 on the others) and, after an exec, the two words of `abi::startup::EXEC` (32 bytes). Arguments and environment come by calls, never on the stack. So the end is exact: the pointer plus those, with no rounding. See Bugs, 4.

## Design decisions

- **libc only.** The kernel alternative, a mask per thread in the kernel, is cleaner and is in Not done as a request. The libc design works on the kernel as it is, and keeps all the POSIX rules in one file.
- **Bounded waits only, and a way back.** The coordinator's rule: no busy loops and no unbounded waits. Every wait in a hand-off is a futex wait with a timeout, and it gives up once no thread would take the signal. A signal whose hand-off gave up is taken back on the thread's way out of SIGNALS_REFUSE and kept pending (`retake`, matched to its count so a later one is not mistaken for it).
- **Standard signals merge while pending.** A pending set holds one of each signal, as POSIX allows. The checks count signals sent one at a time, each waited for, so none can merge and every one must run exactly once.
- **siginfo as before.** The kernel gives only `si_signo`; `si_pid` is the process's own and `si_code` 0. A handed-off signal reaches its handler with the same siginfo as one delivered directly (checked). There is no `sigqueue`, so no `si_value`.
- **The stack's end exact, not rounded.** The first version of the `_start` fix rounded the entry stack pointer up to a page. That is right only while everything above the pointer fits in a page. The kernel's layout makes it a few words, so the end is now computed from the layout exactly, and the exec words are read at a fixed offset from the pointer.

## Bugs

1. **The mask was the process's** (the reason for the branch). Fixed as above.
2. **The main thread's slot was never given back** when the main thread called `pthread_exit`: an early return for slot 0. With it gone, the mask rule kept counting a thread that no longer existed. Found by reading, before any boot.
3. **A hand-off could bounce between two threads.** A signal kept for a thread was sent again to that thread even while it was refusing signals in its own hand-off, so it went back and forth. Now it is only sent to a thread that is not refusing; a refusing one finds it in its pending set when its hand-off ends.
4. **`_start` read the wrong stack end, pages low** (from before this branch, J57 and K25; its own commit). `_start` found the end by rounding up the address of one of its own locals, on the comment's belief that its frame was "a few hundred bytes". The built `_start` reserves more than 16 KiB on x86_64 (four pages, from what is inlined into it), so the rounding landed about four pages low. Two things followed:
   - After an exec, the mask and the ignored signals were read from `_start`'s own bytes, not the kernel's words (`0x400000001` where the mask was `0x1000`). A program never got the mask it was exec'd with.
   - The main thread's stack bounds that K25 records (`pthread_getattr_np`, Rust's overflow message) ended pages below the real end.

   Found when clib's new exec check failed, with probes in the program after the exec. Nothing had checked the exec mask on this tree: cexec, which would, fails earlier on this boot (Not done).
5. **My clib check hung, my own fault.** The writing-handler check drained its pipe with reads until one failed, after setting O_NONBLOCK. Pipes here don't keep O_NONBLOCK, so the read after the last byte waited for ever, and clib ended by its 120-second alarm. It now reads only the bytes it knows are there. (On the way I blamed the exec check for reading the child's ready byte, which `start_job_child` already reads. That was wrong, and the probe showed it.)
6. **TCC has no `__atomic_exchange_n`.** The per-thread deferral (the merge) took the deferred set with it, and TCC builds libc on TheTaaJ (tcc64, aarch64-tcc): "unresolved reference to '__atomic_exchange_n'". It is a fetch-and with 0 now, which TCC has.
7. **A slip outside the work:** setting submodule URLs in a scratch worktree wrote them into the shared `.git/config`. Put back to the `.gitmodules` values the same day.

## How I checked it

The kernel under the first merge (wake-lost-1 as of 2026-12-11) panicked at boot on this machine: its FPU self-test, "a new thread's FP registers are not the reset state" (MaK's sched-16; fixed in `threads::spawn_fp`, TheKernel 7a6f2cb). So the libc work was checked in two places, on two kernels.

**1. Before the second merge: a temporary tree.** That was fd7f5e40 with the merged libc (wake-lost-1's libc diff, this branch's signal.c, the writing-handler check, and the fixes in commits 259803889 and 1219fd5c8), on TheKernel **527c24f**. It was never committed or pushed. Each test ran on its own, under the lock:

- `boot64-test` (`-o smp64-test`; on that kernel the debugger self-test fails, which is known and fixed upstream): **clib 326 checks, all passed**. The only failure was "debugger self-test (single-step, hardware slots: K262)". Before the fixes, clib ended by its alarm (Bugs, 5), and then failed only the exec check (Bugs, 4).
- `tcc64-test`, `aarch64-tcc-test`: clib2 ended by its alarm in both, before the writing-handler fix. Not run again on that tree: the merged head's runs below replace them.
- `pipe64-test` (119 checks) and `basics64-test` (33): passed. They cover spawn and exec with the thread's mask.

**2. The merged head itself, on its own kernel** (TheTaaJ d4dd8ebd6 and the commit after it, TheKernel c26aa1c = 4c39770 merged with wake-lost-1's 0a91321), nothing temporary except where it says so, each test alone under the lock. This was the first boot of the merged wake-lost-1.

- **`boot64-test`** (with smp64 at 20, 2 and 1 CPUs): the FPU self-test passes here ("new threads start with the reset FP state..."), and smp64 passed. **clib: 341 checks, all passed.** boot64: all pass except cexec, a base failure from j57-5 (MaK's), fixed by cexec-path-1, offered to MaK. More precisely: cexec exec'd "/cexec", and the C programs are in /bin, so its exec of itself failed with ENOENT. With cexec-path-1's commit applied locally, uncommitted, the exec works, and the program after it exits 0 (`failed` is 0: all its checks passed, the inherited blocked and pending SIGUSR1 among them). But its "cexec: N checks, all passed" line still doesn't reach the terminal, so boot64 still says FAIL for it (Not done).
- **`wake64-test`**: passed.
- **`tcc64-test`**, **`aarch64-tcc-test`**: failed at first. TCC builds libc on TheTaaJ, and the merged signal.c used `__atomic_exchange_n`, which TCC lacks (Bugs, 6). After the fix, both passed: tcc on TheTaaJ wrote all 88 files byte for byte as on the host, clib2 among them.
- **`pipe64-test`**, **`basics64-test`**, **`aarch64-test`**: passed. `tools/touched-parts.py origin/wake-lost-1` lists only boot64 and aarch64 for this branch.

clib's checks (`thread_masks`, after `job_control`), all on the merged head:

- raise, unblocked, runs on the calling thread; a process signal runs on the thread that has it unblocked, with siginfo equal to a direct delivery;
- raise while blocked stays pending for that thread only; pthread_kill to a thread that blocks it is pending for it, then runs there;
- libuv's block-all-and-restore in two threads at once, 1000 times each: each thread's mask put back exactly. Meanwhile 200 signals to the process, one at a time: each run once, none lost, none twice; and signals still delivered after;
- a hand-off to a thread that ends or blocks the signal meanwhile, 200 rounds: each run once, no hang (the race the coordinator asked to test directly);
- a handler that writes to a pipe, its signal sent while this thread and another make descriptor calls, 300 times: each run once, none hung (wake64-test's pattern);
- SIGCHLD once for each of 5 children;
- exec from a thread with SIGUSR2 blocked, with 12 KiB of environment: the program after has that thread's mask, the environment, and a stack end with the kernel's mask word just under it and a local inside it. Exec with 64 KiB of environment fails with E2BIG.

The fork tests the task named can't exist: `fork` is ENOSYS here. Exec carries the calling thread's mask instead.

`cmake64-test` does not exist on this base (cmake-3 was not pushed when the branch was made).

## Not done

- **The kernel request, for MaK.** A per-thread mask in the kernel would make the hand-off unnecessary:
  - SIGNALS_REFUSE (61) taking a mask of signals rather than all or nothing, so that a thread receives only the signals it does not block;
  - a send to one thread (a `signal_send` with a thread, as `tgkill`), so that `pthread_kill` doesn't go through the process and back.

  With those two, libc's `hand_off`, `directed` and `retake` go away, and a signal no thread takes waits in the kernel.
- **Pipes don't keep O_NONBLOCK** (`descriptors.rs`, F_SETFL; `pipe2`): a read of an empty pipe waits whatever the flags. libuv, CMake and anything event-driven rely on it. That is pipe-nonblock-1, next.
- **sigwait and sigtimedwait** are not in libc, before this branch or after it.
- **No sigqueue**, so no `si_value`. The kernel gives only the signal's number, so si_code and si_pid are libc's.
- **An exec's environment is at most what one message holds** (16 KiB with the arguments): 64 KiB is E2BIG. POSIX's ARG_MAX is far bigger.
- **cexec fails in boot64**, a base failure from j57-5 (MaK's), on both kernels, before this branch and after it. Two parts:
  - It execs "/cexec", where there is no such file now. Fixed by cexec-path-1 (a one-commit branch from wake-lost-1, touching only cexec.c), offered to MaK.
  - With that fix, the program after the exec passes all its checks (exit 0), but its line never reaches the terminal. The exec'd program's standard output, when it is the terminal, seems not to arrive; clib's exec check, where it is a pipe, works. That is in J57's exec, MaK's: not looked into.
- **RISC-V's `_start` was not built here.** This machine's toolchain has no `core` for riscv64gc (MaK: until night-b2 is on main). The two RISC-V instructions are the same pattern as the others.

## What I learned

- A check that hangs needs progress lines before any theory. Two of my three theories about the hang were wrong; the probe lines took one boot to find it.
- A comment that sizes a stack frame ("a few hundred bytes") is a promise the compiler doesn't know about. Take the stack pointer from the entry, not from a local.
- Check the test before blaming it: one "fix" I made (the ready byte) was itself wrong, and the next boot said so.

## Testing note

- `make boot64-test`: clib's `thread_masks` checks are in "library: N checks". `make wake64-test` for the writing-handler pattern.
- clib's exec check says which part failed: `M` the mask, `E` the environment, `S` the stack's end, `x` no exec.
