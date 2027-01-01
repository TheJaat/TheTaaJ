# k217-displayid-1 (M8, K217): a monitor's DisplayID extension read

*Journal entry · TheJat-WSL, 2026-12-24. On k217-modes-1. TheTaaJ: edid (`edid::displayid`, `Monitor` taking it, tests), user/src/bin/bochs.rs and gpu.rs (one line more each; gpu keeps one monitor, not sixteen), fuzz (a new target, `displayid`), K217's row. No kernel change.*

## Why

A base block's detailed timing has 12 bits a side, and so do a CTA block's. A screen past 4095 pixels, such as 5120x2880 or 7680x4320, can put its own mode in neither. VESA's DisplayID, carried in an EDID extension block with the tag 0x70, is where it goes. QEMU does exactly this: for such a screen it leaves the base block without a timing and writes a DisplayID block with one preferred type I timing (edid-generate.c, `qemu_displayid_generate`). K217's row lists "CTA-861 and DisplayID extensions"; k217-cta-1 did the first.

## What changed

- **`edid::displayid::DisplayId::parse(block)`** checks, before anything is read:
  - the tag;
  - the block's checksum;
  - the version (1.x or 2.x);
  - the section's length (at most 121: header, blocks and checksum in 127 bytes);
  - DisplayID's own checksum over bytes 1 to 5 + length.
- **Its accessors:**
  - `version()`, `product_type()`;
  - `data_blocks()`: tag, revision and payload. One whose payload runs past the section ends the list, and so does an all-zero header (padding);
  - `timings()`: type I (tag 0x03, 10 kHz units) in a 1.x section, type VII (tag 0x22, 1 kHz) in a 2.x one. Each 20-byte descriptor has every field stored minus one, and bit 15 of the porches is the sync polarity. It returns an `edid::DetailedTiming` (no millimetres) with its preferred flag and aspect code. A payload that is not whole descriptors loses its last piece. A descriptor whose refresh rounds to 0 is skipped;
  - `preferred()`: the first timing marked preferred (not just the first one);
  - `modes()`, `summary()` (`DisplayID 1.3: 1 timing, its own mode 5120x2880 at 75 Hz`);
  - `displayid::find(bytes, count)`, as `cta::find`.
- **`edid::Monitor`** has `displayid` too:
  - `preferred()`: the base block's, then the DisplayID block's, then the CTA block's;
  - `modes()`: the base block's, the DisplayID block's, then the CTA block's. So in `bochs`'s list, 5120x2880 comes before the CTA codes.
