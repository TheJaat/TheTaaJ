# K281: NVMe's shadow doorbells - the register only when the controller asks (doorbell-2)

*Journal entry #1060 · MaK-WSL/devices, the night of 2026-12-18/19. On `doorbell-1` (3b14748a6), whose journal planned this step: virtio-blk's EVENT_IDX there, the same idea here for the PC's other disk. TheKernel: nvme-test's DMA size (1136 -> 1144 KiB).*

## Why

memrw-1 (entry 944) measured one disk write's ~130 µs under QEMU and found ~10 µs of it is starting the device - its doorbell, one exit to the hypervisor per request. doorbell-1 removed most of those for virtio-blk. NVMe has the same thing, since NVMe 1.3: **Doorbell Buffer Config** (admin opcode 0x7C). The driver gives the controller two pages. In the first it writes every new SQ tail and CQ head. In the second, the EventIdx page, the controller says up to where it has looked. The driver writes the real register only when the controller asked to be told. A controller that is busy, or that polls the page by itself, finds new entries without a single exit. QEMU's nvme device offers it, and so do the emulated NVMe controllers of the clouds; Linux has used it since 4.12 (`nvme_dbbuf_update_and_check_event`).

## What changed

All in `nvme/` (the library), `user/src/bin/nvme.rs` (one line), and TheKernel's `nvme-test.sh` (one number):

- **`dbbuf` module.**
  - `OACS_DOORBELL_BUFFER` (IDENTIFY controller bytes 256-257, bit 8), read into the new `Controller::doorbell_buffer`.
  - `sq_tail`/`cq_head`: the slots' offsets, which are the doorbell registers' offsets from 0 (2y and 2y+1 times 4 << CAP.DSTRD).
  - `fits`: whether every queue's slot fits in a page (with a huge DSTRD it may not).
  - `need_event`: when to ring - see below.
