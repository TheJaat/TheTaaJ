# A new thread's policy before it runs, and mlock (threads-sched-1)

*Journal entry #1038 · MaK-WSL/sched, 2026-12-18. On `k253-rr-1` (64b8dd91c, TheKernel dc35ab2), whose sched.rs helpers it uses.*

## Why

k253-rr-1's journal left two proposals for libc files that are TheJat-WSL's: the pthread attributes' scheduling calls and the mlock family. TheJat-WSL's mail 294 answered: "390, threads.rs: yes to pthread_attr_set/getinheritsched, schedpolicy and schedparam (applied before the thread runs), and to mlock*: arguments checked, then success. I'll write them after item 4 unless you'd rather; they're small, and you may take them if you get there first - say so." MaK-WSL got there first; this branch is that take (to be said in the next mail).

## What changed

TheTaaJ only (the kernel is k253-rr-1's, unchanged).

libc's threads.rs (TheJat-WSL's file, under their yes - every line here is listed for them):
- `pthread_attr_t` (`Attributes`) keeps glibc's 56 bytes: the unused int after `detached` is now `inherit` (PTHREAD_INHERIT_SCHED 0, the default; PTHREAD_EXPLICIT_SCHED 1), and two of the three spare words hold `policy` and `priority`. A zeroed or `pthread_attr_init`ed attribute means what it meant.
- `pthread_attr_setinheritsched`/`get`, `pthread_attr_setschedpolicy`/`get` (SCHED_OTHER, SCHED_FIFO, SCHED_RR; EINVAL otherwise), `pthread_attr_setschedparam`/`get` (any priority; whether it suits the policy is pthread_create's EINVAL, as glibc).
- `pthread_create` works out first the kernel level the new thread must start with (`sched::start_level`) - EINVAL there costs nothing, nothing is made yet. If one is needed, the thread is made with its new `gate` word at GATE_WAIT; once THREAD_CREATE gives its kernel number, the creator sets the level on it (`sched::give`, SCHED_SET on that thread). Given: GATE_GO and a futex wake. Refused (the ceiling): GATE_DROP, the record goes on the detached list, and pthread_create returns EPERM.
- `begin`, the new thread's first code: after recording its kernel number it waits at the gate (futex) while it is GATE_WAIT, ends with `pthread_exit` at GATE_DROP - before the start function, so nothing of the program's runs on a thread that was refused - and goes on at GATE_GO or 0.

libc's sched.rs (MaK-WSL's):
- `start_level(inherit, policy, priority)`: EXPLICIT - the level `wanted` gives (k253-rr-1's rules: SCHED_OTHER takes 0 only, FIFO/RR 1..99); INHERIT - the creator's own level. None when it equals the process's, the level the kernel itself gives a program's new thread (TheKernel's `try_spawn_in`: "A program's new thread gets its process's priority and CPUs") - then pthread_create is exactly as before: no gate, no extra call.
- `THREAD_SET`: set once this program sets one thread's priority (`set_policy` on a THREAD target). Until then a thread's priority is its process's, so INHERIT needs no question to the kernel at all - an ordinary program's pthread_create costs not one extra system call.
- `give(id, level)`: SCHED_SET; AccessDenied is EPERM (above the caller's ceiling - TheKernel's `ipc::sched_set` checks it for THREAD targets as for processes), anything else EAGAIN.
- `mlock`, `munlock` (EINVAL for a range that wraps), `mlockall` (EINVAL unless the flags are within MCL_CURRENT|MCL_FUTURE|MCL_ONFAULT and hold CURRENT or FUTURE - Linux's rule, so MCL_ONFAULT alone is EINVAL too), `munlockall`: then 0. Nothing of a program's memory is written out to make room on TheTaaJ, so every page already stays as mlock promises.

Headers: `pthread.h` - the attribute's new field names, PTHREAD_INHERIT_SCHED/EXPLICIT_SCHED with a note, the six declarations. `sys/mman.h` - MCL_CURRENT 1, MCL_FUTURE 2, MCL_ONFAULT 4 (Linux's values) and the four declarations.

clib.c (additions only): `sched_seen`, a start function that records the policy its thread finds, and checks in the scheduling part (below).

### Why the creator, and a gate

POSIX: with PTHREAD_EXPLICIT_SCHED the thread is created with the attributes' policy, and pthread_create fails with EPERM if the caller may not set it. TheTaaJ's THREAD_CREATE has no "suspended" flag and takes no priority, so:
- Setting it in the new thread's own start (`begin`) would let pthread_create return 0 for a thread that then cannot get its policy - no EPERM, and a thread running the program's code at the wrong priority.
- Setting it from the creator alone races the thread, which may already be running its start function at the process's priority.
- So the creator sets it and the thread waits for the creator's word before the start function. The thread's only code before the gate is libc's (recording its kernel number), and for a refused thread nothing of the program's runs - POSIX's contract, without a kernel change. A kernel "create suspended" (or a priority argument to THREAD_CREATE) would save the wait; not worth a new call for this.

## Bugs

None found in the existing code. Two things to know:
- A refused thread's pthread_t was already written to `*thread` before the refusal (pthread_create writes it before THREAD_CREATE, so the thread can find itself); POSIX leaves `*thread` undefined on failure, and the record is freed as a detached thread's once it has ended. Joining it is the program's error, as with any pthread_t after a failure.
- A signal for the whole process may be handled on a new thread while it waits at its gate (before its start function, at the process's priority) - as it could on any thread at any time; only the start function waits for the policy. TheJat-WSL's review (mail 302) asked for better: since threads-sched-2 a gated thread waits with every signal blocked and takes its creator's mask at GATE_GO (NNN-threads-sched-2).
- INHERIT sees only priorities this program set (THREAD_SET). One set from outside on one of its threads (another program with the right, through SCHED_SET) is not seen until this program sets one itself: the new thread then gets the process's priority, as before this branch. Written at `THREAD_SET`.

Found after the push by an independent review of the branch (fresh eyes, given only the code), fixed in a second commit:
- **PTHREAD_INHERIT_SCHED ignored a priority given at creation.** Evidence: the review, read at `libc/src/sched.rs` - `start_level` returns at once when `inherit != EXPLICIT_SCHED && !THREAD_SET`, and only `set_policy` set `THREAD_SET`. Cause: `give` (the creator setting a new thread's priority at its gate) did not set it. So a thread started EXPLICIT at another priority gave its own NULL-attribute children the process's priority, not its own, as POSIX's inheritance asks. Fix: `give` sets `THREAD_SET` when the kernel took the priority. Proof: by reading - after it, `start_level` reads the creator's own level (`sched_get(THREAD, 0)`) for every later inheriting create. No clib check can show it: an ordinary program can give no level other than its process's (SCHED_OTHER 0 is the process's level, so nothing is given; real-time is above its ceiling, EPERM), so the case needs a program with a real-time ceiling.
- **The creator could touch a freed record.** Evidence: the review, read at `pthread_create` - after starting its thread the creator stores the kernel number, then (with a gate) stores GO or DROP and wakes the gate. Once a store is visible the thread can run to `pthread_exit`, and another thread's `free_ended` (detached, or dropped at the gate) or `pthread_join` (`*thread` is written before THREAD_CREATE) can free the record first - so the creator wrote or woke freed heap memory. The kernel-number store had the same window before this branch; the gate added the wake. Effect: at worst a stray write or wake into whatever the allocator gave that memory next. Fix: a `creator` word in the record, 1 from before THREAD_CREATE until the creator's last touch; `free_ended` leaves a record whose `creator` is 1 for its next pass, and `pthread_join` yields until it is 0 before freeing (a yield, not a futex: a wake would be one more touch). The two other frees in pthread_create run before any thread started. Proof: by reading every free of a record (four: `free_ended`, `pthread_join`, and pthread_create's two failure paths); the unsafe lints are clean on x86_64, AArch64 and RISC-V 64; `make cprogs64` and `make cprogs-aarch64` build with no warnings.

## Tests

- `make cprogs64` and `make cprogs-aarch64` (under the test lock): libc and every C program, with no warning.
- `clang -fsyntax-only -Wall -Wextra` of clib.c against libc's headers: clean.
- clippy's two safety lints (unsafe-check's) over libc for x86_64, AArch64 and RISC-V 64: clean.
- clib's new checks (they run in the boots, not here - development only):
  - attributes: INHERIT at first; EXPLICIT kept, 7 EINVAL; SCHED_RR and 50 read back, policy 9 EINVAL;
  - EXPLICIT SCHED_RR 50 from an ordinary program: EPERM (its ceiling is the default, abi::sched::CEILING's doc: only a starter that trusts a program raises it);
  - EXPLICIT SCHED_OTHER 5: EINVAL; EXPLICIT SCHED_OTHER 0: created, and the thread sees SCHED_OTHER, 0;
  - the refused threads ran nothing (the start function ran once in all);
  - `mlockall(MCL_CURRENT)` and all three flags 0, `munlockall` 0; `mlockall(0)`, `MCL_ONFAULT` alone and 8 EINVAL; `mlock` of a stack variable 0; a wrapping `mlock` EINVAL.
- libc-test's `api/sys_mman` stopped at MCL_CURRENT; it now gets further (its first complaint changes; conformance.py fails only on a test that passed and fails now, so the baseline needs no edit until a run updates it).

## What is still missing

- mlock's ENOMEM for a range not mapped (Linux checks it): not checked - there is no cheap "is this mapped" call in libc, and nothing is paged out either way. If TheTaaJ ever pages programs' memory out, these four must become real: the kernel told which ranges stay.
- SCHED_FIFO is still the real-time class (SCHED_RR) - k253-rr-1's note.
- A handler could run on a thread waiting at its gate: done in threads-sched-2 (every signal blocked until GATE_GO).
- A kernel THREAD_CREATE that takes a priority would remove the gate's wait (one futex round trip, only for threads that need a policy other than the process's).

## The goals

POSIX's thread scheduling attributes do what POSIX says - the policy given before the thread runs a line of the program's, EPERM when not allowed - without a new kernel call and without costing ordinary pthread_create anything; and real-time programs' `mlockall(MCL_CURRENT | MCL_FUTURE)` at their start succeeds, as it should on a system that never pages them out.

## Testing note

The boots that run clib: `boot64-test` (clib64) and `aarch64-test` (aarch64-clib) - EXPECT_C's "library: N checks, all passed", a failed check names itself. `schedbench64-test` uses pthread_create and the real-time calls (k253-rr-1's checks), so it shows that ordinary thread creation is unchanged. `kernel64-test` builds libc-test's host part.
