# brightness-1 (K220): a brightness control, kept across boots

*Journal entry · MaK-WSL, 2026-12-23. On ntp-slew-1 (the M7 line, over M5). TheTaaJ: `devices/src/acpi_backlight.rs` (`SETTING`, `Kept`, `from_setting`, `Levels::nearest`, two host tests), `devices/testdata/ssdt-backlight.aml` (+ README), `tools/fake-ssdt.py` (`--backlight 1`), `user/src/bin/power.rs` (`Firmware::kept_brightness`, `power.brightness` read and watched), `user/src/bin/shell.rs` (`brightness PERCENT`). TheKernel: `scripts/thermal-test.sh` (boots 6 and 7).*

## Why

K220's "left": a brightness control. The brightness keys worked (backlight-1, -2, -3), but there was no way to set the brightness without them: an outside keyboard, a laptop whose keys the firmware doesn't report. And what the keys chose lasted until power started again. M7 is a laptop used for a day.

## Design

- **A setting:** `power.brightness`, a percentage 0-100 (a `%` after it allowed), in settingsd beside `power.lid` and `power.profile`, under power's one `power.` watch. It is read at power's start and on each change, so it lasts across boots.
- **Percent to level:** `_BCL`'s levels are percentages (ACPI 6.5 B.6.2). Each panel the firmware sets goes to its listed level nearest the percentage, the brighter of two as near (as `default_for`). 0 is the panel's dimmest level, never black. Only a listed level is handed to `_BCM` (`set`, as before).
- **A kept brightness is the user's:** it joins `brightness_moved`, so a change of power source no longer sets `_BCL`'s default on that panel (backlight-2's rule for a key).
- **Errors:** a value that is no percentage is said and changes nothing, as a typo in `power.lid` does. The setting taken away (empty) leaves the level as it is. A machine with no ACPI backlight ignores it.
- **The shell's `brightness PERCENT`:** checked as power checks it (one parser, `acpi_backlight::from_setting`), so a typo is refused at once. It is then kept on `settings.change`, not waited for, like `profile NAME` (k246-kept-1). Power's log says each panel's level.

## Bugs

None found.

## Tests

- Host: devices `cargo test --release acpi_backlight`, 11 passed, two new:
  - `the_kept_brightness_is_read_and_mapped_to_a_level`: the setting's forms, refusals, another setting, and `nearest`;
  - `the_test_tables_panel_takes_the_kept_brightness`: fake-ssdt's panel loaded, found, its levels read, four percentages set by `_BCM` and read back by `_BQC`.
- `cargo check --release` of shell and power, x86-64 and AArch64: no warnings.
- **To run:** `make thermal64-test`. Boot 6 has the panel (70 at the start), `brightness 40` sets it to level 40, and `brightness 101` is refused. Boot 7, on the same disk, applies the kept 40 at power's start.

## Not done

- **The keys don't save their level.** power has only the read-only "settings" channel; keeping a key's level would need "settings.change" granted to power. Today a key's level lasts until power starts again, and `power.brightness` is the kept one.
- No `brightness` with no argument to show the level (`setting get power.brightness` shows the kept one).
- Panels the firmware doesn't set (a GPU's own backlight register, the IGD OpRegion) are K220's other "left" items.

## The goals

The user's choice lasts. No new protocol, no new grant: the brightness is a preference, like the profile.

## Testing note

Start: `make run64` (QEMU's display has no ACPI backlight; thermal64-test gives one).

| Type | You should see |
|---|---|
| `brightness 40` | `brightness: 40% - the power service sets each panel it can ...` |
| `brightness 101` | `usage: brightness PERCENT (0, the panel's dimmest, to 100)` |
| `setting get power.brightness` | `power.brightness=40` |

Automated: `make thermal64-test` (boots 6 and 7).
