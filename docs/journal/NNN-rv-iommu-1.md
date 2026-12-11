# RISC-V 64, the IOMMU: each PCI device's DMA and messages confined (rv-iommu-1)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10 to 12-11. On top of `rv-aia-1`, with Track E's `iommu-4` merged in. Development only: built and host-tested, not booted.*

## Why

`rv-aia-1`'s Risks said it: on RISC-V a PCI device, or its driver, could read or write any memory, and raise any interrupt identity on any hart. The coordinator asked for the RISC-V IOMMU (QEMU 10.2's `riscv,iommu`), built behind the same interface as Track E's VT-d, AMD-Vi and SMMUv3 (`iommu-2` to `iommu-4`), with the DMA_MAP plumbing reused, and with MSI remapping for IMSIC writes.

Searched first: Track E's `kernel64/src/iommu.rs` (the domains, windows, `Unit` trait), `iotables.rs` (one table walk for every kind), `iommu/arm.rs` (the SMMU, a device-tree unit like this one) and `smmuv3.rs` (its host-tested shape). The interface fits: RISC-V's IOMMU is one more `Unit`.

## Merge order

This branch carries Track E's `iommu-2`, `iommu-3` and `iommu-4` (merged in, unchanged; their work, not repeated here). Merge in this order:

1. `hardfloat-1` (the RISC-V stack's base);
2. the ahci branches (`iommu-2` conflicts with them, so the iommu branches go after them);
3. `iommu-2`, `iommu-3`, `iommu-4`;
4. the RISC-V stack: `rv-devices-1`, `rv-devices-2`, `rv-devices-2-debug`, `rv-screen-1`, `rv-disk-1`, `rv-aia-1`, then this one.

The one conflict in the merge was `docs/who-does-what.md`'s table: Track E's row was kept, and this stack's newer rows.

## What was done

**`kernel64::riscviommu`** (new, host-tested, 13 tests): the hardware's shape, as the RISC-V IOMMU specification 1.0 has it.
- The registers and their bits; `capabilities` (version, Sv39x4, Sv48x4, MSI_FLAT, PAS).
- The device directory: two levels, a page of 512 pointers to pages of 64 extended device contexts - 2^15 device IDs (buses 0 to 127, as the SMMU's stream table here). `place(id)`, `directory_entry`.
- A device context: valid, second stage only (`iohgatp`: Sv48x4 or Sv39x4, the domain as GSCID), first stage bare, its MSI page table (flat), the IMSIC's mask and pattern.
- `Files`: the IMSIC's supervisor files as the MSI page table sees them - the mask over a file address's hart and group bits, the pattern, the file's number (the mask's bits, packed). Guest files are left out of the mask.
- The MSI page table's entry (flat mode); the commands (IOTINVAL.GVMA, IODIR.INVAL_DDT, IOFENCE.C with PR and PW); the command queue's index arithmetic; the fault records.
- `reach`: a model of what the IOMMU does with a device's access, for the tests.
- `device_id` and `requester` through the host's `iommu-map`.

**Why the second stage, not the first:** a device's messages are remapped by the MSI page table only when the first stage is bare (QEMU checks for an MSI only then; the specification does the MSI check on the first stage's output). So each domain is a second-stage table, and the first stage is off.

