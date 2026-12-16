# The terminal waits for the settings service (term-wait-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `main` (40b3818e27). From TheJat-WSL's mail 179: J95's round 18 on m0 failed `gui64-test` here.*

## Why

At a start, the terminal asks the settings service for the zoom, the panes' layout and each pane's directory (term-13, term-15, term-18). It waited a quarter of a second for each answer. settingsd is started near the terminal, and must wait for the file service and read `/etc/settings` before it answers. Under load that took longer, so the terminal gave up and opened with one pane and the bitmap font. The user's kept layout and zoom were lost for that whole session, not only in the test.

## Bugs

1. **The terminal gave up on the settings service after 250 ms** (J95 round 18, TheJat-WSL's machine under TEST_JOBS=12).
   - Evidence (TheJat-WSL's log, gui64.log.ime.layout): `[term] zoom: no answer from the settings service: the bitmap font` and `[term] layout: no answer from the settings service: one pane`, with `[settings] ready` 11 lines later. init's start times: term@5559.7, fs@5578.3, settingsd@5629.4 ms. Then `FAIL: the terminal did not read the kept layout, with its panes' directories (term-15, term-18)`.
   - Cause: `SETTING_WAIT` was `TICKS_PER_SECOND / 4`, on every ask. On a slow start, settingsd's first answer comes later than that.
   - Fix (in `user/src/bin/term.rs`):
     - The first ask waits up to 5 s (`SETTING_FIRST_WAIT`). The service's channel exists before the service does, so the request waits in it.
     - Once the service has answered, each later ask may take 1 s.
     - If it never answered, nothing more is asked at this start (`SETTINGS_ANSWERED`), so a layout's every pane does not add up waits.
     - A first answer later than 250 ms is logged: `[term] the settings service answered after N ms`.
   - Proof: see How I checked it, with a control.

## The test

- **settingsd can be made to start late, for the tests:** `test.settingsd.start-delay-ms=N` in `/etc/settings`. It is clamped to 3 s. Its reading thread waits that long after reading the file, and logs `[settings] asked to start late: N ms (a test)`. The main thread answers init's pings meanwhile, so the watchdog is not involved. This follows the other test hooks (the services' "asked to stall", kbd's F11).
- **`gui-test.sh`'s layout boot** puts `test.settingsd.start-delay-ms=1500` into the disk's settings with the layout. It requires settingsd's line, then `the settings service answered after` at least 1000 ms, then the kept layout back, as before.

## How I checked it

2026-12-15, x86_64 under KVM:

| | |
|---|---|
| `gui64-test` with the fix | passed (4 min 10 s). The layout boot: `[settings] asked to start late: 1500 ms (a test)`, `[term] the settings service answered after 1640 ms`, `[term] window 1: the kept layout put back: 3 panes in 2 tabs` |
| control: the same test, the terminal as on `main` | failed: `the terminal did not wait for the late settings service`. Its log has `[term] zoom: no answer from the settings service: the bitmap font` and `[term] layout: no answer from the settings service: one pane` before `[settings] ready`: J95 round 18's failure, every time now |

## Not done

- The terminal still waits before it shows its first window: up to 5 s if settingsd hangs. TheJat-WSL's other suggestion, to open one pane at once and rebuild the layout when the answer comes, would avoid that wait, but is a larger change in term's start.

## Testing note

- Automated: as in "The test" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
