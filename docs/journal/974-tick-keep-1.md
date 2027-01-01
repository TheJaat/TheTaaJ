# The tick kept through short idles: no timer write in a wake-up's path (tick-keep-1)

*Journal entry #974 · MaK-WSL/sched, the evening of 2026-12-17. K252, the choosing step (the user's night list). On `full-1218` (939df9ff0, TheKernel c7a82d2). The time from "an idle CPU is woken" to "its thread is chosen" was taken apart. Its one large part was the timer being started again, and that write is now gone from most wake-ups.*

## Measured: the choosing, part by part (throw-away stamps, taken out)

Seven TSC stamps in `schedule_as`, from its start to `CHOSEN`, gave six parts:
- **S0-S1:** `timer_resume_ticks`;
- **S1-S2:** `charge`;
- **S2-S3:** `pick_next`, with its retries;
- **S3-S4:** `tell_idle_cpus`;
- **S4-S5:** the save/FP/thread-pointer steps, up to the wait for the chosen thread's last CPU;
- **S5-S6:** the rest up to `CHOSEN`.

They were counted in 64-cycle buckets per switch into a program thread, split by whether the thread leaving was a kernel thread (the idle one, nearly always) or a program's. Medians and 90th percentiles were printed every 2048 switches. `schedbench64-test`, KVM, 2.918 GHz (kvmclock's figure).

A first split by `policy.idling(cpu)` found no wake-up from idle at all: the waker's claim clears that flag before the woken CPU chooses. So the split is by the leaving thread.

| part, from idle (2 and 4 CPUs) | median, cycles | 90%, cycles |
|---|---|---|
| S0-S1 the ticks started again | 64-448 | **9,152-15,232** (3.1-5.2 µs) |
| S1-S2 charge | 320-640 | 960-1,280 |
| S2-S3 the choice | 832-1,344 | 2,112-3,072 |
| S3-S4 tell idle CPUs | 320-448 | 640-896 |
| S4-S5 save, wait for the last CPU | 256-448 | 768-896 |
| S5-S6 the rest | 256-448 | 896-1,216 |

- The medians add up to 1.0-1.3 µs, the 1.1-1.5 µs K252 had. Linux's whole choice is about 0.5.
- From a program thread (no idle involved), S0-S1 is 0. On x86 the save itself (`fp_leave`) is empty; the registers go in the switch.
- **The tail is the timer.** A CPU other than 0 stops its ticks at every idle (K72). Woken, `resume_ticks` writes the TSC deadline again unless a sleeper already set it sooner. Under KVM a timer write is a VM exit, and on this nested host (WSL2's Hyper-V, KVM inside) 3-5 µs. In one wake-up from idle in ten or more it cost more than all the rest of the choosing together.

## The change

`kernel64::idle::keep_tick(idle_ns, timer, tick_ns)`: an idle CPU keeps its tick through its next idle when its last idle was shorter than a tick and no timer interrupt came since it began.
- **A run of short idles** keeps the tick. The wake-up that ends the next one finds the ticks running, and `resume_ticks` does nothing.
- **An idle ended by the timer, or a tick long,** stops the ticks again, as before (K72). The cost is at most one tick per run of short idles.

This is how Linux keeps its tick for short idles: its idle governors' `stop_tick`.

The mechanism is in threads.rs:
- `IdleHere::halt` keeps each sleep's length and the timer's count when it began. The sleep itself moved to `IdleHere::sleep`, unchanged.
- `stop_ticks_while_idle` asks `keep_tick`.
- The timer's count is compared at the next idle, not when the sleep ends. After an mwait (interrupts masked) the timer's interrupt is taken only later. A tick while the CPU ran between two idles also counts, and stops the ticks: the old behaviour, so the safe direction.
- A CPU's first idle stops them as before (`IDLE_LAST_NS` starts at u64::MAX).
- The counts: `ticks_stopped_and_kept`, in `describe_cpu` and in K72's self-test line.

It's generic, so AArch64, RISC-V and LoongArch keep their ticks the same way (a timer write under KVM is an exit there too).

## Results

With the stamps on the changed kernel, wakes from idle, S0-S1's 90th percentile:
- **2 CPUs:** every 2048-switch window at 832 cycles or less, against 9,152-9,216 before.
- **4 CPUs:** three windows of five at 0-576 cycles. Two still at 12,352-13,184: phases with long idles, where stopping the ticks is right.
- The self-test, from boot to its line: ticks stopped to idle 12 times, kept 324. Its own check is unchanged: at most 1 timer interrupt per idle CPU in 50 ticks (it allows 24).

`schedbench`, without stamps, interleaved: before (full-1218's kernel) and after, one boot each, in turn. 4 rounds at 1/2/4 CPUs, then 4 more at 2 CPUs:

| wake-to-run, median / 99% | before | after |
|---|---|---|
| 4 CPUs (4 rounds) | 31, 38, 34, 34 / 162, 156, 111, 134 µs | 42, 25, 27, 36 / **140, 58, 77, 93** µs |
| 2 CPUs (8 rounds) | median 24-45, mean 34 µs | median 24-56, mean 36 µs |

- **4 CPUs:** the 99th percentile averages 92 µs against 141 before; the median doesn't move.
- **2 CPUs:** no change beyond the noise. A worry from the first four rounds (medians 26-56 against 24-33) did not hold in the next four.
- **The busy wake to an idle CPU, about 60 µs, did not change.** That is the host waking a halted vCPU, beyond any guest change. The guest-side cost this entry removes is a few µs inside it.
- **On a real PC the gain is small:** a TSC-deadline write there costs tens of cycles, not microseconds. The cost there is the one tick more per run of short idles, which K72's self-test bounds. Under KVM (a cloud machine, this laptop) each kept tick saves an exit at the wake-up.

## What is left for K252

1. **The choice itself (S2-S3), 0.3-0.5 µs:** `choose` reads every other CPU's published key, and locks one when it looks better. On a wake-up the woken thread is usually in the CPU's own queue, put there by the waker. A look at the own queue first, the others only when their published keys beat it, is the next step to measure.
2. **`charge` (S1-S2), 0.1-0.2 µs:** `process.add_cpu`, `policy.account`, the governor's busy time, the context's charge. Some of it can wait until the tick.
3. **`tell_idle_cpus` and the wait for the last CPU,** 0.1-0.15 µs each.

## Bugs

None in the change. One in the measurement, caught before it misled: the first split by `policy.idling` put every wake-up from idle among the program-to-program switches, since the waker's claim clears the flag first. Split by the leaving thread instead (above).

## Testing note

- Host: the kernel's 658 tests, `keep_tick_only_in_a_run_of_short_idles` among them. x86_64, AArch64 and LoongArch64 build with no warning; RISC-V through `riscv64-test`.
- Boots (KVM, under the test lock): all 17 passed - `kernel64-test` (229s), `boot64-test` (620s), `smp64-test` (29s), `wakeparts64-test` (32s), `thermal64-test` (346s), `quickboot64-test` (9s), `suspend64-test` (111s), `hibernate64-test` (92s), `kill64-test` (51s), `thread64-test` (47s), `times64-test` (98s), `top64-test` (23s), `aarch64-test` (187s), `aarch64-thread-test` (55s), `aarch64-times-test` (99s), `riscv64-test` (215s), `loongarch64-test` (61s).
- `schedbench64-test` passed in every one of the 16 interleaved boots above, and in the 3 runs with the stamps.
