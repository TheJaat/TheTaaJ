# The self-tests wait less: wake-ups' rounds sleep exactly, idle CPUs watched 20 ticks (boot-10, K259)

*Journal entry #NNN · MaK-WSL/boot, 2026-12-18. On `main` (TheKernel de6d596). TheKernel: kernel64/src/selftest/system.rs.*

## Why

K259 is boot in about a second. boot-5 (entry 388) measured that a full boot's self-tests take about 6 s of the 7.2 s to the shell under KVM, and listed where they go:
- the file service's stalls: 2.0 s;
- IPC's chain of 2000 nested channels, twice: 1.1 s;
- wake-ups: 0.8 s, and idle CPUs: 0.5 s;
- smp 0.3 s, the timer 0.15 s, threads 0.1 s.

`selftest=quick` skips them, but whether ordinary boots use it is the user's choice, and every test boot runs them all. So the time they spend waiting, rather than testing, is worth taking out without making them prove less.

The two biggest belong to other lanes and stay as they are:
- the stall's 1 s (fscheck, the files lane) was chosen so a client on a busy host can't find it over (entry 250);
- the IPC chain is `echoc`'s (the ipc lane).

Running self-tests side by side would break their leak checks, which count free frames before and after.

## What changed (TheKernel)

- **Wake-ups:** each of the 40 rounds waited with `sleep(2)` (until the second tick ahead: 10-20 ms) for the sleeper to be off its CPU, then spun 0-9 ms so that each round falls in a different part of the 10 ms tick (one lucky distance from the tick could make every round look quick). That was about 20 ms a round, 0.8 s a boot. Now one exact sleep (`sleep_until_ns`, K24) of 1 ms plus the round's 0-9 ms does both: about 5.5 ms a round, 0.22 s.
  - The sleeper waits again within microseconds of answering, so 1 ms is ample.
  - The rounds still differ in their place in the tick.
  - What's judged is unchanged: the 40 rounds, the interrupts counted against the rounds with a CPU idling, the line `check-boot.sh` and `aarch64-test.sh` read.
- **Idle CPUs (K72):** watched for 20 ticks instead of 50, passing below half as before. An idle CPU takes 1-3 timer interrupts in either window, a ticking one takes all of them, so 20 tells them apart as surely. 0.5 s a boot becomes 0.2 s. Still ten tries, the quietest counted.
- **Kept:** smp's offline window (50 ticks of spinning threads never running on an offline CPU). It proves an absence over time, and a shorter window would prove less.

**Expected gain:** about 0.85 s of every full boot (KVM), more under TCG. Measured tonight by `make boot-timeline` (below).

## Bugs

None found. My second reading checked:
- that the exact sleep can't end early (a kill could cut it short, but the self-test thread has none; on a CPU without a one-shot timer it ends at the next tick, later than asked);
- that the round's offset is the same arithmetic as before;
- that no test script reads the idle line's tick count (`check-boot.sh` and `aarch64-test.sh` read only the wake-ups line, unchanged).

## Tests

- `cargo check` (x86_64, AArch64): clean (the one warning, `set_energy_saving` unused on x86, is main's).
- The self-tests run only in a boot: below.

## What is still missing

- The file service's 2 s and IPC's 1.1 s, which are the files and ipc lanes'. A stall that ends when told to, rather than after a second, would keep entry 250's robustness at a fraction of the time. That needs a request in fs's protocol, so it's for TheJat-WSL to weigh.
- Whether ordinary boots use `selftest=quick` stays the user's decision (boot-5).

## The goals

- **Boot in about a second (K259):** the full self-tests wait less and prove the same.

## Testing note

Tonight: `boot64-test`, `boot64-uefi-test`, `aarch64-test`, `smp64-test` (the wake-ups and idle lines, with 2 and more CPUs), and `make boot-timeline` for the self-tests' time against boot-5's 6.1 s. Results are added here before a merge.
