# Sound: an Intel HD Audio driver

*Journal entry #NNN · K47, its first part: sound out of a PC's HD Audio card, through a driver programs find by the name "audio" (MaK-WSL/devices); and K48's first half, WAV files played. K48's microphone is not built: see the end. Built overnight on 2026-11-30 on MaK-WSL/sched's session (the user's order: build the lanes, nothing merged).*

## Why

TheTaaJ had no sound. Nearly every PC since 2004 has an Intel High Definition Audio controller, and QEMU has one (`-device intel-hda`, with `hda-output` or `hda-duplex` behind it). A driver for it is the way to the first beep, and later to music and voice (Era 11).

## What changed

**1. The `hda` crate** (`hda/`), in the shape of `e1000` and `nvme`: everything that is not a system call, written against a `Bus` trait and tested on the host.
- `Controller::start`: the link reset (GCTL.CRST off, then on), and the codecs that answered (STATESTS).
- `command`: one verb at a time through the *immediate command* registers (ICOI/ICII/ICIS). Three registers and no DMA, where the CORB/RIRB rings would need both. QEMU's controller has them, and so do most real ones.
- `find_output`: on the first codec's audio function group, an output pin that something is plugged into (its default configuration does not say "nothing connected"), and a DAC behind it - directly, or through up to three mixers or selectors.
- `open`: everything on the way powered (D0); the DAC given the stream's tag and format; each node told which input leads to the DAC; every amplifier unmuted at 0 dB; the pin's output and EAPD on.
- `stream_setup`, `stream_run`, `position`: the first output stream, round a buffer descriptor list.
- `Player`: the ring, a page per buffer.
  - `feed` writes samples as far as there is room, never into what the card is reading.
  - `poll` starts the stream once 10 ticks of sound are in the ring (`START_TICKS`), or at once when a drain says no more is coming (`begin`).
  - When the feeding falls behind, `poll` keeps 3 ticks of silence ahead of the card (`SILENCE_TICKS`). Without that, a slow program would hear the ring's old sound again; with more, what comes next waits behind it.
  - `pending` counts only what was fed, not the silence, so a drain ends.
- 8 host tests against a simulated controller and codec. The codec is either QEMU's tree or one with a selector and a mixer on the way. The tests cover: the formats; the reset; the paths; a codec that never answers (an error, not a hang); sound fed in pieces coming out whole, in order, at its rate; a starved stream playing silence and then what comes next, never the old ring.

