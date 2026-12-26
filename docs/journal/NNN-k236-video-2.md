# k236-video-2 (M8, K236): the film's sound in `vplay`, the sound's clock the master; one player for every film; seeking and resizing

*Journal entry · TheJat-WSL, 2026-12-25. From k236-video-1 (TheTaaJ 7f2d0c3cb, TheKernel 35324a24). TheTaaJ: libc (new: include/taaj/audio.h, src/audio.rs), ports/ffmpeg (vplay.c, vplay.h, vplay-test.c, UPSTREAM; new: vplay-fuzz.c), tools/build-ffmpeg.sh, the Makefile (vplay-fuzz), user/manifests/vplay.manifest, docs/items/era-19.md. TheKernel: kernel64/scripts/video-codecs-test.sh.*

## What was there first

- **The row** (docs/items/era-19.md, K236): k236-video-1 (unmerged) gave H.264 and VP9 through FFmpeg 9.1's own decoders; "left there: the film's sound, one player with `video`, AArch64 NEON, hardware decoding".
- **k236-video-1's journal** lists this step's work: no sound; `video` points at vplay but does not start it (that needs a right to start programs); no seeking; the window keeps the film's size; no fuzz target.
- **Branches:** `origin/k236-video-1` is the only unmerged one (`git log origin/main..origin/k236-video-1`: its one commit); `k236-1` and `video-1` are merged. No branch has the films' sound. This branch is built on k236-video-1.
- **How `video` plays sound** (user/src/bin/video.rs): `taaj::audio::Audio` - a stream of the audio service's (`mixer`, K47), START, then SAMPLES as they come in the file, the service keeping it at the card's pace. Its frames are timed by the monotonic clock, not the sound.
- **The audio service from C:** nothing. libc had taaj/window.h, image.h, font.h and others, no sound.
- **The audio service's pace** (user/src/bin/mixer.rs, read, not changed): a SAMPLES is answered at once while the stream's queue holds less than `QUEUE_MOST` (40 ticks of 48 kHz: 400 ms), else held until the card has taken some. The card's lead is `hda::LEAD_MS` (10 ms), the sum goes in 5 ms blocks. LATENCY (k239-lead-1) gives the driver's lead and underruns.
- **MaK-WSL's lanes:** K239/K242 (latency, surround) and K240 (switching) own the mixer, the HD Audio player and the audio IDL. This step uses the client side only (`taaj::audio::Audio`'s existing requests); nothing of theirs is changed.

## What I chose, and why

