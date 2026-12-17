# Compressed WAVs: IMA ADPCM, Microsoft ADPCM and GSM 6.10 (k48-adpcm-1: K48's last part)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-17, the night list's item 11. On `full-1218` (939df9ff0). TheKernel: branch `k48-adpcm-1` on full-1218's `c7a82d2` (the audio test only).*

## Why

K48's row said "Left: compressed WAVs (ADPCM, GSM 6.10)". sound-5 (entry 726) read every PCM, float and G.711 WAV, and refused the rest with "only PCM, float, A-law and mu-law can be played". Old WAV files are still often compressed:
- **IMA ADPCM** (tag 0x11): what voice recorders, old games, many embedded devices and Windows' Sound Recorder wrote;
- **Microsoft ADPCM** (tag 2): the Windows 3.1/95 system sounds and many game sound effects;
- **GSM 6.10** (tag 0x31, "WAV49"): telephone and voicemail recordings at 8 kHz.

## What changed

- **`wav/src/adpcm.rs`** (new): `ima_block` and `ms_block`, each decoding one block. A block starts with a header per channel (the first sample; IMA's step index, MS's coefficient index, step and second sample), so a block needs nothing from the one before.
  - The arithmetic is the reference decoders', step for step. IMA adds `step>>3`, `step>>2`, `step>>1`, `step` for the bits set, not `(2c+1)*step/8`, which rounds otherwise.
  - Damaged bytes cannot panic or overflow. An IMA step index past 88 starts at 0, as SoX does. An MS coefficient index past the file's list uses the first pair. MS's step is held between 16 (the reference's floor) and 2^24 (SoX's `int` would overflow in a damaged file).
  - `ima_frames` and `ms_frames`: the frames a block of N bytes holds, cut-off blocks included.
- **`wav/src/gsm.rs`** (new): GSM 06.10's RPE-LTP decoder (section 4.3), in libgsm's fixed-point arithmetic, operation for operation: the saturating adds, `GSM_MULT_R`'s rounding, `gsm_asr`/`gsm_asl`, the LTP lag kept when out of range (`nrp`), the interpolated log-area ratios over the first 40 samples, the lattice filter, de-emphasis and the `& 0xFFF8`. WAV49's bit order: two 260-bit frames, least significant bit first, the second starting in the middle of byte 32. GSM's filters run on from frame to frame, so one `gsm::Decoder` decodes a file's blocks in order.
- **`wav/src/lib.rs`:**
  - `header` reads tags 0x11 and 2 (4 bits only), 0x31 (mono, 65-byte blocks; its bits per sample mean nothing: SoX writes 0), and the `fact` chunk.
  - Each block size is checked: IMA needs whole groups of 4 bytes a channel, MS at least its header. The "frames per block" field (after cbSize) must be between 1 and what the bytes hold; without it, what they hold is used. MS's coefficients must fit their chunk, at most 32 pairs; without them, the standard 7.
  - `Format` gains `block`, `per_block`, `fact` and `coefficients`. `frame()` is a block for these encodings. `frames()` is what the blocks make, cut to `fact`. `describe()` gives "IMA ADPCM", "MS ADPCM" and "GSM 6.10".
  - **`Converter`** replaces the function `convert`. GSM keeps state between blocks, and the frames `fact` allows have to be counted down, so the converter carries both. `finish` decodes a cut-off last ADPCM block as far as it goes. A cut-off GSM frame is not decoded.
