# AHCI reads and writes in the client's memory through the IOMMU (K80)

> **Superseded by `iommu-2`/`iommu-3`; kept for reference; not to merge.** (2026-12-10, the coordinator's decision: the same work was found done and boot-tested on `iommu-2`/`iommu-3`, 2026-12-09. What only this branch had is carried to `iommu-4` or `vtd-ir-2`.)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) eef0ad7 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

Branch `k80-ahci-1`, on `k80-nvme-2`. MaK-WSL/devices, 2026-12-10. TheKernel: the same branch name (only `iommu-test.sh`).

## Why

`k80-nvme-1` and `k80-nvme-2` made NVMe move READ_MANY and WRITE_MANY data straight from and into the client's memory, through the IOMMU. AHCI still copied every one through the slot's 128 KiB buffer. AHCI is the other disk a PC is likely to have.

## What changed

- **`ahci/src/lib.rs`:**
  - `PRD_MAX` is 4 MiB, the most one PRD entry moves: its 22-bit byte count holds the count less one.
  - `lent_prd(address, bytes)` gives the PRD entry for a run in the HBA's addresses, if one entry can say it: an even address, an even count, and a count from 1 byte to `PRD_MAX`. AHCI 1.3, 4.2.3.3 reserves bit 0 of both the address and the count. Otherwise it gives None.
  - `Disk::begin_at(slot, write, sector, count, address)` sends the command with that entry. If `lent_prd` refuses, it returns false and sends nothing, so the caller copies.
  - `begin` and `begin_at` share `begin_with`. `send` became `send_with`, which takes the PRD entry ready-made; `send` builds it for the slot's own buffer, as before.
  - `Disk::addresses_64` is CAP.S64A. Without it, the run must be mapped below 4 GiB.
- **`user/src/bin/ahci.rs`:** `Queued::start_lent`.
  - A read maps the lent memory read-write. A write maps it read-only (`dma_map_read_only`, from `k80-nvme-2`), so the HBA cannot write into a client's write data. Both use 32 address bits unless the HBA has S64A.
  - The run is one PRD entry, because the IOMMU makes the client's scattered pages one run in the HBA's addresses.
  - One line at the first mapping. With no IOMMU, the driver says so once and asks no more. Any other refusal falls back to the copy, as in nvme.
- **The coordinator's two limits:** one PRD entry moves at most 4 MiB, and its address and count must be even.
  - Both are handled by refusing, which falls back to the copy. Splitting the run into several PRD entries is not needed: a block request moves at most 128 KiB (`SECTORS_MAX`), and a lent object's data starts at its offset 0 (page-aligned). Neither edge can come from the block protocol today.
  - `lent_prd` guards both edges anyway, and the host tests cover them.
- **`kernel/kernel64/scripts/iommu-test.sh`:** `DISK_ON=ahci` puts the system disk on the q35's own AHCI controller (00:1f.2, port 4) instead of NVMe. The test then wants `[ahci] clients' memory mapped ...`, and otherwise checks the same things: disk check, files, edu, exactly two refusals.
- **`Makefile`:** `iommu-ahci64-test`, which runs it, added to `TEST64_PARTS` after `iommu64-test`. That adds one q35 boot, about a minute, to the night's test.

## How I checked it

- `cd ahci && cargo test`: 29 passed, 2 new:
  - `a_lent_prd_entry_is_refused_past_its_limits` covers:
    - exactly 4 MiB, accepted with its count stored as `PRD_MAX - 1`;
    - 4 MiB + 2, refused;
    - an odd address, refused;
    - an even address that is not a page's start, accepted;
    - an odd count, and a count of zero, both refused;
    - an address above 4 GiB, accepted with both halves set.
  - `a_lent_run_is_read_into_and_written_from_and_the_slot_buffer_is_untouched` uses NCQ:
    - a read lands in the lent run, and the slot's own buffer is untouched;
    - a write is made from the lent run;
    - an odd lent address is refused with nothing sent;
    - the slot's own buffer works again afterwards.
- `make user64`: built, no warnings.
- `bash -n` on `iommu-test.sh`.

## Boot tests: for the night

1. `make iommu-ahci64-test` (new): the `[ahci]` line, disk check and files through AHCI and the IOMMU, edu as in `iommu64-test`, and exactly two refusals.
2. `make iommu64-test`: unchanged from `k80-nvme-2`.
3. `make ahci64-test`: `[ahci] no IOMMU: ...` once, nothing else changed.

## Bugs

None found: nothing has run at boot yet.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cd ahci && cargo test`: 29 passed, 2 new:
  - `a_lent_prd_entry_is_refused_past_its_limits` covers:
    - exactly 4 MiB, accepted with its count stored as `PRD_MAX - 1`;
    - 4 MiB + 2, refused;
    - an odd address, refused;
    - an even address that is not a page's start, accepted;
    - an odd count, and a count of zero, both refused;
    - an address above 4 GiB, accepted with both halves set.
  - `a_lent_run_is_read_into_and_written_from_and_the_slot_buffer_is_untouched` uses NCQ:
    - a read lands in the lent run, and the slot's own buffer is untouched;
    - a write is made from the lent run;
    - an odd lent address is refused with nothing sent;
    - the slot's own buffer works again afterwards.
- `make user64`: built, no warnings.
- `bash -n` on `iommu-test.sh`.

For the night, on this branch as pushed:

1. `make iommu-ahci64-test` (new): the `[ahci]` line, disk check and files through AHCI and the IOMMU, edu as in `iommu64-test`, and exactly two refusals.
2. `make iommu64-test`: unchanged from `k80-nvme-2`.
3. `make ahci64-test`: `[ahci] no IOMMU: ...` once, nothing else changed.
