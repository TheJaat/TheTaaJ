# watchdog-1's USB message made unique: DUMP 18 (usb-numbers-2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `watchdog-1` (TheTaaJ 88ef56e8e). TheKernel is unchanged. Track E's yes, 2026-12-11 (`docs/merge-plans/drivers.md`, U). The other half of `usb-numbers-1`, whose journal has the whole story.*

`usb/src/class.rs` is Track E's lane's file. This number is mine, from `watchdog-1`, and changing it has Track E's yes. None of TheJat-WSL's files.

## What changed

- `class::Message::Dump`'s number, `DUMP`, goes from 10 to **18**. usbhid sends it to `usb` on Ctrl+Alt+SysRq.
- Track E's line 13 has 10 (`SERIAL_OUT`), and `usb-iso-1`'s `ISO` is now 17.
- `debug-1`, under `watchdog-1`, has no `DUMP`; it comes in with `watchdog-1`.

## How I checked it

- usb's host tests: 37 pass.
- `usb` and `usbhid` build.

## Bugs

1. `DUMP` was line 13's `SERIAL_OUT` (10). See `NNN-usb-numbers-1.md`'s Bugs. Here, a SysRq on a USB keyboard would have been taken by `usb` as serial output once line 13 is merged.

## Testing note

- `sysrq64-test` (its USB keyboard half) must pass as before.
