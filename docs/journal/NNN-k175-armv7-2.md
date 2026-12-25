# k175-armv7-2 (M9, K175): ARMv7-A step 2 - all of virt's low memory from the RAM's base, SMP by PSCI CPU_ON, ASIDs, libc's C half and ctls, compiler_builtins pinned

*Journal entry · TheJat-WSL, 2026-12-25. On k175-armv7-1 (TheTaaJ ca666d90f, TheKernel 80edb8c6). TheKernel `k175-armv7-2`: 43dfd3ad (RAM), ba6f70a3 (SMP), fe1158c4 (ASIDs), 6312afdd (ctls), f6a5b5a0 (the broadcast TLB check, the ASID self-test through the switch). Booted on qemu-system-arm 10.2.1, `-M virt,highmem=off -cpu cortex-a15 -m 1G`, with `-smp 1`, 2 and 4.*

## Why

Entry NNN-k175-armv7-1 took ARMv7-A to init and the shell and listed what was left. This step does that list in its order: the RAM, the other CPUs, ASIDs, libc's C half, and the pinned build-script output. The user's K175 decisions still hold: E7 kept, PAE/LPAE only, the 2/2 split, RV32 with locks.

**Step 0, what was there first.**
- The K175 row is in docs/items/era-28.md. Branches k175-1 to k175-7 and k175-armv7-1 exist.
- **k175-8** (high memory, in its own worktree) builds the 32-bit high-memory scheme. When I looked, its kernel had no changes yet. So this step builds no high memory: it caps the RAM at the direct map and leaves a hook (below).
- k173-5 (MIPS and SPARC ASIDs) is not merged into this branch. spaces.rs is already the shared tag allocator: 255 tags per machine, and per-CPU records of which space each tag last held.
- armv7-1's page flush was already TLBIMVAAIS, which reaches every CPU. Only the switch forgot everything (TLBIALLIS).

## What was done

**1. The RAM: the direct map starts at the RAM's base (TheKernel 43dfd3ad).**
- `memory::windows::Windows` has a new field, `ram_base`. It is 0 for W64 and W32. `physical_offset()` is `direct_map - ram_base`.
  - The low part of memory is now cut to `[max(start, ram_base), min(end, ram_base + low)]`.
  - `map_direct` maps physical p at p + offset.
  - `sound()` also asks that the base is 2 MiB-aligned and that the low part fits the direct map.
- `W32_ARM` is W32 with `ram_base` 0x4000_0000, low memory up to 0x9000_0000, and the direct map at 0x8000_0000. It is NATIVE when target_arch is "arm".
- mm.rs: `PHYSICAL_OFFSET = WINDOWS.physical_offset()`, used for the frame table and for a program's tables (process.rs: one line, `mm::PHYSICAL_OFFSET` in place of `DIRECT_MAP`). On the 64-bit kernels an assert keeps it equal to DIRECT_MAP.
- The kernel image is now linked at 0x8020_0000, its own place in the direct map (linker-armv7.ld: `IMAGE_OFFSET` 0x4000_0000). `armv7::KERNEL_LINK` is computed from the script's values, and a host test reads the script.
- The boot tables:
  - one RAM directory, in root slots 1 (the identity) and 2 (the direct map);
  - the early device window at 0xFF80_0000 gets its own directory, `BOOT_DEVICES`, in slot 3. Before, it shared the RAM's directory, which no longer reaches GiB 3.
- **The cap, and the hook for k175-8.** RAM above low memory (1.25 GiB from the base) is left out with mm.rs's existing line, "[memory] N MiB above low memory (M MiB) left out: no high memory yet". `Windows::above_low_memory` also counts RAM below `ram_base`. It is the hook k175-8 fills.
- Result with `-m 1G`: "[memory] 257479 frames free of 524288 (1005 MiB)". Before this step only 256 MiB was used. With `-m 3G`: "1792 MiB above low memory (1280 MiB) left out", and the last frame 0x8ffff000 at 0xcffff000.
- mmu.rs's self-test checks the direct map from the base, and its last frame, against the CPU's own translation.
- user/src/bin/peek.rs: ARM's KERNEL_CODE is 0x8020_0000.

