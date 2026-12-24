# pci-its-line-1: aarch64-pci-test finds init's "started" line anywhere in its line

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1 (round 4). TheKernel: kernel64/scripts/aarch64-pci-test.sh.*

## Why

aarch64-its-test failed in round 4's full test (r5-full-1): "usb: init did not start usb (logs: build/aarch64/pci-its.log.usb ...)". usb had started.

## Bugs

1. **The check wanted init's line at the start of a line; the shell's echo came first.**
   - **Evidence** (`build/aarch64/pci-its.log.usb`, line 308, kept from r5-full-1): `ec[init] started: registry usb usbstorage fs ...`. The test's first keys ("echo ...") were echoed just before init printed its line, so the line began with "ec". The usb driver's own lines follow (`[usb] xHCI 1.0 controller at 00:01.0 ...`, the stick ready).
   - **Cause:** `logged $machine "^\\[init\\] started: .* $driver "` was anchored. The same script's fs check below it was already unanchored for this reason; this one was missed. Load (the host at 13-16) makes the race likelier: the same kind as login-dummy-1's bug 2 (clang-test's packages line).
   - **Fix:** the pattern unanchored, with a comment saying why. Still exact: "[init] started: " then the driver's name with a space after it.
   - **Proof:** the kept log matches the new pattern (`grep -aEq "\[init\] started: .* usb "`); the old pattern did not. The rerun of aarch64-its-test is in round 4's testing notes.

## Tests

- `bash -n` on the script; the kept log matched by the new pattern. The boot rerun belongs to round 4.

## The goals

A test fails for what it tests, not for the speed of the typist.

## Testing note

Automated: `make aarch64-its-test` (and `aarch64-pci-test`, the same script).
