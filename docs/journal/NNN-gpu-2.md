# What the GPU is sent: only what changed, in one go (gpu-2, K229's first step)

*Journal entry #NNN · MaK-WSL/desktop (Track F of the night of 2026-12-09, the user's "finish all the work overnight"): K229's first step - the display's changes reach a virtio GPU as the rectangles that changed, batched, and the CPU's damage list joins what it must, not everything.*

## What was missing

- **K229 asks for the screen composed on the GPU**, virtio-gpu's 3D (virgl) in QEMU first. **virgl cannot run on this machine:** QEMU here has `virtio-gpu-gl-pci` and `-display egl-headless`, but WSL2 has no DRM render node, and QEMU stops at once: `egl: no drm render node available`, `egl: render node init failed`. A step that cannot be tested here is not one to build tonight.
- **The next step that can be measured:** what the display sends a virtio GPU (K123). The display kept *one* rectangle, the union of everything it drew since the last flush, and the driver joined every flush waiting into one again. An arrow moved at the top left and a clock changed at the bottom right became the whole screen, copied to the host. Each flush was two commands, each waited for (TRANSFER_TO_HOST_2D, then RESOURCE_FLUSH, fenced).
- **The CPU's damage list did the same:** `gui::desktop::Damage` keeps four rectangles; a fifth joined all five into one that holds them all.

## What was done

### The GPU's flushes (`virtio::gpu::Batch`, `user/src/bin/gpu.rs`, `display.rs`)

- **`virtio::gpu::Batch`** (new, host-tested): up to `BATCH_MAX` (8) rectangles kept apart. One inside another adds nothing; those inside a new one go. A ninth joins the two (of the nine) whose union wastes the fewest pixels, so what is copied grows as little as it can.
- **The display** keeps a `Batch` of what it drew (`Screen::touch`), not a union, and sends all of it in **one message** (16 bytes a rectangle).
- **The driver** gathers every message waiting into a `Batch`, then puts each rectangle's TRANSFER_TO_HOST_2D and RESOURCE_FLUSH in the queue **at once**, in their own slots of the command page (64 bytes a command, 32 an answer: 16 of each fit), tells the device **once**, and waits **once**. Only the last flush is fenced: the device does a queue's commands in order, so its answer means the whole batch is on the screen - the one wait a vertical blank would be. `gpu::flush` takes `Option<u64>` for the fence.
- **What a batch costs is reported** (`display bench` on a virtio GPU): after each part of the bench the display sends a report request (a rectangle whose x is `u32::MAX`, y the part), and the driver prints the batches, the rectangles, the pixels copied to the host, what joining each batch into one rectangle would have copied, and the time a batch took, on average and at most.
- **A third part of the bench**: two 16x16 changes at opposite corners, 100 frames.

### The CPU's damage (`gui::desktop::Damage`)

- The same rule, for four rectangles: one covered adds nothing, a fifth joins the cheapest pair. Host-tested: the arrow at one corner of a 1024x768 screen, the clock at the other and three small changes draw under 3000 pixels, not the screen.

### Why not a resource per window

The plan named a resource per window on virtio-gpu 2D. 2D has no command that draws one resource onto another: a scanout shows one resource, whole or a rectangle of it. So a resource per window would still need the CPU to compose into the screen's resource, and would only add copies. It waits for 3D (virgl, or a real card's K217), where the host composes.

## Measurements

The desktop benchmark's new boot (`deskbench64-test`, `LOG.gpu`): QEMU's `virtio-gpu-pci` alone, an 800x600 screen, 1 CPU, under KVM, on MaK-WSL, two boots each. Before is `main` (the joined rectangle, two waits a flush; its driver given only the report, nothing else changed); after is gpu-2 before the overlap fix (bug 3), then with it.

| | before (`main`) | gpu-2 | gpu-2, overlaps joined |
|---|---|---|---|
| part 0, many small changes: us a batch (longest) | 432-506 (2028-5749) | 110-162 (247-1117) | 120-134 (594-706)* |
| part 1, the whole screen: us | 349-435 | 255-324 | 220-341* |
| part 2, a window dragged: pixels copied | 3 535 632 | 1 964 928-5 875 692 | 797 736* |
| part 3, two far corners: pixels copied (us a batch) | 960 000 (206-368) | 1 024 (99-128) | 1 024 (81-123)* |
| the display's composition, median | 222-233 us | the same | the same |

\* measured with two `cprimes` busy on the one CPU (the priority measurement below, its default-priority boots): under load, and still the best.

