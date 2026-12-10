# VT-d interrupt remapping, per unit: a device raises only its own interrupts (K27)

Branch `vtd-ir-2`, on `iommu-3`. MaK-WSL/devices (Track E), 2026-12-10. TheKernel: the same branch name.

`vtd-ir-1` (on `smmu-1`, pushed earlier the same day) did this for one VT-d unit, on a base that `iommu-2`/`iommu-3` had already replaced (several units, AMD-Vi, the SMMUv3, all boot-tested on 2026-12-09). The coordinator's decision (2026-12-10): `iommu-2` -> `iommu-3` are the base, `vtd-ir-1` is redone here, per unit. `vtd-ir-1`, `smmu-1`, `k80-nvme-1`, `k80-nvme-2`, `k80-ahci-1` and `k80-blk-1` are kept for reference and not to be merged; each journal says so at its top, and `docs/who-does-what.md` (MaK-WSL's devices row) lists them.

## Why

With VT-d translating DMA, a device can no longer write memory it was not given, but it can still raise interrupts that are not its own. An MSI is a write to 0xFEEx_xxxx, and a unit passes it on as an interrupt: the address names any CPU and the data any vector. So a broken or hostile device can raise another device's vector, the timer's or the IPI vectors. Interrupt remapping closes that:

- every message names only an entry in a unit's table;
- the entry holds the vector and the CPU, and the requester id that may use it (SVT 01, all 16 bits compared) - or, for a function behind a bridge to conventional PCI, the bus range its messages can come from (SVT 10);
- a message from another device naming that entry is refused (fault 0x26);
- an old-style (compatibility-format) message is blocked (fault 0x25): CFI is left clear.

## What changed

TheKernel:

