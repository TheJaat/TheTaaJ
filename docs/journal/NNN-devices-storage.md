# Disks told before the power goes, and NVMe disks of 4 KiB blocks

*Journal entry #NNN · a step, MaK-WSL/devices' K8 (NVMe: the shutdown notification and 4K blocks; not more than one command at a time). K9 and K10, planned for the same branch, are not built: see the end. Written on MaK-WSL/sched's session, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

**Power-off.** On `poweroff`, init stopped the disk's driver and then the machine. Nothing told the disk.
- An NVMe SSD keeps its flash's mapping tables in its own RAM. Switched off untold, it counts an "unsafe shutdown" and rebuilds them at the next power-on, which takes time. The spec's answer is CC.SHN, the shutdown notification.
- A spinning SATA disk switched off with its heads over the platters lands them where they are (an "emergency unload"). SMART counts it, and it wears the disk. ATA's answer is STANDBY IMMEDIATE.
- And fs's last writes could be in the disk's cache, not on the medium: TaajFS flushes at each commit, but a write after the last commit (logd's) was not.

**4 KiB blocks.** NVMe namespaces may be formatted with 4096-byte blocks, and many SSDs come so. The driver refused them ("the namespace's blocks are not 512 bytes"). Everything above it (the block protocol, fs, the partition code) counts in 512-byte sectors.

## What changed

**1. block::SHUT_DOWN** (op 10, `abi::block`): "the power is about to go". On the channel that may write only. The block service passes it to `Device::shut_down`. By default that is a flush, which serves `blk` (virtio) and `usb`.

**2. init sends it** (`init::shut_down`), just before it stops the disk's driver: after fs has stopped, so nothing writes after it. It waits up to 11 s for the answer, and says what happened: "[init] the disk: shut down". A driver that init gave up on is not asked.

**3. NVMe** (`nvme::Disk::shut_down`): a flush, then CC.SHN = 01 ("normal shutdown"), then a wait until CSTS.SHST says 10 ("done"), for up to 10 s, Linux's default. A request after it starts the controller again (`awake`), so a shutdown that is not followed by the power going loses nothing. The driver says "[nvme] shut down: the controller has saved its state".

**4. AHCI** (`ahci::Disk::shut_down`): FLUSH CACHE (EXT), then STANDBY IMMEDIATE (0xE0). The next command wakes the disk.

**5. NVMe namespaces of 4 KiB blocks** (`nvme::Disk::transfer`). The driver serves them in 512-byte sectors.
- A request covers blocks `first..=last`. A read reads them all, then moves the sectors asked for to the buffer's start.
- A write that starts or ends inside a block moves its data up by its offset in the first block. It fills the bytes before and after the data from the disk's own blocks, read into a page of their own (`scratch`), and writes whole blocks.
- The DMA memory has three pages more (`layout::BIG_BLOCKS`, init's `DRIVER_DMA_PAGES`): a block's room at each end of a request, and `scratch`. A request of the protocol's most, 256 sectors, still fits, from anywhere.
- Blocks bigger than 4 KiB are refused: `scratch` is one page.
- The driver's first line says the block size: "blocks of 4096 bytes".

**Merged with main on 2026-12-01** (the night test): `devices-manager` (entry 260) moved init's table of drivers and their DMA memory into the `devices` crate. This branch's three pages more for NVMe are there now (`devices/src/lib.rs`), not in init.

## Bugs

**1. A 512-byte disk's commands grew to 140 KiB.** Found by `nvme64-test`: `pc: nvme did not find namespace 1, moving a whole request in one command`. The driver said `blocks of 512 bytes, 140 KiB a command`, where 128 was expected.
- **Cause:** the 3 pages added for big blocks (`layout::BIG_BLOCKS`: a block's room at each end, and `scratch`) were counted as data room on every disk. With 512-byte sectors they are not needed, and the requests the block protocol sends are never over 128 KiB anyway. My host test had been changed to expect 280 sectors instead of catching it.
- **Fix:** with blocks of a sector, `data_max` leaves those pages out; with 4 KiB blocks, only `scratch` is left out, as before. The host test expects 256 sectors again.
- **Proof:** nvme's 16 host tests pass, and `nvme64-test` (re-run below).

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (in TheTaaJ-night's built tree; KVM):

| Test | Result |
|---|---|
| nvme's and ahci's host tests | 16 and 19 passed: a namespace of 4 KiB blocks served in sectors (reads and partial writes); shutdown flushes, then tells the controller and waits for it; STANDBY IMMEDIATE after a flush |
| `nvme64-test` | failed at first (bug 1). Passed after the fix: the q35's disk of 4096-byte blocks (`blocks of 4096 bytes, 16 KiB a command`) used as a disk of sectors, files read and written; at poweroff `[nvme] shut down: the controller has saved its state` and `[init] the disk: shut down`. The PC's 512-byte disk at 128 KiB a command, as before |
| `ahci64-test` | passed |
| `power64-test` | passed (on the first run, before bug 1's fix, which does not touch it): `[init] the disk: shut down` before the PC is switched off |

A full `make test64` has not been run on this branch.

## What is still missing

- **K8's rest: more than one command at a time.** It needs the block protocol to have several requests in flight (K10). fs sends one at a time, and the driver answers one at a time.
- **K9: AHCI's NCQ, more than one disk, 4Kn disks: not built.**
  - NCQ is the same change as K10 on SATA's side.
  - More than one disk needs init to start a driver per disk, and fs to have more than one: the `devices` table (K76) and mounting decide that, so it waits for them.
  - QEMU's SATA disks (`ide-hd`) have only 512-byte sectors, so a 4Kn path would be untested. NVMe's above is tested.
- **K10, a queue per disk: not built.** It is the block protocol's change: requests that carry a number, answered in any order, and a driver with several commands out. It changes fs, every disk driver and the protocol at once. It needs a design the user agrees to, not a night.

## Testing note

```
make nvme64-test power64-test
```

| Look for | You should see |
|---|---|
| `build/nvme64.log.q35` | `blocks of 4096 bytes`, `disk check: all 9 checks passed`, and at the end `[nvme] shut down: the controller has saved its state`, `[init] the disk: shut down` |
| `build/power64.log.pc-off` | `[init] the disk: shut down` before `[init] stopped blk` |

Automated: `cargo test` in `nvme/` (`a_namespace_of_4k_blocks_is_served_in_sectors`: 200 reads and writes at random sectors, the disk compared with a copy; `shutting_down_flushes_tells_the_controller_and_can_be_undone`) and in `ahci/` (`shutting_down_flushes_then_stands_the_disk_by`), `make nvme64-test`, `make power64-test`, `make test64`.
