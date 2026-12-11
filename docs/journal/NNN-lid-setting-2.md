# power.lid watched again after settingsd restarts (lid-setting-2, K159)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `lid-setting-1` (TheTaaJ 1fa4aa5c1). Approved by the coordinator as lid-setting-1's leftover.*

> **Superseded: not to merge** (2026-12-11). `power-setting-2` (eeb7cf37c, 2026-12-10, also stacked on `lid-setting-1`) already does this: power watches settingsd again after a restart, with a 2 s wait doubling to 60 s, and thermal64-test's boot 5 checks it. It also makes the power button's action a setting. I built this branch without searching the other branches first, which is why it repeats that work. It stays pushed for reference only; merge `power-setting-2` instead. Compared at the coordinator's request: the one thing this branch had that `power-setting-2` lacked, a host-tested schedule, is ported there as `devices::acpi_lid::Retry` (power-setting-2, 473f2d106). Taking the value read on return and the loop's deadline were already there.

## Why

lid-setting-1 had power watch settingsd's `power.lid`. Its journal left this open: "If settingsd restarts, power stops watching and does not watch again."

settingsd is a service, so init starts it again when it ends. Its watchers' channels close with it, and power then said "no longer watched" and stayed that way until power itself started again. Every `setting set power.lid ...` made after that was missed.

## What changed

- **`devices::acpi_lid::Rewatch` (host-tested):** when power tries the watch again.
  - `lost(now)`: the first try is a period on, so settingsd has had time to start.
  - `due(now)`.
  - `failed(now)`: the next try is a period on.
  - `back()`: watching again.
  - `wake(deadline)`: the loop's wait ends by the next try when that's sooner. A loss at the end of time doesn't wrap.
- **`power`:**
  - **Period:** `LOOK_TICKS` (2 s), the one power already uses for the thermal zones and batteries.
  - **Losing the watch:** when the watch's channel closes, or can't be waited on, power says `[power] lid: settingsd has gone - power.lid is not watched until it is back` and arms the rewatch.
  - **Each due try:** `watch_lid_setting()`, the same as at the start: watch first, then read, each request waiting at most half a second.
  - **Success:** the channel goes back into the wait list, the setting just read is taken (a change made while settingsd was gone was never sent), and power says `[power] lid: settingsd is back - power.lid watched again: on close: ...`.
  - **Failure:** the next try is 2 s on. The lookup fails at once while settingsd isn't registered, so it costs next to nothing.
  - **The loop's deadline** includes the next try. Power used to wait on requests alone with no deadline when nothing else was watched; it now waits with one whenever a deadline exists, so it never sleeps past a try.
- **TheKernel, `thermal-test.sh`, boot 7** (the same disk, `power.lid=nothing` from boot 6): `service restart settingsd`, then wait for "watched again", then `setting set power.lid suspend`, then poweroff. It checks power's three lines: settingsd gone, settingsd back with "nothing" as read, and the change to suspend taken.

## How I checked it

- **`devices` host tests:** 48 pass, `a_lost_watch_is_tried_again_each_period_until_it_is_back` new. It covers:
  - never lost;
  - lost at 1000, so not due at 1199 and due at 1200;
  - the wake chosen;
  - a failed try moves the next to 1400;
  - back;
  - no wrap at the end of time.
- `power` builds for x86_64 and AArch64 with no warnings, and clippy's unsafe lints pass.
- `sh -n thermal-test.sh` passes.
- **Boot tests:** for the night. `thermal64-test`, boot 7.

## Bugs

None found in this step.

## Testing note

- In thermal64-test's log 7 (`build/thermal64.log.7`), after `service restart settingsd`:
  - `[power] lid: settingsd has gone - power.lid is not watched until it is back`;
  - within about 2 s of settingsd's `[settings] ready`, `[power] lid: settingsd is back - power.lid watched again: on close: nothing - nothing is done`;
  - then, after `setting set power.lid suspend`, `[power] lid: power.lid - on close: suspend - ...`.
- **If "watched again" never comes:** the lookup of "settings" keeps failing. Check that init registered settingsd again: `[init] settingsd ended ... restarting it`.
