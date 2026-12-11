# RISC-V 64, address-space tags (rv-asid-1)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-11. On top of `rv-iommu-2`. It does not depend on LoongArch's step 1. Development only: built and host-tested, not booted.*

## Why

`arch-riscv64-2`'s journal listed this gap: "ASIDs, then shootdowns aimed only at the harts that ran the tables". RISC-V switched programs with a `satp` write and a full `sfence.vma`. A program switched back to then walked its tables again for every page it touched. K71 (memory-5) gave the PC PCIDs and AArch64 ASIDs: a pool of 255 tags, and each CPU's record of which space, at which generation, it last ran under each tag. RISC-V reported `tags_on() == false` and used none of this.

Searched first, on every branch of both repositories: no earlier RISC-V ASID work.

## Merge order

After `rv-iommu-2` (and so after everything under it). It does not touch LoongArch's files.

## What was done

The coordinator's conditions for this item, and where each one is met:

1. **No ASIDs means the full flush, as before, logged.**
   - `mmu::probe_asids` writes all ones to `satp`'s ASID field and reads back what stuck. This is the privileged specification's way. Then `satp` is put back and the TLB emptied.
   - The boot hart probes in `init_cpu`, and every other hart in `secondary_main` before it is released. The machine's count is the fewest any hart showed (`fetch_min`).
   - Fewer than 8 bits cannot hold the pool's 255 tags, so `tags_on()` is false. `activate_space` is then today's `activate`, and the shootdown is today's (every other started hart, every ASID).
   - The boot logs `[memory] ASIDs: N bits - ...` either way. A later hart that turns tags off says so.
2. **Rollover uses K71's generation scheme; every hart flushes before reusing a tag.**
   - There is no separate rollover: tags come from `spaces.rs`'s pool and go back to it when a process ends.
   - Each hart's record (space id, generation) per tag makes `spaces::enter` say "forget". This happens when the tag last ran another space, or this one at an older generation.
   - `activate_space` then does `sfence.vma zero, tag` **before** the `satp` write. This hart is not running that tag, so nothing refills it in between.
   - `forget_tag` (a tag given back) does nothing, as on x86. RISC-V has no broadcast flush, and the records already make each hart forget before it runs the tag's next owner.
3. **Remote shootdowns reach every hart that may hold the tag, and wait.** (`tlb::shootdown` on RISC-V, steps in `kernel64::riscv64::asid::shootdown`.)
   - The process moves to a new generation, with a SeqCst fence. Only then are the harts running its tables read.
   - Those harts, less this one and less any switched off, are asked through the firmware: `sbi_remote_sfence_vma_asid` (RFENCE function 2, new in `sbi.rs`). It returns once every hart named has done it.
   - This hart forgets its own part: `sfence.vma va, asid` page by page, or the whole ASID past 64 pages.
   - Harts that ran the process before but run something else now are not asked. They forget the tag when they next run it, by the generation. This is the same ordering argument as x86's (spaces.rs): either the shootdown sees the hart running, or the hart sees the new generation.
   - The caller frees the frames only after the return.
4. **Offline harts are skipped, as sched-25's `to_ask` does.**
   - `asid::to_ask(candidates, off, me)` leaves out this hart and those switched off.
   - RISC-V has no offline harts yet: sched-25's states are AArch64's and the PC's, and are not under this branch. So `off()` is empty in the kernel today. Once hotplug comes to RISC-V, it is the one line to fill in.

Other changes:

- `smp::fence_on(cpus, start, size, asid)` fences any set of harts; `smp::started()` gives the started harts.
- `spaces::Space::tag()`.
- `kernel_unmapped` (the kernel's own pages, which are global) is unchanged: every hart, every ASID.
- `scripts/riscv64-test.sh` checks, on every boot:
  - `[memory] ASIDs: 16 bits - ...`;
  - the self-test's `spaces` line with a non-zero count of switches that kept the TLB.

**Host tests** (`riscv64::asid`, 5):

- whether tags are used: enough bits and the firmware's RFENCE, else the full flush (with too few bits reported first);

- the bits that stuck (16, 0, 7 and 8, with the root's bits not counted);
- with tags, the exact call order: new generation, running harts, off harts, the firmware asked under the tag, this hart, return;
- which harts are asked: never this one, never one switched off, none at all when no other hart runs the tables, and not harts that only ran it before;
- without tags, every other started hart under every ASID, with no generation moved.

A recording fake stands in for the kernel's `Harts`.

## Bugs

- **Found while building: the new file was left out of the first kernel commit.** Fixed by amending before the push; `git show --stat` was checked.
- **Found while writing: the secondary hart's "fewer ASID bits" line could never print.** The first version tested `tags_on()` after the probe had already lowered the count. It now compares before and after.

## Risks (known only by booting)

1. **QEMU keeps all 16 bits** (`target/riscv/csr.c`, `write_satp`: the value masked with `SATP64_ASID`; read, not booted). If it kept fewer than 8, the boot would say "every switch forgets", and riscv64-test's new check would fail. That would be a wrong reading of QEMU, not a kernel fault.
2. **The firmware's RFENCE (closed at the coordinator's request, second commit).** The boot hart now probes for the extension (the SBI base extension's `probe_extension`, for 0x52464E43 "RFNC").
   - Without it, no hart can make another forget pages under one ASID. Tags are then not used at all: every switch forgets everything, as before. The boot says why: `[memory] ASIDs: N bits, but the firmware has no RFENCE ...`.
   - The decision is `asid::decide(bits, remote_fence)`: Tags, TooFewBits or NoRemoteFence. It is host-tested, and too few bits is reported first.
   - What is left is only that OpenSBI's RFENCE implements function 2 (`remote_sfence_vma_asid`), which its specification has had since v0.2. A firmware without RFENCE at all also breaks today's remote flushes for the kernel's pages and new mappings. That is not new here; this branch only refuses to rely on it for tags.
3. **Probing changes `satp` for a moment on a running hart.** The kernel's pages are global, so the kernel keeps running under any ASID. If some kernel mapping were not GLOBAL, its translations would be walked again under the probe's ASID. That is harmless, and flushed right after.
4. **Page-table pages** are freed only when a process's whole lower half is (`PageTables::free_lower`). That happens after it ran its last, and before its tag returns to the pool. A page-by-page `sfence.vma va, asid` drops only leaf entries, so a mid-life free of a table would need the whole ASID; nothing frees one mid-life today.
5. **`commit_mappings`** (after mapping a page) still fences every hart under every ASID, as before. That is correct, but narrowing it to the process's harts and tag would be the next saving.

## Testing note

- **Host tests:** all 402 of the kernel's pass (397 before; 5 in `riscv64::asid`, the fifth for the RFENCE decision).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, with no new warnings; `make unsafe-check`.
- **For the night, once merged:**
  - `make riscv64-test`, every boot (`plain`, `sbi-timer`, `smp2`, `smp4`, `disk`, ...), now also checking the ASID line and the kept switches;
  - `make riscv64-disk-test` and `make riscv64-pci-test` (the shell and programs on several harts);
  - nothing changes for x86_64 or AArch64 apart from `Space::tag`, which is unused there.
