# wake-fast-1: Linux's wake traced, at parity; idle polling gated, still off by default; a steadier pipe_latency row

*Journal entry · TheJat-WSL, 2026-12-30. On `ipc-fast-2` (a34d0ba56; TheKernel 36e8cb28). The kernel at wake-fast-1 (aa6576b8).*
- *TheKernel:* kernel64: sched.rs (`poll_before_halt`, `another_cpu_works`, a test), threads.rs (`POLL_CAP_NS`, `ask_for_halt_poll_capped`, `POLL_POWER_OK`, `set_poll_power`, `poll_window_ns`), idle.rs (`next_poll_limit_capped`, a test), energies.rs (one call), main.rs (`idlepoll=US`).
- *TheTaaJ:* bench (taajbench.c: pipe_latency_long, pipe_latency_median, pipe_latency_p99, `latencyspin SECONDS slow`; report.py and README.md rows).

*No system call changes.*

## Why

pipe_latency was 18 to 22 us here against Linux's 10.5, in the same KVM guest. ipc-fast-2 left three items:
1. trace Linux's wake;
2. try a bounded poll before the halt;
3. cut the waker's 2 us.

## Linux's wake, traced

These are ftrace events in the same Alpine guest (virt 3.25.1, 2 vCPUs): sched_waking, sched_wakeup, sched_switch, ipi, irq and syscalls. The run was `taajbench latencyspin` (pipe_latency's stream), 4794 wakes onto the other CPU, timed in us on the mono clock.

| step | median us |
|---|---|
| write() entry to sched_waking | 1 |
| sched_waking to the IPI sent | 0 |
| the IPI sent to its irq on the halted CPU | 5 (90%: 6, 99%: 32) |
| the irq to sched_switch | 2 |
| sched_switch to read() returning | 1 |
| whole | 8 |

- Linux does not poll here: cpuidle's driver is "none" and the governor is menu. haltpoll needs the KVM dedicated hint, which this host does not give.
- Its wake goes through `ttwu_queue_wakelist`: an IPI, with the target CPU doing the enqueue.
- The writer's write() returns 4 us after the IPI is sent: the ICR write's VM exit.

Ours after ipc-fast-2, by `trace -w`, wakes onto the other CPU, medians:

| step | us |
|---|---|
| the waker's system call to the IPI | 1.43 |
| the IPI taken | 4.43 (99%: 28.7) |
| the scheduler, the choice and the switch | 0.83 |
| back in the program | 0.46 |
| whole | 7.2 |

So the steady-state wake is at parity with Linux. The IPI's flight to a halted vCPU is the same on both and is most of the time.

In long runs (latencyspin, 6 to 10 s):

| | average | median | 99% |
|---|---|---|---|
| ours | about 10.2 | 7.9 to 8.0 | 42 to 45 |
| Linux | 11.7 to 14.9 | 7.0 to 8.4 | 61 to 156 |

## Why the pipe_latency row still differs

The row is the mean of 400 chunks, and a few tail chunks set it:
- the first chunks (266 to 654 us);
- the pipe's hold-and-backoff tries (slow chunks at 2^k - 2: 6, 14, 30, 62, 126, 254);
- spells where an IPI took 40 to 290 us to reach the halted vCPU.

In 400-chunk runs our 90% was 19 to 60 us and our 99% 212 to 292, against Linux's 12 to 15 and 27 to 58. The slow spells came in phases, when other lanes on the host were busy: host-side delivery, not the guest's code.

So the bench gets a steadier row (below), and the old row keeps its definition.

## What changed

### The poll before the halt: gated

k252-wake-1 already had the mechanism:
- an idle CPU sets `polling` and spins for an adaptive window (haltpoll's grow and shrink, capped at 200 us);
- a waker that sees `polling` sets reschedule and skips the IPI, as Linux's TIF_POLLING_NRFLAG does.

It is on with `idlepoll=on`, or under KVM with the dedicated hint. This branch adds:
- **Only while another CPU works.** A request to choose comes from a CPU at work, or from an interrupt here, which ends the poll anyway. With every other CPU idle, a poll could only wait for an interrupt that costs the same either way. So it does not start, and it ends when the last other CPU goes idle. A CPU asked to choose, but not yet chosen, counts as at work: in a ping-pong it is the one that answers (the review's round 1). An idle machine never polls.
- **Not on battery, not under the saver profile.** energies.rs tells threads.rs at each change of the profile in force or of the power source. The window is still learnt meanwhile, so polling resumes sized.
- **`idlepoll=US`**: on, with a cap of US microseconds (at most 1000; 0 is off).

The default is unchanged: no poll without the dedicated hint. The A/B below shows no clear win on this host.

### The bench: a steadier pipe_latency

The new rows are the same stream for 4000 chunks:
- pipe_latency_long: the mean;
- pipe_latency_median and pipe_latency_p99.

`taajbench latencyspin SECONDS slow` also prints the chunks over 20 us, in order, for a probe.

## Measured

All runs were one boot at a time, selftest=quick, TAAJ_CPU=host, 2 vCPUs, alternating images. Numbers are medians over boots.

### Polling: 4 images x 2 rounds, in a quiet window

| row | ipc-fast-2 | this, default (no poll) | idlepoll=on (200 us) | idlepoll=50 |
|---|---|---|---|---|
| host CPU of the QEMU process, idle 20 s | 1% | 1% | 1% | 1% |
| the same, during latencyspin | 193% | 195% | 196% | 194% |
| latencyspin 8 s: average / median / 99% | 15.7 / 9.5 / 161 | 13.5 / 9.2 / 130 | 12.8 / 9.4 / 116 | 14.4 / 10.0 / 113 |
| 400-chunk latencyspin: median / 90% | 8.8 / 23.5 | 9.3 / 35.4 | 9.2 / 23.0 | 9.8 / 35.0 |
| pipe_latency, us (both boots) | 13.8, 30.2 | 41.0, 15.1 | 12.2, 14.2 | 23.1, 13.7 |
| pipe_proc | 9.23 | 12.57 | 9.58 | 9.65 |
| small_read (fs round trip) | 59.5, 66.6 | 96.9, 63.0 | 58.9, 90.5 | 50.5, 75.6 |
| schedbench wake split: idle CPU, 2 ms apart | 49.5 | 46.5 | 41.0 | 42.5 |
| the same, other CPU, 2 busy | 18.0 | 23.0 | 18.5 | 19.5 |

- pipe_latency is bimodal in every image: about 13 or about 30 us per boot. With polling at 200 us, both boots were low, but so was one boot of each other image. small_read shows no change beyond the noise.
- Idle CPU is the same with polling on. Under load the host's CPU is the same too: the L1 host's KVM already halt-polls a halted vCPU. So here the guest's poll mostly duplicates it.
- A trace of the 200 us poll showed the poke still sent for about 94% of wakes. The writer computes 200 us between writes, so the reader's idle (about 190 us) sits at the cap, and the window oscillates and mostly misses.
- So it is not a clear win, and the default stays off without the hint. `idlepoll=on` or `idlepoll=US` is there for a host where HLT is costlier.

### The waker's 1.4 us

A temporary build counted TSC cycles (3.07 GHz) through a 4 KiB send to a waiting receiver:

| step | cycles |
|---|---|
| system call entry to `ipc::send` | about 230 |
| the claim (handles, the channel's lock) | about 700 |
| the copy into the receiver's buffer (its lines in the other CPU's cache) | about 2420 |
| the wake-up up to the IPI (waiters lock, hold check, placement, enqueue, offer) | about 1550 |
| the IPI itself (x2APIC ICR write, a VM exit) | about 12000, after the wake is on its way |

No single step is large. One structural cut was tried and dropped: waking the receiver before the copy rather than after, so that the copy overlaps the IPI's 4 to 5 us flight. In a 3-round A/B, the median moved 8.86 to 8.04 and 7.98 to 8.30, within the noise, so it was reverted.

### The new rows (3 boots, this branch's default)

The long row spread 1 us across boots where the old row spread 5 us. One noisy boot of the dropped early-wake image raised both, to 31 and 30.

| row | us |
|---|---|
| pipe_latency (400 chunks, the old row) | 15.8 (boots: 18.1, 15.8, 12.7) |
| pipe_latency_long (4000 chunks) | 13.1 (boots: 13.8, 12.8, 13.1) |
| pipe_latency_median | 8.9 |
| pipe_latency_p99 | 146 |

Linux in the same guest (ipc-fast-2's runs): pipe_latency 10.5, median 7.0 to 8.4.

## Bugs

1. **A CPU just asked counted as idle (the review's round 1).**
   - A CPU asked to choose still says it idles until its choice is made.
   - In a ping-pong, the writer going idle saw the only other CPU "idle" and halted without polling, though that CPU was about to answer.
   - Fixed: `reschedule` set counts as at work, with a test.
2. **`latencyspin slow` printed an uninitialised line when no chunk was slow (round 1).** Fixed: the line starts empty.
3. **`idlepoll=US` had no upper bound (round 1).** Fixed: at most 1000 us.
4. **latencyspin leaked its buffer when the stream failed, and read past a zero-length one for a very short run.** These predate this branch, and round 1 found them. Fixed.

## Not done

- A poll that is on can still stop early in one narrow window. A CPU asked to choose clears `reschedule` before it clears `idling`, so a poller sampling in between reads "nobody works" and halts. Its next wake-up then costs an interrupt. No wake-up is lost, and polling is off by default. A fix, if a host ever wants polling: re-check a few times before ending the spin, or clear `idling` before `take_reschedule` (the review's round 2).

- A Linux-like wake list (the target CPU enqueues, no remote run-queue lock): a scheduler redesign, for a fraction of a microsecond.
- The host-side tails (IPIs delivered 40 to 290 us late) are outside the guest. A guest avoids them only by not halting, which costs a busy vCPU.

## Tests (only what ran)

- Host: kernel64 lib, 1420 passed.
- Boots: the Testing note.
- Bench: the A/Bs above.
- An independent review in two rounds: round 1 found Bugs 1 to 4, all fixed; round 2 found no bugs (one speed gap, under Not done).

## Testing note

On TheJat-WSL, 2026-12-30, one at a time, all passed:
- the final build, after the review's fixes: smp64-test, idle64-test, pipe64-test, ipcbench64-test, cpuoff64-test, thread64-test;
- the build before those fixes: the same six and schedbench64-test.

test64 itself was not run: it builds LLVM with 12 jobs, more than this host's lanes allow. The full test runs it.

For the full test:
- idle64-test, cpuoff64-test and smp64-test check the idle loop with the gates;
- `idlepoll=on` in a boot shows the poll line;
- the bench rows pipe_latency_long, pipe_latency_median and pipe_latency_p99 should be steady across runs.
