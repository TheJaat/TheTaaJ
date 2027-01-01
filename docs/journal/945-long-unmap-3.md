# K?-long-unmap measured under emulation; AArch64's walks 70 times faster (long-unmap-3)

*Journal entry #945 · MaK-WSL/sched, the night of 2026-12-16/17. On main (e5643edf5). long-unmap-1 and long-unmap-2 (entries 447, 448) made `munmap`, `mprotect` and `MADV_DONTNEED` walk a big touched range 512 pages per hold of the process's locks, interrupts on between. Both left "a measurement under emulation" for later; this is it. The measurement also found AArch64's walks 50 times slower than x86's, and why, and fixes that.*

## The measurement

**`bigmem walk`** (new, in `bigmem.c`, run by `bigmem-test.sh` on both architectures) touches 1.5 GiB (393,216 pages), then times, over all of it:
- `mprotect` to read-only, checking every page;
- `mprotect` back;
- `MADV_DONTNEED`, checking every page reads as zeros;
- a second touch, then `munmap`.

**Interrupts off, before and after** (x86-64 under TCG, one CPU so the walk runs on CPU 0, whose ticks the kernel watches). These are experiment-only builds, not committed:
- "before" is CHUNK set to 10⁹, so one hold walks everything (the code before long-unmap-1/2);
- the kernel's late-tick threshold (`LATE_TICKS`) was lowered from a quarter second to 2 ticks, so `[clock] CPU 0 had no tick for N ms` says every gap of 20 ms or more.

| Call (its time) | before: longest gap during it | after: longest gap |
|---|---|---|
| mprotect to read-only (0.28-0.30 s) | **280 ms** | under 20 ms |
| mprotect back (0.27 s) | **290 ms** | 20 ms |
| MADV_DONTNEED (0.20-0.23 s) | **170 ms** | 30 ms |
| munmap (0.18-0.20 s) | **170 ms** | 30 ms |

- Before, each walk was one gap as long as the call: interrupts off for all of it.
- After, the gaps are TCG's own noise. The touch beforehand, with no walk, shows gaps of 40-70 ms.
- A chunk of 512 pages is about 0.4 ms here.

So long-unmap-1/2 did what they said, under emulation as well.

**The test does not fail on a late tick.** bigmem-test.sh shows the times and any `had no tick` line in the walk's part, but does not fail on them. With its 4 CPUs the walk need not run on CPU 0, and a host's stall prints the same line, so such a check would be unreliable both ways.

## What the measurement found: AArch64's walks took 10 s

| Walk of 1.5 GiB | x86-64, KVM | x86-64, TCG | AArch64, TCG (before) | AArch64, TCG (after) |
|---|---|---|---|---|
| touch (no walk) | 0.15-0.20 s | 1.0-1.2 s | 0.44-0.47 s | 0.44-0.45 s |
| mprotect to read-only | 0.06 s | 0.28-0.33 s | **10.6 s** | **0.17 s** |
| mprotect back | 0.06 s | 0.27-0.29 s | **10.4 s** | **0.16 s** |
| MADV_DONTNEED | 0.06 s | 0.20-0.23 s | **10.2 s** | **0.10-0.13 s** |
| munmap | 0.06 s | 0.18-0.20 s | **10.3 s** | **0.13-0.14 s** |

**The cause:** every page a walk took out or changed was forgotten at once (`mmu::flush`). On AArch64 that is `tlbi vaae1is` and `dsb ish`: a broadcast that waits until every CPU has done it. 393,216 of them took 26 µs each under emulation. On a real ARM machine each is a round of messages to every core, cheaper but still the walk's main cost. Linux's arm64 `flush_tlb_range` flushes the whole address space past `MAX_DVM_OPS` pages for this reason. x86's `invlpg` is this CPU's alone and cheap. The other CPUs are told once, by the shootdown after the walk. On AArch64 that shootdown is empty, because the broadcasts already did its work.

## The fix

**`Forget`** (process.rs): the pages one chunk of a walk changed.
- On AArch64, a chunk keeps them. When it ends, it forgets them one by one if there are at most 32 (`FORGET_ONE_BY_ONE`, the same choice as x86's `PAGE_BY_PAGE`). Otherwise it forgets every entry under the process's tag (its ASID) at once: `mmu::forget_tag`, `tlbi aside1is`, the same instruction the kernel already uses when a tag is given back (spaces.rs).
  - Only this process's entries go, not the kernel's or other processes'.
  - A process without a tag runs under ASID 0, and `forget_tag(0)` forgets ASID 0's entries, which is where its entries are.
- **The order is kept:** a chunk forgets its pages before it lets go of the tables lock. `Forget` is declared after the lock guard, so it is dropped first on every way out of the chunk, including the early returns. Between chunks the TLBs agree with the tables, as when each page was forgotten as it went. No caller's reasoning changes: frames are still given back only after the walk and its shootdown.
- **mprotect's pages:** each page's entry is cleared and set again with the same frame and other access. Then it is forgotten at the chunk's end, not between the clear and the set. On AArch64 a change of access alone needs no break-before-make. Until the chunk ends a CPU may still use the old access, as it may until any change is forgotten, and the call has not returned yet.
- **Other architectures:** x86-64, RISC-V and LoongArch forget each page at once, exactly as before (`Forget` with no tag). `unmap_range`, which undoes a mapping that failed part way (a few pages), does the same everywhere (`Forget::at_once`).
- **`Space::tag`**'s `allow(dead_code)` (all but RISC-V) is gone: it is used on every architecture now.

**`bigmem shoot-many`** (new): `bigmem shoot` with 64 pages unmapped at once instead of one. A reader on another CPU reads the last page, and must fault. On AArch64, 64 pages take the tag's path. It passes on both architectures.

## What the test cannot prove under emulation

A mutation run on AArch64 removed the tag flush: `shoot-many` still passed. A second mutation removed every flush in the walks: **`shoot` and `shoot-many` both still passed.** QEMU's TCG flushes more than it is asked to. As far as I can tell from its source (not proven), a broadcast invalidation of a page in a range where QEMU has seen big pages flushes the whole TLB of every vCPU. The kernel's direct map uses big blocks, and broadcasts from anywhere else then cover the missing one.

So no emulated AArch64 test proves these flushes, and **that was already true of the one-page `shoot` check.** `shoot-many` is kept because on KVM or a real ARM machine it would catch a missing flush. Until one runs it, the case for the fix rests on reasoning: the instruction is the one already in use for tags, and the order is the one before.

## Bugs

- **AArch64: a big walk made one broadcast TLB invalidation per page** (above). Evidence: 10.2-10.6 s per walk of 1.5 GiB against 0.2-0.3 s on x86 under the same emulator. Cause: `mmu::flush` per page, each a `tlbi vaae1is` with its `dsb ish`. Fix: a chunk's pages forgotten together (`Forget`). Proof: 0.10-0.17 s, every page right, shoot and shoot-many killed as before.
- My own slip, not in the code: the first regression run was started from the scripts directory, so every target failed with "No rule to make target". It was rerun from the tree's top.

## Testing note

- Host: the kernel's 643 tests.
- The kernel builds for x86-64, AArch64, RISC-V and LoongArch with no new warning.
- Boots, all passed on the final code:
  - bigmem64 and aarch64-bigmem, each run again after `shoot-many` was added;
  - pages64, aarch64-pages, protect64, aarch64-test, smp64, riscv64-test.
- Measured: the walk-only experiment above (x86-64 TCG, one CPU, before against after); the walk's times in bigmem64 (KVM) and aarch64-bigmem (TCG).
- Mutations (AArch64): neither was caught, as explained above.
