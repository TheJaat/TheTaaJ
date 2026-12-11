# RISC-V 64, a screen, input and power (rv-screen-1)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. K169's next step toward the desktop on RISC-V. It is on top of `rv-devices-2-debug`, and so on `hardfloat-1` (see rv-devices-2's journal). Development only: built, not booted.*

## Why

K169's list after `rv-devices-2` said: "Left: a screen (ramfb), power (the SBI's reset), a disk image of RISC-V programs." The coordinator chose the way toward the desktop.

Searched first: no RISC-V screen or input work on any branch. AArch64's screen is QEMU's ramfb, which the kernel sets up through fw_cfg (`main.rs`, `ramfb`; `kernel64::fwcfg`), not virtio-gpu. RISC-V's `virt` has the same fw_cfg device (`qemu,fw-cfg-mmio`) and takes `-device ramfb`, so RISC-V does it the same way.

## What was done

- **The screen:**
  - `ramfb` and `SCREEN` in `main.rs` are now for AArch64 and RISC-V.
  - `boot_riscv64.rs` calls `ramfb` and hands the screen to `start_init`, which already sent it to init as AArch64's does ("framebuffer").
  - The checks' boots (`noinit`) skip it.
- **Input** needed no kernel change. `rv-devices-1` already hands init every virtio-mmio device, and init's choice of `hid` for virtio input devices, and of a window terminal when there is a screen and an input device, does not depend on the CPU.
- **Power:**
  - A new `abi::power::SBI = 3` (PowerInfo kind), announced in the mailbox.
  - The kernel gives init a power handle of that kind (`power::offer` for RISC-V).
  - The POWER call on RISC-V goes to `arch::smp::system_power`: SiFive's test device on QEMU's `virt`, else the SBI's SRST.
  - `user/src/bin/power.rs`: `Way::Psci` became `Way::Firmware(handle, name)`, for PSCI and SBI alike.
- **`riscv64-test`:** a new boot, `screen_boot`, with `-device ramfb -device virtio-keyboard-device -device virtio-tablet-device`. It waits for the terminal's window, then checks:
  - the ramfb, framebuffer and power lines;
  - hid's keyboard and tablet;
  - that no service stopped answering.

## Bugs

None found by the builds.

## Risks (known only by booting)

- **ramfb on RISC-V's `virt`:** QEMU allows the device there, but it has never been booted here.
- **Coherent memory:** the pixels are in normal cached memory, as on AArch64. QEMU reads guest memory directly, so this works on QEMU; a real RISC-V board with a non-coherent display would differ.
- **The desktop's files:** the display, its fonts (K117's loaded on demand) and the window manager may want files from a disk. RISC-V has no disk image of its programs yet (K169's next item), so the window terminal may come up with less than on AArch64. The test checks only that it opens.
- **QEMU's `-nographic` with ramfb:** no window is shown, but the device works. No screenshot is checked yet: that needs the monitor, which `-nographic` mixes into stdio.

## Testing note

- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64` on top of `rv-devices-2-debug`.
- **For the night:** `riscv64-test`, which now boots the screen too; `aarch64-test` and `screen-test` on AArch64, since `power.rs` changed.
