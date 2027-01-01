# QEMU's own AML tables

- `q35-dsdt.aml`: the DSDT of `qemu-system-x86_64 -machine q35 -m 64M -nodefaults` (QEMU 10.2.1, SeaBIOS). It has no serial port, as `-nodefaults` gives none.
- `prt-bridge-ssdt.aml`: not QEMU's - written by `tools/prt-ssdt.py` (K14's bridges): an SSDT giving q35's PCI bridge in slot 8 a `_PRT` of its own, routed where q35's wiring takes each pin. `prt-test.sh`'s third boot gives it to QEMU (`-acpitable`); `qemus_q35_with_the_bridge_ssdt_routes_by_the_bridge` checks it against `q35-dsdt.aml`.
- `virt-dsdt.aml`: the DSDT of `qemu-system-aarch64 -machine virt -cpu cortex-a57 -m 128M -nodefaults` (QEMU 10.2.1, AAVMF without Secure Boot).

How they were taken:
1. Each machine was booted with no disk until its firmware had installed the ACPI tables.
2. Its RAM was saved through QEMU's monitor (`pmemsave`).
3. The tables were cut out where the signature `DSDT` begins a table of a valid length whose checksum is right.

QEMU writes these tables itself (`hw/i386/acpi-build.c`, `hw/arm/virt-acpi-build.c`), so they are QEMU's, under its licence (GPL-2.0-or-later), as `kernel/kernel64/testdata/qemu-virt.dtb` is. They are kept here only as test input.

If a newer QEMU changes them, take them again the same way. The tests check what any version has: the PCI root, the keyboard controller, the HPET, the RTC, the PL011 UART, and the virtio-mmio slots.
