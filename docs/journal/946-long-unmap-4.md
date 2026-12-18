# One wait for a chunk's AArch64 TLB flushes (long-unmap-4)

*Journal entry #946 · MaK-WSL/sched, the night of 2026-12-16. On long-unmap-3 (c81d3d147). TheJat-WSL read long-unmap-3's process.rs (mail 238), found no bug, and made one optional point. This entry takes it.*

## Why

long-unmap-3's `Forget` keeps up to 32 pages per chunk of a walk on AArch64. It forgets them when the chunk lets the tables lock go: page by page, or the whole ASID past 32. The page-by-page path called `mmu::flush` for each page, and each `flush` is `tlbi vaae1is; dsb ish; isb`.

The `dsb ish` waits until every CPU in the inner shareable domain has done the broadcast. Thirty-two pages meant thirty-two waits, though nothing needs the TLBs to agree before the chunk's end.

## What is new

- **`mmu::flush_pages(&[u64])`** on AArch64: one `tlbi vaae1is` per page, then a single `dsb ish; isb`. The architecture allows this: a `dsb` completes every TLB maintenance instruction this CPU issued before it, so the one wait covers them all.
- The same function on x86_64, RISC-V and LoongArch, as a loop over each page's `flush`. There `Forget` does not batch (its tag is None off AArch64), so the function keeps the arch interface the same and nothing more. `forget_tag` is the same on all four for the same reason.
- `Forget::drop` calls `flush_pages` for 32 pages or fewer.

## Correctness

Nothing changes in what is forgotten or when the chunk is done with it: the pages are forgotten in `Drop`, before the tables guard drops (TheJat-WSL checked the order in mail 238). The tables are not touched between the `tlbi`s and the `dsb`. A CPU that walks the tables in between may still use the old entry, as it may under the old code between the page-table change and that page's `flush`. The chunk's end (the `dsb`) is what the frames' release waits for, and frames are freed only after the whole walk.

## Measurement

None worth stating. The path is taken only by chunks of 32 pages or fewer, which means small unmaps and protections. QEMU's TCG makes each `tlbi ...is` a flush of every vCPU's whole TLB, and a `dsb` costs little there, so an emulated boot cannot show the saving. A real AArch64 machine, or KVM on one, would. This is in long-unmap-3's journal too: TCG cannot even catch a missing flush.

## Tests

- `aarch64-bigmem-test`, `aarch64-pages-test`, `aarch64-test`, `pages64-test`: all passed.
- Kernel builds for x86_64, aarch64, riscv64 and loongarch64 with no new warning.

## Bugs

None found. TheJat-WSL read long-unmap-3's process.rs (mail 238) and found none either. Its order of `Drop` against the tables guard is the one "Correctness" relies on.

## Testing note

The AArch64 memory tests (bigmem's walk and shoot modes, the pages test) cover the changed path. As long-unmap-3 says, under TCG they show that nothing breaks, not that the flush is needed.
