# Tier 1 tests on both CPUs (K168)

*Era 28's Tier 1 promises "all of `make test64`" on x86_64 and AArch64. This is every part of `make test64` and where it stands on AArch64: run there too, run by a part of its own, not a CPU's test at all, or not yet - and why. Kept with the Makefile's `TEST64_PARTS`; `arch-3` (K168) began it.*

## Run on both CPUs

- **In one part, both CPUs inside**: `protect64-test`, `virtio-modern64-test`, `gpt64-test`, `netbench64-test`, `ipcbench64-test`, `fsbench64-test`, `tools64-test`, `watch64-test`, `unsafe-check` (both targets linted).
- **A part for each CPU** (`NAME64-test` and `aarch64-NAME-test`): `power`, `make`, `libmake`, `pipe`, `thread`, `bigmem`, `basics`, `ground`, `ground2`, `handles`, `times`, `pages`, `clang`, `llvm`, `cxx`, `tcc`, `languages`, `conformance`, `fuzz`, `net`, `ip`, `tcp`, `ipv6`, `route`, `http`, `screen`, `gui`, `edit`, `swap`, `keyring`, `stall`. And by another name: `boot64-test`'s typed session in `aarch64-keys-test`; `boot64-uefi-test` in `aarch64-uefi-test`; `uefi-menu64-test` in `aarch64-menu-test`; the PC's five `e1000-64-*` parts in one, `aarch64-e1000-test`, on the virt machine's PCIe; `aarch64-test` and `aarch64-pci-test`, AArch64's own.
- **New in `arch-3`**: `aarch64-top-test`, `aarch64-trace-test`, `aarch64-profile-test`, `aarch64-lossy-test`, `aarch64-mnt-test`, `aarch64-log-test` - the same scripts, given the CPU (`top-test.sh ARCH ...`), the disk on virtio-mmio (and `/mnt`'s second disk on virtio over PCIe).

## Not a CPU's test

Run on the build machine, the same whatever TheTaaJ runs on: `kernel64-test` (the kernel's logic on the host), `crypto-ct-test` (the timing check of the crypto crate's code), `coverage`, `idl-check`, `fatcheck`, the `bigendian-*` parts (Miri on a big-endian target: byte order, not a Tier 1 CPU).

## Not yet on AArch64

*Rechecked against `TEST64_PARTS` on 2026-12-19 (`k168-1`): 283 parts, 179 of them the PC's; 64 have an `aarch64-` twin in `test64`, 3 a twin run alone, 13 run both CPUs inside one part, 7 run on the build machine (`kernel64-test`, `crypto-ct-test`, `coverage`, `idl-check`, `fatcheck`, `ext4check`, `ntfscheck`). The other 92 are below: given an AArch64 twin here, next for one, or why not. `make test64-list` and `grep '^aarch64-.*-test:' Makefile` redo the count.*

**Twin, but not in `test64`**: `aarch64-clang-test`, `aarch64-llvm-test`, `aarch64-rustc-test` - they need LLVM 23 built for AArch64 (J110: x86_64 first, the user's choice of 2026-12-05), hours of build; they run alone (`make aarch64-clang-test`).

**Script only, done in `k168-1`**: `aarch64-paths-check` (`paths-check` on AArch64's kernel, programs and libc: no build path in them; no boot), and `aarch64-logspace-test` and `aarch64-users-test` - the PC's scripts unchanged, booted on the virt machine through `tools/on-aarch64.sh` (a directory of links to `kernel64/scripts` whose `qemu-boot.sh` is `tools/aarch64-as-qemu-boot.sh`: DISK on virtio-mmio, SMP, KEYS typed at the serial port). Neither boot is in `test64` yet: `aarch64-logspace-test` found that on AArch64 a program's output is kept in the system log under `serial`, not the program's name (`log -s logcheck` misses logcheck's own summary; the terminal lane's to fix), and `aarch64-users-test` stops at its first `next~~:` step, which AArch64's key typer (`serial-type.py`) does not know yet (journal `k168-1`).

**Script only, parts written in `k168-2`, not yet booted**: `aarch64-screenoff-test`, `aarch64-wakeparts-test`, `aarch64-longnames-test` (`clong` built with AArch64's libc), `aarch64-fstools-test` (`cquota` likewise; its own disk on `virtio-blk-pci`, the virt machine's PCIe) and `aarch64-trimdisk-test` (virtio-blk-pci, then NVMe, on PCIe) - the PC's scripts unchanged through `tools/on-aarch64.sh`. Each is to boot once: a pass goes into `test64`, a failure is written here with its cause (journal `k168-2`).

**Script only, next**: `crypt-root64-test` - its script waits with `next~~:`, which AArch64's `serial-type.py` does not know (the same stop as `aarch64-users-test`; MaK-WSL's fix proposed in journal `k168-1`): not booted until then. `scrub64-test` - its script, `tools/scrub-test.sh`, finds `qemu-boot.sh` under `$ROOT/kernel/kernel64/scripts`, not next to itself, so `tools/on-aarch64.sh` cannot stand in; it needs a `SCRIPTS` override in the script (TheJat-WSL's).

| Part | Why not on AArch64 | Whose |
|---|---|---|
| `boot64-test`, `boot64-uefi-test`, `uefi-menu64-test` | Run there by other names: `aarch64-keys-test`, `aarch64-uefi-test`, `aarch64-menu-test` | - |
| `e1000-64-82540em-test`, `e1000-64-82574l-test`, `e1000-64-ip-test`, `e1000-64-tcp-test`, `e1000-64-ipv6-test` | Run there in one, `aarch64-e1000-test`, on the virt machine's PCIe | - |
| `stage2-test`, `bios-menu64-test` | The PC's BIOS loader (stage 2, its menu read from the CD's ISO 9660 tree): x86 by nature | - |
| `la57-64-test` | Five-level paging: an x86-64 mode. AArch64's page-table shapes (K162) are tried by `aarch64-test` | - |
| `fault64-page-test`, `fault64-page-20-test`, `fault64-double-test`, `fault64-rodata-test`, `fault64-nx-test`, `fault64-stack-test`, `fault64-thread-stack-test`, `fault64-init-test`, `fault64-smep-test`, `fault64-smap-test` | Kernels built to make one fault each, through the PC's loader; double fault, SMEP and SMAP are x86's. AArch64's PXN and PAN are tried by `protect64-test`; the rest (a page fault, read-only data, a stack overrun, init's end) as AArch64 cases is to write | `arch` |
| `crash64-test`, `gdb64-test`, `big64-test`, `hang64-test`, `crashwords64-test`, `crashstop64-test` | Kernels built to crash, wait for gdb, be bigger than the loader's staging area, or hang for the firmware's watchdog (WDAT, a fake ACPI table); the last words kept in the firmware (K224) are the PC UEFI loader's. AArch64's crash record has its own part, `aarch64-crashrec-test` | `arch`, `boot` |
| `ab64-test`, `install64-test`, `stick64-test`, `stickinstall64-test`, `satainstall64-test`, `uefi-place64-test`, `hibernate64-uefi-test`, `quickboot64-test` | Each starts its kernel through the PC's loader - the A/B choice, an installed disk, a USB stick, a SATA disk, the kernel placed by UEFI, a resumed image, the loader's quick path. AArch64 has a loader of ours (`aarch64-uefi-test`); each is a part of its own to write there, mostly the loader's | `boot` (TheBootloader is MaK-WSL's) |
| `smp64-test` | Twenty CPUs: the virt machine's GIC v2 takes eight at most (`aarch64-keys-test` boots four); twenty needs GIC v3 | `arch` |
| `ahci64-test`, `nvme64-test`, `usb64-test`, `usbtwo64-test`, `kill64-test`, `discard64-test`, `mntusb64-test`, `net-usb64-test`, `manydev64-test` | The same drivers run on AArch64's PCIe (`aarch64-pci-test`: AHCI, NVMe, a USB stick on xHCI, each the system's disk). These PC parts' own steps - two USB devices, each driver killed, DISCARD on three controllers, sticks and a USB network adapter plugged in through QEMU's monitor (which AArch64's boot script does not drive: its keys go to the serial port), many devices at once - are AArch64 parts of their own to write | `devices` |
| `sdhci64-test` | QEMU's `sdhci-pci` on the virt machine's PCIe: the driver is a PCI one, the part to write | `devices` |
| `audio64-test`, `usbaudio64-test`, `speech64-test`, `volumekept64-test` | HD Audio and USB audio; on AArch64 the sound path is tried by `aarch64-sound-test` (virtio-sound). HD Audio on PCIe and speech through it are to write | `devices` |
| `iommu64-test`, `iommu64-amd-test`, `intremap64-test` | Intel VT-d and AMD-Vi, x86's IOMMUs. AArch64's, the SMMU, has its own part: `aarch64-smmu-test` | - |
| `prt64-test`, `thermal64-test`, `suspend64-test`, `hibernate64-test`, `hibernate-user64-test` | ACPI: the PCI routing table, thermal zones and S3 (fake SSDTs), and hibernation's ACPI S4. AArch64's virt machine is booted from a device tree; power off and reboot there by PSCI are `aarch64-power-test` | `power` (MaK-WSL's) |
| `tpm64-test`, `keyringtpm64-test` | QEMU's TPM (`tpm-tis`, swtpm) is an ISA/ACPI device on the PC; on virt it is `tpm-tis-device` in the device tree, which TheTaaJ's TPM driver does not look for | `devices` |
| `debug64-test`, `debugserver64-test`, `netdebug64-test` | The debugger (K142) and its server: stopping at a `brk` and going past it has not been tried end to end on AArch64; `lldb` itself runs there (`aarch64-lldb-test`) | `arch` |
| `inithang64-test`, `diskfail64-test`, `handtest64-test` | init's watchdog on a hung service and a failing disk drive faults through the PC's devices and monitor (`faults.py`); `handtest64-test` is the hand-test steps typed on a PC | `devices` |
| `mode64-test`, `video64-test`, `paint64-test`, `chooser64-test`, `chooser-view64-test`, `cwindow64-test`, `netsurf64-test`, `browse64-test` | The screen: QEMU's VGA (bochs) mode changes, and the desktop's programs checked from screendumps and mouse moves through the PC's monitor. AArch64's screen is ramfb with a virtio keyboard (`aarch64-screen-test`, `aarch64-gui-test`, `aarch64-touch-test`); these parts' steps there are to write | `display` (MaK-WSL's) |
| `vector64-test` | SSE/AVX state across switches, on QEMU's x86 CPU models; AArch64's NEON state is saved by the same switch, a part to write | `arch` |
| `deskbench64-test`, `schedbench64-test` | The desktop's and the scheduler's measurements, on emulated AArch64: only that they were measured, as on the PC | `arch` (next) |
| `users64-test` (until `aarch64-users-test` passes), `logspace64-test` (until `aarch64-logspace-test` passes) | See above | TheJat-WSL |

AArch64-only parts, no PC twin needed: `aarch64-test`, `aarch64-pci-test`, `aarch64-noncoherent-test`, `aarch64-its-test`, `aarch64-smmu-test`, `aarch64-sound-test`, `aarch64-touch-test`, `aarch64-crashrec-test`, `aarch64-secureboot-test`. RISC-V's three (`riscv64-*`) are K169's, not Tier 1.
