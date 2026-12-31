# k170-loong-1 (M9, K170): LoongArch's programs and C library, run - the user side of step 6, the devices' lines through the PCH-PIC and EIOINTC, init and the shell

*Journal entry · MaK-WSL, 2026-12-31. On main (fab70a843). TheKernel: `k170-loong-1` on main's dfa23ac3.*

## Why

K170's row left LoongArch with the kernel's half of user mode wired but nothing to run on it (k170-1, entry 1356): no `user/` or libc build, no first program, and no device interrupts, so no init and no shell. RISC-V 64 went the same way (K169): the kernel's half (`arch-riscv64-4`, `-5`), then the programs and the C library (`user-riscv64-1`, `-2`), then the devices and init (`rv-devices-2`).

## The plan, checked against RISC-V's

1. **The system call and the ABI glue** - as `user-riscv64-1` did for RISC-V:
   - `taaj::syscall6` and `syscall6_regs`: `syscall 0`, the number in a7, the arguments in a0-a5, the answer in a0 (the kernel's side is traps.rs's `from_program`).
   - The signal entries the user crate has for RISC-V: `caught.rs` (the shell's traps), `stop.rs` (a driver's SIGTERM), with the FP registers kept around the call.
   - libc: `_start`, `__taaj_signal_entry`, uname's machine, the spin hint, long double as IEEE's 128 bits (as AArch64's and RISC-V's), ctls's tp check. Its thread pointer, `setjmp` and `fenv` were K166's already.
2. **The targets:** Rust's built-in `loongarch64-unknown-none` (lp64d, no LSX), core and alloc from rust-src - nothing downloaded. The link as RISC-V's (a static PIE). compiler_builtins's build script read and overridden, as repro-1 asks.
3. **The C programs:** `make cprogs-loongarch64`, as `cprogs-riscv64`, ctls among them.
4. **The kernel's side of running them:** the programs embedded, the user checks as RISC-V's (with `regs` written for LoongArch, ctls, jitrun and regscheck), IPC, files, kill.
5. **The boot to a shell:** the serial port's line has to reach the CPU. On QEMU's `virt` (and Loongson's 3A5000 with a 7A bridge) a device's line goes into the bridge's PCH-PIC, which sends it on as a vector of the CPU's EIOINTC, which raises one of the core's hardware lines. Neither was driven. Then `start_init`, as RISC-V's, and `loongarch64-test`'s init boot.

## What changed

**`user/` (the user crate and its programs):**
- `taaj::syscall6` and `syscall6_regs`: `syscall 0`, the number in a7, the arguments in a0-a5, the answer in a0; a register message's words come back in a1-a5 (K251). The kernel gives every other register back as it found it (traps.rs's frame), so nothing else is clobbered.
- `.cargo/config.toml`: `loongarch64-unknown-none` linked as RISC-V's - a static PIE, 4 KiB pages in the file, segments 64 KiB apart, `-ztext`, crypto's C from `build/crypto-c/loongarch64` (K170's `tools/crypto-c.sh loongarch64`, from K166). compiler_builtins's build script is overridden with what it says for this target (`intrinsics_enabled`, `optimizations_enabled`, `f16_enabled`, `f128_enabled`, the `mem` feature), as repro-1 asks of every target, in `user/` and in libc.
- Programs, each a `cfg` block next to RISC-V's: `hello` says "at privilege level 3" (PLV3); `cli` tries `csrxchg` on CRMD (a privileged instruction in PLV3: killed); `jitrun`'s two instructions (`ori $a0, $zero, 42`, `jirl $zero, $ra, 0`); `peek` reads the kernel's first byte at `KERNEL_WINDOW + TEXT_OFFSET`; `serial` drives the 16550 at `0x1fe001e0` (its registers 0x1e0 into the page the kernel hands over).
- `regs` checks LoongArch:
  - **At the start:** 28 registers must be zero - all but sp, a0 and a1 - and the stack a multiple of 16.
  - **The round trip:** 25 registers and sp come back unchanged through system calls and timer interrupts: 18 filled with known values, a1-a6 (the call's) refilled before each call, the rest the loop's own.
- The signal entries: `caught.rs`'s (the shell's traps: the signal number set in a bit mask with `amor_db.d`, then `SIGNAL_RETURN`) and `stop.rs`'s (a driver's SIGTERM: f0-f31, fcsr0 and fcc0-7 kept around the Rust handler, as RISC-V's keeps f0-f31 and fcsr, the stack aligned to 16 first).

**libc:**
- `_start`: the stack pointer to `__taaj_c_start` (in a2), fp and ra zero (the end of a backtrace), the stack aligned to 16.
- `__taaj_signal_entry` (signal.c): as `stop.rs`'s, around `__taaj_signal_dispatch`, then `SIGNAL_RETURN` (37).
- `uname`'s machine: "loongarch64".
- `long double` is IEEE's 128 bits (clang's lp64d), done in software by fp128.c as on AArch64 and RISC-V: `complex_ops.c`, `format.c` and `fp128.c` take `__loongarch64` with them.
- musl's spin hint: a compiler barrier (LoongArch has no pause instruction).
- `ctls`: TLS variant I with no gap, as RISC-V's (`tp` points at the first block); its thread pointer read with `move %0, $tp`.

