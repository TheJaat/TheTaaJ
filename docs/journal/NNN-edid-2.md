# edid-2 (K217): virtio-gpu's monitors read with the same EDID parser - GET_EDID for every enabled scanout

## Why

edid-1 gave TheTaaJ an EDID parser (the `edid` crate) and its first user, `bochs`. Its "still missing" names virtio-gpu next: a device that offers VIRTIO_GPU_F_EDID answers GET_EDID with the monitor's EDID for a scanout (virtio 1.2, 5.7.6.8), and QEMU offers it by default (`edid=on`). `gpu` never asked: it knew each scanout's size from GET_DISPLAY_INFO but not the monitor - who it is, its own mode, the modes it lists - and fell back on a fixed list of common sizes when the display's own size did not fit its memory.

## What changed

- **`virtio::gpu`**: `FEATURE_EDID` (bit 1) and `WANTED` (the features the driver asks for: the EDID only); `GET_EDID` (0x010a) and `OK_EDID` (0x1104); `get_edid(out, scanout)` writes the 32-byte request (header, scanout, padding); `edid(answer)` gives the blob of an `OK_EDID` answer (header, size, padding, 1024 bytes: `EDID_ANSWER_SIZE` 1056) - None for another answer type (an error such as ERR_INVALID_SCANOUT), a size of 0 or over 1024, or an answer cut shorter than its size says, so never a slice past what the device wrote. `mode_for_monitor(screen, preferred, monitor, sizes, room)`: the display's own size if it fits (as before), else the monitor's preferred, else the monitor's biggest mode that fits (the first of equal areas), else `mode`'s choice from the common sizes; with no monitor it is exactly `mode`.
- **Why the monitor's modes come before the common sizes**: they are what the monitor shows natively; a real screen may not show a common size it does not list. Why `virtio` does not depend on `edid`: the kernel builds `virtio` too and needs no EDID, so the driver does the parsing and hands `virtio` plain sizes; `edid` is only a dev-dependency, for the tests (it changes only `virtio/Cargo.lock`, not the kernel's).
- **`gpu` driver**: `modern::start` is given `gpu::WANTED` (it was 0) and the accepted features are kept: `start` takes a feature only if offered, so a device without F_EDID is set up exactly as before. After GET_DISPLAY_INFO, for every enabled scanout it asks GET_EDID (the answer area zeroed first, so a scanout that does not answer cannot pass off an earlier scanout's EDID as its own), parses the blob with `edid::Edid::parse`, and says one line: `[gpu] the monitor of output 0: RHT "QEMU Monitor" (EDID 1.4), its own mode 1280x800 at 75 Hz`. Without the feature: `[gpu] no EDID (the device does not offer it): the sizes as before`; an error answer, no answer, or a blob that is not an EDID: one line saying which, and the old behaviour. The one place the driver chooses a size - one screen in its DMA memory when the display's own does not fit - now uses `mode_for_monitor` with output 0's monitor (its preferred and its modes without the interlaced, up to 64). The screens in pieces still show each scanout at GET_DISPLAY_INFO's size: QEMU makes the EDID's preferred mode that same size, so there is nothing to choose.
- **`edid` crate**: `Edid::summary()`, a `Display` of the words both drivers print (`RHT "QEMU Monitor" (EDID 1.4), its own mode 1024x768 at 75 Hz`, or `no mode of its own`); `bochs` now prints its line through it - the same text as before, character for character (checked by a test against edid-1's testing note) - so a boot log reads alike whichever driver found the monitor.
- **Boot-test lines**: every matched `[gpu]` line (`screen-test.sh`: `virtio GPU at ...: 1 screen(s) side by side, ...`, `started again (N)`; `prt-test.sh`: `virtio GPU at ...: ..., polled`, `on its pin now`, `a flush on its pin shown`) is unchanged; the new lines contain none of those words. GET_EDID's answer (1056 bytes) sits at `ANSWER_AT` like every single command's, over the batch answer slots, asked only before any batch - a compile-time assertion checks it fits in the command page.

## Bugs

None found in the code changed. One risk weighed, not a bug: a GET_EDID the device never answers (a broken device that offers the feature) costs the 3-second wait of every `gpu` command, and leaves a command outstanding, as any unanswered command already does; the zeroed answer area keeps a stale answer from being read as this one.

## Tests

- `virtio`: 47 host tests (6 new). `get_edid_is_laid_out_as_the_specification_has_it` (the request's 32 bytes; too small a buffer; the constants 1056, 0x1104, bit 1); `an_edid_answer_gives_the_monitor` (an answer with a 1.4 block made to the VESA layout - RHT, "QEMU Monitor", a 1920x1080 DTD, standard timings 1152x864, 1280x1024, 1600x1200 - parsed by `edid`: its summary, its preferred, its modes in order; a 256-byte blob handed over whole, its base block read); `a_bad_edid_answer_is_ignored` (an error answer, OK_NODATA, sizes 0, 1025 and u32::MAX, an answer cut short, a bad checksum, all zeros, 100 bytes - each refused); `without_a_monitor_the_mode_is_the_old_one` (no monitor: `mode_for_monitor` equals `mode` for 6 screens x 8 rooms); `the_monitor_s_modes_come_before_the_common_sizes` (in 7 MiB the monitor's 1280x1024 where the common sizes give 1280x800; 4 MiB its 1152x864; 2 MiB none of its modes fits - the common 800x600; no display size - its preferred; equal areas - the first); and in `modern`, `a_gpu_takes_the_edid_feature_only_when_offered` (offered with VIRGL and others: VERSION_1 and EDID accepted, nothing else; not offered: VERSION_1 only, the queue still enabled).
- `edid`: 8 (1 new): `the_summary_is_the_line_every_driver_prints` (QEMU's 1024x768 EDID gives edid-1's exact bochs words; no preferred and no name: `RHT "no name" (EDID 1.4), no mode of its own`). `bochs`: 4, unchanged.
- Mutations, each undone: `edid()` not checking the answer type - `a_bad_edid_answer_is_ignored` fails; `mode_for_monitor` ignoring the monitor - `the_monitor_s_modes_come_before_the_common_sizes` fails; `WANTED` 0 - two tests fail.
- `cargo check --release` of `gpu` and `bochs` for x86-64 and `aarch64-unknown-none`, and of the kernel for x86-64 and `aarch64-unknown-none-softfloat` (it builds `virtio`): clean. clippy: no warning in the new or changed code (`gpu`'s three are older), `undocumented_unsafe_blocks` clean.
- Not booted (no QEMU in this round).

## What is still missing

- **A boot check of the new line**: `screen64-test`'s virtio-GPU boot should see `[gpu] the monitor of output 0: RHT "QEMU Monitor" (EDID 1.4), its own mode 1280x800 at 75 Hz` (and for its 2560x1440 boot, that size); `screen-test.sh` is TheJat-WSL's file, so the line is proposed, not added.
- **A mode list to set**: `gpu` offers no modes to `mode` (only `bochs` serves `screen.mode`); when it does, the monitor's list is there to offer, as `bochs::Dispi::offered` does.
- **EDID changes**: a display-change event (the config interrupt, now only logged) should ask GET_EDID again with GET_DISPLAY_INFO.
- **Using the size**: the monitor's size in cm (`size_cm`) for the display's scale (K124) and touch, as for `bochs`.

## The goals

One EDID parser for every display driver (K217's driver model): virtio-gpu's monitors now named and their modes known, with no change for a device without the feature, for a bad answer, or for any boot test's matched line.

## Testing note

- Host: `cd virtio && cargo test` (47), `cd edid && cargo test` (8), `cd bochs && cargo test` (4).
- Boot (not run in this round): `make screen64-test` must pass unchanged; its virtio-GPU log should also have `[gpu] the monitor of output 0: RHT "QEMU Monitor" (EDID 1.4), its own mode 1280x800 at 75 Hz`; `make mode64-test` unchanged, its `[bochs] the monitor:` line the same text as edid-1's.
- By hand: `make run64` with `-device virtio-gpu-pci` (and no VGA) gives the line above; `-device virtio-gpu-pci,edid=off` gives `[gpu] no EDID (the device does not offer it): the sizes as before`.