- **The decoders: FFmpeg's own** aac, opus, vorbis, pcm_u8 and pcm_s16le, added to the same static build (LGPL, no outside library). TheTaaJ has Rust decoders of AAC, Opus and Vorbis, but joining them to vplay would put three decoders into libc.a (every C program's), and each needs its container's setup handed across from FFmpeg's demuxers (AudioSpecificConfig, OpusHead, Vorbis's three laced headers). FFmpeg's decoders take the demuxer's packets and extradata as they come, and are fuzzed upstream together with those demuxers. configure makes the opus decoder depend on libswresample, so that library is built too (LGPL as well); vplay does not call it: it makes the samples 16-bit itself (vplay.h, host-tested).
- **The audio service from C: libc's taaj/audio.h**, a small binding of `taaj::audio::Audio` as taaj/window.h binds `Window`: open, start, samples (in whole frames: a frame is never split between two requests), drain, stop, latency, close. Two threads may call at once (one waiting in samples, another stopping it): every request has its own answer channel, so it needs no lock.
- **The clock: the sound's.** The audio service has no "position" request, and the mixer is MaK's. But its pace is a clock: when a SAMPLES was held, the queue was at its most, so what was sent less that depth has been heard. vplay's sound thread times each send (vplay.h `vplay_aclock`): a send that waited is a fix; between fixes the clock runs on the monotonic one, never past what was sent while more is to come (an underrun holds it). The depth is measured once, at the first wait after 200 ms were sent (what was sent less what the monotonic clock says was heard since the first send), plus the driver's lead from LATENCY, which that count took as heard. Later fixes move the clock at most 1 ms each: a send that waited for another reason (a busy machine) barely moves it, and the card's own rate against the monotonic clock is still followed.
- **One player: vplay plays AVI too** (FFmpeg's avi demuxer and mjpeg decoder, and PCM), rather than `video` starting vplay: starting a program needs a right `video` does not have, and vplay's manifest stays at windows, audio and reading files. `video` is unchanged: it is the small Rust player on every disk, while vplay is built only where clang and the FFmpeg download are (as NetSurf is).

## What changed

- **libc: `include/taaj/audio.h`, `src/audio.rs`** (above). Errors as errno: ENOENT (no card, or no "audio" right), EBUSY, ENOTSUP, EAGAIN, EINVAL, EIO.
- **vplay** (ports/ffmpeg/vplay.c):
  - **Sound.** The film's best audio stream is decoded on the main thread between pictures and made 16-bit interleaved (`vplay_interleave`: u8, s16, s32, float, double, planar or not; more than 8 channels, the first two) into a ring of a second; a thread sends it to the audio service 20 ms at a time. More is demuxed while the ring holds under 150 ms. The video packets demuxed meanwhile (the sound runs about half a second ahead of the ear) wait compressed in a queue until their decoding, not as decoded frames.
  - **Sync.** Each decoded frame is decided against the sound's clock (`vplay_decide`): shown at its time, waited for (at most 5 ms at a time, the sound and the window looked at between), or passed over when a whole frame-time late. The first frame after a start or a seek is shown at once. A film whose sound ends first goes on by the clock past the sound's end; a card that fails mid-film leaves it on the monotonic clock from where the sound was.
  - **Measured and said:** the clock's depth (`the sound's clock: 421.9 ms ahead of the ear (the card's lead 10.0 ms)`); at the end the samples sent, underruns (LATENCY), how far each shown frame was from the sound's clock (average and most), and how the sound ended against the frames' time: the drain's answer against the last frame's time plus the sound left after it.
  - **AVI:** Motion JPEG frames (4:4:4, 4:2:2 or 4:2:0, JPEG's full range) are drawn by `vplay_draw` (any of those, limited or full range); 8 and 16-bit PCM sound.
  - **Keys:** Left and Right ten seconds back or on (`vplay_seek_target`: not before the start, past the end it stays), the demuxer seeking to the keyframe at or before the target; both decoders emptied, the sound stopped and started again. Space pauses: the sound is stopped (what was queued is dropped), and playing again seeks exactly to where it paused (frames and samples before that decoded but not shown or heard). Escape stops.
  - **Resize:** the film is drawn as large as fits, larger or smaller, its proportions kept, in the middle, black bars around (`vplay_place`); the last frame is kept to draw again.
  - **`-c`** also decodes the sound and prints its sample count, MD5, peak and rms.
- **build-ffmpeg.sh, UPSTREAM:** the decoders above, their parsers, the avi demuxer, libswresample. Still LGPL 2.1 only (configure's line checked). vplay is 5.6 MB on x86_64.
- **vplay.manifest:** `uses audio`.
- **`make vplay-fuzz`** (ports/ffmpeg/vplay-fuzz.c): vplay.h under libFuzzer, AddressSanitizer and UBSan with the host's clang: pictures of any size, subsampling and line sizes drawn at any place (no read outside the planes, no write outside the place), `vplay_place` (inside the window, one side filling it, the proportions within a pixel), samples of every kind and channel count, the clock through any sends (never before its start, never past what was sent, never not a number), seek targets and decisions. fuzz/'s targets are Rust (tools/fuzz.sh); this one is C, so it has a target of its own.
- **video-codecs64-test** (TheKernel, video-codecs-test.sh) now boots with QEMU's Intel HD Audio card writing to LOG.wav, and five more films made on the host: sound-aac.mp4 (H.264 High 640x360, 6 s, AAC 48 kHz stereo, 440 Hz), sound-opus.webm (VP9, Opus, 660 Hz), sound-vorbis.mkv (H.264 Main, Vorbis 44.1 kHz, 880 Hz), test-clip.avi (tools/make-test-avi.py's, `video`'s film) and seek.webm (30 s, a keyframe a second, Opus). Each sound film: `vplay -c` frames and sound as the host's; then played in a window to its end - every frame shown or passed over, every sample sent, frames within 40 ms of the sound's clock on average and at most, the sound's end within 40 ms of the frames' time (less the 50-60 ms the driver's drain waits for the codec's buffer: user/src/bin/audio.rs's CODEC_BUFFER, 8192 bytes, at 16-bit 48 kHz 43 ms, waited as 6 ticks from a tick under way), and the recording holding each film's tone for its length. seek.webm: Right, Left, space twice, Escape.

## Results

| Check | Result |
|---|---|
| `make video-codecs64-test` | passed (the second run; the first failed only at the end-of-sound bound, before the drain's tail was allowed for: bug 1) |
| the frames, as k236-video-1 | h264-high.mp4 50, vp9.webm 50 (and libvpx), h264-main.mkv 25: all the host's |
| the sound films' frames | sound-aac.mp4 150, sound-opus.webm 75, sound-vorbis.mkv 75, test-clip.avi 30: all the host's |
| their sound, decoded (`-c`) | AAC 288000 samples, Opus 144000, Vorbis 132300: the host's count, peak and rms (the MD5s differ: the float decoders' SIMD paths, guest against host); test-clip.avi's PCM 66150 samples, MD5 the host's |
| sound-aac.mp4 played, 6 s | 150 frames shown, 0 passed over; 288000 samples sent, no underrun; frames 0.6 ms from the sound's clock on average, 2.0 ms at most; the sound ended 40.0 ms after the frames' time, of which the drain's tail is 50-60 ms |
| sound-opus.webm | 75 shown, 0 passed over; 0.6 ms average, 2.9 ms most; ended 55.7 ms; 1 underrun |
| sound-vorbis.mkv | 75 shown; 0.5 ms, 1.5 ms; ended 48.2 ms; no underrun |
| test-clip.avi (vplay, `video`'s film) | 30 shown; 0.5 ms, 1.1 ms; ended 56.3 ms; 1 underrun |
| the clock's depth, measured | 421.9-428.6 ms over the five films: the mixer's 400 ms queue, the card's 10 ms lead and 5 ms block predict 415 |
| the recording (QEMU's WAV) | 440 Hz for 9134 ms (6 s + 3 s), 660 Hz for 3000 ms, 880 Hz for 3010 ms |
| seek.webm | Right at 59 ms to 10059 ms, first frame the keyframe at 10000 ms; Left to 85 ms, from the keyframe at 0; paused at 87 ms, played again, Escape stopped it |
| the first run's numbers | the same within a millisecond or so (frames 0.6-1.1 ms on average, 1.6-11.7 ms at most; ended 49.1-55.1 ms) |
| `make aarch64-video-codecs-test` (QEMU TCG, plain C) | passed: every film's frames the host's, the four sound films' sound the host's count, peak and rms (test-clip.avi's every sample) |
| `make video64-test` (`video`, unchanged) | passed: 30 frames shown, 0 passed over; the film's sound recorded |
| `make quickboot64-test` | passed (the shell in 2.022 s, KVM) |
| `make audio64-test` | failed twice, the same way: the two mixed beeps (`beep 440 3000 & beep 1000 300`) played 578880 bytes, not 576000 - 15 ms more, with 2 underruns in that sound and the lead grown to 30 ms. Not this branch's: beep, play, the mixer and the driver are Rust and unchanged here (bug 2) |
| `make vplay-test` | 116 checks pass (37 before) |
| `make vplay-fuzz` | 5.7 million inputs in 60 s, no crash |
| `cd servicefile && cargo test --release` | all pass |

So against the card's own drain the sound ends between 20 ms before and 6 ms after the frames' time in these runs (40.0-56.3 ms less the 50-60 ms tail), well inside the 40 ms asked for; if anything the clock is a little behind what is heard (frames a few ms late). The per-frame distances only say vplay showed each frame when its clock said; the end measure is the one from outside vplay's own model, and the measured depth agreeing with the mixer's constants within 7-14 ms is the other.

## Mutants (by hand, each alone, then restored)

- **vplay.h, 18**, against `make vplay-test` (copies in the scratch directory, the file itself untouched). All 18 caught, 2 only after checks were added:
  - the decisions: an exact seek's skip by < for <=; before the clock runs, every frame shown instead of waiting;
  - the clock: clamped at what was sent even after the sound ended; never clamped; every send taken as a fix; the depth measured before 200 ms were sent; fixes without the 1 ms limit; the limit one way only;
  - seeking: the end by > for >=; no floor at 0;
  - placing: not centred;
  - samples: planar read as packed; float truncated, not rounded; 10 channels kept, not 2; u8 without its offset;
  - drift: signed, not a distance;
  - drawing: chroma rows not shifted (survived: every check had shift_y 0 or a neutral second row; a 4:2:0 picture with coloured second rows was added), the full-range red coefficient as limited range's (survived: the checks were saturated colours; unclamped values were added).
- **vplay-fuzz, 1:** `vplay_place` off centre by a pixel: the fuzzer stopped on it ("written outside its place") within the minute.

## Bugs

- **1. The end-of-sound bound counted the driver's drain tail as drift** (the test's, found in the first run). sound-aac.mp4's sound "ended 49.1 ms from the frames' time" with every frame within 1.6 ms of the clock, and all four films 49-55 ms. The driver's DRAIN (user/src/bin/audio.rs) answers only after the ring has played *and* the codec's buffer has played out on silence: CODEC_BUFFER, 8192 bytes, at 16-bit stereo 48 kHz 43 ms, waited as 6 ticks. So the drain's answer comes 50-60 ms after the last sample is heard. Fix: the bound is -40 to 40 + 60 ms, said in the test. Proof: the second run passed, the numbers as the first.
- **2. Underruns while a film plays, and audio64-test's mixed beeps** (not fixed here: the mixer and driver are MaK-WSL's K239/K240). sound-opus.webm and test-clip.avi each had one underrun in the second run (the driver's lead then 20 ms), sound-opus.webm one in the first; vplay's stream queue was full (its sends were waiting). The recording still holds each tone whole (660 Hz 3000 ms). The test says an underrun but does not fail on it. audio64-test failed twice on this branch at its byte count of the two mixed beeps: 578880, not 576000, the driver saying "2 underrun(s) ... lead 30 ms" for that sound - the extra 2880 bytes are 15 ms, the silence the underruns left. Nothing that test runs is changed here (beep, play, record and player are Rust; libc's new taaj/audio.h is used only by vplay). Whether it fails on main under this host's load (14 lanes building and booting) is not checked here; for K239 (k239-lead-1 brought the card's lead down to 10 ms).

## Limits, and what is left

- **`video` stays** as the small player on every disk; vplay is the one player where it is built (clang and the FFmpeg download). A disk image carrying vplay by default is a step of its own.
- **Resizing is not boot-tested:** QEMU's keys cannot drag a window's edge. `vplay_place` is host-tested and fuzzed; vplay logs `the window resized to WxH: the film drawn at ...`.
- **The clock's depth is learned from the service's pace**, not asked: a mixer whose queue changed size would be learned again at the next start, but a service that never holds a SAMPLES (no back-pressure) would leave vplay on the monotonic clock from the first send.
- **Pause drops the queued sound** and seeks back to the paused time on playing again: a short decode from the previous keyframe.
- **AArch64** is still FFmpeg's plain C; hardware decoding waits for K217.

## Testing note

| Type / do | You should see |
|---|---|
| `make video-codecs64-test` (first run builds the host's FFmpeg into host-tools/, about 3 minutes, and FFmpeg for TheTaaJ, about 3 more) | k236-video-1's lines, then for each of sound-aac.mp4, sound-opus.webm, sound-vorbis.mkv and test-clip.avi `all N frames as the host's; its sound ... samples ...`, then `... played with its sound: N frames shown, 0 passed over; frames shown 0.6 ms from it on average, ...`, `the recording: 440 Hz for ... ms, ...`, `seek.webm: Right to ... ms (from the keyframe at 10000 ms), Left to ...`, `video-codecs64-test passed` |
| `make aarch64-video-codecs-test` | the same `-c` lines for every film (no window, no card), `aarch64-video-codecs-test passed` |
| In `make run64`, with an MP4, WebM, MKV or AVI film with sound copied onto the disk: `vplay FILM` | the film in a window with its sound; Right and Left jump ten seconds, space pauses, Escape stops; dragging the window's edge keeps the film's proportions, black bars around |
| `make vplay-test`, `make vplay-fuzz` | `vplay-test: all passed`; `vplay-fuzz: no crash in 60 s` |

Automated: `make vplay-test`, `make vplay-fuzz`, `make video-codecs64-test`, `make aarch64-video-codecs-test`.
