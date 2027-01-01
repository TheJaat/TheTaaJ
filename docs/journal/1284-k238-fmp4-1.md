# k238-fmp4-1 (M7, K238): fragmented MP4 - `.m4a` files written as fragments are played

*Journal entry · TheJat-WSL, 2026-12-24. On k241-codecs-1 (e3bba2cd4); TheKernel k238-fmp4-1 is TheKernel's k239-lead-1 (216d002), unchanged. TheTaaJ: the `aac` crate (src/mp4.rs, src/tests/mp4.rs, new testdata/tone441-fragmented.m4a), `play` (user/src/bin/play.rs), the fuzz target (fuzz/src/bin/mp4.rs) and its seeds (tools/fuzz.sh). No new crate, so no lock file changes. No .service or .manifest change.*

## Why

K238's AAC leftovers were real AAC files, HE-AAC, fragmented MP4 and fuzz seeds. m4a-1 and m4a-2 (entries 1096, 1100) read MP4 files whose `moov` indexes every sample, and refused a fragmented one: "fragmented MP4 not supported".

Fragmented MP4 is what DASH and HLS's fMP4 deliver. It is also what many recorders and streaming downloads save, and what `ffmpeg -movflags frag_keyframe+empty_moov` writes. Such a file's `moov` holds no samples, so none of them could be played.

## What changed

**The reader** (`aac::mp4`), following ISO/IEC 14496-12, section 8.8:
- **`moov` with `mvex`** is now read, not refused. `Audio::fragmented` is the track's id (from `tkhd`) and its sample defaults (from the `trex` for that track). A fragmented track with no `trex`, or with id 0, is refused, saying why.
- **`locate_moof(length, from, read)`** finds the next `moof` after `from` by reading top-level headers alone, as `locate_moov` finds `moov`. It returns the box's offset (what its data is counted from), the body's offset and the body's length. It returns None at the end of the file. A cut `moof` is refused.
- **`Audio::fragment(moof, start)`** reads the first `traf` for the track and gives an iterator over its samples' places (offset, size), as `samples()` does for `moov`'s tables. In detail:
  - **`tfhd`**: the base data offset; the sample description, which must be 1 as for `stsc`; and default duration, size and flags, which override `trex`'s.
  - **Empty fragments**: a duration-is-empty fragment gives no samples.
  - **The base**: the given base, or the `moof`'s start (default-base-is-moof, or the first `traf`). A later `traf` with neither is refused (Unsupported), because its data would follow another track's.
  - **`trun`s, in order**: each one's data starts at base + its data offset, or where the run before it ended. The per-sample fields (duration, size, flags, composition offset) are read as the run's flags say. The first sample's flags are skipped.
- **Untrusted input**: as `Samples`, each sample is checked to lie inside the file as it is reached, and an error is given once and ends the walk.
  - A run's count is bounded by its table's bytes.
  - If the run gives no sizes, the default size must not be 0, and count times size must fit in the file. A run of zero-size samples could otherwise walk four billion times.
  - A data offset before the file's start is refused.
- **A stray `moof`**: one before `moov`, or in a file whose `moov` has no `mvex`, is refused as malformed. The old message is gone.

**`play`**:
- It plays a fragmented file's samples after `moov`'s own: each `moof` is found by its header, read alone (at most `MOOV_MOST`, 8 MiB, like `moov`), and its samples are read from the file and decoded as before.
- If a `moof` cannot be read or makes no sense, the file is refused when nothing has played yet. Otherwise playing ends there and `play` reports the file as cut short.
- The trim (edit list or iTunSMPB) applies as for any MP4.
- The playing loop moved into `Mp4Out::sample`, so both kinds of samples go through the same decode, trim and send code. Its behaviour is unchanged.

**Fuzzing**:
- The `mp4` target now walks a fragmented file's `moof`s as `play` does. It checks that each `moof` lies after the last and inside the file, and that each sample lies inside the file, then decodes them.
- `tools/fuzz.sh` gains an `mp4` seed case: the three test `.m4a` files (plain, gapless, fragmented). Before this, the mp4 corpus started empty unless seeded by hand.

**`aac/testdata/tone441-fragmented.m4a`** (7580 bytes) holds tone441.m4a's 22 blocks as a fragmented file: three fragments of 7, 7 and 8 blocks, each fragment's samples in two runs. The tests make it; if it is missing they write it, and otherwise it must match what they make.

## How I checked it

