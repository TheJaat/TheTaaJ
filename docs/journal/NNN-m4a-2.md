# m4a-2: `.m4a` trimmed at both ends, and read by offset at any size

*Journal entry · MaK-WSL/devices, 2026-12-19. On `m4a-1` (dac69bff6). TheTaaJ only: the `aac` crate (src/mp4.rs, src/tests/mp4.rs, new testdata/tone441-gapless.m4a), `play` (user/src/bin/play.rs), the fuzz target (fuzz/src/bin/mp4.rs). No new crate, so no lock file changes. No kernel, nothing of TheJat-WSL's.*

## Why

m4a-1's "still missing" (NNN-m4a-1.md) left two gaps:
- **The end was not trimmed.** The encoder's padding after the last real sample played, as a short stretch of near-silence at the end. Only the delay at the start was skipped. A gapless album (one track running into the next) then has a gap.
- **Files over 32 MiB were refused.** `play` gathered the whole file in memory, because `moov` (the index) may come after the samples. A long podcast or audiobook `.m4a` is bigger than that. The memory cost also grew with the file.

## What changed

- **The edit's length trims the end** (`aac::mp4`):
  - `edit()` now returns the one plain edit's start *and* its `segment_duration`, for `elst` versions 0 and 1.
  - The length is in the *movie's* timescale. So `mvhd` is read too: version 0 (the timescale at byte 12) and version 1 (at 20). A missing or bad `mvhd` is not a refusal: it leaves the end untrimmed, as before.
  - The length is converted to the track's (`mdhd`) timescale with `mp4::rescale`: `a * b / c` in u128, rounded to the nearest with halves away from 0. That is ffmpeg's `av_rescale`, so a length of 158 in a 1000 timescale is 6968 samples at 44.1 kHz (6967.8), not 6967. It saturates at u64::MAX, so no value can overflow.
  - An edit length of 0 says nothing about the end (some writers write 0). Then only the start is skipped.
  - `Audio` has new fields: `movie_timescale`, `edited` (there was an edit), `keep` (the edit's length in the track's timescale) and `gapless`.
