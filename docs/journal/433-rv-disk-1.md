# RISC-V 64, a disk of its own programs (rv-disk-1)

*Journal entry #433 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. K169's last item on the way to a RISC-V desktop. It is on top of `rv-screen-1` (and so on `hardfloat-1`; see rv-devices-2's journal). Development only: the disk was made, nothing booted.*

## Why

After `rv-screen-1`, K169 said: "left: a disk image of RISC-V programs". Without it, a RISC-V machine has only the programs built into its kernel. The shell cannot run anything from a disk, and the display has no fonts on one.

The coordinator asked to search first for AArch64's image work, and to keep the new build out of the default `make` path until the merge.

## What was reused

AArch64's disks are made by one macro, `make-test-disk-from DISK USER_BIN C_BIN BLOCKS APPS`:
- every program as a signed package, installed (J100);
- the host's files: `welcome`, `long`, `docs/readme`, `tools/given`;
- the time zones;
- a check of the room left.

It takes the directories of the built programs as arguments, so RISC-V needs no new code, only its own directories:
- `user/target/riscv64-cc/riscv64gc-unknown-none-elf/release`;
- `build/c-riscv64`.

## What was done

**`make riscv64-disk`:** `build/riscv64/taaj-disk.img`, 128 MiB (`RUN_DISK_BLOCKS`), made afresh each time.
- Every disk program, every app (`APP_PROGRAMS`) and every C program, built for RISC-V and packaged.
- The fonts (`tools/put-fonts.sh`), for the display.

**`make riscv64-disk-test`** runs `kernel64/scripts/riscv64-disk-test.sh`, two boots:
- **shell:** the disk on virtio-blk, init and the shell on the serial port.
  - `primes 50` must say the primes and `[init] started primes for the shell, from a file`.
  - `cat welcome` must say `Hello from the host`.
- **screen:** the same disk, with ramfb and a virtio keyboard and tablet. TaajFS, the ramfb line, hid's keyboard and the terminal's window must come up.

**`make run-riscv64` and `make run-riscv64-screen`:** RISC-V's `run-aarch64` and `run-aarch64-screen`, with this disk.

**Kept off the default path:**
- None of these targets is a dependency of `make`, `test64` or `riscv64-test`. Building every program and C program for RISC-V takes minutes.
- They are added to `.PHONY` only.
- When the RISC-V branches are merged, `riscv64-disk-test` can join the night's list.

## Bugs

None found in making the disk.

## Risks (known only by booting)

- **Never booted:** the disk boots have not run. RISC-V's file service, the packages' signatures and the installed programs are the same code as AArch64's, but they have not been seen working on RISC-V.
- **Ahead of its tests:** the C programs and the apps were built for RISC-V before, but never run on it. The disk puts them where the shell can start them; a program that misbehaves on RISC-V would show up only when started.
- **A fresh disk each time:** `run-riscv64` keeps no files from one run to the next, unlike `run-aarch64`'s disk. That is enough until RISC-V has users.

## Testing note

- `make riscv64-disk` made the image without error:
  - 92 programs in `bin/` (the disk programs, apps and C programs), each a RISC-V ELF (`file`: "UCB RISC-V, RVC, double");
  - 11 fonts in `/fonts`;
  - 28373 blocks free;
  - `tfstool fsck` clean.
- **For the night, once merged:** `make riscv64-disk-test`, which needs `qemu-system-riscv64`.
