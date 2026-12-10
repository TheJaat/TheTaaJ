# VT-d interrupt remapping: a device raises only its own interrupts (K27)

Branch `vtd-ir-1`, on `smmu-1`. Its kernel changes are x86-only; it is stacked so that the two IOMMU branches' edits to `main.rs` and `iommu.rs` merge in one order. MaK-WSL/devices, 2026-12-10. TheKernel: the same branch name.

## Why

With VT-d translating DMA, a device can no longer write memory it was not given, but it can still raise interrupts that are not its own. An MSI is a write to 0xFEEx_xxxx, and the unit passes it on as an interrupt: the address names any CPU and the data any vector. So a malicious or broken device can raise another device's vector, the timer's or the IPI vectors. smmu-1's GICv2m has the same gap (its journal's Limits). VT-d's interrupt remapping closes it:

- every message names only an entry in the unit's table;
- the entry holds the vector and the CPU, and the requester id that may use it (SVT 01, all 16 bits compared);
- a message from another device naming that entry is refused (fault 0x26);
- an old-style (compatibility-format) message is blocked (fault 0x25), because CFI is left clear.

## What changed

TheKernel:

- `vtd.rs` (host-tested):
  - DMAR:
    - the flags' INTR_REMAP bit (`Dmar.remaps_interrupts`);
    - each unit's I/O APIC scopes (type 3), as `(id, requester id)` in `Unit.io_apics`. QEMU names I/O APIC 0 as ff:00.0.
  - Registers:
    - the queue's head, tail and address, and IRTA;
    - the GCMD/GSTS bits QIE, IRE, SIRTP and CFI;
    - ECAP.QI and ECAP.IR.
  - Encodings:
    - `interrupt_entry` (IRTE: present, remapped, fixed, physical, xAPIC destination at DST 15:8, edge or level, SID with SVT 01 and SQ 00);
    - `interrupt_table` (IRTA, 256 entries);
    - `remapped_message` (index at address bits 19:5 and 2, format bit 4, SHV 0, data 0);
    - `remapped_redirection` (I/O APIC RTE: format bit 48, index at 63:49 and 11, vector, polarity, trigger and mask kept);
    - `queue::{context_all, iotlb_all, interrupt_entries, wait, tail}`.
  - Faults: reasons 0x20 to 0x27 have their words, and `Fault.interrupt` is the entry index (FI 63:48).
- `iommu.rs`:
  - `prepare_remapping(io_apic_ids)` checks that:
    - `intremap=off` is not set;
    - ECAP has IR and QI;
    - the DMAR names every I/O APIC.

    Then it turns on queued invalidation, gives the unit an empty table (SIRTP) and invalidates its interrupt-entry cache. On any `Err`, nothing else has changed.
  - `interrupt_entry(source, apic, vector, level)` writes an entry (present bit last) and invalidates. An identical entry is reused, so a driver that starts again does not use up the table.
  - `start_remapping` sets IRE with CFI clear.
  - `remapping()`, `io_apic_source(id)`, and `intremap_off()` (the command line's `intremap=off`).
  - Once queued invalidation is on, `invalidate` uses the queue (context-cache global, IOTLB global, then a wait). The register interface may not be used then.
  - `faults` logs interrupt faults with their source and entry: `[iommu] refused: 00:03.0 an interrupt through entry 4 - an interrupt entry for another source (reason 0x26)`, or for 0x25 `... an interrupt - a compatibility-format interrupt, blocked`.
- `arch/x86_64/platform.rs`: `remap_interrupts()`, at boot, with interrupts still off and before any device has been given a message.
  - It readies the unit, then gives every I/O APIC input routed so far (keyboard, mouse, COM1) an entry.
  - It then masks those inputs, turns remapping on and rewrites them in the remappable format, masked or not as before.
  - If anything fails before the switch, everything stays as it was and the reason is logged. If the switch itself fails, the inputs are unmasked again in the old format.
- `arch/x86_64/apic.rs`:
  - `IoApic` keeps its MADT id.
  - `routed()` reads back the old-format inputs; `mask_input` and `write_remapped` are new.
  - With remapping on, `route` (used by later `wire_isa` lines such as the SCI) takes an entry first. With no entry, the input stays off and the log says so.
- `arch/x86_64/controller.rs`: with remapping on, `message` (every MSI and MSI-X entry, devices.rs) takes an entry for that vector, that CPU and the device's requester id, and returns the remappable message. With no entry it returns None, and the device gets no message.
- `main.rs`:
  - The PC calls `remap_interrupts` right after the IOMMU is found, and logs `[iommu] interrupt remapping on: each device raises only its own interrupts (N I/O APIC input(s) remapped)` or `... not used - why: a device's message may raise any interrupt`.
  - `intremap=off` is read from the command line.
- `scripts/iommu-test.sh`:
  - The q35 now uses `intel-iommu,intremap=on,eim=off` with `kernel-irqchip=split`, which QEMU needs for remapping under KVM and which TCG ignores. Both were checked to start under TCG and KVM (QEMU only, no TheTaaJ boot).
  - It wants the "interrupt remapping on" line, with NVMe's MSI-X still working and exactly the two refusals.
  - This covers all three variants (nvme, ahci, blk).

TheTaaJ:

- `Makefile`: `intremap64-test`, added to the test64 list. It runs boot64-uefi-test's boot and checks, then 20, 2 and 1 CPUs as smp64-test does, on a q35 with `intel-iommu,intremap=on,eim=off`. Each run must have the remapping line and no refusal. This shows that ordinary interrupts (keyboard, serial, the disk's MSI-X on every CPU) still arrive.
- `docs/items/era-15.md` (K27), `documentation/09-drivers-and-devices.md`, `documentation/16-security.md`.

