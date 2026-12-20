# Each device's D-state for the sleep, from _S3D and _S3W (devpower-4)

*Journal entry #1095 · MaK-WSL/devices, 2026-12-19. On `devpower-3` (c758e73d6). K83 with K18: devpower-3's "still missing" `_S3D`/`_S3W` item. TheTaaJ only: devices/src/acpi_power.rs, devices/src/odd_tables.rs (tests), a comment in user/src/bin/power.rs. No kernel change.*

## Why

devpower-3 put every device in D3 before S3: D3hot where it has `_PR3`, D3cold where it does not. The firmware says more than that. ACPI 6.5 7.3 has two objects per sleep state:

- **`_S1D`-`_S4D`**: the highest-powered (shallowest) D-state the device may be in while the machine is in Sx. The OS may choose a lower-power (deeper) state.
- **`_S0W`-`_S4W`**: the deepest D-state from which the device can wake the machine in Sx. For a device armed to wake, the specification's table of results (in `_S1D`'s section) gives:
  - `_SxD` 2, no `_SxW`: D2 exactly. "OSPM cannot assume wake from the S1 system sleeping state is supported in any deeper D-state unless specified by a corresponding `_S1W` object."
  - no `_SxD`, `_SxW` 2: D0, D1 or D2.
  - `_SxD` 2, `_SxW` 3: D2 or D3.
  - neither: OSPM decides.

  And for a device not armed, `_SxD` 2 gives "D2 or D3".

A device that wakes from D2 only, put in D3 as devpower-3 did, may not wake the machine. And a device that does not wake kept its `_PR3` power (D3hot) through the sleep where D3cold was allowed.

## What changed

- **`acpi_power::DState`** (D0, D1, D2, D3hot, D3cold; a deeper state compares greater) and **`Supports`** (D1 with `_PS1` or `_PR1`, D2 with `_PS2` or `_PR2`, D3hot with `_PR3`; D0 and D3cold always, ACPI 6.5 2.3). `Powered` gains `ps1`, `ps2`, `pr1` and `pr2` (a fan's `pr1`/`pr2` empty, like its `pr0`). It now derives `Default`.
- **`target_state(sxd, sxw, armed, supports) -> DState`**: a pure function. The range of allowed states is:
  - Not armed: from `_SxD` (D0 without it) down to D3cold.
  - Armed with `_SxW`: from `_SxD` to `_SxW`. Where `_SxW` is shallower than `_SxD` (the firmware contradicts itself), `_SxD` wins. Its section says "the device must support wake in the D-state returned by this object", and Linux does the same (`acpi_dev_pm_get_state`).
  - Armed with `_SxD` only: exactly `_SxD`'s state. With `_SxD` 0 that is D0. Linux takes 0 as no bound; the specification's text does not, so we don't. Staying in D0 costs only the sleep's power, and the wake works.
  - Armed with neither ("OSPM decides"): D3hot. This is devpower-3's choice for a device that wakes, which keeps `_PR3`'s power.
  - The target is the deepest state in the range that the device supports. If none (an armed device's exact `_SxD` state without its `_PSx` or `_PRx`), it is the nearest deeper state the device supports. Shallower than `_SxD` is never allowed, and D3cold always exists.
  - Values outside the specification's (`_SxD` above 3, `_SxW` above 4; `_SxW`'s 4 is D3cold) count as not given.
- **`to_sleep`** reads `_S<state>D` and `_S<state>W` for each device (only where the object exists), and takes it to its target:
  - D1/D2: `_PR1`/`_PR2` taken, then `_PS1`/`_PS2` if present.
  - D3hot: `_PR3` taken, then `_PS3`.
  - D3cold: `_PS3`.
  - D0: nothing run.

  Then every hold but that state's `_PRx` (and `_PRW`'s resources if armed) is let go, `_OFF` only where nobody else holds it, as before. Every `_PRx` lists everything its state needs, so a device in D2 keeps `_PR2`'s resources and not `_PR0`'s.
- **`to_wake`** lets go, after `_PSW(0)`, of every hold but `_PR0` for each device with resources, so `_PR1`/`_PR2` holds go too.
- **Only S3.** power calls `to_sleep(..., 3, ...)` only. Hibernation is init's image and power-off, not ACPI S4 through `to_sleep`. The functions take the state, so `_S4D`/`_S4W` are read if S4 is ever entered this way.
- Nothing new is logged. A `_PS1`/`_PS2` run is counted in devpower-2's "N device power methods run" line, and a resource switched shows in devpower-3's own line.

## Bugs