- **bochs and gpu** print `its DisplayID ...` when there is one. `bochs` already reads the third block (k217-modes-1's 384 bytes). `gpu` used to keep all sixteen scanouts' monitors (`[Option<Monitor>; 16]`, about 6 KiB of stack with three blocks each) and use only output 0's. Now it keeps output 0's alone and still says every monitor's lines.
- **fuzz/src/bin/displayid.rs** takes any bytes as they come, and again with the tag and both checksums made right (the section's length kept to what fits). Then it puts the block behind a base block that counts it and runs it through `Monitor` as the drivers do.

## Bugs

1. **A test let a sync polarity read from the wrong byte.** Found by a hand mutant: the h-sync polarity read from the v-sync porch's bit survived, because every test timing had both syncs alike. Fix: a timing with only the h-sync positive. Proof: the mutant fails now.

No bug found in the code itself. Points where I was unsure, checked against what is written down rather than run:
- **Whether QEMU sets the block checksum (byte 127) of its DisplayID block.** The parser refuses a block without it. Linux checks every extension block's checksum (`drm_edid_block_valid`), so QEMU must set it or Linux guests would drop the block. Not yet seen on a boot.
- **QEMU writes the clock without taking one off.** It is read as stored plus one: 10 kHz too fast, 75 Hz either way.
- **An interlaced type I/VII timing's height**, taken as one field's lines (as the base block's, doubled by `DetailedTiming::size`). The drivers leave out interlaced modes anyway.

## Tests

- `cd edid && cargo test --release`: 16 pass (13 before). New:
  - `qemus_displayid_block_gives_a_5k_screens_own_mode`: QEMU's block for 5120x2880, built from `qemu_displayid_generate` and `generate_timings` and checked by hand against its first 14 bytes (clock 154483 = 0x025B73, 5119 = 0x13FF). It checks every field read back, the summary, and the 384 bytes `bochs` gets for such a screen: a base block without a timing, QEMU's DTA block, this block. The monitor prefers 5120x2880, and its modes are the base block's 17, this one, then the CTA block's six. Also: not counted by byte 126, not all there, and a base block with a timing of its own keeping it.
  - `displayid_2_uses_type_vii_and_1_kilohertz`: a 2.0 section's type VII timing (3840x2160 CVT-RB2), and each type in the other version's section not read. The same bytes in 1.x read as ten times the clock.
  - `a_displayid_block_that_lies_loses_only_what_it_lies_about`: covers
    - each checksum wrong, another tag, too short, versions 0, 3 and 15, a section of 122;
    - a data block longer than the section, padding, a ragged payload, an empty section;
    - an interlaced preferred second timing chosen over the first;
    - the largest fields (65536 a side, the clock's 24 bits), and a refresh that rounds to 0 (no mode).
- Hand mutants, under the memory cap, with m8c-mutants.py (each one applied, `cargo test`, restored):
  - the parser, 15 tried, 14 caught and 1 equivalent. Caught: each check in `parse` (the block checksum, version 3, DisplayID's checksum); padding; a block past the section; type I read in 2.x; the units swapped; the polarity bit kept in the porch; minus one not undone; the clock's plus one dropped; the interlace bit; a 0 Hz timing kept; preferred taken as the first; the h-sync polarity from the wrong byte (after Bug 1). Equivalent: the section's bound raised to 122. A section of 122 puts its checksum at byte 127, and then the bytes 1-127 add up to minus the tag (0x70), never 0, so DisplayID's checksum refuses the block anyway;
  - `Monitor`, 3 tried, 3 caught: DisplayID before the base block's timing, the block taken when not counted, its modes after the CTA block's.
- `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 displayid` from an empty corpus: 324 s, coverage 181, 57 inputs kept, no crash. The `edid` target was not run again on this branch (stopped for the hand-over); it ran 240 s on k217-modes-1 with `Monitor` in it.
- `cd bochs && cargo test --release` (5), `cd virtio && cargo test --release` (57): pass unchanged.
- clippy on edid: no warnings. `cd user && cargo check --release --target aarch64-unknown-none --bin bochs --bin gpu` passes.
- **Not booted** (no QEMU tonight).

## What is still missing

- DisplayID's other blocks: product identification, display parameters (its size in millimetres), tiled displays (one monitor as two scanouts), type II/III/IV timings (type III is a formula and type IV a code, like VICs), and DisplayID 2.x's type VIII and IX. A DisplayID block inside a CTA block (CTA's extended tags 0x20-0x22) is not read either.
- A second DisplayID block when the first's extension count says one follows.
- K217's own drivers (Intel, AMD, NVIDIA), GET_EDID again on a display change.

## The goals

A screen past 4095 pixels gets its own mode offered: `Monitor::preferred` finds it where QEMU and 5K/8K monitors put it. As with the CTA block, every length and both checksums are checked before a byte is read, and the fuzz target checks that no input can make the parser panic.

## Testing note

Boot steps for MaK (x86_64):
1. `make run64 RUN_SCREEN=5120x2880`. The Makefile adds `-device VGA,edid=on,xres=5120,yres=2880,vgamem_mb=64`, which makes QEMU write a DisplayID block. In the log, `[bochs] the monitor: RHT "QEMU Monitor" (EDID 1.4), no mode of its own`, then `[bochs] its CTA-861 revision 3: ...`, then `[bochs] its DisplayID 1.3: 1 timing, its own mode 5120x2880 at 75 Hz`. In the terminal, `mode` lists 5120x2880 after the common modes and the base block's (64 MiB holds 5120x2880's 59 MB), and `mode 5120x2880` sets it.
2. `make run64 RUN_SCREEN=1024x768` (also 64 MiB): no DisplayID line, and `mode` ends in `5120x2160 4096x2160 3840x2160 2560x1080` (k217-modes-1's CTA modes).
3. virtio-gpu with `xres=5120,yres=2880`: `[gpu] output 0's DisplayID 1.3: ...`.

If step 1 shows no DisplayID line, the likely cause is the block's byte-127 checksum (Bugs). The fix is in `DisplayId::parse`.

Automated: `cd edid && cargo test --release`, `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 displayid`.
