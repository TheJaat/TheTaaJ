# aac-1: AAC-LC, step 1 - ADTS frames read to dequantized spectral coefficients (K238's last format)

*Journal entry · MaK-WSL/devices, 2026-12-18. On `main` (63ee58680). TheTaaJ only: a new crate `aac/` (src: lib.rs, adts.rs, config.rs, element.rs, ics.rs, huffman.rs, bits.rs, tables.rs, tests.rs; tools/aac-books.py), one line in the Makefile's host tests. No kernel, no program, nothing of TheJat-WSL's.*

## Why

K238 asks for five formats; four are done (FLAC `sound-2`, Opus, Vorbis and MP3 in k238-1 to k238-3), and its row says "AAC left" (rows-2). AAC is what most music bought or ripped in the last twenty years is in (`.m4a`, `.aac`), and what video files carry for sound. It is a large decoder, so it comes in steps; this is step 1, everything up to the spectral coefficients, so that step 2 is the signal processing alone.

## What changed

- **A new crate `aac`** (no_std + alloc, `forbid(unsafe_code)`, like `mp3`):
  - `adts`: the ADTS header (sync, MPEG-2/4, CRC present, profile, rate, channel configuration, frame length, raw data blocks); `frame` splits a frame off; `sync` finds the first frame after junk (a sync word whose header reads, and another at its end). Refused, each with its reason: Main, SSR and LTP profiles; reserved rates; channel configuration 0 (a program config element); a frame shorter than its header.
  - `config`: AudioSpecificConfig and GASpecificConfig, for MP4 later - AAC-LC only (HE-AAC, 960-sample frames, explicit rates, extension flags refused, saying so).
  - `element`: a raw data block - SCE, LFE (long windows only), CPE with a common window and its mid/side mask (per band or all), FIL and DSE passed over (their escape counts, DSE's alignment), ID_END then byte alignment; CCE and PCE refused for now; at most 64 elements.
  - `ics`: an individual channel stream - ics_info (window sequences, max_sfb against the rate's bands, the eight short windows' grouping), section_data (escaped lengths, the reserved book refused, a section past max_sfb refused), scale_factor_data (scalefactors within 0-255; intensity positions; noise energies with the first one's 9-bit PCM), pulse data (long windows only, within the window and 8191), TNS's syntax (orders within AAC-LC's 12 and 7; kept for step 2), gain control refused (SSR), spectral data in all eleven books (4-tuples and pairs, signed and unsigned with their sign bits, book 11's escapes up to 8191, grouped windows interleaved by band as the standard lays them), and inverse quantization: sign(q) |q|^(4/3) 2^((sf - 100)/4), the 4/3 power from a table made with Newton's cube root (core has no cbrt), the gain from its exponent bits and the four quarter-steps.
  - `huffman`: a codebook as a binary tree, made from (codeword, length); making it refuses a table that is not a complete prefix code. Decoding is at most 19 steps.
  - `tables`: the twelve codebooks and the scalefactor band tables (see below), and which bands each rate uses.
- **Where the codebooks come from.** About 1200 codewords: typing them from the standard is where slips happen, and this machine has neither the standard's text nor any AAC library. `aac/tools/aac-books.py` recovers them from PacketVideo's decoder (Android's former aacdec, `hcbtables_binary.cpp`, Apache-2.0), whose tables are packed for a partitioned look-up: the script runs that look-up on every input of each book's longest length and reads back each index's codeword and length, and keeps a book only if every index is there once, it is prefix-free and its Kraft sum is exactly 1. Only the standard's numbers come out; none of that decoder's code is in the crate (as `mp3`'s tables are the standard's, and Vorbis's dB table was taken from libvorbis's binary). The band tables are the standard's as the same decoder's `sfb.cpp` lists them.
- **Makefile:** `cd aac && cargo test --release` in the host tests, after mp3's. No program uses the crate yet, so no other lock file changes.

## Bugs

None found in my review that reached the code; two things decided on the way, both written into the code's comments:
- A zero-length section is legal and does nothing; a stream of them could loop. Each still costs at least 7 bits, and every loop that reads stops when the bits run out, so the number is bounded by the frame (8191 bytes at most).
- The mid/side mask was first 8 × 51 booleans inline in the pair's variant (clippy: a large size difference between variants); it is now one u64 per group (51 bands fit), with `MidSide::used(group, sfb)`.

## Tests

`cd aac && cargo test --release`: 17 pass (and in debug, overflow checked).
- **The tables:** every book has the standard's size, is prefix-free, and its Kraft sum is exactly 1 (in integers); spot codewords from the standard's printed tables (book 1's first, the one-bit codewords, the scalefactor book's 0x3ffe8/18 and its 19-bit longest); a table with a codeword lost, repeated or too wide is refused. Every rate's band tables rise to 1024 and 128 in multiples of 4, with the standard's band counts.
- **Dequantizing:** 2^((sf - 100)/4) at 96, 100, 102, 104; 1, 8, 27, 64 to the 4/3 exactly; 8191's within 1e-6; the table strictly rising.
- **The readers:** an ADTS header read, and each refusal (sync, layer, Main, a reserved rate, configuration 0, a frame shorter than its header, 6 bytes); the first frame found after junk; AudioSpecificConfig for AAC-LC 44.1 kHz stereo, and refusals of HE-AAC, 960 samples, an escaped object type, a cut config.
- **Whole frames, made bit by bit by an encoder of the syntax in the tests:** silence at five rates is all zeros; 40 rounds of long windows with random sections in every book (0-11), wandering scalefactors and random values (book 11 to 8191) read back exactly, and each coefficient equals sign(q)|q|^(4/3)2^((sf-100)/4) within 1e-5; eight short windows in six groups (3+1+1+1+1+1) laid out by window; a pair with a common window and a per-band mid/side mask; FIL (escaped count) and an aligned DSE passed over; CCE, PCE, prediction and max_sfb past the bands refused.
- **Robustness:** two frames with something of everything (every book, escapes, short windows), cut at every length and with every byte changed four ways; 3000 made-up frames (most behind a header that reads) as ADTS and as raw blocks - each refused or read, never a panic; the whole suite takes 0.02 s in release.
- **Mutations, each caught:** an escape word one bit short (3 tests fail), the grouping's bit order reversed (1), a wrong quarter-step gain (1), sign bits read for zero values (3).
- clippy (1.100.0) on the crate and its tests: clean.

## What is still missing

- **Step 2:** mid/side and intensity stereo; perceptual noise substitution (the noise bands' energies are read); TNS applied (its filters are read); the inverse MDCT (1024 and 8 × 128) with the sine and KBD windows and window-shape switching; overlap-add between frames; samples out; `play` reading `.aac` and, with an MP4 box reader, `.m4a`; a fuzz target in `fuzz/` (as `mp3`'s); a conformance test against real files and a reference decoding (no AAC encoder or decoder on this machine: one must be found, as LAME and libmpg123 were for mp3).
- **What the tests cannot see yet:** two codewords of the same length swapped within one book would pass every test here (the tests' encoder uses the same table). The extraction's own checks and the spot values make it unlikely; step 2's real files will settle it.
- The ADTS CRCs are read past, not checked; a frame's elements are not yet checked against its channel configuration; CCE and PCE are refused; HE-AAC (SBR, PS) is refused - most AAC at low bit rates is HE-AAC, and its core is AAC-LC, so SBR is the natural step 3.

## The goals

Quality first: a decoder for untrusted files that cannot be made to panic or spin, tables that are checked rather than trusted, every refusal saying why. Nothing in the kernel, no new privilege: a library that `play`, a program with only its audio channel, will use.

## Testing note

Host tests only: the new line in `kernel64-test`'s host tests (after mp3's), `cd aac && cargo test --release`. Nothing boots it yet - no program uses the crate until step 2.
