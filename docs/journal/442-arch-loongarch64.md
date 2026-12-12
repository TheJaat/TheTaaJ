# LoongArch64, the first step: exceptions, the TLB refill, the timer, threads (arch-loongarch64)

*Journal entry #442 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-11. On top of `rv-iommu-1` (the RISC-V stack). Development only: built and host-tested, not booted.*

## Why

K170 (docs/items/era-28.md): the fourth CPU. The coordinator's yes, with its conditions: out of the default build and `test64` (opt-in targets only, as RISC-V's were); the port contract followed (new code behind the arch traits, no new cfg's scattered in shared code); the unchecked assumptions written as a list, for the night boot to check one by one; QEMU's source lines cited.

Searched first: no branch on origin had LoongArch work (`git log --all -S loongarch`, `--grep LoongArch`); K170 had no earlier start. The template is RISC-V's port (`arch/riscv64/`, `boot_riscv64.rs`, `linker-riscv64.ld`), and `docs/port-contract.md`'s checklist.

The item says "booted by UEFI". This step boots the way QEMU boots a kernel itself (`-kernel`, no firmware): there is no LoongArch UEFI firmware on this machine, and the kernel is reached the same way RISC-V's is under OpenSBI. A UEFI boot (through the bootloader) is a later step.

## Merge order

This branch is on `rv-iommu-1`, the top of the RISC-V stack: it widens that stack's RISC-V cases rather than adding its own, and uses its `paging.rs`, `programs.rs` and `tlb.rs`. Merge it after the whole stack (`rv-iommu-1`'s journal gives that order), last.

## What was done

**`kernel64::loongarch64`** (new, the lib, host-tested, 8 tests): what can be known without the CPU.
- The CSR numbers, CRMD's and PRMD's bits, ESTAT's fields, the exception codes with their names and signals.
- The direct-map windows (`dmw`, `BOOT_WINDOW`), the TLB's bits (`TLB_BITS`), the pair a 2 MiB page fills (`big_pair`), the counter's rate from CPUCFG 4 and 5 (`counter_hz`), the timer's one-shot value (`timer_once`).
- `efi::device_tree`: the device tree's address, found in the UEFI system table QEMU makes, by its GUID.

