# Round robin said as it is: sched_rr_get_interval, pthread_setschedprio, and SCHED_RR read back (k253-rr-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (K253's rest, the user's "rapidly develop next workitems"). On `main` (63ee58680, TheKernel 0c2b8b6).*

## Why

K253's row says it was built in sched-8 (entry 688): SCHED_FIFO and SCHED_RR onto the kernel's real-time class, within the caller's ceiling, `sched_get_priority_min`/`max` to match. Checked against POSIX's list of the priority-scheduling calls, two were still missing from libc - `sched_rr_get_interval` (libc-test's `api/sched.c` names it) and `pthread_setschedprio` - and sched.h still said real-time was refused ("SCHED_FIFO and SCHED_RR are EPERM until the kernel has real-time classes"), stale since sched-8.

Reading the kernel for the interval showed a second thing: sched-8's note in libc's sched.rs - "the kernel has no time slice among real-time equals, so SCHED_RR is SCHED_FIFO here, and reads back as SCHED_FIFO" - is the wrong way round. At a slice's end `tick_slice` asks `someone_waiting_for`, whose `bound` lets "one of the same real-time priority, or more important" take the CPU; the kernel's own test `among_equals_the_longest_waiting_goes_first...` turns priority -1 threads over at `end_slice`. Threads of one real-time priority take turns every slice: round robin. So a real-time thread is SCHED_RR, and its interval is the slice.

## What changed

TheKernel:
- `abi::sched::SLICE_TICKS` (2) and `SLICE_NS` (20 ms at abi's 100 ticks a second). The kernel's `sched::SLICE` and `SLICE_NS` are now these, with a compile-time check that the nanoseconds still match the 10 ms tick its virtual time and tests assume - so what libc says is what the scheduler does, and a change of one changes the other.
- `kernel64/scripts/schedbench.c` (`bench_realtime`): an RR interval (positive, under a second - the file is plain C), `pthread_setschedprio` 0 accepted and 50 refused in SCHED_OTHER; the success line ends `RR interval N ms`.
- `schedbench-test.sh` requires `RR interval 20 ms` on TheTaaJ.

TheTaaJ (libc's sched.rs and its headers, MaK-WSL's since J80 and sched-8):
- `sched_rr_get_interval(pid, interval)`: `abi::sched::SLICE_NS` for any thread this program can reach (the same slice for every policy: fair threads take turns at it too); ESRCH for anyone else (`policy_target`'s rule: itself and its unwaited children), EINVAL for no `interval`.
- `pthread_setschedprio(thread, priority)`: a new priority in the policy the thread has - 0 alone in SCHED_OTHER (its nice kept), 1..99 in the real-time class within the ceiling; an error number, as the other `pthread_*` calls.
- The real-time class reads back as SCHED_RR (`policy_of`), not SCHED_FIFO; sched.rs's module note says why. Asking for either still gives the same class - POSIX lets an implementation map policies this way, and now the answer matches the behaviour.
- `sched.h`: the stale comment rewritten; `sched_rr_get_interval` declared; `<time.h>` included for `struct timespec` (POSIX: sched.h defines it as time.h does; time.h includes only stddef.h, so no cycle). `pthread.h`: `pthread_setschedprio`, and its note on the policy no longer says "SCHED_OTHER, priority 0".
- clib's scheduling checks: the interval is 20 ms, EINVAL with no room, ESRCH for pid 999999; `pthread_setschedprio` 0 accepted, 5 and -1 EINVAL in SCHED_OTHER, and the thread still SCHED_OTHER 0 after.

## Bugs

- **sched-8's note had round robin backwards** (above): the evidence is the kernel's `tick_slice`/`bound` and its own host test. Nothing measured depended on it - no program the shell starts can reach real time (EPERM under the default ceiling), and no test read the FIFO answer back (searched: schedbench.c, clib.c, libc-test). Fixed in the note, `policy_of` and both headers.
- **sched.h's stale comment** told C programmers real time was refused.

## Tests

- TheKernel host tests: 661 passed (kernel64), 91 (abi); `cargo check` clean for x86_64 and AArch64 bare targets.
- `make cprogs64` and `make cprogs-aarch64` build libc and every C program, clib with the new checks, with no warning; schedbench compiled with `-Wall` against the new libc.a and linked (both new calls resolved).
- Not booted (development only, the user's order): clib's and schedbench's new checks run in the boots below.

## What is still missing

- `pthread_attr_setinheritsched`, `pthread_attr_setschedpolicy`, `pthread_attr_setschedparam` (and their gets): `pthread_attr_t` and `pthread_create` are libc's threads.rs, TheJat-WSL's - a proposal for them: honour PTHREAD_EXPLICIT_SCHED by setting the new thread's priority before it runs (the kernel's SCHED_SET on the new thread, as `pthread_setschedparam` does).
- `mlock`, `munlock`, `mlockall`, `munlockall`: libc's memory calls, TheJat-WSL's. TheTaaJ has no swap of programs' memory to the disk today except hibernation, so they could succeed doing nothing beyond checking their arguments (as musl on a system without swap) - their call.
- A real SCHED_FIFO (no turn-taking among equals) would need a per-thread flag in the kernel's `bound`; nothing asks for it yet.

## The goals

POSIX's real-time calls do what they say on TheTaaJ, and what libc answers is what the kernel does: one constant, abi's, for the slice both use.

## Testing note

The boots: `boot64-test` and `aarch64-test`, which run clib (EXPECT_C's "library: N checks, all passed" - a failed check would say which), `schedbench64-test` (its `realtime: ... RR interval 20 ms` line), and `kernel64-test` for libc-test's host build. No other test reads these calls.