**2. SMP by PSCI CPU_ON (TheKernel ba6f70a3).**
- psci.rs: `CPU_ON_32` (0x8400_0003) and `AFFINITY_INFO_32`, the SMC32 calls. A host test checks they are the 64-bit calls without bit 30.
- `armv7::smp::Start`: the four words a new CPU reads with the MMU off (boot root, kernel root + 16, stack top, index), at fixed offsets. `Start::new` refuses an unaligned root, a root above 4 GiB, a stack outside the kernel half or not 8-aligned, and an index past MAX_CPUS.
- arch/arm/smp.rs is rewritten on AArch64's model:
  - The boot CPU reads the conduit (hvc on virt) and plans with psci.rs. For each other CPU it gives a stack, writes `Start` and cleans its cache line, and calls CPU_ON_32 with the physical `secondary_start` and the physical Start.
  - It waits for each CPU's hand-shake.
  - The CPUs count together, with and without a lock.
- The new CPU's path:
  - `secondary_start` (entry.rs): loads MAIR0, TTBCR, TTBR0 (the boot tables) and TTBR1; forgets the TLB, the instruction cache and the branch predictor; turns the MMU on; jumps high; takes its stack; writes **TPIDRPRW** with its index; sets VBAR.
  - `secondary_main` (smp.rs): drops the identity, turns on the FPU, sets up its GIC CPU interface, says it is awake and counts. After `release` it starts its own generic timer and runs its idle thread.
- The per-CPU parts:
  - `arch::cpu()` reads TPIDRPRW. The boot CPU writes 0 there in `_start_high`.
  - `KERNEL_STACK` (the stack an exception from user mode takes) is one per CPU.
  - gic.rs: `init_here` notes each CPU's banked ITARGETSR0 byte. `send_software` sends a software interrupt to a set of CPUs with `armv7::smp::target_list`, which is host-tested.
  - controller.rs's Reschedule uses it.
- **TLB maintenance** is broadcast: a page by TLBIMVAAIS, everything by TLBIALLIS. tlb.rs needs no shootdown on ARM, as on AArch64. A boot check (smp.rs `tlb_check`) shows it: CPU 1 reads a page, CPU 0 maps it to another frame and forgets it, and CPU 1 must read the new frame. The local flush (TLBIMVAA) survived every other check, and only this one catches it (below, Tests).
- `stop_others` (for a panic) sends SOFTWARE_STOP to every CPU but this one. `system_power` uses PSCI.
- boot_armv7.rs runs `selftest::smp()` after `release`.

**3. ASIDs (TheKernel fe1158c4).**
- `armv7::regs::ttbr0(root, asid)` puts the 8-bit ASID in TTBR0's bits 55-48 (TTBCR.A1 stays clear, so TTBR0 holds the ASID). It is host-tested.
- mmu.rs:
  - `tags_on()` is true.
  - `activate_space(root, tag, forget)` writes TTBR0 with the root and the process's tag in one write. It forgets that tag's entries on this CPU (TLBIASID) only when spaces.rs says the tag last held another space here.
  - Tag 0 (untagged: a 256th space) is forgotten at every switch.
  - The kernel's own threads get the empty table under ASID 0.
  - `forget_tag` (a tag given back to the pool) is TLBIASIDIS, for every CPU.
- **The rollover is spaces.rs's.** It has 255 tags; once they run out a space runs untagged. A tag that has passed to another space is forgotten at its next switch on each CPU, through the per-CPU (space, generation) records. tlb.rs moves no generation for ARM: its page flush reaches every ASID.
- Kernel pages are global and a program's are not (nG), as before.
- mmu.rs's self-test, "[paging] ASIDs: ...". Every switch in it goes through the scheduler's own `activate_space`:
  - two trees at one address, each under its own tag, switched 8 times, each reads its own frame;
  - then one tag for both trees: each reads right only because of the switch's forget. QEMU keeps its TLB while the ASID stays the same, so this catches a missing TLBIASID;
  - last, a switch back under that tag without forgetting, then `forget_tag`: the first tree's frame must be read again, so a forget_tag that does nothing is caught.