**The Makefile:**
- `user-loongarch64`: every program but `debug` and `stepee` (the kernel's debugger has no LoongArch step).
- `cprogs-loongarch64` (and `-locked`): libc's Rust half, its C (`-march=loongarch64 -mabi=lp64d`, no LSX: the same base ISA as the Rust programs) and the C programs, as `cprogs-riscv64`; `ctls` relinked with its TLS at offset 32. `-Wno-unsupported-floating-point-opt` and `-Wno-ignored-pragmas`, as MIPS64's and SPARC64's: clang says it does not honour `#pragma STDC FENV_ACCESS` for this target, and libc's fenv code asks for it.
- `kernel-loongarch64` builds them both first (`ctls` only, of the C programs) and embeds them.

**The kernel (TheKernel):**
- `programs.rs`: the LoongArch programs embedded, from `user/target/loongarch64-cc/`; the user checks as RISC-V's: hello 42; peek, cli and memro killed; spin, heapcheck, regs, ctls and regscheck 0; jitrun with and without the jit handle.
- `arch/loongarch64/irqchip.rs` (new): the PCH-PIC and the EIOINTC.
  - **The PCH-PIC** (from the tree: `loongson,pch-pic-1.0`, its `loongson,pic-base-vec`): each line's HT vector is base + line, routed to its first output, every line masked and cleared, level and active-high, none sent as an HT message on its own.
  - **How many lines:** as its ID register says (bits 48-55, plus one, as Linux's `vec_count`), at most 64 - QEMU's `virt` has 32; the EIOINTC's vectors after them are the PCH-MSI's. Line 0 is refused, as the PLIC's is on RISC-V: the shared `InterruptLine` takes source 0 for "none".
  - **The EIOINTC** (through IOCSR, as Linux's irq-loongson-eiointc.c): turned on (`MISC_FUNC` bit 48), its vectors mapped to HWI1 (IP1, ESTAT bit 3) and to the boot core (one of node 0's four, or no device interrupts), only the PCH-PIC's vectors enabled, no bouncing.
  - A device line: `configure` (edge or level), `unmask`, `mask`; `take_pending` reads the core's pending vectors, masks each line it hands on, clears an edge line's latch at the PCH-PIC, then writes the vector back to the core's ISR (write one to clear). A level line is unmasked again by its driver's `rearm`, once the device was quiet - as RISC-V's PLIC claim and complete.
  - A mask bit is changed (read, changed, written) with interrupts off: the handler masks lines in the same words, and a driver's `rearm` comes from a system call with interrupts on.
- `arch/loongarch64/controller.rs`: `PchPic` instead of `NoDevices` - a wired line given out (the same one if asked again, as MIPS64's) and configured, `rearm` unmasks.
- `arch/loongarch64/mod.rs`: HWI1 taken in the interrupt entry (counted as device interrupts); ECFG lets it in.
- `devicetree.rs`: `Machine::loongarch` - the PCH-PIC's registers and base vector; the Loongson controllers listed as the kernel's own (not handed to init); a host test, `a_loongarch_machine`.
- `boot_loongarch64.rs`: the user, IPC, files and kill self-tests, then `start_init` - the serial port handed to init with its line (2, level) - unless the command line says `noinit`. The command line is read from a1 (see Bugs, 2).
- `csrxchg`'s registers named everywhere (see Bugs, 3).
- `main.rs`, `process.rs`, `selftest/user.rs`: LoongArch added to `start_init`'s and the jit check's `cfg` lists.
- `scripts/loongarch64-test.sh`: the plain and two-CPU boots now say `noinit` and check the user programs' lines; a new boot, `init`, waits for the shell, types `echo loongarch says hello` and `ps`, and checks the answer, the serial driver in the process list, the PCH-PIC's and the serial line's messages, and no panic or unexpected interrupt.

## Not done

What is left of K170, each its own next step:
- **Programs and C programs from a disk, typed at the shell.** QEMU's `virt` has its disks and network cards on PCI (a generic ECAM bridge in the tree), whose INTx lines go through the PCH-PIC and whose MSIs through the PCH-MSI. Neither the bridge nor the PCH-MSI is wired yet, so there is no disk: the shell runs its own commands only, and programs from the kernel's list as the self-tests do. The C programs are built (`make cprogs-loongarch64`, all of them) but only `ctls` runs. The next step is RISC-V's `riscv64-pci-test` for LoongArch: `arch::pci` from the tree, the PCH-PIC's lines for INTx (`interrupt-map`), then the PCH-MSI, and a disk made with `make-test-disk-from`.
- **FP in a program, proven.** No program that runs at boot uses the FP registers (checked by disassembly: only the signal entries, never taken in these boots, have FP instructions). k170-1's EUEN.FPE switch therefore still waits for its first real check: four `cfloat` copies at once from a disk (above), and the kernel's FP self-test (`selftest/fpu.rs`) for LoongArch.
- **The kernel debugger's step** (`debug`, `stepee`): no LoongArch half.
- **The other CPUs** (`[smp] ... left asleep`), so the EIOINTC routes every vector to the boot CPU; **UEFI boot**; LSX and LASX for programs; the power handle.

## Bugs

1. **uname would have said "x86_64" on LoongArch.** libc's `system.rs` chose the machine's name by `cfg`, with x86_64 as the default for every CPU it did not name. Found reading it for this port; now LoongArch has its own and the default names the CPUs it covers.
2. **`noinit` did not reach the kernel; the plain and two-CPU boots never ended.** Evidence: the first `loongarch64-test` with init in the boot: `plain: QEMU did not end by itself (the kernel never switched it off)`, its log at the shell's prompt. Cause: QEMU 10.2's `virt` writes no `bootargs` into the tree; `-append` goes into its boot data at physical 0 (hw/loongarch/boot.c, `init_cmdline`: the line, then the system table), and a1 holds its address - 0. The kernel never looked at a1 (no init before this branch, so nothing needed the command line). A first fix read a1 but took 0 for "none" (no `[boot]` line at all in the next run). Fix: entry.rs keeps a1 and passes it to `kernel_main`; the line is read there if the tree had none, a NUL-ended string below the image (memory kept from the allocator). Proof: `[boot] command line (QEMU's, from a1): noinit` in `plain.log` and `smp2.log`, and both boots switch the machine off.
3. **`csrxchg` with a compiler-chosen mask register.** `csrxchg rd, rj, csr` with rj = $r0 or $r1 is not `csrxchg` but `csrrd` or `csrwr`: a mask in $ra would write the whole CSR. `disable_interrupts`, `enable_interrupts` and the timer's ECFG write gave the compiler `reg` operands, and a `reg` may be $ra. Not hit: in this build's disassembly no `csrxchg` has rj $r0/$r1, and the one `csrwr $t0, 0` is entry.rs's own (CRMD, on purpose). Fix: the registers named ($t0, $t1), as the new irqchip.rs and `cli` do.

4. **Found in review: the PCH-PIC was taken to have 64 lines; QEMU's `virt` has 32.** QEMU 10.2's virt.h: `VIRT_PCH_PIC_IRQ_NUM 32`; the EIOINTC's vectors 32-255 are the PCH-MSI's. The kernel enabled vectors 0-63, so would have taken the PCH-MSI's first 32 as lines that it could never mask, and accepted lines 32-63 that never fire. Fix: the count from the ID register, as Linux; the boot now says `32 device lines`.
5. **Found in review: line 0.** The shared `InterruptLine` takes source 0 for "none": its `rearm` would never unmask line 0, and `source_fired(0)` would find another line. No device on `virt` uses it. Fix: refused, as RISC-V's PLIC refuses it.
6. **Found in review: a mask word changed with interrupts on.** `unmask` reads and writes back a 32-bit word of mask bits; called from a system call (a driver's wait), an interrupt between the read and the write masks another line in the same word, and the write-back unmasks it again before its driver ran. Fix: interrupts off around the read and the write.

## The review

Two rounds by an independent reviewer, given the diffs and the files: the assembly (regs, the signal entries, `_start`, the system call, `csrxchg`'s operands) checked against the ISA and the kernel's trap frame and found right; findings 4-6 above fixed; also taken: a second `wired` for the same line gives the line already given; the command line read up to QEMU's 512 bytes and cut as the tree's, not dropped when longer than 127; the boot core must be one of node 0's four (`CORE_MAP`'s bits). The second round, on those fixes, found no bug; its small points taken too: a PCH-PIC with fewer than two lines is no PCH-PIC (line 0 is never used), and `set_bit`'s read and write held between compiler fences (the interrupt switches are `nomem` asm). Not taken: the fault kernels now run the program checks before their fault, with QEMU's `-d int` logging every system call - slower boots, but one cannot pass falsely, and they pass.

## Tests

- `make user-loongarch64`: all 217 programs built, no warnings. `hello` is a static PIE (ELF `DYN`, no `INTERP`), LoongArch, `DOUBLE-FLOAT`, three segments 64 KiB apart from 4 MiB.
- `make cprogs-loongarch64`: libc and the 36 C programs built (the first try failed on `-Wunsupported-floating-point-opt`, see What changed); `ctls` has its `TLS` segment.
- `make loongarch64-test`: all passed - plain, smp2, init, and the five fault kernels (fault-page, -null, -stack, -rodata, -nx); again after the review's fixes. The init boot: `[irq] PCH-PIC and EIOINTC: 32 device lines, all masked, taken on HWI1`; `[kernel] serial port at 0x1fe001e0, interrupt 2 (level): handed to init, for a driver`; 21 processes (init's services, the shell, the serial driver) running; `echo` answered and `ps` listed them - keys in through the serial line's interrupt, through the PCH-PIC and EIOINTC.
- The kernel's host tests for the tree (`cargo test --lib devicetree`): 49 passed, `a_loongarch_machine` among them.
- Shared code touched (`devicetree.rs`, `main.rs`, `process.rs`, `selftest/user.rs`), so the other CPUs' boots on the final code: `make riscv64-test` all passed (385 s), `make aarch64-test` all passed (668 s), `make boot64-test` passed (975 s, under KVM); `loongarch64-test` again: all passed (150 s).
- The kernel's disassembly: no `csrxchg` with rj $r0/$r1 (Bugs, 3).
- Not run: `test64` (no full test that day).

## Testing note

LoongArch only boots under `make loongarch64-test` (opt-in, not in `test64`), where `qemu-system-loongarch64` is installed (MaK-WSL: `~/opt/qemu-misc`). For the tester:

1. `make loongarch64-test`: all passed. The `init` boot ends at the shell: `build/loongarch64/init.log` shows `loongarch says hello` and the process list.
2. By hand: `make kernel-loongarch64`, then `qemu-system-loongarch64 -M virt -m 512M -nographic -kernel kernel/kernel64/target/loongarch64-unknown-none-softfloat/release/kernel64`; at `taaj:/>`, `help`, `ps`, `echo`. Programs by name (`hello`) are "unknown command": they are on a disk, and LoongArch has none yet (Not done).
3. `riscv64-test`, `aarch64-test` and `boot64-test` pass as before: the shared files changed (`devicetree.rs`, `main.rs`, `process.rs`, `selftest/user.rs`) only add LoongArch to `cfg` lists, a tree type and a test.
