# k242-voice-1 (M7, K242): the microphone's noise suppression and echo cancelling - `record -n` and `record -e`

*Journal entry · TheJat-WSL, 2026-12-24. On night-r5-1 (013c56872), which holds m7-1; voice-1-wip's commit (7de61549a) cherry-picked. TheKernel k242-voice-1 is night-r5-1's f0503891 with one commit: abi (`audio::RECORD_ECHO`) and kernel64/scripts/audio-test.sh. TheTaaJ: hda (new src/voice.rs and src/echo.rs, lib.rs, tests.rs), the `audio` driver (user/src/bin/audio.rs), the client (user/src/audio.rs), `record` (user/src/bin/record.rs). No new crate, no lock file change, no .service or .manifest change, no idl/ change (the audio protocol is not in idl/).*

## Why

K242's row leaves "the microphone's echo and noise cancelling". `record` wrote the microphone's sound exactly as it came, with any fan, hum or hiss in it. Nothing could take out what the speakers put back into the microphone.

## What is built

**`hda::voice`** (no_std, f32: programs are hard float since hardfloat-1):
- **`Fft`**: a radix-2 complex FFT, in place, with its twiddles from `mix::sin`.
- **`NoiseSuppressor`**: spectral noise suppression.
  - Frames of about 20 ms, rounded up to a power of two (256 at 8 kHz, 512 at 16-22.05 kHz, 1024 at 44.1/48 kHz).
  - The frames overlap by half, with square-root Hann windows for analysis and synthesis, so unchanged sound comes back exactly.
  - In each bin, the noise's power follows the minimum of the smoothed power (smoothing 0.7). It falls at once and rises at most about 6 dB a second.
  - The gain is 1 - 8 × noise/power, never below 0.1 (-20 dB). Gains fall smoothly but rise at once.
  - The over-subtraction factor of 8 also covers the minimum tracker's low bias. The values were chosen by a sweep on the voice-like burst test signal: white noise 17-18 dB down, the bursts kept to within 0.2 dB.
  - `clean()` cleans a whole recording in place with no delay.
- **`EchoCanceller`**: an NLMS adaptive filter (step 0.5, normalized by the far-end power). Double talk is detected by Geigel's rule (threshold 0.5), with a hangover of 240 samples. It runs on f32 samples at the microphone's rate.

