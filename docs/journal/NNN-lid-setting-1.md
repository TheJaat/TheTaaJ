# The lid's action as a setting that lasts (lid-setting-1: K159's leftover)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `suspend-3` (which stacks on `power-events-1`). TheKernel: branch `lid-setting-1` on suspend-3's `1f68db1` (the thermal test).*

It touches none of TheJat-WSL's files: no protocol, no `idl/abi.lock` line, no `init.conf` or `shell.service` line. `power.service` is the `devices` lane's. It merges after the branches it stacks on, so after TheJat-WSL's yes to those (mailbox 87).

## Why

K159's row says "the settings say what they do", and power-events-1 left "the lid's action as a setting" open. Until now what closing the lid does was only `lid ACTION` in the shell. power kept it in memory, so every start went back to the default (suspend where the machine can, else nothing). A person who wants the lid to do nothing, because the machine runs on a dock with the lid shut, had to type `lid nothing` after every boot.

settingsd (K150) already keeps named settings in `/etc/settings` and tells watchers of changes. So the lid's action is now one of them.

## What changed

- **`devices::acpi_lid`:**
  - `SETTING` is `"power.lid"`.
  - `from_setting(line)` reads a `name=value` line:
    - another setting gives None;
    - a word that is no action gives `Some(None)`: kept as it was, and said, because a typo must neither switch the machine off nor stop it suspending;
    - an empty value means the setting was taken away, so it gives the default again;
    - otherwise it gives the action.
- **`power`:**
  - **At its start, on a machine with a lid** (`watch_lid_setting`):
    - it watches `power.lid` first, then reads it. In that order, a change made between the two is not lost.
    - it logs `[power] lid: power.lid - on close: ACTION - what that does here`.
    - each request waits at most half a second (`SETTINGS_WAIT_TICKS`). settingsd answers late while it reads `/etc` from the disk, and power must keep answering init's watchdog and the button meanwhile. With no answer in time, the default stays; the watch channel is kept, since the watch may still be taken.
  - **In its loop:** it waits on settingsd's change channel beside the requests and the SCI. It used to build the wait list inline for the button case only; the list now holds whichever of the three are there.
    - A change sets the action and is logged.
    - A word that is no action is logged and ignored.
    - If settingsd's channel goes (or cannot be waited on), power says so and stops watching. The button and `lid ACTION` still work.
  - **`lid ACTION` in the shell** still sets the action at once, until `power.lid` changes or power starts again. power holds only the read channel, `settings`, so it cannot make the change last. Making it last is the user's step: `setting set power.lid ACTION`. The log line says so: `[power] lid: the setting is now off (until power.lid changes)`.
- **`power.service`:** `grant names send` (last, so power's handles 0-2 keep their places) and `uses settings`.

## How I checked it

- **`devices`, `cargo test`:** 47 pass. `the_setting_in_settingsd` covers `power.lid=hibernate`, a trailing newline, the empty value (the default), `sleep` (no action: `Some(None)`), `power.lidx` and `power.button` (other settings: None), and a line with no `=`.
- **`servicefile`, `cargo test`:** 11 pass, including the test that parses every file in `user/services`. So `power.service` with `uses` and `grant names` is valid.
- **`cargo check --release --bin power`:** clean, with no warnings.
- **Boot tests: for the night.** `thermal64-test`:
  - **Boot 6 now also:**
    1. checks that power read `power.lid` at its start (not set, so it reports the default);
    2. runs `setting set power.lid nothing` and expects `[power] lid: power.lid - on close: nothing - nothing is done`;
    3. runs `setting set power.lid sleep` and expects `"power.lid=sleep" is no action ...: kept at nothing`;
    4. then `lid off`, whose close switches the machine off as before.
  - **New boot 7, on the same disk:** power must start with `on close: nothing`. That proves the setting lasts where `lid off` did not.

## Bugs

**1. A service has no flagged services handle, so `taaj::services()` would always have found nothing.**
- **Evidence:** the first version looked settingsd up with `taaj::services()`. That reads the handle flagged `abi::startup::SERVICES`. init sets that flag only for programs it runs (`init.rs`'s `run`); a service gets its grants in the order its file lists them (`init.rs`'s grant loop). fs and net look up names on a positional handle (`fs.rs`: `taaj::startup_handle(2)`).
- **Cause:** I wrote power as if it were a program the shell starts.
- **Fix:** `startup_handle(3)`, power.service's fourth grant, wrapped in `Services::new`. The comment says why.
- **Proof:** found by reading, before any boot. Boot 6's first new check (`[power] lid: power.lid - ...` at the start, not `no settings service`) proves it at night.

**2. `uses` without `grant names` makes the service file invalid.**
- **Evidence:** `servicefile/src/lib.rs` refuses a file that uses names but is not granted its names channel ("uses names, but is not granted its names channel"). init would have refused to start power at all, so no power button and no switching off.
- **Cause:** I added only `uses settings`.
- **Fix:** `grant names send`, after the other grants, so that handles 0-2 are unchanged.
- **Proof:** servicefile's test of every service file passes.

## What is still missing

- `lid ACTION` does not make the change last. It would need power to hold `settings.change`, which is more power than a hardware service needs. The shell's `lid` could instead call `setting set` itself; that is the shell's side (its help line is not this lane's).
- If settingsd restarts, power stops watching and does not watch again. A new watch on the next LOOK_TICKS would fix it.
- The power button's action (now always "switch off") could be a setting too (`power.button`).
- The desktop's indicator and a settings page for it (K159's other leftover; `settings.rs` is Track D's).

## Testing note

If `thermal64-test`'s boot 6 fails with "power did not read power.lid at its start", look for `[power] lid: no settings service` (the lookup failed: check power's handle 3 and the registry's `names.power`). Also look for `[init] power.service: ... not started` (the service file). If boot 7 fails but boot 6 passed, `/etc/settings` was not written before the switch-off: look for `[settings] could not write /etc/settings`.
