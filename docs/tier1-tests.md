# Tier 1 tests on both CPUs (K168)

*Era 28's Tier 1 promises "all of `make test64`" on x86_64 and AArch64. This is every part of `make test64` and where it stands on AArch64: run there too, run by a part of its own, not a CPU's test at all, or not yet - and why. Kept with the Makefile's `TEST64_PARTS`; `arch-3` (K168) began it.*

## Run on both CPUs

- **In one part, both CPUs inside**: `protect64-test`, `virtio-modern64-test`, `gpt64-test`, `netbench64-test`, `ipcbench64-test`, `fsbench64-test`, `tools64-test`, `watch64-test`, `unsafe-check` (both targets linted).
- **A part for each CPU** (`NAME64-test` and `aarch64-NAME-test`): `power`, `make`, `libmake`, `pipe`, `thread`, `bigmem`, `basics`, `ground`, `ground2`, `handles`, `times`, `pages`, `clang`, `llvm`, `cxx`, `tcc`, `languages`, `conformance`, `fuzz`, `net`, `ip`, `tcp`, `ipv6`, `route`, `http`, `screen`, `gui`, `edit`, `swap`. And by another name: `boot64-test`'s typed session in `aarch64-keys-test`; `boot64-uefi-test` in `aarch64-uefi-test`; `uefi-menu64-test` in `aarch64-menu-test`; the PC's five `e1000-64-*` parts in one, `aarch64-e1000-test`, on the virt machine's PCIe; `aarch64-test` and `aarch64-pci-test`, AArch64's own.
- **New in `arch-3`**: `aarch64-top-test`, `aarch64-trace-test`, `aarch64-profile-test`, `aarch64-lossy-test`, `aarch64-mnt-test`, `aarch64-log-test` - the same scripts, given the CPU (`top-test.sh ARCH ...`), the disk on virtio-mmio (and `/mnt`'s second disk on virtio over PCIe).

## Not a CPU's test

Run on the build machine, the same whatever TheTaaJ runs on: `kernel64-test` (the kernel's logic on the host), `crypto-ct-test` (the timing check of the crypto crate's code), `coverage`, `idl-check`, `fatcheck`, the `bigendian-*` parts (Miri on a big-endian target: byte order, not a Tier 1 CPU).

## Not yet on AArch64

| Part | What it needs there | Whose |
|---|---|---|
| `ab64-test`, `install64-test`, `stick64-test`, `big64-test`, `crash64-test`, `gdb64-test` | Each starts its kernel through the loader - the A/B choice, an installed disk, a USB stick, a kernel bigger than its staging area, kernels built to crash or to wait for gdb. AArch64 has a loader of ours too (`aarch64-uefi-test`, `aarch64-menu-test`); each is a part of its own to write there, mostly the loader's | `boot` (TheBootloader is MaK-WSL's) |
| `stage2-test` | The PC's BIOS loader, tested on the host: x86 by nature | - |
| `fault64-*-test` | Ten kernels, each built to make one fault - a page fault, twenty of them, a double fault, a write to read-only data, NX, a stack and a thread's stack overrun, one in init, SMEP, SMAP - and started through the PC's loader. AArch64's own protections (PXN, PAN) are tried on both CPUs by `protect64-test`; the rest, as AArch64 cases, is to write | `arch` |
| A second disk on virtio-mmio (found by `aarch64-mnt-test`) | AArch64's blk drives one virtio-mmio disk: given two, it took the second disk, a FAT one, for the system's, and fs found no TaajFS. `aarch64-mnt-test` puts its second disk on PCIe instead, where each virtio disk is driven | `devices` |
| `ahci64-test`, `nvme64-test`, `usb64-test`, `audio64-test`, `kill64-test` | The SATA, NVMe, USB and HD Audio controllers on the virt machine's PCIe, which already carries a virtio disk and the e1000 there (the drivers are PCI drivers); `kill64-test` kills each of those drivers in turn | `devices` |
| A crash report's line split in the system log (found by `aarch64-log-test`) | On AArch64, the line "stack at ..." of peek's report is cut in two in `system.log`: the report's header line ("crash report: peek (pid N)") lands between its halves. Each run, never on the PC. The register dump is longer there, so the report's text comes in more pieces, and the record of the whole report is taken while a piece's line is still open (`syslog::Lines::report` closes only the program's own open line). The test checks the lines that are whole | logging (K138's) |
| `debug64-test` | The debugger (K142) on AArch64: the kernel tells a `brk` from other faults there (`aarch64.rs`), but stopping, reading and going past one has not been tried end to end | `arch` |
| `smp64-test` | Twenty CPUs, then two and one, booted from the PC's BIOS. On AArch64 the virt machine's GIC v2 takes eight at most (`aarch64-keys-test` boots four); twenty needs GIC v3 | `arch` |
| `deskbench64-test`, `schedbench64-test` | The desktop and the scheduler's measurements, on emulated AArch64: only that they were measured, as on the PC | `arch` (next) |
