# Variable-speed fans: the active levels choose a speed (fan-speed-1)

*Journal entry #1068 · MaK-WSL/devices, 2026-12-18. On `energy-cap-1` (31db3eb5d). K243's rest: ACPI 4.0's fan device (ACPI 6.5 section 11.3: `_FIF`, `_FPS`, `_FSL`, `_FST`). TheTaaJ only: devices/src/acpi_thermal.rs, devices/src/odd_tables.rs (tests), user/src/bin/power.rs. No kernel change.*

## Why

thermal-1 (entry 659) switches a fan (PNP0C0B) on at `_ACx` and off under it, through its `_PR0` power resources or `_PS0`/`_PS3`. That is all ACPI 1.0's fan can do. Most laptops since ACPI 4.0 describe a fan that runs at several speeds: `_FPS` lists its performance states, `_FSL` sets one, `_FST` says what it runs at. Driving such a fan only on and off runs it at whatever speed the firmware chose: often the fastest (loud) or the slowest (too little cooling at `_AC0`). The zone's several active levels are meant to be several speeds.

## What changed

- **devices/src/acpi_thermal.rs**
  - `read_fan_speeds(aml, device, host)`: None for a fan without `_FSL` (on and off, exactly as before). Otherwise `_FIF` (revision, fine grain control, step size, low speed notification) and `_FPS` (revision, then per state: control, trip point, speed in RPM, noise, power) are read into `FanSpeeds`. The states are sorted slowest first, since firmware may list them in any order. Some(Err(why)) when something is wrong. The fan is then switched on and off, and the reason is logged:
    - `_FSL` with neither `_FPS` states nor fine grain control;
    - `_FIF` or `_FPS` of a revision other than 0, or `_FPS` without its revision;
    - a package of the wrong size (`_FIF` not exactly 4 integers, an `_FPS` state not exactly 5).
  - `FanSpeeds::level(demand)`: `_FSL`'s argument.
    - **States** (S of them, slowest first): a level on that is the r-th hottest of the n levels listing the fan gets state ⌈(n − r)(S − 1)/n⌉. So `_AC0` gets the fastest state, each cooler level a slower one, and the coolest level the slowest above state 0. With fewer states than levels, several levels share one. No level on: the slowest state.
    - **Fine grain**: 100 × (n − r)/n percent, rounded up to `_FIF`'s step and at most 100. No level on: 0 %.
  - `Policy` gains `variable` (the fans driven by speed, set by the caller before the first step) and `speeds`. For those fans `step` gives `Action::FanSpeed(fan, demand)` instead of `Action::Fan`. The demand is the hottest of the fan's levels that is on, as (rank, how many), or None. It is given once per change, with each level's own hysteresis. Other fans in the same zone are switched as before.
  - `set_fan_level` (`_FSL`), `fan_status` (`_FST`: control and RPM, None for 0xFFFFFFFF, "not known") and `fan_powered` (whether it has `_PR0` or `_PS0`).
