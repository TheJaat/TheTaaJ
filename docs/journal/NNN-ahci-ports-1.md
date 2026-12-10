# Every disk on an AHCI controller found, and each started on its own port (ahci-ports-1: K9's "more than one disk", step 1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `cst-1`. TheTaaJ only: there is no kernel change.*

## Why

K9's open part is more than one disk on one AHCI controller. A real PC's chipset has one SATA controller with several ports: the system's SSD, a second disk, a DVD drive. `ahci` drives only the first disk it finds (entry 290: "It needs a driver serving several request channels").

The work comes in three steps:
1. **This branch:** the `ahci` crate finds every port with a disk, and starts a `Disk` on a chosen port, so several can run side by side.
2. **The `ahci` driver:** one process per controller, with a `Disk` per port. Each disk gets its own request channel, and the interrupt is shared and answered by every disk's `poll`.
3. **init:** gives each SATA disk after the first a name, `install.disk.N`, as entry 290 did for NVMe.

## What changed (`ahci` crate)

- **`take_over(hba)`:** the controller-wide part of `start`, split out. That is the BIOS/OS handoff where CAP2 offers it, then AHCI mode.
- **`disk_ports(hba, dma)`:** every port with a disk, as a mask.
  - A port that has said what it holds is believed.
  - A port with a device that has not said (K167: no firmware set it up) is made to receive FISes and asked.
  - A running port says what it holds, so it is never probed. Probing stops a port, so it must not touch another Disk's.
- **`Disk::start_on(hba, dma, interrupts, port)`:**
  - With `Some(n)`, it starts on that port or refuses with "no disk is attached on that port" (the CD drive's port, an empty one, or one past 31).
  - With None it is `start` as before: the first port that said it has a disk, probing only when none said so.
  - Each `Disk` has its own DMA memory and its own copy of the registers' mapping. It touches only its port's registers and its own bit of the controller's interrupt status (`IS`), which was already so (`1 << self.port`).
- **`Disk::start`** is now `start_on(..., None)`. The driver is unchanged.

## How I checked it

- **`ahci`, `cargo test`:** 29 pass, 2 new. The simulator gained a second disk, on a port of its own, with its own contents and IDENTIFY (`State::second`, `disk_of`).
- **`every_port_with_a_disk_is_found_and_each_driven_by_a_disk_of_its_own`:**
  - ports 0 and 4 are found, and port 1's CD drive is passed over;
  - one `Disk` is started on each port, with the two halves of one memory as their DMA;
  - each has its own command list, and starting port 4 left port 0 running;
  - each reads its own disk, and a write through port 4 changes only the second disk;
  - both bits of the controller's interrupt status are cleared;
  - a port with the CD drive, an empty port and port 40 are refused.
- **`every_disk_is_found_on_ports_no_firmware_set_up`:** no port has said what it holds, `disk_ports` asks each and finds both, and `start` alone still takes port 0.
- **The rest:** the 27 earlier tests pass unchanged, and `cargo check --release --bin ahci` is clean.
- **Boot tests: for the night.** None are new, because the driver still drives one disk. `ahci64-test` (or whichever boots a SATA disk) must pass as before.

## Bugs

None found. The one risk, probing a port another `Disk` is running, is ruled out by design (above) and by the test that starts port 4 after port 0.

## What is still missing

- **Steps 2 and 3**, above: the driver serving several disks, and init naming them. QEMU can attach several `ide-hd` to one `ich9-ahci`, so a boot test can show it.
- **4Kn disks:** QEMU's SATA disks have only 512-byte sectors (entry 262), so that path would be untested.
- **READ LOG EXT** after an NCQ error.

## Testing note

If a boot with a SATA disk fails after this branch, look at `[ahci] ... disk on port N`. If N moved, `start`'s choice changed: it must still be the first port that said it holds a disk, and the probing must run only when none said so. Rerun `cd ahci && cargo test`.
