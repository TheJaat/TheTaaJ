# Two monitors on one GPU, a scale each; the screens' memory in pieces (desktop-6, K232)

*Journal entry #408 · MaK-WSL/desktop (Track F, wave 2 of the night of 2026-12-09): K232's next step. Stacked on `desktop-5`.*

## What was missing

- **The GPU's screen was one DMA allocation**, and the kernel gives a device at most `abi::device::DMA_PAGES_MAX` pages (2 MiB) at a time and 512 pages in all: the driver chose the biggest screen that fitted, 800x600, whatever the device offered. desktop-5's journal measured it: one 1024x768 screen does not fit, nor two of any useful size.
- **One monitor.** virtio-gpu reports up to 16 outputs (scanouts); the driver used the first.
- **A scale per screen** (desktop-5) had only one screen to be used on.

## What was done

### The screens' memory in pieces (kernel, `gpu`, init)

- **`abi::device::DMA_PIECES` (op 8):** one memory object made of contiguous runs of at most `DMA_PAGES_MAX` pages, its runs written out as `[count, (physical, pages)...]` (at most `PIECES_MAX`, 64). Only a **display controller** may ask (PCI class 3 - the GPU, never a disk or a network card), and only for up to `SCREENS_PAGES_MAX` (16 x 2 MiB = 32 MiB: two 2560x1600 screens) beside its usual 2 MiB. The kernel allocates runs of 2 MiB, halving a run's size when memory is fragmented (never below 16 pages), zeroes them, makes them uncached on a CPU that is not coherent with the device, and on x86 maps each run in the device's IOMMU domain, as it does a usual grant.
- **For the CPU it is one framebuffer:** the object maps as one linear range, so the display draws into it as it always has. **For the device it is a list:** RESOURCE_ATTACH_BACKING takes the runs as its entries (`virtio::gpu::attach_backing_pieces`).
- **init** asks for the pieces when it starts the driver and sends them on the info channel ("pieces" and the runs, with the object); the driver keeps its old single-object path for a machine whose GPU is not on PCI (AArch64's virtio-mmio: `DMA_PIECES` answers NotFound there).
- **The device's own size:** with room, the driver takes the size each enabled output reports (`GET_DISPLAY_INFO`), 1280x800 for QEMU's default, where it took 800x600 before.

### Two monitors (`gpu`, `display`, `gui::screen`)

- **One resource, side by side:** the driver makes one resource as wide as the outputs put next to each other (`virtio::gpu::side_by_side`), and gives each output its rectangle of it (SET_SCANOUT takes a rectangle). A flush is a rectangle of that resource, so the flushes are as they were.
- **The monitors' list** goes from the driver to init with the framebuffer ("framebuffer", the framebuffer, then `count` and each monitor's x, y, width, height), and from init to the display at the end of its INFO message only - the terminal's INFO is unchanged.
- **`gui::screen::Layout`:** the monitors, each with **its own scale** (2 for a high-DPI panel, by the same rule as one screen's, K124) and its place on **one desktop** spanning them (`desk_x`); `parts()` splits a rectangle of the desktop into each monitor's part, `to_screen` takes a desktop point to its monitor's pixels. Host-tested (4 tests).
- **The display draws one desktop:** windows, the panel and the pointer are on the desktop as before; `present` copies each monitor's part of the back buffer to its part of the framebuffer, scaled by that monitor's scale. Windows move between monitors as anywhere on the desktop; the pointer's arrow is drawn again at the other scale when it crosses.
- **Monitors turned on and off while running (Ctrl+Alt+P):** QEMU without a window (`-display none`, every test) enables only output 0 - a second monitor is reported as not connected, and no property of the device changes that. As `xrandr --auto` does on Linux, Ctrl+Alt+P (or a window's `Request::Setting { kind: MONITORS, value }`, `abi::display::MONITORS` = 22, in `idl/display.idl`) asks for one monitor or two: the display lays the desktop out again (an output with no size of its own gets 1024x768, the most common), checks it fits in the screens' memory, sends the driver a LAYOUT message on the flush channel (x = `u32::MAX - 1`, y the count, then each rectangle), and the driver turns the scanouts off, drops the resource, makes the new one in the same pieces, and shows each output its part. Windows left wholly outside a smaller desktop come back to its edge (`Desktop::set_screen`, host-tested). The window manager is told the new screen (as after its own restart).

### Measured (KVM, MaK-WSL, `display bench`)

| Screen | Composition (median) | Dragging a window | Part 0: a batch | Whole screen flushed |
|---|---|---|---|---|
| 1280x800, one monitor (`deskbench64-test`) | 2,553 us | 477 frames/s | 134 us | 3,303 us |
| 2560x1440 (scale 2) + 1024x768: one desktop 2304x768, 4.47 M pixels (`screen64-test`) | 10,051 us | 144 frames/s | 428 us | 3,158 us |

Composition grows with the pixels drawn (3.6 times the pixels, 3.9 times the time): the scaled copy to a 2560x1440 panel is most of it. The screens' memory costs 32 MiB of the machine's RAM for a GPU, given whether one monitor or two is on (What is left).

## Bugs

1. **A second output stayed dark however QEMU was started.** Evidence: booted with `-device virtio-gpu-pci,max_outputs=2`, the driver said `1 screen(s) side by side, 1280x800`: GET_DISPLAY_INFO reported output 1 not enabled. Cause: QEMU 10.2.1 enables an output only when a user interface shows it; with `-display none` only output 0 is enabled, and the device has no property to enable more (`xres`/`yres` size output 0 only). Fix: monitors are turned on while running - Ctrl+Alt+P and `MONITORS` (above) - and an output with no size of its own is given 1024x768. Proof: `screen64-test`'s new boot: `[gpu] the screen laid out again: 2 output(s), 2560x1440 1024x768, 3584x1440 in all`, and QEMU's screendump of output 1 (`screendump FILE gpu0 1`) is 1024x768 with the desktop's amber band in it.
2. **The test's pointer did not reach the second monitor.** Evidence: `FAIL: the pointer did not reach the second monitor`; the click was at `(1275, 360)`, not `(1640, 360)`. Cause: one `mouse_move 1000 0` - QEMU's PS/2 mouse sends at most 127 a report and keeps the rest until the next move (gui-test.sh says so, at 120 a step): the pointer went 635. Fix: ten moves of 100. Proof: the boot's `[display] left button at (1640, 360)` (Testing note).
3. **The screendump of the second output was asked wrongly.** Evidence: the first try, `screendump -d gpu0 -p 1 FILE`, wrote no picture. Cause: QMP's `screendump` has `device` and `head` arguments; HMP's takes them by position (`screendump FILE gpu0 1`). Fix: positional, with `id=gpu0` on the device. Proof: both pictures, 2560x1440 and 1024x768, checked by size and pixels.
4. **`screen-test.sh` expected the old size.** Evidence: its GPU boot required `a 800x600 screen`. Cause: not a regression - the screen is now the device's 1280x800 (the pieces). Fix: the check requires the new line, with the pieces. Proof: `screen64-test` passed.
5. **MONITORS took a display message number already taken.**
   - **Evidence:** Track B found it on 2026-12-10. `PANE`, display message 22, from term-3 and announced in the mailbox, and this branch's `MONITORS` was 22 too. Either merged after the other would have had one message mean two things.
   - **Cause:** the number was taken as the next after `THEME` (21) on this lane's own branches, without reading the mailbox or the other lanes' branches.
   - **Fix:** MONITORS is 23. Before choosing, every branch tip of both repositories (`idl/display.idl`, `protocols/src/display.rs`, `abi::display`) and the mailbox were read: 22 was the highest taken. 23 is announced in the mailbox.
   - **Proof:** `make idl-check` and `protocols`' tests pass with 23; no branch of either repository claims 23 for anything else.

## What is left

- **The screens' memory as the monitors need it:** 32 MiB is given at start whatever is on; the driver could ask for the pieces when a layout needs them (and give them back), as Linux's virtio-gpu driver allocates a resource per mode set.
- **Monitors side by side only,** left to right in the outputs' order; placing them (above, mirrored) is the settings window's next row.
- **Hot-plugging:** virtio-gpu's config-change interrupt (a monitor connected) is not read; Ctrl+Alt+P stands for it.
- **The panel spans the desktop;** a panel per monitor, and maximising to one monitor, are the window manager's next step.
- **K229's composition on the GPU** (virgl) and K230 (docs/gl.md).

## Testing note

- Host: `cd gui && cargo test` (145: `screen::` 4 new, `a_window_left_outside_a_smaller_desktop_comes_back_to_its_edge`), `cd virtio && cargo test` (32: `side_by_side`, `attach_backing_pieces`).
- `make idl-check`: `display 1 Monitors 23 count:u8` appended to `idl/abi.lock`.
  - It was 22 at first. `PANE` (Track B's term-3) had taken 22 and announced it in the mailbox; the clash was found on 2026-12-10, before either branch was merged.
  - MONITORS is now 23 in `abi::display`, `idl/display.idl`, the lock, and the generated Rust, C and page. It was the highest number free on every branch of both machines, and is announced in the mailbox.
- Boots under the lock, KVM, MaK-WSL, 2026-12-09 (the ones `touched-parts.py` picks, and the desktop's): `screen64-test` - the GPU boot at 1280x800 in pieces, and the new two-monitor boot (both outputs' pictures, the click on the second, the bench); `deskbench64-test`, `gui64-test`, `boot64-test`, `aarch64-screen-test`, `aarch64-test` passed.