- **user/src/bin/power.rs**
  - At a zone's first reading with a temperature, each fan in its `_ALx` lists is read once. A variable fan is said (`[power] fan \_SB_.FAN0: variable speed (0 RPM, 1800 RPM, ...)`) and told to the policy. A fan whose speeds cannot be used is said with the reason and stays on/off.
  - `Action::FanSpeed`: the fan is put in D0 (`set_fan` on) once when a level comes on, `_FSL` is given the level, and `_FST` is read for the speed it really runs at (the `_FPS` state's speed when there is no `_FST`). Then, once per change of level, `[power] fan \_SB_.FAN0: level 2 (3600 RPM) - \_TZ_.TZ00 at 52 °C` (` %` after the level with fine grain control). When no level is on: the slowest level, then off (`set_fan` off) where it can be powered.

## Bugs

All found in my review of the work-in-progress diff, before the first commit.

- **A fan whose slowest state still turns would never stop.** The draft left the fan in D0 below the coolest level, at its slowest `_FPS` state. On firmware whose slowest state is not 0 RPM, the fan kept running where thermal-1's on/off policy stops it: a regression.
  - Fix: after the slowest level, the fan is switched off through `_PR0`/`_PS3` where it has them, as before. It starts as "may be powered", so the first reading below every level switches it off, as an on/off fan's first step does.
  - Proof: by reading. power's loop is not host-tested.
- **The same level said twice.** Two demands can map onto one state (two states over three levels). The draft ran `_FSL` and logged on every change of demand, so the line could repeat the same level.
  - Fix: power keeps the level last set and only gives `_FSL` and logs a level that changes.
- **`_ON` run again at every change of speed.** The draft ran the power resources' `_ON` before each `_FSL`. Fix: only when the fan goes from off to on.
- **Fans never read when the first reading had no temperature.** The fans were read in the "first reading" block, which a zone whose first `_TMP` fails never reaches again. The fans then stayed on/off for good. Fix: a separate `fans_read` flag, set at the first reading with a temperature.
- **Malformed packages were read anyway.** The draft read an `_FPS` with no revision, ignored its value, and accepted packages longer than the revision-0 layout. That would give `_FSL` controls from a layout it does not understand. Fix: revision 0 only (for `_FIF` too), and exact package sizes (4, 5, and 3 for `_FST`). Anything else and the fan is treated as on/off.

## Tests

- `cd devices && cargo test`: 108 pass (105 before). Three tests are new in `odd_tables.rs`, on synthetic AML from the in-crate builder:
  - `variable_speed_fans_by_their_states_and_by_percent`:
    - `_FPS` listed out of order is sorted;
    - 4 states over 3 levels and over 2;
    - fine grain with a step of 5 (35, 70, 100);
    - no `_FSL` gives None;
    - `_FSL` alone, a two-item state, a six-item state, an `_FPS` of revision 1, an `_FPS` with no revision, an `_FIF` of revision 2 and a three-item `_FIF` are each refused with their reason;
    - `_FSL` stores its argument, and `_FST` is read (also with an unknown speed).
  - `the_policy_drives_a_variable_fan_by_its_hottest_level`: three levels; an on/off fan in the same zone still switched; nothing said without a change; `_AC0`'s hysteresis.
  - `four_fan_states_across_three_active_levels`: end to end, warming from 30 to 36 °C and cooling back. The policy's demands go through `level` into `_FSL`, giving the levels 0, 1, 2, 3, 2, 1, 0 (0 to 5400 RPM). Fine grain over three levels: 0, 34, 67, 100.
- `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin power`: 0 errors. No warning in the changed lines (power's two `type_complexity` warnings, at `start` and `acpi_start`, were there before). `cargo clippy --tests` in devices: no warning in either file.
- `cargo check --release --target aarch64-unknown-none --bin power`: 0 errors.
- Not booted (development only).

## What is still missing

- `_FPS`'s trip point field (the `_ACx` a state goes with) is read but not used: the mapping is proportional. Firmware that fills the field in could be followed exactly.
- `_FIF`'s low speed notification is read but not used (no Notify 0x80 handling for fans).
- ~~A fan listed by two zones is driven by each zone's policy separately, the last to change wins. thermal-1's on/off fans have the same limit.~~ Done in fan-shared-1 (1091-fan-shared-1.md): the most demanding zone wins, and shared power resources are counted.
- No speed control without ACPI: the device tree's fans (`pwm-fan`) on ARM, and fans behind an embedded controller that firmware does not describe.

## The goals

A fan as quiet as the temperature allows: each active level a speed, not one loud speed or nothing. Everything is driven from the firmware's own description, through the one AML interpreter, in the power service. A fan the code does not understand falls back to the on/off behaviour already tested, never to a guess.

## Testing note

- Host: `cd devices && cargo test fan` (the three tests above, and thermal-1's).
- Boots: `thermal64-test`, `power64-test`, `boot64-test`. **No new line is expected in any.** QEMU's tables, and `tools/fake-ssdt.py`'s fan, have no `_FSL`, `_FPS` or `_FIF`. `\_SB.FAN0` stays on/off and its lines (`fan \_SB_.FAN0 on (\_SB_.PFAN._ON_)`) are unchanged.
- By hand on a real laptop with an ACPI 4.0 fan (K3): power's log says `[power] fan ...: variable speed (...)` at start. Under load, `level N (... RPM)` steps up as each `_ACx` is passed and back down as it cools. A fan the firmware describes wrongly says `its speeds cannot be used (...) - switched on and off`.
