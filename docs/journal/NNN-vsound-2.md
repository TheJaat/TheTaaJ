# vsound acts on what its queues found (vsound-2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. On `vsound-1` (f67f9db2c) with `virtio-used-1` merged in. TheKernel: vsound-1's, unchanged.*

## Merge order

`sound-8` → `vsound-1` → `virtio-used-1` → **`vsound-2`**. vsound-2 holds both of its parents, so merging it brings in vsound-1 and virtio-used-1 too; virtio-used-1 can also go in first, alone, from main.

## Why

The coordinator: don't leave virtio-used-1's follow-up for merge time. virtio-used-1 made `virtio::Queue` check what the device gives back and report it (`lies()`, `broken()`), and blk, nic, hid and gpu call `taaj::device::check_queue` after each take. vsound-1 couldn't: it is stacked on sound-8, which doesn't have virtio-used-1.

## What changed

- **The merge:** virtio-used-1 into vsound-1. One conflict, in `docs/who-does-what.md`: both branches added their row after the same line. Both rows were kept.
- **`user/src/bin/vsound.rs`:** `check_queue` is called whenever a queue has nothing more to give:
  - the control queue, in the wait for an answer;
  - transmit in `played`, receive in `heard`, and the event queue in `event`.
- **What that does:**
  - The first lie is logged once: `[vsound] the device gave back on its <queue> queue what it was not given, ... (said once)`.
  - A broken queue is logged, and vsound exits with code 9. init starts it again, and its start resets the device.
- The transport's own checks stay. A descriptor whose slot isn't busy is skipped, and the crate checks every length. They are now a second line behind `Queue`'s.

## How I checked it

- `vsound`, `blk` and `init` build for x86_64, and `vsound` for AArch64, with no warnings.
- `cd virtio && cargo test`: 31 pass. `cd vsound && cargo test`: 14 pass.
- **Boot tests:** for the night. `aarch64-sound-test` must not show the new lines (its check already fails on `[vsound] the device (gave back|broke)`), along with `aarch64-test` and `audio64-test`.

## Bugs

None found in this step.

## Testing note

- The two lines from virtio-used-1, now from vsound too. A normal boot shows neither.
