# usb-iso-1's numbers made unique: ISO 17, SPEAKER 9 (usb-numbers-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `usb-iso-1` (TheTaaJ 6db0e2d1a). TheKernel is unchanged. Track E's yes, 2026-12-11: `docs/merge-plans/drivers.md`, U. The plan is `docs/merge-plans/devices.md`, J.*

`usb/src/class.rs` is Track E's lane's file. These two numbers are mine, from `usb-iso-1`, and changing them has Track E's yes. None of TheJat-WSL's files.

## Why

`usb-iso-1` (the USB speaker, K240) was written on `main`. Each new number took the next one free there:
- message 10 for `ISO`;
- kind 4 for `SPEAKER`.

Track E's line 13 (`bt-*`, the USB serial and network branches) numbers its messages 10 to 16 and its kinds 4 to 8: `SERIAL_FTDI` 4, `SERIAL_CDC_ACM` 5, `REPORT_DEVICE` 6, `NETWORK` 7, `RADIO` 8. `watchdog-1`'s `DUMP` also took 10.

Two `const`s with one value don't conflict as text. `decode` matches both, and `cargo check` gives only an unreachable-pattern warning. At run time, a speaker would be read as an FTDI adapter, and an `ISO` message as line 13's `SERIAL_OUT`.

## What changed

- `ISO` 10 becomes **17**, and `SPEAKER` 4 becomes **9**, each with a comment saying why.
- `DUMP` becomes 18 on `watchdog-1`, in its own branch (`usb-numbers-2`).
- Everything in the code goes through the names, so nothing else changes.

The sound stack (`sound-4` to `sound-8`, `vsound-1`, `vsound-2`) is built on an earlier commit of `usb-iso-1` (4e77871c5). Those branches still say 10 and 4, but none changes `class.rs` after that commit. Merged after this branch, they keep 17 and 9.

## How I checked it

- usb's host tests: 47 pass, including the speaker's encode/decode round trip.
- The `usb` service builds.

## Bugs

1. **The speaker's kind was line 13's `SERIAL_FTDI`, and `ISO` was line 13's `SERIAL_OUT`.**
   - **Evidence:** the merge plans' survey of every branch's `class.rs` (devices.md J, drivers.md U): `SPEAKER: u8 = 4` on 8 branches, `SERIAL_FTDI: u8 = 4` on 13.
   - **Cause:** each branch counted only `main`'s numbers.
   - **Fix:** 17 and 9, above.
   - **Proof:** after this branch and `usb-numbers-2`, no message or kind number is used twice in the merged list (devices.md J's table).

## Testing note

- `usbaudio64-test` must pass as before.
- A USB speaker named as a serial adapter in `usb`'s log means a mixed build: rebuild `usb` and `usbaudio` together.
