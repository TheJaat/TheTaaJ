# NVMe reads straight into the client's memory through the IOMMU (K80)

> **Superseded by `iommu-2`/`iommu-3`; kept for reference; not to merge.** (2026-12-10, the coordinator's decision: the same work was found done and boot-tested on `iommu-2`/`iommu-3`, 2026-12-09. What only this branch had is carried to `iommu-4` or `vtd-ir-2`.)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) eef0ad7 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

Branch `k80-nvme-1`, on `main`. MaK-WSL/devices, 2026-12-10. TheKernel: the same branch name (only `iommu-test.sh`).


> **Author name, to fix at merge (2026-12-10):** this branch's TheKernel commit(s) eef0ad7 carry the author `TheJat`, not `The-Jat` (rule 3). The worktree's fresh submodule clone had no local `user.name`, so it used the global one. The email is the usual one. Not force-pushed: whether to re-author them at merge or to rewrite the branch is the user's decision. All six such commits: 98d4cab, 71087c2 (console-fast-1), a9f8649 (tsc-2), 29709f0 (tsc-3), 42bc319 (k14-prt-1), eef0ad7 (k80-nvme-1).

## Why

K80's first part (`devices-irq-dma`, entry 317) gave drivers `DMA_MAP`: a program's own memory object, mapped for its device through the IOMMU, one run in the device's addresses, until the handle closes. The disk drivers still copied every READ_MANY and WRITE_MANY through the slot's buffer in their DMA memory: up to 128 KiB copied per request, on top of the transfer. This is the first driver to use DMA_MAP: nvme.

## What changed

- `nvme/src/lib.rs`: `Disk::begin_at(slot, write, sector, count, address)`. It works like `begin`, but the data is at `address` in the device's addresses: page-aligned, one run. The slot's part of the PRP list lists that run's pages. `listed_lent[slot]` remembers how many entries it took. The next `begin` in that slot puts the slot's own pages back, and so does a shorter `begin_at`, for the entries it does not use. `begin` and `begin_at` share `begin_with`.
- `user/src/block_service.rs`: `Queued::start_lent`. By default it returns None, so ahci and blk are unchanged. For READ_MANY and WRITE_MANY, after the lent object's size is checked, the service asks the device to start the transfer in the lent memory itself:
  - `Some(Ok(mapping))` means it started: the answer is `Answer::Lent(mapping)`, and the mapping is closed before the client hears. From the answer on, the memory is the client's alone.
  - `Some(Err(status))` means it could not start, and that status is answered.
  - `None` means the copy, as before.
- `user/src/bin/nvme.rs`: `start_lent` calls `dma_map` with 64 bits, then `begin_at`. It is only tried for one command's worth (`one_command`). Any other transfer goes through `transfer_in` and is copied, as before.
  - The first NotFound means there is no IOMMU. The driver says so once (`[nvme] no IOMMU: clients' memory is copied through the DMA memory`) and never asks again. After one mapping has worked, NotFound only means the device's addresses are full for now, and that request is copied.
  - Any other refusal copies that request. That covers:
    - an object lent without WRITE: every WRITE_MANY, since `disk.rs` lends READ only for writes and the kernel's DMA_MAP wants WRITE;
    - a pager's object;
    - a sealed object.
  - The first mapping says `[nvme] clients' memory mapped for the controller (IOMMU): reads land in it with no copy`.
- `kernel/kernel64/scripts/iommu-test.sh`: one new check, that line. On that machine, disk check's READ_MANYs go to NVMe through the IOMMU. The test's existing count of `[iommu] refused` lines (exactly one, edu's) still catches any NVMe write into memory no longer mapped.

## Not in this step

- **WRITE_MANY:** it is still copied. The kernel's DMA_MAP maps for the device to write. A read-only mapping (the device only reads) would let a client lend READ, as it does for writes. That is a kernel change in `device.rs` and `iommu.rs`: next. Until then every WRITE_MANY costs one refused system call (about 1 µs) before its copy.
- **ahci and blk:** ahci's PRDT takes the run as one entry. virtio-blk's descriptor does too.
- **Cost:** a mapping per request means IOMMU page-table writes, plus an IOTLB invalidation at the close. Whether that beats a 128 KiB copy is to be measured. See the night list below.

## How I checked it

- `cd nvme && cargo test`: 26 passed, 1 of them new (`a_lent_buffer_is_read_into_and_written_from_with_no_copy_and_the_slot_list_comes_back`). It covers:
  - a read into a lent run, with the slot's own data untouched;
  - the slot's list put back for its next `begin`;
  - writes of 3 pages, then 2 pages, from a lent run;
  - a read in the same slot afterwards.
- A mutation check: when the list's put-back was cut to the lent pages only, the test failed. It passed again once restored.
- `make user64`: built, no warnings.

## Boot tests: for the night

1. `make iommu64-test`: the new line wanted, disk check and files as before, and exactly one `[iommu] refused`.
2. `make nvme64-test` and `make install64-test` (NVMe, no IOMMU): `[nvme] no IOMMU: ...` once, nothing else changed.
3. Measure: `blkcheck`'s or a `dd`-style READ_MANY loop of 128 KiB reads on the IOMMU machine, mapped vs. copied (the copy path is forced by building with `lend_to: 0`). Keep the mapping only if it is not slower.

## Bugs

None found: nothing has run at boot yet.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cd nvme && cargo test`: 26 passed, 1 of them new (`a_lent_buffer_is_read_into_and_written_from_with_no_copy_and_the_slot_list_comes_back`). It covers:
  - a read into a lent run, with the slot's own data untouched;
  - the slot's list put back for its next `begin`;
  - writes of 3 pages, then 2 pages, from a lent run;
  - a read in the same slot afterwards.
- A mutation check: when the list's put-back was cut to the lent pages only, the test failed. It passed again once restored.
- `make user64`: built, no warnings.

For the night, on this branch as pushed:

1. `make iommu64-test`: the new line wanted, disk check and files as before, and exactly one `[iommu] refused`.
2. `make nvme64-test` and `make install64-test` (NVMe, no IOMMU): `[nvme] no IOMMU: ...` once, nothing else changed.
3. Measure: `blkcheck`'s or a `dd`-style READ_MANY loop of 128 KiB reads on the IOMMU machine, mapped vs. copied (the copy path is forced by building with `lend_to: 0`). Keep the mapping only if it is not slower.
