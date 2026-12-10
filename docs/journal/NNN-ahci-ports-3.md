# init offers the installer's free names to a SATA system disk's controller (ahci-ports-3: K9's "more than one disk", step 3)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `ahci-ports-2`. TheKernel: branch `ahci-ports-3` (ahci-test's second disk), on ahci-ports-2's kernel.*

## Why

Steps 1 and 2 let one `ahci` serve every disk on its controller, given channels for them. This step gives it those channels. The typical machine: a PC boots from the SSD on its chipset's SATA controller, and the disk to install on, or one to read, is on the same controller.

## What changed

- **`init`:**
  - When the system disk is on SATA, every installer's name that no other disk took (`install.disk`, `.2`, `.3`, on `target.in.N`) is offered to `ahci`. Each comes with DMA memory of its own, kept by keeper as `ahci.extra.dma.N` and allocated through the controller's device handle, so an IOMMU maps it for that device. It also gets a read-only channel, whose sending end is kept open as `start_target` does.
  - init logs `[init] "install.disk" offered to ahci, for a further disk on its controller`.
  - The offers go on the description's channel **before** the description: one message each, holding the memory's physical address with the memory, writers and readers. They are sent once, at the driver's first start.
  - init keeps no reading end. A name the driver has no disk for is closed, and the installer is told at once that nobody is there. If init kept a copy for restarts, the channel would stay open and a request would wait for ever (K76's bug, entry 290). So a restarted driver serves the system disk alone, which is said here.
- **`ahci` (step 2's protocol changed):**
  - The driver reads the offers until the description comes. Step 2 had them as startup handles 5 onwards, but a service file grants at most 8 handles, and `disk.service` already has 5.
  - With none, all is as before.
  - Its log line now reads `[ahci] the controller's disks: ports [2, 4]; 3 more channels from init`.

## How I checked it

- **`cargo check --release --bin init --bin ahci`:** clean, with no warnings.
- **The crate's part:** `ahci-ports-1`'s host tests, two disks side by side.
- **Boot tests: for the night**, in `ahci64-test`:
  - **The PC's controller gets a second, empty 48 MiB disk on port 4.**
    - init must offer `install.disk`;
    - ahci must log `the controller's disks: ports [2, 4]; 3 more channels from init` and start the port-4 disk (`98304 sectors (48 MiB)`);
    - `install --list` must show `install: disk 1: 48 MiB`.
  - **Everything the test checked before must still pass**, now on the several-disk path: the first disk served on the main thread, its completions rung on its doorbell. That covers disk check, files, the stall, and the watchdog's restart. After the restart, the single-disk path runs.
  - **The q35's own controller:** the offers are taken and closed (`ports [3]`), since it has no second disk.

## Bugs

**1. Step 2's way of handing the extras over could not have worked for the system disk.**
- **Evidence:** `disk.service` grants 5 handles. Three more per extra disk is 14, and `servicefile` refuses more than 8 grants ("more than 8 grants").
- **Cause:** step 2 put the extras in the startup handles without looking at how the system disk's driver is started.
- **Fix:** the extras come as messages on the description's channel, before the description.
- **Proof:** found by reading `servicefile`'s GRANTS_MAX, before any boot. `ahci64-test`'s new lines are the night's proof.

## What is still missing

- **A SATA controller that is not the system disk's** (started by `start_target`): its other disks are not offered. That is the same change in `start_target`, when a machine needs it.
- **A restarted ahci serves the system disk alone** (see above). Offering again needs the names' channels to be made afresh and registered again.
- **4Kn disks**, and **READ LOG EXT**.

## Testing note

If `ahci64-test` fails on its old checks (disk check, the stall), the several-disk path is at fault: the doorbell, or a thread. Look for `[ahci] the disk on port N is no longer served`, and for a disk check that hangs about 1 s per command (a lost doorbell: only the one-second look then finds the completions). If only the new lines fail, look at init's offer line and ahci's ports line first.