The compositions are the CPU's and did not change (222-233 us for the whole 800x600 screen); what changed is what reaches the host and how often the driver waits: a quarter of the time a batch for small changes, a 937th of the pixels for two far corners, and a quarter of them for a drag.

### The GPU driver's priority: measured, left at the default

init gives the display interactive priority (-5) and the GPU driver none. As the driver is on the way from a key to the screen, it was tried at interactive too (in `start_gpu`, beside sound-3's `start_audio`), with two `cprimes 900000000` busy on one CPU:

| driver at | part 0 longest | part 1 | part 2 longest | drag |
|---|---|---|---|---|
| default | 594-706 us | 220-341 us | 219-241 us | 4741-4770 frames/s |
| interactive | 20 001-20 014 us | 17 465-17 671 us | 262-16 424 us | 2936-4688 frames/s |

Worse: stalls of about one time slice (20 ms). The likely cause (not traced): at the same level as the display, the driver and the display take turns by slices - the display's wait for room then lasts the slice out - where a driver below it runs at once whenever the display waits, and the busy programs at the same default level take turns with it but never starve it. So the change was not made: the measurements did not support it. Goals kept: nothing changed in init; the priority stays init's decision.

## Bugs

1. **The bench's reports were lost on one CPU.** Evidence: in the first A/B (TCG, `SMP=1`) the log had `[gpu] bench part 0:` and nothing after it - parts 1-3 missing, the test waiting out its time. Cause: the display sent each part's report with `let _ = taaj::send(...)`; with the driver still busy with the last batch the channel was full, and the report was dropped without a word. Fix: the display waits for room and sends again (commit "the bench's reports wait for room"). Proof: bug 2.
2. **The wait for room never ended on one CPU.** Evidence: after fix 1, the same boot still stopped after part 0. Cause: the display waited with `yield_now`, and a yield goes only to threads of the same priority or higher - the display is interactive, the GPU driver at the default, so on one CPU the driver never ran to empty the channel. Fix: `taaj::sleep(1)` (commit "the bench's reports wait asleep, not yielding"), with a comment saying why. Proof: every boot since has all four parts (the tables above, eight boots).
3. **A dragged window's old and new frames were copied twice.** Evidence: gpu-2's first KVM measurement, part 2: 1 964 928 and 5 875 692 pixels copied where the union of what changed was 401 964 and 797 736 - more than `main`'s one joined rectangle (3 535 632). Cause: a `Batch` (and the display's `Damage`) kept rectangles apart until full, however much they overlapped; a window moved a pixel is two frames that are nearly one, and their overlap went to the host twice. Fix: a rectangle is joined with one it overlaps when their union costs no more than the two apart (`virtio/src/gpu.rs`, `gui/src/desktop.rs`; test `a_batch_joins_rectangles_that_mostly_overlap`). Proof: part 2 now 797 736 pixels in two batches (the table's last column).

One found in the plan: "a resource per window" does nothing on 2D (above).

## What is left

- **virgl** (K229's real step): on a machine with a render node - TheJat-VM's VMware has none either; a Linux PC with a GPU, or QEMU with `-display egl-headless` where `/dev/dri` exists. The display then gives each window a 3D resource and the host composes.
- **Real cards** (K217) after that.
- **The display's own compositions** are still on the CPU (~0.5 ms for the whole screen, entry 147): only what reaches the GPU changed here.

## Testing note

- `cd virtio && cargo test`: 30, among them `a_batch_joins_rectangles_that_mostly_overlap`, among them `a_batch_keeps_far_apart_changes_apart`, `a_batch_drops_what_is_covered_and_ignores_the_empty`, `a_full_batch_joins_the_cheapest_pair`; the commands' layout test checks an unfenced flush.
- `cd gui && cargo test`: `damage_beyond_four_rectangles_joins_the_cheapest_pair` (was `..._becomes_one_that_holds_them`).
- `make deskbench64-test`: a third boot, a virtio GPU's screen, `display bench`. Look for `[gpu] bench part 1:`, `part 2:`, `part 3:` and `[display] two corners changed each frame: 100 frames`. The test checks they were printed and that no flush failed - not how fast.
- `make screen64-test`'s virtio GPU boot (K123) draws and flushes through the new path.
- Boots, on the whole stack (gpu-2, desktop-4, desktop-5), under the lock, KVM, on MaK-WSL, 2026-12-09: `deskbench64-test`, `gui64-test`, `screen64-test`, `edit64-test`, `boot64-test`, `aarch64-gui-test`, `aarch64-test` passed (with desktop-4 and desktop-5 on top; the ones `touched-parts.py` picks for virtio, gui and the display).
