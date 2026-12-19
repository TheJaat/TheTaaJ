# Devices' power resources across a sleep: D3hot and D3cold (devpower-3)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-19. On `fan-shared-2` (101a90293). K83 with K18: devpower-2's "still missing" `_PR0`/`_PR3` item, and fan-shared-2's (devices counted in `PowerHolders`). TheTaaJ only: devices/src/acpi_power.rs, devices/src/acpi_thermal.rs, devices/src/odd_tables.rs (tests), user/src/bin/power.rs. No kernel change.*

## Why

devpower-2 runs each listed device's `_PS3` before S3 and its `_PS0` after. It never switched a device's power resources. ACPI 6.5 (2.3 "Device Power States", 7.2 "Declaring a Power Resource Object", 7.3 "Device Power Management Objects") says what a device's D-states need:

- **D0** needs the resources its `_PR0` lists on.
- **D3hot** needs its `_PR3` resources on. A device without `_PR3` goes to **D3cold**: it needs none, and the power can be taken from it.
- A device **armed to wake** the machine also needs the resources its `_PRW` lists after the GPE and the sleep state (7.3.13). They go on before the device is told to wake.
- A power resource is shared. It goes off only when no device that references it still needs it.

Without this a laptop's device kept its rail on through a sleep wherever the firmware's `_PS3` did not switch it itself. And fan-shared-2's count (`PowerHolders`) knew only the fans: a device sharing a resource with a fan could have it switched off by the fan policy under its feet.

## What changed

