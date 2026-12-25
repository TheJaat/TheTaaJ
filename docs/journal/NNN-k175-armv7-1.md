# k175-armv7-1 (M9, K175): the ARMv7-A port - LPAE with the 2/2 split, the vector table, the GICv2 and the generic timer, programs by `svc`, the virtio disk, init and the shell on the PL011

*Journal entry · TheJat-WSL, 2026-12-25. On k166-1 (3bc2ab6cb). The design's second 32-bit CPU after i686 (entry NNN-k175-design-1: i686, ARMv7, RV32). TheKernel `k175-armv7-1`, from 7e4c13b: ce48f3f4 (the library half), 5cd8514c (the kernel to its checks), 80edb8c6 (programs, the disk, init). Booted on qemu-system-arm 10.2.1, `-M virt,highmem=off -cpu cortex-a15 -m 1G`.*

## Why

K175's order is i686, ARMv7, RV32; i686 runs programs and the shell since k175-5b-2. This step starts the ARMv7-A port and takes it as far as it soundly goes: from the first instruction to init and the shell, on QEMU's `virt` with a Cortex-A15.

The user's decisions for ARMv7 stand: LPAE only (no short descriptors), the 2 GiB / 2 GiB split, E7 (the old C++ 32-bit kernel) kept and untouched. As in k175-5b, the rule was reuse: AArch64's PL011, PCI and watchdog code by path, the shared kernel's paths with `target_arch = "arm"` arms, RISC-V's boot as the model; nothing copied that could be shared.

## What was done

**The library half (kernel64, host-tested).**
- `paging::Format::ArmLpae`: LPAE's long descriptors. The tree has PAE's shape (a first level of 4, then 512 and 512, 2 MiB blocks at level 2). The entries are AArch64's descriptors (AttrIndx into MAIR0, AP, SH, AF, nG, PXN), with a 40-bit address.
  - Two roots, as AArch64's (`shares_kernel_root` false). With T0SZ = T1SZ = 1, TTBR0 translates the lower 2 GiB and TTBR1 the upper. A program's tree uses its root's entries 0 and 1. The kernel's tree uses entries 2 and 3 (`kernel_slots`), and TTBR1 holds its root + 16, where entry 2 is: the 16-byte alignment T1SZ 1 asks for.
  - One difference from AArch64: bit 54 is XN for everyone, not UXN. So the kernel's code has neither bit (below, Bugs).
- `elf.rs`: EM_ARM (40): ELF32, little-endian, R_ARM_RELATIVE (23). A program must be EABI 5 and not soft float.
- `kernel64::armv7`: the machine's numbers and the parts the host can check.
  - QEMU virt's RAM at 1 GiB; the image loaded at 0x4020_0000 and linked at 0xC020_0000.
  - The boot tables: one directory of 2 MiB blocks over the RAM's first 256 MiB, in the root at the RAM's own address and at the window, and an early device window at 0xFF80_0000.
  - TTBCR, MAIR0 and SCTLR's values.
  - The long-descriptor fault status: kind, level, which faults may be filled, which signal.
  - The system call's block and answer, a program's first registers and CPSR, a signal's context.