**`paging::Format::LoongArch`**: the fourth page-table encoding.
- Four levels of 512, 48 bits.
- Entries are the TLB's own (TLBELO): V, D, PLV 3 for a program's, MAT (cached, uncached, strongly ordered), G, NX (bit 62).
- The kernel's own bits in the TLB's unused 7-11: BIG (bit 7, a 2 MiB page at level 2 - LoongArch has no hardware "huge" bit outside the walker's own) and OWNED.
- A table entry is its address with V.
- Two roots, as AArch64's (`shares_kernel_root` false).
- Tests: `loongarch_entries_are_what_its_tlb_takes` and `loongarch_flags_read_back_as_they_were_asked_for`; LoongArch is in the every-shape test too.

**`arch/loongarch64/`** (new), file by file as RISC-V's:
- `entry.rs`:
  - The first instructions: `.bss` zeroed, the boot tables (the image in 2 MiB pages where it was linked), paging on with the low half kept through DMW0, the jump high, `kernel_main(system table, CPU id, loaded at)`.
  - **The TLB refill**, written for paging.rs's tables. LoongArch's walker instructions (`lddir`, `ldpte`) read an empty entry as a table at address 0, so Linux points every empty entry at a table of empty ones. Here the refill walks with loads, and an empty entry at any level fills an invalid pair - the access then raises PIL, PIS or PIF, which traps.rs takes as a page fault.
- `mmu.rs`: what mm.rs asks.
  - The early device window; installing the kernel's tables (PGDH; DMW0 off; PGDL an empty table); `invtlb` for flushes.
  - `cpu_translate`, the refill's walk in Rust, for the self-test - there is no translate instruction.
  - RISC-V's self-test: read-only code and constants, the empty low half, a remapping seen after a flush.
- `traps.rs`:
  - The one exception entry (EENTRY): r1-r31 and ERA, PRMD, ESTAT, BADV saved, `ertn` back.
  - A stack that has run out, handled on a stack of its own.
  - The round-trip checks (`break 0`; interrupts).
  - The program half (SAVE1 the CPU's block, `syscall` with a7) is written and not run: no program exists for LoongArch yet.
- `context.rs`: the switch (ra, fp, s0-s8, sp) and its round-trip check. No FP state: the kernel is soft-float and the FPU stays off.
- `timer.rs`: the constant timer, one-shot, counting down from TCFG at the counter's rate, which the CPU gives (CPUCFG 4 and 5); cleared through TICLR. The ticking is RISC-V's and AArch64's.
- `controller.rs`: the `arch::irq` traits. No device interrupts yet (QEMU's EIOINTC and PCH-PIC are the next step): every line and message refused.
- `smp.rs`: one CPU; the others named and left asleep. Switching off is through QEMU's GED registers (`syscon-poweroff` in its tree).
- `spec.rs`; the 16550 driver and the PCI host code shared by path, as RISC-V does.

**`boot_loongarch64.rs`**: RISC-V's start, as far as this step goes. The tree (from the system table, or QEMU's own address if the table names none), the console, exceptions, memory, the self-tests, the timer, threads. Then the machine is switched off.

**The build**:
- `linker-loongarch64.ld`: RISC-V's, with every section given its physical address (`AT`), and the entry `_start`'s physical address. QEMU loads the ELF file itself; there is no flat image.
- `build.rs`, `.cargo/config.toml`: as RISC-V's.
- `make kernel-loongarch64` (adds the target to the pinned toolchain if it is missing) and `make loongarch64-test`, by name only.
- `kernel64/scripts/loongarch64-test.sh`: two boots (one CPU; two, the second left asleep) and the five fault kernels, as `riscv64-test`'s.

**The port contract**, outside `arch/`. Every place widens a case that was RISC-V's, rather than adding one:
- `main.rs`: the module, and the "not yet" lint allowance.
- `programs.rs`: every program empty, and an empty `USER_CHECK`. `any(aarch64, riscv64)` became `not(x86_64)`.
- `elf.rs`: `EM_LOONGARCH` (258) and `R_LARCH_RELATIVE` (3), for the loader's refusal of other CPUs' programs.
- `tlb.rs`, `power.rs`, `ipc.rs`, `symbols.rs`: RISC-V's case, now `any(riscv64, loongarch64)`. LoongArch's frame record is RISC-V's: 16 bytes below the frame pointer, as its prologues show.

One new cfg was needed: `selftest.rs` leaves out the FP-registers check on LoongArch. No thread has FP registers there yet, so there is nothing to check, and the check would fail on an empty `FpArea`. `docs/port-contract.md` gets a section 7 on what this port took.

## Bugs

None found by the host tests and builds. While writing, I fixed two of my own mistakes before they were built in:
- The signal names: `abi::signal::SIGSEGV` and the others, not `SEGV`.
- A big page's test expectation: "writable" kernel data is also NX.
- The exception and refill entries were aligned with a literal 4096. They now use `ENTRY_ALIGN`, which is EENTRY's and TLBRENTRY's architectural 4 KiB, not the page size.

Reading QEMU's source found two oddities in QEMU itself (hw/loongarch/boot.c, v10.2.0), noted in Risks:
- `init_systab` writes the boot memory map at the same address as the configuration-table array.
- The system table's revision is overwritten by its size (a comma for a semicolon).

## Risks: the assumptions the night boot checks, one by one

Nothing here has run. Each is what this code assumes and where it was read. QEMU 10.2.1 is the version installed here; its source was read at tag v10.2.0. The line the test looks for is given with each.

1. **How the CPU arrives.** It starts at QEMU's boot code at 0x1C000000 (`loongarch_cpu_reset_hold`: `env->pc = 0x1c000000`), with CRMD.DA set and PG clear (the same function). That code jumps to the ELF entry with a0, a1 and a2 loaded (hw/loongarch/boot.c, `loongarch_direct_kernel_boot`'s data slots, the BSP path of `aux_boot_code`). If the kernel is not reached at all, there will be no "Hello from TheTaaJ!".
2. **The entry registers.** a0 = 1 (`init_cmdline`: `info->a0 = 1`); a1 = the command line, at 0; a2 = the system table, at 0x200 (`init_systab`: `info->a2 = p - start`, after COMMAND_LINE_SIZE). Only a2 is used. Check: `[tree] device tree at 0x100000:`, and no "found at QEMU's address instead".
3. **The load address.** `load_kernel_info` calls `load_elf(..., cpu_loongarch_virt_to_phys, ...)`, and that function keeps an address's low TARGET_PHYS_ADDR_SPACE_BITS (48). The segments are therefore assumed loaded at p_paddr (0x200000 on), and the entry, `_start_physical` (0x200000), is translated the same way (`kernel_entry = cpu_loongarch_virt_to_phys(NULL, kernel_entry)`). Not verified: whether `load_elf64` (include/hw/elf_ops.h.inc) takes p_paddr or p_vaddr - the file could not be read. If it took p_vaddr, masked to 48 bits, the image would land at 0xFFFF_8020_0000, beyond memory, and nothing would print. The kernel's image must also start on a 2 MiB boundary (entry.rs halts if not). Check: `[cpu] paging on, ... loaded at 0x200000`.
4. **Nothing of QEMU's overlaps the image.** The boot_info blob is [0, 1 MiB) (`rom_add_blob_fixed_as("boot_info", bp, 1 * MiB, 0, ...)`). The tree is at FDT_BASE, 0x100000 (include/hw/loongarch/virt.h), and QEMU's dumped tree says 1 MiB long - it ends exactly where the image starts. All of [0, 2 MiB) is kept out of the allocator (boot_loongarch64.rs).
5. **The system table's layout** (include/hw/loongarch/boot.h): the signature at 0, nr_tables at 104, tables at 112, 24-byte entries (GUID, pointer). The device tree's GUID is b1b621d5-f19c-41a5-830b-d9152c69aae0, its pointer the absolute FDT_BASE (`init_efi_fdt_table`). QEMU writes its boot memory map over the tables array (`init_efi_boot_memmap` is given the same `p`); the tree's entry, written last, is assumed to survive. If it does not, the kernel reads the tree at FDT_BASE instead and says so, and the test fails on that line.
6. **The direct-map window.** DMW0 = 0x11 (segment 0, PLV0, MAT cached) makes every low address its physical address once paging is on. Every DMW is cleared at reset except its PLV bits (`loongarch_cpu_reset_hold`); the entry writes DMW0 and clears DMW1. The fetch right after CRMD.PG is set must go through DMW0. If not, nothing after "Hello" can print - or not even that, since the console is mapped after paging is on.
7. **The TLB refill.**
   - TLBRENTRY is a physical address, and the refill runs in DA mode.
   - PGD (CSR 0x1B) gives PGDL or PGDH by TLBRBADV's bit 47.
   - `tlbfill` takes TLBREHI with PS = 12 and STLBPS = 12.
   - An invalid pair raises PIL, PIS or PIF through EENTRY, not another refill.
   - Check: `[paging] the low half is empty`, the remapping line, and `fault-page`'s "page fault (load) in the kernel at".
8. **VALEN and PALEN are 48.** CPUCFG1 PALEN 0x2f and VALEN 0x2f, under TCG (`loongarch_la464_initfn`; under KVM, PALEN would be 47). Check: `48 physical and 48 virtual address bits`.
9. **The counter's rate.** CPUCFG4 = 100,000,000 and CPUCFG5 CC_MUL = CC_DIV = 1 (`loongarch_la464_initfn`). Not read: whether QEMU's constant timer counts at the same rate (its callback is in a file not read). Check: `counts at 100000000 Hz`, and `[selftest] timer: 10 interrupts in` near the expected milliseconds.
10. **The timer interrupt.** ESTAT.IS bit 11, let in by ECFG.LIE bit 11, cleared by writing TICLR bit 0, and `idle` ends for it even with CRMD.IE clear. Check: `[selftest] interrupts masked for 35 ms: no tick arrived`, and the threads' sleep.
11. **The console.** The tree's 16550 at 0x1FE001E0 (VIRT_UART_BASE, include/hw/loongarch/virt.h), with registers one byte apart: `serial_mm_init(..., base, 0, ...)`, and the dumped tree has no reg-shift. It is written without being set up, trusting QEMU's reset state. Check: `[tree] serial      16550 at 0x1fe001e0, named as the console`.
12. **Switching off.** A byte 0x34 to the GED register at 0x100E001C, as the dumped tree's `/poweroff` (`syscon-poweroff` on the `syscon` there, value 0x34, offset 0) says. The address is QEMU's number, not read from the tree. If QEMU does not end, the test says "QEMU did not end by itself".
13. **The exception entry's own assumptions.**
    - ERA points at `break` itself, so the handler adds 4.
    - `ertn` restores PRMD's PPLV and PIE into CRMD.
    - SAVE0 and SAVE1 are free for the kernel.
    - Check: `[cpu] resumed after the breakpoint - exceptions round-trip`, and the interrupt round-trip line.
14. **The faults' codes.**
    - A store to a read-only page raises PME (code 4).
    - A fetch from an NX page raises PNX (6).
    - The fault kernels' lines say which arrived.

Beyond the boot:
- **Interrupts from devices:** none; virtio and PCI drivers would poll or give up.
- **One CPU only.**
- **No programs:** the user half of traps.rs has not run.
- **The FPU is never turned on.**

## Testing note

- **Host tests:** all 402 of the kernel's pass (392 before; 8 in `kernel64::loongarch64`, 2 in `paging`).
- **Builds:**
  - `make kernel64 kernel-aarch64 kernel-riscv64`: unchanged, no new warnings.
  - `make kernel-loongarch64`, and the five fault kernels (`--features fault-page` etc.): no warnings.
  - `make unsafe-check`.
- **Read from the build, not run:**
  - The ELF's entry is 0x200000.
  - Its segments' physical addresses are 0x200000 on.
  - `_start` is its first instruction, and assembles as written (checked with `llvm-objdump`).
- **For the night (opt-in, not `test64`):**
  - `make loongarch64-test`, with Risks 1-14 checked against its log, `build/loongarch64/plain.log`.
  - `riscv64-test`, since the RISC-V cases in `tlb.rs`, `power.rs`, `ipc.rs` and `symbols.rs` were widened (unchanged for RISC-V).
