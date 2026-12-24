# sysinfo-temp-1 (M7, K243): the temperatures in `sysinfo`, and K243's stale row corrected

*Journal entry · TheJat-WSL, 2026-12-23. On battery-trip-1 (1d7602556); TheKernel sysinfo-temp-1 on battery-trip-1's (317b70e). K243 (temperature): "the temperatures in K227's `sysinfo`", the one part of the row that was TheJat-WSL's. TheTaaJ: devices/src/power.rs (`temperature_line`), user/src/bin/sysinfo.rs, docs/items/era-27.md (K243's row). TheKernel: kernel64/scripts/sysinfo-test.sh. No kernel or ABI change; no .service or .manifest change (sysinfo already uses `system`).*

## Why

`sysinfo` says what the machine is: CPU, memory, power profile, disks. It never said how hot the CPU was, and K243 asks for that. The audit also found K243's row stale. It listed "the CPU's own sensors (x86's thermal MSRs)" as left, but power-1 (journal 654, TheKernel 4530fe4, merged) built them long ago:
- `kernel64::thermal` with Intel's digital thermal sensors, TjMax, and the log's warnings;
- THERMAL_INFO (call 72);
- the `temp` program.

Nothing new had to be read. `sysinfo` only had to show what the kernel already says.

## What changed

- **devices `power::temperature_line`** (host-tested): THERMAL_INFO's header and readings as one line. It gives:
  - the package's reading, if there is one (no package sensor before Sandy Bridge);
  - the hottest core and which CPU it is: the first of the hottest, so the line is stable;
  - TjMax, where the CPU starts slowing itself;
  - `no core read yet` before the first second's reading;
  - with no sensor, why: `no CPU sensor this system can read (an emulator's CPU, AMD's, or AArch64's)`, the same words as `temp`.
- **sysinfo**: a `Temperature` line after `Power`, for example `Temperature    package 54 °C, hottest core 56 °C (CPU 1 of 4); TjMax 100 °C`. Like the Power line, it is left out if the call fails.
- **sysinfo-test.sh**: the line is checked on both CPUs. In QEMU it is the no-sensor line, on x86 and on AArch64.
- **K243's row**: corrected. The sensors are power-1's and merged, `sysinfo` is this branch's, and what is really left is listed.

## Bugs

- None found in power-1's code. The row's "Left: the CPU's own sensors" was stale documentation, and it is now corrected with the journal and commit it should have named.

## Tests

- devices: `the_temperature_line`, covering:
  - no sensor;
  - the package and four cores, two of them tied for hottest (the first is named) and one unread;
  - no package sensor;
  - no core read yet.
  - devices: 162 tests pass.
- Mutants: three, all caught:
  - `c > h` made `c >= h`: the tie now names CPU 3;
  - `header[2] != 0` made `true`: a "package 0 °C" appears;
  - the `c != 0` filter removed: with no core read, CPU 0 is named at 0 °C.
- sysinfo: `cargo check --release` for x86_64-unknown-none and aarch64-unknown-none, 0 warnings; clippy reports nothing in it.
- sysinfo-test.sh: `sh -n`; the pattern checked against the line the code prints.
- Not booted.

## What is still missing

- **The ACPI thermal zones' temperatures in `sysinfo`.** The power service reads them, but nothing can ask it for them. The power protocol has `Battery`/`Batteries`, passed on by init for the shell's `battery`, but nothing for zones. That needs a new request pair in idl/power.idl and init's relay: a protocol change, to agree on first.
- AMD's sensors (SMN registers), and AArch64's (the device tree's thermal zones).

## Testing note

Not booted.

- Host: `cd devices && cargo test power::`.
- Boots: `sysinfo64-test` and its AArch64 and UEFI forms. Each must show `Temperature    no CPU sensor this system can read (an emulator's CPU, AMD's, or AArch64's)`, after the `Power` line, and its other lines unchanged.
- By hand, on a real Intel PC (K3): `sysinfo` shows `Temperature    package NN °C, hottest core NN °C (CPU n of m); TjMax 1275 °C`. The numbers should match `temp`'s, give or take a second's change. Under load the hottest core climbs, and the CPU named can change.
