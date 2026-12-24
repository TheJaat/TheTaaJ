# k217-modes-1 (M8, K217): bochs and virtio-gpu offer a monitor's CTA-861 modes

*Journal entry · TheJat-WSL, 2026-12-24. On k217-cta-1 (7b0792732). TheTaaJ: edid (`edid::Monitor`, `Cta::summary`, more codes, tests), bochs (the 384 bytes, `offered`, tests), user/src/bin/bochs.rs and gpu.rs (the monitor read whole, one line more), virtio (tests), fuzz (`edid` target), K217's row. No kernel change.*

## Why

k217-cta-1 read CTA-861 blocks, and nothing used it. QEMU sends such a block after its base block: vga-pci.c's `edid[384]` for `bochs`, and GET_EDID's blob for virtio-gpu. In that block QEMU lists, by number, the modes the base block cannot say:
- 3840x2160 at 50 and 60 Hz;
- 4096x2160, 5120x2160 and 2560x1080 at 50 Hz;
- 1920x1080 at 50 Hz.

`bochs` read only the first 128 bytes, and `gpu` parsed only the base block of the blob it had. So a 4K mode was never offered unless the screen's own preferred timing was that size.

## What changed

- **`edid::Monitor`** holds the base block and, if one of the extensions it counts is there whole, its CTA block. Its methods are what both drivers take:
  - `Monitor::parse(bytes)` returns the base block's errors as its own. A CTA block that does not check out is left out, and the base block alone is still the monitor.
  - `preferred()`: the base block's preferred timing. Without one, the CTA block's first detailed timing, else its first native code that the crate knows. A screen past 4095 pixels has no room for its timing in the base block.
  - `modes()`: the base block's modes, then the CTA block's.
- **`Cta::summary()`** is the line both drivers print: `CTA-861 revision 3: 6 modes by number (0 native, 6 known), 0 detailed timings[, HDMI at 1.0.0.0]`.
- **More codes in `vic_mode`**:
  - 79-92: 1680x720 and 2560x1080 at 24-120 Hz;
  - 103-107: 3840x2160 at 64:27, the same pixels as 93-97;
  - 121-127: 5120x2160 at 24-100 Hz.
  QEMU lists 89 and 125, which the table did not have. 65-78 (64:27 versions of 720p/1080p, same sizes as known codes) and 8K stay out.
- **bochs**:
  - `EDID_SIZE` = 384. The driver reads all three blocks, a byte at a time as before, and prints `[bochs] its CTA-861 ...` after the monitor's line.
  - `Dispi::offered` takes an `edid::Monitor`. The order is unchanged: the current mode, the preferred, the common ones, the monitor's modes. The CTA block's modes come last, so the start of the list (what mode-test.sh matches) is the same. With 16 MiB of video memory only 2560x1080 is new. With `vgamem_mb=64`, 5120x2160, 4096x2160, 3840x2160 and 2560x1080 are added.
- **gpu**: parses the whole GET_EDID blob with `edid::Monitor`, prints `[gpu] output N's CTA-861 ...`, and its `monitor_sizes` takes the CTA block's modes after the base block's. The choice is the same as before: the display's own size, else the preferred, else the biggest monitor mode that fits. A CTA mode now counts for the last of these.
- **fuzz `edid`** also runs `Monitor::parse`, `preferred`, `modes` and the summary.

## Bugs

1. **A test could not tell the CTA block's timing from its native code.** I found this by a hand mutant (preferring the native code over the detailed timing survived): both named 1080p60. Fix: the native code is 720p (0x84). Proof: the mutant fails now.

No bug was found in the code itself. One test of my own was wrong first: it expected 0xE1 to mark VIC 97 native. Only codes 1-64 can be marked native (129-192), and 0xE1 is code 225. I corrected the test, not the parser.

## Tests

- `cd edid && cargo test --release`: 13 pass (10 before). New:
  - `qemus_monitor_with_its_dta_block`: QEMU's DTA block, built step by step from edid-generate.c (`edid_ext_dta`, `edid_ext_dta_mode`, `edid_desc_next`, `edid_desc_dummy`), checked by hand against its first 11 bytes. Then: the monitor's modes (18 base, then the 6 CTA ones in order), the base block alone, the block not counted by byte 126, a CTA checksum wrong, and a bad base block.
  - `a_monitor_without_a_preferred_timing_takes_its_cta_blocks`: the CTA timing wins over a native code, a native code that is known wins over one that is not and over a known code that is not native, QEMU's block gives none, and the base block's timing wins over the CTA's.
  - `the_cta_summary_counts_and_names_hdmi`: the summary's counts, plurals and HDMI address; the added codes; codes still unknown.
- `cd bochs && cargo test --release`: 5 pass (4 before). New: `the_monitors_cta_modes_are_offered_after_its_base_blocks`, covering 16 MiB (only 2560x1080 added), 64 MiB (the 4K ones, in the block's order, the list still under the 512-byte answer), and a base block without a timing whose CTA block has one (offered right after the current mode).
- `cd virtio && cargo test --release`: 57 pass. `an_edid_answer_gives_the_monitor` now also has a 256-byte blob with QEMU's DTA block counted. Its sizes run past the base block's, and `mode_for_monitor` picks 2560x1080 from it when 1920x1080 does not fit.
- Hand mutants, under the memory cap: 7 tried, 7 caught (one only after Bug 1):
  - the CTA modes before the base block's;
  - `preferred` not filtering native codes;
  - the native code before the detailed timing;
  - the CTA block taken when not counted;
  - the summary's plural, its native count, and the order of the HDMI address's digits.
- `FUZZ_JOBS=1 nice tools/fuzz.sh run 240 edid`: no crash.
- clippy on edid, bochs and virtio: no new warnings. bochs (`is_multiple_of`) and virtio (three) have warnings from before.
- `cd user && cargo check --release --target aarch64-unknown-none --bin bochs --bin gpu` passes.
- **Not booted** (no QEMU tonight).

## What is still missing

- DisplayID (k217-displayid-1, next): QEMU puts the preferred mode of a screen past 4095 pixels only there.
- GET_EDID again when the display changes; the size used for scale (K232).
- A real card's driver offering only the monitor's modes: bochs keeps the common ones, because QEMU shows any size.

## The goals

Both drivers take the monitor as one thing (`edid::Monitor`) with one preferred mode and one list. A monitor's extension adds modes but never removes or reorders the ones offered before.

## Testing note

Boot steps for MaK (x86_64):
1. `make run64` as usual. The log has `[bochs] the monitor: RHT "QEMU Monitor" ...` and then a new line, `[bochs] its CTA-861 revision 3: 6 modes by number (0 native, 6 known), 0 detailed timings`. In the terminal, `mode` (the modes list) ends in `... 1920x1440 2560x1080`, and its start is unchanged (mode-test.sh).
2. With more video memory, `-device VGA,vgamem_mb=64` in place of `-vga std`: `mode` ends in `5120x2160 4096x2160 3840x2160 2560x1080`, and `mode 3840x2160` sets it.
3. virtio-gpu (`-device virtio-vga` or `virtio-gpu-pci`): the log has `[gpu] output 0's CTA-861 revision 3: 6 modes by number ...` after the monitor's line. The screen size chosen is unchanged.

Automated: `cd edid && cargo test --release`, `cd bochs && cargo test --release`, `cd virtio && cargo test --release`, `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 edid`.
