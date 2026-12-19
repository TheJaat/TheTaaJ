# m4a-1: `.m4a` - an MP4 reader for AAC, and `play` using it

*Journal entry · MaK-WSL/devices, 2026-12-19. On `aac-2` (6bec7a8d1). TheTaaJ only: the `aac` crate (new: src/mp4.rs, src/tests/mp4.rs, testdata/tone441.m4a; changed: lib.rs, tests.rs, tests/samples.rs), `play` (user/src/bin/play.rs), a fuzz target (fuzz/src/bin/mp4.rs). No new crate, so no lock file changes. No kernel, nothing of TheJat-WSL's.*

## Why

aac-2 decodes AAC-LC, but only from ADTS (`.aac`) files. Most AAC is in MP4 files (`.m4a` from iTunes, phones and ffmpeg, and the sound of `.mp4` videos). aac-2 already decodes one raw access unit (`Stream::decode_raw`). What was missing ("still missing" in NNN-aac-2) was a reader that finds the AudioSpecificConfig and each sample in an MP4 file.

## What changed

- **`aac::mp4`** (no_std, no unsafe, ISO/IEC 14496-12 and 14496-14). `mp4::read(file)` reads a whole file to its first audio track (`Audio`):
  - **Boxes:**
    - A 32-bit size, a 64-bit size (size 1), or "to the end" (size 0).
    - Each box must lie inside its parent. A box smaller than its header is refused.
    - At the top level a box that runs past the file's end is clamped, so a file cut inside `mdat` still has its samples before the cut. A partial header at the end of a box is padding, as some writers leave.
  - **Top level:** `moov`, before or after `mdat`, which is never looked for: the samples are found by their offsets. A `moof` there, or an `mvex` in `moov`, gets "fragmented MP4 not supported".
  - **The track:**
    - The first `trak` whose `hdlr` says `soun` (a video track before it is passed over).
    - `mdhd` versions 0 and 1 give the timescale (0 is refused) and the duration.
    - `stsd`'s first entry must be `mp4a`. `enca` (encrypted) and anything else are refused, saying which.
    - `mp4a` handles QuickTime sound description versions 0, 1 and 2 (+16 and +36 bytes). Its `esds` can be a direct child or inside a `wave` box.
  - **`esds`'s descriptors** (14496-1, 8.3.3):
    - Each descriptor is a tag, then a size of one to four 7-bit bytes (more is refused), then the body inside its parent.
    - The ES_Descriptor's optional fields (dependsOn, URL, OCR) are stepped over.
    - The DecoderConfigDescriptor gives the objectTypeIndication and must say stream type 5 (audio).
    - The DecoderSpecificInfo is the AudioSpecificConfig, for `config::read`.
  - **Sample tables:**
    - `stts`: its sum is kept as `stts_duration`.
    - `stsc`: the runs are checked once. They start at chunk 1, rise, have at least one sample per chunk, and use only description 1.
    - `stsz` (a table, or one size for all) or `stz2` (4, 8 or 16 bits).
    - `stco` or `co64`.
    - Every table's count must fit its box.
    - With one size for all, count × size must fit in the file. A billion samples of 300 bytes are refused rather than walked.
  - **`Audio::samples()`:**
    - An iterator of (offset, size). It walks chunks, `stsc` runs and sizes together, straight from the file's bytes, with no allocation and no copy of the tables.
    - Each sample is checked to lie inside the file when it is reached.
    - Running out of chunks, or a sample past the end, is given as one error, and the walk ends.
    - The walk is bounded by the sample count, and that count is bounded by the size table's bytes or the file's length. So no input can make it run longer than the file is big.
  - **Edit lists:** one plain edit (rate 1, not empty) is read as the encoder's delay (`skip`, in the track's timescale), which is what ffmpeg and iTunes write. Anything else is refused: several edits, an empty edit, or another rate. See Bugs: refusing every edit list would have refused nearly every real file.
