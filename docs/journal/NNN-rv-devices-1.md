# RISC-V 64: the virtio devices, and a disk driven from user mode (rv-devices-1)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `user-riscv64-2`. Development only that night: built and host-tested, not booted.*

## What was missing

K169's road to an interactive RISC-V system: init and the shell need a terminal and a disk, and those are devices driven by programs.
- **Devices:** QEMU's `virt` for RISC-V has the same virtio-mmio places as AArch64's (eight, on PLIC lines 1 to 8). The RISC-V kernel did not look at them: `mmio_devices.rs`, the `Mmio` bus and the `virtio` crate were AArch64's only.
- **Checks:** the boot ran only user mode's checks, not IPC, files, kill or the disk.

## What was done

**Searched first:**
- Nothing on any branch had done RISC-V devices.
- The kernel's 16550 console exists on RISC-V (`arch/riscv64/uart.rs`).
- The tree's virtio places are read on every CPU (`devicetree.rs`, `node_interrupt` takes a PLIC's one-number interrupts).
- The PLIC's half of the device-interrupt interface (`controller.rs`) was already written in `arch-riscv64`.

**The devices:**
- `mmio_devices`, `device::Bus::Mmio` and the `virtio` dependency now build for RISC-V as for AArch64.
- The RISC-V boot finds the devices in the tree's places after memory is up, and hands each out as AArch64 does (`hand_out`).
- A device's interrupt is the coordinator's condition, and it holds as on the other CPUs:
  - **Only through the device's handle.** A driver gets an interrupt only by asking with its device handle (`abi::device::INTERRUPT`). It gets only the one line the tree names for that device (`mmio_devices::interrupt`: index 0 only, `WIRED` only).
  - **Off until its driver waits.** The line is set up then and stays off; the PLIC's enable bit is set only by the driver's wait (`rearm`).
  - **Claim and complete by the kernel.** The kernel claims each line, turns it off and completes it (`controller.rs`, `interrupt`). The driver never sees the PLIC.
  - **No handler means masked.** A claimed line no driver holds is disabled and counted as unexpected, not left on to fire again. Every line starts disabled on every hart's context (`plic::init_here`), with priority 0 (`plic::init`).

**The boot's checks:** after `selftest::user()`, now as on AArch64:
- `selftest::ipc()`: echod and echoc;
- `selftest::files()`: fs and fscheck;
- `selftest::kill()`: forever;
- `selftest::disk()`: blk drives the first virtio block device from user mode, through its PLIC line; blkcheck checks it; twice, nothing leaked.

Those seven programs join the built-in ones (`programs.rs`, `RV64_FIRST_BINS`).

**A debugger's write into code (`process.rs`).** On RISC-V this now ends with `fence.i` here and the SBI's remote `fence.i` on the other harts (`mmu::code_written`). AArch64 had its cache maintenance there, and RISC-V had nothing: a breakpoint written while the program's hart had already fetched those bytes could go unseen. This was found by reading the AArch64-only spots for this step (Bug 1).

**`riscv64-test`:**
- Every boot must now also pass IPC, files and kill.
- Every boot but one must say there is no disk, and must not run blk.
- A fifth boot, `disk`, has two harts and a virtio disk of the test pattern (`disk-pattern.py`, 6143 sectors, as AArch64's). It must show:
  - blk's interrupt set up through the PLIC;
  - blkcheck's 390 checks passed;
  - the disk check passed twice;
  - the image afterwards as the test leaves it.

**`tools/riscv64-cc.sh` removed.** TheJat-WSL agreed to the RISC-V arm in `crypto/build.rs` (mailbox 125, their 22), and it is now on `user-riscv64-1`, merged in here. So the `CC` script `user-riscv64-2` used until then has gone, and with it the cleaning of crypto's build when the script changed. The RISC-V builds keep their own target directories (`RV64_CARGO`), so a crypto build that was compiled for the host can never be reused.

## Bugs

1. **A debugger's breakpoint on RISC-V could be missed.**
   - **Evidence:** reading `process.rs`'s debugger write. The instruction caches were told on AArch64 only (`#[cfg(target_arch = "aarch64")]`).
   - **Cause:** written before RISC-V. RISC-V's instruction fetches need `fence.i`, on every hart.
   - **Fix:** `mmu::code_written` after a write.
   - **Proof:** built. The debugger's test (`debug-test`) is the PC's, so this waits for a RISC-V debugger boot (Risks).

## Risks (known only by booting)

- **First times on RISC-V:** a device driven from user mode, the PLIC's device lines (only the timer and software interrupts had run), and DMA from a program.
- **DMA coherence.** If the tree says `dma-coherent` for a place, the device's DMA memory is ordinary memory and `dma_sync` is a fence. If it does not (QEMU's RISC-V `virt` may not; AArch64's does), the device is taken as non-coherent: its DMA memory is mapped uncached (`device::uncached_for_device`). With Svpbmt that is the NC memory type; without it, the bits must stay clear, so it is ordinary memory. Either is right on QEMU, whose devices see the caches. The boot's `[virtio]` lines will say which way it went. A real board whose devices do not see the caches needs Zicbom in `dma_sync`.
- **`kill`'s "within 3 ticks"** under TCG on RISC-V: it holds on AArch64's emulation. Untested here.
- **The fence after a debugger's write** is untested until a debugger boot on RISC-V.

## Testing note

- `make kernel-riscv64`: builds, with the 14 built-in programs and `ctls`; again after the merge of `user-riscv64-1`'s crypto arm and with the `CC` script gone.
- The kernel's host tests: 348 passed.
- `make unsafe-check`: clean.
- `cargo check` of the AArch64 and x86_64 kernels: clean. Their code is unchanged; the `Mmio` cfgs now say "AArch64 or RISC-V".
- `sh -n scripts/riscv64-test.sh`: the syntax is fine.
- **For the night:** `make riscv64-test`, now five boots and the fault kernels. Also `aarch64-test`, since `device.rs` and `mmio_devices.rs`'s cfgs changed, though their code did not.
