# k171-kernel-1 (M9, K171): the PowerPC64 little-endian kernel - it boots under pseries, keeps its own radix tree, takes interrupts, runs threads and the first programs

*Journal entry · TheJat-WSL, 2026-12-25. On k173-4 (f0e12c138), which holds k166-1 (and k171-1's programs in it), k172-2, k172-loader-1, k175-5b-2 and k173-3. TheKernel: `k171-kernel-1` on k173-4's 3b96f44.*

## What was there before (step 0)

- **The K171 row** (docs/items/era-28.md): k171-1 built PowerPC64 LE's programs (195 of 197, without `debug` and `stepee`), not run. The kernel was not started.
- **k171-1 is unmerged:** it is inside k166-1, which is inside k173-4. k172-2, k172-3, k173-3 and k173-4 are unmerged too. So this branch starts from k173-4 rather than main: it already holds the toolchain, the programs, libc's PowerPC64 setjmp/fenv/thread pointer, the s390x and MIPS64/SPARC64 kernels, and the per-CPU shapes they added to paging.rs and `memory::windows`. Nothing was merged by hand.
- **No earlier K171 kernel branch exists** in either repository, and no journal names one. The port follows the other new ports' pattern: a host-tested `paging::Format`, `arch/powerpc64/` and `boot_powerpc64.rs`, a target JSON and a linker script, `scripts/ppc64le-test.sh`, and the Makefile's `kernel-ppc64le` and `ppc64le-test`.
- **QEMU:** no `qemu-system-ppc64` was installed. Debian's `qemu-system-ppc` 10.2.1 was unpacked with `apt-get download` and `dpkg -x` into `~/opt/qemu-ppc` (no root). Its `-L` finds SLOF in /usr/share/qemu.

## Why

M9 wants every architecture at the shell. PowerPC64 is the Tier 2 port with its own firmware (Open Firmware, then a hypervisor), its own MMU shapes (hashed or radix), and big-endian structures inside a little-endian machine. This entry is its kernel as far as programs: the same point k172-2 reached for s390x.

## Why radix, not the hashed page table

POWER9 offers both. The kernel uses radix:

- **It is the same kind of MMU as every other port's.** A radix tree is walked by the hardware from a root, as x86-64's, AArch64's and RISC-V's are. `PageTables` already knows how to build trees, per level. The hashed table (HPT) is a global hash of PTE groups, filled on a miss by software, with segments (SLB) on top: a second memory model for one CPU.
- **Linux uses radix by default on POWER9** under pseries (`disable_radix` is the opt-out). QEMU's spapr supports it under TCG, once the guest asks for it through `ibm,client-architecture-support` (CAS, option vector 5 byte 24 bit 0x40, plus GTSE in byte 26).
- **POWER10 and later** keep radix as the main path.
- **Cost:** POWER8 and older have no radix. They would need the HPT. Not in this step.

## What changed

### TheKernel (`k171-kernel-1`)

- **`ppc64.rs` (library, host-tested): the architecture's numbers.**
  - MSR bits and the kernel's and a program's MSR (`KERNEL` = SF|ME|IR|DR|RI|LE, `USER` adds PR and EE); the bits a signal handler may not change.
  - The interrupt vectors, their names, which are page faults, which are a program's first use of FP/VMX/VSX, and the signal each sends. The program interrupt's reasons (trap, privileged, illegal, FP enabled).
  - Radix: the process-table entry (RTS split in two fields), a level's index (the root takes 13 bits, the others 9), the PTE and PDE bits (`leaf::*`), which addresses are translatable (quadrants 0 and 3).
  - `tlbie` and `tlbiel` encoded as words (the assembler at this target level takes neither with all five operands).
  - hcall numbers; the console's 16-byte chunks as two big-endian words (`term_words`).
  - The CAS option vectors (ISA 3.00, radix, GTSE, XICS), the decrementer's clamp to its 31 bits, OF's big-endian cells, RTAS's `power-off` argument block.
- **paging.rs: `Format::Radix`.** Four levels for a 52-bit address: a 64 KiB root (8192 entries) and 512-entry tables below.
  - Entries are big-endian in memory, as the ISA says, whatever the CPU's mode: every read and write goes through `to_be`/`from_be`.
  - A leaf: VALID|LEAF|R plus READ; RW and C if writable; EXEC unless no-execute; PRIVILEGED unless a user page. R and C are set ahead, so the CPU never needs to set them, since QEMU's radix model raises a fault instead.
  - Cache attributes: NO_CACHE becomes the device (guarded) kind; WRITE_THROUGH alone becomes tolerant.
  - Like AArch64's and s390x's, a program's tree does not share the kernel's root. The kernel lives in quadrant 3 (process table entry 0), programs in quadrant 0 (the entry named by PIDR).
- **`memory::windows::WPPC64`:** the direct map, the heap, the stacks and the MMIO window all inside quadrant 3 at 0xC000_0000_0000_0000.
- **`elf.rs`:** `EM_PPC64` (little-endian, `R_PPC64_RELATIVE` = 22), and ELFv2 required by `e_flags`. The test data is a real `hello` (`testdata/hello-ppc64le`, stripped), placed and relocated.
- **The port, `arch/powerpc64/`:**
  - `entry.rs`:
    - `_start` starts with the FIXUP_ENDIAN sequence (it runs whichever byte order SLOF left), moves to the linked address 0xC000... by `rfid` (real mode ignores the top four bits), zeroes .bss, and sets r2 (the TOC) and the boot stack.
    - `of_call` and `rtas_call`: the firmware's calls, made big-endian with 32-bit addressing (`of_call`) and in real mode (`rtas_call`), as Linux does, and back.
    - The vector block: one 4 KiB page of stubs (each saves r12 and r13, names its vector and jumps to the common part) copied to physical 0 and to 0xC000_0000_0000_4000. The hypervisor's AIL=3 sends interrupts taken with the MMU on to the second copy.
  - `firmware.rs`: what the kernel asks Open Firmware before quiescing it:
    - the console's vty unit address (`stdout` → `reg`);
    - `bootargs`; the memory nodes (with the root's cell sizes);
    - `/cpus` (the timebase frequency, the interrupt server numbers);
    - CAS, through `call-method` on the root; RTAS, instantiated into a 16 KiB buffer in .bss, with its `power-off` and `system-reboot` tokens.
  - `hv.rs`: `sc 1` with r3-r9. The console writes through H_PUT_TERM_CHAR (16 bytes a call, retried on H_BUSY).
  - `traps.rs`:
    - Each CPU has a save area (SPRG0) that the vector stub uses, and the kernel stack a user trap switches to.
    - The full frame saves the 32 registers, LR, CTR, CR, XER, SRR0/1, DAR and DSISR. The way back is `rfid`.
    - Dispatch: the decrementer; external interrupts through H_XIRR; system calls (`sc`: the number in r0, the arguments in r3-r8, the answer in r3; THREAD_POINTER sets the program's r13); page faults (DAR and DSISR, or SRR0 for a fetch) to the shared `fault_in`; the signal or kill otherwise.
  - `mmu.rs`:
    - The process table (4 KiB, 512 entries) is registered with H_REGISTER_PROC_TBL (radix, GTSE).
    - Entry 0 is the kernel's tree. Entry 1 is rewritten at each address-space switch, or points at an empty root when no program runs. PIDR stays 1.
    - TLB invalidation is `tlbie` per PID (RIC=2) or per page (4 KiB and 2 MiB), with ptesync/eieio/tlbsync/ptesync.
    - The self-test compares paging.rs's reading of the tree with an independent software walk, checks the protections, checks that quadrant 0 is empty, and remaps one page and reads it back through the CPU.
  - `timer.rs`: the timebase (512 MHz on pseries, from `/cpus`) and the decrementer, re-armed every tick, 100 a second.
  - `controller.rs`: XICS through the hypervisor (H_CPPR, H_XIRR, H_EOI, H_IPI). There are no device lines yet. The self-test sends an IPI to itself while masked and sees it arrive once.
  - `context.rs`:
    - The switch saves r14-r31, r2, CR and LR.
    - **The FP, VMX and VSX registers are lazy:** the kernel runs with all three units off (its target has no FP). A program's first use traps (vectors 0x800, 0xF20, 0xF40); the kernel then zeroes the 64 VSRs, FPSCR and VSCR, and keeps them from then on, with LoongArch's `fp::Kept` bookkeeping.
  - `smp.rs`: one CPU. Others stay in SLOF's hold and are named. Power-off and reboot go through RTAS.
  - `spec.rs`, `energy.rs`, `thermal.rs`: the "nothing here yet" answers, as s390x's.
- **Shared files:** powerpc64 arms beside s390x's in `efi.rs`, `hwcap.rs` (AT_HWCAP: 64-bit, AltiVec, FPU, MMU, true LE, ISA 2.06, VSX; AT_HWCAP2: ISA 2.07 and 3.00), `ipc.rs`, `machine.rs` ("ppc64le"), `power.rs`, `tlb.rs`, `threads.rs`, `memory/addr.rs`, `mm.rs`, `selftest.rs` (the null-page check walks the empty quadrant 0), `programs.rs` (user-ppc64le's programs embedded; `USER_CHECK` as s390x's).
  - **signals.rs:** a signal frame on PowerPC64 starts 288 bytes below the interrupted stack pointer, past the ELFv2 red zone (the user target does not turn the red zone off). This is one cfg'd line.
- **`linker-powerpc64le.ld`:** linked at 0xC000_0000_0040_0000, loaded at 4 MiB. `.data.rel.ro` sits with `.rodata` (see Bugs).
- **The target JSON** `powerpc64le-unknown-none-softfloat.json`: ELFv2, the generic `ppc64le` CPU, hard-float ABI with the kernel itself free of FP. LLVM's `pwr9` model emitted fp16 conversions, which call into FP.
- **`scripts/ppc64le-test.sh`:** three boots: plain (512 MiB), smp2 (the second CPU is named and left in the firmware's hold), and big (1 GiB and a command line). Each boot's lines are checked in order; a panic, a kernel fault or a failed power-off fails it.
- **`boot_powerpc64.rs`:** the firmware, the console, the CPU, memory, the self-tests, interrupts, the timer, threads, wake-ups and memory pressure, then `user`, `ipc`, `files` and `kill`, then power off through RTAS.

### TheTaaJ

- **`Makefile`:** `make kernel-ppc64le` (build-std with `RUSTC_BOOTSTRAP=1`, after `user-ppc64le`, then fill-symbols) and `make ppc64le-test`. `QEMU_PPC64` names the QEMU binary; the default is the one on PATH, or `~/opt/qemu-ppc`.
- **`user/src/bin/cli.rs`:** a PowerPC64 case. `mtmsrd` in the problem state is a privileged instruction. Without it, `cli` did nothing and exited 0.
- **`user/src/bin/peek.rs`:** the kernel's code address on PowerPC64. **`hello.rs`:** "problem state", PowerPC's word for user mode.
- **`docs/items/era-28.md`:** the K171 row.

## Bugs

- **The constants were writable** (found by the first boot):
  - What failed: mmu.rs's self-test panicked with "the kernel's constants are writable".
  - Cause: LLVM's PowerPC back end puts some constants (a `static` of plain integers among them) in `.data.rel.ro`. The linker script put `.data.rel.ro` with `.data`, which is mapped writable.
  - Fix: `.data.rel.ro` goes in the read-only segment with `.rodata`. The kernel is linked static, with nothing relocated at run time, so nothing there is ever written.
  - Proof: `[paging] code runs and is read-only, constants read-only, variables and the heap writable, neither runs`.
- **`cli` exited 0** (found by the second boot):
  - What failed: the user check said `cli` exited 0 instead of being killed.
  - Cause: cli.rs had no PowerPC64 case, so it disabled nothing.
  - Fix: `mtmsrd` with r0 = 0. In the problem state that is a privileged-instruction program interrupt.
  - Proof: `[process] 3 "cli" killed: privileged instruction`.
- **A kernel instruction-segment fault would have reported the wrong address** (found reading the trap code after the boots; no boot hit it):
  - Cause: the frame's fault address took DAR for everything but the two instruction-fetch vectors, so a program or alignment interrupt named a stale DAR.
  - Fix: DAR only for data storage, data segment and alignment; SRR0 for the rest.
  - Proof: the `peek` and `memro` kills still name their data address; `cli` names its instruction.
- **Found while porting, not in the shipped code:**
  - `li` takes a 16-bit signed immediate. MSR's LE|EE (0x8001) does not fit, which a const assertion caught at build time: `li` + `ori`.
  - The mutant script restored each file with its old mtime (`shutil.copy2`), so cargo kept the last mutant's test binary. One host test run failed on that stale binary. The script now restores with a fresh mtime, and the full run was repeated.

## Tests

- **Kernel host tests:** `cargo test --lib --target x86_64-unknown-linux-gnu`: 897 passed, 3 ignored.
  - New paging tests: `the_radix_shape`, `a_radix_tree_is_what_the_cpu_walks` (`radix_walk` is a translation written separately from paging.rs, from the ISA's rules: the process-table entry's RTS, each level's NLS, permissions checked before R and C, as QEMU's `ppc_radix64_check_prot` does), `radix_entries_keep_what_the_kernel_asked`, `a_radix_process_tree_is_freed_whole`.
  - About 11 tests in `ppc64.rs`. Among them, `tlbie`/`tlbiel` are compared with the words Linux's `PPC_TLBIE_5` gives.
  - elf.rs: the real hello parses, places and relocates (42 relocations); ELFv1, 0 and 3 are refused; another CPU's kernel refuses it. `memory::windows`: the PowerPC places are all in quadrant 3.
- **Hand mutants:** 25, each applied alone and restored. All 25 were killed; mutant 9 was killed after its test was added.
  - ppc64.rs: the RTS shift, the root's index width, the translatable quadrant, the hcall words' byte order, tlbie written as tlbiel, the CAS radix byte, the decrementer clamp, the program interrupt's trap bit, the data segment vector dropped from page faults, the kernel MSR without RI, the PDE's NLS.
  - paging.rs: the root's order, C not set on a writable page, the privileged sense, a leaf not big-endian, `is_table` inverted, the NLS of the wrong level, the device kind read back, the wide level, the execute sense.
  - elf.rs: the RELATIVE type, ELFv1 accepted, the byte order. windows.rs: the stacks moved, the direct map short.
  - **The first run let mutant 9 (data segment no longer a page fault) survive:** the test checked only two of the four vectors. The test now checks all four, and the mutant is killed.
- **`make ppc64le-test`** (QEMU 10.2.1, `-M pseries -cpu power9`): plain, smp2 and big all pass. Key lines:
  - `Hello from TheTaaJ!` / `64-bit kernel on PowerPC64 (little-endian)`
  - `[firmware] the client interface at 0x1daf04c4: console vty 0x71000000, client architecture agreed (radix, XICS), RTAS instantiated`
  - `[cpu] vectors at 0x0 and 0xc000000000004000; little-endian interrupts 0, AIL 3 0, process table 0 (0: done)`
  - `[cpu] CPU 0, POWER9 (PVR 0x004e1202), supervisor state under the hypervisor`
  - `[memory] page tables of 4 levels (Radix), pages of 4 KiB`
  - `[paging] the kernel's radix tree, read by paging.rs and by the CPU's rules: 8 lookups, all the same`
  - `[paging] quadrant 0 is PID 1's empty tree: 0 and 0x499250, where this code really is, translate to nothing`
  - `[paging] one address mapped to the page at 0x232000, then to the one at 0x233000: the CPU reads the new page there`
  - `[selftest] timer: 10 interrupts in 99 ms (expected 100)`
  - `[selftest] context switch: there and back with a known value in each of 18 registers, none changed`
  - `[selftest] interrupts: 5 taken with a known value in each of 29 registers, none changed`
  - `[selftest] XICS: an IPI to server 0 waited while masked, then arrived once through H_XIRR, ended by H_EOI`
  - `[selftest] threads: sleep(5) took 5 ticks; 200 threads spawned and reaped, nothing leaked`
  - `[process] 2 "peek" killed: data storage interrupt` / `3 "cli" killed: privileged instruction` / `4 "memro" killed: data storage interrupt`
  - `[selftest] user: hello exited 42, spin and heapcheck exited 0, peek, cli and memro were killed; 12 processes, nothing leaked`
  - `[selftest] ipc: echo service and client - rights, transfer, backpressure, crash isolation; 0 channels left`
  - `[selftest] files: fs and fscheck, twice - every check passed, 0 channels and no frames left`
  - `[selftest] kill: spinning, yielding, sleeping, waiting and not yet started - each stopped within 3 ticks; nothing leaked`
  - `[cpu] programs' FP, VMX and VSX registers: made theirs on first use 8 times, kept across switches from then on`
  - `[kernel] switching the machine off`: RTAS `power-off`, and QEMU ends by itself.
  - smp2: `[smp] 1 more CPU(s) in the firmware's hold: left there - PowerPC64 runs on one CPU so far`. big: `[firmware] memory 1024 MiB` and `[firmware] command line: noinit quiet=no`.
- **The other CPUs:** with the final tree, `make kernel-aarch64` builds, and `make quickboot64-test` passes: "the boot for use reached the shell in 1.748 s (kvm)".

## What is still missing

- **Devices:** PCI through the host bridge's `ibm,*` RTAS calls (spapr's PHB), then virtio-pci for a disk and the network. Without them there is no init and no shell. `wire_pci` says none.
- **The other CPUs:** `start-cpu` (RTAS) with a save area and a stack each. Then IPIs for TLB shootdowns: `tlbie` is already broadcast, so radix needs IPIs only for wake-ups.
- **XIVE:** the kernel asks CAS for XICS, which spapr gives through hcalls. XIVE (POWER9's native controller, exploitation mode) is a later step.
- **The console's input** (H_GET_TERM_CHAR, polled from the timer), for the shell.
- **The `regs` check, the debugger (`debug`, `stepee`, K142), and the C programs** (libc's `_start` and signal entry for PowerPC64: K166's step 9).
- **The HPT** for POWER8 and older (see "Why radix").
- **Big-endian PowerPC64** (Tier 3): the same kernel without FIXUP_ENDIAN's flip, with the ELFv1 or ELFv2-BE ABI. Not started.
- **Real hardware:** a POWER9/POWER10 machine under PowerVM or KVM would boot the same way (SLOF or petitboot's kexec; OPAL bare metal is a different firmware). Not tried.

## Testing note

For MaK-WSL:

1. `qemu-system-ppc64` is needed: Debian's or Ubuntu's `qemu-system-ppc` package. Without root, `apt-get download qemu-system-ppc` and `dpkg -x` into `~/opt/qemu-ppc` (the Makefile looks there), or pass `QEMU_PPC64=<dir>/usr/bin/qemu-system-ppc64`. SLOF comes from `qemu-system-data`, which the system's x86 QEMU already installs (/usr/share/qemu/slof.bin).
2. `make ppc64le-test`. It builds `user-ppc64le` and `kernel-ppc64le` first (core and alloc from rust-src the first time), then boots three times. It should end with `ppc64le-test: all passed`. Each boot takes under half a minute under TCG.
3. `make kernel-aarch64` and `make quickboot64-test` should build and pass as before. The shared files gained only powerpc64 arms, plus signals.rs's one cfg'd red-zone line.
4. Kernel host tests: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`. 897 should pass.