**`iotables`:** a fourth encoding, `Format::Riscv` (the CPU's own Sv39/Sv48 entries, with U, A and D set on a page). A RISC-V entry holds a page number from bit 10, not an address, so the walk now asks `Format::address(entry)`; the other three encodings are unchanged (the same `entry & ADDRESS`). The shared tests now run for all four.

**`iommu.rs`** (Track E's shared code), additions only:
- `Unit::top_pages()` (default 1): RISC-V's second-stage top table is four pages, aligned to 16 KiB.
- `Unit::allow_message()` (default true) and `iommu::allow_message(function, address)`: a device's messages to one interrupt file let through.
- `init_tree` for RISC-V, and `poll` reading RISC-V's fault queue.

**`iommu/riscv.rs`** (new): the unit.
- **`find`:** the version, a second-stage mode and MSI_FLAT required; little-endian; DMA passed through (`ddtp` Bare) while it is set up, as the other kinds' "translation off"; both queues on; everything cached forgotten.
- **`attach`:** the device's context, with its domain's tables and an MSI page table of its own, every entry invalid; then IODIR.INVAL_DDT.
- **`allow_message`:** the entry for that one file made valid, then IOTINVAL.GVMA for its domain.
- **`flush`:** IOTINVAL.GVMA for the domain, then IOFENCE.C (PR, PW).
- **`enable`:** `ddtp` to two levels, checked; everything cached forgotten.
- **`poll`** (CPU 0's tick, like the SMMU's): each fault said in the shared way (`[iommu] refused: ...`); a full queue or a write error said.

**Wiring:**
- The tree finds `riscv,iommu` (`Machine::riscv.iommu`). QEMU's `iommu-map` (an entry of no IDs, then all of them) is read as for the SMMU.
- `boot_riscv64.rs`: the IOMMU is set up after PCI's enumeration, with the IMSIC's files when the AIA will be used. When it translates, one line says how far message isolation goes: a device reaches only its own harts' files, but there any identity.
- `controller.rs`: before `aia::message`, the file is let through for the device. If it cannot be, no message is given (said), not one the IOMMU would refuse.
- `riscv64-pci-test.sh`, `IOMMU=1`: the same machine with `iommu-sys=on`, and the virtio card with `iommu_platform=on`. It checks the IOMMU's line, "translation on", and that nothing was refused.

## The coordinator's conditions

1. **Track E's failure policy, matched** (the SMMU's, `iommu/arm.rs`):
   - A unit this driver cannot use (wrong version, no second stage, no MSI page tables, an IMSIC too big for its tables, big-endian only, `ddtp` or a queue not taking): `Found::Unused(why)` - "not used - why: devices reach all of memory", as the SMMU's.
   - A device it cannot attach (an ID beyond 2^15, no memory, a command refused): `attach` false - "no domain left - it will reach nothing", as for every kind.
   - A command the IOMMU refuses: said, and its queue stops, as the SMMU's.
   - DMA_MAP with no room: refused (NotFound), as everywhere; unchanged.
   - A message whose file cannot be let through: no message given, rather than a file left open.
2. **MSI writes outside a device's own IMSIC files fault**, host-tested (`a_message_goes_only_to_the_devices_own_files`, `a_device_with_no_files_can_raise_nothing`):
   - Another hart's file: its MSI page table entry is invalid - cause 262.
   - Machine-level files, guest files: not an MSI address, and not mapped at the second stage - a guest page fault.
   - A device with messages off: a write to a file is an ordinary write, unmapped.
3. **Device-context and command-queue arithmetic, host-tested:** `a_context_is_the_specifications`, `the_directory_has_two_levels_of_2_to_the_15`, `commands_are_the_specifications`, `the_command_queue_goes_around_and_fills`, `registers_are_written_as_numbers`, `fault_records_are_read`, and QEMU's own tree (`qemus_risc_v_iommu_and_its_iommu_map_are_found`, its `dumpdtb` kept in `testdata`).

## Bugs

None found by the host tests and builds. (One test's expected value was wrong as written: a RISC-V entry's 44-bit page number makes a 56-bit address, not a 60-bit one. The test was fixed, not the code.)

## Risks (known only by booting)

- **Never booted:** everything comes from the specification and QEMU's tree, read, not seen working.
- **Within its own file, any identity:** the IMSIC does not tell writers apart. A device can raise another device's identity on a hart it was given. Closing that needs MRIFs (memory-resident interrupt files), which this does not use. Said at boot.
- **QEMU's reset state:** QEMU's IOMMU starts Off (refusing all DMA). This driver sets it to Bare first. A machine with `iommu-sys=on` and a kernel without this branch has no PCI DMA at all.
- **riscv-iommu-pci** (the IOMMU as a PCI function) is not in the tree, so it is not found. Only the system-bus one (`iommu-sys=on`) is.
- **Its own interrupts** are not used. Faults are read at the tick, as the SMMU's and AMD-Vi's.
- **virtio-pci without ACCESS_PLATFORM** bypasses any IOMMU in QEMU. The test asks for `iommu_platform=on`.

## Testing note

- **Host tests:** all 392 of the kernel's pass (378 after the merge with `iommu-4`; 14 new).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, no new warnings; `make unsafe-check`.
- **For the night, once merged:**
  - `riscv64-test`, and `make riscv64-pci-test` (no IOMMU: unchanged);
  - `IOMMU=1 make riscv64-pci-test` (the IOMMU, NVMe and the network card translated, no refusal);
  - Track E's IOMMU boots, since `iotables`' walk changed for all three formats (in form only): `iommu64-test` (VT-d - there is no `iommu64-vtd-test` target; this is it), `iommu64-amd-test` (AMD-Vi) and `aarch64-smmu-test` (SMMUv3).