**`hda::echo`**: the echo canceller wired into the driver.
- **The far end.** Every byte the driver writes into the output ring is also handed to `EchoLink::played`, at its place in the ring's byte count. It is decoded (16-bit, or 24/32 bits in four bytes), its channels averaged, and kept for one second (`HISTORY_MS`) by frame number. Pieces that split a frame are joined. A jump in the count (an underrun's gap) is kept as silence, and a count that goes back starts the history afresh.
- **Lined up by ring position.** At each TAKE the driver reads both positions, one register right after the other (`Player::positions`): the input's bytes written and the output's bytes played. `EchoLink::anchor` turns them into a pair (captured frame c0, played frame p0). Captured frame c is then lined up with played frame `p0 + (c - c0) × out_rate / in_rate`, plus `MARGIN_MS` (5 ms). The sound heard at a moment was played earlier (the codec's buffer, then the room), so the echo always lies behind that point, inside the filter's 100 ms (`ECHO_MS`).
  - Both counts run on one controller's clock, so the first pair is kept.
  - A new pair more than `TOLERANCE_MS` (20 ms) from the kept pair's prediction replaces it (counted in `reanchored`). That happens when the output starts again, or on a host whose two streams drift apart.
- **Resampled.** The lined-up played frame falls between two kept frames, and the far sample is their linear interpolation. The interpolation's error is linear too, so the filter learns it along with the room.
- **Applied.** Each captured channel has its own `EchoCanceller`, all fed the same far end. A sample the canceller leaves unchanged keeps its original bytes. With nothing played, the recording is byte for byte what it would be without the flag.
- `record_request` reads RECORD's payload of five, six or seven bytes. The seventh is the flags; a flag it does not know is refused.

**The protocol** (TheKernel abi): RECORD takes a seventh byte, the flags, with `RECORD_ECHO = 1`.
- Five or six bytes mean no flags, exactly as before, so every old request keeps its layout and meaning.
- The client sends seven bytes only when it asks for a flag: `Audio::record_flags`, with `record_bits` now calling it with 0.
- Drivers from before the flag (vsound, usbaudio), and an unknown flag sent to the `audio` driver, answer BAD_REQUEST (usbaudio answers NO_INPUT, as it does for any recording).
- The mixer passes RECORD through untouched.
- The audio protocol is not one of idl/'s (no audio.idl, nothing in abi.lock), so `make idl-check` has nothing to compare. The change follows abi.lock's rule anyway: append only, and no released layout changes.

**The driver** (user/src/bin/audio.rs):
- It remembers the playing format.
- A RECORD with RECORD_ECHO makes an `EchoLink` (with the playing format, if a sound is playing), and its line adds `, echo cancelled`.
- START tells the link a new sound began. SAMPLES hands it each piece `feed` wrote, at `ring.written - n`.
- TAKE reads both positions, then runs the link over the bytes it answers with. Those bytes start at `taken - n`, which is after any bytes the take gave up as lost.
- RECORD_STOP drops the link.
- A const assert ties `hda::echo::ECHO` and `FLAGS` to `abi::audio::RECORD_ECHO`.

**`record [-n] [-e] FILE MS ...`**:
- `-n` cleans each channel with `NoiseSuppressor` before the file is written, and the line adds `, noise taken down`.
- `-e` asks the driver for RECORD_ECHO, and the line adds `, echo taken out`.
- A driver that refuses the flag gets `record: this card's driver does not take the echo out (-e)`, exit 1.

## Tests

`cd hda && cargo test --release --lib` (3 GB memory cap): 73 tests pass, 30 new in this branch (9 of them in voice-1-wip).
- `voice::tests` (16: voice-1-wip's 9, and 7 added for the mutants that survived):
  - the FFT against direct sums, and its round trip;
  - its smallest size, and sizes that are too small or not a power of two refused;
  - the window: zero at its start, whole at its middle, its squared halves summing to 1;
  - a recording cleaned down to its last half frame;
  - the noise estimate within 15 dB below a white noise's mean bin power, staying there, and scaling 20 dB for 20 dB less noise;
  - a gain rises at once on a tone's first frame and falls by halves afterwards;
  - the far power kept exactly as it slides, between refreshes too;
  - the frame sizes;
  - with no noise, the sound comes back (over 30 dB SNR);
  - steady noise down more than 15 dB at 8, 16 and 48 kHz, with bursts kept within 0.5 dB;
  - a noise that grows by 20 dB is followed within 5 s;
  - echo down more than 25 dB, and less with a filter shorter than the echo;
  - double talk detected, the near voice passed through, the echo still down more than 20 dB afterwards, and the hold released;
  - full-scale input and clicks stay finite;
  - silence from the far end changes nothing, and silence both ways is not double talk.
- `echo::tests` (13):
  - RECORD payloads: old five and six bytes, seven with ECHO or 0; unknown flags, too short and too long refused;
  - shapes from format words;
  - samples round trip exactly, clamp, and round;
  - what is played is kept whatever the pieces (frames split at odd byte counts), with channels averaged;
  - a gap in the ring is kept as silence, a piece inside one frame after a jump, history past a second forgotten, a count going back;
  - one second is kept and no more (the edge frame), a frame not yet played is silence (not its slot's older frame), a small gap after the history has gone round silences only the gap, and a piece starting inside the last kept frame keeps what was kept;
  - **lined up by ring position**: on a ramp, each captured frame finds exactly the played frame `p0 + (c - c0) × 3 + margin`, also before the pair was read; a pair before the sound began gives silence; a reading within the tolerance changes nothing, one outside replaces it; a new sound forgets the pair;
  - the tolerance works both ways and holds at its edge;
  - **resampled**: a 1 kHz tone played at 48 kHz and read at 22.05 kHz is within 0.002 of the tone at each moment;
  - **flag off or nothing played: byte-identical capture**, at 16 bits and at 24 bits in four;
  - without a line-up nothing is taken out, and a recording with no sound playing has no line-up;
  - **end to end**: a 3-tone mix played at 48 kHz stereo 32-bit, fed in 5 ms pieces just ahead of the capture; the echo (46 ms and 58 ms paths) recorded at 16 and 22.05 kHz with positions that jitter by up to two frames: the echo is down 77 dB at 16 kHz and 61 dB at 22.05 kHz in the last second (the test asks for over 20). It never re-lines-up;
  - a near voice louder than the echo comes through within 1.5 dB (measured +0.8 dB, which is the residual echo).
- `tests::both_positions_are_read_together` (hda's simulated controller): None unless both streams run; both counts move on together, in the ratio of the two formats' bytes; `Recorder::taken` advances by what each take returns.
- **Mutants** (hand-rolled: cargo-mutants is not installed): one textual mutation at a time over the non-test code of voice.rs and echo.rs (arithmetic, comparisons, logic, `+=`/`-=`, min/max, true/false, `!`, `%`). Each run is `cargo test --release --lib` in a 3 GB scope with a 180 s timeout per mutant. The numbers are below.
- `cargo clippy --release --all-targets` on hda: no warnings in voice.rs, echo.rs, or the new lines of lib.rs and tests.rs. The older warnings in mix.rs and tests.rs remain.
- `make user64` and `make user-aarch64`: built, no warnings. `make idl-check`: passes. `tools/journal-check.py`: passes. `tools/ready-check.py`: this entry passes, but the check stops on night-r5-1's own `NNN-files-heap-1.md`, which has no `## Bugs` (not this branch's).

**Mutants, in numbers.** First run (before the new tests):
- voice.rs: 132 mutants, 100 caught, 1 timeout (caught), 1 unviable, 30 missed.
- echo.rs: 66 mutants, 60 caught, 6 missed.

After the 7 voice tests and the echo edge tests, the survivors were run again: 19 of the 36 are now caught, and 17 survive. Each survivor is equivalent except one:
- voice.rs (14):
  - the twiddle table's length and `clean`'s capacity (`n / 2` → `n * 2`, ×2; `+`/`*` in the capacity, ×2);
  - `bins` (`n / 2 + 1` → `n * 2 + 1`), vectors that are only longer;
  - the bit reversal's `i < j` → `<=` (a swap with itself);
  - the overlap's `window[hop + i]` → `[hop - i]` (the window is symmetric there);
  - `s < noise` → `<=`, `noise <= 0` → `<`, `power > 0` → `>=` and `self.power > 0` → `>=`: the branches give the same value at the edge;
  - `since += 1` → `-=` and `since >= length` → `>`: the power is summed afresh more or less often, with the same value;
  - **not equivalent**: `k != n / 2` → `n * 2` applies the Nyquist bin's gain twice. That bin alone, gain squared, has no audible effect, so it is left.
- echo.rs (3): `round`'s `x < 0` → `<=` and `p < 0` → `<=` (equal at 0); `first > written + length` → `>=` (the same `written` either way).


## Bugs

1. (voice-1-wip) The first noise tracker ratcheted upward and never came back down. With slow smoothing (0.85) and a slow fall, the smoothed power did not get back to the noise floor in a 300 ms gap, so the estimate rose a little with every burst. The tracker now uses smoothing 0.7 and an immediate fall, with over-subtraction 8 to cover the bias.
2. (voice-1-wip) After silence, bins with no noise were floored to -20 dB, and their smoothed gain then dulled the voice's onset. Bins with no noise heard are now kept whole.
3. The history kept one frame less than a second. `kept` refused the oldest slot still held, an off-by-one in `i + length < written + 1`. Found writing the edge test.
4. The first end-to-end test fed all 4 s of played sound before recording anything. The 1 s history had already forgotten the start, so the echo came down only 6.5 dB. That was the test's fault, not the code's: the driver feeds at most `LEAD_MOST_MS` ahead. The test now feeds just ahead of what is being recorded, as the driver does.

## What is still missing

- **The sound itself on a boot.** audio-test's microphone is QEMU's "none" audio (silence), so the boot step checks the request, the flag and the lines, not that an echo goes down. Measuring that needs a microphone that hears the speaker (a loopback audiodev, or real hardware).
- **The cost.** The filter is 100 ms long (1600 taps at 16 kHz, 2205 at 22.05 kHz, 4800 at 48 kHz), one per channel, run inside the driver at each TAKE. 48 kHz stereo with `-e` is about 1 GFLOP/s. Lower rates are the sensible ones for voice; a shorter filter or a frequency-domain one would be the next step if that is too slow.
- **vsound** (virtio-sound) and usbaudio do not take the flag (BAD_REQUEST / NO_INPUT).
- K242's last item: a setting for noise shaping.

## Testing note

Booted by MaK (not booted here).

| Type / do | You should see |
|---|---|
| `make audio64-test` | passes, with the new lines `record: quiet.wav: 300 ms at 22050 Hz, 1 channel(s), noise taken down, echo taken out, 13230 bytes, 0 lost` and `[audio] recording: 22050 Hz, 1 channel(s), 16-bit, echo cancelled` |
| `record mic.wav 2000` then `record -n quiet.wav 2000`, with steady background noise | the second line ends `..., noise taken down, N bytes, 0 lost`; played back, its hiss is clearly lower and speech is intact |
| On a machine whose microphone hears its speakers: `beep 440 4000 &` then at once `record tone.wav 3000`; again with `beep 440 4000 &` then `record -e quiet.wav 3000` | the second line ends `..., echo taken out, N bytes, 0 lost` and the driver's `[audio] recording: ... echo cancelled`; played back, the 440 Hz tone in quiet.wav is much quieter than in tone.wav after the first half second (the filter learning) |
| `record -n -e both.wav 2000` | both suffixes: `, noise taken down, echo taken out` |
| `record -e x.wav 500` on a virtio-sound machine (vsound) | `record: this card's driver does not take the echo out (-e)` |

Automated: `cd hda && cargo test --release --lib`.
