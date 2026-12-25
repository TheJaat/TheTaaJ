# m7-power-1 (M7: K17, K157, K243, K246, K247, K83): power and thermal, lane A

*Journal entry · TheJat-WSL, 2026-12-25. On main 831046758 (night-r5-1); TheKernel on main e5ffca9. Agreed with MaK-WSL in mail 552 (lane A: all six items). One entry, a section per item, committed item by item.*

## Before starting (no rework)

- **Rows read in full** (`git grep -n -E '^\| ?KNNN \|' -- docs/items/`): K17 in mak-wsl.md, K157/K243/K246/K247 in era-27.md, K83 in era-15.md. The rows lag the code: night-r5-1 (main 831046758) merged tstates-apply-1 (1273), battery-trip-1 (1274), sysinfo-temp-1 (1275), device-idle-init-1 (1276), and top-idle-1 (1241) and k246-init-1/k246-kept-1 (1229, 1237) were merged before.
- **Branches searched** (`git branch -r | grep -i ...` for each item, thermal, power, cppc, idle, e1000, zone): every power/thermal/idle branch is an ancestor of origin/main except **`sysinfo-thermal-1`** (TheJat-WSL, 2026-12-24, one commit c92c9d046 / TheKernel 2e632f0: the ACPI zones in `sysinfo`, K243). It is not booted and not merged, and it is K243's, so it is **merged into this branch first** (e3f0dae97, TheKernel 950fb3f84) and its boots are run here with this branch's.
- **Journals read:** 1065-thermal-notify-1 (its proposed boot for a zone that notifies), 1066-tstates-1, 1067-energy-cap-1, 1273-tstates-apply-1, 1274-battery-trip-1, 1241-top-idle-1, 654-power-1, 678-pss-2, 1062-1064 device-idle-1..3, 1229/1237 k246, 631-usb-suspend-1, 981-k83-usb-two-1, 1094/1095 devpower-3/4, 696-sysinfo-power.
- **What each row's "left" is, now:**
  - K17: a zone that notifies in a boot (`_TZP`, the passive formula's constants - journal 1065's proposal); `_BTP` on batteries in neither unit.
  - K157: per-domain coordination (`_TSD`, `_PSD`); a P-state table on AArch64 (CPPC); `top`'s C-state column - **already built and merged** (top-idle-1, entry 1241: `idle: C1 N entries; C2 N entries, N.N% of the CPUs' time` each refresh); per-CPU tables, `_CSD`, the P-state policy.
  - K243: AMD's sensors (SMN); the device tree's thermal zones on ARM; `_FPS`/`_FIF`; the ACPI zones in `sysinfo` (done on sysinfo-thermal-1, merged here).
  - K246: `device_idle_seconds` used (a hard disk's standby, a network card); the further disks' drivers told a profile change; USB classes.
  - K247: what each power item saved; `top`'s C-state column (done, 1241).
  - K83: USB classes, e1000, runtime D-states (`_S0W`), `_PSC`/`_DSW`, a PCI function's D1/D2.

## K17: a thermal zone that notifies, booted

### Why

thermal-notify-1 (1065) made power take a zone's Notify (read at once), honour `_TZP` (a zone's own polling period) and work out ACPI's passive formula (`_TC1`, `_TC2`, `_TSP`); energy-cap-1 (1067) applies the formula's cap. All of it was host-tested only: no QEMU machine has a thermal zone, and thermal-test.sh's zones had no `_TZP`, no constants and no Notify. Journal 1065 proposed the boot; this is it.

### What changed

- **tools/fake-ssdt.py `--tz-notify N,C`:** the zone's `_TMP` is a method returning `TMPV` (the `--tmp` value at the start), with `_TZP 600` (read every 60 s), `_TSP 20`, `_TC1 4`, `_TC2 3`; and a lid `\_SB.LID0` whose `_LID` stands for the firmware's event source (an EC query): at its Nth reading it stores C degrees in `TMPV` and does `Notify (\_TZ.TZ00, 0x80)`. The lid stays open. power reads lids every 2 s (its general look), so the change comes a few seconds after the start - long before the zone's own 60 s.
- **thermal-test.sh boot 10:** `--tmp 50 --crt 100 --psv 60 --tz-notify 3,62`. It requires, in order: the zone read at 50.0 °C; `read every 60 s (_TZP 600)`; `the firmware notifies it - read at once, not only at its period`; the zone at 62.0 °C with passive cooling on; `the passive formula's cap: 94% (_TC1 4, _TC2 3)` (the first sample has no T(n-1): 3 x (62.0 - 60.0) K = 6 %, off 100 %); and the kernel told `the CPU capped at 94 % (passive cooling)`. The Notify line must come before the warm reading.
- **devices: `a_zone_that_notifies_is_read_at_once_and_slowed_by_its_formula`** runs the same table (devices/testdata/ssdt-thermal-notify.aml) through the real interpreter: `_TZP`/`_TSP`/`_TC1`/`_TC2` read, the period 60 s (2 s while slowed), the lid's first two readings quiet, the third notifies, `acpi_notify::sort` gives the zone, the zone reads 62 °C, and `Passive::sample` gives 94 %, nothing between samples, 88 % at the next.
- `_BTP` on batteries in neither unit: nothing to do. ACPI has two units (mWh, mAh); a mAh battery without a design voltage gives no remaining capacity in mWh (`to_mwh` is None), so `acpi_battery::trip` is None and `_BTP` is never set from a guess - as it should be.

### Seen in the boot

```text
[power] thermal: \_TZ_.TZ00 at 50.0 °C, critical 100.0 °C, passive 60.0 °C
[power] thermal: \_TZ_.TZ00: read every 60 s (_TZP 600)
[power] thermal: \_TZ_.TZ00: the firmware notifies it - read at once, not only at its period
[power] thermal: \_TZ_.TZ00 at 62.0 °C - passive cooling on: the CPU held at the saver profile
[power] thermal: \_TZ_.TZ00 at 62.0 °C - the passive formula's cap: 94% (_TC1 4, _TC2 3)
[energy] the CPU's speed capped at 94 % of its fastest (power: passive cooling or the firmware's throttling limit)
[power] thermal: the CPU capped at 94 % (passive cooling)
[power] thermal: \_TZ_.TZ00 at 62.0 °C - the passive formula's cap: 88% (_TC1 4, _TC2 3)
```

and then 82, 76, 70 ... every `_TSP` (2 s) while the zone stays 2 K over `_PSV`, as the formula says.

### K17 tests

- `make thermal64-test`: **passed**, all 10 boots - boots 1 and 4 with sysinfo-thermal-1's `sysinfo` lines too (that branch had not been booted).
- devices: `cargo test acpi_thermal`: 12 passed.
- Hand mutants: the zone's Notify value 0x80 dropped from `acpi_notify::sort`'s zone kinds - the new test fails; `_TZP 600` polled at the 2 s default - fails. Both restored.

## Bugs

None yet.

## Testing note

- `make thermal64-test` (boot 10 is new: a zone that notifies, its passive formula capping the CPU at 94 %).
- Host: `cd devices && cargo test acpi_thermal`.
- By hand (real hardware, K17/K243): on a laptop whose firmware notifies its zones (most do, through the EC), `[power] thermal: <zone>: the firmware notifies it` appears when the machine warms under load, and a zone with `_TZP` is read at its own period (said once after its first line).
