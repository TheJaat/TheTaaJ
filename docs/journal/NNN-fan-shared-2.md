# A zone gone quiet, and the fans across a suspend (fan-shared-2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-19. On `fan-shared-1` (ac874062f). K243's rest: fan-shared-1's two "still missing" items. TheTaaJ only: devices/src/acpi_thermal.rs, devices/src/acpi_power.rs, devices/src/odd_tables.rs (tests), user/src/bin/power.rs. No kernel change.*

## Why

fan-shared-1 left two loose ends.

- **A zone whose `_TMP` stops answering.** Its last demand stays in the fan's `Demands`, so a zone that went quiet while hot keeps a shared fan on. Nothing said so, and nothing set a rule for it.
- **The fans across a suspend.** devpower-2 (`acpi_power::to_sleep`/`to_wake`) runs every listed device's `_PS3` before S3 and every `_PS0` after it, whatever power had done with the device. Two things went wrong:
  - A fan with `_PS0`/`_PS3` that power had switched off was started by the wake (`_PS0`) while power still counted it off. The fan's policy says only its changes, so the fan stayed on until a zone next crossed a trip.
  - S3 takes the power from every power resource, whatever `PowerHolders` counted. Nothing ran a held resource's `_ON` again, so a fan held on was off after the wake while the count said on. Its next "on" was skipped, too: the fan was on already as far as power knew.

## What changed