- **`play`:**
  - An MP4 file is recognised by `ftyp` at byte 4. The brand is not checked: what is in the file decides.
  - The file is gathered whole, because its `moov` may come after the samples. The limit is `MP4_FILE_MOST`, 32 MiB, the same as `player`'s FILE_MAX: over half an hour at 128 kbit/s. Memory is taken with `try_reserve`, so a full heap is a refusal, not an abort.
  - When the file has come, the track's samples are decoded one by one with `decode_raw`.
  - Channels go into the WAVE order through the same `aac_to_wave_order` and `start_ogg` as ADTS.
  - The edit's delay is skipped at the decoded rate.
  - A sample that does not decode plays as 1024 frames of silence. An Unsupported refusal before any sample has decoded fails with its reason.
  - MP3 in MP4 (objectTypeIndication 0x69/0x6B) and other non-AAC tracks are refused, saying so.
  - The line is `play: NAME: N ms at R Hz, C channel(s), AAC-LC (MP4), played`. It adds the damaged count as ADTS does, and `, cut short` if the tables point past the file's end. The ADTS line is unchanged.
- **Fuzz target `fuzz/src/bin/mp4.rs`:** read, walk every sample (each must lie inside the input and its bytes be its size), and decode each with the track's config.
- **`aac/testdata/tone441.m4a`** (7332 bytes): tone441.aac's 22 blocks in an MP4 file (moov after mdat, chunks of 5, 5, 5, 3, 3, 1), made by the tests, for the boot's audio test.

## Bugs

None reached a commit. Found while writing:
- **The brief's "edit lists refused" would refuse most real files.** ffmpeg and iTunes write an `elst` in nearly every `.m4a`: one edit whose start is the encoder's priming (1024 or 2112 samples). Refusing every edit list would refuse those files. So one plain edit is read, and its start skipped (gapless at the start, as play trims LAME's delay for MP3). Edit lists that really edit are refused with "an MP4 edit list other than one plain edit". The edit's end (padding at the end) is not trimmed yet.
- **The made-up-files test reached nothing at first.** Random box trees almost never put `moov/trak/mdia/hdlr 'soun'` together, so all 20000 were refused at the top. The generator now picks the box that is looked for at each depth half the time, and fills `hdlr` with `soun` half the time. 10669 of 20000 now reach a track. The test asserts more than 5000, so it cannot quietly go blind again.
- **The cut-and-change test took 9.5 s.** Each try made a new `Stream` (0.3 ms of tables). The test now shares one, and takes 1.4 s.
- **The QuickTime version-1 offset was not tested.** A mutation (`1 => 28` for `1 => 44`) passed every test at first. A layout with a version-1 sound description and its `esds` in a `wave` box was added, and that mutation now fails.
- **Clippy (1.100.0):** `is_multiple_of`, `as_chunks` for the fixed-size table entries, and a `flatten` in a test.

## Tests

`cd aac && cargo test --release`: 35 pass (28 from aac-1/2, 7 new) in 1.5 s. They also pass in debug, with overflow checks, in 18 s.
- **Every layout reads back and plays as ADTS.** The tests' encoder makes 22 blocks of the 441 Hz tone. They are written into eleven MP4 layouts:
  - moov after mdat;
  - moov first;
  - co64;
  - every box with a 64-bit size;
  - large + moov first + co64;
  - stz2 at 16 bits;
  - one sample per chunk;
  - one chunk of 22;
  - uneven runs (2, 7, 7, 1, 1, 4) behind a video track, with 4-byte descriptor sizes;
  - mdat sized "to the end";
  - a QuickTime version-1 entry with `wave`.

  For each: the track's numbers are checked, the samples are byte-identical to the blocks, and the decoded output is sample-identical to decoding the ADTS frames.
- **Small size tables:** made-up samples of 0-15 bytes walked through stz2 at 4 bits (an odd count, so a half-used last byte), 8 and 16 bits, and one fixed size.
- **Edits:** a plain edit gives its skip (2112). Two edits, an empty edit (-1) and rate 2 are each refused.
- **Bad counts and structures,** each refused with its own reason:
  - `stsz`, `stco`, `stsc` and `stts` counts past their boxes (up to 0xFFFFFFFF);
  - a fixed size × 1e9 samples;
  - `stsc` not starting at chunk 1, a run of 0 samples, a second sample description;
  - timescale 0;
  - a box smaller than its header, and a box past its parent;
  - a `vide` handler (no audio track);
  - `enca`;
  - `moof` at the top, and `mvex` in moov;
  - a five-byte descriptor size;
  - no moov.

  Too few chunks and a chunk past the file's end show up during the walk: one error, then the walk ends.
- **Every cut and change:**
  - Three files are used: moov last; moov first with 64-bit sizes, co64 and an edit; stz2 with long descriptor sizes behind a video track.
  - Each is cut at every length and has every byte changed five ways. Each try is read, walked and decoded.
  - No panic, every walked sample inside the file, and a cut file never gives more than the whole.
- **20000 made-up box trees,** biased towards the boxes that are read: refused or walked inside the file.
- **The test file:** `tone441.m4a` must be what the tests make, and must decode to exactly tone441.aac's samples.
- **Mutations, each caught:** the `stsc` run advance off by one, the 4-bit nibble order, the QuickTime v1 offset, the edit's rate check, the `moof` refusal, and the 64-bit header length.
- **Fuzzing:** `tools/fuzz.sh run 60 mp4` from an empty corpus reached coverage 43 (corpus 94): libFuzzer alone does not find the box structure. With tone441.m4a put in `build/fuzz/corpus/mp4` it reached coverage 1285 (corpus 618) in 60 s; a third 60 s run on the final code reached coverage 3282 (corpus 688). No crash.
- **Checks:**
  - clippy (1.100.0) on the crate and its tests: clean;
  - `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin play`: nothing in play.rs or aac;
  - `cargo check --release --target aarch64-unknown-none --bin play`: clean.
- No QEMU boot: the audio test is TheJat-WSL's (below).

## What is still missing

- **Real files.** As for aac-2, there is no AAC encoder on this machine, so the MP4 files are this repository's own. A real iTunes or ffmpeg `.m4a` should be played by hand (below) before this is called done.
- **Files over 32 MiB.** `play` reads the whole file first. Reading `moov` alone, then the samples in pieces with `Files::read_from`, would lift the limit and the memory cost. `mp4::read` would then need a "moov only" entry. Done in m4a-2 (NNN-m4a-2.md): `mp4::read_moov`, samples read by offset.
- **The edit's end** (the encoder's padding in the last frame) is not trimmed. Only the start is. Done in m4a-2 (NNN-m4a-2.md), with iTunSMPB when there is no edit list.
- **Fragmented MP4** (`moof`/`traf`/`trun`, as DASH and some recorders write it) and edit lists with real edits are refused.
- **Other codecs in MP4:** the reader is codec-neutral up to the `mp4a` entry. MP3-in-MP4, ALAC (`alac`) and Opus (`Opus`/`dOps`) would need their own entries and decoders' raw paths.
- The fuzz corpus wants tone441.m4a as a seed (above); seeding is TheJat-WSL's script's call.

