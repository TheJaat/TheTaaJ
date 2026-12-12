# WAV files of every common encoding: 8-bit, float, A-law and mu-law (sound-5: K48's rest)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `sound-4`, whose `play` (24 and 32-bit PCM, extensible "fmt " chunks) this extends. TheKernel: branch `sound-5` on sound-4's `4b83f4e` (the audio test only).*

## Why

K48's note said "Left: WAV formats other than 16-bit PCM". sound-4 added 24 and 32-bit PCM. What was still refused ("only PCM of 16, 24 or 32 bits can be played") is what other programs often write:
- 8-bit PCM: old sound effects, and many games;
- 32-bit float: what audio editors and DAWs export by default (64-bit sometimes);
- A-law and mu-law: telephone recordings and voicemail.

## What changed

- **A new crate, `wav`** (`wav/src/lib.rs`, no_std, host-tested like `flac`). It holds the header reader, moved out of `play` so the host can test it.
  - `header` now reads format tags 1 (PCM, 8/16/24/32 bits), 3 (IEEE float, 32/64), 6 (A-law, 8) and 7 (mu-law, 8). It also reads each of them as the sub-format of an extensible (0xFFFE) chunk. Any other tag (ADPCM, for example) is refused with its own message. A rate of 0 Hz is refused too: `play` divided by it for its "N ms" line.
  - `Format::sent_bits` says what goes to the mixer. PCM of 16/24/32 bits goes as it is. 8-bit, A-law and mu-law go as 16 bits. Float goes as 32 bits: the mixer's widest, so a float file loses nothing the mixer keeps.
  - `convert` turns whole frames into that PCM:
    - 8-bit: unsigned, 128 is silence, as WAV defines it.
    - A-law and mu-law: G.711's decoders, as shifts.
    - Float: read **in integers** (`float_to_i32`), clipped at full scale, with NaN as 0.
  - `Format::describe` gives the words `play` prints.
- **`play`** uses the crate. Samples are converted as they arrive, in whole frames:
  - a frame split between two pieces from the file service waits in `partial`;
  - converted bytes wait in `pending` until a whole message can be sent;
  - the last, short message goes once the data chunk has all come.
  - Its line names the encoding: `play: x.wav: 250 ms at 22050 Hz, 1 channel(s), mu-law, played`. It names `8-bit`, `64-bit float` and so on the same way. 16-bit PCM's line is unchanged.
- **Makefile:** `kernel64-test` runs `cd wav && cargo test`.
- **TheKernel `audio-test.sh`:**
  - Two more files go on the test disk: the same 250 ms tone as mu-law and as 64-bit float, both in extensible chunks.
  - They are played after `volume unmute`.
  - The test now expects ten sounds where it expected eight: the bytes `... 47996 47996 47996 47996`, and ten "ahead of the card" lines.
  - It expects both `play` lines.
  - In QEMU's recording, the seventh and eighth tones must be 250 ms at 735 Hz and as loud as the 16-bit file, within 15% (the same rule as the FLAC file's).

## How I checked it

- **Host tests** (`wav`, 8):
  - every encoding's header, plain and extensible, with a LIST chunk of odd length before the data;
  - G.711's tables at their known points: mu-law 0x00 = -32124, 0x80 = 32124, 0xFF = 0; A-law 0xD5 = 8, 0xAA = 32256, 0x00 = -5504. Both laws are symmetric and grow with the code;
  - 8-bit's ends (0 gives -32768, 255 gives 32512);
  - float's: 0.5, ±1.0 and beyond, and NaN;
  - every refusal's message;
  - every prefix of a header is "more", never an error. A chunk length of 4 GiB is "more" too, not a panic.
  - `floats_in_integers_are_what_float_arithmetic_gives`: the integer conversion against `(x * 2^31) as i32`. It covers 200000 values between -1.5 and 1.5, plus infinities, NaN, subnormals and the f32 bit patterns at each boundary, as f64 and as f32. All are equal.
- **The test's files, read by the crate** (a scratch host program): the mu-law tone decodes to ±8316 (the nearest code to 8192), the float tone to ±8192 (in the 32-bit output's top 16 bits). Both are 5512 frames.
- **Builds:** `play` for x86_64 and AArch64. No soft-float calls in the x86_64 `play`: `nm` finds no `__muldf3` or `__fixdfsi`.
- **`make kernel64-test`:** see the Testing note.

**Boot tests: for the night:** `make audio64-test` (the mu-law and float files; ten sounds).

## Bugs

1. **A float conversion would have been a library call per sample** (found while writing it, before any test). *Evidence:* the first draft converted with `(x * 2^31) as i32`. It was right on the host, but TheTaaJ's programs are built without the FPU (`x86_64-unknown-none`, `aarch64-unknown-none-softfloat`), so each sample cost a multiply and a conversion in software. sound-4's bug 1 was the same mistake, in the resampler. *Cause:* host arithmetic in code that runs on the targets. *Fix:* `float_to_i32` takes the float apart: sign, exponent, fraction, a shift. *Proof:* the host test compares it with the float arithmetic over 200000 values and every edge; the built `play` has no soft-float symbols.

## What is still missing

- ADPCM (IMA, Microsoft: tags 0x11 and 2) and GSM 6.10: compressed WAVs. They are rare now; each is a decoder of its own, like `flac`.
- `record` still writes 16-bit PCM only.
- A fuzz target for `wav::header`, as `flac` has (`tools/fuzz.sh`). The host tests cover every prefix and absurd lengths, but not random bytes.

## Testing note

`audio64-test` now plays ten sounds. A failure listing eight byte counts ("... 47996 47996") means the image's `play` refused the mu-law and float files: look for `play: tone-mu.wav: ...` in the log. "only PCM of 16, 24 or 32 bits" there means an old `play`. A failure in the tones with only six found means the same. `wav`'s host tests take well under a second.