- **`acpi_power::Powered`** gains `pr0`, `pr3` and `wake_power` (`_PRW`'s elements after the first two). `devices` now lists a present device that has power resources even without `_PS0`/`_PS3`/`_PRW`.
  - A fan (an ACPI fan, `PNP0C0B`, or a device any thermal zone lists in an `_ALx`) is listed as before, only for its methods and `_PRW`. Its resources are left out: power's fan policy switches them (`acpi_thermal::set_fan`), in the same count. So tools/fake-ssdt.py's `\_SB.FAN0` (a `_PR0`, no methods) is still not listed, and the line `ACPI: N devices with power methods or a wake GPE` keeps its count in every boot.
- **`acpi_thermal::PowerHolders`** is the one count for every holder, by ACPI path: the fans (fan-shared-1) and now any device. It was keyed by name already; two methods are new:
  - `held_by(holder)`: the resources a holder holds.
  - `release(resource, holder)`: true when the holder held it and nobody does now, so `_OFF` is due. Unlike a fan's "off" (`other_holder`), a holder that never held a resource turns nothing off.
- **`acpi_power::hold_at_start`**: at power's start, each device whose `_PR0` resources are all on (`_STA`) is in D0 and holds them. Nothing is switched. A device not in D0 holds nothing, and the wake brings it to D0, as devpower-2's `_PS0` already did.
- **`to_sleep(..., holders)`**, in the specification's order:
  1. Each device armed for the state (`_PRW`'s deepest state at least it) takes its `_PRW` resources (`_ON` where `_STA` says off), then `_PSW(1)`.
  2. Then, the deepest paths first (children before parents, as before), each device: its `_PR3` resources taken (D3hot), its `_PS3`, then every other resource it holds let go. An `_OFF` runs only where no other device or fan holds the resource. What it keeps: `_PR3`, and `_PRW`'s resources if armed. With neither it keeps nothing (D3cold).
- **`to_wake(..., kept, holders)`**: parents first, each device takes its `_PR0` resources again (`_ON` where `_STA` says off: S3 took the power from all of them, whatever the count said) and then runs its `_PS0` (unless it is in `kept`, fan-shared-2's fans). Then `_PSW(0)`. Then each device lets go of what it held for the sleep and does not need in D0 (its `_PR3` and `_PRW` resources), `_OFF` only where nobody else holds them.
  - A resource fails to go on: not held, its error in the list.
- **power**: `hold_at_start` after `devices`, into `power_holders` (the fans' count). `to_sleep`/`to_wake` get `power_holders` on all three paths (before the sleep, "not asleep after all", after the wake). `say_done` keeps devpower-2's line counting only the device methods, and says the resources apart, only if any was switched:
  - `[power] suspend: before the sleep, devices' power resources switched: \_SB_.PA3R._ON_, \_SB_.PBR_._OFF`
  - `[power] suspend: after the wake, devices' power resources switched: ...` (and `not asleep after all, ...`). A failed one says `<path>.<method> failed (<error>)`.
- fan-shared-2's `restore` runs after `to_wake`, as before. The devices have taken their own holds back by then, so it puts back only what the fans hold.

## Bugs

- **A device's power resources were never switched around a sleep.** Evidence: by reading `acpi_power::to_sleep`/`to_wake` (only `_PSW`, `_PS3`, `_PS0`) and devpower-2's own "still missing". Cause: devpower-2 left power resources for later. Fix: the steps above. Proof: `devices_power_resources_shared_with_a_fan_and_each_other_across_a_sleep`. Before the sleep it records, in order, `PWKR._ON_`, `DEVB._PSW(1)`, `PA3R._ON_`, `DEVA._PS3`, `DEVB._PS3`, `PBR_._OFF`. After the wake: `PSHR._ON_`, `DEVA._PS0`, `PBR_._ON_`, `DEVB._PS0`, `DEVB._PSW(0)`, `PA3R._OFF`, `PWKR._OFF`, with every resource's `_STA` back as at the start.
- **A fan switched off could take a power resource from a device** (fan-shared-2's "still missing"). Evidence: by reading `set_fan`, which counted only fans, so a fan that was the only counted holder ran `_OFF` on a resource a device needed. Cause: devices were not holders. Fix: `hold_at_start` and the holds above, in the same `PowerHolders`. Proof: in the same test, FAN0 on says `\_SB_.PSHR on already, for \_SB_.DEVA`, and off says `\_SB_.PSHR kept on, for \_SB_.DEVA`. With the fan on, the sleep keeps PSHR for it. With the fan off, PSHR goes off with its last device (DEVB, after DEVA).

## Tests

- `cd devices && cargo test`: 115 pass (114 before). New in `odd_tables.rs`: `devices_power_resources_shared_with_a_fan_and_each_other_across_a_sleep`. Simulated AML: power resources whose `_ON_`/`_OFF` set their `_STA` (fan-shared-1's stand-ins), and:
  - DEVA: `_PR0` PSHR, `_PR3` PA3R (D3hot), `_PS0`/`_PS3` recording the D-state;
  - DEVB: `_PR0` PSHR and PBR_, no `_PR3` (D3cold), `_PRW` GPE 0x0E to S3 with PWKR, `_PSW`;
  - DEVB.DEVC: only `_PR0` PBR_ (a device with resources and no methods);
  - FAN0: an ACPI fan with `_PR0` PSHR, not listed.

  It checks what is found and held at the start (nothing switched), the order of every method and resource switch as recorded in `Done` (the evaluation order), the resources' `_STA` and the devices' D-state and wake state after each step, the wake device keeping PWKR through S3, and a sleep to S4 that DEVB does not wake from: PWKR not taken, DEVB keeps nothing.
- `a_wake_puts_back_exactly_the_resources_fans_hold` (fan-shared-2): its fans now carry `_HID PNP0C0B` (real fans do, and `devices` now lists a device that has only `_PR0`). It passes with `holders` given to `to_sleep`/`to_wake`. devpower-2's tests pass with an empty count: the same methods run.
- `cd devices && cargo clippy --tests`: no warning in the changed files.
- `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin power`: 0 errors. The only warnings in power are its two old `type_complexity` ones (`start`, `acpi_start`).
- `cargo check --release --target aarch64-unknown-none --bin power`: 0 errors.
- Not booted (development only).

## What is still missing

- `_S3D`/`_S3W` (the deepest D-state allowed in S3, and the deepest from which the device can wake): still not read. Every device goes to D3 as before. A device whose `_S3D` says D2 should stay there, with its `_PR2` resources. Its `_PR1`/`_PR2` holds are let go before the sleep with the rest, but no device is ever put in D1/D2, so none holds them today.
- `_PSC` is not read. A device is taken to be in D0 at the start when its `_PR0` resources are all on.
- `_DSW` (the newer form of `_PSW`) is not run.
- A fan power has not driven yet is in the firmware's state and holds nothing. A device sharing its resource can turn it off before a sleep (S3 takes it anyway). After the wake the fan is as devpower-2 leaves it.
- Names in `_PR0`/`_PR3`/`_PRW` packages are used as the interpreter gives them, as `set_fan` does. A relative name not resolved to a path would not be found.
- devpower-2's: matching each PCI function to its companion by `_ADR`, and a GPE block device's `_PRW`.

## The goals

A device is in the D-state the specification asks for across a sleep, with only the power it needs: D3hot where the firmware gives `_PR3`, D3cold where it does not, and the rail of a device that must wake the machine kept on. A power resource two devices or a device and a fan share goes off only when the last of them lets go, in one count, so no part of power switches power from under another. Methods and switches run in the specification's order. A machine whose devices have no power resources (every QEMU boot) logs exactly as before.

## Testing note

- Host: `cd devices && cargo test devices_power_resources` and `cargo test a_wake`.
- Boots: `suspend64-test`, `power64-test`. **No line changes in either, and no new line.** QEMU's own tables have no `_PR0`, `_PR3` or `_PRW` (none of those names is in its binary's AML strings). The SSDT of suspend64-test's boot 1 (`--device-power`: PWR1 with `_PS0`/`_PS3`/`_PRW`/`_PSW`, LID1 with `_PRW`) has no power resources and no `_PRW` resource elements, so `ACPI: 2 devices with power methods or a wake GPE; waking from S3 by GPE [d, e]`, `before the sleep, 2 device power methods run`, `2 of 2 wake GPEs enabled` and `after the wake, 2 device power methods run` are unchanged, and no `devices' power resources switched` line appears. tools/fake-ssdt.py's `\_SB.FAN0` (power64-test, thermal64-test) is an ACPI fan: its `_PR0` stays the fan policy's, and it is not listed.
- By hand on a real laptop (K3): suspend and wake. Where a device has `_PR3` or a `_PRW` resource, power says `before the sleep, devices' power resources switched: ...` and the reverse after the wake. The lid and the power button still wake the machine.