**The entry and the MMU (arch/arm/entry.rs, mmu.rs, linker-armv7.ld).**
- QEMU loads the ELF file at its physical addresses and starts it in supervisor mode with the MMU off. For an ELF file QEMU puts the device tree at the RAM's start and r2 may hold anything, so `kernel_main` uses r2 only if the tree's magic is there.
- `_start` zeroes .bss through physical addresses, writes the boot tables, sets MAIR0, TTBCR (EAE, TTBR0 over all 4 GiB) and TTBR0, forgets the TLB, the instruction cache and the branch predictor, turns the MMU and the caches on, jumps to the link address, takes the boot stack, points VBAR at the vector table and calls `kernel_main`.
- mm.rs builds the kernel's tree from what the boot tables reach. `install_kernel_tables` loads TTBR1 first (unused while T1SZ is 0), then splits the space (TTBCR 0xB501_3501), then gives TTBR0 an empty table: the identity is gone.
- A program's tree goes in TTBR0 at a switch (`activate_space`); the kernel's own threads get the empty table. No ASIDs yet: a switch forgets the TLB (TLBIALLIS). Kernel pages are global.
- `cpu_translate` asks the CPU (ATS1CPR or ATS1CPW and the 64-bit PAR). The MMU's self-test compares paging.rs's reading of each kind of mapping with it, as on RISC-V and LoongArch.
- Only the RAM below low memory is used: the direct map starts at physical 0 (the shared windows' rule), and on `virt` the RAM starts at 1 GiB. Of 1 GiB, 256 MiB is used; mm.rs says the rest is left out.

**Exceptions (arch/arm/vectors.rs).**
- Eight vectors. Each entry comes to supervisor mode at once and builds one frame on the supervisor stack, Linux's way:
  - lr adjusted for the kind (data abort 8, prefetch abort and IRQ 4);
  - `srsdb sp!, #0x13`, then `cps #0x13`;
  - the program's sp and lr with `stm ^`;
  - r0-r12 and lr_svc.
  The IRQ, abort and undefined modes' stacks are never used.
- The way out is the same for every kind: r0-r12 and lr_svc, the user sp and lr (`ldm ^`), then `rfeia`, which loads pc and CPSR at once.
- A program's trap finds sp_svc at the top of its thread's kernel stack: a program is entered by the same way out, from a frame at that top (`enter_user`). So nothing needs to say where the kernel stack is.
- From a program:
  - `svc`: the number in r7, the six u64 arguments in a block at r0, the answer in r1:r0 (k175-1's convention);
  - data aborts: a translation or permission fault goes to `process::fault_in`;
  - a `bkpt` (a prefetch abort with a debug event) goes to the debugger;
  - anything else becomes the fault's signal, or the process is reported and killed.
- In the kernel: the breakpoint check (`udf #0xFE`, all 13 registers round-tripped); any other fault is reported with the fault status, the address, the stack's guard if hit, the registers and a backtrace.

**Interrupts and the timer (gic.rs, timer.rs, controller.rs).**
- The GICv2 from the tree, set up as AArch64's: everything off, one priority, devices' interrupts to this CPU. A device's line is off once taken, and turned on again when its driver waits.
- The generic timer's virtual counter and compare (CNTVCT, CNTV_CVAL, CNTV_CTL through cp15), PPI 27, with the shared tick arithmetic. devicetree.rs now also reads the timer as `arm,armv7-timer`.
- PSCI (32-bit calls, by `hvc` or `smc` as the tree says) switches the machine off. init gets a power handle (power.rs).

**Threads and the FP state (context.rs).**
- The switch saves r4-r12 and lr. A program's VFP registers (d0-d31 where MVFR0 says 32, and FPSCR) go in the switch's frame unless `arch::SKIP_SAVE` or `SKIP_LOAD` (kernel threads).
- The VFP is on for good (CPACR cp10/cp11, FPEXC.EN); the kernel is soft float.
- The thread pointer is TPIDRURO, loaded at each switch to a program's thread (k166-1's contract for libc).
- selftest/fpu.rs has ARMv7's load and store: 16 q-pairs and FPSCR's rounding mode and flags.

**The programs (TheTaaJ).**
- `make user-armv7` builds every program but kbd, port and gs for Rust's armv7a-none-eabihf (hard float, VFPv3), core and alloc from rust-src. Crypto's audited C is compiled by the system's clang: the host LLVM 23 is built without Arm.
- user/src/lib.rs: `syscall6` for ARM (svc #0, r7, the block at r0, r1:r0 back).
- cli.rs: `cpsid i` is a no-op in user mode on ARM, so the program checks the I bit and then writes SCTLR, an undefined instruction.
- peek.rs: the kernel's code is at 0xC020_0000 on ARMv7.
- debug.rs: ARM's `bkpt` and register names.
- libc: an ARM `_start` (the third argument on the stack, fp and lr zero); no C program is built for ARMv7 yet.
- The kernel embeds the programs; `USER_CHECK` for ARM is hello 42; peek, cli and memro killed; spin and heapcheck 0.

**The make targets.** `kernel-armv7`, `run-armv7` and `armv7-test` (scripts/armv7-test.sh: a checks boot, a disk boot, an init boot).

## Bugs

- **The kernel's code was not executable** (paging.rs, this step's own code, found at the first boot): ArmLpae wrote AArch64's kernel code bits, UXN (bit 54). On ARMv7 bit 54 is XN for every level, so the first instruction after the switch to the kernel's tables faulted, and so did the vector. The boot hung silently after "the kernel's reserve". Fixed: on ArmLpae the kernel's code has neither XN nor PXN. The host test that had written the wrong bits down now says the manual's, and checks that AArch64's are unchanged.
- **New threads started with sp 0** (vectors.rs, this step's own code, found at the first init boot): logd, packages, settingsd and init were killed with "translation fault, writing 0xfffffff8", sp 0 and lr 0, at their thread trampoline. `enter_user` wrote the program's first frame into the top 80 bytes of the kernel stack field by field. A thread's first frames are shallow, so the arguments passed on the stack were in those 80 bytes, and the compiler read `stack` after it had written over it (objdump showed the loads and stores interleaved). Main threads start deeper, so the user check never met it. Whether it struck depended on the build's code, and one boot reached the shell. Fixed: the frame is made in a local, and `enter_frame` copies it to the top, backwards, in assembly, after it is whole.
- `clobber_abi("C")` on the PSCI call cannot be used on a soft-float target (it names the VFP registers: "could not allocate output register for constraint '{s0}'"). The call names r0-r3 and r12 instead; SMCCC's 32-bit calls give back r4-r14.

## Tests

**kernel64's library** (853 pass, 3 ignored):
- paging: the shapes list with ArmLpae; `lpae_is_paes_shape_with_a_root_register_for_each_half`, `lpae_entries_are_aarch64s_descriptors` (with the manual's bits for kernel data, kernel code, a program's code, a device and a block), `lpae_table_entries_restrict_nothing`, `lpae_addresses_are_40_bits`, `lpae_programs_and_the_kernel_have_roots_of_their_own`, `lpae_addresses_end_at_4_gib`, `lpae_flags_read_back_as_they_were_asked_for`;
- elf: `an_arm_program_parses_with_arms_numbers`, and EM_ARM refused by the other kernels;
- armv7: 10 (the boot tables, the registers' values, the fault status, the argument block and answer, the entry registers and CPSR, the signal context);
- devicetree: `qemus_armv7_machine_is_read`, from QEMU's own ARMv7 tree (testdata/qemu-virt-armv7.dtb, dumped and compacted with dtc).

**Hand mutants of the library** (each alone, the named tests, the file restored; scratch script): 22 tried, 22 caught.
- paging.rs, 9: the 40-bit mask; shares_kernel_root; kernel_slots; the 4 GiB limit; the mask's width; a table entry without TABLE; 31 VA bits; the kernel's code with XN; the kernel's code with PXN.
- armv7.rs, 10: the RAM block without AF; the device block's AttrIndx; the window's root slot; TTBCR's T1SZ; AccessFlag and Permission swapped; AccessFlag fillable; the entry words' halves swapped; the CPSR's flags mask; sp from slot 13; one RAM block too many.
- elf.rs, 2: the relative type 8; soft float accepted.
- devicetree.rs, 1: armv7-timer not read.

**Boot mutants** (each alone in the kernel, a noinit boot, the file restored; scratch script): 5 tried, 5 caught.
- The switch not saving d0-d15: the fpu check panicked (selftest/fpu.rs).
- A data abort returning 4 bytes on, past the instruction: the user check's exit codes wrong (heapcheck -2), then a panic.
- TTBR0 keeping the boot tables' identity: mmu.rs's own check that the low half is empty panicked.
- The timer's interrupt masked (CNTV_CTL.IMASK): no tick; the boot stopped after the clock line.
- The answer's high word not given back: memro and hello said FAILED.
The TPIDRURO write was not tried: no program checks the thread pointer on ARMv7 yet (below).

**Boots** (every one under the machine's shared boot lock):
- `scripts/armv7-test.sh`: checks, disk and init all passed ("armv7-test: every boot passed"). The key lines:
```
32-bit kernel on ARMv7-A, kernel_main at 0xc027e270
[cpu] resumed after the breakpoint - exceptions round-trip
[cpu] MIDR 0x414fc0f0 (implementer 0x41, part 0xc0f), started in supervisor mode
[memory] page tables of 3 levels (ArmLpae), pages of 4 KiB
[paging] the kernel's own tables, read by paging.rs and by the CPU (ATS1CPR): 11 lookups, all the same
[paging] the low half is empty (TTBR0 an empty table): address 0 and 0x4025da08, where this code really is, translate to nothing
[irq] GICv2: 288 interrupt numbers, the devices' all off
[timer] generic timer (virtual): counts at 62500000 Hz, interrupt 27, 100 ticks a second
[selftest] fpu: new threads start with the reset FP state; two threads on one CPU kept their 16 vector registers and rounding modes across 8 and 8 switches
[selftest] user: hello exited 42, spin and heapcheck exited 0, peek, cli and memro were killed; 12 processes, nothing leaked
[selftest] ipc: echo service and client - rights, transfer, backpressure, crash isolation; 0 channels left
[selftest] files: fs and fscheck, twice - every check passed, 0 channels and no frames left
[selftest] kill: spinning, yielding, sleeping, waiting and not yet started - each stopped within 3 ticks; nothing leaked
[selftest] disk: blk and blkcheck, twice on one device - every check passed; 368 interrupts passed to the driver; nothing leaked
[kernel] serial port at 0x9000000, interrupt 33 (level): handed to init, for a driver
[serial] serial port ready: keys in, text out (driver in user mode, process 58)
taaj:/> [shell] ready - type a command (try help)
armv7 says hello
```
- The programs' faults, each named by the long-descriptor status: peek "permission fault, reading" at 0xc0200000; cli "undefined instruction"; memro "permission fault, writing"; a deliberate crash in the ipc check "translation fault, reading" at 0.

## What is still missing

- **High memory:** only the RAM's first 256 MiB is used (the direct map starts at physical 0; `virt`'s RAM starts at 1 GiB). A RAM base in `memory::windows`, or k175-8's high memory, would give the rest.
- **The other CPUs:** PSCI CPU_ON and a secondary entry; `-smp 2` boots with the second CPU off.
- **ASIDs:** every switch forgets the TLB.
- **C programs for ARMv7:** libc has its `_start`, but libc's C half is not built for ARMv7 (no `check-armv7`), so there is no ctls in the user check and TPIDRURO is not checked by a program.
- **The debugger's per-CPU parts:** single step (STEP answers nothing useful on ARMv7: `set_step` does nothing), watchpoints, `regs` for ARMv7, stepee's `_start`. The caught-signal and SIGTERM entries (caught.rs, stop.rs) have no ARM assembly yet, so those programs fall back as on the other CPUs without them.
- **Devices:** virtio-mmio only (PCI is scanned by AArch64's code but its interrupts are not wired); no screen (ramfb), no message interrupts (v2m), no PL031 setting tested.
- compiler_builtins' build-script output for armv7a-none-eabihf is not pinned in user/.cargo/config.toml as the other CPUs' are (reproducibility; buildrs-1).

## Testing note

- **Booted** (by me, under the shared boot lock): `kernel/kernel64/scripts/armv7-test.sh` on the built kernel; checks, disk and init passed. The tester's boot: `make run-armv7` gives the shell on the terminal (QEMU's serial line); `make armv7-test` is the check. Expected: the lines above. A panic shows as "*** KERNEL PANIC"; a hang after "[memory] the kernel's reserve" means the switch to the kernel's tables failed.
- **Builds:** `make kernel-armv7` (no warning from kernel64; stepee's linker note "cannot find entry symbol _start" is expected, as on i686). `make kernel-aarch64`, `make check-i686` and `make quickboot64-test` passed on this tree.
- **For the other kernels** the change is meant to be behaviour-neutral. What changed in shared code:
  - paging.rs's leaf entries: only for ArmLpae; AArch64's bits are checked unchanged by the host test;
  - devicetree.rs also reads `arm,armv7-timer`;
  - the rest is `target_arch = "arm"` added to existing cfg lists (device.rs, tlb.rs, threads.rs, hwcap.rs, efi.rs, machine.rs, power.rs, ipc.rs, selftest, memory/addr.rs, main.rs, Cargo.toml).
  User programs: cli.rs and peek.rs change only for ARM; debug.rs gains ARM's constants; user/src/lib.rs gains ARM's `syscall6`; libc gains ARM's `_start`.
- **Host tests** (under the 3 GiB memory cap): `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` passes: 853, 3 ignored.