## How I checked it

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 345 passed, 5 new:
  - `qemus_unit_with_interrupt_remapping_names_its_io_apic`: I/O APIC 0 as ff:00.0; the flag read; not taken for a PCI scope;
  - `an_interrupt_entry_names_its_cpu_vector_and_one_source`: every IRTE field, edge and level, IRTA;
  - `remappable_messages_and_redirections_carry_the_index`, including index bit 15;
  - `queued_invalidation_descriptors`, with the tail wrapping;
  - `an_interrupt_remapping_fault_says_its_entry`: reasons 0x26 and 0x25, and a DMA fault with no entry.
- `make kernel64` and `make kernel-aarch64`: both built, no warnings.
- `bash -n` on `iommu-test.sh`.
- QEMU (only QEMU, no TheTaaJ boot) starts with `-machine q35,kernel-irqchip=split -device intel-iommu,intremap=on,eim=off` under both TCG and KVM.

## Boot tests: for the night

1. `make iommu64-test`, `iommu-ahci64-test`, `iommu-blk64-test`: the remapping line; disk, edu and MSI-X as before; exactly two refusals (no interrupt refused).
2. `make intremap64-test` (new): boot64-uefi's checks and 20, 2 and 1 CPUs on a q35 with remapping on, with no refusal.
3. `make boot64-test`, `smp64-test`: no IOMMU there, so no change. The q35 boots without `intel-iommu` (ahci64, nvme64): `[iommu] none` as before.
4. For diagnosing only, not a test: `intremap=off` on a remapping q35's command line gives the "not used - intremap=off on the command line" line.

## Limits

- The entries are verified by the full requester id. A conventional PCI device behind a PCIe-to-PCI bridge reaches the unit with the bridge's id (or a bus-wide alias). Its messages would then be refused. QEMU's test devices are all on the root bus or on PCIe ports. Real machines with such bridges would need SVT 10 (bus range) for those devices: not done.
- One unit only, as for translation. xAPIC destinations only (EIME 0, `eim=off`): CPUs with APIC ids above 255 cannot be named. The kernel does not use x2APIC ids for devices today.
- When remapping turns on, an edge on a masked I/O APIC input is lost. This happens once at boot, with interrupts still off, before any driver runs.
- 256 entries. TheTaaJ has 48 device lines plus a few I/O APIC inputs.
- No test yet of a device trying another's entry (fault 0x26). edu's DMA could write such a message, but only safely when remapping is known to be on; that is for a later edu step.

## Bugs

1. **`crate::kprintln!` again.** The first x86 build failed with E0433 in `apic.rs` and `controller.rs`. It was the same mistake as smmu-1's bug 1: the macro is `#[macro_use]` and is used bare. Fixed the same way; proof: the next build passed.
2. **A test literal missing the new field.** `cargo test` did not compile because `Fault { .. }` in the old test lacked `interrupt`. Fix: `interrupt: None`, which is also what the test means: a DMA fault has no entry.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 345 passed, 5 new (DMAR I/O APIC scope and flag, IRTE, remappable MSI and RTE, queued-invalidation descriptors, interrupt faults).
- `make kernel64` and `make kernel-aarch64`: both built, no warnings.
- `bash -n` on `iommu-test.sh`; QEMU starts with `intremap=on,eim=off` and `kernel-irqchip=split` under TCG and KVM (no TheTaaJ boot).

For the night, on this branch as pushed:

1. `make iommu64-test`, `iommu-ahci64-test`, `iommu-blk64-test`: the remapping line, everything as before, exactly two refusals.
2. `make intremap64-test` (new): boot64-uefi's checks and 20, 2 and 1 CPUs with remapping on, with no refusal.
3. `make boot64-test`, `smp64-test`: unchanged.
