# fuzz-more-1: fonts, TLS and packages fuzzed - a curve that overflowed, a square root that never ended, and glyphs of gigabytes

*Journal entry · TheJat-WSL, 2026-12-24. On main (0b4431645, TheKernel 8fb4aad, unchanged). TheTaaJ: `fuzz/src/bin/ttf.rs`, `fuzz/src/bin/tls.rs`, `fuzz/src/bin/pkg.rs` (new targets), `fuzz/Cargo.toml` (the three crates), `tools/fuzz.sh` (their seeds), `ttf/src/lib.rs` (`Raster::curve`, `isqrt`, `rasterise_with`, `GLYPH_EMS`, three tests), `documentation/16-security.md` (the targets' list).*

## Why

Tonight's AML target found two real panics in a parser that had gone unfuzzed. Three more parsers take bytes from anyone and had no target:

- `ttf`: a font file. A user may install any font, from the disk or the network, and the desktop reads it, draws it and shapes text with it.
- `tls`: until its Finished checks, everything a server sends the client is hostile, and so is everything a client sends a server before then.
- `pkg`: packages and repository indexes come from a network mirror or a USB stick.

## What changed

- **`ttf` target.** The input is a font file. It is read (`Font::parse`), and its character map is also read alone (`directory_size`, `table_in`, `CharMap`). Fourteen characters from each shaper's scripts (Latin, Hebrew, Devanagari, Tamil, Thai, CJK, one past the first plane) are looked up, along with four unmapped glyph ids (0, the last, one picked by the input's length, one past the end). Each glyph is outlined and drawn at 7, 13 and 40 pixels, then with `Render::DEFAULT` and with subpixels. The layout tables are asked for classes, scripts and six features, and `would_substitute` is called. Six strings (Latin, Devanagari, Tamil, Thai, a lone mark, Gurmukhi) are shaped, and the `Fonts` cache is used. Seeds: five fonts from `fonts/` (DejaVu Sans, and Noto Sans Gurmukhi, Thai, Tamil and Devanagari). CJK is left out because its 3.4 MB would slow every input.
- **`tls` target.** The first byte picks one of six modes:
  - 0: the client's peer, from the first record.
  - 1: the server's peer: the ClientHello and what follows it, against the test chain.
  - 2: after a good ServerHello (X25519, AES-128-GCM) that the harness makes. The harness knows the server's share, so it works out the handshake secrets as the client will (`tls::keys`). It seals each piece of the input under the server's handshake keys, with the piece's first byte as the inner type. This reaches EncryptedExtensions, CertificateRequest, Certificate (the chain is checked against the test root), CertificateVerify and Finished.
  - 3: after a whole good handshake that the harness makes. It sends the test chain, signs CertificateVerify with the leaf's key (`tests/certs/leaf.seed`) and computes the Finished. It then seals the input under the server's application keys, which reaches NewSessionTicket, KeyUpdate (the harness's keys move on with the client's), alerts and application data. An `assert!` checks that this handshake really connects.
  - 4: certificates: one parsed (`names_host`), taken as a root, and a chain (2-byte lengths) checked against the Ed25519, ECDSA and RSA test roots; `keyfile::read`.
  - 5: `codec::extensions`.

  The client's randomness and clock are fixed. Seeds (fuzz.sh) cover every mode: a ServerHello, a HelloRetryRequest, a ClientHello, the server's flight in the clear, a CertificateRequest, the records that come after a handshake, the test chains and key files, and extensions.
- **`pkg` target.** A signature is checked before anything else is read, so bytes the fuzzer makes up would never get past it. In modes 0-2 the harness signs the input with a key that the reader trusts, as a mirror holding the repository's key could. The first byte picks the mode:
  - 0: a package, read whole (`open`), streamed in pieces (`stream::Check`, `stream::index`), and its header peeked at.
  - 1: an index, read; its text written again must read back the same (an `assert!`). `fresh` is called, `find` and `file` for each package, a `Download` is checked and `Listed::matches` is called.
  - 2: the programs list and a user's list (`developer::open`).
  - 3: a signature block as it comes, under both policies, against keys whose ids are fixed. The seeds name those ids, so the paths that check a key are reached.
  - 4: a hybrid block whose Ed25519 half the harness makes good, so ML-DSA-65 reads the input's signature. A good ML-DSA signature put in its place was checked to verify, so this mode does reach ML-DSA.
  - 5: the installer's text files: header, version, `Seen`, `Active`, the update's `Record`, an HTTP head, a `Source`, and the program lists' texts.

  Header round trips are `assert!`ed too.
- Before any run, each seed was checked to reach what it was written for, using temporary prints that are now removed: the package opens with its 4 files, the index with 2 packages, each list with 2 programs, the three test chains check, and the server's flight gets as far as CertificateVerify (DecryptError, as it should).

## Bugs

All three are in `ttf/src/lib.rs`. All three are reachable from a font file, and the first two from the outline of any glyph.

