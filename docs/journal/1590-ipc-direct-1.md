# ipc-direct-1: pipes, ports and yields - a woken reader or server kept on its waker's CPU, a yield with nothing else to run returned at once

*Journal entry · TheJat-WSL, 2026-12-29. On `spawn-fast-1` (55b91641f; TheKernel 2e343627). TheKernel: kernel64 (ipc.rs, threads.rs, sched.rs, process.rs; second round also irqtime.rs, interrupts.rs, lib.rs and the new synchold.rs). TheTaaJ: bench (taajbench.c, report.py, README.md). No IDL protocol or system call changed: idl/abi.lock is as it was.*

## Why

fs-pages-1's guest profile found that a small file request spends about 30 of its 46 us in two wake-ups across CPUs. In 8-10 us of each, the host wakes a halted vCPU. spawn-fast-1's own numbers had the pipe round trip at 1.53 times Linux's and the yields at 1.5-1.8 times. The user's order is to be faster than the other systems, taking the best of what they do.

What TheTaaJ already had:
- K251's direct switch, for a thread waiting at the channel itself (`call`, `reply_receive`);
- K192's sync wake-up for a call's request, and K199's for an answer, again only for a thread waiting at the channel itself.

Two common shapes got none of it:
- **A server waiting on a port.** fs and every service of `serve`'s shape wait on a port for many channels. A request to such a server woke it plain: an idle CPU was interrupted for it, and its answer then crossed back.
- **A pipe.** A pipe is a stream channel. A write is a plain send, so its reader was woken plain. With two CPUs, a ping-pong crossed CPUs twice per round trip.

And a `sched_yield` with nothing else to run took the scheduler's lock and chose again, 160 ns, where Linux returns in about 100.

## What changed

### 1. A port's waiter woken as the thread at the channel is (Fuchsia's port wait, L4's call shape)

