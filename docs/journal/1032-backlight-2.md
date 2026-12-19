# backlight-2: the brightness at a change of power source - `_DOS` told, `_BCL`'s defaults applied unless the user moved it; 0x88 and 0x89 said (K220)

*Journal entry #1032 · MaK-WSL/devices, 2026-12-18. On `backlight-1` (d80475cf7). TheTaaJ: devices/src/acpi_backlight.rs, user/src/bin/power.rs. TheKernel unchanged.*

## Why

backlight-1 left three of its "still missing" items small enough to finish at once:
- `_DOS` was never called, so the firmware kept its default handling. ACPI lets a firmware change the panel's brightness itself when the power source changes, and with nobody telling it otherwise it may - while power, which knows the source too (battery-1), would be the one expected to.
- `_BCL`'s first two entries, the levels for mains and for battery, were read and shown but never applied.
- Notify 0x88 (zero brightness) and 0x89 (display off) on the panel went to `acpi_notify::take`, which drops what isn't a processor's - silently.

## What changed (TheTaaJ)

- **`devices::acpi_backlight`:**
  - `DOS_ARGUMENT = 0b100` (ACPI 6.5, B.4.1) and `tell_adapter`: `_DOS` on each adapter above a panel (`adapters`, each once), if it has one. Bits 1:0 = 0: the firmware keeps switching outputs on its own display-switch key, as with no operating system - power has nothing to offer instead. Bit 2 = 1: the firmware does not change the brightness when the power source changes - power does. Linux's acpi_video writes the same (`acpi_video_bus_DOS(video, 0, 1)`) on firmware made for Windows 8 and later.
  - `Levels::default_for(on_battery)`: the source's default, or - firmware lists defaults that are not among its levels - the nearest listed level, the brighter of two as near, so `_BCM` is only ever given a listed level.
  - `default_after_change(levels, before, now, user_moved)`: the level to set, or None. Only when the source was known and changed: the first look at start keeps the level the firmware started with. Never once the user has moved that panel.
  - `Asked { Step(Press), Zero, Off }`: `take` now also takes 0x88 and 0x89 on a panel or its adapter, so they are seen; another device's 0x88 is left.
- **power:**
  - at start, after the panels are found, `_DOS` on their adapters, and one line each (`_DOS(4)`, or its failure);
  - a press of a brightness key marks that panel as the user's (`brightness_moved`) - a press at an end too, since it says where they want it - until power starts again;
  - at a change of power source (look_at_batteries, where the kernel is told the source), each panel not marked goes to the new source's default by `_BCM`, said in the log, or its failure said;
  - 0x88 and 0x89: one line each, not acted on (backlight-1's reason: a key that blanks the panel with no way back on the same key is worse than one that does nothing).

No ABI, protocol or kernel change.

## Bugs

None found in this branch. The second reading checked: the source block reads `self.on_battery` before it is updated, so `before` is the old source; a level not listed never reaches `_BCM` (`default_for` picks from the list, and `set` refuses others anyway); no panel and no `_DOS` (QEMU) means no new line at all.

The task's text had 0x88 and 0x89 the other way round; ACPI's B.7 table (and backlight-1's module note) say 0x88 is zero brightness and 0x89 display off, which is what the code follows.

## Tests

- devices: 104 host tests pass, 3 of them new, on backlight-1's hand-made laptop table, now with a `_DOS` on the adapter that stores its argument:
  - `the_adapter_is_told_by_dos_that_the_system_sets_the_brightness`: the adapter found once, `_DOS(4)` stored, no `_DOS` means nothing called;
  - `the_sources_default_is_set_at_a_change_unless_the_user_moved_it`: both defaults; defaults between levels (the brighter) and past the ends; unplugged, plugged in, the user's level kept, the first look at start, no change;
  - `zero_and_display_off_are_taken_but_only_asked`.
- Two mutations, each failing a test: the user's flag ignored; `DOS_ARGUMENT` 0.
- power builds with clippy (release), with no warnings in the changed lines.

## What is still missing

- **The real panel**, as in backlight-1: on many laptops `_BCM` writes the graphics card's OpRegion or an SMI port, which power's machine does not serve yet.
- A level set by hand (a command, a setting, a slider): a request to power, which is protocol - to agree first. With it, a level chosen that way should mark the panel as the user's too.
- The user's level is kept only while power runs; kept across restarts and boots, it would need a setting (`desktop.brightness`-like, settingsd being TheJat-WSL's).
- `_DOS`'s output switching (bits 1:0 other than 0) waits for a display that can switch outputs.

## The goals

- **The real PC:** on a laptop, unplugging or plugging in sets the brightness the firmware recommends, once, and never overrides the user; the firmware and power don't both change it.
- **Robustness:** every step is optional, logged, and harms nothing when a firmware lacks or fails it.
- **Microkernel:** all in power, a user program; the kernel is unchanged.

## Testing note

No boot was run; this branch was developed only, with host tests. In the next batch: **power64-test** and **boot64-test** must pass unchanged - QEMU's tables have no `_BCL` and no `_DOS`, so power logs no backlight line there. The effect can be seen only on the real laptop (K3): at start `[power] backlight: ... _DOS(4) ...`; unplugging, `[power] backlight: ...: N, the default on the battery`; after a brightness key, no default at the next change.
