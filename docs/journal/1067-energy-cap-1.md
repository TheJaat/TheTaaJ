# The CPU's speed cap: passive cooling and `_TPC` hold the CPU under a share of its fastest (energy-cap-1)

*Journal entry #1067 · MaK-WSL/devices, 2026-12-18. On `tstates-1` (ef06d0954, which holds thermal-notify-1). K243 (the CPU slowed when hot) with K157 (CPU frequency). The ABI word was agreed with TheJat-WSL (proposal A, mail 299): "CAP_PERCENT in ENERGY_INFO: at the end of the words, readers going by length, clamped to 1..=100 with 0 taken as 100 (none)". Kernel: abi/src/lib.rs, kernel64/src/energies.rs, ipc.rs, perf.rs, perf/governor.rs, threads.rs, arch/*/energy.rs. TheTaaJ: devices/src/acpi_pstate.rs, user/src/bin/power.rs, user/src/bin/energy.rs. None of TheJat-WSL's files: they add the word to `sysinfo` after this merges.*

## Why

thermal-notify-1 worked out ACPI's passive formula (`_TC1`, `_TC2`, every `_TSP`), and tstates-1 read the firmware's throttling limit (`_TPC`). Both were only said in the log. The kernel had one lever for heat: THERMAL_SLOW, which holds the saver profile on or off. The saver lets the CPU run up to the middle of its P-states. A zone that is still too hot under the saver had nothing more to ask for. A firmware that raised `_TPC` (its last brake) was ignored.

The cap is the finer lever both were waiting for. It is a ceiling on the CPU's speed, in percent of its fastest. The governor never chooses a P-state over it. Under HWP, the CPU's own speed choice is held under it.

## What changed

- **ABI (abi::energy).** ENERGY_INFO's answer grows from 9 words to 10 (`WORDS`).
  - The new word, `CAP_PERCENT` (index 9), is the cap in force: 1..=100, 100 means none.
  - It is at the end, so a reader of the first nine reads as before. The longer reply's idle counters (idle-stats-1) follow all `WORDS`, and `devices::idle_stats::parse` goes by `WORDS`.
  - The cap is set through ENERGY_INFO's `profile` argument as `CAP_SET | percent` (0x100 | the percent in the low byte). `cap_percent` turns 0 and anything over 100 into 100, as agreed.
  - Setting it needs the system handle's **rights::POWER**, the power service's `system.power`. Any other system handle gets AccessDenied. The profile is a preference that `top` and `ps` may set; the cap is thermal protection, and a program that may set a profile must not be able to lift a cap holding a hot CPU down.
- **Kernel, energies.rs.**
  - `CAP` holds the cap. `set_cap` changes it under the profile's lock, bumps `SET` so that every CPU re-applies its HWP request at its next tick, and logs once per change: `[energy] the CPU's speed capped at N % of its fastest (...)` or `[energy] the CPU's speed cap lifted (was N %)`.
  - `info()` returns it as the tenth word.
- **Kernel, perf/governor.rs: `capped(entries, limit, percent)`.** It returns the fastest entry at or under `percent` of the table's fastest speed, and never one faster than `limit` (`_PPC`).
  - This is how Linux's ACPI passive cooling caps cpufreq's maximum: a share of the table's fastest, turbo's entry where the table has one.
  - If no entry is that slow, it returns the slowest: the cap slows the CPU, it never stops it.
  - threads.rs `choose_speed` reads the cap afresh each window and passes the capped limit to `decide`. So `choose`, the boost and the performance profile all stay under it, within one window (10-100 ms) of a change.
- **Kernel, perf.rs: `hwp_ceiling(highest, ppc, percent, capped_before)`.**
  - Under a cap, HWP's maximum is `percent` of the CPU's highest ratio (IA32_HWP_CAPABILITIES' bits 7:0, read by the new `arch::energy::hwp_highest`). It is rounded down, at least 1, and never over `_PPC`'s ratio. `with_hwp_max` still keeps the CPU's lowest.
  - With no cap, the answer is `_PPC`'s ratio as before. If there is no `_PPC`, it is 0 (the maximum left as the firmware set it), unless a cap was applied before. Then it is the highest, so that lifting the cap gives the speed back.
  - If the highest reads 0, `_PPC`'s ratio is used alone: there is nothing to take a share of.
  - The other architectures' `hwp_highest` is 0, and none of them has HWP.
- **devices/src/acpi_pstate.rs: `TStates::cap_percent`.** It returns `_TPC`'s state's share of the clock: 100 for `_TPC` 0, and for an index past the last state (ignored, as `describe_tstates` already says).
  - The clock-modulation MSR is not written. `_TPC`'s share becomes a P-state ceiling instead, which lowers the voltage too and so saves more power than skipping clocks at the same voltage.
- **user/src/bin/power.rs: `Firmware::apply_cap`.** The cap is the lowest of every zone's passive formula cap (while that zone's passive cooling is on) and `_TPC`'s lowest share over the processors (`tstates_text` now returns it).
  - It is told to the kernel only when it changes, and said: `[power] thermal: the CPU capped at N % (passive cooling)`, `(the firmware's throttling limit (_TPC))`, or both; and `[power] thermal: the CPU's speed cap lifted`.
  - It is called at the start, after the T-states are read, and in the loop after the zones and a Notify 0x82's re-read.
  - The saver profile is still held for passive cooling (THERMAL_SLOW). The cap is a finer ceiling on top of it.
  - The passive formula's line no longer says "said only".
