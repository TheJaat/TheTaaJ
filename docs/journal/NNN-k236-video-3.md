# k236-video-3 (M8, K236): vplay on the run disks; pausing keeps the sound; a progress bar and subtitles; FFmpeg's NEON on AArch64

*Journal entry · TheJat-WSL, 2026-12-25. From k236-video-2 (TheTaaJ 17d275f14, TheKernel 486c553d). TheTaaJ: the Makefile (VPLAY, put-vplay, vplay-run64-test), ports/ffmpeg (vplay.c, vplay.h, vplay-test.c, vplay-fuzz.c), tools/build-ffmpeg.sh, docs/items/era-19.md. TheKernel: kernel64/scripts/vplay-run-test.sh (new), video-codecs-test.sh.*

## What was there first

- **The row** (docs/items/era-19.md, K236): k236-video-1 and -2 unmerged; "left: AArch64 NEON, hardware decoding, `video` itself still the small AVI player on every disk (vplay needs clang and the FFmpeg download)".
- **k236-video-2's journal**, its Limits: no disk carries vplay by default ("a step of its own"); pause drops the queued sound and seeks back on playing again; AArch64 is FFmpeg's plain C; hardware decoding waits for K217.
- **Branches:** `origin/k236-video-1` and `origin/k236-video-2` are unmerged (`git log origin/main..origin/k236-video-2`: their commits); `k236-1` and `video-1` are merged. No branch has any of this step's work. This branch is built on k236-video-2.
- **How programs reach the run disk** (Makefile, run-disk): `put-signed-program` into /bin, listed in /bin/signed by `sign-run-disk`; NetSurf, also a download-and-clang port, goes on only if built already (`NETSURF=1` builds it). A program's manifest is built into the shell by name (user/manifests/list.rs): vplay's has windows, audio and the files to read.
- **The audio service** (user/src/bin/mixer.rs, MaK-WSL's K239/K240): no pause and no position request; STOP drops the stream's queue. Not changed here: everything below is on vplay's side.
- **The font code for C:** libc's taaj/font.h (k235-fonts-1), what NetSurf draws with.
- **Hardware decoding** waits for MaK-WSL's K217; not touched.

## What I chose, and why

- **vplay on the run disks by default, a failed build not fatal.** `make run64`'s disk, the stick (`RUN_DISK_BOOT=yes`, so what `install` copies) and run-aarch64's build vplay and put it in /bin, signed, wherever clang and lld are - not only when built already as NetSurf is: films should play on the machine one uses. FFmpeg's source is a download, so a build that fails (no network) leaves vplay out with a line saying so, and `video`, the small Rust AVI player on every disk, stays the player there. `VPLAY=no` leaves it out on purpose; an old /bin/vplay on a kept disk is then taken off. The tests' 16 MiB disks are left as they are: vplay is 6 MB.
- **Pausing keeps the sound by keeping a copy, not by a new request.** The service's STOP drops its queue (about 0.4 s), and the mixer is MaK-WSL's. So vplay keeps what it took for the card since the clock's start (a history of a second) and, on a pause, works out from its clock how much of it the ear had not heard (`vplay_replay`): that much goes back in front of the samples still to send, to be sent first on playing again, and the clock starts again at the film time of its first sample (`vplay_pause_position`). Nothing is decoded again and nothing seeks: the picture decoder's state, the queued packets and the next frame stay as they were. If the history did not hold it all, vplay falls back to k236-video-2's exact seek.
- **The bar is drawn over the film, not beside it:** the window stays the film's size. It shows while paused and for 3 s after a key, a seek or the pointer moving, and a click on it goes to that share of the film. Left and Right were there already (k236-video-2).
- **Subtitles: SubRip only, from a file.** `vplay -s FILE.srt`, or the film's name with .srt beside it. Read by vplay.h (host-tested and fuzzed), drawn with taaj/font.h in white with a dark shadow, wrapped to the window. Subtitle streams inside MKV/MP4 (FFmpeg's subrip, mov_text and ass decoders) and SSA styling are not done.
- **AArch64: FFmpeg's own NEON assembly, unchanged.** clang's integrated assembler takes FFmpeg's GNU-syntax .S files through taaj-cc; configure enables NEON, dotprod, i8mm, SVE and SVE2. Only NEON runs unless the CPU says otherwise: the extensions are chosen at run time from AT_HWCAP, and TheTaaJ's kernel never reports SVE (it saves no SVE state: kernel64/src/aarch64.rs, hwcaps).

## What changed