- `vtd.rs` (host-tested; from `vtd-ir-1`, merged with `iommu-3`'s scope paths and bridges):
  - the DMAR's INTR_REMAP flag (`Dmar.remaps_interrupts`) and each unit's I/O APIC scopes (type 3) as `(id, requester id)` in `Unit.io_apics` (QEMU names I/O APIC 0 as ff:00.0);
  - the registers: the invalidation queue's tail and address, IRTA; GCMD/GSTS's QIE, IRE, SIRTP and CFI; ECAP.QI and ECAP.IR;
  - the encodings: `interrupt_entry` (IRTE), `interrupt_table` (IRTA, 256 entries), `remapped_message`, `remapped_redirection`, `queue::{context_all, iotlb_all, interrupt_entries, wait, tail}`;
  - the fault words for reasons 0x20 to 0x27, and `Fault.interrupt`, the entry index (FI 63:48).
  - `iommu-3` moved `Access`, `Tables`, `map_page` and `leaf` to `iotables`; they are not brought back.
- `pci.rs` (host-tested, from `vtd-ir-1`): `interrupt_source`, the walk up through the bridges - Express ports pass the function's own id; a PCIe-to-PCI bridge makes the alias (secondary bus, 00.0), the outermost alias winning as in Linux's `pci_for_each_dma_alias`; a reverse or conventional bridge lends its own id; `Err` with the reason when it cannot decide (a bus no bridge leads to, a bridge of a kind it does not know, a loop).
- `vtd.rs`'s new `remap` module (host-tested), the per-unit decisions kept out of the registers so several units can be tested on the host (QEMU has one): `claim` (named, all the rest, or not), `unit_of_io_apic`, `unit_of_device` (a source's function: its own, or an alias's first bus, 00.0), `check` (all or none: `Refusal::{NoUnit, CannotRemap, NoQueue, IoApicUnnamed, DeviceWithoutUnit}`) and `switch_all` (units switched on in order; if one does not, those before it are switched off again).
- `iommu/intel.rs` - new here, the per-unit part, using `vtd::remap` for every decision:
  - Each unit's remapping state is a `Remap` in a static (`REMAP`) by the unit's slot: its registers, its scope (the same `claim` rule as its DMA), its I/O APICs, its invalidation queue, its table and the entries given. It is kept out of `Intel`, which the shared code holds under its own lock, so a driver asking for an interrupt entry does not wait on the DMA tables. Lock order: the shared state's, then `REMAP`, never the other way (`Intel::invalidate` takes `REMAP` under the shared lock; nothing under `REMAP` takes the shared one).
  - `prepare_remapping(io_apic_ids, sources)`: remapping is used only if `intremap=off` is not set, every unit in use has ECAP.IR and ECAP.QI, every I/O APIC is named by some unit's scope, and every PCI function has a unit (its source's function claimed - by name, by a bridge's buses, or by the "all the rest" unit). Otherwise it says which and why (`[iommu] the unit at 0x... cannot remap interrupts`, `no unit's DMAR scope names I/O APIC 2`, `0x0300: no unit translates it`) and remapping stays off on every unit. Then each unit gets its queue (QIE), its empty table (SIRTP) and a first interrupt-entry invalidation.
  - `interrupt_entry(io_apic, source, apic, vector, level)`: the entry goes in the table of the unit the interrupt passes through - for an I/O APIC input, the unit whose scope names that I/O APIC; for a device, the unit that translates it (for an alias, the function the alias names: the bridge's secondary bus, 00.0). An identical entry is reused, so a driver started again does not use up the table.
  - `start_remapping`: IRE with CFI clear on every unit; all or none - if one does not switch, the ones that did are switched off again.
  - `Intel::invalidate` uses the unit's queue once it is on (context-cache global, IOTLB global, a wait): the registers may not be used then.
  - `faults_of` says interrupt faults with their source and entry: `[iommu] refused: 00:03.0 an interrupt through entry 4 - ... (reason 0x26)`, or for 0x25 `... an interrupt - a compatibility-format interrupt, blocked`.
- `iommu.rs`: re-exports the remapping functions on the PC; the header says interrupt remapping is VT-d's, per unit.
- `arch/x86_64/platform.rs` (`remap_interrupts`, from `vtd-ir-1`): every PCI function's source by the walk (any it cannot decide: off for the whole machine, the function and reason logged); then `prepare_remapping`; then every I/O APIC input routed so far gets an entry in its I/O APIC's unit; the inputs are masked, remapping switched on, the inputs rewritten in the remappable format, masked or not as before. On a failure before the switch nothing changes; if the switch fails, the inputs go back as they were.
- `arch/x86_64/apic.rs` (from `vtd-ir-1`): `IoApic` keeps its MADT id; `routed`, `mask_input`, `write_remapped`; `route` takes an entry (in its own I/O APIC's unit) with remapping on.
- `arch/x86_64/controller.rs` (from `vtd-ir-1`): `message` takes an entry for the device's source, in its unit's table, and returns the remappable message; with none, no message.
- `main.rs`: after the IOMMU's lines, on the PC, `remap_interrupts` and `[iommu] interrupt remapping on: each device raises only its own interrupts (N I/O APIC input(s) remapped)` or `... not used - why: a device's message may raise any interrupt`. On an AMD-Vi machine the reason is `no VT-d unit in use (AMD-Vi's is not used yet)`. `intremap=off` is read from the command line (before the IOMMU is set up: `report` runs first).
- `scripts/iommu-test.sh`: the VT-d q35 is `intel-iommu,intremap=on,eim=off` with `kernel-irqchip=split` (QEMU's remapping under KVM needs it; TCG ignores it), and the VT-d runs want the "interrupt remapping on" line. The AMD-Vi runs are unchanged.

TheTaaJ:

- `Makefile`: `intremap64-test` (from `vtd-ir-1`), in the test64 list: boot64-uefi-test's boot and checks, a boot with the disk behind QEMU's `pcie-pci-bridge` (its messages carry the bridge's alias, its entries check a bus range), then 20, 2 and 1 CPUs, all on a remapping q35; each wants the remapping line and no refusal.
- `docs/items/era-15.md` (K27), `documentation/09-drivers-and-devices.md`, `documentation/16-security.md`, `docs/who-does-what.md` (MaK-WSL's devices row: this branch, and the superseded ones).

## The DMA_MAP read-only ABI

The coordinator's decision: `iommu-2`'s form (bit 0 of the address DMA_MAP returns says the mapping is read-only, `device::dma_map_for`) wins over the `DMA_READ_ONLY` flag of `k80-nvme-2`. Every origin branch searched (`git grep` for `DMA_READ_ONLY` and `dma_map_read_only`, TheTaaJ and TheKernel): the flag is used only on `k80-nvme-2`, `k80-ahci-1`, `k80-blk-1`, `smmu-1` and `vtd-ir-1` (abi, kernel `device.rs`, `user/src/device.rs`, the `edu`, `nvme`, `ahci` and `blk` drivers, their journals and era-15) - all superseded. `iommu-3`, and so this branch, has only `iommu-2`'s form. Nothing to port.

## How I checked it

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 360 passed (`vtd-ir-1`'s 9 among them: the alias walk's four, the DMAR's I/O APIC scope and flag, IRTE, remappable message and redirection, queue descriptors, interrupt faults). New: `several_units_each_get_their_own_sources` - three fake units (one with a named NVMe and a bridge's buses, one for all the rest naming I/O APIC 0, one naming I/O APIC 1): each device, alias and I/O APIC goes to the right unit; one unit without IR (or without QI) refuses remapping for all; an I/O APIC no unit names, a device no unit translates, no unit at all - each refused; `switch_all` with the third unit refusing leaves none on.
- `cargo check --release` of the kernel for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat` (the user programs it embeds replaced by empty files, as only the kernel's own code was being checked): no errors, no warnings. A deliberate type error in `iommu/intel.rs` was reported, so the check does reach the new code.
- `bash -n` on `iommu-test.sh`.
- The per-unit choice and the all-or-none switch are host-tested with several fake units (above); only the register writes around them are not.

## Boot tests: for the night

1. `make iommu64-test`: the VT-d runs want the remapping line; disk, edu and MSI-X as before; no interrupt refused.
2. `make iommu64-amd-test`: unchanged (the "not used - no VT-d unit in use" line).
3. `make intremap64-test` (new): boot64-uefi's checks, the disk behind `pcie-pci-bridge` (SVT 10), and 20, 2 and 1 CPUs, remapping on, nothing refused.
4. `make boot64-test`, `smp64-test`: no IOMMU there, so no change.
5. Not yet run anywhere: a machine with two VT-d units (QEMU has one). The tables per unit are exercised only with one.

## Limits

- QEMU's q35 has one VT-d unit, so several units' tables are not boot-tested; the choice of unit and the all-or-none switch are host-tested with three fake units.
- Functions behind a bridge to conventional PCI are checked by bus range (SVT 10), not exactly: those on the same conventional bus could use each other's entries, as they could reach each other on the bus anyway.
- A second root bus has a bus no bridge leads to: remapping stays off there, and the log says so. Reading the root buses from ACPI would allow it: a later step.
- xAPIC destinations only (EIME 0): APIC ids above 255 cannot be named.
- When remapping turns on, an edge on a masked I/O APIC input is lost - once, at boot, interrupts still off, before any driver runs.
- 256 entries per unit.
- AMD-Vi's interrupt remapping: not done (the next item after `iommu-4`).

## Bugs

1. **The patch's `main.rs` taken whole.** Resolving `vtd-ir-1`'s patch on `iommu-3`, a `git checkout --theirs` on `main.rs` took `vtd-ir-1`'s whole file (based on `smmu-1`), which would have lost `iommu-3`'s `report_iommu` and its AArch64 `init_tree`. Seen at once in `git diff --stat` (64 lines changed where 20 were expected); `main.rs` restored from `iommu-3` and the two changes made by hand. Proof: the diff now has only the remapping call and `intremap=off`.
2. **Duplicated work (the process bug that made this branch).** `vtd-ir-1`, `smmu-1` and an AMD-Vi driver (never pushed) were written on 2026-12-10 without searching origin's other branches; `iommu-2`/`iommu-3` already had several units, AMD-Vi and the SMMUv3. Found when a search was done before AMD-Vi; work stopped and reported. Fix: search every branch before starting any item (now a standing rule for Track E). The superseded branches are kept, marked, not merged.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night", so that `docs/testing-notes.md` has it. The day's rule: develop only, tests at night - no boot of this branch has run.

Host tests and builds, done:

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 360 passed (several fake units: assignment, all-or-none refusals, the switch rolled back; the DMAR's I/O APIC scope and flag, IRTE with SVT 01 and 10, remappable MSI and RTE, queue descriptors, interrupt faults, the bridge alias walk).
- `cargo check --release` of the kernel for x86_64 and AArch64: no errors, no warnings.
- `bash -n` on `iommu-test.sh`.

For the night, on this branch as pushed:

1. `make iommu64-test`: the remapping line on the VT-d runs; everything as before; no interrupt refused.
2. `make iommu64-amd-test`: unchanged.
3. `make intremap64-test` (new): boot64-uefi's checks, the bridge boot (SVT 10), 20, 2 and 1 CPUs; nothing refused.
4. `make boot64-test`, `smp64-test`: unchanged.
