# The power button's action as a setting, and settingsd watched again after a restart (power-setting-2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `lid-setting-1`. TheKernel: branch `power-setting-2` on lid-setting-1's `b85ee6f` (the thermal test).*

None of TheJat-WSL's files: power, `devices::acpi_lid` and the thermal test are the `devices` lane's. It merges after the branches it stacks on (TheJat-WSL's yes for those: mailbox 87).

## Why

Two of lid-setting-1's leftovers:
- **The power button always switched off.** On a laptop people often want it to suspend. On a machine others can reach (a server room, a kiosk), they may want it to do nothing. K159's row says "the settings say what they do", and the lid was only half of it.
- **power stopped watching when settingsd ended.** settingsd's watches live in its memory, so a restarted settingsd (init restarts it) knew nothing of power's. From then on a change of `power.lid` was kept on disk but did not take effect until the next start.

## What changed

- **`devices::acpi_lid`:**
  - `BUTTON_SETTING` is `"power.button"`. `BUTTON_DEFAULT` is off, what the button has always done: a press is asked for, unlike a lid closed into a bag.
  - `button_from_setting` reads `power.button` with the same rules as `from_setting` (a word that is no action gives `Some(None)`; an empty value gives the default).
  - `PREFIX` is `"power."`: one watch covers both settings.
- **`power`, a `Settings` holder in place of lid-setting-1's two functions:**
  - **`watch`:** one watch of `power.`, then a Get of each setting. It runs on a machine with a lid **or** a button (lid-setting-1 watched only with a lid). The start log says both: `[power] lid: power.lid - ...` and `[power] button: power.button - on a press: off`.
  - **`take`:** sets whichever setting a `name=value` line names. A word that is no action is said and kept as it was. It is quiet when called from `watch`, which then says the state once.
  - **`gone` and `retry`:**
    - When settingsd's end of the channel closes, power closes its own end and says `settingsd has gone - power.* not watched; looking again in 2 s`.
    - It looks again after 2 s, then 4, 8, ... up to 60 s. Each look may hold power up to two half-second waits, so the looks grow apart while settingsd stays away.
    - On success it says `settingsd is back: power.* watched again`. The Gets then pick up anything changed meanwhile.
    - The loop's deadline includes the next look, so it comes even on a machine with nothing else to look at.
- **`on_press`, what a press does:**
  - **off:** as before. Told to init once, same log line, same event.
  - **suspend:** `wants_suspend`, as the lid does. Where the machine cannot suspend (no `\_S3`), it says so and does nothing.
    - A press within a second of a wake (`WAKE_PRESS_TICKS`) is the one that woke the machine, so it does not suspend it again.
    - Its status should already be cleared, because `arm_power_button` writes the bit after the wake. The guard is for a firmware that sets it again.
    - `woke_at` is set after both suspends: the lid's or button's, and the shell's `suspend`.
  - **hibernate:** asks init, as the lid does.
  - **nothing:** said in the log and told to watchers, so a desktop can still show that the button was pressed.

## How I checked it

- **`devices`, `cargo test`:** 48 pass. `the_buttons_setting` checks `suspend`, the empty value (off), `reboot` (no action), the two names kept apart, and that `PREFIX` covers both.
- **`cargo check --release --bin power`:** clean, with no warnings.
- **Boot tests: for the night.** In `thermal64-test`'s boot 5:
  1. the start says the button's default;
  2. `service restart settingsd`: power must say it has gone, then that it watches again;
  3. `setting set power.button nothing`, then a press (`system_powerdown`) must do nothing;
  4. `setting set power.button reboot` is refused;
  5. `setting set power.button off`, and the next press switches off, as the boot always checked.

  Boots 6 and 7 (lid-setting-1's `power.lid`) are unchanged and must still pass with the shared watch.


## The retry's schedule, host-tested (2026-12-11, from lid-setting-2)

`lid-setting-2` repeated this branch's watch-again work: I built it without searching the other branches first. It is now marked superseded, and is not to merge. The coordinator asked me to compare the two and bring over anything it had that this branch lacked:
- **Taking the value read on return:** already here. `Settings::watch` reads `power.*` after watching, and `take`s each setting.
- **The loop's deadline:** already here. The wait includes the retry's time, and the loop waits with a deadline whenever a look is due (`settings.retry.waiting()`).
- **A host-tested schedule:** missing here, and now added. `devices::acpi_lid::Retry` holds the gap and the next look: `gone`, `due`, `waiting`, `failed` (the gap doubled up to `most`), `back` (the gap reset), `wake`. `Settings` uses it in place of its two fields, with the same numbers: 2 s first, 60 s at most. The test is `settingsd_is_looked_for_again_with_a_doubling_gap_until_it_is_back`: due times, the gaps 400, 800, 1600, 3200, then 6000 at the cap, the reset after `back`, and no wrap at the end of time. devices has 49 tests, all passing; power builds for both CPUs with no warnings.

## Bugs

None found while writing it. Two that the design avoids, written here so they are not brought back:
- **A press that wakes the machine must not suspend it again.** With `power.button` at suspend, the waking press's status, if still set when the SCI is read, would suspend at once. Hence `WAKE_PRESS_TICKS`.
- **The log lines at start are said once.** Reading the settings at start is quiet. Without that, a set `power.lid` was logged twice (once read, once as the state), and a test's `see:` could match the wrong one.

## What is still missing

- The shell's `lid ACTION` still lasts only until a change or a restart. There is no `button ACTION`: `setting set power.button ...` is the way.
- The desktop's indicator and a settings page (`settings.rs` is Track D's).

## Testing note

If `thermal64-test`'s boot 5 fails at "power did not watch the restarted settingsd", look for `[power] settingsd has gone`. If that line is missing, power never saw the channel close: check that a closed peer wakes `object_wait_until` on a channel. If it is there but "is back" is not, the lookup of `settings` failed after the restart: check the registry's log. If the press with "nothing" switched the machine off, the change of `power.button` came after the press: the `see:` before it waits for power's own line, so look at the order in the log.
