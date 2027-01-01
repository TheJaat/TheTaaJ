# edid-1 (K217): the monitor's EDID read - a parser for every display driver, and `bochs` offers the monitor's modes

## Why

gfx-bochs-1 (entry 612) gave QEMU's standard VGA a modesetting driver, but the modes it offers are a fixed list that fits the video memory, not the monitor's. Its "still missing" names the EDID as the next step: QEMU puts the monitor's EDID at the start of the VGA's BAR 2, and reading it is the same code every real driver needs - Intel's over GMBUS (I2C/DDC), DisplayPort's over AUX, virtio-gpu's from `GET_EDID`. The loaders have read the EDID's first timing since entry 227 (in TheBootloader, for the boot mode only); nothing after the boot did, so the display, `power` (lid-1: inside or outside screen) and touch (touch-1: millimetres) could not know the monitor.

## What changed

- **`edid/`** (new crate: `no_std`, no `unsafe`, no dependency, host-tested): `Edid::parse` checks the 128-byte base block - the header 00 FF FF FF FF FF FF 00, the checksum (the bytes add up to 0), version 1 (EDID 2.0 was another layout) - and refuses a short blob. Then: the manufacturer's three letters (`RHT` for QEMU), product code, serial, year, version (1.3, 1.4), digital or not, the size in cm; the four descriptors (`Descriptor`: detailed timing, name FC, serial FF, text FE, range limits FD with 1.4's +255 offsets, more standard timings FA, established timings III F7, other tags); the detailed timings (pixel clock, active and blanking, porches and syncs with their top bits from byte 11, the picture in mm, interlaced, sync polarity), `preferred()` (the first descriptor, when it is a timing: always so in 1.4, with feature bit 1 in 1.3); established timings I/II and III as tables of the standard's modes; standard timings with their aspect ratio (00 is 16:10 from 1.3, 1:1 before; 4:3, 5:4, 16:9) and refresh; `modes()` all of them, the preferred first.
- **Why a crate of its own**, not a module of `gfx` or `bochs`: `bochs` is one device's registers, and the parser must serve Intel, virtio-gpu and the loaders later; `gfx` draws (and pulls in `console`'s font), while an EDID is a monitor's description read by drivers that draw nothing. A crate with no dependency can go anywhere, a loader or the kernel included.
- **`bochs` crate**: `EDID_OFFSET` (0 in BAR 2, checked against QEMU's source: `vga-pci.c` adds the 384-byte `edid` region at offset 0 of the MMIO BAR, `edid-region.c` serves it a byte at a time, read only; the property `edid` defaults to on); `Dispi::offered(current, monitor)`: the current mode, the monitor's preferred, the common modes, then the monitor's other modes - each size once, only what `check` allows (16000x12000, a width of whole 8 pixels, the video memory), never an interlaced one; up to 40. With no EDID it is the current and the common modes, exactly the list before.
- **Why the common modes stay when an EDID is there**: this device has no clock and QEMU shows any size the registers say, so its EDID is advice; the modes a user could set before still work, and `mode-test.sh`'s matched list (`1024x768 640x480 800x600 1280x720 1280x800`) is unchanged on the boot tests' screen, whose EDID prefers the 1024x768 that is also the current mode. A real card's driver would offer only the monitor's modes.
- **`bochs` driver**: reads the base block from BAR 2 once at start (byte reads, volatile) and says one line: `[bochs] the monitor: RHT "QEMU Monitor" (EDID 1.4), its own mode 1024x768 at 75 Hz`; `[bochs] no EDID: the common modes offered` when the header is not there (`edid=off`); `... is not usable (BadChecksum(..)) ...` for a broken one. The list answer is built from `offered`, whole sizes only (one that might not fit is left out, never cut), in a 512-byte text: with QEMU's EDID the list is about 210 bytes, more than the old 192.
- **`mode`**: reads an answer of up to 512 bytes (it was 192: the longer list would not have been received whole).
- **Makefile**: `cd edid && cargo test` in the host tests, after `bochs`. `user/Cargo.toml`: `edid`.

## Bugs

1. **Found reading QEMU's generator against the standard (QEMU's, not TheTaaJ's):** `edid-generate.c` names the established-timings-III bit at byte 8, bit 1 "1440x1050"; in VESA's table (E-EDID A2, table 3.29) that bit is 1400x1050 at 60 Hz. The parser reads the standard's 1400x1050. Evidence: QEMU's other ten bits there match the table exactly (1280x768 byte 7 bit 6, 1360x768 byte 8 bit 7, 1920x1200 byte 10 bit 0, ...). No fix of ours needed; noted so nobody "corrects" the table to QEMU's.
2. **My own, caught by a test before commit:** the refresh of an interlaced detailed timing was doubled (120 Hz for 1080i60). A detailed timing's vertical numbers are one field's, so the pixel clock over its total is already the field rate, which is what "60" in 1080i60 means (Linux's `drm_mode_vrefresh` gives 60 too). Fixed; `range_limit_offsets_and_interlaced_timings` checks 1080i at 74.25 MHz is 1920x1080 at 60, interlaced.
3. **Would have been one with the longer list:** the driver's answer text and `mode`'s receive buffer were 192 bytes; the list with QEMU's modes is about 210, so the text would have cut the last size in two and `mode` would not have received the message. Both are 512 now, and the driver leaves out a size that might not fit rather than cut it.

## Tests

- `edid`: 7 host tests. QEMU's EDID is built step by step from `qemu_edid_generate` (each step as in the C code: the vendor id, model 0x1234, week 42 of 2014, version 1.4, 0xA5 input, the size from 100 dpi, sRGB chromaticity in float as C does, the DTD from `generate_timings` at 75000 mHz, the xtra3 descriptor, `edid_fill_modes` with its mode table and slot rules, the ranges, the name, the checksum), with a few bytes checked by hand against the C so a slip there is not hidden by the same slip in the parser (RHT = 0x4914; 1280x800's clock 10730 = 0x29EA; the chromaticity bytes come out EE 91 A3 54 4C 99 26 0F 50 54, the well-known sRGB ones). Tests: QEMU's default (who, 32x20 cm, 1280x800 at 75 Hz with every timing field, the range limits, the descriptors in order); the boot tests' 1024x768 EDID's modes in order (1 + 3 established + 8 standard + 6 established III); bad checksum, bad header, all zeros and all ones (what `edid=off` reads), 127 bytes, version 2, 384 bytes read as the base block; no detailed timing, a timing only in a later descriptor (not preferred), 1.3 with and without feature bit 1; standard timings with each aspect ratio (16:10, 1:1 before 1.3, 4:3, 5:4, 16:9), the refresh, empty slots (01 01, 00 00, 20 20), an FA descriptor's six more; established bits (720x400, 1024x768 interlaced) and texts (13 bytes without a line feed, a serial, a byte that is not ASCII); range-limit offsets.
- `bochs`: 4 (1 new): the list with no EDID is exactly the old one; with QEMU's 1024x768 EDID (its 128 bytes written out) the old list then the monitor's 12 others; a monitor preferring 1280x800 put right after the current, or first with no current mode; the video memory filtering the monitor's modes (4 MiB: 1360x768 yes, 1280x1024 and 1440x900 no; 2 MiB: the preferred 1024x768 left out).
- Mutations, each undone: the checksum check skipped - `a_bad_checksum_header_or_length_is_refused` fails; aspect 00 read as 16:9 - two tests fail; the preferred not put in the list - the `bochs` test fails.
- `cargo check --release` of `bochs` and `mode` for x86-64 and `aarch64-unknown-none`: clean; clippy: no warning in the new or changed code (`edid` none; `bochs` crate's one `is_multiple_of` warning is old).
- Not booted (no QEMU in this round).

## What is still missing

- **A boot check of the new line**: `mode64-test` should see `[bochs] the monitor: RHT "QEMU Monitor" (EDID 1.4), its own mode 1024x768 at 75 Hz`; `mode-test.sh` is TheJat-WSL's file, so the line is proposed, not added.
- **Extension blocks**: CTA-861 (its detailed timings and video data block: QEMU's 1920x1080, 3840x2160...) and DisplayID (QEMU's only timing for screens of 4096 or more, which have no DTD). The base block's preferred covers every screen under 4096 pixels a side.
- **Using the size**: the display's scale (K124) and touch's thresholds in millimetres from `size_cm` and the DTD's mm; lid-1's inside or outside screen.
- **The other drivers**: virtio-gpu's `GET_EDID` and Intel's GMBUS will feed the same crate; the loaders (TheBootloader) still have their own reading of the first timing.
- **Range limits** are read but not used to filter: a GTF/CVT-capable monitor's modes beyond its list need the timing formulas.

## The goals

The monitor's own modes and size known after the boot, with one parser for every driver (K217's driver model), and no change for a screen without an EDID or for any boot test's matched line.

## Testing note

- Host: `cd edid && cargo test` (7), `cd bochs && cargo test` (4).
- Boot (not run in this round): `make mode64-test` must pass unchanged; its log should also have `[bochs] the monitor: RHT "QEMU Monitor" (EDID 1.4), its own mode 1024x768 at 75 Hz`, and `[bochs] asked for the modes:` the old nine then `2048x1152 1920x1200 1600x1200 1680x1050 1440x900 1280x960 1280x768 1360x768 1400x1050 1792x1344 1856x1392 1920x1440`.
- By hand: `make run64` (QEMU's default 1280x800 EDID) then `mode` lists 1280x800 first; `-device VGA,edid=off` gives `[bochs] no EDID: the common modes offered` and the old list.
