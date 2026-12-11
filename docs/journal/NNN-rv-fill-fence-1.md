# RISC-V 64, a page given to a program fences one hart (rv-fill-fence-1)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-11. On top of `rv-asid-1` (its risk 5). Development only: built and host-tested, not booted.*

## Why

On RISC-V, every page a program faulted in ended with `commit_mappings`. That fenced this hart and then every other hart, through the firmware (an SBI remote fence: a trap to M-mode and an interrupt to each hart). The specification lets a hart remember that an address had no mapping, so this was the safe choice. It is also the costliest thing in a page fault, paid on every one.

Linux takes the other way on RISC-V. It puts no fence after a page table entry goes from invalid to valid. A hart that remembered the page as missing takes one spurious fault, finds the page mapped, flushes it locally and retries (`flush_tlb_fix_spurious_fault`).

## Merge order

After `rv-asid-1`.

## What was done

- **The three places that add a program's page** call `mmu::user_page_added(page)` instead of `commit_mappings`. These are `paged_fault` (a page of a file or object), `fill`'s zero page, and `fill`'s own frame. On RISC-V the hook is `sfence.vma page` on this hart only. On x86_64 and AArch64 it is `commit_mappings`, so nothing changes there.
- **Places that stay as they were:**
  - `written_at_last` and the copy on write put another frame under a mapped address. They keep the global fence and their shootdown.
  - `fill_big` stays too: a 2 MiB leaf may replace an empty page table, which is a change to a non-leaf entry.
  - Every unmap and protection change, and the kernel's own mappings.
- **`process::user_leaf(address)`:** the running process's leaf flags for an address.
- **The RISC-V user trap path**, before `fault_in`, for load, store and fetch page faults: `spurious::judge` decides between Spurious, Recurred and Ordinary.
  - **Spurious** (mapped, with the rights): the hart drops its whole ASID (`sfence.vma zero, asid`, which keeps the kernel's global entries) and runs the instruction again. Dropping the whole ASID matters: a fence for one address need not drop the walk's cached page tables. The fault is remembered per hart as (pc, page).
  - **Recurred:** the same pc and page come straight back, with no other page fault between. This is taken as real and logged. It skips `fault_in`, which would otherwise say Filled again and loop, and the fault becomes the usual signal.
  - **Ordinary:** today's path.

The coordinator's three conditions, each host-tested in `riscv64::spurious` (4 tests):

1. **Only a page now mapped with the rights the access needs is spurious.** A write to a read-only page, a fetch from a no-execute one, a kernel (non-user) page, or no leaf at all go the ordinary way (`fault_in`'s copy on write, or a signal).
2. **A fault that recurs right after the local fence is real, never retried again.** A different pc or page is a new fault. Any page fault clears what the hart remembered, because the trap path takes it on every fault.
3. **Only adding a mapping is fenced locally.** `spurious::remote_fence` says true for Removed, Narrowed and Replaced. The RISC-V hook asserts, in debug builds, that Added is the local case. The sites that remove, narrow or replace still call `commit_mappings` and `tlb::shootdown`.

## Bugs

None found while writing.

## Risks (known only by booting)

1. **How often spurious faults happen.** QEMU's TLB does not cache invalid entries, so under QEMU there should be none. The path is checked by reading, not by a boot. `traps::SPURIOUS` counts them, but nothing prints it yet.
2. **The Recurred rule could misfire.** It would call a legitimate fault "real" if a page were unmapped and mapped again by another hart between two touches of the same instruction, with no fault on this hart in between. That cannot be spurious twice: the unmap's shootdown empties this hart's entry, so its next walk sees the new leaf. Recorded as reasoning, not as a test.
3. **The cost of dropping the whole ASID** after a spurious fault: this hart walks this program's tables again. That is still far less than the old firmware fence of every hart for every fault.

## Testing note

- **Host tests:** all 406 of the kernel's pass (402 before; 4 in `riscv64::spurious`).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, with no new warnings; `make unsafe-check`.
- **For the night, once merged:**
  - `make riscv64-test`, `make riscv64-disk-test` and `make riscv64-pci-test` (programs on several harts, faulting in pages);
  - on x86_64 and AArch64, the usual test64 (the hook is `commit_mappings` there).
