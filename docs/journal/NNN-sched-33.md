# A woken thread is not left behind a CPU that woke for another (sched-33)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (K252, the user's "do next"). On `unmap-walk-1` (TheTaaJ d8a4d9fd, TheKernel 6d3a3bf).*

## Why

vconsole-1's round 39 traced every wake-up that landed on a busy CPU (`trace -c -w`, schedbench's loop of starts, 2 CPUs). Of 125, 56 were the serial line's (init in DEBUG_WRITE), which K280 has since removed. Most of the rest had one shape:
- the waker looks for an idle CPU and claims it - a compare-and-swap of its `reschedule` - and interrupts it;
- the CPU comes out of idle for its own reason before the interrupt lands (~46 µs nested): a thread woken on it, or one more important in its queue, and takes that;
- the woken thread stays in its queue behind it, for up to a slice - the woken `sh` behind `shell`, running in user mode, while another CPU stood idle.

No other CPU would take it. The claim makes every other offer pass the CPU over, and an idle CPU looks at the queues only when asked or at its tick.

## What changed

`kernel64/src/sched.rs`:
- **A CPU leaving idle with others still waiting in its queue offers the first of them on**, in `pick_next_as`, right after its switch, under its lock (as `requeue` already offers under it): `Queue::first` gives the first thread's key and allowed CPUs, and `offer` - `offer_from` with the CPUs running somebody less important left out (`victims` false) - claims an idling CPU and interrupts it. That CPU's choice takes the thread from this queue, as any choice takes from another queue.
- Only when the CPU left idle (`from.idle`): that is the race, and a busy CPU's every switch stays as it was. No scan of the CPUs added to the busy path.
- Idle CPUs only, not victims: the thread left waiting is no more owed a running thread's CPU than it was when it was queued - it was offered then, and the claim was its answer.

## Bugs

None found. Review: the lock order (the CPU's lock held; `offer` reads other CPUs' atomics and claims by compare-and-swap, as `requeue`'s offer does from the same place); the claimed CPU's `reschedule` (cleared at the top of its own `pick_next_as`, so the claim that brought it is spent, not left set); a thread the asked CPU may not run (`affinity` from the entry, so only a CPU that may run it is claimed); two CPUs leaving idle at once (each claims a different idler: the compare-and-swap).

## Tests

- Host: `a_thread_left_waiting_by_a_cpu_that_woke_for_another_goes_to_an_idle_one` - round 39's race on three CPUs, step by step: CPU 1 claimed for thread 2, thread 3 (more important, CPU 1 only) queued there first, CPU 1 takes thread 3; idle CPU 2 must be asked and take thread 2. It fails on the old code at that step (`left: 0, right: 4`: nobody asked), and checks that a busy CPU's switch asks nobody. `sched::` 83 pass; `kernel64` 660 pass.
- `cargo check`: the kernel for x86_64, AArch64 and LoongArch64; no clippy warning of its own.
- **Round 48, schedbench before and after** (the same base, 2 and 4 CPUs, twice each, KVM, QEMU's default CPU model; the before and after kernels both carry the scratch spawn timings, TheKernel 68e8e99, never pushed). All eight runs passed. Medians in µs:

| | before | after |
|---|---|---|
| wake-to-run, 2 CPUs | 44, 59 | 61, 44 |
| wake-to-run, 4 CPUs | 83, 42 | 82, 77 |
| the self-test's busy wake to an idle CPU, 2 CPUs | 519, 327 | 147, 228 |
| the self-test's busy wake to an idle CPU, 4 CPUs | 186, 251 | 183, 246 |
| init's answer to a start, 2 CPUs | 572, 556 | 544, 548 |
| init's answer to a start, 4 CPUs | 637, 456 | 482, 516 |

  **No change shows.** The runs differ more among themselves than before from after. This base still writes the log to COM1, whose stalls (K280: hundreds of µs, init's mostly) swamp a race that loses one slice now and then. What it shows is that the change costs nothing measurable. How often the race occurs is counted in round 50.
- **Round 50, the race counted** (a scratch kernel, never pushed: two counters in the pass-on, said at each program's exit; the same base, one boot each, schedbench's whole run):

| | 2 CPUs | 4 CPUs |
|---|---|---|
| a CPU left idle with others still in its queue (the pass-on looked) | 1052 | 1535 |
| an idling CPU found, claimed and asked to take the one left | 34 | 426 |

  So the race is not rare: on 4 CPUs, 426 threads in one run would have waited behind another thread, up to a slice each, while a CPU idled. On 2 CPUs the other CPU is mostly the busy one, so there is seldom an idler to hand to. The look itself is one queue read under a lock already held, and happens only when a CPU leaves idle (1-1.5 thousand times in the run). Both runs passed.

## Testing note

Proven by the host test, which fails on the old code. Rounds 48 and 50 passed (schedbench64-test, 2 and 4 CPUs): no cost measured, and the race counted at 426 hand-overs in one 4-CPU run. Its wake-up gain is lost in this base's COM1 noise, so measure it again on a base with the virtio console (K280, `vconsole-2`) once both are merged. Still to do before a merge: a full test64.
