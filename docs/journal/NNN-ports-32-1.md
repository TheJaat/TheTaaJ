# ports-32-1 (M9, K175): the three 32-bit port lines joined - k175-9 (i686 and ARMv7 high memory, low memory's own pressure) and k175-rv32-2 (RV32's harts, high memory, C library)

*Journal entry · TheJat-WSL, 2026-12-25. A merge-only branch for the one-batch stack: TheTaaJ and TheKernel `ports-32-1`, made at origin/k175-9 (TheTaaJ 54b76d715, TheKernel 7bfee6c4; it holds k175-5b-2, k175-8 and k175-armv7-2), with origin/k175-rv32-2 merged in (TheTaaJ ad66528be, TheKernel 2c80f87a; it holds k175-rv32-1 and k175-8). Booted on qemu-system-i386 (KVM), qemu-system-arm, qemu-system-riscv32, qemu-system-riscv64, qemu-system-aarch64 and the PC's quick boot.*

## Step 0: what was there

- K175's row (docs/items/era-28.md) and the two journals, NNN-k175-9 and NNN-k175-rv32-2. k175-9 wrote out its windows.rs resolution for the RV32 lane to match, and k175-rv32-2 renamed `Windows::offset` to `physical_offset` (TheKernel 2c80f87a) for the same reason: the two lines had already agreed on `reaches` from `ram_base` and `with_frame` at `physical + physical_offset()`.
- k175-rv32-2's journal: "Its low-memory pressure (`reclaim_level::memory_short`) is not taken here: RV32 gets it when the branches meet." This branch is where they meet.
- Neither line is in main; both share k175-8 (merged into each). No other branch joins them.

## What was done

**1. The merge (TheKernel 97014889, TheTaaJ a2253ed50).** Conflicts, and how each was resolved:
- **memory/windows.rs** (TheKernel): both lines added `ram_base` and `physical_offset()` the same way. One `ram_base` field kept, at k175-9's place in the structure, its doc naming ARMv7 and RV32; the auto-merge had put `ram_base: 0` twice into W64 and W32, one of each dropped. `W32_ARM` and `WRV32` both kept, `NATIVE` three ways (W32 for a 32-bit CPU that is neither ARM nor RV32). `sound` takes rv32-2's `low > ram_base` (an empty low memory is unsound; ARMv7's test of a low memory below the base still fails it). k175-9's `TEST_PAGES_32` kept; rv32-2's assert for selftest.rs's "window's last page" dropped, since selftest.rs now uses `TEST_PAGES_32`; `TEMPORARY_32` asserted to fit `WRV32` and `W32_ARM`. Both lines' host tests kept (`armv7s_*`, `rv32s_*`). The module doc's RAM-base paragraph names both CPUs.
- **mm.rs**: k175-9's two constants kept - `DIRECT_MAP` (the window's start) and `PHYSICAL_OFFSET` (what a physical address gains). rv32-2 had made `DIRECT_MAP` itself the offset, and its two uses of it as one, in arch/riscv64/mmu.rs's self-test (`direct`, `inside_megapage`), now say `PHYSICAL_OFFSET` (on RV64 the two are equal). RV32's `set_entry` (Sv32's four-byte entry, `sfence.vma` after a mapping) and its Sv32 template check merged beside ARM's barrier and `flush_here`.
- **tlb.rs**: `kernel_unmapped`'s cfg takes riscv32 (rv32-2's list, which has arm too); the shootdown comment is k175-9's.
- **programs.rs**: `HMEMCHECK` for x86, arm and riscv32; both `CTLS`s (ARMv7's, RV32's).
- **selftest.rs**: `high_memory_programs` for x86, arm and riscv32; the "direct map holds" size from the RAM's base, one copy.
- **A semantic conflict:** arch/riscv64/mmu.rs's RV32 `TEST_PAGE` was `TEMPORARY_32.span().end` - which k175-9 made selftest.rs's paging page. It is now `TEST_PAGES_32 + PAGE_SIZE`, as the i686 and ARMv7 mmu.rs checks; `TEST_PAGES_32`'s doc says so.
- **Makefile** (TheTaaJ): the `.PHONY` line holds both branches' targets.
- **user/.cargo/config.toml**: both blocks - ARMv7's compiler-rt pin, then RV32's target and compiler-rt pin. libc/.cargo/config.toml merged by itself.
- **libc's 32-bit layout asserts** (status.rs, statvfs.rs, system.rs): both lines had added the ARMv7 and RV32 values - the same numbers. One set kept, rv32-2's form: cfg x86 for i686's values, and one case for every other 32-bit CPU (`struct stat` as the 64-bit CPUs', statvfs 72, timespec and timeval 16, rusage 88); k175-9's arm-only copies dropped; the comments name both CPUs.

git rerere recorded every resolution (both repositories).

