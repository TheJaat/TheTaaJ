# AMD-Vi interrupt remapping (K27)

Branch `amdvi-ir-1`, on `vtd-ir-2` (which has VT-d's remapping and the code that rewrites the I/O APICs and devices' messages, shared by both kinds). MaK-WSL/devices (Track E), 2026-12-10. TheKernel: the same branch name. Built in small pushed parts; this entry grows with them.

## Why

`iommu-2` confines DMA on AMD-Vi machines, but a device's MSI can still name any vector on any CPU. AMD-Vi's interrupt remapping gives every device ID a table of its own, named in its device table entry: an MSI's data names an entry of its sender's table, and only that table - a device raises only the interrupts it was given.

## Part 1: the encodings, host-tested

TheKernel, `amdvi.rs`:

- `Unit.io_apics`: the IVHD's special entries (type 0x48, variety 1) - an I/O APIC's id and the device ID its messages carry (QEMU's: I/O APIC 0 as 00:14.0). An I/O APIC no IVHD names cannot be given entries.
- `interrupt_word(table)`: a device table entry's third word - IV, 256 entries (`INTERRUPT_ENTRIES_LOG2`), the table's address, IntCtl 10b (remapped). INIT, ExtINT, NMI, LINT0, LINT1 are not passed.
- `interrupt_entry(apic, vector)`: the 32-bit IRTE - RemapEn, fixed, physical destination, vector.
- `remapped_message(index)`: an MSI naming entry `index` (data bits 10:0).
- `command::interrupt_table(id)`: INVALIDATE_INTERRUPT_TABLE.
- `Event::interrupt()`: an IO_PAGE_FAULT that was an interrupt. The I flag alone does not say it under QEMU: `amdvi_page_fault` sets I on every page fault (bug 1), so the address must be an interrupt's too (0xFEEx_xxxx).

An I/O APIC's redirection entry gives the index in its vector field. So the kernel will give an I/O APIC's interrupts the entry whose index is their vector: the I/O APIC's EOI (by vector) then still matches.

## Part 2: remapping on AMD-Vi machines

TheKernel:

- `iommu/amd.rs`:
  - Each unit's command ring is a `Ring` in a static by the unit's slot, shared by `Amd` (held by the shared code under its lock) and interrupt remapping, so a driver given an interrupt does not wait on the DMA tables. Lock order: the shared state's, then `REMAP`, then a ring's.
  - `prepare_remapping(io_apics, sources)`: remapping only if `intremap=off` is not set, some IVHD names I/O APICs (taken as the sign the unit remaps: the unit has no switch and no capability bit for it, and QEMU names its I/O APIC only with `intremap=on`), every I/O APIC is named, and every device's ID is one of a unit's. Then every ID's third word is IV with IntCtl 00: its fixed interrupts aborted until it is given a table.
  - `interrupt_entry(io_apic, source, apic, vector)`: the table of the ID the interrupt carries (the I/O APIC's from the IVHD; a device's own, or its bridge alias's - `amdvi::source_id`), made the first time (a page; its third word set). **The entry's index is the vector**: a device's MSI data (bits 10:0) and an I/O APIC's redirection entry (its vector field) are then exactly what they are without remapping. Nothing is rewritten when remapping goes on, and the I/O APIC's EOI by vector still matches; but the entry says the one CPU and vector, and an index the device was not given finds no entry. Two CPUs wanting one vector of one ID: refused (none today - each line has its own vector). The unit is told (INVALIDATE_DEVTAB_ENTRY, INVALIDATE_INTERRUPT_TABLE, a wait) once its commands run; tables made before that are told at `enable`.
  - `attach` keeps an ID's third word (its table), under `REMAP`, when it writes the ID's entry for its DMA domain. Without that, a device attached after its table was made would lose it.
  - `abandon_remapping`: after `prepare_remapping`, if an I/O APIC input could not be given an entry, every third word back to 0 (interrupts passed as before) - otherwise every device's interrupts would be aborted with remapping off.
  - `poll` says a refused interrupt: `[iommu] refused: 00:03.0 an interrupt (0xfee00000) - an interrupt with no entry in its table, or of a kind not passed`.
- `iommu.rs`: the PC's remapping calls (`prepare_remapping`, `interrupt_entry`, `start_remapping`, `io_apic_source`, `abandon_remapping`, `remapped_message`, `rewrites_io_apics`) go to VT-d's or AMD-Vi's, whichever units are in use.
- `arch/x86_64/platform.rs` (`remap_interrupts`): on AMD-Vi the I/O APIC inputs get entries and are left as they are (nothing masked or rewritten); a failure after the preparation abandons it.
- `arch/x86_64/apic.rs` (`route`): on AMD-Vi, an entry first, then the redirection entry written as without remapping.
- `arch/x86_64/controller.rs` (`message`): the message from `iommu::remapped_message` - VT-d's remappable one, or AMD-Vi's ordinary one.
- `vtd.rs`: `Refusal::NoUnit` says "no VT-d unit in use".
- `amdvi.rs`: `source_id` (host-tested).
- `scripts/iommu-test.sh`: the AMD-Vi runs are `amd-iommu,dma-remap=on,intremap=on` with `kernel-irqchip=split`, and want the "interrupt remapping on" line too. QEMU (only QEMU) starts with them under TCG and KVM.

## Limits

- **Not confirmed by the hardware, and not claimed (part 3).** The unit has no bit saying it remaps interrupts (VT-d's GSTS.IRES has no AMD-Vi counterpart), and a unit that does not remap ignores IV. Since the indices are the vectors, interrupts arrive either way - so arrival proves nothing.
- One table page (256 entries) per device ID; INIT, NMI, ExtINT and LINT from devices are not passed.
- xAPIC destinations only (no x2APIC / GA format).
- `intremap64-test` is VT-d's only; AMD-Vi's remapping is booted by `iommu64-amd-test`.

## Part 3: no claim the hardware cannot back

The coordinator (2026-12-10): a log line saying "remapping on" when the isolation may be absent is a false security claim. Two ways were offered: (a) check at boot - an entry whose vector differs from the message's, the interrupt seen on the remapped vector - or (b) say the tables are set up and not confirmed.

(a) is not possible in general. The kernel would need an interrupt it can raise through the unit at will, from a device ID it controls. The PC has none: the unit's own event interrupt is not remapped, an I/O APIC input cannot be asserted by software, and a device that raises an MSI on command (QEMU's edu) is a test device, not on real machines. (Inside a test with edu it could be done; that would confirm QEMU, not the machine the kernel runs on.)

So (b):

- `iommu::remapping_confirmed()`: true only for VT-d, whose GSTS.IRES `start_remapping` waited for.
- `main.rs`: with AMD-Vi the line is `[iommu] interrupt tables set up; remapping not confirmed by the hardware: a device's message may still raise any interrupt (N I/O APIC input(s) given entries)`. The "interrupt remapping on: each device raises only its own interrupts" line is VT-d's alone.
- `iommu-test.sh`: the AMD-Vi runs want the "not confirmed" line and fail if "interrupt remapping on" appears.
- K27's row says the same.

## How I checked it

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 362 passed, 2 new (`an_io_apic_named_in_a_special_entry`, `interrupt_remapping_encodings`, which also checks `source_id` and that an AMD-Vi message is the ordinary one).
- `cargo check --release` of the kernel for x86_64 and AArch64 (embedded programs replaced by empty files): clean.
- `bash -n` on `iommu-test.sh`; QEMU starts with `-machine q35,kernel-irqchip=split -device amd-iommu,dma-remap=on,intremap=on` under TCG and KVM (no TheTaaJ boot).
- QEMU's IVRS with `intremap=on` names I/O APIC 0 as 00:14.0 in a 0x48 entry (QEMU's `build_amd_iommu`, only when interrupt remapping is supported) - the test's table is that entry.

## Boot tests: for the night

1. `make iommu64-amd-test` (both halves, ahci and blk): the "interrupt tables set up; remapping not confirmed by the hardware" line, and no "interrupt remapping on"; the disk, edu and their MSIs as before; edu's one refusal and no interrupt refused.
2. `make iommu64-test`, `intremap64-test`: VT-d as on `vtd-ir-2`.
3. `make boot64-test`, `smp64-test`: no IOMMU, no change.

## Bugs

1. **QEMU's I flag on every page fault.** The first `Event::interrupt()` read the I flag alone, and the existing `a_page_fault_reads_as_qemu_writes_it` (QEMU's own DMA fault, which has I set) failed: "an interrupt with no entry ..." where "nothing mapped there" was right. QEMU's `amdvi_page_fault` ORs `AMDVI_EVENT_IOPF_I` into every page fault. Fix: an interrupt also needs an interrupt's address (0xFEEx_xxxx). Proof: both tests pass.

## Testing note

Host tests and builds, done: `cargo test --lib` in `kernel/kernel64`, 362 passed (2 new: the IVHD's I/O APIC entries; the DTE word, IRTE, message, invalidation command, the interrupt fault and the source's ID); `cargo check --release` of the kernel for x86_64 and AArch64, clean; `bash -n` on `iommu-test.sh`; QEMU starts with `amd-iommu,intremap=on` and `kernel-irqchip=split` (TCG and KVM).

For the night, on this branch as pushed:

1. `make iommu64-amd-test`: the "tables set up; not confirmed" line, no "remapping on"; everything as before; no interrupt refused.
2. `make iommu64-test`, `intremap64-test`: as on `vtd-ir-2`.
3. `make boot64-test`, `smp64-test`: unchanged.