- **user/src/bin/energy.rs.** It reads the word by length and says `energy: the CPU's speed capped at N % of its fastest (...)` only while there is a cap. QEMU never has one, so no test's lines change.

## Bugs

- **A power restarted by init could never lift a cap** (found in my own review of the diff, before committing).
  - Evidence: `cap_told` started at 100. A power that had set 50 % and was then restarted (a crash, init's restart) would work out 100 once the zone cooled, see "no change", and tell the kernel nothing. The kernel would hold the CPU at 50 % until the next boot.
  - Cause: the cap is kept in the kernel, across power's lifetimes, and power assumed its own start was the kernel's.
  - Fix: at the start power reads the cap the kernel holds (ENERGY_INFO with KEEP, word CAP_PERCENT through `cap_percent`, so an older kernel's zero reads as none) and starts `cap_told` from it.
  - Proof: by reading. power's loop is not host-tested, and QEMU has no zones to cool.
- **Old programs read 9 words; this kernel writes 10.** ENERGY_INFO copies every word it has to `out`; it has no length argument to stop at. A binary built before this change, with a 9-word buffer, gets one word written past its end.
  - Every program in the image is built with the kernel, so none is affected. A program built elsewhere against the old `abi` and run on this kernel would be.
  - The same is true of every word added to a fixed reply, and this is what "readers going by length" in the agreement accepts. Noted here for whoever packages programs separately.

## Tests

- Kernel host tests (`cargo test --lib --target x86_64-unknown-linux-gnu`): 663 pass, 3 ignored, 0 failed. Two are new:
  - `the_cap_lowers_the_limit_to_a_share_of_the_fastest` (governor): no cap, 99/77/76/31/1 %, a cap never raising a lower `_PPC` limit, no table, and `choose` (balanced and performance) staying under the capped limit.
  - `the_cap_lowers_hwps_maximum` (perf): never capped, a cap lifted (with and without `_PPC`), shares rounded down, never over `_PPC`, never 0, no highest known, and `with_hwp_max` keeping the lowest.
  - Two mutations each fail their test, and were restored: `capped` searching from entry 0 instead of `limit`; `hwp_ceiling` without `.min(ppc)`.
- `cargo check --release` of the kernel for x86_64-unknown-none, aarch64-unknown-none-softfloat and loongarch64-unknown-none-softfloat: 0 errors, 0 warnings. RISC-V was not checked in this fresh tree: its build reads `build/c-riscv64/ctls`, which is not built here. That is the environment, not the code: the same `hwp_highest` stub is in riscv64's file.
- abi: 91 tests pass. devices: 105 pass. `t_states_are_parsed_and_checked` now checks `cap_percent`: `_TPC` 1 gives 50, past the end 100, 0 gives 100, 2 gives 25.
- power, energy, top, sysinfo, shell: x86_64 clippy release, 0 errors; no warning in the new lines (power's two `type_complexity` warnings were there before). power and energy `cargo check --target aarch64-unknown-none`: 0 errors.
- Not booted (no boots tonight). QEMU has no thermal zones and no `_TSS`, so no boot log changes: the kernel logs only on a change, and power tells nothing while the cap stays 100.

## What is still missing

- `sysinfo` showing the word: TheJat-WSL's, after this merges (mail 299).
- The clock-modulation MSR is still not written. A `_TPC` share under the slowest P-state's share gets only the slowest P-state. On a real PC, the slowest P-state is usually well under `_TPC`'s first steps (a share of 87.5 or 75 %).
- AArch64 (CPPC) takes no P-state table yet, so the cap does nothing there. The word is still kept and reported.
- The cap is the same for every CPU. Per-domain caps (`_TSD`, `_PSD`) are a later step.

## The goals

Heat is handled by the operating system, in small steps, before the CPU's own emergency throttling (PROCHOT) has to. The firmware's passive formula and its throttling limit now act as ACPI means them to, not as log lines. The cap is enforced in one place, the kernel's governor and HWP request, through one word that power sets, a program that is not power cannot lift, and anyone can read. It costs nothing while it is 100.

## Testing note

- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu cap` (the governor's and perf's cap tests); `cd devices && cargo test acpi_pstate`.
- Boots: `boot64-test`, `power64-test`, `thermal64-test`, `top64-test`, `aarch64-boot-test`. No new line is expected in any: QEMU has no zones with `_TC1`/`_TC2` and no `_TSS`, so the cap stays 100 and nothing is told or said.
- By hand on a real laptop (K3): under load until a zone passes `_PSV`, the log shows `[power] thermal: ... the passive formula's cap: N%`, then `[power] thermal: the CPU capped at N % (passive cooling)` and `[energy] the CPU's speed capped at N % ...`. `energy` says the cap, and the CPU's MHz drops (`top`). After it cools, `... cap lifted` and the speed comes back.