- **A device that wakes the machine only from a shallower state was put in D3.** Evidence: by reading devpower-3's `to_sleep` (always `_PS3`) against ACPI 6.5 7.3's `_SxD`/`_SxW` table, and devpower-3's own "still missing". Cause: `_SxD`/`_SxW` were not read. Fix: `target_state` and the steps above. Proof: `a_sleep_state_by_s3d_and_s3w`. DEVD (`_S3D` 2, no `_S3W`, armed) gets `PDR2._ON_`, `_PS2`, then `PD0R._OFF` and records D2. DEVE (`_S3D` 2, `_S3W` 3, `_PR3`) goes to D3hot. DEVF (`_S3W` 2, no D1/D2) stays in D0 with nothing run. After the wake, `_PR0` is back on and `PDR2`/`PE3R`/`PWKR` go off. All three go to D3cold for S4, which none wakes from.
- **A fan's holds were let go by its `_PS3` before a sleep** (devpower-3). Evidence: by reading `to_sleep`. It ran `release_all_but` for every device it put in D3, a fan with `_PS3` too. A fan's path is a holder in the same `PowerHolders`, for the fan policy (`set_fan`). So a fan with `_PR0` and `_PS3` that was on lost its holds, with `_OFF` where nobody else held them. After the wake, fan-shared-2's `restore` no longer put them back, while the fan policy still took the fan to be on. Cause: the release did not leave out devices whose resources are not this module's. Fix: holds are let go only for a device with its own resources (`has_resources`, never true for a fan), in `to_sleep` as `to_wake` already did. Proof: `a_fans_holds_are_not_let_go_by_its_ps3`: only `_PS3`, no `_OFF`, and the fan still holds PFAN.
- **devpower-3 changed on purpose, not a bug:** a device that does not wake and has `_PR3` now goes to D3cold (the deepest allowed), not D3hot. Its `_PR3` resources are not taken before the sleep. `devices_power_resources_shared_with_a_fan_and_each_other_across_a_sleep` was updated: DEVA's `PA3R._ON_` (before the sleep) and `PA3R._OFF` (after the wake) are gone.

## Tests

- `cd devices && cargo test`: 118 pass (115 before). New:
  - `acpi_power::tests::the_d_state_for_a_sleep_by_sxd_and_sxw`: the specification's cases. Not armed, no `_SxD`: D3cold. `_S3D` 2 not armed: the deepest (D3cold). Armed with neither: D3hot, or D3cold without `_PR3`. Armed `_S3D` 2 only: D2. `_S3W` 2: D2, D1 or D0 by what the device has. `_S3D` 2 with `_S3W` 3 or 4. `_SxW` shallower than `_SxD`: `_SxD`. Missing methods: the next deeper state. Values out of range ignored.
  - `acpi_power::tests::a_fans_holds_are_not_let_go_by_its_ps3`.
  - `odd_tables::a_sleep_state_by_s3d_and_s3w`: simulated AML with `_S3D`/`_S3W` as names, `_PR0`/`_PR2`/`_PR3`, and `_PS0`/`_PS2`/`_PS3` storing the D-state.
- `cd devices && cargo clippy --tests`: no warning in the crate.
- `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin power`: 0 errors. power's only warnings are its two old `type_complexity` ones.
- `cargo check --release --target aarch64-unknown-none --bin power`: 0 errors.
- Not booted (development only).

## What is still missing

- `_S0W` (wake from a D-state while the machine runs, runtime power management): not used. Nothing puts devices in low-power states while the machine is awake.
- `_PSC` is not read (devpower-3's item). A device's D-state at the start is taken from its `_PR0` resources.
- `_DSW` (the newer form of `_PSW`) is not run.
- A PCI function's own D-state (devpower-1's PMCSR) is still D3hot whatever the target. A device whose ACPI target is D1/D2 should get the same in its PMCSR, where its capability says it supports D1/D2. That needs the companion match by `_ADR` (devpower-2's item).
- devpower-3's other items: a fan's state before power first drives it, relative names in `_PRx` packages, and a GPE block device's `_PRW`.

## The goals

Each device spends the sleep in the lowest-powered state the firmware allows. A device that must wake the machine is never put deeper than the state it can wake from. Only the resources that state needs stay on, in one count shared with the fans, so no part of power switches power from under another. The specification's table decides, and where the firmware contradicts itself the choice keeps wake working. A machine whose devices have no `_SxD`/`_SxW` and no `_PR3` logs exactly as before, which is every QEMU boot.

## Testing note

- Host: `cd devices && cargo test sleep_by_s` and `cargo test a_fans_holds`.
- Boots: `suspend64-test`, `power64-test`. **No line changes in either, and no new line.** QEMU's x86_64 binary has `_S1D` and `_S3D` among its AML strings (no `_S3W`, `_S4D`, `_PS1`, `_PR1`, `_PR2`). They are on its VGA device (PCI display), which has no `_PS0`/`_PS3`/`_PRW` and so is not listed: still `ACPI: 2 devices with power methods or a wake GPE`. The SSDT of suspend64-test's boot 1 (`--device-power`) has no `_S3D`/`_S3W`/`_PR3`. Its PWR1 is armed for S3 with neither, so it goes to D3cold by its `_PS3` as before. `before the sleep, 2 device power methods run` (`_PSW(1)`, `_PS3`) and `after the wake, 2 device power methods run` are unchanged, and no `devices' power resources switched` line appears.
- By hand on a real laptop (K3): suspend and wake. A device with `_S3D`/`_S3W` (often a USB controller or a network card that wakes) shows its `_PS2` in the method count, and its `_PR2` resources in the switched line if any. The lid, the power button and a wake device still wake the machine.