**2. Low memory's pressure on RV32 (TheKernel 7d5fa032).** k175-9's `reclaim_level::memory_short`, `pressure::note`/`check` with low memory's count and `selftest::low_memory_pressure` are CPU-neutral: no cfg in them names a CPU, and `low_memory_pressure` runs from `top_of_memory` whenever the top frame is high memory - on RV32's memory boots too. What it took:
- riscv32-test.sh's memory boots (2 and 3 GiB) ask for the line, as i686-test's and armv7-test's do ("low memory filled, and no pressure (k175-9)" otherwise).
- `low_memory_pressure`'s loop gives back what it found (`break (low, total, reserve)`) instead of setting an `Option` first: the 32-bit kernels' builds warned "value assigned to `turned_at` is never read".
- selftest.rs's `pub use` of rv32-2's `shootdown`, which only RV32's boot calls, warned "unused import" on every other kernel (seen in the AArch64 build): `allow(unused_imports)` where the CPU is not RV32, the check itself left built for all.

## Bugs

- **Two checks on one page** (found reading the merge, before any boot): RV32's mmu.rs self-test page and selftest.rs's paging page were both `TEMPORARY_32.span().end` after the merge - each line had moved its own check there. The two run one after the other, so no boot showed it; the page is now the second past the slots, as on i686 and ARMv7.
- **`DIRECT_MAP` meant two things** (found resolving mm.rs): rv32-2's offset and k175-9's window start. Taking k175-9's names without changing riscv64/mmu.rs would have made RV32's self-test read `0x8000_0000 + physical` - above 4 GiB, wrapped. Both uses now say `PHYSICAL_OFFSET`; the RV32 checks boot passed with them.
- **Two warnings** - k175-9's `turned_at` (seen in the first RV32 build) and rv32-2's unused `shootdown` import (seen in the AArch64 build): fixed as above; kernel-riscv32 and kernel-armv7 built again with no kernel warning. (user/'s `stepee` "cannot find entry symbol _start" on the 32-bit user builds is both lines' own: the debugger's 32-bit parts are not written, as their journals say.)

## Tests

- **Host tests:** `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 909 passed, 3 ignored (884 on k175-9, 898 on k175-rv32-2, the shared ones counted once). `cd kernel/abi && cargo test --target x86_64-unknown-linux-gnu`: 117 passed. `make libc-test`: every suite passed (13).
- **Boots** (under the shared boot slots, one `make *-test` at a time in this worktree), on the final tree:
  - `make riscv32-test`: checks, sbi, smp2, smp4, disk, memory 2G, memory 3G, init - "every boot passed". The new lines:
```text
memory 2G: [selftest] low memory: 293692 frames of it taken by the kernel, 30413 left (the level 30414) with 767 MiB of high memory free: the pressure signal turned on; given back, off
memory 3G: [selftest] low memory: 293671 frames of it taken by the kernel, 30410 left (the level 30411) with 1791 MiB of high memory free: the pressure signal turned on; given back, off
smp4:      [selftest] shootdown: a kernel page moved to another frame under 4 CPUs; each, having read the old one, read the new one after
```
  - `make armv7-test`: checks, checks-smp2, disk, disk-smp4, init, memory-3G (3 hmemchecks, 1920 MiB) - "every boot passed".
  - `make i686-test` (KVM): checks, init, panic, disk, memory 3G (4 hmemchecks, 2560 MiB) and memory 8G (7, 4481 MiB) - "every boot passed".
  - `make riscv64-test`: plain, sbi-timer, smp2, smp4, disk, init, screen and the fault boots - "all passed".
  - `make aarch64-test`: "all passed".
  - `make quickboot64-test`: "the boot for use reached the shell in 4.360 s (kvm)", passed.
- **The new script check, tried:** riscv32-test.sh's regex run over memory-3G's log finds the line, and over the same log with the line taken out does not.

## What is still missing

Nothing new: both lines' lists stand - memory objects in high memory (the DMA split first), reclaim for low memory, memd's view of low memory, the trace ring's 32-bit layout, RV32's disk for its C programs, the debugger's RV32 parts, jit-1's Sv32 case, and real hardware for the ARM barrier and the RV32 slot fence.

## Testing note

- **Booted** (by me): the boots above. The tester's RV32 pressure boot: `qemu-system-riscv32 -M virt -m 3G -smp 2 -nographic -append "noinit hmem" -kernel kernel/kernel64/target/riscv32imac-unknown-none/release/kernel64` must print "[selftest] low memory: ... the pressure signal turned on; given back, off" and then the hmemcheck line.
- **For the 64-bit kernels** the merge changes nothing: `ram_base` 0, `PHYSICAL_OFFSET == DIRECT_MAP` (a const assert), riscv64/mmu.rs's `direct` the same address.
- **Disk:** the build output of this worktree is deleted at the end.