- The spaces check now shows switches that kept the TLB: "every TLB tag given back; 14 switches kept what the TLB held, 21 forgot it" (-smp 2). armv7-test.sh asks for at least one.

**4. libc's C half for ARMv7, and ctls (TheTaaJ d11cc6dae, TheKernel 6312afdd).**
- Makefile `cprogs-armv7`:
  - builds libc's Rust half for armv7a-none-eabihf, and the C half: the same 306 files as the PC's;
  - archives libc.a as on the other CPUs;
  - compiles and links every C program in C_PROGRAMS against it: **all 30 link**;
  - builds ctls with its own TLS offset (`.tdata ALIGN(64) + 32`, as RISC-V's and i686's).
  `kernel-armv7` depends on it.
- `TAAJ_ARMV7_CFLAGS`: A32, hard float, VFPv3-D16, as the Rust programs. clang 23 has no strict floating-point exceptions for 32-bit Arm. It warns about `-ffp-exception-behavior=strict` and about musl's `#pragma STDC FENV_ACCESS ON` (fma.c), and compiles as without them. `LIBC_ARMV7_FLAGS` turns off those two warnings, and only for ARM.
- The EABI's long double is a double (53-bit mantissa). Each C file that picks a long-double layout got a branch for it, gated on `__LDBL_MANT_DIG__ == 53`:
  - format.c: formats it as a double;
  - float.c: strtold's limits are strtod's, and fabsl's sign byte is 7;
  - complex_ops.c: the compiler calls __muldc3 and __divdc3, already there;
  - libm.h: no `ldshape`, since every long double function takes musl's double path.
- signal.c: `__taaj_signal_entry` for ARM. It keeps d0-d15 and FPSCR around the handler, then calls signal_return (37) by `svc #0`, with r7 the number and r0 the address of the six-argument block. The ARMv7 programs use only d0-d15, since they are built for VFPv3-D16.
- libc's Rust half: the layout checks for stat, statvfs, timespec, timeval and rusage now follow the EABI, where 64-bit fields are 8-aligned (i686 aligns them to 4). The values are clang's, from the C headers. i686's checks are unchanged.
- The kernel embeds build/c-armv7/ctls and runs it in the user check: "[ctls] each thread its own thread-locals and errno (0)". ctls reads its thread pointer as clang does, `mrc p15, 0, rN, c13, c0, 3` (TPIDRURO), which the switch loads. This closes armv7-1's untested sixth mutant (TPIDRURO against TPIDRURW).

**5. compiler_builtins pinned (TheTaaJ 633354820).**
- user/.cargo/config.toml and libc/.cargo/config.toml have `[target.armv7a-none-eabihf.compiler-rt]`. Its six cfg lines are read from both builds' run/stdout: target_abi_eabihf, intrinsics_enabled, optimizations_enabled, f16_enabled, f128_enabled, feature="mem", and no mem_unaligned.
- The build script no longer runs, and the rebuilt programs passed armv7-test.

## Bugs

