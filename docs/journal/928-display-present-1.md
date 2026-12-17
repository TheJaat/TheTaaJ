# The display's copy to the screen, a row at a time (display-present-1)

*Journal entry #928 · MaK-WSL/desktop, 2026-12-17. On `onecpu-1`. K212's printed-line part. onecpu-1 found that a line a program prints in the terminal costs 1.5-2 ms of CPU on one CPU, most of it in the display. This entry finds where that goes and fixes it in `gfx`: the copy from the display's back buffer to the framebuffer went pixel by pixel, with two 64-bit divisions per pixel, even at scale 1.*

## Where a printed line's time went

CPU per process from `ps` before and after `sh p24` (24 chello starts printing their line) and `sh n24` (the same, to /dev/null), on one CPU under KVM, three boots of each:

| process | p24 | n24 | per printed line |
|---|---|---|---|
| display | 49-60 ms | 5-9 ms | about 1.8-2.3 ms |
| term | 16-20 ms | 4-6 ms | about 0.5-0.6 ms |
| logd | 12-17 ms | about 0 | about 0.5 ms |

So the display was the big part. Its own benchmark (`display bench`, K114) says one composition of the whole 1024x768 screen took a median 2.2-3.6 ms. That is far too much for 3 MiB: a plain memory copy of the same size took 0.12-0.22 ms in the same boot.

## The cause

A temporary timing in `display bench` split one composition in two:

| | median |
|---|---|
| one composition of the screen (compose into the back buffer, then present) | 2.2-3.6 ms |
| present alone (back buffer to framebuffer) | 2.0-3.1 ms |
| a 3 MiB copy between two ordinary buffers | 0.12-0.22 ms |

Presenting was nearly all of it. `Screen::present` copies through `gfx::Surface::copy_scaled_at` (each monitor its scale, K232). That function had one loop for every scale: for each destination pixel, the source pixel `(x - landed.x) / scale`, a 64-bit division per pixel plus one per row. At scale 1 that is 786,432 divisions for a whole screen. Composing the back buffer itself (`Surface::copy`, `blend`) goes a row at a time with `copy_from_slice` and was not the problem.

**The framebuffer's memory type was ruled out first.** The kernel maps the framebuffer write-through (`Flags::WRITE_THROUGH`, main.rs). On a real PC, write-through over the uncached MTRR the firmware gives PCI memory comes out uncached, so write-combining was the first suspect. A trial kernel set PAT entry 1 to write-combining (as Linux does) and checked every CPU had the same PAT. Under this KVM, presenting went from 2.0-3.1 ms to 2.0-2.1 ms: no real change, so not the cause here. That patch is kept apart, not in this branch: on a real PC it is likely to matter, but nothing here can measure it (K-list: the real PC's part B).

## The fix

`gfx/src/lib.rs`, `copy_scaled_at`:
- **Scale 1 is `copy`**: whole rows with `copy_from_slice`. Where the pixels land is the same: both move the rectangle as asked, before it is cut to the source (`x - from.x`, `from.x` uncut).
- **Scale 2 and up** (HiDPI monitors, the magnifier, K127/K232): the row's first source pixel and how far into its copies the cut starts are worked out once. Then each pixel adds to a counter, which moves on to the next source pixel after `scale` copies. That is one division per row, not one per pixel.

A test, `scaled_copies_match_the_pixel_by_pixel_definition`, puts both paths against the definition written out pixel by pixel. It covers 144 cases: scales 1-4; rectangles inside the source, across its edges and off it; and landings inside the surface, across its edges and off it. Two mutations were each caught: starting the counter at 0 instead of the cut's offset, and cutting the rectangle to the source before the scale-1 copy (which moves pixels when a rectangle starts off the source).

## The proof

`display bench`, one CPU and two, two runs each:

| | before | after |
|---|---|---|
| one composition of the 1024x768 screen | median 2.2-3.6 ms (best 2.0-2.8) | median 0.44-0.61 ms (best 0.39-0.43) |
| present alone | median 2.0-3.1 ms | median 0.12-0.17 ms |

CPU per process around `sh p24`/`sh n24` on one CPU (one boot old, two new, interleaved):

| | old | new |
|---|---|---|
| display, p24 | 44 ms | 12-14 ms |
| display, n24 | 9 ms | 2 ms or less |
| p24 took | 0.19 s | 0.13-0.15 s |

The display's share of a printed line went from about 1.8 ms to about 0.55 ms. `time sh p24` over three interleaved pairs: old 0.13-0.26 s, new 0.12-0.16 s. n24 is unchanged (0.10-0.11 s), as expected: nothing is drawn for it but the prompt.

What a printed line still costs: term about 0.6 ms and the display about 0.55 ms. The display recomposes the terminal's changed area for each batch; when output scrolls, that is the whole pane. Fewer compositions while output streams (at most one a frame) is the next step if this matters again. The registry's refusals (onecpu-1, mail 332) are now the biggest part of a start on one CPU, at 35-45 ms of the 24 starts.

## Seen on the way

- e1000 is charged 13-27 ms of CPU in each 24-start batch, in every boot, with no network traffic. Checked afterwards: **it is billing, not work.** QEMU's 82540EM here has no MSI and no pin the firmware routes, so the driver polls once a tick (`nic_service::serve_lines`), reading only DMA memory.
  - Idle, the poll costs about 15 us a tick: 4-6 ms over 3 s of `sleep 3`, three boots.
  - The same `sh n24` with the card left out (`QEMU_ARGS="-nic none"`, three interleaved pairs) took the same time: 0.10 s against 0.10-0.13 s with the card. On one CPU, where "worked" equals "took", 20 ms of real work would have shown as 20 ms more.
  - The batch's summed CPU fell by 10-25 ms, with logd showing 1-8 ms in its place. Interrupt time is charged to whichever thread an interrupt finds running, as Linux does without IRQ time accounting, and the serial transmit interrupts (8-16 bytes each, about 14 us a byte under this KVM) are the biggest of these.
  - Nothing to change in e1000. `ps` showing interrupt time apart would make this plain; that is noted, not done.

## Goals kept

| goal | how |
|---|---|
| the microkernel's (K212's condition) | no kernel change; `gfx` is a library in the display's process |
| the same pixels | the pixel-by-pixel test, 144 cases, scales 1-4 |
| HiDPI and the magnifier | the scaled path kept, made cheaper; screen64-test (the magnifier's pictures) and gui64-test passed |

## Testing note

- `cd gfx && cargo test`: 20 passed, the new test among them. Two mutations caught (see above).
- gui64-test, aarch64-gui-test, screen64-test (the magnifier's three pictures, K127), deskbench64-test, edit64-test, aarch64-screen-test, aarch64-edit-test, boot64-test, smp64-test: all passed.
- Measured under KVM on MaK-WSL, one CPU (`SMP=1`), on onecpu-1's test disk with the new `sh` and `chello` (`p24`, `n24`).
