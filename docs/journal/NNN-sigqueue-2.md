# sigqueue-2 (M4): real-time signals in order - none delivered into another's entry, and none ahead of its own deferred ones

*Journal entry · TheJat-WSL, 2026-12-22. On m4-all-1 (f5b75979a, TheKernel a0b3c08), as MaK-WSL asked in mail 512. TheTaaJ: libc's signal.c, clib. TheKernel `sigqueue-2`: signals.rs, threads.rs, syscall.rs, abi. M4 cannot merge until finding 2 is fixed or understood.*

## Why

MaK-WSL's test64 of m4-all-1 failed clib's finding 2 about one run in two, on both CPUs, in clib built by TCC and in the dynamic libc (mail 512):

`full 1, filled 64, killed 1, during 0, delivered 65, seen 65, last code -1 pid N; the first out of order: K (signal 34, value K+1, code -1)`

All 64 queued SIGRTMIN and the kill came, but record K ran last, after the kill. K was 20, 32 or 48. POSIX says a real-time signal's sends are delivered in the order sent. A program that queues work with sigqueue (a job queue, a pipeline of steps) would do the steps out of order.

## How it was found

**A trace build** (`sigqueue-2-trace`, never pushed) recorded what libc did with each SIGRTMIN:

- **D:** taken from the kernel, with `taken[signal]` read right after its own increment;
- **X:** its handler run;
- **R:** kept by a hand-off's retake;
- **d** and **W:** deferred, and seen to later.

It printed the record when finding 2, or signal_infos' "5 SIGRTMIN" check, failed.

**What the trace showed:**

- **Six runs on x86-64 passed** (imaged64 and tcc64, three each). One untraced imaged64 run failed the 5-SIGRTMIN check.
- **Both aarch64-tcc runs failed both checks** in the same way:
  - **The 5 queued SIGRTMIN ran in the order 1 2 3 4 0.** Record 0's D read `taken` as 5 right after its own increment: records 1 to 4 were taken, and their handlers run (D and X for each), between record 0's take and its own handler. Then record 0's X, last.
  - **Finding 2 shows the same at record 49:** D 49, then D 50 and X 50; D 51, then D 52 and X 52, and so on. X 51 and X 49 came last, after the kill.
- **No R appeared:** the retake path MaK-WSL suspected was not taken.

## Cause

When the kernel delivers a caught signal, it blocks nothing: libc keeps the masks. libc's entry blocks the signal, and its handler's mask, only in `deliver()`, and tells the kernel with a system call (SIGNAL_HOLD and SIGNAL_SETUP). Until that call, the kernel's hold of the real-time signals is whatever it was.

