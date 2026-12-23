# k246-kept-1 (K246): the power profile kept across boots

*Journal entry · MaK-WSL, 2026-12-23. On k245-smp-1 (the M7 line, over M5). TheTaaJ: `devices/src/power.rs` (PROFILE_SETTING, `profile_from_setting`, a host test), `user/src/bin/power.rs` (`Settings`: the system handle, `power.profile` read, watched and applied), `user/src/settings.rs` (`set_on`), `user/src/bin/shell.rs` (`profile NAME` keeps its choice).*

## Why

K246's "left" (the audit of 2026-12-23): the profile chosen with `profile saver` lasted until the next boot, and then the kernel's balanced was back. On a laptop the saver chosen once should stay chosen, as the lid's action does.

## Design

- **A setting:** `power.profile` in settingsd, beside `power.lid` and `power.button`, under the same `power.` watch. It's not a guarded name: a profile is a preference, and any shell with the system handle may set it today (ENERGY_INFO).
- **The shell's `profile NAME`** sets it on `settings.change` after the kernel took the profile, not waited for (`taaj::settings::set_on`, which `Watched::set` now uses). The name chosen is kept: `auto` as `auto`, not the profile auto gave at that moment. Without a settings service it says "not kept for the next boot".
- **`power` reads it at its start** with the other `power.` settings, and on each change. A profile goes to the kernel (ENERGY_INFO on power's system handle). Said: "[power] profile: power.profile - NAME".
  - A word that is no profile is said and changes nothing, as a typo in `power.lid` does.
  - An empty value (the setting taken away) is balanced, the kernel's own.
- The disks and USB follow as before: power sends the profile on to them (device-idle-2, k246-init-1).
- **The screen's blank time is not set by a kept profile.** That is the display's own setting (`display blank`, K244), kept apart. `profile NAME` typed in the shell still sets both, as before.

## Bugs

None found. One compile error on the way: in `power.rs` `power::` is abi's module, so devices' is named in full.

## Tests

- Host: devices `cargo test --release power::`, 15 passed (one new: `the_kept_profile_is_read_from_its_setting` - names, auto, empty, a typo, another setting, a longer name). `cargo check --release` of shell, power and display for x86-64, shell and power for AArch64: no warnings.
- **To run:** `make top64-test` (sets saver then auto; the extra line is after the checked ones), `make thermal64-test`, `make power64-test`. A new check that a boot after `profile saver` starts saver is still to be added: top64-test's disk is one boot.

## Not done

- **Read only on machines where power watches its settings:** a lid, a button or sleep (every PC and laptop). A machine with none of them keeps the kernel's default.
- No boot test yet for "set, reboot, still set".

## The goals

Battery life: the user's choice of profile holds across a restart. Nothing new in the kernel; the setting is a preference, so it isn't guarded.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `profile saver` | `profile: saver - ...` |
| `setting get power.profile` | `power.profile=saver` |
| (reboot) then `profile` | `profile: saver - ...`, and `[power] profile: power.profile - saver` in the log at the start |

Automated: `make top64-test` (no check of the keep yet).
