# virtio-blk reads and writes in the client's memory, when its DMA goes through the IOMMU (K80)

> **Superseded by `iommu-2`/`iommu-3`; kept for reference; not to merge.** (2026-12-10, the coordinator's decision: the same work was found done and boot-tested on `iommu-2`/`iommu-3`, 2026-12-09. What only this branch had is carried to `iommu-4` or `vtd-ir-2`.)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) eef0ad7 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

Branch `k80-blk-1`, on `k80-ahci-1`. MaK-WSL/devices, 2026-12-10. TheKernel: the same branch name (only `iommu-test.sh`).

## Why

This is the last of the three disk drivers for K80. NVMe and AHCI already move READ_MANY and WRITE_MANY data straight to and from the client's memory, mapped through the IOMMU. virtio-blk has a catch that the others do not: a virtio device goes through the IOMMU only when VIRTIO_F_ACCESS_PLATFORM (feature bit 33) is offered and agreed. QEMU offers it only for a device made with `iommu_platform=on`. Without the bit, the device uses physical addresses and bypasses the IOMMU. An address that only the IOMMU maps would then be the wrong memory. So the driver may lend the client's memory only when the bit is agreed, and must copy otherwise.

## What changed

- `virtio/src/modern.rs` adds two things:
  - `FEATURE_ACCESS_PLATFORM = 1 << 33`;
  - `through_iommu(accepted)`, which says whether the agreed features send the device's DMA through the IOMMU.

  `start` is unchanged: a bit is agreed only when it is both offered and wanted.
- `user/src/bin/blk.rs`:
  - A modern PCI device (`start_modern`) now also asks for ACCESS_PLATFORM. When it is agreed, the device's DMA goes through the IOMMU, which maps the driver's DMA memory one to one. The rings and slot buffers therefore keep their addresses, and nothing else in the driver changes.
  - `Disk.iommu` records whether the bit was agreed. Legacy and MMIO devices cannot agree it, so for them it is false.
  - The driver logs which way it went at start:
    - "the device's DMA goes through the IOMMU (ACCESS_PLATFORM): clients' memory may be mapped for it";
    - "... bypasses any IOMMU (no ACCESS_PLATFORM): clients' memory is copied".

    Only a modern PCI device gets a line; legacy says nothing.
  - Lending is off whenever the queues need syncing for a non-coherent device (K164): a client's memory would need syncing too.
  - `Queued::start_lent` works as in nvme:
    - It is used only when `iommu` is set.
    - A read maps the client's memory read-write; a write maps it read-only.
    - A first NotFound means "no IOMMU after all", and lending stops.
    - It says one line at its first mapping.
  - The request itself moved into `Disk::submit(slot, write, sector, count, data)`. `start` hands it the slot's buffer and `start_lent` the mapped address. The data descriptor now carries `data`.
- `kernel/kernel64/scripts/iommu-test.sh`: `DISK_ON=blk` puts the system disk on a `virtio-blk-pci` with `disable-legacy=on,iommu_platform=on`. The test then wants:
  - blk's ACCESS_PLATFORM line;
  - its "clients' memory mapped for the device (IOMMU): reads and writes with no copy" line;
  - disk check, files and edu, as in the other variants;
  - exactly two refusals.
- `Makefile`: `iommu-blk64-test`, added to `TEST64_PARTS`. That is one more q35 boot of about a minute.

## How I checked it

- `cd virtio && cargo test`: 27 passed, 1 new. `access_platform_is_agreed_only_when_offered_and_wanted` covers both cases:
  - offered and wanted: agreed, `through_iommu` true, and the device told bit 33;
  - wanted but not offered (`iommu_platform` off): not agreed, `through_iommu` false, and blk copies;
  - offered but not wanted: not agreed either.
- `make user64` and `make user-aarch64`: built, no warnings.
- `bash -n` on `iommu-test.sh`.

## Boot tests: for the night

1. `make iommu-blk64-test` (new): the two `[blk]` lines, disk check and files through virtio-blk and the IOMMU, edu as in the others, and exactly two refusals.
2. `make boot64-test` and the other virtio boots: the new "bypasses any IOMMU ... copied" line once from a modern virtio-blk, and nothing else changed.
3. `make aarch64-test`: no change (MMIO, legacy-style).

## Bugs

None found: nothing has run at boot yet.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cd virtio && cargo test`: 27 passed, 1 new. `access_platform_is_agreed_only_when_offered_and_wanted` covers both cases:
  - offered and wanted: agreed, `through_iommu` true, and the device told bit 33;
  - wanted but not offered (`iommu_platform` off): not agreed, `through_iommu` false, and blk copies;
  - offered but not wanted: not agreed either.
- `make user64` and `make user-aarch64`: built, no warnings.
- `bash -n` on `iommu-test.sh`.

For the night, on this branch as pushed:

1. `make iommu-blk64-test` (new): the two `[blk]` lines, disk check and files through virtio-blk and the IOMMU, edu as in the others, and exactly two refusals.
2. `make boot64-test` and the other virtio boots: the new "bypasses any IOMMU ... copied" line once from a modern virtio-blk, and nothing else changed.
3. `make aarch64-test`: no change (MMIO, legacy-style).
