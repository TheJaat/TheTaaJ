# A fan two zones list runs as the hotter asks (fan-shared-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-19. On `fan-speed-1` (fda80a369). K243's rest: fan-speed-1's "still missing" item, a fan listed by two zones. TheTaaJ only: devices/src/acpi_thermal.rs, devices/src/odd_tables.rs (tests), user/src/bin/power.rs. No kernel change.*

## Why

A thermal zone lists the fans that cool it in its `_ALx` packages. Laptops often list the same fan in two zones (the CPU's and the chassis', or the CPU's and the GPU's). Until now each zone's policy drove the fan by itself (thermal-1, fan-speed-1):

- zone A at 70 °C wants the fan on (or fast); zone B at 35 °C wants it off;
- each look reads A, which switches the fan on, then B, which switches it off;
- B's policy only speaks on a change, so in practice the fan ends as the last zone that changed said: a hot zone's fan can be switched off by a cool one and stay off, or flap whenever either zone crosses a trip.

The same flaw sat one level down. A fan is switched through its `_PR0` power resources. ACPI shares power resources between devices: one is on while any device that needs it is on. Two fans naming the same resource (`PFAN`) fought: switching one off ran `PFAN._OFF` and stopped the other.

## What changed

- **devices/src/acpi_thermal.rs**
  - `Demands`: what each zone wants of one fan: None off, Some(speed) on (0 for an on/off fan, `FanSpeeds::speed` for a variable one), with the zone's temperature when it said so. `result(current)` gives the highest (None below any Some) and the zone that set it. The zone just read is named when it is among those at the highest, so a fan with one zone always names that zone, as before.
  - `FanSpeeds::speed(demand)` and `FanSpeeds::control(speed)`: `level` split in two, so that two zones with different numbers of levels can be compared. The speed is the percent (fine grain) or the index of the `_FPS` state, slowest 0, so a higher one is never slower. Comparing `_FSL`'s controls would be wrong: firmware's controls need not grow with the speed (`one_zone_alone_is_driven_as_before` checks states whose controls are 5, 7, 6, 9 slowest first). `level(d)` is `control(speed(d))`, the same values as before (a host test checks every demand).
  - `PowerHolders`: which fans hold each power resource on. `set_fan` takes it. On: `_ON` runs unless another fan holds the resource (then `PFAN on already, for \_SB_.FAN1`). Off: `_OFF` runs only when no other fan holds it (else `PFAN kept on, for \_SB_.FAN1`). A fan switched off that never held it still runs `_OFF` when nobody holds it: the first reading's "off", as thermal-1 did.
  - The module's notes say how shared fans and resources are driven.
- **user/src/bin/power.rs**
  - The fans are kept once, in `Firmware::fans` (`SharedFan`: ACPI path, `Demands`, the on/off fan's last applied want, its `SpeedFan` if variable), not per zone. A fan a second zone lists is not read or said again; that zone's policy is only told it is variable.
  - `look_zones` runs in two passes. First every zone due is read and stepped, and each `Action::Fan`/`Action::FanSpeed` is told to the fan's `Demands`. Then each zone's actions are done in its own order (critical, passive, fans, then the passive formula), and a fan action calls `drive_fan`.
  - `drive_fan(device, zone)`: the fan's result across all zones. An on/off fan is switched only when the result changes. A variable fan gets the `_FSL` level of the fastest speed asked (D0 first, off below every zone's coolest level, as fan-speed-1 did). The line names the zone that set the result and its temperature.
  - So a fan is switched at most once per look. Zone A cooling below its trip as zone B passes its own, in the same look, leaves the fan on throughout, not off then on.
  - With one zone per fan every line is the one said before, in the same order: the zone's first lines, its fans' lines, then its actions.

## Bugs

- **A fan two zones list was driven by each in turn** (the item itself, fan-speed-1's "still missing"). Evidence: by reading `Policy::step` and `look_zones`. Each zone kept its own `fans`/`speeds` memory and power applied each zone's actions at once, so the zone that changed last set the fan. Cause: the policy is per zone, by design (each zone's hysteresis), but nothing put the zones together. Fix: `Demands`, the maximum over the zones. Proof: `a_fan_two_zones_list_runs_as_the_hotter_asks` (hot A with cool B: on and A named; the same look again: no change; A in its hysteresis still holds it; A cooling as B heats in one look: on throughout) and `a_variable_fan_two_zones_list_runs_at_the_fastest_asked`.
- **A power resource two fans share was switched off under the one still on.** Evidence: `set_fan` ran each `_PR0` resource's `_OFF` whatever else used it. Cause: no count of a resource's users. Fix: `PowerHolders`. Proof: `a_power_resource_two_fans_share_stays_on_while_either_needs_it`, on AML whose `PFAN._ON_`/`_OFF` set its `_STA`: FAN0 off while FAN1 is on leaves `_STA` 1, and only the last one off runs `_OFF`.

## Tests

- `cd devices && cargo test`: 112 pass (108 before). Four new in `odd_tables.rs`:
  - `a_fan_two_zones_list_runs_as_the_hotter_asks`: two zones' policies and one `Demands`, look by look (above). Each zone's hysteresis is kept.
  - `a_variable_fan_two_zones_list_runs_at_the_fastest_asked`: zone A with one level, zone B with three, over four `_FPS` states: B's coolest level gives state 1, A's only level state 3 (A named even when B is read after), a tie names the zone just read, A off leaves B's middle level, both off gives None (the slowest, then off).
  - `one_zone_alone_is_driven_as_before`: one zone, two levels, the policy's every change goes through `Demands` unchanged with the zone named; and `level(d) == control(speed(d))` for every demand over three kinds of fan.
  - `a_power_resource_two_fans_share_stays_on_while_either_needs_it`: above.
  - thermal-1's and fan-speed-1's tests pass unchanged (only `set_fan`'s new argument added).
- `cd devices && cargo clippy --tests`: no warning in either changed file.
- `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin power`: 0 errors, no warning in the changed lines (power's two `type_complexity` warnings, at `start` and `acpi_start`, were there before).
- `cargo check --release --target aarch64-unknown-none --bin power`: 0 errors.
- Not booted (development only).

## What is still missing

- A zone whose `_TMP` stops answering keeps its last demand, so it can hold a shared fan on. That is what thermal-1 did with one zone (nothing is done without a temperature); a zone that never answers again could be dropped after a while.
- devpower-2's devices (`acpi_power::Powered`) switch power resources around a suspend by themselves, not through `PowerHolders`. A fan's resource shared with such a device is not counted across the two.
- `_FPS`'s trip point field is still not used (fan-speed-1's item).

## The goals

Cooling that never fights itself: a fan runs as fast as the hottest zone that needs it asks, and stops only when none does. Each zone keeps its own trips and hysteresis, as the firmware describes them, and the system adds the one rule the firmware leaves to it. A machine with one zone per fan behaves, and logs, exactly as before.

## Testing note

- Host: `cd devices && cargo test fan` and `cargo test power_resource`.
- Boots: `thermal64-test`, `power64-test`. **No line changes in either.** QEMU's tables and `tools/fake-ssdt.py`'s `\_SB.FAN0` have one zone per fan and one fan per power resource, so the fan's lines (`fan \_SB_.FAN0 on (\_SB_.PFAN._ON_)`, `... off (\_SB_.PFAN._OFF)`) are byte for byte the same, in the same order.
- By hand on a real laptop with a fan in two zones' `_ALx` (K3): under load on the CPU only, the fan line names the CPU's zone and the fan stays on while the other zone is cool. It goes off only when both are below their trips.
