# device-idle-3 (K83/K246): USB selective suspend follows the power profile

## Why

usb-suspend-1 (K83) suspends USB devices nobody drives after 2 s idle (Linux's `usbcore.autosuspend=2`), whatever the profile; `power` sent that one policy every minute. K246's profiles say how far devices may go to save power - device-idle-1 and -2 did it for the disks - and USB was the device with its own idle timer that the profiles' `device_idle_seconds` was waiting for (device-idle-1's "still missing").

## What changed

- **`devices::power::Profile`** gets `usb_idle_ms`: saver 1000, balanced 2000 (exactly usb-suspend-1's step 1, so nothing changes for anyone who never picks a profile), performance 0 - nothing newly suspended. Only devices no class driver took are ever suspended (usb_power's step 1), so a device in use is never touched by any profile.
- **`devices::usb_power::Policy::for_profile`**: step 1's classes after the profile's time (never under `IDLE_MS_MIN`), or `OFF` for 0. A device already suspended stays so until a driver claims it, as under `OFF` before.
- **`devices::power::for_disks` is now `for_devices`** (device-idle-2's, unmerged): the same rule - the kernel's profile in force, except passive cooling's saver - for the disks and USB.
- **`power`**: at each USB sending (the start, then every minute) it reads the profile in force (`devices_profile`) and sends that profile's policy; under passive cooling the last one stays. When device-idle-2's 5 s look sees the profile change, the USB policy goes at once rather than at its next minute (so with init's half of device-idle-2 in, both follow within 5 s; before it, USB within a minute). The log line is said again when a bus's policy changes, not only the first time: `[power] USB selective suspend: unclaimed devices after 1000 ms idle (sent to the bus)`, or `no device` for performance. No new periodic wake: the profile is read at the minute's sending that was already there.
- No ABI, IDL, kernel, init, bus driver or service-file change: the `usbp` message is the same.

## Bugs

None found in the old code, nor in my review of this change. Checked: the bus (`usb.rs` `policy`) takes `OFF` as "suspend nothing" (`suspend_after = None`) and never resumes a device for it - right for devices nobody drives; the balanced line is byte for byte the old one (`describe()` of step 1), so no boot test's matched line changes.

## Tests

- `devices`: 102 pass (1 new, `each_profile_has_its_usb_idle_time`: balanced = step 1 exactly, the three times, the saver not under the floor, performance suspends no class).
- Builds: clippy release of `power` and `usb` for x86_64 - no warning in the changed code (power's two complex-type warnings are old); `cargo check --release --target aarch64-unknown-none` of power: no errors.
- Not booted (night tests are TheJat-WSL's).

## What is still missing

- The classes (HID with remote wake, storage when unmounted, serial when closed) are still off in every profile - usb_power's later steps, with the class drivers' owners.
- `device_idle_seconds` is still read by nobody: the remaining timers (a hard disk's standby, a network card's power save) wait for drivers that have them.

## The goals

Battery life (K246's saver saving at USB too), no change for a machine that never chose a profile, no extra wake-ups (K247 counts them).

## Testing note

- Ordinary boots show the same line as before: `[power] USB selective suspend: unclaimed devices after 2000 ms idle (sent to the bus)` (balanced is the kernel's default profile).
- By hand: `profile saver`, wait a minute: `[power] USB selective suspend: unclaimed devices after 1000 ms idle (sent to the bus)`; `profile performance`: `... no device (sent to the bus)`; `profile balanced`: the 2000 ms line again.
