# DMA_MAP for the device to read only, and NVMe's writes from the client's memory (K80)

> **Superseded by `iommu-2`/`iommu-3`; kept for reference; not to merge.** (2026-12-10, the coordinator's decision: the same work was found done and boot-tested on `iommu-2`/`iommu-3`, 2026-12-09. What only this branch had is carried to `iommu-4` or `vtd-ir-2`.)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) eef0ad7 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

Branch `k80-nvme-2`, on `k80-nvme-1`. MaK-WSL/devices, 2026-12-10. TheKernel: the same branch name.

## Why

`k80-nvme-1` made NVMe's reads land straight in the client's memory, but every WRITE_MANY was still copied. A client lends its memory with READ only for a write (`disk.rs`), and DMA_MAP wanted WRITE, because it always mapped for the device to write. A mapping in which the device may only read lets the write's data go from the client's memory as well.

The safety property: a driver that holds the memory with READ only must never be able to make the device write into it. So a read-only mapping has to be enforced by the IOMMU itself, not merely promised by the driver.

## What changed

- **abi:** `device::DMA_READ_ONLY = 1 << 8`, a flag in DMA_MAP's word of address bits. With it, the memory needs only READ, and a sealed object may be mapped. A kernel before it answers InvalidArgument, because the bits are out of range.
- **`kernel64::vtd` (host-tested):**
  - `Access { Read, Both }`.
  - `Tables`, a trait for wherever the second-level tables are.
  - `map_page(tables, top, levels, virt, physical, access)`: the walk that `iommu.rs`'s `Unit::map` used to do inline.
  - `leaf(...)`, which reads a page's last-level entry back.
  - A read-only mapping's leaf has bit 0 (read) and not bit 1 (write). VT-d gives a device only the access that every level on the way allows. The tables above a leaf stay read-write, because they are shared, and the leaf alone decides.
- **`iommu.rs`:**
  - `Unit::map` calls `vtd::map_page` through `Frames`, the kernel's frames, and takes an `Access`.
  - The one-to-one maps (RMRR, a device's own DMA memory) are `Access::Both`, as before.
  - `iommu::map` takes the access. Its comment says any other IOMMU added later must express Read or refuse it. VT-d is the only IOMMU the kernel drives. On AArch64, DMA_MAP is NotFound for both kinds, so there is no SMMU or AMD-Vi path that could ignore the flag.
- **`device.rs`:**
  - DMA_MAP reads the flag. It asks for READ (read-only) or WRITE on the handle, and maps with `Access::Read` or `Access::Both`.
  - Only a writable mapping counts among the object's writable mappings (`writable_mapped`/`writable_unmapped`), so a sealed object can be lent for reading. `DmaMapping.write` remembers which kind each mapping is.
- **`user/src/device.rs`:** `dma_map_read_only`.
- **`user/src/bin/nvme.rs`:** a WRITE_MANY maps the lent memory read-only, and a READ_MANY maps it read-write. The first-use line now says "reads and writes with no copy". When a kernel predates the flag (InvalidArgument), the write is copied, as before.
- **`user/src/bin/edu.rs`, step 4:**
  - It makes a page and keeps a READ-only handle to it.
  - It checks that a plain DMA_MAP of that handle is refused.
  - It maps the handle read-only, and has the device read it ("read").
  - It has the device write into it, and checks that the page is untouched ("did not land").
- **`kernel/kernel64/scripts/iommu-test.sh`:**
  - It wants edu's two new lines.
  - It wants the IOMMU's `[iommu] refused: <edu> writing <the read-only page's address>` line.
  - It now counts exactly two refusals: the old one after a mapping closed, and this one.
  - The NVMe line's text changed with the driver's.

## How I checked it

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 334 passed. That includes the new `vtd` test `a_read_only_mapping_has_no_write_bit_and_a_read_write_one_has_both`, which covers:
  - 3- and 4-level tables;
  - a leaf's R/W bits and address for each kind;
  - a page mapped again the other way, where the bit follows;
  - an address with no tables on the way, which reads back as None.
- `cd kernel/abi && cargo test`: passed.
- `make kernel64`, `make kernel-aarch64` and `make user64`: built, no warnings.
- `bash -n` on `iommu-test.sh`.

## Boot tests: for the night

1. `make iommu64-test`. Wanted:
   - edu's read-only lines;
   - two `[iommu] refused` lines, the new one naming edu's write to the read-only page (reason 0x05 or the unit's write-permission fault);
   - NVMe's "reads and writes with no copy";
   - disk check and files passing, with files written through NVMe from the client's memory.
2. `make nvme64-test`, `make install64-test`: no change wanted (no IOMMU, "copied" once).
3. The measurement from `k80-nvme-1`'s journal, now for writes as well.

## Bugs

None found: nothing has run at boot yet.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 334 passed. That includes the new `vtd` test `a_read_only_mapping_has_no_write_bit_and_a_read_write_one_has_both`, which covers:
  - 3- and 4-level tables;
  - a leaf's R/W bits and address for each kind;
  - a page mapped again the other way, where the bit follows;
  - an address with no tables on the way, which reads back as None.
- `cd kernel/abi && cargo test`: passed.
- `make kernel64`, `make kernel-aarch64` and `make user64`: built, no warnings.
- `bash -n` on `iommu-test.sh`.

For the night, on this branch as pushed:

1. `make iommu64-test`. Wanted:
   - edu's read-only lines;
   - two `[iommu] refused` lines, the new one naming edu's write to the read-only page (reason 0x05 or the unit's write-permission fault);
   - NVMe's "reads and writes with no copy";
   - disk check and files passing, with files written through NVMe from the client's memory.
2. `make nvme64-test`, `make install64-test`: no change wanted (no IOMMU, "copied" once).
3. The measurement from `k80-nvme-1`'s journal, now for writes as well.