| Check | Result |
|---|---|
| `cd aac && cargo test --release` (3 GB memory cap) | 44 passed (40 before, 4 new) |
| `make user64`, `make user-aarch64` | built, no warnings |
| `cargo clippy --release --all-targets` in aac | no warnings |
| `tools/fuzz.sh run 240 mp4` (3 jobs, 4 GB cap) | coverage 1787, corpus 947, no crash |
| Mutants (18, by hand, each with a 3 GB cap and a 600 s timeout) | 18 caught, after the fixes under Bugs |

The new tests:
- **a_fragmented_file_gives_its_fragments_samples_in_order** checks seven layouts:
  - one run per fragment;
  - two runs, the second continuing;
  - an absolute base;
  - another track's `traf` first;
  - one fragment;
  - 22 fragments of one sample;
  - a layout with the first sample's flags and per-sample duration, flags and composition offsets.
  Each layout must give back the blocks, and decode to exactly what the unfragmented file decodes to. Same-size samples from `tfhd`'s default are also checked.
- **a_fragmented_files_bad_structures_are_refused_saying_why** checks:
  - a `moof` before `moov`, and one with no `mvex`;
  - no `trex`, and track id 0;
  - a fragment for another track only (no samples);
  - a second sample description;
  - a count past the table;
  - data offsets before and past the file;
  - a run with no sizes; a huge count;
  - duration-is-empty;
  - a later `traf` with no base;
  - that an error is given once.
- **a_fragmented_file_cut_or_changed_anywhere_never_panics** cuts the file at every byte and flips three ways at every byte. Every sample given must lie inside the file.
- **the_fragmented_testdata_m4a_is_made_here** checks the test file.
- The m4a-1 and m4a-2 refusal tests now expect the new stray-`moof` message.

## Bugs

1. **Three mutants survived the first run.**
   - Not skipping the first sample's flags, and reading the size field at the wrong place when a duration comes before it. The builder never wrote those fields, so nothing noticed. The `rich` layout now writes them.
   - An error not ending a fragment's walk. The sample's offset is not advanced after an error, so the same error would come back forever to a caller that went on. Now tested: one error, then the end.

## What is still missing

- **HE-AAC (SBR, PS)**: still refused with "HE-AAC (SBR/PS): only AAC-LC is decoded". It is a decoder of its own (QMF banks, envelope and noise floor decoding, HF generation), the next K238 AAC piece.
- **Fragment features not read**: random access through `sidx` and `mfra`; seeking within a fragmented file (`play` plays from the start); several sample descriptions; encrypted (`cenc`) fragments.
- **Real files**: no AAC encoder on this machine, so no real fragmented file has been played. ffmpeg's `-movflags frag_keyframe+empty_moov` output and a DASH audio segment joined to its init segment should be tried by hand (below).

## Testing note

Not booted. These are the boot steps for MaK.

| Type / do | You should see |
|---|---|
| Put `aac/testdata/tone441-fragmented.m4a` on the disk as `frag.m4a` (`tfstool put DISK frag.m4a aac/testdata/tone441-fragmented.m4a`), boot, `play frag.m4a` | `play: frag.m4a: 511 ms at 44100 Hz, 1 channel(s), AAC-LC (MP4), played`: the same length as tone441.m4a, and the same tone |
| `play tone.m4a` and `play gapless.m4a` (m4a-1, m4a-2 files) | unchanged: 511 ms and 454 ms |
| A real fragmented file: `ffmpeg -i in.wav -c:a aac -movflags frag_keyframe+empty_moov frag2.m4a`, put on the disk, `play frag2.m4a` | it plays to the end, its length the source WAV's (to within the encoder's padding, which ffmpeg's edit list trims) |

**audio64-test (`kernel/kernel64/scripts/audio-test.sh`)** is not changed here. Adding a sound would change its played-bytes list and its count of leads, which only a boot can measure. A step is proposed for its owner, after the existing sounds:
1. `"$TFSTOOL" put "$DISK" frag.m4a "$ROOT/aac/testdata/tone441-fragmented.m4a"`;
2. type `play frag.m4a` and wait for `play:,frag.m4a:`;
3. check `logged 'play: frag\.m4a: 511 ms at 44100 Hz, 1 channel\(s\), AAC-LC \(MP4\), played'`, not anchored with `^`;
4. add its byte count to the played list and 1 to the lead count, both from the boot's log.

Automated: `cd aac && cargo test --release`; `tools/fuzz.sh run 60 mp4`.
