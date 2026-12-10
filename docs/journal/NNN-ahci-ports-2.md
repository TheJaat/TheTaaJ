# The ahci driver serves every disk on its controller (ahci-ports-2: K9's "more than one disk", step 2)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `ahci-ports-1` (the crate's `disk_ports` and `Disk::start_on`). TheTaaJ only.*

## Why

Step 1 let the `ahci` crate start a `Disk` on each port. This step lets the driver use that: one process per controller, a disk per port, each on its own request channels. The channels come from init, which is step 3. Until init gives any, the driver runs exactly as before.

## What changed (`user/src/bin/ahci.rs`)

- **What init may give, after the five handles it gives now** (device, DMA memory, description, writers, readers):
  - up to three more triples of (DMA memory, writers, readers), one per extra disk it would name (`DISKS_MAX` is 4, as `devices::TARGETS` + 1);
  - after the description on its channel, a second message with each extra DMA memory's physical address, 8 bytes little-endian each, in the same order. Only init knows those addresses: the kernel tells the memory's owner when it makes it, and there is no call to ask later.
- **With no extras:** `start` and `serve_queued`, as before. One disk, the first port that says it has one, and the interrupt line waited on directly.
- **With extras (`several`):**
  - `take_over`, then `disk_ports`, and a disk per port in port order: the first on init's first channels, each next one on the next extra.
  - An extra with no disk left for it, or whose disk would not start, has its channels and memory closed. A client then learns at once that nobody answers, rather than waiting.
  - **The interrupt:** one MSI line cannot be waited on by several threads, because whoever takes its count, the others miss it.
    - So one thread waits on the line and rings a doorbell (a channel) per disk at each interrupt. Each disk's `Queued::interrupt` is its doorbell.
    - `interrupt_seen` drains the doorbell. Without that the wait would return at once for ever.
    - `serve_queued`'s `interrupt_wait` on a channel fails at once with WrongType (`ipc::interrupt_wait`), which is harmless.
    - A ring that comes while a disk is busy stays in the channel for its next wait, so no completion is missed. If that ever failed, `serve_queued` also looks once a second while busy.
    - A disk that waits for itself (IDENTIFY, a flush) polls, because the line is the ringing thread's alone.
  - Each disk after the first is served on a thread of its own. `Moved` carries it there, with why that is sound: each disk touches only its own port's registers, its own bit of the controller's interrupt status, and its own DMA memory.
  - The main thread serves the first disk, then joins the others, so the process ends only when every disk is done.

## How I checked it

- **`cargo check --release --bin ahci`:** clean, with no warnings.
- **The crate's part** (two disks side by side, each on its own memory and port) is `ahci-ports-1`'s host tests.
- **Boot tests: for the night.**
  - `ahci64-test` (one SATA disk, no extras) must pass as before.
  - The two-disk boot comes with step 3, when init gives the extras.

## Bugs

None found yet. It runs only once init gives extras (step 3).

## What is still missing

- **Step 3, init:**
  - gives `ahci` the extra triples, as many as the installer's names left (`install.disk.N`, shared with NVMe disks);
  - sends their physical addresses;
  - names them;
  - adds a boot test with two `ide-hd` on QEMU's `ich9-ahci`.
- **4Kn disks**, and **READ LOG EXT**.

## Testing note

If a machine with one SATA disk fails after this branch, check that init gave no extras: `startup_handle(5)` must be None. The path is then exactly the old one. With extras, the driver says `[ahci] N disks on the controller (ports [...]); M more channels from init`.
