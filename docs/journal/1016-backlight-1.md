# backlight-1: the screen's brightness by ACPI - a panel's levels read, the brightness keys acted on (K220)

*Journal entry #1016 · MaK-WSL/devices, 2026-12-18. On main (63ee58680). TheTaaJ: devices/src/acpi_backlight.rs (new), devices/src/lib.rs, user/src/bin/power.rs. TheKernel unchanged.*

## Why

K220 lists "the function keys and backlight (ACPI events, after K13)" among a laptop's own devices. K13's AML interpreter and power's GPE and EC-query handling (gpe-1, ec-1) are in, so on a laptop the brightness keys already reach TheTaaJ: the firmware's `_Qxx` or GPE method runs and does `Notify (LCD0, 0x86)`. But nothing took that Notify. `acpi_notify::take` drains every recorded Notify, acts on the processors' and **drops the rest**, so a press did nothing, and nothing said it was dropped. No earlier work existed: `git log --all` finds K220 only in the SD reader (devices-sd-1, devices-sd-2), and nothing in the tree names `_BCL`, `_BCM` or brightness.

## What changed (TheTaaJ)

- **`devices::acpi_backlight`** (new), ACPI 6.5 appendix B:
  - `outputs`: every Device that has both `_BCL` and `_BCM`, a panel whose brightness can be set. An outside screen's output has neither and is left out.
  - `Levels::from_package`: `_BCL`'s first element is the level for mains and the second for battery (B.6.2). The rest are the levels, **sorted and made unique**, because firmware lists them unsorted and with repeats. A list with no level beyond the two defaults, or with a non-number, is no list.
  - `Levels::step(now, press)`: up or down goes to the next listed level in that direction, and cycle goes round to the lowest. A `now` between two levels (a `_BQC` need not be one of `_BCL`'s), or past them, goes to the next in the press's direction. An unknown `now` is taken as the middle. At an end, nothing.
  - `current` (`_BQC`, optional) and `set` (`_BCM`). `set` hands over only a level `_BCL` listed, since what a firmware does with another is not specified; any other level is refused with `Unsupported(NOT_LISTED)` and nothing is evaluated.
  - `take(notified, outputs)`: takes the brightness Notifys (0x85 cycle, 0x86 up, 0x87 down) out of the interpreter's list and **leaves every other Notify** for `acpi_notify::take`. A Notify on the output's adapter (its parent; some machines notify the graphics device, B.7) counts for each panel under it.
- **power** (`user/src/bin/power.rs`):
  - At start it finds the panels and logs each one, for example `[power] backlight: \_SB_.PCI0.GFX0.LCD0, levels 5-100 (7 levels; 80 on mains, 40 on battery), now 60`. A `_BCL` it can't read is logged as such.
  - In `on_notices`, the brightness Notifys are taken first. For each, power reads `_BQC`, sets the next level with `_BCM` and logs it (`... up - 60 to 80`, `... at the end`, or `... failed (error)`). The processors' take runs after, as before.
  - Reading the level before each step is what Linux does: a firmware that moved the level itself on the key is stepped from where it is, not from where power last put it.

No new call, ABI or protocol: power already runs the methods and records the Notifys.

## Bugs

None found. My second reading checked:
- `take` keeps the order of the Notifys, and leaves what is not a brightness value, or is not on a panel or its adapter. A 0x86 on a battery is left for `acpi_notify`, which drops it as before.
- `on_notices` still returns early only when the list is empty, so nothing new runs when nothing was notified.
- Cycle with a single level, and up or down at the ends, return None instead of setting the same level again.
- A `_BCL` evaluated through a region power's machine doesn't serve fails, is logged once at start, and that panel's keys are not acted on (they are left for `acpi_notify`, which drops them).

## Tests

- `devices`: 101 host tests pass, 4 of them new, on a hand-made laptop table (`\_SB.PCI0.GFX0` with `LCD0` and an outside `DD02`; `_BCM` stores into a Name and `_BQC` returns it; two methods notify the panel and the adapter, as an EC query's would):
  - `a_panels_levels_are_read_sorted_and_set_through_bcm`
  - `a_press_steps_to_the_next_level_and_stops_at_the_ends`
  - `a_bcl_that_says_too_little_is_no_list`
  - `the_brightness_keys_notifys_are_taken_and_the_rest_left`
- **Mutations:** the adapter left out of `take`, and the sort left out of `from_package`, each fail a test.
- `power` builds with clippy (release), with no warning in the new code.
- The table is made byte by byte in the test, as `odd_tables.rs` does: there is no `iasl`, and `tools/fake-ssdt.py` is TheJat-WSL's.

## What is still missing

- **The real panel.** On many laptops `_BCM` writes the graphics card's OpRegion (SystemMemory) or an SMI port. Power's machine serves only the EC today and refuses every other space, so `_BCM` fails there, and power says `... failed (Host(0))`. Serving those spaces needs the same care as prt-2's PCI-config window: a range of memory or ports given to power alone. That is the next step, once the real laptop shows which one its firmware uses.
- `_DOS` is not called, so the firmware's own handling of the keys stays at its default. On a firmware that both changes the level itself and notifies, reading `_BQC` first keeps it to one step only if `_BQC` already shows the firmware's change.
- 0x88 (zero brightness) and 0x89 (display off) are not acted on.
- There is no way to set a level by hand: no shell command, no setting, no slider. A command would need a request to power, which is protocol, so it needs agreeing first.
- The defaults (`on_mains`, `on_battery`) are read but not applied at a power-source change.

## The goals

- **The real PC:** a laptop's brightness keys do something, and what they do is in the log.
- **Robustness:** firmware that lists levels oddly, or fails, is handled, logged, and harms nothing else. The processors' Notifys are handled exactly as before.
- **Microkernel:** all of it lives in power, a user program running the firmware's AML. The kernel is unchanged.

## Testing note

No boot was run; this branch was developed only, with host tests. Tonight, or in the next batch: **power64-test** and **boot64-test** must pass unchanged, since QEMU's tables have no `_BCL` and power logs no backlight line there. The keys themselves can be seen only on the real laptop (K3): its log should show `[power] backlight: ...` at start, and one `up`/`down` line per key press. If `_BCM` fails there, the error names the region its firmware needs.
