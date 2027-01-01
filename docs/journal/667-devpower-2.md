# Devices' ACPI power and wake around S3 (devpower-2: K83 with K18)

*Journal entry #667 · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `devpower-1`. That branch put PCI functions in D3hot through their own register; this one adds what the firmware does for a device, and the devices that can wake the machine. Developed and host-tested by day; the boot test is tonight's.*

## Why

On a laptop some of a device's power is the board's: a power rail or a clock, switched by the firmware's `_PS3`/`_PS0`. A lid or a power button wakes the machine only if its wake GPE (`_PRW`) is enabled before the sleep and the device is told to wake (`_PSW`). Without these, suspend-1's S3 would sleep, but on a real laptop opening the lid might not wake it.

## The design

The new module `devices::acpi_power` (host-tested):

- `devices` finds the present devices that have `_PS0`, `_PS3` or `_PRW`. For each it records its `_ADR`, and from `_PRW` the wake GPE and the deepest sleep state it wakes from. A `_PRW` that names a GPE block device (a package) is not used.
- `wake_gpes(state)` gives the GPEs of the devices that wake from that state or deeper.
- `to_sleep` runs `_PSW(1)` for each device that wakes from the state, then every `_PS3`, the deepest paths first (children before their parents, ACPI 7.3).
- `to_wake` runs every `_PS0`, parents first, then `_PSW(0)`.

`power`'s suspend now runs, in order:

1. `to_sleep(3)`;
2. it enables the wake GPEs;
3. `\_PTS(3)`;
4. SUSPEND;
5. after the wake: `\_WAK(3)`, `Gpes::rearm` (which turns off again the wake GPEs that have no handler), then `to_wake`.

If the sleep did not happen, the same undo runs. At start, power logs how many such devices it found, and the GPEs that wake the machine from S3.

## What changed

- `devices/src/acpi_power.rs` (new, 2 tests);
- `devices/testdata/ssdt-device-power.aml` and its line in the README;
- `tools/fake-ssdt.py --device-power`: a device with `_ADR` 5.0, `_PS0`/`_PS3` recording the state, `_PRW` GPE 0x0E to S3 and `_PSW`, plus a lid with `_PRW` GPE 0x0D to S4;
- `user/src/bin/power.rs`;
- TheKernel: `suspend-test.sh`'s boot 1 gets that SSDT and its checks.

## How I checked it

- devices: 41 tests pass. The new ones check:
  - the devices found;
  - the wake GPEs for S3 and for S4;
  - `_PSW(1)` and `_PS3` before the sleep, with the state the methods record read back;
  - `_PS0` and `_PSW(0)` after;
  - the order, children before parents.
- `make iso64` builds.

## Bugs

None found.

## What is still missing

- Matching each PCI function to its companion by `_ADR` under a bridge. Only the paths are used now, so `_PS3` runs whether or not the kernel's D3hot did.
- ~~`_PR0`/`_PR3` power resources, and D3cold.~~ Done in devpower-3 (NNN-devpower-3).
- `_S3D` (the deepest D-state allowed in S3).
- A GPE block device's `_PRW`.

## Testing note

**Boot tests: for the night:** `make suspend64-test`. Boot 1 now carries the device-power SSDT and checks:
- `[power] ACPI: 2 devices with power methods or a wake GPE; waking from S3 by GPE [d, e]`;
- `before the sleep, 2 device power methods run`;
- `2 of 2 wake GPEs enabled`;
- `after the wake, 2 device power methods run`.