- **The early device window lost its table (found building part 1).** With the direct map at the RAM's base, the RAM directory sits in root slots 1 and 2. The device window at 0xFF80_0000 was in slot 3 and had used the same directory. The first boot of part 1 would have hung at the first UART write. It now has its own directory, BOOT_DEVICES, in slot 3, and a host test checks the slot.
- **libc's layout checks assumed i686's alignment on every 32-bit CPU.** stat, statvfs and rusage put 64-bit fields at 4-aligned offsets, which is right for i686 but not for ARM's EABI. libc's Rust half did not build for ARM until they were split by CPU.
- **A boot test racing its own build.** An armv7-test was queued on the kernel ELF while that ELF was being rebuilt for the next part. I stopped my own queued run and from then on booted copies (build/armv7-pN). No wrong result was reported.
- **The local TLB flush survived the boots** (the tlb_local mutant). Nothing in the boot read a page on one CPU after another CPU changed it, so I added `tlb_check`.
- **That first tlb_check could not fail.** It gave the first frame back before taking the second, and the allocator handed out the same frame. So CPU 1's stale entry read the new value, and the check passed even with no flush at all (a diagnostic mutant). It now holds two frames to the end. Both the local flush and no flush are caught.
- **The first ASID self-test skipped the switch's own forget.** It called the TTBR0 write and TLBIASID directly, so dropping the `forget` branch in `activate_space` survived the boot. It now switches through `activate_space`.
- **fscheck under load** (not this branch's): one armv7-test run failed fscheck's "silent in place too" right after "[clock] CPU 0 had no tick for 700 ms". The host was running many lanes' QEMUs. That check races a 30-tick patience against a 100-tick stall. The re-run alone passed every boot. The panic also left QEMU running, so the script reported "QEMU did not end by itself": an ARM panic halts and does not switch the machine off.

## Tests

**Host tests** (under the 3 GiB cap): `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: 860 passed, 3 ignored (853 before). New tests:
- windows: armv7s_direct_map_starts_at_its_rams_base, armv7s_direct_map_is_mapped_from_the_base, W32_ARM sound (a const assert);
- armv7: the linker script's values, Start's offsets and refusals, target_list, ttbr0_holds_the_asid_above_the_root, the boot tables' device slot;
- psci: the_32_bit_calls_are_the_64_bit_ones_without_the_64_bit_flag.

**Boots** (armv7-test.sh: checks, checks-smp2, disk, disk-smp4, init with -smp 2). Every boot passed after each part. On the final kernel:
```
[cpu] LPAE on (long descriptors), the kernel running at 0x80200000; r2 was 0x0
[memory] 257477 frames free of 524288 (1005 MiB), bitmap 191 KiB at 0x40100000
[paging] the direct map starts at the RAM's base: physical 0x40000000 at 0x80000000, the last frame (0x7ffff000) at 0xbffff000
[paging] ASIDs: two trees at one address, 8 times each under its own tag, each read its own frame; one tag for both, forgotten between (at the switch, then given back), read each its own; 2 frames given back
[smp] CPU 1 awake: MPIDR 0x80000001, stack below 0xe0010000
[smp] CPU 2 awake: MPIDR 0x80000002, stack below 0xe0020000
[smp] CPU 3 awake: MPIDR 0x80000003, stack below 0xe0030000
[smp] 4 CPUs awake: CPU 1, 2, 3 started by the firmware (PSCI 1.1 CPU_ON, asked by hvc)
[smp] counting together: 4 CPUs reached 400000 of 400000 with a lock; without one 387268, 12732 lost
[smp] TLB: a page CPU 1 had read, mapped to another frame and forgotten by CPU 0 (TLBIMVAAIS): CPU 1 read the new frame
[smp] 4 CPUs run threads: each has its own timer and idle thread, and all take from one queue
[selftest] smp: threads ran on all 4 CPUs at once; 40000 hand-offs between two threads, none lost; nothing leaked
[ctls] each thread its own thread-locals and errno (0)
[selftest] user: hello exited 42, spin, heapcheck and ctls exited 0, peek, cli and memro were killed; 14 processes, nothing leaked
[selftest] spaces: every TLB tag given back; 3 switches kept what the TLB held, 21 forgot it
```
With -smp 2: "2 CPUs reached 200000 of 200000 with a lock; without one 192915, 7085 lost", and "threads ran on all 2 CPUs at once".

**Hand mutants**, each applied alone and then restored.

Host-tested (12 of 12 caught, by failing tests):
- windows.rs: no cut at ram_base; offset without ram_base; RAM below the base not counted; base alignment not checked; map_direct without the offset;
- armv7.rs: kernel root without +16; target_list ignoring the set; the ASID shifted to bit 32; the stack check dropped; Start's stack and index swapped; the device slot given the RAM directory;
- psci.rs: CPU_ON_32 with the 64-bit bit.

Booted (-smp 2, noinit; caught = a wanted line missing or a failure line):
- CPU_ON's entry and context swapped: caught (CPU 1 never awake);
- the page flush local (TLBIMVAA, not TLBIMVAAIS): caught by tlb_check ("CPU 1 still read the old frame");
- no flush at all in tlb_check (diagnostic): caught;
- no TLBIASID at the switch: caught (the ASID self-test panics);
- forget_tag a no-op (rollover, a tag given back): caught;
- TPIDRURW in place of TPIDRURO at the switch: caught ("ctls" killed: data abort, the user check panics). This was armv7-1's untested sixth mutant;
- PHYSICAL_OFFSET without the RAM base: caught (panic);
- a secondary CPU's TPIDRPRW from the wrong register: caught;
- software interrupts always to the boot CPU: caught;
- one KERNEL_STACK for all CPUs: caught;
- no GIC init on the secondary: caught;
- kernel_physical with the old window: caught (no boot);
- **survived:** no `low_half_off` on the secondary. This is nearly equivalent: the CPU's first switch (its idle thread's `activate`) loads the empty table, and nothing runs on it before that.

Boot mutants: 13 of 14 caught (one was the diagnostic). With the host mutants, 25 of 26.

## What is still missing

- **High memory (k175-8):** RAM above 1.25 GiB from the base is left out, as the cap line says. `Windows::above_low_memory` is the hook.
- **ACTLR.SMP** is not set by the kernel. QEMU does not need it. Real Cortex-A15/A7 firmware usually sets it, but the kernel should check.
- **The debugger's ARM parts:** single step, watchpoints, `regs` for ARMv7, stepee's `_start`, and caught.rs/stop.rs's ARM entries.
- **Devices:** PCI interrupts (only virtio-mmio is wired), ramfb, MSI (GICv2m).
- **Strict floating-point exceptions:** clang has none for 32-bit Arm. libc's C half is built without them (LIBC_ARMV7_FLAGS), so fenv's flags may be raised where the source asks that they are not.
- **C programs run:** only ctls runs in a boot. The other 29 link, but they are not in the disk image's ARM set yet. That is the next step for `check-armv7` and the shell's C tools.

## Testing note

- **Booted** (by me, under the shared boot slots): `kernel/kernel64/scripts/armv7-test.sh` on the final kernel passed every boot (checks, checks-smp2, disk, disk-smp4, init). The tester's boot: `make armv7-test`, and `make run-armv7` with QEMU's `-smp 2` or `-smp 4`. Expected: the lines above. A hang after "[smp] CPU 1 awake" means the hand-shake or release failed. "[smp] TLB: FAILED" means the flush did not reach the other CPU.
- **Builds:** `make kernel-armv7` builds cprogs-armv7 first. On a fresh tree that is libc's Rust half for ARMv7 plus 306 C files, about two minutes. stepee's linker note "cannot find entry symbol _start" is expected.
- **For the other kernels** the change is meant to be behaviour-neutral. What changed in shared code:
  - memory/windows.rs: `ram_base` is 0 for W64 and W32, so their offsets are unchanged. An assert in mm.rs keeps PHYSICAL_OFFSET == DIRECT_MAP on 64-bit;
  - mm.rs and process.rs: PHYSICAL_OFFSET in place of DIRECT_MAP;
  - psci.rs: two constants;
  - tlb.rs: a comment;
  - programs.rs: ARM arms;
  - libc: new branches gated on ARM or on the 53-bit long double, and the layout checks split by CPU (i686's values unchanged).
  `make i686-test` (checks, init), `make quickboot64-test` ("reached the shell in 2.676 s") and `make aarch64-test` ("all passed") passed on this tree, run one after another.
- **Host tests:** 860 passed, 3 ignored.
- **Disk:** the boot copies (build/armv7-pN) and the stale libc build (libc/target/armv7-cc) are deleted.
