# small-audio-1 (K239, K237, K238): usbaudio's and vsound's leads, the real-time priority measured on a loaded machine, a volume per user, HE-AAC in films

*Journal entry · TheJat-WSL, 2026-12-26. From stack-night-1 (TheTaaJ caa700246, TheKernel cc28ac63) with audio-rest-1 (7da8e5869, pushed, not yet stacked) merged first: it changed usbaudio, hda and vplay. One commit an item. TheTaaJ: `usb::audio` (`Lead`), usbaudio, `vsound` (the crate's periods and its tests), `soundlag` (`busy`), vplay (ports/ffmpeg: vplay.c, vplay.h, vplay-test.c), the `users` crate (`users::volume`, and `abi` as a dependency), the shell's log-in (login.rs), docs/design/users.md, K237-K239's rows. TheKernel: audio-extra-test.sh, users-test.sh, video-codecs-test.sh. No .service or .manifest change.*

## Step 0: what was there (no rework)

- **The rows** (docs/items/era-15.md). K239: "Left: usbaudio's and vsound's 20 ms leads; real-time priority for the mixer on a loaded machine" (audio-k239-k242-1's note). K237: "Done but a volume per user (K108)". K238: "Left: HE-AAC (SBR/PS)".
- **The journals.** 1280-k239-lead-1 (the HD Audio driver's 10 ms lead, stepping back after 5 s, LATENCY, `soundlag`; "usbaudio's lead is still 20 ms, growing only"); NNN-audio-k239-k242-1 ("Real-time priority for the mixer: not needed for these figures under QEMU; a loaded real machine may need it"); 948/950-volume-kept, 1048/1081-settings-sound, 1179-user-settings-1 (a console session holds settings.change since 2026-12-22; "settings are the machine's, not each user's ... a design of their own"); NNN-m8-small-1 (in stack-night-1).
- **K238 was done.** m8-small-1 built HE-AAC - SBR and PS in the `aac` crate, `play` says "HE-AAC v2", audio64-test plays aac/testdata/he/ps.aac - and is in stack-night-1; its row was not updated. What was left to check is the other AAC decoder: vplay's is FFmpeg's own (`--enable-decoder=...aac...`, tools/build-ffmpeg.sh), and no film with HE-AAC sound had been played.
- **The priority was there.** init gives the mixer, the card's driver and usbaudio `AUDIO_PRIORITY` (-8: K99's real-time class, strict) since sound-3. What was missing is a measurement on a loaded machine.
- **Branches.** `git branch -r | grep -i -E 'k237|k238|k239|aac|volume|audio|lead'`: aac-1/2, audio-k239-k242-1, audio-r4-1, k238-fmp4-1, k239-lead-1, volume-kept-2 are all in stack-night-1; audio-rest-1 is not (merged here first, a fast-forward). No branch had a per-user volume or a USB lead change.

## K239: usbaudio's and vsound's leads, the priority on a loaded machine

**usbaudio.** Its lead was 20 ms and grew 10 ms with each underrun, never shrinking. Now it is the HD Audio driver's rule, `usb::audio::Lead` (host-tested): 10 ms (`LEAD_MS`), 10 ms more after an underrun up to 100, and a step back after 5 s (`RELAX_MS`) of sound played with no underrun, every underrun and step back starting the 5 s again. As in hda, the first 100 ms played (`START_GRACE_MS`) do not count as underruns (bug 2). The steady time is counted in the speaker's frames the bus has answered since START (a batch of the last sound still in flight at a START is not counted: `echo_stale`). usbaudio asserts at compile time that the four constants are hda's. LATENCY says the lead now and its longest (both were the grown lead); the drain line ends `, lead at most M ms`.

With 5 ms batches, a 10 ms lead is two batches in flight: when one is answered, 5 ms is left with the controller while the next is made and sent.

**vsound** (virtio-snd, the AArch64 and RISC-V `virt` machines). Its periods were 10 ms, four with the device and two before it starts: a sound started 20 ms after it came, and the device held up to 40 ms. Now a played period is 5 ms (`PERIOD_MS`): a sound starts 10 ms after it comes and the device holds 20 ms at most. Not fewer periods: QEMU's audio back ends take what they play in pieces of their timer's 10 ms, so a device holding only 10 ms would run dry between two. A recording keeps its 10 ms periods (`PERIOD_IN_MS`): what is recorded waits for TAKE anyway.

**The loaded machine.** `soundlag busy [MS [THREADS]]` plays `soundlag MS`'s quiet tone while THREADS threads of its own spin at the default priority, and says the spins and the sound's longest lead and underruns:

    soundlag: busy: 4 thread(s) spun N round(s) at the default priority over 2000 ms; the sound's lead at most 10.0 ms, 0 underrun(s)

audioextra64-test runs `soundlag busy 2000 4` (four spinners on its two CPUs) and wants the spinning to have happened and 3 underruns at most. **It is not a proof of the priority alone** (bug 3): with `AUDIO_PRIORITY` made the default, a boot mutant, the sound kept its lead too. The check stays as what it is: a loaded machine keeps the sound whole.

| Check | Result |
|---|---|
| `cd usb && cargo test --release` | 158 passed; new `a_lead_grows_with_underruns_and_steps_back_after_steady_playing` (the start grace; two stalls make 30 ms; not back before 5 s; one step at 5 s; the step back and a later underrun each restart the 5 s; 100 ms at most; no overflow at `u64::MAX`; 44.1 kHz rounds down) |
| `cd vsound && cargo test --release` | 18 passed (the lead two 5 ms periods, 960 bytes each at 48 kHz; a 192 kHz period half `PERIOD_MAX`; the device holds four; recordings still 10 ms) |
| Hand mutants, 13 (usb 10, vsound 3), each alone in the tree then restored (script in the session's scratch) | all caught: lead 20 ms; an underrun not restarting the 5 s; `>=` made `>` at the 5 s; a step back all the way; the longest not kept; no 100 ms cap; a step back not restarting the 5 s; `frames()` from the longest (survived first - the test now checks `frames()` after a step back); the grace halved; no grace; vsound's period 10 ms; a lead of one period; recordings at 5 ms |
| `make user64` | built, no warning |
| usbaudio64-test, first run (before bug 2) | passed, but `underruns: 1/1/1` (0/0/0 before this branch): each sound's lead 20 ms after one start "underrun". Bug 2 |
| usbaudio64-test, after bug 2 | passed: `ahead of the speaker on average (ms): 8/8/8; underruns: 0/0/0; batches missed: 0/0/0` (before this branch 17/13/12 with the 20 ms lead); the paced clicks `12.4 ms to 12.5 ms ahead of the card, 12.5 ms on average` (audio-k239-k242-1: 23.0); POSITION `44092 Hz against the clock, -0.7 to +0.1 ms`, 88200 of 88200 frames |
| audioswitch64-test (usbaudio is its second card) | failed once at a host load of 21 (a 30 ms 600 Hz blip before the HD Audio card's first tone - not usbaudio's part); passed twice since, the last after bug 2: `hda: 300 ms at 880 Hz, 1270 ms at 440 Hz, 3510 ms at 1000 Hz; usb: 2690 ms at 440 Hz, 460 ms at 1000 Hz; usb2: 300 ms at 663 Hz` |
| audioextra64-test, `soundlag busy 2000 4` | `4 thread(s) spun 34356 round(s) at the default priority over 2000 ms; the sound's lead at most 12.7 ms, 0 underrun(s)` (and 1 underrun at a host load of 21 on 24 CPUs). The test as a whole failed both runs on its paced clicks, which come before this step and go through nothing this branch changed (below) |
| aarch64-sound-test (vsound) | passed (TCG): every `[vsound] played ... 0 underrun(s), 0 message(s) from the device dropped`; the paced clicks `21.1 ms to 27.2 ms ahead of the card, 25.9 ms on average` (audio-k239-k242-1, 10 ms periods: 51.8); POSITION within -0.4..+9.5 ms; the two tones in QEMU's recording |

## K237: a volume per user

K108's blocker (a user's session could not change settings) went with user-settings-1. Settings stay the machine's: one table. A volume per user is kept by the one program that knows who is at the keyboard, the log-in:

- **At a session's start:** the machine's volume (`audio.volume`; unset is the mixer's 100) is kept as `audio.machine-volume`, and the user's own (`user.NUMBER.volume`), if they have one, is put on `audio.volume`. volumed puts it on the mixer as for any change.
- **At its end:** what they left on `audio.volume` is kept as theirs, and the machine's is put back.
- The decisions are `users::volume::at_log_in` and `at_log_out`, host-tested; login.rs makes the writes on settings.change, each waited for at most 2 s (`SETTINGS_PATIENCE`), and says one that fails.
- **Read untrusted:** anyone holding settings.change, a user at the console too, may write these names. A value that is not a volume (`abi::audio::parse_kept_volume`) is never copied anywhere; a value is written back in its one form ("060" as "60"). A value already the volume is not written again.
- `audio.machine-volume` is not under the name `audio.volume`: volumed watches that prefix and takes any value under it for the volume.
- **Remote sessions** (logind, SSH) are not touched: a session away from the PC does not change its sound (U3).
- docs/design/users.md's settings.change row says so.

users64-test: bob sets `audio.volume 30`; the log must show the machine's 100 kept, `user.1001.volume=30` at his log-out, and `audio.volume` going 30, 100, 30, 100 across his two sessions (his own back at his second log-in); ann's log-out keeps `user.1000.volume=100`.

| Check | Result |
|---|---|
| `cd users && cargo test --release` | 33 passed; new: each user gets their own and the machine its own back; never set is the mixer's 100, nothing written twice; a value that is not a volume (`loud`, `101`, `-1`, `50 quiet`, two spaces, empty, a leading space, `1000`, a line break) never copied, either way; leading zeros written in one form |
| Hand mutants, 7 | all caught: the machine's not kept; unset not read as 100; the user's written though already the volume; theirs not kept at log-out; the machine's put back unread; `MACHINE` under `audio.volume`'s prefix; the per-user name without `.volume` |
| `make user64` (the shell) | built, no warning |
| users64-test | passed: `[settings] audio.machine-volume=100`, `audio.volume=30` (bob's `setting set`), `user.1001.volume=30`, `audio.volume=100`, `audio.volume=30` (his second log-in), `audio.volume=100`, `user.1000.volume=100` (ann's) |

## K238: HE-AAC in films

**FFmpeg's AAC decoder.** It does SBR and PS itself (aacsbr.c, aacps.c, built with the `aac` decoder): nothing to enable. Checked on the host with FFmpeg 9.1 (the same source as ports/ffmpeg, built with x86 SIMD by tools/host-ffmpeg.sh) against m8-small-1's six reference decodes, every 7th pair from sample 4096, as the `aac` crate's test compares:

| File | What | Reference | FFmpeg, dB | the `aac` crate, dB (m8-small-1) |
|---|---|---|---|---|
| mono | SBR, 44.1 kHz | fdk-aac | 79.9 | 80.0 |
| mono32 | SBR, 32 kHz | fdk-aac | 75.4 | 76.7 |
| ps | SBR + PS | fdk-aac | 79.3 / 76.2 | 79.2 / 76.2 |
| stereo | SBR pair | faad2 | 92.9 / 84.5 | 93.0 / 84.6 |
| stereo48 | SBR pair, 48 kHz | faad2 | 89.3 / 62.5 | 89.2 / 59.6 |
| coupled | SBR coupled pair | faad2 | 82.9 / 82.9 | 82.6 / 82.6 |

(FFmpeg makes mono HE-AAC stereo, as it does for every SBR stream that might carry PS; its first channel was compared.)

**video-codecs64-test** gains `sound-heaac.mp4`: testsrc2 in H.264 Main, 320x180, with aac/testdata/he/ps.aac muxed as it is (`-c:a copy -shortest`: 1.2 s, 30 frames). No encoder here makes HE-AAC. Its MP4 config says AAC-LC at 22.05 kHz, so the decoder must find SBR and PS in the stream (implicit signalling, as most files). It is one of the sound films: its frames and its sound decoded on TheTaaJ as the host's (samples, peak, rms), played in its window in step with its sound, and vplay must say `sound: aac, 44100 Hz, 2 channel(s)` - the rate and channels SBR and PS make, not the config's.

**A bug the film found** (bug 1): vplay set its sound up from the stream's parameters - here 44100 Hz, **1 channel** (implicit PS: the stream says mono) - and left out every decoded frame of another format: all 26 pieces, `sound decoded: 0 samples`. Now the first decoded frame's format, if it differs and nothing of the sound was taken yet (`vplay_sound_adopts`, host-tested), becomes the sound's: its sizes; while playing, the thread ended and the card, ring and thread started again in it (`sound_reformat`, `sound_end_thread`, `sound_begin` split from `sound_start`). It says `sound: 44100 Hz, 2 channel(s) as decoded (the film said 44100 Hz, 1)`. A change later in a film is still left out, and counted.

| Check | Result |
|---|---|
| Host: FFmpeg 9.1 against the six references | the table above |
| `make vplay-test` | all passed; new checks of `vplay_sound_adopts` (taken before anything was taken, never after, never a rate of 0, over 192 kHz, or no channel) |
| Hand mutants of `vplay_sound_adopts`, 4, on a copy | all caught: taken after something was; 192 kHz refused; 0 channels taken; a rate of 0 taken |
| `make vplay64` | built, no warning |
| video-codecs64-test, run 1 (before bug 1's fix) | failed: `sound-heaac.mp4's sound is not the host's: 0 samples, the host 53248` |
| run 2 | passed: `sound-heaac.mp4: all 30 frames as the host's; its sound 53248 samples as the host's; peak 16369 (host 16369), rms 5509.0 (host 5509.0)`; `played with its sound: 30 frames shown, 0 passed over; frames shown 1.9 ms from it on average, 9.1 ms at most; the sound ended 58.0 ms from the frames' time`; the other films, the recording, seek.webm and pause.mp4 as before |

## Bugs

1. **vplay played no sound of an HE-AAC v2 film.** Evidence: video-codecs64-test's first run, `[vplay] sound-heaac.mp4: sound: aac, 44100 Hz, 1 channel(s)` then `26 piece(s) of sound in another format left out`, `sound decoded: 0 samples`. Cause: the sound was set up from the stream's parameters; with implicit PS they say one channel, and the decoder gives two. Fix: the first decoded frame's format is taken (K238 above). Proof: run 2, every sample as the host's, played in step.
2. **usbaudio's 10 ms lead began every sound with an underrun.** Evidence: usbaudio64-test's first run, `underruns: 1/1/1` and `lead 20 ms, 1 underrun(s) ... lead at most 20 ms` on each short sound (0/0/0 with the old 20 ms lead, k239-lead-1's entries). Cause: QEMU's `usb-audio` takes the first batches into a buffer of its own at once, so the controller answers them faster than they play and nothing is in flight for a moment; the HD Audio driver has the same start grace for the same reason (`hda::START_GRACE_MS`). Fix: the first 100 ms played are not counted (`Lead::underrun` says whether it counted). Proof: the host test's grace checks (two mutants of it caught), and usbaudio64-test after it (above).
3. **The loaded-machine check did not prove the priority.** Evidence: a boot mutant, `AUDIO_PRIORITY` 0 in init, built and booted: `soundlag busy` said `0 underrun(s)`, lead at most 12.7 ms. Cause: the fair scheduler runs a thread that wakes for a moment (the mixer, the driver) before ones that spin. Fix: none to the code; the test's comment, this entry and the row say what it checks (the sound whole on a loaded machine) and not more.

**Not this branch's:** audioextra64-test failed both runs on its paced clicks - `a paced click 22.9 ms ahead of the card: not under 15` (run 2: clicks 13-20 at 20.7-22.9 ms after one underrun grew the HD Audio lead) and `DELAY's error over 3 ms`, the first run also its MIDI note, at a host load of 21. The clicks come before `soundlag busy` and go through hda, the mixer and soundlag's `clicks`, none of which this branch changed (audio-rest-1's hda changes are in the tree; audio-k239-k242-1's own entry records the same failure on a loaded host). audio64-test and audioswitch64-test failed once on the same loaded host (a 960-byte longer mix; a 30 ms 600 Hz blip before hda's first tone) and passed when run again on the same tree.

## What is still missing

- **K239:** the key-to-sound time (a key pressed to its click heard) is still not measured; vsound's device holds up to 20 ms, not 10, for QEMU's back ends; usbaudio's 10 ms lead on a real controller and a real speaker, and the loaded-machine figure on a real PC, are for the real-PC list.
- **K237:** if the log-in itself ends without its session's end (a crash), the machine's volume stays the user's until the next log-in, which keeps it as the machine's. Another user at the console could write someone else's `user.NUMBER.volume` (a volume, no more).
- **K238:** nothing of the row's; no HE-AAC encoder, low-power SBR or downsampled mode (m8-small-1's list).

## Testing note

Automated: `cd usb && cargo test --release` (`a_lead_grows_with_underruns_and_steps_back_after_steady_playing`), `cd vsound && cargo test --release`, `cd users && cargo test --release` (`volume_tests`), `make vplay-test`; `make usbaudio64-test`, `make audioswitch64-test`, `make aarch64-sound-test`, `make audioextra64-test` (its `soundlag busy` line), `make users64-test`, `make video-codecs64-test`, `make audio64-test`, `make quickboot64-test` (passed at the end: the shell in 2.446 s, KVM).

| Type | You should see |
|---|---|
| `soundlag busy` (on a PC, with music playing too: `play song.flac &` first) | `soundlag: busy: 4 thread(s) spun N round(s) at the default priority over 3000 ms; the sound's lead at most L ms, U underrun(s)` with U 0 or a few |
| A USB speaker or headset: `sound use usbaudio`, `beep 440 2000`, then `soundlag` | `[usbaudio] played ... lead 10 ms, 0 underrun(s), 0 missed, lead at most 10 ms` (under QEMU the lead may grow to 20, and steps back after 5 s of sound) |
| An ordinary user logs in, `volume 30`, `exit`; an administrator logs in, `volume`; `exit`; the user again, `volume` | the administrator hears the machine's volume, the user their 30 (`[settings] user.NUMBER.volume=30` in the log) |
| `vplay film.m4v` with HE-AAC v2 sound (internet radio recordings, many podcasts' videos) | `[vplay] ...: sound: 44100 Hz, 2 channel(s) as decoded (the film said 44100 Hz, 1)`, then the film with its sound in stereo |
| On the AArch64 `virt` machine (`make run-aarch64` with `-device virtio-sound-device`): `beep` | `[vsound] played ... 0 underrun(s)`, and the sound starting about 10 ms sooner than before |

Reviewed: the whole diff read as a reviewer would. usbaudio: the played count added only for frames of this sound the bus answered (the last sound's in flight at START are `echo_stale`, not counted), LATENCY's lead never past its longest (decode's rule), the constants asserted equal to hda's at compile time. vsound: the recording's 10 ms periods kept apart (`PERIOD_IN_MS`), `PERIOD_MAX` still the largest of either, the DMA slots unchanged. soundlag: the spinning threads told to stop and joined on every path, including a failed sound. users::volume: no value copied unread; `MACHINE` outside volumed's prefix (a test asserts it). login.rs: every channel closed on every path, each wait bounded (2 s), the end-of-session writes after the session's programs ended, a failure said and not fatal. vplay: a reformat only before anything was taken (the ring empty, the thread waiting), the thread joined before its lock is destroyed, its piece buffer made again at the new size by the new thread, a failed reformat leaves `has_sound` 0 and `sound_take` then returns before touching the ring or lock. Found and fixed: bugs 1 and 2 (by boots), the surviving `frames()` mutant (a test added), and a guard missing in `sound_take` after a failed reformat (would have used a destroyed lock; added before any boot).