An interrupt in that window (the timer's, on AArch64 under TCG most often) returns to user mode through `signals::on_return`. That delivers the next pending signal on top of the first: the next record of the same real-time signal. Its handler ran to the end before the first one's started.

The dispatch's own comment knew this of a system call in that window (the wake of a hand-off's waiters, sigqueue-1's first boot). An interrupt does the same, and nothing in libc can stop it: libc's code has not run yet when the interrupt comes.

MaK-WSL's second line ("SIGRTMIN+1 sent before SIGRTMIN: SIGRTMIN delivered first", once) is the same window. SIGRTMIN is delivered first, then SIGRTMIN+1 on top of it, so SIGRTMIN+1's handler runs first.

## What changed

- **TheKernel:**
  - `threads.rs`: each thread has an `in_signal_entry` flag, read with `in_signal_entry()` and set with `set_signal_entry()`.
  - `signals.rs`:
    - `deliver_with` sets the flag once the thread is sent to the entry;
    - `return_from` (signal_return) clears it;
    - `on_return` (the way back from an interrupt, a fault, a step, an emulated instruction) delivers nothing while it is set.
  - `syscall.rs`: `dispatch` clears it, so every system call ends the entry. What waits is delivered on that call's way back, as before. Linux blocks the signal and the handler's mask itself as it delivers. This kernel does not know the masks, so it waits for the library to say them.
  - `abi`: SIGNAL_SETUP's doc says what an entry is, and what it must do before its first call.
- **libc, `signal.c`:**
  - **`deliver()` always tells the kernel before running a handler for a signal the kernel delivered**, not only when the mask grows. A handler with nothing new to block (SA_NODEFER, an empty mask) would otherwise run inside the entry, and every other signal would wait until it made a call.
  - **`__taaj_signal_dispatch()` keeps a fresh real-time signal behind its own deferred ones** (Bugs, 2).
- **clib:** `signal_queues_fourth`:
  - three SIGRTMIN deferred, and a fourth queued by the first's handler, must run 0 1 2 3;
  - 300 rounds of 8 SIGRTMIN, queued while blocked, must each run in order as they are unblocked.

## Bugs

1. **A signal was delivered into another's entry, ahead of it** (MaK-WSL 512, finding 2).
   - Evidence: the trace above.
   - Cause and fix: above.
   - Proof: sqf, the fix, passes where the trace build failed: aarch64-tcc-test twice, both checks and the 300 rounds. Its mutant, the same libc and checks on m4-all-1's kernel (sqmk), must fail them, and does (sqmk, aarch64-tcc): finding 2 at record 48, and `2 of 300 rounds of 8 SIGRTMIN out of order` (round 81 ran `0 1 2 4 5 6 7 3`).
2. **A real-time signal ran ahead of its own deferred ones** (found in my review of this fix, not in a boot).
   - Evidence: read in `__taaj_signal_run_waiting`. It sees to the deferred signals one at a time; each one's handler ends by telling the kernel its mask. The kernel then delivers what it held, a newer send of the same signal, which ran before the older ones still deferred. The new check shows it: the first deferred SIGRTMIN's handler queues a fourth, and the order was 0 3 1 2.
   - Fix: a fresh real-time signal with deferred ones of its own on this thread is deferred behind them. The run already seeing to them takes it in its turn. Deferred ones exist only from a wait's start to the run after it (`with`, descriptors.rs), so it is never left there.
   - Proof: the mutant without this (sqml) must fail the new check, and does (sqml, tcc64): `deferred, then one queued by the first's handler: 4 seen: 0 3 1 2`. sqf passes it.

## Tests

Boots by TheJat-WSL, 2026-12-22:

| Run | Tree | Target | Result |
|---|---|---|---|
| sq2-a1, sq2-a2 | the trace build (d50b72745, TheKernel a0b3c08) | aarch64-tcc-test | failed, as above: the trace |
| sq2-i1..3, sq2-t1..3 | the trace build | imaged64-test, tcc64-test | passed |
| sqf | 08cfbf839, TheKernel b1c73e0 | aarch64-tcc-test | **passed**: `library: 670 checks, all passed` |
| sqf | 08cfbf839 | tcc64-test, imaged64-test | passed |
| sqf2 | 08cfbf839 | aarch64-tcc-test | **passed** (the second run) |
| sqf2 | 08cfbf839 | boot64-test | clib (built by clang) `library: 722 checks, all passed`; the test failed only on `^11 directories` - m4-all-1's own, `12 directories` since /system shows in ls (MaK-WSL 512, 4: EXPECT_FILES being fixed on m4-all-1) |
| sqmk | the fix's libc on TheKernel a0b3c08 (17587bcc4) | aarch64-tcc-test | **failed, as it must**: finding 2 (record 48) and 2 of the 300 rounds |
| sqml | the fix without libc's deferred order (2878b087d) | tcc64-test | **failed, as it must**: the deferred check, `0 3 1 2` |

TheKernel e3d6d3c adds only the abi doc to b1c73e0.

Host, on 0fdf536f3: `make libc-test`, lanes-check, journal-check and `tools/ready-check.py` passed; both kernels (x86-64, AArch64), signal.c and clib.c compiled in the boots above with no warning. No Rust of user/ changed.

## Not done

- **dispatch's wake of a hand-off's waiters** (`__taaj_signal_wake`, only while a thread waits on `taken`) is a system call before the signal is blocked. It ends the entry there, so a second signal can still come on top while another thread is mid-hand-off of the same one. Moving the wake after the block would delay every hand-off by a handler's length. Left as it was; the dispatch's comment says so.
- **An entry of a program's own** (not libc's) keeps other signals off until its first system call. taaj's two entries (`caught.rs`, `stop.rs`) are a few instructions ending in one.

## The goals

- **Reliable:** a program's real-time signals run in the order sent, on every CPU and under load, as POSIX says; none overtakes another, from the kernel or from libc's own queues.
- **Compatible:** the same order as Linux, which blocks the signal as it delivers it.

## Testing note

How a person checks it: boot TheTaaJ (`make run64`, or `make run-aarch64`) and run `clib` in the shell. It ends with `library: N checks, all passed`, and these checks are part of N. A failing one prints its line and the order it saw, e.g. `clib: round 17 of 8 SIGRTMIN: 8 seen: 1 2 3 4 5 6 7 0`, then `clib: FAILED: 300 rounds of 8 SIGRTMIN queued while blocked: each run in order as it is unblocked`.

The automatic boots that run it: `boot64-test` (clib), `tcc64-test` and `aarch64-tcc-test` (clib built by TCC), `imaged64-test` (dclib, with libc.so).