- **iTunSMPB, when there is no edit list:**
  - iTunes writes its gapless information as a tag. It sits in `udta/meta/ilst/----`, with `mean` = `com.apple.iTunes`, `name` = `iTunSMPB` and a `data` text like ` 00000000 00000840 000001CA 0000000000046E00 ...`. The hex words are a reserved word, the delay, the padding and the original length in samples.
  - It is looked for in `moov`'s `udta`, else in the track's. `meta` is a full box in MP4 files and a plain one in QuickTime files (whose first child, `hdlr`, then starts at once). Both are read.
  - Anything odd means the tag is not used, and the file is never refused for it: not UTF-8, fewer than four words, a word that is not hex or is too long (more than 8 digits, or 16 for the length), or a delay of 16384 or more (ffmpeg's bound).
  - **Which comes first:** the edit list, as in ffmpeg. iTunSMPB is used only when the track has no edit (no `edts`/`elst`, or an `elst` with no entries).
- **`Audio::trim(rate)`** turns all of this into a `Trim { skip, keep }` in frames at the decoded rate: skip `skip` frames, then play at most `keep`. Two odd cases are not believed:
  - A start at or past the whole track (the `stts` sum) would leave nothing to play. Then the whole track plays, untrimmed.
  - A length that rounds to 0 frames would also play nothing. Then the end is not trimmed.
  - `keep` is only an upper bound. `play` stops when either `keep` frames have played or the decoder runs out, so nothing is trimmed beyond what was decoded.
- **`moov` alone, offsets in the file** (`aac::mp4`):
  - `mp4::header(bytes)` reads one top-level box header (`Header { kind, length, size }`).
  - `mp4::locate_moov(length, read)` walks the top level by reading only each box's first 16 bytes, through a caller's `read(offset, buffer)`. It returns `moov`'s body offset and length.
  - It follows the same rules as `read`'s walk: the first `moov`, which must be all there; a `moof` before it is refused as fragmented; a box to the end of the file, or past it, or a partial header, is the last one. A box smaller than its header is refused, so every step moves on by at least 8 bytes.
  - It gives up after `TOP_MOST` (4096) top-level boxes. Otherwise a file of nothing but 8-byte boxes would cost one read per 8 bytes.
  - `mp4::read_moov(moov, length)` parses `moov`'s body alone. The samples' offsets stay relative to the file, and each must lie inside `length`. `Audio::bytes` then gives nothing, and the caller reads each sample from the file. The parse is still pure: no allocation, no copy of the tables. `read(file)` is now the top-level walk plus the same code, with the whole file kept for `bytes`.
- **`play`** reads MP4 files by offset:
  - The first piece (one READ, `Files::read_from`) is read alone before anything else. If it has `ftyp` at byte 4, the file is opened (`Files::open`, its own channel) and read with `File::read_at_with`. That does one READ_INTO_AT through a `ReadWindow` for anything bigger than a message. Other files go on as before with `Files::read`.
  - Its length comes from `File::stat`. `locate_moov` finds `moov`, which is read alone, at most `MOOV_MOST` (8 MiB, some 700000 samples, over four hours at 44.1 kHz). Memory is taken with `try_reserve_exact`.
  - Samples are read where `Samples` says they lie, through a buffer (`At`). On a miss it reads `RUN_MOST` (256 KiB) from the sample on. The chunk's next samples, and the chunks after (writers put them one after another), are then already there. Memory is `moov` plus 256 KiB, whatever the file's size.
  - A sample bigger than `SAMPLE_MOST` (64 KiB) is not read. It plays as silence and counts as damaged: an AAC block is at most 6144 bits per channel.
  - A file that turns out shorter than its length gives `, cut short` as before. A failed read fails with the file service's reason.
  - The trim: `skip` frames are dropped, then playing stops after `keep`. The 32 MiB limit (`MP4_FILE_MOST`) and the whole-file `State::Mp4(Vec<u8>)` are gone.
  - If the normal path then finds `ftyp` in the first piece after all (the file changed between the two reads), `play` says "the file changed while it was read".
- **Fuzz target `mp4`:**
  - It now also walks the top level as `play` does (`locate_moov` over the input) and parses `moov` alone (`read_moov`).
  - Every sample must lie inside the input, and `bytes` must be empty.
  - When the whole-file read succeeded too, both walks must give the same samples.
  - It checks the trim at five rates: never a skip of the whole track, never a `keep` of 0.
- **`aac/testdata/tone441-gapless.m4a`** (7368 bytes): tone441.m4a's 22 blocks with `moov` first and one plain edit. The edit skips 2112 and keeps 20000, so the last 416 frames are padding. `play` should say 454 ms where tone441.m4a says 511. The tests make it, as they make tone441.m4a.

## Bugs

None reached a commit. Found while writing:
- **The test helper overflowed in debug.** `Layout`'s default edit length `n * 1024 - start` was given to `unwrap_or`, so it was worked out even when a length was given. A start of 0x7FFFFFFF underflowed in the debug build ("attempt to subtract with overflow"). Release builds wrap, so `cargo test --release` passed. The fix is `unwrap_or_else`. The tests are now run in debug too.
- **An edit length rounding to 0 played nothing.** A movie timescale of u32::MAX with a length of 1 gives 0 frames at 44.1 kHz. `play` would have stopped before its first sample and said "no AAC sample in it that decodes", which is false. `trim` now leaves the end untrimmed then, and a test and the fuzz target check that `keep` is never 0.
- **The `mvhd` version-1 offset was not tested.** A mutation reading its timescale at byte 12 (version 0's offset) passed every test. A layout with a version-1 `mvhd` was added, and the mutation now fails.
- **My own arithmetic in a test:** 4294967295 / 44100 is 97391.55. Rounded as ffmpeg does, that is 97392, not the 97391 first written. The test was right to fail.

## Tests

`cd aac && cargo test --release`: 40 pass (35 from aac-1/2 and m4a-1, 5 new) in 2 s. Also in debug, with overflow checks, in 21 s.
- **Edits trim both ends:**
  - A 2112 start and a 7000 length on ten blocks (10240 frames) are checked with the movie timescale at 44100, 1000 (158 ms gives 6968) and 600 (95/600 s is 6982.5, rounded to 6983), with `elst` versions 0 and 1, and with a version-1 `mvhd`.
  - Each time the trim and the decoded output are checked: exactly frames 2112 .. 2112 + keep of the untrimmed decode.
  - A trim at 22050 for a 44100 track halves and rounds.
  - With no movie timescale, or a length of 0: the start only.
  - A length past the samples: everything after the start.
  - A start past the whole track: everything.
  - A length rounding to 0 frames: the end untrimmed.
  - A u32::MAX length at a timescale ratio of 44100: no overflow. `rescale` is checked at u64::MAX × u64::MAX, at a half, and with a divisor of 0.
- **iTunSMPB:**
  - It is read from `moov/udta` with another tag before it: delay 0x840, padding 0x1CA, length 7000. The trim and the output are checked.
  - With an edit list too, the edit list wins.
  - Seven odd texts are each not used and never refuse the file: empty, two words, three words, a non-hex digit, a delay of 16384, a 17-digit length, and not UTF-8. A length of 0 gives the delay only.
  - A QuickTime plain `meta` in the track's `udta` is also read.
- **`moov` alone:**
  - Five layouts are walked as `play` walks them: moov last, moov first, 64-bit sizes with co64, mdat to the end with stz2, and an edit with iTunSMPB.
  - `locate_moov` finds `moov`, and `read_moov` on it alone gives the same samples and the same trim as `read` on the whole file. Every sample read from the file at its offset is the block written.
  - A length shorter than the samples ends the walk with an error.
  - Refused, each with its reason: a `moof` first, no `moov`, `moov` cut short, a failing read (`UNREADABLE`), 4096 `free` boxes before `moov`, and a box smaller than its header.
  - Two files are cut at every length and have every byte changed three ways. A `moov` found always lies inside the file, and every sample walked from it does too.
- **Odd edit and timescale values:** 3000 files with random starts, lengths, movie timescales and `elst` versions (0, 1, u32::MAX and random values), each trimmed at five rates (1 to u32::MAX). No panic, never a skip of the whole track, never a `keep` of 0.
- **The test file:** `tone441-gapless.m4a` must be what the tests make, and its trimmed decode must be frames 2112..22112. `tone441.m4a` is unchanged: its `mvhd` has no timescale and it has no edit.
- **Mutations, each caught:** `rescale` without the rounding half, iTunSMPB before the edit list, the version-1 `mvhd` offset, and `moov`'s cut check off by one.
- **Fuzzing:** `tools/fuzz.sh run 60 mp4` with `aac/testdata/tone441.m4a` as the seed in `build/fuzz/corpus/mp4` (not committed). The first run reached coverage 1349 (corpus 525). After the last changes a second run went on from that corpus and reached coverage 3907 (corpus 609). No crash.
- **Checks:**
  - clippy (1.100.0) on the `aac` crate and its tests: clean;
  - `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin play`: nothing in play.rs or aac;
  - `cargo check --release --target aarch64-unknown-none --bin play`: clean.
- No QEMU boot: the audio test is TheJat-WSL's (below).

## What is still missing

- **Real files**, as for m4a-1: no AAC encoder on this machine. A real iTunes `.m4a` (with iTunSMPB, often no edit list) and an ffmpeg one (with an edit list) should be played by hand (below). A file over 32 MiB should be too.
- **Fragmented MP4**, edit lists with real edits (several, empty or other rates), and other codecs in MP4 are refused, as in m4a-1.
- **iTunSMPB's padding** is read but not used. The original length already says where to stop. If the length is missing (0), the padding could give the end as decoded minus padding. Not done: it needs the decoded total, which is only known at the end.
- **A `moof` after `moov`** is not looked for in `play`'s walk, which stops at `moov`. Such a file has `mvex` in `moov` (refused) if it is well formed. The whole-file `read` still refuses it.
- **Reading ahead:** each refill of the 256 KiB buffer is one READ_INTO_AT that waits for the disk while nothing is decoded. At AAC's bit rates that is one wait every 15 s or more of sound. The card's buffer covers it.

## The goals

Quality first: untrusted files still cannot panic, spin or allocate without bound. `moov` is bounded at 8 MiB, the buffer at 256 KiB, a sample at 64 KiB, and the top-level walk at 4096 boxes. Every time conversion is done in u128 and saturates. A tag (iTunSMPB) is a hint, never a reason to refuse. The memory `play` needs no longer grows with the file. Nothing in the kernel and no new privilege: `play` uses the file service it already had, now with a channel of its own to the one file.

## Testing note

- **Host tests:** `kernel64-test`'s line `cd aac && cargo test --release` (from aac-1) now runs 40 tests. No Makefile change.
- **audio64 (`audio64-test`, TheJat-WSL's `kernel/kernel64/scripts/audio-test.sh`):** not changed here. A step is proposed for its owner, after m4a-1's `tone.m4a` step:
  1. put `aac/testdata/tone441-gapless.m4a` on the disk as `gapless.m4a`;
  2. type `play gapless.m4a`, and wait for `play:,gapless.m4a:`;
  3. check the line `^play: gapless\.m4a: 454 ms at 44100 Hz, 1 channel\(s\), AAC-LC \(MP4\), played$`. 454 ms, not 511, means both the 2112-frame delay and the 416-frame padding were trimmed, and that `moov` before `mdat` was found by reading headers;
  4. m4a-1's `tone.m4a` line stays `511 ms`: no edit, nothing trimmed.
- **By hand:** in a boot with sound (`make run64`):
  - Play a real iTunes `.m4a` and an ffmpeg one (`ffmpeg -i in.wav -c:a aac out.m4a`, which writes an edit list). The printed length should match the source WAV's to the millisecond, not be 20-50 ms longer.
  - Play a `.m4a` over 32 MiB (an audiobook, or `ffmpeg -f lavfi -i sine=d=3000 -c:a aac -b:a 128k big.m4a`): it plays, and `play`'s memory stays at about `moov` plus 256 KiB.