- **The rule for a zone with no temperature** (`acpi_thermal::Staleness`, the module's notes). The zone's demand stays as its policy last set it. Failing safe means cooling: a fan the zone held on stays on, at the speed it last asked. Nothing is switched on its account either, since nothing new is known.
  - thermal-1 did the same with one zone (nothing is done without a temperature). Linux's thermal core does too: when a zone's temperature cannot be read, its cooling devices are left as they are.
  - The other way, dropping the zone's demand after a while, would let a sensor that stopped answering in a hot moment switch off the fan cooling it. Switching every fan of a quiet zone full on was not chosen either: a sensor that never answers again would run the fan at full speed for good, with no reading to show it was needed.
  - `Staleness::read(answered)` counts failed reads in a row. At the third (`STALE_READS`) it gives `Stale::Gone` once. At the first answer after that it gives `Stale::Back`. A zone that never answered gives nothing: thermal-1's own line says so already (`its temperature cannot be read (_TMP)`).
- **power** (`look_zones`): each zone's `ZoneWatch` keeps a `Staleness`. The lines are:
  - `[power] thermal: <zone>: no temperature for 3 reads - its fans kept as they were`
  - `[power] thermal: <zone>: its temperature read again - its fans as it asks`

  The brief's wording was `[power] zone X: ...`. I kept the `[power] thermal: <zone>:` form that every other zone line uses, so a grep for a zone finds them all.
- **`PowerHolders::holds(device)` and `PowerHolders::restore(aml, host)`.** After a wake, each resource some device holds is put back on: its `_ON_` runs where `_STA` does not say on (or cannot be read). Only those are put back. A resource nobody holds stays as the wake left it, so a fan that was off is not started. The holders themselves are unchanged: they held the resource before the sleep and still do, so the count stays right.
- **`acpi_power::to_wake(..., kept)`.** Devices in `kept` are left out of the `_PS0`s, because their state is kept elsewhere. `to_sleep` is unchanged: before S3 every `_PS3` still runs, fans' too, since everything goes off anyway.
- **power** (`suspend`, both wake paths: after the wake, and "not asleep after all"):
  - `kept_fans()` names the fans power has driven (`SharedFan::driven()` is Some). A fan not driven yet is in the firmware's state, as at the start, and devpower-2 wakes it as before.
  - After `to_wake`, `fans_after_wake()` runs `PowerHolders::restore`. A fan on without `_PR0` gets its `_PS0` again. A variable fan on gets its `_FSL` level again, since its controller lost it with the power.
  - It says one line, only if anything ran: `[power] suspend: after the wake, the fans as they were: \_SB_.PFAN._ON_, ...`.

## Bugs

- **A fan off before a suspend was started by the wake.** Evidence: by reading `acpi_power::to_wake`, which ran `_PS0` on every device with one, fans included, and power's `suspend`, which called it with nothing about the fans. Cause: devpower-2 and thermal-1 each drove the device and neither knew of the other. Fix: `to_wake`'s `kept`, filled with the fans power drives. Proof: `a_wake_puts_back_exactly_the_resources_fans_hold`. FAN3 (`_PS0`/`_PS3`, no resources), switched off by power, is still in D3 after `to_wake` with it kept. The same call without `kept`, as devpower-2 did, runs `FAN3._PS0`.
- **A fan's power resource stayed off after a wake while the count said on.** Evidence: by reading. Nothing ran `_ON` after `\_WAK`, and `PowerHolders` still held the resource, so `set_fan(on)` would say `on already`. Cause: the count was taken to be the hardware's state across S3. Fix: `PowerHolders::restore`. Proof: in the same test, FAN0 and FAN1 share PFAN and are both on, and FAN2 (alone on PFN2) is off. After both resources go off (S3), `restore` runs `PFAN._ON_` once, for both fans, and leaves PFN2 off. A second `restore` runs nothing. FAN0 switched off afterwards gives `PFAN kept on, for \_SB_.FAN1`, so the count is as it was.
- **A zone gone quiet was not said** (not a wrong action: the item's rule). Fix: `Staleness`. Proof: `a_zone_without_a_temperature_keeps_its_fans_and_is_said_once`. A zone that never answered gives nothing. One failure between answers gives nothing. The third failure in a row is said once, and so is the next answer. Meanwhile `Demands` keeps zone A's "on" over cool zone B, with A named.

## Tests

- `cd devices && cargo test`: 114 pass (112 before). Two new in `odd_tables.rs`:
  - `a_wake_puts_back_exactly_the_resources_fans_hold`: simulated AML power resources whose `_ON_`/`_OFF` set their `_STA`, as fan-shared-1's test has, and a fan with `_PS0`/`_PS3` that record its D-state.
  - `a_zone_without_a_temperature_keeps_its_fans_and_is_said_once`.
  - devpower-2's `the_devices_their_wake_gpes_and_a_sleep_and_wake` passes with `to_wake`'s new argument empty: the same methods are run.
- `cd devices && cargo clippy --tests`: no warning in the changed files.
- `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin power`: 0 errors. The only warnings in power are its two old `type_complexity` ones, at `start` and `acpi_start`, both there before.
- `cargo check --release --target aarch64-unknown-none --bin power`: 0 errors.
- Not booted (development only).

## What is still missing

- A device other than a fan that shares a power resource with a fan is not counted. devpower-2 runs devices' `_PS0`/`_PS3` and never their `_PRx` resources, so no device besides the fans switches a resource today. When devices' `_PR0`/`_PR3` are switched (D3cold), they should go through `PowerHolders` as well.
- A zone that never answers again keeps its last demand for good. It is said, but nothing more is done (above: chosen).
- `_FPS`'s trip point field is still not used (fan-speed-1's item).

## The goals

Cooling that does not depend on luck. A sensor that goes quiet does not switch off the fan that was cooling it, and the log says it went quiet. A suspend does not change which fans run: after the wake each fan is as power left it, its shared power resources as the count says. A fan that was off stays off. A machine whose zones always answer and whose fans keep their resources across the sleep (every QEMU boot) logs exactly as before.

## Testing note

- Host: `cd devices && cargo test a_wake` and `cargo test a_zone_without`.
- Boots: `thermal64-test`, `power64-test`, `suspend64-test`. **No line changes in any.** QEMU's `_TMP` always answers, or, in thermal64-test's boot with a missing EC, never does, so no stale line appears. `tools/fake-ssdt.py`'s `\_SB.FAN0` has no `_PS0`/`_PS3`, so devpower-2's list and its count of methods are unchanged. `\_SB.PFAN` keeps its `_STA` in AML (`FONN`) across the sleep, so `restore` runs nothing and no `the fans as they were` line is said.
- By hand on a real laptop (K3): with the fan running under load, suspend and wake. The fan runs again after the wake, and power's log says `after the wake, the fans as they were: ..._ON_`. With the fan off, it stays off after the wake. A zone whose sensor fails (an EC that stops answering) says `no temperature for 3 reads - its fans kept as they were` once.
