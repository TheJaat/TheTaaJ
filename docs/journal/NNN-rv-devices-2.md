# RISC-V 64: init, the serial terminal and the shell (rv-devices-2)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `rv-devices-1`. Development only that night: built and host-tested, not booted.*

## What was missing

`rv-devices-1` ended the RISC-V boot after its checks: no init, so no terminal and no shell. Two things stood between it and AArch64's interactive system:
- `serial`, the user-mode driver that is keyboard and screen in one on a machine without either, spoke only the PL011, AArch64's port. RISC-V's `virt` has a 16550.
- The RISC-V kernel built in only the programs its checks run, and had no `start_init`.

## What was done

**`serial` speaks the 16550** (`user/src/bin/serial.rs`):
- `Port` is now the PL011's or the 16550's, by the CPU: each machine QEMU makes for one has the one kind.
- **The 16550's part:** the received-data interrupt only (`IER` bit 0, which with the queues on also covers a byte that waited: one typed letter does not wait for more); `OUT2` set; bytes read while `LSR` says one is ready.
- **What the kernel touches:** only the transmit register, writing its log, polling (`arch/riscv64/uart.rs`). The interrupt and receive registers are the driver's alone, as the PL011's are on AArch64.
- **The PL011's code** is unchanged, moved into a module with the same three calls (`start`, `acknowledge`, `next`).

**The kernel:**
- **Programs:** RISC-V builds in every program, as AArch64 does (`programs.rs`'s `program!` reads the RISC-V build's own directory), and shares AArch64's launcher list (serial, init, the services, the drivers).
- **The build:** `make kernel-riscv64` builds all of `user/` for RISC-V first (`user-riscv64`), as `kernel-aarch64` does. The short list of `user-riscv64-2` is gone.
- **`start_init`:** `main.rs`'s, now for both CPUs. It hands init the serial port's line and registers (the 16550's: line 10, level-triggered), every virtio device and the command line, and starts keeper. RISC-V has no screen yet, and no power handle (its SBI reset is not offered: `power.rs`).
- **The RISC-V boot:** after its checks it starts init and goes idle, as AArch64's does. With `noinit` on the command line it switches the machine off instead, so the checks' boots still end by themselves.

**`riscv64-test`:**
- The five check boots pass `-append noinit`, and expect the new last line ("the checks done; no init").
- **A new boot, `init`:** two harts, no `noinit`. It waits for the shell's prompt (up to 300 s, under TCG), types `echo risc-v says hello` through QEMU's serial line (a FIFO on its standard input), and needs the answer at the start of a line.
- **What the `init` boot must also show:** the 16550 handed to init, the kernel idle, `serial` ready, and no panic, kernel fault or unexpected interrupt.

**Unchanged:** init itself. It already treats every CPU but the PC as a serial-terminal machine (`cfg(not(target_arch = "x86_64"))`), and with no disk the file service keeps its files in memory.

## Bugs

None found in this step.

## Merging with the debugger (`rv-devices-2-debug`)

`debug-kernel-2` (on `debug-init-stopped`, on `debug-kernel-1`) changes what every CPU's kernel must give it:
- `UserFrame::set_step`;
- a `step` argument to `enter_user`.

RISC-V is only on this stack, so the merge was done ahead of time on branch `rv-devices-2-debug`: `rv-devices-2` with `debug-kernel-2` merged in.
- **RISC-V's frame:** `set_step` is a no-op. STEP answers UnknownCall on RISC-V, so nothing asks for a step.
- **RISC-V's `enter_user`:** takes `step` and asserts that it is false.
- **stepee:** has a RISC-V `_start` that only exits with 0.
- **The two conflicts in TheKernel:**
  - `abi`'s `SPAWN_HANDLES_MAX` kept at this branch's 16, next to `SPAWN_STOPPED`. (Corrected after the push: the 16 is not main's, which still has 8. It comes from desktop-3, TheKernel 1a88c67, which this stack carries; see "This stack's base" below.)
  - `selftest.rs`'s exports: `debugger` added to them, and `disk` kept for AArch64 and RISC-V.
- **The conflict in TheTaaJ:** who-does-what gets this branch's table plus the three debug rows.
- **All three kernels were built on it.**

**This stack's base:** the RISC-V stack (`rv-devices-1`, `rv-devices-2`, `rv-devices-2-debug`) is built on `hardfloat-1`, because RISC-V programs are hard-float (lp64d). In TheKernel, `hardfloat-1` is 45 commits over main. Among them are desktop-3's (`SPAWN_HANDLES_MAX` 16), the other desktop branches, gl, browse, ime and desktop-6's MONITORS merges.
- So this stack merges only after `hardfloat-1` and what it carries.
- The three debug branches are not affected: `git merge-base --is-ancestor 1a88c67` says none of them contains desktop-3. Each is main plus its own commits (1, 2 and 4 commits over f077e10).

**How to merge:** merge `rv-devices-2-debug` in place of `rv-devices-2`, after the three debug branches, or after either side reaches main first. What is left is the merge itself, with no hand edits.

## Risks (known only by booting)

- **First on RISC-V:** init, keeper, the services and the shell. Each has been built for RISC-V since `user-riscv64-1`, but none has run.
- **The 16550's interrupt** through the PLIC is new. If the driver never sees one, typing stops after the first key. `serial` says after 8 interrupts that they arrive.
- **300 s for the prompt** is a guess for TCG with two harts.
- **No screen and no power control.** `virt` offers ramfb, as AArch64's does, but the kernel does not use it on RISC-V yet. The SBI's system reset could back a power handle.

## Testing note

- `make kernel-riscv64`: builds all 118 programs for RISC-V, `ctls` and the kernel (image 4.6 MiB, inside the boot tables' 32 MiB).
- `serial` builds for RISC-V and AArch64.
- The kernel's host tests: 348 passed.
- `make unsafe-check`: clean.
- `cargo check` of the AArch64 and x86_64 kernels: clean.
- `sh -n` on `riscv64-test.sh`: the syntax is fine.
- **For the night:** `make riscv64-test`, six boots and the fault kernels. Also `aarch64-test` (`serial.rs` and `start_init` are shared with it).
