# A Sound page in the settings window (settings-sound-1)

*Journal entry #1048 · MaK-WSL/sched (the devices lane's K237), 2026-12-18. Overnight, my pick from K237's left part. On main 63ee58680.*

## Why

K237 (volume and mute) gave the shell a way to change the volume: `volume 50`, `volume mute`. It also keeps the volume across boots: `volumed`, settingsd's `audio.volume`.

But the settings window, where a user looks for such things, had no sound at all. K237's row listed that as left: "a sound page in `settings`". Without the shell, the volume could not be changed.

## What changed

**`user/src/bin/settings.rs`:**
- A row "Sound" with a button "Volume and mute", above "This system". It opens the Sound page.
- The window grows from 420 to 464 pixels, so each row stays 32 pixels tall.
- **The Sound page:**
  - "Volume: 70%" (", muted");
  - a row of steps: -10, +10, mute, unmute;
  - a row of levels: 0, 25, 50, 75, 100;
  - "Back", and a status line.
- **A button:**
  - tells the audio service at once (`Audio::set_volume(true, ...)`, as `volume` does), so the change is heard;
  - keeps the new volume for the next start;
  - says the result in the status line and to the screen reader (`app.say`). The status line adds "(not kept for the next start)" if settingsd did not take it.
- A step stops at 0 or 100 (`Change::applied`). A level keeps the mute as it was. Mute keeps the level, for unmute.
- **Without an audio service** (no card, or only the driver, which refuses the volume), the page says why ("No volume to set: there is no sound card") and offers only "Back". A refused change says "Not changed: ..." and leaves the shown volume as it was.
- The audio service's handle is held only while the page is shown.

**`user/src/audio.rs`: `keep_volume(level, muted)`.** This is the write of `audio.volume` to settingsd, moved out of `volume.rs` so both use it. It is waited for (5 s at most), so a change made just before switching off is on the disk.

**`user/src/bin/volume.rs`:** it uses `keep_volume`, and says what it said before.

## Bugs

- **The old `keep` in `volume.rs` leaked the settings service's handle** when `channel_create` failed: it returned false without closing it.
  - Evidence: reading it (`let Ok((answer, theirs)) = taaj::channel_create() else { return false };`, after the lookup).
  - Cause: the early return skipped the close at the end.
  - Fix: `keep_volume` closes it on that path too.
  - Proof: by reading only. The failure needs the process's handle table to be full, which no test makes.

- **The Sound page was dead: settings' manifest did not name the audio service or the settings service.**
  - Evidence: an independent review of the pushed branch (2026-12-18) read `user/manifests/settings.manifest` - only `uses windows` and `uses system` - against how settings is started: by name from the display's launchers (`display.rs`, LAUNCHERS) or from the shell, both `Grant::Usual`, which gives a program only its manifest's names (`shell.rs`, `narrow`).
  - Cause: the page's code was written and built, but its two new needs were not added to the manifest; no boot opens the page, so nothing showed it. `Audio::find()`'s `services.lookup("audio")` failed, so the page always said "No volume to set: there is no sound card"; `keep_volume`'s lookup of "settings" failed too, so nothing would have been kept.
  - Fix: `uses audio` and `uses settings from settings.change` in `settings.manifest`, with a comment saying why - the same two lines the shell's `volume` has (`volume.manifest`). Manifests are packaged and signed from `user/manifests` at every build (`PKGTOOL programs ... --manifests user/manifests`), so nothing else lists them; no test compares settings' names.
  - Proof: by reading - the lookups now match the manifest's names, as `volume`'s do, which `volume`'s boot steps already prove work. A boot step that would show it is proposed under the Testing note.

## Tests

- `settings` and `volume` build with clippy for x86_64. Nothing new in them is flagged; the two warnings shown (`ROWS`' and `Audio::volume`'s type complexity) were there before.
- **The page has no host test.** `settings` is a window program with no host tests, and its only new logic is `Change::applied`'s clamp, short enough to check by reading.
- `volume`'s behaviour is unchanged: the same calls in the same order.

## What is still missing

- **A volume per user:** users have no `settings.change` yet (K108).
- **A per-program volume in the window:** each stream has one (`Audio::set_volume(false, ...)`), but only the program itself can set it.
- **No boot shows the page yet:** see the testing note.

## The goals

The system usable without typing commands. A setting the shell has should have a place in the settings window too, told to the service that owns it and kept the same way. There is one path for keeping the volume, so the command and the window cannot disagree about what is kept.

## Testing note

Night tests, after this branch is merged:

- Every boot that builds `settings` and `volume` builds them unchanged otherwise.
- `volume` boots (`sound64-test` and the others that type `volume 50` or `volume mute`): the same output as before, and "not kept" only where settingsd is missing.
- By hand (part A's list), in the desktop:
  1. Open settings and press "Volume and mute".
  2. Check that the page shows the volume `volume` reports.
  3. Press +10 and mute, and check that `volume` in a terminal says the same.
  4. Restart, and check that the volume is kept.

**Proposed for TheJat-WSL's `gui-test.sh` (theirs; not edited here):** the gui VM has no sound card, so today the page says "No volume to set: there is no sound card" with or without the grant, and a step there could not tell the bug from the machine. With a card (`-device intel-hda -device hda-duplex` on x86, if the audio service starts there): open settings from the menu, press "Volume and mute", require `Volume: ` on the screen (gui-test's `see:` check), press +10, require `[settings] audio.volume=` in the log.
