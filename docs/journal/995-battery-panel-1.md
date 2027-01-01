# The panel shows the battery: charge and source, left of the clock (battery-panel-1, K159, K17)

*Journal entry #995 · MaK-WSL/devices and desktop, 2026-12-18 (the user's "keep developing next"). From `main` (85e38ce33): `gui/src/desktop.rs`, `user/src/bin/display.rs`. TheKernel unchanged.*

## Why

Searched first. K17 and K159 were nearly all built and merged:

- the AML interpreter, the embedded controller, `_BIF`/`_BIX`/`_BST`/`_PSR` (battery-1 c68e7ec9b, ec-1, devices-acpi-2);
- the lid (lid-1) and the power button (K15, entry 264);
- the shell's `battery` (battery-2);
- events for any program (`power.watch`, power-events-1, journal 669);
- the lid's and button's actions as settings (lid-setting-1, power-setting-2);
- the flat-battery action (battery-critical-1).

K159's row named one thing left: **"the desktop's indicator"**. A laptop running the desktop showed nothing of its battery unless the user typed `battery` in a shell.

(Named `battery-panel-1`: `battery-1` is entry 660's, the power service's first reading of batteries.)

## What changed

**gui, host-tested** (`gui/src/desktop.rs`):

- **`Power`**: what the power service told, as the panel needs it. The batteries' charge (None until told) and the source (battery or mains).
  - `apply(PowerEvent)` says whether anything shown changed.
  - `shown()` is true once a charge is known. A machine without a battery is never told one, so a desktop PC's panel is exactly as before.
  - `text()` gives the charge ("87%", "100%" at most: a battery saying 101 shows 100) and a small label: **LOW** on the battery at or below 10% (power's own low level, where it tells at once), **BAT** on the battery, **AC** on the mains.
- **`PowerEvent`**: `Source(on_battery)` or `Charge(percent)`. gui doesn't depend on `abi`; display turns `abi::power`'s `EVENT_SOURCE` and `EVENT_BATTERY` into these.
- **The indicator's place**: `set_power_shown` gives it room between the task bar and the clock (`POWER_WIDTH` 96, "100%" at the text scale and a 3-letter label). The task bar is that much and a gap shorter, and the clock stays where it was, at the band's right end. Hidden again, everything is back where it was. `power()` gives the rectangle, or None.

**display** (`user/src/bin/display.rs`):

- Asks `taaj::power_watch()` once at its start (a lookup and a send, never a wait). Without `power.watch` in its manifest, or with no power service, it gets None and nothing changes.
- The watch is waited on with the rest (`From::Power`, FIXED 11).
  - A source or charge event updates `Power`. When the indicator appears or goes, the task bar, the clock and the indicator are drawn again from where they were to where they are; otherwise only the indicator is.
  - The button, lids, suspend and thermal events are not shown.
- **The watch closed** (the power service ended): the handle is dropped and the indicator taken away. A charge last told minutes ago isn't shown as if it were now.
- Drawn as the clock is: the charge at the text scale in the panel's colour, the label smaller after it.

## Bugs

1. **`taaj::power_watch` kept the service's handle** (found by MaK-WSL reading this branch).
   - **Evidence:** it looked up `power.watch` and sent its request, but never closed the handle the lookup gave, on any path (user/src/lib.rs).
   - **Failure:** one handle more per call. Each program called it once, so this stayed small until the fix below, which asks again each minute.
   - **Fix:** closed on every path once the request is sent (or not).
2. **A power service started after the display, or restarted, was never watched** (the fork's own "still missing", fixed in the same branch).
   - **Cause:** the display asked once, at its start, and dropped the watch when power closed it.
   - **Fix:** while it has no watch, the display asks again each minute, in `tick` where the clock's minute changes (one registry lookup). The main loop rebuilds its wait list on every turn, so the new watch is waited on at once.
   - **Proof:** to come in tonight's boots; `power64-test` restarts nothing, so this is checked by reading the code and building it.

## Tests

- **New host test** `the_power_indicator_shows_the_charge_and_source_left_of_the_clock`:
  - Nothing is shown before a charge, nor with the source alone.
  - The text and label for mains and battery: LOW at 10 and 5 on the battery, AC at 5 on the mains, BAT at 11. Also 100, past 100, 0, and a charge with no source yet.
  - The same charge again is no change.
  - The place: the clock is unmoved, the task bar shorter by the indicator and a gap, the three in order with a gap each side, and all back as before once hidden.
- The existing panel test also asserts no indicator by default, at its old layout.
- gui's host tests: 252 pass (`cargo test`, all of gui's suites).
- `display` builds with `cargo clippy --release`, no warnings in the changed code.

## What is still missing

- **`display.service` must use `power.watch`.** It's TheJat-WSL's file, so it isn't edited here. The line is `uses settings.change` → `uses settings.change power.watch`. Until then the indicator never appears, on any machine.
- **No battery in the test boots.** QEMU's x86 machines have no ACPI battery device. One can be shown only with an SSDT of our own, added with `-acpi-table`, declaring a PNP0C0A device whose `_BST`/`_BIF` return constants (and an AC adapter, ACPI0003). Its charge could be changed only by a different table per boot, since nothing in QEMU drives it. That would be a test of its own, written with the line above.
- Not shown: the lid, the button, thermal trips (the shell's `powerwatch` shows them).

## The goals

- **Microkernel:** nothing in the kernel. The display uses the power service's existing `power.watch` events, served by init.
- **Usable:** a laptop's charge and source are always in sight, and LOW at power's own low level. A desktop PC's panel is unchanged.

## Testing note

Tonight, as no-regression checks (none boots with a battery, see above): `gui64-test` (the desktop's panel: task bar and clock unmoved), `boot64-uefi-test` (the display started under the framebuffer), `power64-test` (the power service and its watchers) and `kernel64-test`. With `display.service`'s `power.watch` line from TheJat-WSL, the display would also be told the source on every boot; with no battery it still shows nothing.