`Port::post` now carries a `Placement` taken from the send that made the channel ready (`Shared::placement`):
- **a call's request** (priority lent): `WakerWaits`. A sync wake-up onto the caller's CPU, released at the end of the system call (RELEASE_NOW), as `wake_all_lending` does for a thread waiting at the channel. No priority is lent at a port wake-up: port_wait never gives a loan back.
- **an answer**: `WakerWaitsSoon`, held up to 10 us (RELEASE_HELD), as `wake_all_answering`.
- **a pipe's write**: `Stream`, below.
- **anything else** (a driver's news, a notice): plain, because its sender goes on working.

When a thread waited at the channel end itself, it is the one woken sync, and the port's waiters are woken plain: one sync wake-up per send.

A port's waiter is lent nothing. So a sync wake-up there is made only where it cannot sit behind more important work (`Scheduler::sync_fits`):
- the waiter is no more important than the thread running on the waker's CPU (Linux, too, checks a WF_SYNC wake-up for preemption);
- nothing more important than the waiter is queued there;
- for a call's request, nothing of its own level is queued either. Every fair thread is one level, and the CPU could choose that one first while the caller waits.

Otherwise the wake-up is plain.

### 2. A pipe's reader kept for its writer (Linux's WF_SYNC for pipe writers), with a backoff

A write that wakes a reader waiting at the pipe, or a port's waiter for it, holds the reader on the writer's CPU as an answer is held (RELEASE_HELD). The writer most likely reads next, and this CPU then runs the reader with no wake-up across CPUs.

A writer that goes on working instead holds its reader until its next system call made 10 us later, or until the tick (100 Hz), while another CPU idles. The new `pipe_latency_slow` row measured that before the backoff: with a writer computing 5 ms between writes, a chunk took 2.6 ms from write to read, against 0.1 ms with no hold.

So a release that finds the reader still queued, while the writer that held it still runs on that CPU, is a miss (`stream_released`). The writer then holds no reader for its next 2^level - 1 writes:
- the level is 1 for the first miss, or for a miss more than 100 ms after the last one, and goes up to 8 (255 writes) while misses come close together;
- a ping-pong's rare miss (a tick between its write and its read) costs it one plain write;
- a producer that never reads settles at one held write in 256.

Linux keeps the same kind of count of how a thread's wake-ups go (`wakee_flips`).

How a miss is counted:
- It is charged only to the thread whose handle made the hold, and only while that thread runs. A writer that left the CPU had its reader run, and its record is not touched.
- It is counted only at the timed releases: the writer's system call 10 us after the write, and the tick. A writer's next write is no sign of a writer that goes on working.
- A second write to a reader already held on this CPU (write, write, read; two lines of line-buffered output) keeps the hold as it is (`Scheduler::sync_keeps`). Released and held again, the reader would have been offered to another CPU in between.
- `sync_keeps` is true only while the reader is still runnable, read under its settings lock. That is exactly when waking it would do nothing. The CPU's record of a sync wake-up stays after its thread ran, so a reader that ran and waited again is woken (a test for it).

What the backoff does not bound: each retry after a miss can still hold its reader to the tick. A bounded hold would make it unnecessary: an early timer interrupt at SYNC_HOLD_NS, as sleepers have (`on_timer_early`). But it costs a timer write on every held write, a VM exit under KVM, ping-pong included. That is the next step, left for measurement.

### 3. One sync wake-up per CPU, the last one released first

The policy keeps one sync wake-up per CPU (`sync_woken`), and each new one replaced the last. With pipes and ports making them as well as calls, a thread so replaced was left in the waker's queue, offered to no idle CPU, until that CPU came to it. Every path that makes a sync wake-up (lending, answering, holding, placed) now first releases the one before it (`release_previous_sync`): it is offered to another CPU if it still waits, and nothing happens if it has run.

### 4. A yield with nothing to choose returns at once (Linux's `yield` with one runnable task)

`threads::yield_now` returns without the scheduler's lock or a switch when choosing could change nothing (`Scheduler::yield_keeps_cpu`):
- no queue anywhere has a thread;
- nothing has asked this CPU to choose again;
- no spread is under way;
- the CPU is online.

Exited threads are still reaped, as after any choice. The self-tests count frames after a yield. Its time is charged at the next tick or switch.

Three kernel spin loops that yield while another CPU holds what they wait for now pause first (`spin_loop`), since their yield no longer takes a lock round trip:
- process.rs: the mapping walk, twice;
- ipc.rs: a copy under way.

### Not changed

- **The context switch itself** (yield_2threads before this branch: 182-205 ns against Linux's 103-122). The switch already uses XSAVEOPT (k254-fpu-1) and PCIDs (K71). Its cost was not profiled further here: the fast path above makes yields with nothing else to run cheaper than Linux's, and with a second thread runnable the rows below are under Linux's too.
- **IBPB at a switch between programs.** A throwaway build without it gave pipe_proc 8.0-11.1 us against 9.9-11.4 on a noisy host, about 2-3 us per round trip when the two processes share a CPU. Linux by default issues IBPB only for tasks that ask (prctl, seccomp). Whether TheTaaJ should do the same is the user's decision; nothing was changed.

## Measured

Base: spawn-fast-1 (55b91641f / 2e343627). KVM guest, 2 CPUs, bench-1's harness (`bench/run.py`), under the perf lock, second runs, builds alternated with no other QEMU running. us unless said.

Base against this branch, alternated 3 times × 3 runs (n=9 medians, range in brackets). Linux in the same session (n=3):

| row | base | ipc-direct-1 | Linux |
|---|---|---|---|
| pipe_proc | 14.36 (14.0-65.6) | 10.44 (8.5-11.7) | 11.39 |
| pipe_thread | 13.95 (12.9-38.0) | 4.72 (4.2-5.5) | 11.28 |
| yield (ns) | 162.9 | 60.7 | 126.8 |
| yield_2threads (ns) | 192.3 | 62.4 | 122.2 |
| small_stat | 22.32 | 14.79 | 0.591 |
| small_read | 73.2 | 68.2 | 1.295 |
| append_4k | 314 (273-462) | 365 (260-439) | 1.09 |
| getpid_syscall (ns) | 34.8 | 35.8 | 52.0 |
| clock_gettime (ns) | 17.7 | 19.0 | 20.2 |
| spawn | 320.6 | 313.6 | 453.7 |
| tcp_rtt | 104.3 | 117.6 | 85.2 |

That table is from the build before the review's fixes (section 3, `sync_fits` and the pipe backoff). The pipe rows with the final kernel, alternated with two throwaway variants (2 boots × 2 runs each):

| row | final | no backoff | no pipe hold |
|---|---|---|---|
| pipe_proc | 9.5-10.3 | 8.6-8.7 | 13.9-14.7 |
| pipe_thread | 4.2-4.5 | 4.2-4.4 | 12.8-14.2 |
| pipe_compute (both ends compute 50 us a chunk) | 53.7-54.8 | 53.6-55.2 | 53.1-59.0 |
| pipe_latency (writer 200 us, write to read) | 24-37 | 145-195 | 16-32 |
| pipe_latency_slow (writer 5 ms, 100 chunks) | 352-516 | 2570-2650 | 86-126 |

That middle table is from the round-2 kernel (a backoff, but no `sync_keeps`, and misses also counted at the next write). The final kernel against no pipe hold (2 boots × 2 runs, a noisier host):

| row | final | no pipe hold |
|---|---|---|
| pipe_proc | 12.2-12.6 (one boot 18.6) | 15.6-20.1 |
| pipe_thread | 4.8-5.8 (one 8.9) | 14.8-18.0 |
| pipe_twowrite (two writes, then a read) | 11.2-12.3 (one 20.7) | 18.6-21.5 |
| pipe_compute | 53.8-56.2 | 55.1-61.4 |
| pipe_latency | 33-50 | 27-53 |
| pipe_latency_slow | 438-707 | 96-158 |

And the committed kernel (the round-4 nits added), 2 boots × 2 runs: pipe_proc 9.3-10.3, pipe_thread 4.4-5.1, pipe_twowrite 8.4-13.6, pipe_compute 53.5-55.3, pipe_latency 33-61, pipe_latency_slow 518-780; yield 59-79 ns, yield_2threads 62-75 ns.

Notes:
- **pipe_latency_slow** stays above no hold because 100 chunks are too few for the backoff to reach 255: about six tick-scale holds at its start.
- **pipe_compute** shows that a pipeline whose two ends both compute keeps its second CPU: 50 means both run at once, 100 means they take turns.
- **Linux's rows** in this session are slower than in spawn-fast-1's (yield 126.8 against 102.2 ns, pipe_proc 11.4 against 8.9) on the same harness: the host was busier. The ratios in the same session are the fair comparison.
- **The file rows** remain far from Linux's (small_stat 25 times, small_read 50 times). That is the file service's own work, in other lanes (fs-pages-1, write-batch-1). This branch took small_stat from 22.3 to 14.8 us by keeping fs on its caller's CPU.
- **The IPC ping-pong (ipcbench64-test)**, with the final kernel (medians):

  | CPUs | round trip, two programs (median, 99%) | two threads | channel_call through memory | in registers (K251) |
  |---|---|---|---|---|
  | 1 | 5069 ns, 9190 | 5036, 8310 | 4873 | 3094 |
  | 2 | 13410 ns, 48967 | 14088, 48341 | 5046 | 3292 |

  A run of the base kernel straight after it is no comparison. Other lanes' boots were running on the host, and it came out about 3 times slower in every row, 1-CPU rows included (1-CPU round trip 17314 ns), which this branch does not touch. On 2 CPUs the two programs' round trip is still 2.6 times the 1-CPU one, so a call between two programs still crosses CPUs there. The calls in registers and through memory to `channel_reply_receive` stay at 3.3-5.0 us on 2 CPUs. The next step is to find which wake-up in ipcbench's round trip still goes across.

## Bugs

None found in the code that was there before. In this branch's own work:

- My first `wake_all_placed` made a port wake-up plain whenever another sync wake-up was still pending on the CPU. That defeated the pipe ping-pong, where the previous one is nearly always pending. It now releases the previous one first (section 3). Found reading it back before the first build.
- The independent review, round 1, found these, all fixed:
  - A held sync wake-up was overwritten by the next one on every path but the new one, leaving its thread in the waker's queue offered to nobody. Pipes made that common. Fixed by section 3, with a policy test.
  - A sync wake-up never preempts, and a port's waiter is lent nothing. A high-priority reader of a low-priority writer, or a server woken by a caller with something more important queued behind it, could wait until the tick. Fixed by `sync_fits`, with a test.
  - The yield fast path skipped `reap()`, which the self-tests count on before counting frames. It reaps now.
  - Kernel spin loops would have hammered the lock the other CPU needs. They pause first now.
  - A second lock of the waiters per send (`has_waiters`). The wake functions now say whether anybody waited.
- Round 2:
  - `sync_fits` let a call's request in behind a queued thread of the same level, and every fair thread is one level. It is strict for requests now.
  - pipe_compute could not show the pipe hold's cost: its reader seldom blocks. The new latency rows showed it: 2.6 ms per chunk behind a writer that computes 5 ms (held until the tick). That led to the backoff (section 2).
- In my first backoff (a fixed 255 writes after any miss, charged to whatever thread ran at the release), pipe_proc lost 1-4 us: rare misses turned the hold off for long stretches, and some were charged to the wrong thread. It is now exponential, restarts after 100 ms, and is charged only to the writer that made the hold.
- Round 3:
  - Two writes before a read counted a miss at the second write (the release made by the next sync wake-up). The level climbed, and the hold was off in the very ping-pong it is for. Misses now count only at the timed releases, and a second write to the held reader keeps the hold. The new `pipe_twowrite` row covers it.
  - Keeping the hold, my first `sync_keeps` checked only that the CPU's record named the reader. The record stays after its thread ran, so a reader that had run and waited again would have lost its wake-up. It now also requires the reader to be runnable, under its lock, with a test. Found reading it back before the build.
- Round 4: clean (`sync_keeps` cannot lose a wake-up: rule 2 and the settings lock). Two nits were taken: a cheap check that the running thread made the hold, before the policy's two locks, and a comment naming the rule.
- Hand mutants: the `spread` and `offline` conditions of `yield_keeps_cpu` survived, because each comes with a request to choose that the tests saw instead. The test now sets each alone, and both are killed.

## Tests (only what ran)

- Host: kernel64 library 1365 passed. New tests:
  - `a_yield_is_skipped_only_when_choosing_could_change_nothing`;
  - `a_sync_wake_up_lending_nothing_fits_only_behind_no_more_important_thread` (realtime, background and equal-level heads, strict and not);
  - `a_sync_wake_up_released_before_the_next_is_offered_to_an_idle_cpu`.
  The existing sync tests now check `sync_release`'s answer.
- Hand mutants: 14 in sched.rs (`yield_keeps_cpu`'s four conditions; `sync_fits`'s running, empty-queue, strict, equal-level and bound checks; `sync_keeps`'s runnable and slot checks; `sync_release`'s two answers). 13 killed. The survivor is `sync_fits`'s CPU bound check, an equivalent mutant: the per-CPU array has room for every CPU, and a CPU never added publishes idle and an empty queue, so the answer is false either way.
- Coverage (tools/coverage.py): kernel/abi 91.5% (floor 87), kernel/kernel64 93.7% (floor 91).
- `make idl-check` passes (no protocol changed); `tools/ready-check.py` ready.
- Boots, x86-64 (KVM), on the round-3 kernel (all but the round-4 nits):
  - boot64-test, which runs smp64-test at 20, 2 and 1 CPUs first;
  - thread64 (priority lending);
  - suspend64, hibernate64, quickboot64;
  - smp64-test again alone (an earlier run beside boot64 and other lanes' QEMUs got no byte from the firmware in 90 s at 20 CPUs);
  - faults64 with FAULTS_RUNS=5: a power cut, a service killed, memory grabbed twice, the display crashed; 5 of 5 recovered;
  - ipcbench64-test (x86-64 and emulated AArch64, 1 and 2 CPUs).
- Boots on emulated machines, same kernel: aarch64-test, aarch64-thread-test, aarch64-smp-test, riscv64-test (plain, sbi-timer, smp2, smp4, sv39, bigmem, nommu, big, disk).
- After the round-4 nits (threads.rs's cheap check, sched.rs's comment and test): thread64, quickboot64, smp64 (20, 2, 1 CPUs), aarch64-thread-test, riscv64-test, and the kernel64 library's 1366 tests.
- Not run: the full test64.

## Second round: the hold bounded, every program's send held, the file service's requests kept on their CPU

Base: this branch's first round (f91347973, TheKernel f6dbab5e). The coordinator's four points: the pipe hold's cost behind a writer that computes (pipe_latency_slow 518-780 us against about 100 with no hold) must not ship; find the wake-up that still crosses CPUs in ipcbench's 2-CPU round trip (13.4 us against 5.1 on 1 CPU); measure the file rows again; and write down what IBPB costs and what Linux does.

### 1. A pipe's hold bounded by the timer, for writers that go on working (`kernel64::synchold`)

A held reader was let go at its writer's first system call made 10 us after the write, or at the tick. A writer that computes in its program makes no system call, so its reader waited up to a slice (10 ms) while another CPU idled.

Now a pipe's hold still waiting when its writer returns to its program sets the CPU's early timer for when the hold is due (`preempt_if_asked`, `arch::timer_wake_by`). That interrupt lets it go (`on_timer_early` → `release_hold_if_due`), or sets the timer again for a hold made since. A timer that comes after the writer's wait took the hold finds the reader already run: nothing to cancel, nothing offered, no miss counted. The choice (keep, let go, set the timer) is a pure function, `synchold::step`, host-tested.

Setting the timer at every write cost a ping-pong dearly, because a ping-pong's writer does return to its program between its write and its read. Every round paid a timer write and, a round trip being about as long as the hold, an early interrupt: each a VM exit under KVM. pipe_proc went to 19.5 us against 13.8 with no hold at all. So:
- **Only a writer that does not wait soon sets the timer.** A thread that waits (`announce`) while its own pipe hold is younger than 10 us is a writer that waits soon (`note_quick_wait`, `synchold::quick_after_wait`). Its holds set no timer for 1 ms after that (`still_quick`, QUICK_NS). The lapse is so that a producer that once waited on a full pipe, then computes between writes, sets the timer again. A miss clears it.
- **Only the writer that made the hold sets the timer for it** (`synchold::writer_runs`). Before this check, a reader's own system call ends set timers for its writer's hold, which pipe_proc paid for (found by counting arms in a throwaway build: the arms came from the wrong thread).
- **A hit resets the backoff.** A writer that waits soon after its own hold starts its count of misses over. Misses close in time but rare among a ping-pong's writes (a late round let go by the timer) used to climb to 255 plain writes. pipe_twowrite was 11-13 us against 7.5-8.5 with the timer off.
- **The timer's slack.** At the timer, a hold due within 1 us is let go: the APIC counts its own clock, rounded down, and may come a hair early. Set again for the same time, it would interrupt once more at once.

### 2. Every plain send a program makes held for its sender, not only a pipe's (Linux: pipes and unix sockets alike)

ipcbench's two-program round trip is not a call. The request goes as a plain send on one channel and the reply as a plain send on another, so both wake-ups were plain and each crossed CPUs on 2 CPUs. Now a plain send by a program's thread, made in its system call, wakes its reader as a pipe's write does: the same hold, timer and backoff. Linux's unix sockets wake their reader WF_SYNC too.

Sends by kernel threads, and sends from an interrupt handler (`threads::sends_from_program`, `IrqClock::inside`), stay plain: neither passes through a system call's end, where the bound is set. The kernel's own sends (`readable_now`) were plain and still are. i686 keeps no interrupt clock, so `in_handler` is false there; no handler sends on a channel. The flag is read once per send.

### 3. A call to a more important server kept on its caller's CPU (`sync_fits`)

The first round's file numbers (small_stat 22.3 to 14.8 us) came from the build before its review. The review's `sync_fits` refused a sync wake-up to a waiter more important than the running thread. fs runs at -3 ("watched"), its programs at 0, so every request to fs, and to every watched or interactive service, went across CPUs again. This round's first A/B found small_stat back at 21.

For a call's request (RELEASE_NOW) that rule is wrong. Its caller waits within this very call, a few microseconds, and this CPU then chooses the more important server first. It is kept for held wake-ups, which wait behind a waker that goes on. A test covers it.

### 4. IBPB: not changed

A throwaway build without IBPB at switches between programs gave pipe_proc 8.0-11.1 us against 9.9-11.4 (round one, a noisy host): about 2-3 us per round trip when the two processes share a CPU, the IBPB itself under KVM being an MSR write that exits.

What Linux does by default (`spectre_v2_user=auto`, which has meant `prctl` since Linux 5.16; it meant `seccomp` before):
- IBPB is conditional. It is issued only at a switch between address spaces where a task asked for it with `prctl(PR_SET_SPECULATION_CTRL, PR_SPEC_INDIRECT_BRANCH, PR_SPEC_DISABLE)`, or, in `seccomp` mode, where a task runs under seccomp.
- Every switch between processes pays it only with `spectre_v2_user=on`.
- Most processes on a Linux desktop ask for nothing and pay nothing. TheTaaJ issues it at every switch between address spaces. Whether to follow Linux is the user's decision.

### Measured

KVM guest, 2 CPUs, bench-1's harness, under the perf lock, second runs, builds alternated, no other QEMU of mine running; us unless said. The base and Linux columns are this round's first A/B (spawn-fast-1's kernel with this tree's programs against Linux, 3 rounds × 3 runs, medians; Linux n=3). The final column is the committed kernel, from its alternations with a throwaway build whose hold timer was off (3 boots × 2 runs for the pipe rows, 3 × 2 for the file rows), all on the same day.

| row | base (spawn-fast-1) | round 1 (f6dbab5e) | final | Linux |
|---|---|---|---|---|
| pipe_proc | 13.8 | 9.1 | **8.4-8.6** | 9.5 |
| pipe_thread | 13.2 | 4.3 | **4.2-4.3** | 9.0 |
| pipe_twowrite | 15.5 | 12.0 | **6.5-6.6** | 10.5 |
| pipe_latency (writer 200 us) | 15.2 | 18.4 | 15-25 | 10.3 |
| pipe_latency_slow (writer 5 ms) | 124.7 | 518-780 | **108-132** | 141.4 |
| pipe_compute (both ends compute) | 52.7 | 53.3 | 53.2-53.7 | 51.5 |
| yield (ns) | 154 | 57 | 56-61 | 103 |
| yield_2threads (ns) | 185 | 58 | 57-60 | 103 |
| small_stat | 21.0 | 21.3 | **12.2-12.9** | 0.53 |
| small_read | 66.5 | 66.4 | **51.8-55.0** | 1.30 |
| append_4k | 272 | 270 | 231-262 | 0.92 |

The round 1 column comes from that A/B's "new" build: f6dbab5e's kernel. Its pipe_latency_slow is the first round's own figure. Note that round 1's small_stat was 21, not the 14.8 its journal gives: that figure was from the build before its review (section 3 above).

The timer's cost, the final kernel against the same kernel with the timer off (3 alternations × 2 runs):
- pipe_proc 8.4-8.6 against 8.7-9.3;
- pipe_twowrite 6.5-6.6 against 7.5-8.5;
- pipe_latency 15-25 against 19-29;
- pipe_latency_slow 108-132 against 273-696.
On the way there:
- a timer at every write: pipe_proc 19.5;
- the reader's call ends setting timers: pipe_proc 10.4-11.9;
- misses counted with no reset on a hit: pipe_twowrite 10.9-12.7.

ipcbench64-test (medians, then 99%):

| CPUs | round trip, two programs | two threads | 1 KiB messages | 4 clients, server of 1 and 4 threads (requests/s) |
|---|---|---|---|---|
| 1, round 1 | 5069 ns, 9190 | 5036, 8310 | 252 MB/s | 15843, 16307 |
| 2, round 1 | 13410 ns, 48967 | 14088, 48341 | 483 MB/s | 16180, 30460 |
| 1, final | 5109 ns, 11808 | 5442, 15799 | 299 MB/s | 16895, 14663 |
| 2, final | **5047 ns, 9239** | **5364, 7262** | **549 MB/s** | 17288, 31524 |

On 2 CPUs a round trip between two programs now costs what it costs on one. A run right after the change in section 2 alone gave 4892 ns, 6716 on 2 CPUs.

### Bugs (second round)

None found in the code that was there before. In this round's own work:
- The first round's `sync_fits` refused a call's request to a more important server (section 3). It cost the file rows the first round's gain, and its journal's small_stat came from the build before that fix. Found by this round's A/B.
- A timer at every write's return made pipe_proc 19.5 us. A writer that waits soon now sets none (section 1). Found by measuring.
- The quick test used the running thread's mark, not the writer's: a reader's call ends set timers for its writer's hold. Found by counting arms in a throwaway build: they came from the wrong thread.
- Misses close in time climbed the backoff in a ping-pong, which turned its hold off for up to 255 writes (pipe_twowrite 11-13 us). A hit now resets it. Found by an A/B with the timer off and then with no miss counted at the timer.
- The independent review, round 1: no bug. Its risks and nits were all taken:
  - `stream_quick` was set by any wait, so a producer that blocked on a full pipe once kept it. It lapses now (1 ms).
  - The writer, quick and quick-after-wait decisions are now pure functions with tests.
  - The timer's slack.
  - The i686 note.
  - `sends_from_program` read once per send.
- Round 2: no bug. Two nits: a test's name and a line that held only for held wake-ups, and a comment where `quick` is read but not used.
- Kernel host tests flaked twice under the host's load from other lanes: waitnote's reader thread and ends' order test, a different one each time, neither touched here. The next run passed all of them.

### Tests (second round)

- Host: kernel64 library 1378 passed. New:
  - synchold: 12 tests, covering the call's request, the held hold and its time, the pipe's timer, a quick writer, the re-arm, the slack, `writer_runs`, `quick_after_wait`, `still_quick` and the clock read early;
  - irqtime: `inside` through nesting and a stray leave;
  - sched: a watched server called by a fair program fits a call's request, not a held one.
  The test `a_sync_wake_up_lending_nothing_fits_only_behind_no_more_important_thread` is renamed `..._fits_where_nothing_more_important_is_kept_waiting`.
- Hand mutants: 18 in synchold.rs (each arm of `step`, the slack on either side, `writer_runs`, `quick_after_wait`, `still_quick`) and 2 in sched.rs (the strict rule): all 20 killed.
- Coverage: kernel/abi 91.5% (floor 87), kernel/kernel64 93.7% (floor 91).
- `make idl-check` passes (no protocol changed); `tools/ready-check.py` ready.
- Boots, on the kernel before the review's two nits (a comment and a test's name):
  - x86-64 (KVM): boot64-test (with smp64 at 20, 2 and 1 CPUs), smp64-test again alone, thread64, suspend64, hibernate64, quickboot64, faults64 (FAULTS_RUNS=5: 5 of 5 recovered), ipcbench64-test;
  - emulated: aarch64-test, aarch64-thread-test, aarch64-smp-test, riscv64-test.
- Not run: the full test64.

## Testing note

To see the change by hand, on a 2-CPU machine (`make run64 RUN_CPUS=2`):
- `taajbench switch` prints pipe_proc, pipe_thread and pipe_twowrite (about 8.5, 4.3 and 6.5 us here; 14, 13 and 15.5 before), and yield and yield_2threads (about 60 ns; 154 and 185 before).
- pipe_latency_slow (a writer computing 5 ms between writes) should stay near 100-130 us. A few hundred, or ms, means a held reader is waiting for its writer's next system call or the tick: the hold's timer (`kernel64::synchold`) is not doing its work.
- `taajbench files .` prints small_stat at about 12.5 us (21 before): a request to fs stays on its caller's CPU.
- `with programs ipcbench all` gives the same round trip on 2 CPUs as on 1, about 5 us.
- Anything that waits on a pipe or a port is affected: the shell's pipelines, `|` between two programs that both compute, and the file service. A pipeline that seems to run on one CPU while the other idles, or a reader that lags its writer by a slice (10 ms), is this branch's to look at first, and so is a program whose messages to another arrive late by up to 10 us while it computes.