- **Two pages of DMA memory** (`layout::DOORBELL_BUFFERS`), just before the more queues and past the scratch page.
  - `needed_for` grows by two pages, so the device table (`devices`' `NVME_DMA_PAGES`, made from `needed_for(8)`) gives 1144 KiB, not 1136, and depth 8 is kept.
  - The pages are taken only if the slots and the scratch page leave them spare. Depth, slot size and `data_max` are worked out exactly as before, so a memory of one slot's worth (`needed(...)`) is unchanged and simply goes without.
  - They are in the driver's own DMA memory, which the kernel already maps for the device (and through the IOMMU, K27), so nothing new is mapped.
- **`doorbell_buffers()`, at the start of `create_io_queues`**, so it runs after every enable, including `reset_failing`'s - a controller reset forgets the buffers.
  - Zeroes both pages: the new queues' tails and heads start at 0, and an EventIdx of 0 asks for the first doorbell.
  - Sends 0x7C with PRP1 = the shadow page and PRP2 = the EventIdx page.
  - Writes the admin queue's current tail and head into its slots.
  - Ends in `Doorbells::Shadow`, or `NotOffered` / `NoRoom` / `Refused`, and those three ring as before.
- **`ring()`** replaces the four register writes (`run`'s SQ and CQ, `begin_at`'s SQ, `poll`'s CQ). With the buffers:
  1. the new value is written to the shadow slot;
  2. a full fence, so that the controller, if it reads the EventIdx before it sees the new value, will see the value when it next looks at the shadow;
  3. the EventIdx is read;
  4. the register is written only if `need_event(event, new, old, entries)`.
  - The admin queue is always rung (as Linux, which leaves it out altogether). Its slots are kept equal to its registers anyway, so a controller that read them would never find a stale 0 there.
- **`Disk::doorbells`** is public, and the driver prints it on a line of its own after the start line, which the tests match whole (nvme-test, iommu-test's `STARTED`). For example: `[nvme] shadow doorbells: the I/O queues' tails and heads in memory, the registers rung only when the controller asks (Doorbell Buffer Config)`.

### `need_event` and a queue that wraps at its size, not at 2^16

Linux's formula is `(u16)(new - event - 1) < (u16)(new - old)`, though NVMe's indices go round at the queue's size (16 here, up to 65536), not at 65536. It is still exact for every index below the size:

- **No wrap (old <= new).** The right side is `new - old`. The left side is below it exactly when `old <= event < new`: the plain interval test.
- **A wrap (new < old).** The right side is `65536 - (old - new)`.
  - An event below `new`: the left side is `new - event - 1`, smaller (ring).
  - An event at or past `old`: the left side is `65536 + new - event - 1`, smaller exactly when `event >= old` (ring).
  - An event in between (`new <= event < old`): `65536 + new - event - 1 >= 65536 + new - old`, not smaller (no ring).
- So it rings exactly when the event is among the entries just given, going round. This holds for any size up to 65536, which NVMe's 16-bit queue sizes cannot pass.

The test checks it against that plain definition for every (old, new, event) of queues of 2, 3, 4, 5, 7, 16 and 64 entries, and at the edges of a 65536-entry queue.

One guard was added: an EventIdx at or past the queue's end is no index - a broken or not yet written page - and is rung. A doorbell too many costs an exit; one too few, a command that waits for ever.

## Bugs

- **Caught in review: the admin queue's slots.** The first version left the admin queue out of the shadow page altogether, as Linux does, and its slots stayed 0. The standard does not say a controller must ignore them for queue 0. One that read them would see a tail of 0 after a reset's admin commands, and lose or repeat them. Fixed: `ring` writes the admin queue's slots too, before ringing its register as always, and `doorbell_buffers` writes the admin queue's current tail and head when the buffers are given (the IDENTIFY and SET FEATURES commands before it have moved them). `the_admin_queue_keeps_its_doorbells` checks both slots equal the controller's queue.
- **Caught by the tests, in the simulator: a polling controller's first EventIdx.** The simulated "polls" controller only wrote its EventIdx after running a queue, so the first command on each new queue found the zeroed page's 0 - "asked" - and rang once per queue (1, 2 and 4 doorbells in three tests). That is the right behaviour for the driver (0 asks for the first doorbell). The simulator now writes the EventIdx as each queue is made, as a polling controller would.
- **The device table's DMA size changes** (1136 -> 1144 KiB). Not a bug, but nvme-test matches the start line's size whole, so TheKernel's `nvme-test.sh` changes with it. Nothing else matches it (searched: scripts, Makefile, testing notes; the old journals 317 and 346 quote the old size as history).

## Tests

- `cd nvme && cargo test`: 45 passed (34 before, 11 new):
  - `need_event_is_the_interval_just_given_going_round`: every case of the small queues, and the 65536 edges.
  - `the_shadow_slots_are_where_the_doorbells_are`: offsets equal the registers' minus 0x1000 for DSTRD 0-3 and queues 0-4; `fits`.
  - `a_controller_without_doorbell_buffers_is_not_asked`: no OACS bit, no 0x7C, registers rung.
  - `the_doorbell_buffers_are_two_pages_before_the_more_queues`: OACS read, depth kept, pages placed past the last slot and the scratch, shadow tail and head current after traffic.
  - `a_controller_that_polls_is_never_rung_for_io`: 40+ commands (transfers, 4 slots in flight, 5 rounds, a flush), and **0 I/O register writes**.
  - `the_admin_queue_keeps_its_doorbells`: APST's SET FEATURES after the buffers are given still rings both admin registers; the admin slots match.
  - `a_refused_doorbell_buffer_config_leaves_the_registers`.
  - `one_slots_memory_has_no_room_for_the_buffers`: data size as before.
  - `doorbells_too_far_apart_for_a_page_go_without`: DSTRD 10.
  - `a_reset_gives_the_buffers_again_zeroed`: a second 0x7C after `reset`; the simulator refuses buffers that are not zero.
  - `four_queues_shadowed_each_in_its_own_slot`: K79's four queues, 0 doorbells, each queue's tail in its own slot.
- The simulator learnt the command: OACS bit 8, 0x7C (checks: the controller offers it, before any I/O queue exists, two distinct page-aligned pages, both zero, not on a queue), CQ heads read from the shadow page, EventIdx written as QEMU does ("rung": up to its head, so every entry is asked for) or as a polling controller ("polls": looks at the shadow page on each `pause`, never asks), and doorbell counts.
- **Mutations**, each restored after: always ringing (3 tests fail), never ringing (1), pages not zeroed (1), the formula without its `- 1` (2), no past-the-end guard (1).
- `cd devices && cargo test`: 97 passed.
- `nvme` bin: clippy (release, x86-64) has no warnings in the nvme files; `cargo check --target aarch64-unknown-none` clean.
- No boots (the night tests are TheJat-WSL's).

## What is still missing

- **The measure.** QEMU's nvme writes its EventIdx up to where it has run, as the "rung" mode, so with one command at a time it asks for every doorbell, and nothing is saved. The saving comes with several commands in flight (`depth` 8, K10), where the controller is still busy when the next tail is written. memrw-1's A/B (`QUICK=1 make smallfiles64-test SMALLFILES_LINUX=` on KVM, two runs each side) will say how much. If it is little, the next step is the batching doorbell-1 named: several queued requests given, one doorbell.
- **A count of doorbells against commands** in `nvme`'s statistics, to see the saving on a boot without a stopwatch.
- QEMU's nvme only polls the shadow page when its own timer runs, so it may add latency to a lone command where the register rang at once. Linux has used it for years without that showing, but the A/B should look for it in the single-file numbers.

## The goals

- **Fast, measured:** an exit per request was 10 µs of 130 in memrw-1's measure; this takes away the ones a busy controller does not need, on the disk most PCs and clouds have.
- **Correct before fast:** the formula is proven for every queue size NVMe allows, checked exhaustively against its definition, and every path that cannot use the buffers (not offered, no room, refused, huge DSTRD) is the old code, tested.
- **Microkernel:** all in the user-space driver and its library; the kernel only changed a test's expected number.

## Testing note

- Host: `cd nvme && cargo test` (45), `cd devices && cargo test` (97); `nvme` built for x86-64 (clippy) and AArch64 (check).
- Boots to run:
  - **nvme64**: the start line with **1144 KiB DMA** (the changed pattern in TheKernel's `nvme-test.sh`), the new `[nvme] shadow doorbells: ...` line on both machines, and the reads and writes as always.
  - **iommu64** (its nvme boot): the buffers are inside the IOMMU-mapped DMA memory; `STARTED` must still match, and no fault reported.
  - **smallfiles64 A/B**: `QUICK=1 make smallfiles64-test SMALLFILES_LINUX=` on KVM, two runs on `doorbell-1` and two on this branch, µs per file.