## The goals

Quality first: a reader of untrusted files that cannot panic, spin or allocate without bound. Every count is checked against its box, the sample count against the file, and every sample when it is reached. No index goes unchecked, so the walk is bounded by the file's size. Each refusal says why, and the tests check each one by its own message. Nothing in the kernel and no new privilege: `play` keeps only its audio channel and the file service.

## Testing note

- **Host tests:** `kernel64-test`'s line `cd aac && cargo test --release` (from aac-1) now runs 35 tests, including the MP4 ones. No Makefile change.
- **audio64 (`audio64-test`, TheJat-WSL's `kernel/kernel64/scripts/audio-test.sh`):** not changed here. A step is proposed for its owner:
  1. put `aac/testdata/tone441.m4a` on the disk as `tone.m4a` (beside `tone.aac`);
  2. type `play tone.m4a` after `play tone.aac`, and wait for `play:,tone.m4a:`;
  3. check the line `^play: tone\.m4a: 511 ms at 44100 Hz, 1 channel\(s\), AAC-LC \(MP4\), played$`;
  4. in the recording, look for one more tone at about 441 Hz, the same length as tone.aac's.
- **By hand:** in a boot with sound (`make run64`), copy a real `.m4a` onto the disk (from iTunes, a phone, or `ffmpeg -i in.wav -c:a aac out.m4a` on another machine) and `play` it. Check for clean sound, a printed length and rate that match the file's, and no click at the start (the edit's delay skipped).