**2. `abi::audio`**: INFO, START (rate and channels), SAMPLES (answered once they are in the ring, which keeps a program at the sound's pace), DRAIN (answered once all of it has played), STOP. Each request carries the channel its answer goes back on.

**3. The driver, `audio`** (`user/src/bin/audio.rs`):
- `claim_pci` with no interrupt (it polls), the registers mapped, a `Bus` over them.
- It serves the requests. While a stream runs it looks at the card every tick; otherwise it sleeps until asked.
- It says what it found: `[audio] Intel HD Audio 1.0: codec 0, DAC 2 to pin 3, a ring of 64 KiB`.

**4. init**:
- A controller of class 04/03 gets 17 pages of DMA (`DRIVER_DMA_PAGES`), and `audio` is started for it once, like the GPU's driver: not watched, not restarted.
- Its requests channel is registered as "audio" (grant 66), in the shell's namespace.
- No card: the channel is closed, and a program asking is told at once.

**5. `taaj::audio`**, the client side in the user library: `Audio::find`, `start`, `samples` (in as many requests as they need), `drain`, `stop`, `info`.

**6. `beep [HZ [MS]]`** (a disk program): a square wave, 440 Hz for 500 ms by default, at 44.1 kHz stereo.

**7. `play FILE`** (K48's first half): a WAV file - 16-bit PCM, one or two channels, any rate the card takes.
- The file is read in the pieces the file service sends. The header is gathered until its "data" chunk is found, stepping over any chunk on the way ("LIST" and others); the samples are sent on as they come, in whole frames.
- It stops at the data chunk's length, even when the file goes on after it.
- It refuses what it cannot play, and says why: not a WAV file; not 16-bit PCM; more than two channels; no "data" chunk.

**8. `audio64-test`** (in `make test64`):
- One PC with `-device intel-hda -device hda-output`, recording through QEMU's `wav` audiodev.
- A WAV file is put on its disk first: 250 ms at 735 Hz, 22.05 kHz, one channel, a LIST chunk before the samples.
- It types `beep`, `beep 1000 300`, `play tone.wav`, then two that must be refused: `beep 5` and `play welcome` (a text file).
- `scripts/wav-tones.py` measures the recording on the host: three tones - 500 ms at 440 Hz, 300 ms at 1000 Hz, 250 ms at 735 Hz - each within 5%.

**Merged with main on 2026-12-01** (the night test), by hand:
- `devices-manager` (entry 260) moved init's table of drivers into the `devices` crate. The sound card is a row there now: `Kind::Audio`, `audio` with 1 + 16 pages, matched by a new `Match::PciSubclass` (class 0x04, subclass 0x03, any interface, as this branch's test in init was). Its crate test names QEMU's `intel-hda` and one with interface 0x80.
- `boot-install` (entry 257) had taken init's startup grant 66 for `install.disk`, which this branch had given `audio`. `audio` is grant 67 now.
- `libc/Cargo.lock` lists `hda` under `devices` now: libc's build reads the `devices` crate, and the first night test of the merge passed but could not be merged, with the lock file changed by the build.
- The shell's grants, `DISK_PROGRAMS` and the test list keep both sides: beep and play beside install and kernels; `audio64-test` after `ab64-test`.

## Bugs

**1. A drain that would never end** (mine, found on reading back, before anything ran). `Player` first counted "not yet played" as everything written to the ring less what was played. Once the stream runs, `poll` writes silence ahead of the card for ever, so that count never reaches 0, and a DRAIN would wait its whole limit every time. `Player` now keeps where the fed sound ends (`fed`). The playing test checks that `pending` stays 0 through the silence after the sound.

**2. `play` would have held back the last short piece of its data until the file ended** (mine, found on reading back, before it ran). The send loop compared the bytes it had (fixed) with the bytes left in the data chunk (falling as it sent), so the data chunk's last short piece only went out after the file was read to its end. That is harmless for a file that ends with its data, but wrong for one with chunks after it. The loop now compares what remains to be sent with what is left.

**3. The shell found nothing, not even its keyboard, on every boot.** Found by `audio64-test` ("the steps did not all run") and by `smp64-test`'s 20-CPU boot, which hung until it was killed. After the first key typed, the log was `[shell] no keyboard`, then the shell ended and was restarted, again and again.
- **Cause:** "audio" made the shell's namespace 17 names, and the registry takes at most 16 (`NAMES_MAX`). It refused the whole namespace, so every lookup the shell made failed, the keys among them. It was on every boot, card or no card: the name is in the list either way.
- **Fix:** `NAMES_MAX` is now `SERVICES_MAX` (32). A namespace cannot usefully name more services than there can be, and 16 had no reason of its own.
- **Proof:** the registry's 22 host tests pass (its "too many names" tests use `NAMES_MAX + 1`), and `audio64-test` and `boot64-test` (re-run below).
- **Not done:** init does not say when the registry refuses something. It should; that would have shown this at once, not as a missing keyboard.

**4. `beep` found no sound card, with the card and its driver running.** Found by `audio64-test`'s second run ("the driver did not start a stream"). The log had `[audio] Intel HD Audio 1.0: codec 0, DAC 2 to pin 3`, then `beep: there is no sound card`.
- **Cause:** the shell does not hand its own names on. Each disk program gets only the ones its list says (`user/src/bin/shell.rs`, `Grant::Usual`), and `beep` and `play` were on none, so they got no names at all.
- **Fix:** two lists. `SOUND_PROGRAMS` (`beep`) gets "audio". `PLAY_PROGRAMS` (`play`) gets "audio" and the files to read only, as `cat` has them.
- **Also:** `boot64-test` checks the shell's names (`EXPECT_NAMES`), which now end in "audio".
- **Proof:** `audio64-test` and `boot64-test` (the third run, below).

**5. The end of every sound was cut off.** Found by `audio64-test`'s recording, once everything else passed. The tones measured `488 ms, 446 Hz`, `311 ms, 982 Hz` and `147 ms, 734 Hz`, for 500, 300 and 250 ms. The file's tone, at 22.05 kHz mono, lost 100 ms.
- **Cause:** a DRAIN stopped the stream as soon as the controller's position had passed the last byte fed. But the codec still holds what the controller handed it: QEMU's `hda-output` keeps an 8 KiB buffer per stream, and stopping the stream drops it. 8 KiB is 46 ms at 44.1 kHz stereo, which hid it in the beeps, and 186 ms at 22.05 kHz mono.
- **Fix:** after the last byte is read, the driver keeps the stream running on silence for 8 KiB's worth of the stream's rate, rounded up to ticks, plus one, then stops. A real codec's FIFO is much smaller, so there it is only a short wait.
- **Proof:** `audio64-test` (the next run, below).

**6. A file's sound was broken by a third of a second of silence.** Found by `audio64-test`'s recording once the ends were right. The file's 250 ms tone came out as `23 ms, 713 Hz`, a gap of about 350 ms, then `227 ms, 734 Hz`. The beeps were whole.
- **Cause:** two choices of mine together. The stream started on the first piece fed: `play` sends the file as the file service reads it, about a kilobyte at a time, and the first went in before the second was read. Then, on the next tick, the card had less than a quarter of the ring ahead of it, so `poll` padded a quarter ring of silence: 16 KiB, 371 ms at 22.05 kHz mono. The file's next pieces went in behind that. `beep` fills the whole ring at once, so it never showed.
- **Fix:** the stream starts once 10 ticks of sound are in the ring, or when a drain says nothing more is coming. The silence kept ahead of a starved stream is 3 ticks, not a quarter ring: the driver looks every tick, so 3 are enough to keep the card off old sound.
- **Proof:** the host test `starved_it_plays_silence_and_then_what_comes` now uses the driver's 64 KiB ring and checks that a sound fed after a starved stretch is heard within 4 ticks. With the old padding put back, it fails ("heard 14620 bytes after it was fed"); with the fix, it passes. A new test, `a_format_word_says_its_bytes_a_second`, checks the rate the ticks are counted from. Then `audio64-test` (the next run, below).

**7. The driver's `unsafe` blocks had no `// SAFETY:` comment each** (mine). Found by the night test of 2026-12-01: `unsafe-check` failed with `unsafe block missing a safety comment` at `user/src/bin/audio.rs` 42, 45, 48, 51, 54, 57 and 95.
- **Cause:** the reasons were written once, above `impl Bus for Registers`, and once for two blocks together. The rule (and clippy's `undocumented_unsafe_blocks`) wants one at each block. I never ran `make unsafe-check` on this branch.
- **Fix:** a `// SAFETY:` comment at each of the seven blocks.
- **Proof:** clippy with `unsafe-check`'s lints on `--bin audio`, clean; then this branch's night test.

**Not this branch's: K?-blk-stall, measured on a quiet machine.** The second night test of 2026-12-01 failed `aarch64-bigmem-test` on this branch twice (the full run and `make test64-again`): `[init] blk has not answered for 2 s - stopping it` while the test starts its 60 threads - the open K?-blk-stall (entries 171, 172, 174, 202, 235). Run alone, under the test lock, three times each on the same tree: this branch failed 1 of 3 (2 stalls), and main as it was (entry 264) failed 1 of 3 too (2 stalls). So it is main's, about one run in three even without load, not only under it as earlier entries thought; this branch touches nothing of `blk` or AArch64's start.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (in TheTaaJ-night's built tree; KVM):

| Test | Result |
|---|---|
| `hda`'s host tests | 9 passed |
| the registry's host tests | 22 passed (with `NAMES_MAX` at 32) |
| `audio64-test` | failed four times, on bugs 3 to 6 in turn. Passed on the fifth run. The recording measured `500 ms, 440 Hz`, `300 ms, 1002 Hz`, `250 ms, 734 Hz` (the file's) - each tone whole, at its rate. `beep 5` and `play welcome` were refused |
| `boot64-test` (with `smp64-test`) | failed on the first run (bug 3: no names for the shell, on every boot). Passed after the fix (bug 4's run). The commits since touch only `audio`, `play` and `hda` |
| `kernel64-test` | passed on the first run (`hda`'s tests among the crates') |

A full `make test64` has not been run on this branch.

## What is still missing

- **K48's second half:** a microphone recorded to a file. That needs an input stream: `hda-duplex`'s input pin, an ADC, and the same ring the other way. WAV files other than 16-bit PCM (8-bit, 24-bit, float, extensible headers) are refused.
- **More than one program at a time:** a START ends whatever was playing. Mixing several is an audio service's job, on top of this driver: K47's "audio service", not built.
- **Interrupts:** the driver polls every tick while it plays. A buffer-completion interrupt (MSI) would let it sleep between buffers.
- **Volume:** every amplifier is at 0 dB. No request sets it yet.
- **Real hardware:** codecs on real boards have many pins (headphones, speakers, line out) and need the right one chosen by its default configuration (front/rear, jack/fixed). This takes the first output pin that is connected.
- **CORB/RIRB:** a controller without immediate commands would need the rings.

## Testing note

```
make audio64-test
```

| Look for | You should see |
|---|---|
| `build/audio64.log` | `[audio] Intel HD Audio 1.0: codec 0, DAC N to pin N, a ring of 64 KiB`, then `beep: 440 Hz for 500 ms, played` |
| `build/audio64.log.tones` | `tone at ... ms: 500 ms, 440 Hz` and `tone at ... ms: 300 ms, 1000 Hz` |
| `build/audio64.log.wav` | play it on the host: two beeps |

To hear it: run QEMU with `-audiodev pa,id=snd0 -device intel-hda -device hda-output,audiodev=snd0` (or `sdl`) added, and type `beep`.
