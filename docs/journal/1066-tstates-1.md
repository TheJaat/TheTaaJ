# The processors' throttling states read and said: `_TSS`, `_PTC`, `_TPC`, `_TSD`, and the firmware's Notify 0x82 acted on (tstates-1)

*Journal entry #1066 · MaK-WSL/devices, 2026-12-18. On `main` (63ee58680). K243 (temperature) with K157 (CPU frequency): what pss-1 (journals 676, 677) left out - "_TSS not read". TheTaaJ only: devices/src/acpi_pstate.rs, devices/src/acpi_notify.rs, devices/src/odd_tables.rs, user/src/bin/power.rs. No kernel, ABI or IDL change, and none of TheJat-WSL's files.*

## Why

A processor has three ways to go slower when its firmware asks. P-states (`_PSS`, frequency and voltage; pss-1, pss-2) and C-states (`_CST`) are read and handed to the kernel. The third, T-states (throttling: the clock run for only part of the time, Intel's IA32_CLOCK_MODULATION duty cycle), was never read. Its Notify, 0x82 on a processor, was dropped on purpose (acpi_notify's test said "a throttling limit: not read yet").

T-states save little power next to P-states, because the voltage stays. Firmware uses them as the last brake when a thermal zone is too hot and the P-states are already at their slowest: `_TPC` goes up, then Notify 0x82. A machine that ignores it keeps running hot where the firmware asked it to slow down. K243 says "the CPU slowed when hot": this is the half of that which reads what the firmware asks.

## What changed

- **devices/src/acpi_pstate.rs** (ACPI 6.5, 8.4.4), beside `_PSS`'s parser:
  - `parse_ptc`: `_PTC`'s (control, status) registers, the same Generic Register form as `_PCT`'s, with errors in `_PTC`'s own name. `register` became `register_as`, which takes the words for why a register is refused, so `_PCT`'s errors are unchanged.
  - `parse_tss`: one `TState` per package of five integers (percent, power mW, latency us, control, status). Refused, with why, for:
    - no states, or more than `STATES_MAX`;
    - a package that is not five integers (a P-state's six are not taken for one);
    - a share of the clock outside 1-100 percent;
    - a latency over a second (`TSTATE_LATENCY_MAX_US`);
    - a state that is not slower than the one before. `_TPC` counts in that order, so two the same or one rising would make its index mean nothing.
  - `parse_tsd`: `_TSD`, the same form as `_PSD`. Both are now made by one `dependency` function, each with its own words for why it is refused; `_PSD`'s are unchanged.
  - `read_tstates`: None without `_TSS`. `_PTC` may be absent (ACPI: the processor block's P_CNT is then the register, which is said, not read). `_TPC` is 0 when absent, and an error when it is not an integer or its method fails.
  - `read_tsd` and `describe_tstates` (`100% 4000 mW, 50% 2000 mW (5 us); control the CPU's MSRs; _TPC 1: at most 50%`; a `_TPC` past the last state is said as ignored, as `_PPC`'s is).
- **devices/src/acpi_notify.rs**: `THROTTLING_CHANGED` (0x82) and `Processors::tstates`. A processor's 0x82 is now taken; 0x83 and other values are still dropped.
- **user/src/bin/power.rs**: `say_tstates`, called after `say_pstates` at the start and again when a processor's Notify 0x82 comes (`on_notices`). Each set of states is said once, a software-coordinated `_TSD` domain is said, and "N of M processors have no _TSS" only when some do have one.
  - **Nothing is said on a machine with no `_TSS` at all** (QEMU's): T-states are a real PC's, their absence is no news, and no boot test's log changes.

## Bugs

None found in review. One choice made deliberately: `_PTC` missing is not an error (unlike `_PCT` with `_PSS`), because ACPI 6.5, 8.4.4.1 makes it optional, with the processor block's register in its place. Older tables do that.

- **Every Notify 0x82 re-read every processor's T-states and printed them all** (found by an independent review of the pushed branch, 2026-12-18). Evidence: `on_notices` called `say_tstates` at each 0x82, with no rate limit and no check for change - firmware that sends 0x82 often (as some do on every thermal event) would fill the log. Fix: a 0x82 only sets `tstates_due` - now, or a second after the last read (`soonest`, as zones' Notifys); the loop's `look_tstates` reads them when due (its time is in the loop's deadline through `next_zone`), and `say_tstates` prints only when the text differs from what was said last, the Notify's line with it. Proof: by reading (power's loop is not host-tested); the start's first saying is unchanged, so no boot's log changes.


## Tests

- `cd devices && cargo test`: 100 host tests pass (97 before). Mutation: without the "each slower than the one before" rule, two tests fail (acpi_pstate and odd_tables); restored.
  - `t_states_are_parsed_and_checked` (acpi_pstate): states, the three register cases (MSRs, no `_PTC`, I/O), `_TPC` in and past the range.
  - `what_is_not_a_tss_ptc_or_tsd` (acpi_pstate): every refusal, the latency bound at its edge, and `_PSD` keeping its own words.
  - `t_states_with_and_without_what_goes_with_them` (odd_tables): made firmware - a whole processor, `_TSS` alone, `_TPC` a string or a failing method, states rising, a 0 % state, `_PTC` not a package, a failing `_TSS`, `_PTC` without `_TSS`, `_TSD` good, absent and failing.
  - acpi_notify's two tests: 0x82 taken for a known processor; 0x83, and 0x82 for an unknown processor, dropped.
- power: x86_64 clippy release build, 0 errors and the same 21 warnings as before (none in the new lines); `cargo check --target aarch64-unknown-none` 0 errors.
- Not booted.

## What is still missing

- **Applying the limit.** (Done since as a speed cap, not by clock modulation: energy-cap-1, journal NNN-energy-cap-1.) Writing IA32_CLOCK_MODULATION (MSR 0x19A) is the kernel's, and it has no call for it: `ENERGY_INFO`'s THERMAL_SLOW only holds the saver profile, on or off (energies.rs). The next step is a word for ENERGY_INFO, or a table like `PERF_STATES`'s, with the `_TSS` control value for each CPU and `_TPC` as its limit. It is an ABI change, to be announced to TheJat-WSL first. Until then T-states are only read and said.
- `_PTC` absent: the processor block's P_CNT (FADT's DUTY_OFFSET and DUTY_WIDTH) is not read.
- A software-coordinated `_TSD` domain is only said. Applying it needs one request per domain, as `_PSD`'s.
- thermal-notify-1 (unmerged, also on main) changed acpi_notify.rs too (`sort`, by kind). Expect a small merge conflict in `Processors` and the match: both sides are kept, and its `sort` should route a processor's 0x82 to `tstates` as `take` does here.

## The goals

The firmware's last brake gets heard. Reading T-states is the safe half: nothing is written to the CPU until the kernel has a call for it, and a broken table is refused with a reason instead of being half used. It works the same on every PC that has them, and it costs nothing on machines that don't.

## Testing note

- Host: `cd devices && cargo test` (acpi_pstate, acpi_notify, odd_tables).
- Boots: `boot64-test`, `power64-test`, `thermal64-test`, `suspend64-test`, `aarch64-boot-test` (power's start and its Notify path; QEMU has no `_TSS`, so their logs are unchanged - no new line is expected or allowed).
- By hand on a real laptop (K3): the log's `[power] T-states of \_SB_.CPU0: ...` line lists the states and `_TPC`. Under load until a zone passes `_PSV`, see `[power] T-states: the firmware says the throttling limit changed (Notify 0x82)` and the new `_TPC`.
