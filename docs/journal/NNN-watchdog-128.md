# The watchdog's start found idle CPUs "hung" 10 s later (watchdog-128, K223)

*MaK-WSL/sched, 2026-12-19. On `main` (TheTaaJ 9365f7a59, TheKernel 48f0b98). TheKernel b9d963d: kernel64/src/hangs.rs, kernel64/src/watchdog.rs.*

## Why

TheJat-WSL's night test of main 9365f7a59 (mailbox 302), schedbench, a measurement-only run:

> 16 and 64 CPUs ran every step. At 128 CPUs (TAAJ_CPU=host, KVM, on a 24-thread host) the guest was reset right after the "inherit" step: `*** KERNEL HUNG: CPU 88 has had no timer interrupt for 10001 ms (the watchdog, K223)`. CPU 88 was idle, halted in `IdleHere::halt` from `idle_round`. CPU 0 was in syscall::dispatch (schedbench) and CPU 2 in `process::stop_if_killed`; everything else was idle. So either a halted idle CPU's timer isn't re-armed in some path, or the watchdog counts a vCPU the host didn't schedule for 10 s.

## What changed (TheKernel)

- **`kernel64::hangs::Beats`** (new, host-tested): each CPU's last sign of life in milliseconds, 0 while quiet. These are the words `watchdog.rs` kept in its own array before, with the same rules plus one fix:
  - `beat`, `quiet` and `ticking`: each CPU writes its own word, as before.
  - `start`: moves only a *ticking* CPU's word to now. A quiet CPU (0) stays quiet. The move is a compare-and-swap loop, not a load then a store: a CPU going quiet at the same moment keeps its 0.
- **`watchdog.rs`** uses `Beats`, and its `start` says why the quiet CPUs are left alone.

## Bugs

1. **`watchdog::start` woke the watch on every CPU, idle ones too.**
   - **The evidence:** the report above. CPU 88 was halted in the idle loop and reported silent for 10001 ms. Only CPU 0 and CPU 2 were busy: about two of the host's 24 threads, while schedbench's "pinned" step spins two threads on CPU 0. That host was nearly idle, so a vCPU left unscheduled for 10 s doesn't fit. In TheTaaJ-sched's own 128-CPU run (2026-12-16 log), schedbench took 19.7 s. The steps after "inherit" (pinned, 2 x loaded_wake, split, realtime) take about 11-12 s of that, so "inherit" ends about 8 s in. Add the boot from the watchdog's start to the shell's command, and the reset came about 10 s after the watchdog started, which is exactly HUNG_MS. Every step before "inherit" uses at most 8 threads, so most of the 128 CPUs never run one.
   - **The cause:** `watchdog::start` (`main.rs`, just before keeper starts) stored "now" into every CPU's word. By then the other 127 CPUs had gone idle and stopped their ticks (K72), so their words were 0 (quiet). Each was turned into "ticking since now". A CPU with its ticks stopped has no beat. Nothing set its word back to 0 until it next ran and stopped its ticks again: `quiet` is only called from `timer_stop_ticks`. Even then, if it woke and kept its tick (tick-keep-1: the word stayed), it went on waiting for a timer that wasn't coming. So a CPU that got no interrupt and no thread for the first 10 s of watching was "hung", and the machine was reset. At 16 and 64 CPUs, and in the earlier 128-CPU runs, every CPU got something to do (a service, a poke, a TLB shootdown) within those 10 s. At 128 CPUs, CPU 88 didn't.
   - **No timer was lost.** I read every path that sets the word or the timer: `stop_ticks` with `quiet`, `resume_ticks` with `ticking` (the only one, at the top of `schedule_as`), `on_timer`, `timer_wake_by`, tick-keep-1's kept tick, mwait-poll-1's sleep, and PV EOI. After `start`, a non-zero word always means the CPU's ticks are on, and its one-shot APIC timer is set for the next tick or sooner. `start` was the only writer of another CPU's word.
   - **The fix:** `Beats::start` moves only non-zero words, by compare-and-swap.
   - **The proof:** the host test `a_cpu_idle_before_the_watching_starts_is_not_hung_later`. CPUs 1 and 3 are quiet when the watching starts. HUNG_MS + 1 ms later, only CPU 0 has beaten. No CPU is hung, and a CPU that was ticking at the start and silent since still is. With `start` put back to the old store, the test fails ("CPU 1 hung"): mutation-checked.

## Tests

- New host tests in `kernel64::hangs`: `a_cpu_idle_before_the_watching_starts_is_not_hung_later` (mutation-checked, as above) and `ticking_keeps_the_first_time_and_quiet_clears_it`.
- The kernel's host tests: 678 pass, 3 ignored.
- `cargo check`: x86_64-unknown-none and aarch64-unknown-none-softfloat, 0 warnings, the same as before. (`AtomicU64::fetch_update` is deprecated on the pinned nightly, so the loop is written with `compare_exchange_weak`.)
- Not booted: no 128-CPU boot on this 16-thread machine, under the lock or otherwise. Hitting the bug needs a CPU that stays untouched for 10 s, which is luck.

## What is still missing

- **Steal time.** The kernel doesn't read KVM's steal time (`MSR_KVM_STEAL_TIME`) or pvclock's `PVCLOCK_GUEST_STOPPED`. A vCPU the host really leaves unscheduled for 10 s, with ticks on, would still be reported. That is K223's choice (a long HUNG_MS instead), and it isn't what happened here. Linux's lockup detectors discount it. If an overcommitted host ever shows it, look at steal time first.
- The only proof so far is the host test. TheJat-WSL's `TAAJ_CPU=host SCHEDBENCH_CPUS=128 make schedbench64-test` is the boot that showed the bug.

## The goals

- **A watchdog that is right (K223):** it resets the machine only for a CPU that is meant to be ticking and isn't. An idle CPU, idle since before the watching began, isn't hung.

## Testing note

`schedbench64-test` at 128 CPUs (`TAAJ_CPU=host SCHEDBENCH_CPUS="16 64 128"`, KVM): every step runs at 128 too, with no `KERNEL HUNG`. `hang64-test` (K223's fault-hang: a CPU that really hangs is still found), `smp64-test`, `boot64-test`, `kernel64-test`. Results are added here before a merge.
