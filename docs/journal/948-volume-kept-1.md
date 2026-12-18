# The volume kept across boots: `audio.volume` and `volumed` (volume-kept-1)

*Journal entry #948 · MaK-WSL/sched, the night of 2026-12-16. On main (e5643edf5). K237 (volume and mute), item 1 of the night's list (the user's yes, 2026-12-16). Volume and mute, overall and per program, were already built (`volume`, `Audio::set_volume`); the level went back to 100 at every start (settings-kept-1, entry 869, "K237: the volume, not kept yet").*

## Why

Entry 869 found that the mixer cannot keep the volume. init starts it before the services with two handles (the card and its requests), so it has no names channel to reach settingsd. And an audio service must never wait: a lookup in the registry, which starts after it, would hold it until then. Entry 869's plan was to make the mixer a service (`mixer.service`). That means reworking init's audio start, which `usbaudio` shares.

## What is new

- **`volumed`**, a small service (`user/src/bin/volumed.rs`; `volumed.service`: `when audio`, `grant names`, `uses settings audio`).
  - It watches settingsd's `audio.volume` and reads it at its start (`taaj::settings::Watched`, as the display's settings). Each value is put on the mixer with `VOLUME_ALL`.
  - If settingsd goes, the value is read again when it is back (`Watched`'s retry). If the mixer is not there yet, or goes, it is looked for again after 2 s.
  - **The mixer is unchanged.** The policy is in a program that may wait, not in the audio path.
- **`volume LEVEL | mute | unmute`** still tells the mixer first, so the change is heard at once. It then writes `audio.volume` and waits for settingsd's answer (5 s at most), so a level set just before switching off is on the disk. If the setting could not be written, it says so; the volume is still changed. Its manifest now also gives it `settings` (from `settings.change`).
- **The value** is `LEVEL` (0 to 100) or `LEVEL muted`: `abi::audio::KEPT_VOLUME`, `parse_kept_volume` and `kept_volume`, re-exported as `taaj::audio`. It is read untrusted, since the settings file is anyone's who may change settings. Anything else is said once and left alone.
- **init:** a fact `audio` (a sound card, or a USB controller whose speaker the mixer would use), taken before the card's handles are handed out. servicefile knows it. `start volumed` comes after `usbaudio` in init.conf. The kernel builds `volumed` in (`programs.rs`, both lists).
- **`volumekept64-test`** (in TEST64_PARTS): two boots with an HD Audio card whose sound goes nowhere.
  - Boot 1: `volume` gives 100%. `volume 30` and `volume mute` are kept. `setting set audio.volume loud` is refused by volumed. `setting set audio.volume 45` is put on the mixer, and `volume` says 45%. `volume mute` is kept.
  - Boot 2: volumed puts 45%, muted on the mixer, and `volume` says so.

## Bugs

1. **`volume` could not write the setting** (the test's first run: `[registry] volume asked for "settings": it is not in its namespace`, then `volume: not kept for the next start`).
   - Cause: a program run by name gets only the names its manifest lists, and `volume.manifest` listed `audio` alone.
   - Fix: `uses settings from settings.change`, as `setting.manifest` has it.
   - Proof: the second run passed.

## Not done

- **In a user's session (not an administrator's), `volume` can change the sound but not keep it.** A user has no `settings.change`: settings are the machine's, read-only to users (K108, the user's decision). `volume` says so. A volume per user is the user's decision, with the users' own settings.
- The volume keys: next, on `volume-keys-1`.
- A sound page in `settings`: after the keys.
- A stream's own volume is not kept: it lives as long as the program's session, as before.

## Testing note

- Automated: `volumekept64-test` (new); `abi`'s host tests (`a_kept_volume_is_read_back_as_written`, `anything_else_is_not_a_volume`); servicefile's 25; audio64, usbaudio64, users64, boot64 (with smp64) and aarch64-test.
- By hand: `volume 30` then `poweroff`; at the next boot `volume` says 30%. `setting set audio.volume 60` changes the sound at once.
