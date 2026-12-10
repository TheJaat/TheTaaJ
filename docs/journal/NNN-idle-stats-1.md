# The idle states' counters, through ENERGY_INFO's longer reply (idle-stats-1: K157)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on Track A's `idle-loop-1` (TheTaaJ af550a78, TheKernel e71158f). TheKernel: branch `idle-stats-1`, on idle-loop-1's kernel.*

## Why

Track A's idle loop (`idle-loop-1`) counts how often each CPU entered each idle state and how long it spent there (`threads::idle_states_on`). The coordinator asked for those counters to be reported through ENERGY_INFO, which is our ABI (K247), as a new version of the reply that leaves old readers unaffected, and shown in `energy`. Without them nobody can see whether the deeper states are used, which is what K157 is for.

## What changed

- **ABI (`abi::energy`):**
  - A reader asks for the longer reply by putting `IDLE_ASK | cpus` in the first word of `out`. `IDLE_ASK` is "IDLE" in the high half; `cpus` is how many CPUs its buffer has room for.
  - After the old `WORDS` words, the reply then holds `IDLE_HEADER` words: `IDLE_VERSION` (1), the CPUs there are, the CPUs reported, and the states in force. Then come kind, mwait hint and exit latency for each of `abi::idle::ENTRIES_MAX` states.
  - Then come `IDLE_PER_CPU` words per CPU reported: for each state, how often it was entered and the microseconds spent in it.
  - ENERGY_INFO returns the number of words written.
  - **Old readers are unaffected:** `taaj::energy_info` zeroes its buffer, so its first word is never `IDLE_ASK`, and it gets the 9 words as before, with the same return value.
  - `words_with_idle(cpus)` gives the size.
- **Kernel:**
  - `kernel64::idle::stats_words` lays out the idle part. It is a pure function, host-tested. It converts TSC steps to microseconds through u128, because steps times a million overflow u64 after about 5 hours at 1 GHz.
  - `ipc::energy_info` reads the first word of `out` and, when asked, adds `idle_stats(room)`, capped at `smp::MAX_CPUS`. That uses `idle::TABLE.try_read()` (Track A's read, which never waits), `threads::cpus()`, `platform::tsc_hz()` (0 on AArch64) and `threads::idle_states_on`, whose `allow(dead_code)` is now dropped.
- **Halt's time is always 0:** a halt's sleep ends inside its interrupt, so Track A's loop doesn't time it. The ABI and `energy` say so ("time not measured").
- **User side:**
  - `taaj::energy_info_with_idle(system, cpus)`.
  - `devices::idle_stats`: `parse` (None from an older kernel or another version) and `describe`, which gives a line per state with all CPUs together, then one line per CPU, e.g. `cpu0: C1 10 C3 5 (1.24 s)`. With no table it says `idle: halt only - no idle-state table from the power service`.
  - `energy` prints them after its energy line.
- **`top-test.sh` (TheKernel):** checks `energy`'s "halt only" line. QEMU's firmware has no `_CST`, and power can't hand a table over before mailbox 99's servicefile word anyway.

## How I checked it

- Kernel host tests (`cargo test --lib idle`, 22 pass): `the_idle_stats_are_laid_out_as_abi_energy_says` checks the header, states not in force as zeros, room for 3 of 4 CPUs, counters and microseconds, no table with an unknown TSC, and no overflow at hours of a 4 GHz TSC.
- `cargo check` of the kernel for its own target. The one warning, `set_energy_saving` never used, comes from the base branch and is not part of this change.
- `devices` tests `the_counters_are_read_and_said` and `an_old_kernel_or_no_table`: a 9-word reply, another version, no table, more CPUs than reported, and a reply cut short.
- `cargo check --release --bin energy --bin power --bin top`.
- **Boot tests: for the night** (`top64-test`, `aarch64-top-test`: the new line).

## Bugs

None found in this step.

## What is still missing

- **`top`'s view:** a per-CPU "C-states" column, and the residency as a share of idle time. That needs the idle time per CPU next to these counters.
- **A boot with a table:** thermal-test boot 3's fake `_CST` gives power a table, but the call only works once power holds `system.power` (mailbox 99). After that, boot 3 can run `energy` and check `C2 mwait 0x10` (KVM) or the refusal (TCG).

## Testing note

If `top64-test` fails on the idle line, read what `energy` said. "this kernel does not count its idle states" means the kernel didn't see `IDLE_ASK`: look at `ipc::energy_info`'s first-word read. A list of states means a table was handed over, which can't happen yet without `system.power`. If `energy` failed altogether, check ENERGY_INFO's return value: it is now the word count, and `abi::decode` takes any non-negative count as success.
