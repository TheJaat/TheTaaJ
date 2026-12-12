# The WAV reader fuzzed (sound-8)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `sound-7` (sound-5 made the `wav` crate). TheKernel: unchanged from sound-7's.*

## Why

sound-5's `wav` crate reads files anyone may have written, and `play` runs it on whatever it is given. sound-5's "What is still missing" said it had host tests of every prefix and absurd lengths, but no fuzz target, as `flac` has (K189's way: `tools/fuzz.sh`).

## What changed

- **`fuzz/src/bin/wav.rs`**, a target that reads as `play` does:
  - the header at growing prefixes (12, 20, 44 and 64 bytes, half, all);
  - then the samples, converted in two pieces split at a frame.
- **It checks more than "no panic":**
  - a format's start is within what was read;
  - its frame size, channels (1 to 8) and rate are sane;
  - a longer prefix never takes back or changes a format a shorter one gave, nor says "more" after one;
  - the converted length is exactly the frames times the sent sample size.
- **`fuzz/Cargo.toml`:** `wav` added.
- **`tools/fuzz.sh`:** the target's seeds, one file of each encoding the crate reads:
  - 16-bit PCM with an odd LIST chunk;
  - 8-bit;
  - 24-bit and 32-bit float in extensible chunks;
  - 64-bit float;
  - A-law;
  - mu-law (extensible).

## How I checked it

- `tools/fuzz.sh build`, then `tools/fuzz.sh run 180 wav` (one job, nice 19, while the kernel64-test sweep ran):
  - 189 s;
  - 57.5 million inputs (about 415000 a second);
  - coverage 220, 208 inputs kept;
  - **no crash and no failed check.**
- The seeds' script was run alone: seven files of 60 to 196 bytes.

**Boot tests: for the night:** none (a host tool only).

## Bugs

None found: the fuzzer found nothing in 57 million inputs. One mistake in the target itself, found by its build: `fuzz_target!`'s body is the body of a function returning `i32`, so an early `return` does not compile. The checks are in a function of their own, as other targets that return early have.

## What is still missing

- The `wav` target is not in any night run: `make fuzz` (every target, `FUZZ_SECONDS` each) is run by hand.

## Testing note

`tools/fuzz.sh run 60 wav` should end `crashes 0`. A failed check is a crash too, with its input in `build/fuzz/crashes/wav/`:
- "a longer prefix changed the format": `wav::header` read past a chunk it had not all been given;
- "converted to the wrong length": a new encoding whose `sent_bits` and `convert` disagree.