1. **`Raster::curve` overflowed on a curve that bends far.**
   - Evidence: within 300 s, 3 crashing inputs, all at the same place: `ttf/src/lib.rs:817:41: attempt to multiply with overflow` (`crash-39102763cf5802d733323175f29cce4666ffe29c`, 117 KB, a Devanagari font with its points changed).
   - Cause: `let deviation = (dx * dx + dy * dy) as u32;` saturates at u32::MAX for points thousands of pixels apart, and `deviation * 16 + 1` then overflows. With overflow checks this is a panic. In a build without them it wraps, and the curve is drawn with the wrong number of segments.
   - Fix: `deviation.saturating_mul(16).saturating_add(1)`. The segments are clamped to 64 anyway, so a bend this large gets 64.
   - Proof: `a_curve_bent_past_a_u32` draws two such curves into a 4 x 4 raster. Without the fix it fails with `attempt to multiply with overflow`. The three crash inputs run clean after the fix.
2. **`isqrt(u32::MAX)` never ended until it overflowed.** This was found while fixing bug 1.
   - Evidence: with bug 1 fixed, the same test panicked at `src/lib.rs:922:11` (`root + 1` overflowed) after 8 s.
   - Cause: the loop ran while `(root + 1).saturating_mul(root + 1) <= n`. For n = u32::MAX a saturated square equals n, so the test stays true past root 65535. The loop then ran about 4 billion times, until `root + 1` overflowed (a hang, or a wrap, without overflow checks). Bug 1's overflow had hidden this one, because `deviation * 16 + 1` never reached u32::MAX.
   - Fix: `checked_mul(...).is_some_and(|square| square <= n)`, so isqrt(u32::MAX) = 65535.
   - Proof: `small_helpers` now asserts `isqrt(u32::MAX) == 65535`. Without the fix, both it and `a_curve_bent_past_a_u32` fail at the overflow.
3. **A glyph could ask for gigabytes.** This was found reading the code around bug 1, not by the fuzzer.
   - Evidence: `rasterise_with` sizes its bitmap from the outline's bounds, with no limit. `units_per_em` is refused only at 0, and outline points add up deltas. A font with unitsPerEm 16, the least the standard allows, makes DejaVu Sans Mono's W 77 ems wide: at 64 pixels, a 5600 x 5600 bitmap of f32s (125 MB), and at 256 pixels about 2 GB. Points farther apart ask for more, enough to make the allocation fail and abort the desktop.
   - Fix: `GLYPH_EMS` (8). A glyph wider or higher than 8 ems at the size drawn (plus 2 pixels for the subpixel filter's margin) is not drawn: `rasterise` returns None, as it does for a broken glyph, and the documentation now says so. The widest real glyphs, ligatures, are a few ems.
   - Proof: `a_glyph_too_many_ems_across_is_not_drawn` sets the embedded mono font's unitsPerEm to 16, and W at 64 pixels is refused both plain and with `Render::DEFAULT`. The real font's W at 256 pixels still draws (between 100 and 300 pixels wide). Without the fix the test fails at the first assert.

Each proof was checked by putting back only that fix's old line and running `cargo test --lib`: one test fails each time (two for isqrt), and all 18 pass with the fixes.

`tls` and `pkg` found nothing in 1200 s each: 300 s, then 600 s, then 300 s with the final harness.

## Tests

`FUZZ_JOBS=1`, one process per target, three targets at a time at most.

| Target | Run | Edges (cov) | Execs | Corpus | Crashes |
|---|---|---|---|---|---|
| ttf | 300 s, first | 3723 | 67,341 | 464 | 3 (bug 1) |
| ttf | 300 s, after the fixes | 4405 | 39,684 (64/s) | 588 | 0 |
| tls | 300 s, first | 4833 | 626,261 | 543 | 0 |
| tls | 600 s | 5249 | - | 696 | 0 |
| tls | 300 s, final harness (KeyUpdate followed) | 5562 | 485,445 (1195/s) | 1000 | 0 |
| pkg | 300 s, first | 4017 | 365,745 | 576 | 0 |
| pkg | 600 s | 5052 | - | 829 | 0 |
| pkg | 300 s, final | 5242 | 417,101 (1928/s) | 942 | 0 |

Coverage grew in every run from the seeds' first edges (ttf 1555, tls 2506, pkg 2068 after the seeds alone). No timeouts and no out-of-memory reports. `ttf` is slow, at 64 inputs a second, because the inputs are whole fonts of 20-146 KB and each one is shaped and drawn about 60 times.

Host tests: `cargo test` in `ttf/`: 18 + 4 + 5 passed.

## What is still missing

- **ttf:** CFF outlines (`OTTO`) are refused by `Font::parse`, so they are not fuzzed. The CJK font is not a seed, and its format 12 character map is reached only by mutation. `ttf` deserves longer runs than 300 s at its speed.
- **tls:** the server side past the ClientHello: the client's Finished would need the server's keys, which the harness does not work out. HelloRetryRequest and P-256 or hybrid ServerHellos are reached only in the clear, mode 0, never with keys that open what follows. RSA and ECDSA CertificateVerify are reached only with forged signatures.
- **pkg:** `switch` and `record::read` work on a `Disk` and are not fuzzed (the record's text is). Hybrid packages and indexes, signed whole, are not made here. Mode 4 reaches ML-DSA's reading of a signature, and modes 0-2 sign with Ed25519 only.
- The 8-em limit is a judgement. A font that really has a glyph wider than 8 ems would now draw nothing for it.

## Testing note

Not booted: host only. Run `tools/fuzz.sh run 300 ttf tls pkg` (FUZZ_JOBS=1) and `cargo test` in `ttf/`. The kernel is unchanged. The desktop's text should look as before, since no real glyph comes near 8 ems, but that was not checked on a running machine.
