# s3-steps-1: a sleep's other firmware steps - `\_TTS`, `\_SI._SST`, and what `\_WAK` answers (K18, K158)

## Why

K18 (suspend to RAM) and K158 (suspend and resume end to end) were taken up again to plan what is left and build the first piece of it. The search showed **S3 is built**, so the plan is short:
- suspend-1 (entry 664): SUSPEND, the waking vector, the kernel's state saved and put back, the clock corrected;
- suspend-2 (entry 665): every CPU, the others parked and restarted;
- suspend-3 (entry 670): services told and held for (`power.watch`, `taaj::power_hold`), the wake's GP fault and lost MSI-X tables fixed, `suspend64-test` passing with 1 and 4 CPUs;
- devpower-1/2 (entries 666-667): the devices' `_PS3`/`_PS0`, `_PRW`/`_PSW` and wake GPEs;
- fs-suspend-1 (entry 683): the file service as a holder.

What power did not do is the firmware side as ACPI (6.5, 7.3, 7.4 and 16.1) and Linux, through ACPICA, do it. power ran `\_PTS(3)` before the sleep and `\_WAK(3)` after, and nothing else:
- **`\_TTS(n)`**, "transition to state", is run first, before any device is put to sleep, and `\_TTS(0)` last, after the devices are back (Linux's `acpi_sleep_tts_switch`). Some laptops' firmware uses it to learn a sleep is coming before `\_PTS`, and saves the EC's or the keyboard light's state there.
- **`\_SI._SST(n)`**, the system status indicator (the power LED's blink), is set as follows (ACPICA's `acpi_enter_sleep_state_prep` and `acpi_hw_legacy_wake`):
  - 3 "sleeping" for S1-S3, or 4 "sleeping with context saved" for S4, as the last thing before the sleep;
  - 2 "waking" first after it;
  - 1 "working" once the machine's events are back.
- **`\_WAK`'s answer** (ACPI 7.4.5) is a package whose first element says a wake was signalled but failed, for want of power (bit 0) or for a thermal condition (bit 1). power ignored it.

## The plan: what of K18/K158 is left, each step with its test

1. **The firmware's steps** (this branch): `\_TTS`, `\_SST` and `\_WAK`'s answer. Tests: host tests here; `suspend64-test` unchanged (QEMU's DSDT has none of them); on the real PC (K3), power's lines show which the firmware has.
2. **The wake's cause said:** PM1's WAK_STS and which GPE fired, read before power re-arms them. This answers "why did it wake" on a laptop that wakes by itself. Test: `suspend64-test`'s RTC wake should say "the RTC" (PM1's RTC_STS); on the real PC, the lid and the button.
3. **Per-CPU MSRs for parked CPUs** (suspend-2's "still missing"): SPEC_CTRL and any other MSR the kernel sets per CPU, saved and written back on the restarted CPUs as PAT is. Test: a self-test reading them back on every CPU after `suspend64-test`'s 4-CPU wake.
4. **The display after S3** (suspend-1's "not done"): the mode set again by the display driver when it is restarted on `WOKE`, not left to the firmware's text mode. Test: gui64 with a suspend step, the screen's text read back after the wake.
5. **The hold's 2 s as a setting** (suspend-3's "still missing"): `power.suspend-wait`, read and watched as the other power settings are. Test: power64 with a holder that takes 3 s and a setting of 5 s.
6. **Wake devices on real hardware** (`_PRW`/`_PSW` with a laptop's own lid, keyboard and USB). Needs the real PC (K3).

Hibernation's resume (S4: the image's kernel not told the devices were reset) is suspend-3's open item and K245's, not this plan's.

## What changed

- **`devices/src/acpi_sleep.rs`**:
  - the steps as data, in ACPICA's order: `starting(n)` = `\_TTS(n)`; `entering(n)` = `\_PTS(n)`, `\_SI._SST(indicator(n))`; `leaving(n)` = `\_SI._SST(2)`, `\_WAK(n)`; `working()` = `\_SI._SST(1)`; `ended()` = `\_TTS(0)`;
  - `run` evaluates each step only if the firmware has it, and a failure does not stop the next;
  - `indicator(state)` maps a state to its `_SST` value;
  - `wake_trouble` reads `\_WAK`'s package, and `is_wak` picks that step out, so `_SST`'s answer is never read as `_WAK`'s.
- **`user/src/bin/power.rs`'s suspend**:
  - `\_TTS(3)` before the devices go to D3;
  - `\_PTS(3)` and the indicator after them, where `\_PTS` alone was;
  - after the wake: "waking" and `\_WAK(3)`, with `\_WAK`'s trouble said; then the GPEs; then "working"; then the devices; then `\_TTS(0)`;
  - the same after a sleep that did not happen.
  - `say_steps` prints one line per group with what ran and what failed, and nothing when the firmware has none of them.
- `\_BFS` (ACPI 1.0-4.0) is left out, as ACPICA left it out when ACPI 5 removed it.
- S5 (switching off) is unchanged: `\_PTS(5)` only, as k13-s5-1 tested.
- No ABI change, no kernel change.

## Bugs

None found in what was there. Found in my own review of this change, before committing:
- **`_SST`'s answer read as `_WAK`'s:** the first wiring looked for `\_WAK`'s trouble in every step's answer from `leaving(3)`, `\_SI._SST(2)`'s included. A firmware whose `_SST` returned a package would have been reported as a failed wake.
  - Fix: `is_wak` picks out the one step, and the host test checks it on both steps.
- **A stale binding:** power's old `let three = [3]` was left unused once both of its uses went. Removed.

## Tests

- devices: `cargo test -q`, all 101 pass. Four are new:
  - `the_steps_are_acpicas_order`;
  - `each_step_runs_with_its_argument_and_a_missing_one_is_passed_over`: a hand-made table with `\_TTS` and `\_SI._SST` (and a decoy `SSTX` at the root), no `\_PTS` or `\_WAK`. Each argument is read back. A firmware with none runs nothing.
  - `a_failing_step_does_not_stop_the_next`;
  - `wak_says_what_went_wrong`: the four status values, a non-package, an empty package, and a hand-made `\_WAK` returning `Package { 2, 0 }`.
- **Mutation:** `leaving`'s two steps swapped fails 3 of the 11 acpi_sleep tests.
- `power` builds with clippy (release), with no errors and no warnings in the changed lines.

## What is still missing

Steps 2-6 of the plan above. Also:
- the steps on a firmware that has them have not been run on a machine, only on host tables;
- `\_TTS` around hibernation (S4) is not added: K245's path through init is not power's suspend.

## The goals

ACPI's sleep done the way the firmware expects, so a laptop's own state (its EC, its LED) survives a suspend. Each step is said in the log, so a real PC's behaviour can be read off it (K3). Nothing is added that a firmware without these methods would notice.

## Testing note

The boots: `suspend64-test` (1 and 4 CPUs; QEMU's DSDT has no `\_TTS`, `\_SI._SST` or `\_PTS`, so power's lines and the kernel's `[acpi] suspend:` lines that the test reads are unchanged), `power64-test` (pc-off's `\_PTS(5)` unchanged) and `boot64-test`. The steps' real effect needs a firmware that has them, on the real PC (K3): power's `suspend: starting: ran \_TTS(3)` and its other lines say which ran.
