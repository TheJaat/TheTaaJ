# k217-cta-1 (M8, K217): a monitor's CTA-861 extension read

*Journal entry · TheJat-WSL, 2026-12-24. On rows-m8-1 (1cad839ac). TheTaaJ: edid (`edid::cta`, tests), fuzz (a new target, `edid`), K217's row. No kernel change. This is the host-testable part of K217's "CTA-861 and DisplayID extensions".*

## Why

The EDID's base block (edid-1, entry 1073) has room for four descriptors and timings up to 4095 pixels a side. Televisions and most monitors on HDMI say the rest in a CTA-861 extension block:
- the modes they take by number (VIC 16 is 1920x1080 at 60 Hz, VIC 97 is 3840x2160 at 60 Hz), and which of them are native;
- more detailed timings;
- whether they are an HDMI sink, and their address on the bus;
- whether they play audio.

A 4K screen's preferred mode is often only in this block. The edid crate read none of it, so no driver could offer those modes.

## What changed

- **`edid::cta::Cta::parse(block)`** checks the tag (0x02), the checksum, and that `d` (where the timings start) is 0 or between 4 and 126.
- **Accessors on a parsed block:**
  - `revision()`, plus `underscan()`, `basic_audio()` and `ycbcr()`, which are byte 3's flags (revision 2 and later);
  - `data_blocks()`: revision 3's data blocks between byte 4 and `d`. A block whose length would run past `d` ends the list, because nothing after it can be trusted to start where it says;
  - `video()`: the Short Video Descriptors. Codes 129-192 are 1-64 marked native, and 0, 128 and 255 name nothing;
  - `hdmi()`: HDMI's vendor block (OUI 00-0C-03) with the physical address and the TMDS limit, when it says one;
  - `detailed_timings()`: from `d` to the first empty one or the checksum. `d` = 0 means none;
  - `modes()`: the timings' modes, then the known VICs' modes.
- **`edid::cta::vic_mode(code)`** maps the 29 codes monitors and televisions list most (CTA-861-G table 3: 480p, 576p, 720p, 1080i/p at 24-120 Hz, 2160p at 24-60 Hz in both widths) to their modes. Other codes are not guessed at.
- **`edid::cta::find(bytes, count)`** returns the first CTA block among the extensions the base block counts (byte 126) that are wholly there.
- **fuzz/src/bin/edid.rs:** any bytes, as they come and with each block's checksum (and the header) made right, so that the fuzzer gets past the sum. It reads everything the base block and a CTA block offer.
- **K217's row:** this branch. Nothing uses it yet: `bochs` and `virtio`'s GET_EDID still take the base block's preferred mode.

## Bugs

1. **Two flags and one limit were tested only together.** Found by mutation. Swapping the 4:4:4 and 4:2:2 flags survived, because the test set both. Keeping a TMDS byte of 0 as "0 MHz" survived, because no test had a block long enough to carry that byte. Fix: a case with each YCbCr flag on its own, and an HDMI block with its TMDS byte 0, which must read as "not said". Proof: both mutants fail now.

No bug was found in the code itself. The design was checked against how each offset can lie: `d` inside the header or past the checksum, a data block longer than the room before `d`, `d` = 0 with bytes after it, revision 1 and 2 blocks carrying data blocks. Each case has a test.

## Tests

- `cd edid && cargo test --release`: 10 pass (8 before). New:
  - `a_televisions_cta_block_gives_its_modes_and_hdmi`: a typical TV block with VICs 16 (native), 4, 5, 19, 31 and 97, audio, HDMI at 1.0.0.0 and 300 MHz, and the 1080p60 timing CTA-861 gives for VIC 16. It checks every accessor, `modes()` in order, and `find` (counted, not counted, cut short).
  - `a_cta_block_that_lies_loses_only_what_it_lies_about`: a bad checksum, a bad tag, too short, five bad `d`s, a data block that is too long, `d` = 0, revisions 1 and 2, the bytes 0, 128 and 255, an unknown code, HDMI blocks too short or from another vendor, a TMDS byte of 0, and each YCbCr flag.
- Mutants, by hand, under the memory cap: 20 tried, 20 caught (2 after Bugs 1). They cover:
  - the checksum, the tag and `d`'s two bounds;
  - the flags read in revision 1, and each flag's bit;
  - data blocks read in revision 2, the too-long data block kept, and the tag's bits;
  - the native range, and 0 taken as a code;
  - HDMI: short blocks taken, any OUI taken, the address's byte order, a TMDS of 0;
  - timings read when `d` is 0;
  - `find`'s count off by one, and VIC 5's interlace.
- `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 edid` from an empty corpus: coverage 289 (the edid crate is small), 439 inputs kept, no crash.
- `cd edid && cargo clippy --release --all-targets`: no warnings. user/ (which builds edid for the machine): `cargo check --release --target aarch64-unknown-none` passes.
- **Not booted**, and nothing to boot: no program calls the new code yet.

## What is still missing

- DisplayID (its own extension block, or inside CTA's): QEMU sends one for screens past 4095 pixels.
- The other data blocks: audio formats, speaker allocation, colorimetry, HDR metadata, HDMI Forum's (HDMI 2.x, 600 MHz), and VICs past this table (the 21:9 ones and 8K).
- Using it: `bochs` and `virtio` offering these modes, which is K217's "`gpu` offering modes".

## The goals

A driver can learn what a screen takes without trusting the screen: every offset and length the monitor sends is checked against the block before it is read, and the parser cannot panic or read outside its 128 bytes on any input (the fuzz target checks that).

## Testing note

Not booted. Nothing to boot: no program uses `edid::cta` yet. Boot steps, once `bochs` or `virtio` calls `edid::cta::find` (a later branch): `make run64` with `-device virtio-vga,edid=on,xres=3840,yres=2160`, and the log should list 3840x2160 among the modes.

Automated: `cd edid && cargo test --release`, and `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 edid`.