- **The Makefile:** `VPLAY ?= yes`; run-disk and run-aarch64-disk depend on `vplay64-for-disk` / `vplay-aarch64-for-disk` (build-ffmpeg.sh, a failure only said) and call `put-vplay`; `make vplay-run64-test` (in test64's list).
- **vplay-run-test.sh** (TheKernel, new): makes a run disk with run-disk exactly as for a user, at build/vplay-run64.log.disk, and checks /bin/vplay is there and named in /bin/signed, and /bin/video too. The host's FFmpeg makes clip.mp4 (2 s, 320x180 H.264 Main, AAC 48 kHz, 440 Hz) in /films. The boot: `video films/clip.mp4` points at vplay; `vplay films/clip.mp4` plays it to the end with its sound - every frame shown or passed over, every sample sent, the frames within 40 ms of the sound's clock - and QEMU's recording has the tone.
- **vplay (ports/ffmpeg/vplay.c):**
  - **Pause:** the sound thread copies each piece it takes into the history before sending it (`history_add`; `taken` counts it); space holds the thread, stops the card, waits out a send under way, and puts the unheard part back in front of the ring (`sound_hold`); playing again starts the card and lets the thread go (`sound_resume`) - with no sound left at all, the clock runs on from the paused time (`vplay_aclock_run_on`). The log: `paused at P ms (the sound kept: K ms queued, to play first)`, `playing again from P ms`, `the first frame after the pause: T ms, D ms from the clock`. Samples sent twice are counted once in `sound played`.
  - **The bar:** filled for the part played, the time beside it (`1:05 / 4:30`); `the bar shown at M:SS of M:SS (F of W pixels)` once a showing. A left click within 28 px of the window's foot seeks there (`vplay_bar_seek`).
  - **Subtitles:** `-s FILE`, or FILM.srt; at most 4 MiB; `subtitles: N cue(s) from FILE`, and `subtitle K shown at T ms: ITS FIRST LINE` when a cue first shows. Tags (`<i>`, `<font ...>`, `{\an8}`) left out; lines wrapped with taaj_font_split to nine tenths of the window, stacked above the foot (above the bar when it shows), the size a sixteenth of the window's height (12-40 px).
- **vplay.h:**
  - `vplay_replay`, `vplay_pause_position`, `vplay_aclock_run_on` (above);
  - the clock's depth measured from the last send before which the card could have run dry (`origin_ms`, `origin_sent`), and its next fix taken whole after a send finds the clock at all that was sent (`snap`) - bugs 1 and 2;
  - `vplay_bar_fill`, `vplay_bar_seek`, `vplay_time_text`, `vplay_expand` and `vplay_blend` (a colour laid over a window pixel of any format);
  - `vplay_srt_time`, `vplay_srt_line`, `vplay_srt_parse`, `vplay_srt_at`, `vplay_srt_clean`.
- **build-ffmpeg.sh:** AArch64 `--enable-asm --enable-neon` instead of `--disable-asm`.
- **video-codecs-test.sh:** two more things made on the host: pause.mp4 (4 s, H.264 Main, AAC, 1000 Hz) and seek.srt (three cues, CR LF, a tag, two lines in one). seek.webm must show cue 1, then cue 2 within its time after Right, never cue 3, and the bar ten seconds in after the key. pause.mp4 is paused once its clock is measured and played again: the sound kept (at least 100 ms), no seek, the first frame after it the next one and within 40 ms of the clock, every frame and every sample once to the end, in step as the other films, and its 1000 Hz in the recording for 4 s within 150 ms.

## Results

| Check | Result |
|---|---|
| `make vplay-run64-test`, twice | passed both times: the run disk made as for a user (167 programs in /bin/signed, vplay among them), `video films/clip.mp4` pointing at vplay. The first (parts 1 and 2's vplay): 50 frames shown, 0 passed over, 96000 samples, frames 0.6 ms from the sound's clock on average and 1.3 ms at most, the sound ended 49.7 ms from the frames' time, 440 Hz for 2004 ms. The second (this branch's last vplay): 47 shown, 3 passed over, 96000 samples, 2.8 ms on average, 26.7 ms at most, the sound ended 113.8 ms from the frames' time (bug 3: the test does not bound the end), 440 Hz for 1895 ms |
| `make video-codecs64-test`, the sixth run (all of this branch) | passed: every film's frames and sound the host's as before; the four sound films in step, frames 0.6-0.7 ms from the clock on average, 1.1-2.2 ms at most, the sound ending 42.0-56.2 ms from the frames' time (the drain's 50-60 ms tail in it); the depth measured 419.9-430.6 ms |
| pause.mp4 (that run) | paused at 57 ms; 428 ms of the service's queue kept and sent first; played again from 57 ms, no seek; the first frame after it 80 ms, 0.5 ms from the clock; 100 frames shown, 0 passed over; 192000 samples sent, each once; 1000 Hz for 4004 ms in the recording (4000 ms of it in the film); in step 0.7 ms on average, 2.1 at most, ended 50.5 ms |
| seek.webm's pause (that run) | paused at 92 ms, 406 ms kept; the first frame after it 120 ms, 0.8 ms from the clock |
| seek.webm's subtitles and bar | `subtitles: 3 cue(s) from seek.srt`; cue 1 at 0 ms, cue 2 at 10000 ms after Right ("After the seek", its `<i>` left out), cue 1 again after Left, never cue 3; `the bar shown at 0:10 of 0:30 (56 of 170 pixels)` after Right, `0:00 of 0:30` on the pause |
| the runs before it (see bug 3) | 1: failed at sound-vorbis.mkv (depth 201.8 ms, the sound ended 179.3 ms from the frames); 2: sound-aac.mp4 (an underrun; ended 170.7 ms); 3: sound-vorbis.mkv (depth 362.1 ms, an underrun; 118.7 ms); 4: test-clip.avi (depth 203.2 ms, 2 underruns; 174.8 ms), pause, subtitles and bar already as above; 5: every film in step (ended 51.9-77.1 ms), failed only at the test's own pause.mp4 tone measure (bug 4) |
| AArch64 speed, QEMU TCG (cortex-a72, 2 CPUs), 6 decodes of each film each way in four alternating boots, 2 threads | speed.mp4 (H.264 High 640x360): plain C 160.6-222.0 frames a second (median 185), NEON 147.8-222.7 (median 206); speed.webm (VP9): plain 153.4-211.8 (median 174), NEON 90.5-291.0 (median 219). The whole films' MD5s the same both ways. Under TCG, NEON instructions are emulated by helper functions, so this says little of a real CPU, where FFmpeg's NEON is several times plain C; the host's load (average 18-60 during these boots) spread every number |
| `make aarch64-video-codecs-test` (NEON, configured afresh) | passed: every frame of the three films and the four sound films the host's, their sound the host's count, peak and rms (test-clip.avi's every sample); speed.mp4 111.1, speed.webm 293.9 frames a second (TCG) |
| `make video64-test` (`video`, unchanged) | passed: 30 frames shown, 0 passed over; the film's sound recorded |
| `make gui64-test` | passed |
| `make audio64-test` | passed (it failed twice on k236-video-2, bug 2 there: the mixed beeps' byte count; nothing it runs is changed here): every sound heard, ahead of the card 7-11 ms on average |
| `make quickboot64-test` | passed (the shell in 5.531 s, KVM, on the loaded host) |
| `make run-disk VPLAY=no` on a copy of the run disk vplay-run64-test made | `no vplay (VPLAY=no): video plays AVI films`; /bin/vplay taken off, /bin/video there, 166 programs signed |
| `make vplay-test` | 203 checks pass (116 before) |
| `make vplay-fuzz` | 3.8 million inputs in 60 s, no crash (4.7 million before the clock's last changes) |
| `cd servicefile && cargo test --release` | not needed: no .service or .manifest changed |

The pause's accounting is exact by construction: the samples counted as sent equal the film's 192000 though 428 ms of them went to the service twice. The recording's 4004 ms against the film's 4000 is the few ms between reading the clock and the STOP reaching the service (Limits).

## Mutants (by hand, each alone, then restored)

- **vplay.h, 16**, against `make vplay-test` (copies in the scratch directory, the file itself untouched). All 16 caught, 4 only after checks were added:
  - the pause: `vplay_replay` truncating instead of rounding (survived: every check's fraction rounded the same way; 1000 - 400.4 added), the history's bound by >= for >, `vplay_pause_position` without the replay, `vplay_aclock_run_on` not running on;
  - the clock: the depth's origin never moved after a dry queue (the stall check failed on 8 counts), no snap after a dry queue (the underrun check, 4);
  - the bar: `vplay_bar_fill` without its guard before the start (survived: -5 ms truncated to 0 anyway; -5000 added), a click past the end to the end itself, the time's minutes not modulo 60;
  - subtitles: 60 seconds taken as a time (survived: the cue it was in was dropped for its end; a cue ending at :60 added), the first holding cue instead of the last, SSA's `{...}` kept, the CR kept, a cue ending before its start kept;
  - the blend without rounding (survived: every check's value divided exactly; 1 at alpha 128 added), the channel's expansion without its bits repeated.

## Bugs

- **1. The clock's depth counted a dry card as heard** (found reading run 1, fixed in vplay.h, host-tested). The depth was what was sent less what the monotonic clock said was heard since the first send. If vplay's sound thread is held up after its first sends (its ring empty while the first frames decode, or a busy machine) the card runs dry, and the silent time counted as heard: the depth came out short and the frames ran early by as much, to the film's end. Now it is measured from the last send before which everything sent could already have been heard. Proof: `depth_after_stall` (stalls of 0-600 ms after 40 ms sent: the depth 395-425 ms, the clock within 2 ms of the ear); without the fix the same check fails on 8 counts.
- **2. After the card ran dry mid-film, the clock took seconds to come back** (found reading run 2, fixed, host-tested). While sends are taken at once the clock is held at what was sent; after a dry spell it then ran ahead by up to the queue's 0.4 s, and fixes move it 1 ms each. A send that finds the clock at everything sent now marks the next fix to be taken whole. Proof: `after_underrun` (300-900 ms hold-ups: within 2 ms after the first waited send); without it, 4 failures.
- **3. The driver's underruns and a late card on this loaded host put frames out of step** (not fixed: the audio service's; for K239/K240). Runs 1-4 each failed on one sound film, a different one each time, its sound ending 118-180 ms after the frames' time, with the frames within a few ms of vplay's own clock: the clock itself was off. In runs 1 and 4 the depth was measured about 220 ms short (201.8, 203.2 ms against 420-430 for every other film); in runs 2-4 the driver reported underruns in that sound (`lead 20-30 ms, 1-2 underrun(s)`). The host's load average was 18-60 through these runs (14 lanes). Neither is visible to a client: the service holds a send while its queue is full whatever the card does, and has no position request, so a card started late or a driver that ran dry is silence the clock counts as heard. Bugs 1 and 2 are the cases vplay can see (its own thread held up); these are not. Run 6 passed with every depth 420-431 ms. A "frames played" answer from the audio service would end the guess; k236-video-2's bug 2 (underruns while a film plays) is the same driver behaviour.
- **4. The test's tone measure joined two films** (the test's, run 5, fixed). pause.mp4's 1000 Hz was "4229 ms at 969 Hz": QEMU records only while a stream plays, so seek.webm's last sound (stopped by Escape) and pause.mp4's first were one run of mixed pitch. The check now measures with wav-tones.py's `apart` (cut where the pitch changes): 4018 ms of 995 Hz in run 5's recording, 4004 ms in run 6.

## Limits, and what is left

- **Hardware decoding** waits for K217.
- **The clock's start is still inferred.** The service has no position request: the depth is what was sent less what the monotonic clock says was heard, and a card or driver that starts late makes it short (bug 3). A position (or "frames played") answer from the audio service would end that guess; it is the mixer's, K239/K240.
- **The pause repeats a few ms:** the clock is read before the STOP reaches the service, and what the card plays in between (the round trip, a few ms) is sent again.
- **Subtitles:** SubRip files only - not the subtitle streams inside MKV or MP4, not SSA/ASS styling or positions; right-to-left and complex scripts are drawn as taaj/font.h draws them (no shaping here).
- **The bar and subtitles are boot-checked by vplay's log**, not on the screen; the drawing (blending, placing) is host-tested and fuzzed.
- **run-aarch64's disk** gets vplay by the same rule, but was not built here (its tcc, libc++ and git for AArch64 are long builds on this shared host); nor was a failing FFmpeg build tried (the recipe says so and goes on: `|| { rm vplay; echo ... }`).
- **The tests' disks** do not carry vplay (6 MB on 16 MiB disks): the run disks and the films tests do.
- **AArch64's speed** is measured under QEMU's TCG only, on a shared host: see Results. Real hardware is needed for the number that matters.

## Testing note

| Type / do | You should see |
|---|---|
| `make run64` (clang and lld installed; the first time FFmpeg downloads and builds, about 3 minutes) | `run disk` lines as before; no "no vplay" line. In the OS, `vplay FILM` plays an MP4, WebM, MKV or AVI film copied onto the disk |
| `make run64 VPLAY=no` | `...: no vplay (VPLAY=no): video plays AVI films`; `vplay` is not on the disk, `video test-clip.avi` still plays |
| In vplay: space, wait, space | the film stops with the bar along its foot and the time; on space again the sound goes on from the very word it stopped at - nothing heard twice or missed - and the picture with it |
| In vplay: move the pointer; click on the bar | the bar shows for 3 s; the click goes to that point of the film |
| `vplay -s FILM.srt FILM`, or a FILM.srt beside FILM | the subtitles in white at the foot, at their times, wrapped to the window |
| `make vplay-run64-test` | `vplay-run: the run disk's vplay (signed in /bin) played films/clip.mp4: ...`, `vplay-run64-test passed` |
| `make video-codecs64-test` | as k236-video-2's, and `video-codecs: seek.webm: subtitles 1 and 2 shown ...`, `video-codecs: pause.mp4: paused at P ms, K ms of queued sound kept and played first, no seek; ...`, `video-codecs64-test passed` |
| `make aarch64-video-codecs-test` | as before, FFmpeg now with NEON: every frame still the host's |
| `make vplay-test`, `make vplay-fuzz` | `vplay-test: all passed`; `vplay-fuzz: no crash in 60 s` |

Automated: `make vplay-test`, `make vplay-fuzz`, `make vplay-run64-test`, `make video-codecs64-test`, `make aarch64-video-codecs-test`.
