# The screen-off time kept across boots (settings-kept-1: K244), and why the volume is not yet (K237)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `k245-resume-design-1` (the night's stack). The night's list, item 13: "K244/K237's settings kept": K244's "the time kept in settings" and K237's "volume kept across reboots", both listed as what was still missing in mail 4544/4548. Develop, test, push, no merges.*

## K244: the screen-off time

**Before.** `display blank N` (and `profile`, which sets the time its profile says) told the display, and the display forgot it when it restarted or the machine booted: 10 minutes again every time.

**Now.** Reduce motion has been kept this way since K231. The display:
- reads `desktop.screen-off` from settingsd at its start and watches it (a second `taaj::settings::Watched`, never waited for: settingsd may start after the display);
- writes it whenever a window sets the time: `display blank N`, or a `profile`'s time;
- takes a change made in settingsd (`setting set desktop.screen-off 7`) at once.

None kept means the default, 10 minutes. The value is read untrusted (`gui::idle::read_minutes`: decimal digits only, at most 240), because anyone who may change settings writes the file. A value that is no number of minutes is refused and said, and the time stays as it was.

`profile` setting the time writes it too. The last choice wins and is kept, whether it was typed or came with a profile. A profile is the user's choice too.

## What changed

- `gui/src/idle.rs`: `SETTING`, `Refused`, `read_minutes`, `changed_minutes`. A host test, `the_kept_time_is_read_untrusted`, covers 14 hostile values, the bounds, and a name under the prefix that is not this one.
- `user/src/bin/display.rs`:
  - `blank_setting`, `ask_screen_off`, `blank_setting_event`;
  - `set_blank(minutes, keep)`;
  - the main loop waits on the second watch and looks again for settingsd when it went.
- **`FIXED`, the main loop's fixed waits, went from 8 to 10** (see Bugs).
- `screenoff-test.sh` (TheKernel) and the Makefile's `screenoff64-test`, in TEST64_PARTS after thermal64.

## Bugs

1. **The display's wait array would have overflowed** (caught while writing the change, before any build).
   - **Cause:** the main loop's waits live in an array of `FIXED + WINDOWS_MAX + CHOICES_MAX`. `FIXED` was 8: messages, keys, windows, the link, the manager's decisions, pings, and reduce motion's two (its watch and its read). A second watched setting adds two more. With every window slot and choice in use, that is two past the end.
   - **Fix:** `FIXED` is 10, with a comment that counts the waits, so the next setting added sees it.
   - **Proof:** by counting the `wait_on` calls before the windows' (now 10 at most). boot64 and screenoff64 pass.

## K237: the volume, not kept yet

The mixer owns the volume (`VOLUME`, the `volume` command). To keep it, the mixer must reach settingsd. It can't: init starts it in code (`start_mixer`) with two handles, the card and its requests, before the services, and it has no names channel. A service gets settingsd by `grant names` and `uses settings.change`. Having the `volume` command write the setting would keep it, but nothing could put it back at boot, because only the mixer applies it.

**The step, for later:** the mixer becomes `mixer.service`:
- `when` the card's fact;
- granted `audio.in` and the card's pair, which init already keeps;
- `grant names`, `uses settings.change`.

It then reads and watches `audio.volume` (`LEVEL` or `LEVEL muted`) as the display does, and writes it on VOLUME_ALL. That changes init's audio start, which K240's `usbaudio` shares, so it is a branch of its own with audio64's full test. It is not a night's add-on next to TheJat-WSL's audio stack (`k238-*`).

## Tests

| Test | Result | What it showed |
|---|---|---|
| `cargo test --lib idle` (gui) | 6 passed (1 new) | the kept value read untrusted |
| `screenoff64-test` | passed (55 s) | boot 1: `none kept - 10 minutes`; `"desktop.screen-off=ten" refused (NotMinutes): kept as it is`; `desktop.screen-off says 7`, then `goes off after 7 minutes`; `display blank 3` gives `[settings] desktop.screen-off=3`. Boot 2, same disk: `says 3` and `goes off after 3 minutes` |
| `screenoff64-test`, control: the write in `set_blank` disabled | **failed**, as it must | `FAIL: the time display blank set was not kept in settingsd`: the test sees a time that is not kept |
| `screenoff64-test`, restored | passed (56 s) | |
| `boot64-test` | passed (644 s) | the display's main loop with the second watch, through the whole desktop boot |

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
