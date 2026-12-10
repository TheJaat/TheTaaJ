# The battery and the AC adapter (battery-1: K17, K246)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C's wave 5. Stacked on `thermal-1`. The power service now reads ACPI batteries (`_BIF`/`_BIX`, `_BST`) and AC adapters (`_PSR`) through the AML interpreter, logs their state, and tells the kernel the power source. `profile auto`, which until now was always balanced, holds the saver on battery.*

## Why

K17 (the battery) and K246 (power profiles) left `profile auto` without its reason to exist: no battery was read, so auto was always balanced. A laptop needs:
- the battery's charge and state, for the user;
- whether it runs on mains or on the battery, so the system can save power on its own.

Both are ACPI objects. thermal-1 gave `power` the firmware's AML.

## The design

- **`devices::acpi_battery`** (host-tested):
  - `batteries` and `adapters` find the devices by `_HID`: PNP0C0A for a battery, ACPI0003 for an adapter.
  - `read` reads one battery:
    - `_STA` bit 4: is it in its bay;
    - `_BIX` if there is one (ACPI 4.0+), else `_BIF`: the design capacity, the last full capacity and the model. Capacities in mAh are turned into mWh with the design voltage;
    - `_BST`: the state bits (discharging, charging, critical), the rate and the remaining capacity.
  - `online` reads `_PSR`.
  - `on_battery` decides the source:
    - mains if an adapter says so, or a battery charges;
    - the battery if an adapter says it is unplugged, or a battery discharges;
    - unknown otherwise (a desktop, a VM), when the kernel is told nothing.
- **`power`** reads them with the thermal zones, every 2 s (`Firmware::look_at_batteries`):
  - it logs a battery when its state changes, its percent by steps of 5, so a draining battery does not write a line every 2 s;
  - it logs each adapter once;
  - when the source changes, it tells the kernel `SOURCE_BATTERY` or `SOURCE_MAINS` (ENERGY_INFO, through the `system` handle thermal-1 granted).
- **The kernel** (`energy::effective`, from thermal-1) then holds the saver under `auto` on battery. The shell's `profile` gives the reason (`auto: on battery`, `auto: on mains`, or `auto: no AC adapter or battery found, so balanced`). Choosing a profile by name leaves auto.

## Testing without a battery

QEMU has no battery. As for thermal-1, `tools/fake-ssdt.py` makes one:
- `--battery STATE,REMAINING,FULL,RATE` gives a `\_SB.BAT0` with `_BIF` (model `FAKE1`, design 50000 mWh) and `_BST`;
- `--ac 0|1` gives a `\_SB.ADP0` with `_PSR`.

It is used in two places:
- **host tests,** on `devices/testdata/ssdt-battery-{discharging,charging}.aml` (3 tests);
- **`thermal64-test`'s new boot 3,** with `-acpitable`: a battery at 30000 of 45000 mWh, discharging at 10000 mW, with the adapter unplugged. Expected:
  - `power` finds 1 battery and 1 adapter and reads both;
  - it tells the kernel the source is the battery;
  - `profile auto` answers `saver (auto: on battery)`;
  - `profile balanced` leaves auto.

The battery boot is part of `thermal64-test`, not a test of its own: it is one more short boot with the same machinery, and a target of its own would be more plumbing in the shared Makefile for nothing.

## What changed

- `devices/src/acpi_battery.rs` (new), `devices/src/lib.rs`, `devices/testdata/` (the two battery SSDTs, and the README's commands).
- `user/src/bin/power.rs`: `Firmware`'s batteries, adapters and source; `look_at_batteries`; `watching`; the summary line counts batteries and adapters.
- TheKernel's `scripts/thermal-test.sh`: boot 3, and boot 1's summary pattern.

## How I checked it

- **Host tests:** `devices`' `acpi_battery` 3 and `acpi_thermal` 4 passed.
- **`thermal64-test`, under the lock (KVM): passed on the first run,** with boots 1 and 2 as in thermal-1. Boot 3:
  ```text
  [power] ACPI: SSDT loaded (176 bytes)
  [power] ACPI: the firmware's AML loaded (375 names); 0 thermal zones, 1 batteries, 1 AC adapters
  [power] battery \_SB_.BAT0: FAKE1 at 66%, 30000 of 45000 mWh (design 50000), discharging at 10000 mW
  [power] AC adapter \_SB_.ADP0: unplugged
  [power] the power source: the battery - told to the kernel
  profile: saver (auto: on battery) - the CPU kept slow, the screen off after 2 minutes; ...
  profile: balanced - the CPU's own choice, the screen off after 10 minutes; ...
  ```
- **`power64-test`** (the power service changed): passed. `devices` host tests: 15 passed.

## Bugs

None found in this step.

## Testing note

`thermal64-test` has a third boot (about 30 s more), on a fake battery.

## What is still missing

- **Real batteries usually compute `_BST` from the embedded controller,** as real thermal zones do. `power`'s AML host gives no ports or memory yet, so on such a laptop the battery is found but not read. The EC driver is the next step for both.
- **Notify(BAT0, 0x80/0x81) and Notify(ADP0, 0x80)** (the SCI) are not handled: the battery is polled every 2 s, so a plug or unplug is seen within 2 s.
- **No user-facing battery command** (`battery`, or a line in `sysinfo` or `energy`) yet: the state is in power's log. It needs a request on `power`'s protocol (TheJat-WSL's `protocols/src`), so I will ask in the mailbox first.
- **A critically low battery** (`_BST` bit 2, or under `_BIF`'s low warning) should hibernate or switch off. That is not done yet; `hibernate` (power-4/5) is there for it.