- **`play`** keeps a `Converter` in its sample state. For blocks, the data chunk's end waits until the last (cut-off) block has all come, then `finish`es it. A file cut short does the same with what came. Fixed in passing: bug 2.
- **`fuzz/src/bin/wav.rs`** uses `Converter`, and checks that blocks make the frames `fact` allows, never more. **`tools/fuzz.sh`** seeds it with `wav/testdata/*.wav`.
- **`wav/testdata/`**: the reference files, made by SoX 14.7 (`sox_ng`, unpacked from Ubuntu's .debs in `~/opt/sox`, as on this machine, with `-D`: no dither).
  - `ima1`/`ima2`/`ms1`/`ms2`/`gsm1` `.wav`: 2400 frames at 8 kHz, made in Python (seed 48). Each is a 300-3400 Hz sweep with noise, a silent stretch and a clipped stretch. The stereo files add a square wave on the right.
  - Each file's `.raw`: SoX's decode (`-t raw -e signed -b 16 -L`), the reference.
  - `tone-ima`/`tone-ms`/`tone-gsm` `.wav`: 300 ms of 500 Hz for the boot test. IMA is in stereo.
- **TheKernel `audio-test.sh`:**
  - It puts the three tone files on the disk, and plays them last.
  - It expects 17 sounds (`... 57600 57600 57600`: 2400 frames at 8 kHz make 14400 at 48 kHz), 17 "ahead of the card" lines, and three `play` lines naming the encodings.
  - In the recording, tones 13-15 must be 300 ms at 500 Hz each.
  - The mu-law file gains a LIST chunk after its samples (bug 2's check).
- **Docs:** chapter 09's audio section says what `play` reads, and its stale "16-bit PCM" line is corrected. Chapter 15's media player line is corrected (`player` is still 16-bit only). The K48 row is updated; this entry is added.

## How I checked it

- **Host tests** (`wav`, 13; 5 new):
  - `adpcm_and_gsm_match_the_reference_decoder`: all 5 files. The header (tag, channels, block, frames per block, fact 2400) is checked. The decode is exactly 2400 frames (SoX makes whole blocks, 2525/2500/2560, ignoring `fact`). **Every sample equals SoX's**: 2400 or 4800 of them per file, GSM included, bit for bit with libgsm.
  - `pieces_cut_anywhere_convert_the_same`: each file fed as `play` feeds it, cut at 1, at 64/65/66, at 255/256/257/513/1000 and other places. The output is the same as in one piece. This covers GSM's state across blocks and pieces.
  - `a_cut_off_last_adpcm_block_plays_as_far_as_it_goes`: two blocks and 40 bytes, without `fact`. The part decoded equals the reference's first samples of that block.
  - `damaged_blocks_decode_to_something_and_never_panic`: 400 random blocks of every length to 300 bytes, 1-8 channels, the standard, extreme and empty coefficient lists, and 400 random GSM blocks plus all-ones and all-zeros. The frame counts are as `*_frames` says.
  - `block_headers_are_checked`: each refusal's message; the defaults without cbSize; one custom coefficient pair read.
  - The old `refused` test used tag 2 as its example of an unknown encoding. It now expects MS ADPCM's "block shorter than its header", and tag 0x50 (MPEG) as the refused one.
- **Fuzzing:** `tools/fuzz.sh run 120 wav`: 120 s, 2 jobs, coverage 523, corpus 238, **no crashes**.
- **The tone files through SoX:** each decodes to one tone of 300 ms at 499 Hz (`wav-tones.py`), as the boot test will check.
- **Builds:** `play` for x86_64 and AArch64, clean. Only integers: GSM's decoder is fixed point.

**Boot tests** (this machine, under the test lock):
- `kernel64-test` passed in 300 s (68073ab6).
- `audio64-test` failed at 68073ab6 on bug 3 (below), and passed in 141 s after its fix (009f6503, TheKernel 37f9257). Its byte list ends `57600 57600 57600`. The player says `play: tone-ima.wav: 300 ms at 8000 Hz, 2 channel(s), IMA ADPCM, played`, and the same for `tone-ms.wav` (MS ADPCM, 1 channel) and `tone-gsm.wav` (GSM 6.10, 1 channel). The recording's last three tones are `300 ms, 499 Hz`, peaks 10244, 10528 and 11613, with no break.
- The same test at a scratch commit with bug 2's fix taken out (a3b939a, not pushed) failed on the byte list, as bug 2 says.

## Bugs

1. **The old `refused` test failed** once MS ADPCM was read (found by the first `cargo test`). *Evidence:* `left: "an MS ADPCM block shorter than its header", right: "only PCM, float, A-law and mu-law can be played"`. *Cause:* the test used tag 2 as its example of an encoding `play` cannot read, and now it can. *Fix:* the test expects the new message for tag 2, and uses tag 0x50 (MPEG) for the refusal. *Proof:* 13 of 13 pass.
2. **`play` played the bytes after the data chunk as sound** (old, since `play`'s first version, devices-audio 332187401; found while reviewing this item's `play` change). *Evidence:* `State::Samples` began with `partial = bytes.split_off(start)`: everything that had come after the header, uncut. Every later piece was cut to `left`; this first one was not. A file's first piece is up to 16 KiB (`READ_MAX`), so a small WAV with a chunk after "data" (a LIST, as editors write) came whole. Its chunk was converted as samples, and `left -= whole` went below zero (a wrap in release builds), so `play` never reached the data chunk's end and finished through its "file cut short" path. *Cause:* the cut was written for the pieces in the loop, not for the first one. *Fix:* the first piece is truncated to the data chunk's length (`play.rs`, with a comment). *Proof:* audio-test's mu-law file now has a 1001-byte LIST chunk after its samples, and the whole file is 6590 bytes, one piece. Booted with this item's `play` minus the fix (a scratch commit, a3b939a, never pushed), audio64-test failed on the byte list: `... 47996 47996 56792 47996 ...`. The mu-law file (the 9th sound) was played as 56792 bytes instead of 47996: its 1001-byte chunk played as sound, 1001 more mu-law samples at 22.05 kHz. With the fix, that count is 47996 again (the boot tests above).
3. **audio-test's two recording checks still counted 14 sounds** (found by the first audio64-test, 2026-12-17). *Evidence:* every byte count right (17, the last three 57600), then `FAIL: the recording has a silence inside a sound that the driver did not say (its underruns: 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 ; the machine's stalls: 0)`, with no underrun and no stall. *Cause:* that check's Python reads the sounds heard as `[said[n] for n in (0, 1, ..., 13)] if len(said) == 14 else []`. With 17 sounds it got an empty list and failed whatever the recording held. The tone check's `starved` list had the same 12 indexes, and would have raised IndexError at the 13th tone. I had updated the byte list, the "ahead" count and the tones, but not these two. *Fix:* both lists name the 15 sounds heard of 17 (the 5th and 8th are silent), and a comment says the count is in both places. *Proof:* both checks were run on a made-up 15-tone recording: both pass, and with 14 tones the tone check fails, as it should. Then audio64-test again (the boot tests above).

## What is still missing

- `player` (K236, the media player) reads WAV with `taaj::wav`, 16-bit PCM only. Moving it to the `wav` crate is its own change: its window shows the length and seeks, and blocks need a seek to a block boundary.
- `record` writes 16-bit PCM only.
- Rarer compressed tags are still refused: MPEG in WAV (0x50, 0x55), G.721/G.723 ADPCM, Yamaha and OKI ADPCM.

## Testing note

`audio64-test` now plays 17 sounds. A byte list ending `... 96000 96000` (14 counts) means the image's `play` refused the compressed files: look for `play: tone-ima.wav:` in the log. A mu-law count above 47996 (the 9th) means bug 2 is back: the LIST chunk after its samples was played. `wav`'s host tests read `wav/testdata/` and take well under a second. To remake the reference files you need SoX with `-D`. Without it SoX dithers, and the decodes differ by a bit here and there.
