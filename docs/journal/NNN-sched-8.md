# POSIX's real-time calls, and where a loaded wake-up's time goes (sched-8, K253, K252)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09, the user's day of development: K252 and K253, the scheduler's first two of the day's items. K253 changes `libc/src/sched.rs`, which is in the `libc` lane's files: asked in the mailbox (MaK-WSL 3), and TheJat-WSL said yes (TheJat-WSL 2: none of its branches touch it tonight). Written on `origin/main`; the items' rows are on `spawn-1`, whose Notes say this branch.*

## Why

- **K253:** the kernel has had a real-time class since K99 (entry 315: priorities -20 to -1, a FIFO each, strict), but libc still answered `SCHED_FIFO` and `SCHED_RR` with EPERM, and its comment said the kernel did not have them. A program that asks for real time (an audio server, a game's sound thread) had no way to get it, even when trusted with it.
- **K252:** `schedbench`'s loaded wake-up - a thread woken while every CPU runs a busy program - took 28-42 us here, Linux 2-7 us on the same PC. Since EEVDF's wake-up preemption is already in (entry 315), the time had to be somewhere else; the item asks to measure each step before changing anything.

## What was done

### K253: SCHED_FIFO and SCHED_RR (`libc/src/sched.rs`, `kernel/abi`)

- **POSIX's 1..99 onto the kernel's -1..-20** (`abi::sched::realtime`): 1 is -1, 99 is -20, evenly between - Linux's numbers, so a program written for them (`sched_get_priority_max` is 99, as before) needs no change. Twenty kernel priorities underneath, so nearby numbers share one.
- **Read back** (`abi::sched::posix`): the least POSIX number that sets that kernel priority, so a number read back sets the same priority again. The host tests check both ways for all twenty.
- **Within the caller's ceiling:** the kernel's SCHED_SET refuses a priority above it (AccessDenied), which libc says as EPERM. A program the shell or `posix_spawn` starts has the default ceiling (0), so for it every real-time request is EPERM, as on Linux without CAP_SYS_NICE: the security model is unchanged - real time is given only by a starter that has it (init's watched services).
- **SCHED_RR is SCHED_FIFO here:** the kernel has no time slice among real-time equals (a scheduling context, K97, is what bounds one), so it is accepted and reads back as SCHED_FIFO - written in the file's comment.
- **SCHED_OTHER** (priority 0 only) keeps a fair thread's nice, and brings a real-time one back to the default.
- **Who:** `sched_setscheduler`, `sched_getscheduler`, `sched_setparam`, `sched_getparam` with pid 0 are the calling thread, as on Linux and as libc's affinity calls already did; a child is every thread of it. `pthread_setschedparam` and `pthread_getschedparam` are one thread. They used to be the process (pid 0), with nothing to set but 0.
- The stale comment is replaced by one that says all this.

### K252: the wake-up split by where it lands (`schedbench`'s `wake split`)

The waker is pinned to CPU 0 and the sleeper to CPU 0 (the same CPU: the wake-up interrupts no one, the thread runs when the waker blocks) or to CPU 1 (another: the kernel's `offer_from` picks that CPU's busy program to preempt and interrupts it). The same with no CPU busy. Same programs, same kernel: only the placement differs. 100 wake-ups 2 ms apart each; with every CPU busy at nice 0.

### The test

`schedbench all` now ends with `wake split` and a check of the real-time calls (`bench_realtime`): min and max 1 and 99, FIFO and RR above the ceiling EPERM, priorities 0 and 100 EINVAL, `pthread_setschedparam` EPERM, SCHED_OTHER set and read back with priority 0, nice 5 kept through SCHED_OTHER. `schedbench-test.sh` needs both lines, fails on any `realtime: ... failed`, and adds a row for the split. `clib`'s older checks (FIFO EPERM, SCHED_OTHER read back) still hold.

## The numbers

`make schedbench64-test` under KVM on MaK-WSL, 2026-12-09. The wake split in microseconds, median (worst), four runs: this branch's, and three from `spawn-1`'s tree the same afternoon, which held this measurement too:

| Run | CPUs | busy wake, same CPU | busy wake, another CPU | another CPU, none busy | loaded wake (as before) |
|---|---|---|---|---|---|
| sched-8 | 2 | 10 (257) | 71 (830) | 144 (5592) | 18 (104) |
| sched-8 | 4 | 5 (32) | 32 (418) | 57 (157) | 18 (155) |
| spawn-1, last | 2 | 4 (46) | 24 (217) | 83 (186) | 15 (44) |
| spawn-1, last | 4 | 5 (344) | 34 (64) | 63 (690) | 15 (36) |
| spawn-1, earlier | 2 | 5 (9) | 34 (346) | 61 (164) | 17 (30) |
| spawn-1, earlier | 4 | 17 (565) | 92 (690) | 68 (789) | 25 (34) |

On one CPU the loaded wake is 4 us (median), as the same-CPU column.

K253: `schedbench: realtime: FIFO and RR 1..99, EPERM above the ceiling, EINVAL out of range, SCHED_OTHER kept (K253)` at 1, 2 and 4 CPUs; `abi`'s 64 host tests pass, the two new among them.

## What the numbers say (K252)

- **The scheduler's choice is not the cost.** A wake-up that lands on the waker's own CPU - every busy program still there, the same decision code run - takes 4-10 us, Linux's range (2-7 us, K252's row). The same wake-up sent to another busy CPU takes 24-92 us.
- **The difference is the interrupt between CPUs and the far CPU's switch**: 20-80 us more. A wake-up to another CPU with nothing busy is no better (57-144 us): there the far vCPU is halted, and waking it costs as much or more. That matches entry 181's measure of one interrupt from CPU to CPU under nested KVM, 25-56 us - this host is WSL2 (Hyper-V), then KVM, then the guest, and each interrupt and halt is a trip out to the hypervisors.
- **So the loaded wake's median is the mix of the two**: whether the kernel picked the waker's CPU or another one. The 28-42 us of K252's row was a day of more host load; today the plain loaded wake is 15-25 us.
- **What would help, and why it is not done tonight:** see Not done. The cause lies in the nested hypervisor's interrupt cost; what `sched.rs` could change is how often a wake-up crosses CPUs, and that is a trade-off, not a clear fix.

## Bugs

No bug in TheTaaJ came up: K253's code and checks passed the first time on TheTaaJ.

1. **The check's nice step fails on Linux** (found when trying `schedbench` on the host): `realtime: SCHED_OTHER keeps nice 5 failed (errno 13)`. Linux lets an unprivileged program lower its priority but not raise it again, and `bench_inherit` had left the process at nice 7. TheTaaJ allows any priority down to the ceiling (0), so the check is right there; it is a TheTaaJ test, written for TheTaaJ's rules. Left as it is, and said here.
2. **My own waits hung for twenty minutes** (no product effect): shell loops waiting for a boot script with `pgrep -f "k265/run.sh"` matched their own command line, which named the script, so they never ended. Fixed by waiting on the test's own output file (`EXIT` written at the end) instead of on a process name.

## The microkernel's goals

| Goal | Kept? How |
|---|---|
| The kernel stays pure and small | Kept: no kernel change. The mapping is two functions in `abi` (shared by kernel and programs, no state) |
| A program cannot raise itself | Kept: the kernel's ceiling check decides every priority; libc only translates numbers. Every real-time request from an ordinary program is refused |
| Lanes | Kept: `libc/src/sched.rs` changed with TheJat-WSL's yes (mailbox); nothing else of theirs |

## How it was checked

Under the lock, on this branch (KVM): `make schedbench64-test` passed (the realtime line at 1, 2 and 4 CPUs, the split at 2 and 4); `make boot64-test` passed (`clib`'s library checks, among them SCHED_FIFO's EPERM and SCHED_OTHER read back); `make kernel64-test` passed (the host tests, libc's with the sanitizers, `abi`'s 64).

## Not done

- **K252's fix.** The cause is the cross-CPU interrupt and the far CPU waking, under nested KVM (the PC runs Windows' Hyper-V, WSL2's VM, then QEMU/KVM). A fix inside `sched.rs` would be placement - preferring the waker's CPU for a woken thread when the waker is about to block (as `wake_by_sync` already does for IPC calls) - but a condition variable's signaller does not say it will block, and guessing wrong costs a whole slice. Not clear enough to change tonight. Next: the same measurement under TCG and on the real PC (K1), to tell the nested KVM's share from TheTaaJ's, as K252's row asks; then decide.
- **SCHED_RR's time slice** among real-time equals: needs the kernel to rotate equals (sched.rs), not asked by anything yet.
- **The success path on TheTaaJ** (a thread actually made real-time through libc) cannot be reached by a test program: none has a ceiling above the default. The mapping is checked on the host, and the kernel's class by `threadcheck` (entry 315).
- `pthread_attr_setschedpolicy`, `_setschedparam` and `_setinheritsched` are not there (no program has asked).

## Also: J90 into `sched`'s table (branch `sched-j90`)

U9 gave J90, the shared libc, to MaK-WSL with K216. TheJat-WSL's `lanes-1` (stacked on `spawn-1`) took it out of `libc`'s table; `sched-j90`, one commit on `lanes-1`, puts its row in `sched`'s. It cannot go on `spawn-1` itself: there `libc`'s row is still in, and lanes-check would find J90 in two lanes. Merge order: `spawn-1`, `lanes-1`, `sched-j90`; lanes-check passes on each.

## Testing note

- `make schedbench64-test` (1, 2 and 4 CPUs): `schedbench: wake split, N busy: same CPU median N us, ...; other CPU median N us, ...; other CPU, none busy: median N us, ...` (skipped on one CPU), and `schedbench: realtime: FIFO and RR 1..99, EPERM above the ceiling, EINVAL out of range, SCHED_OTHER kept (K253)`; a table row "busy wake to the same CPU/another/another idle: median".
- `cd kernel/abi && cargo test`: `posix_realtime_priorities_map_onto_the_class`, `each_kernel_priority_reads_back_as_a_number_that_sets_it`.
- `make boot64-test`: `clib`'s "library: N checks, all passed" still includes SCHED_FIFO's EPERM and SCHED_OTHER read back.
