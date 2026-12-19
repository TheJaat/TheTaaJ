# A function no IOMMU unit claims is said, not silently left untranslated (iommu-unclaimed-1, K27)

*Journal entry #1008 · MaK-WSL/devices, 2026-12-18. On `main` (TheKernel de6d596). TheKernel: kernel64/src/iommu.rs.*

## Why

The task was K27's remaining part, "several units" (`docs/lanes.md`'s row says "Left: several units, AMD-Vi, the SMMU"). Reading main shows all three are built and merged:
- several VT-d units, at most 8 (`iommu/intel.rs`): each with its own root table, domain numbers, fault records and invalidation; a function goes to the unit whose DMAR scope names it, or to the INCLUDE_PCI_ALL one, with bridges' bus ranges (`below`);
- per-unit interrupt remapping (vtd-ir-2, entry 623);
- AMD-Vi (`iommu/amd.rs`, amdvi-ir-1, entry 624) and the SMMUv3 (`iommu/arm.rs`).

The lanes row is stale. The item row in era-15.md says so already. Correcting the row is left for the user, with the other row edits held for them.

One gap remained in what "several units" means. On a machine with units in use, a function that no unit claims got `attach` → true, silently, and its DMA was not translated. That happens on a PC whose DMAR has no catch-all unit and doesn't name the function, with a unit that couldn't be started, or past the eighth. Everything else the IOMMU doesn't confine is said on the log; this wasn't.

## What changed (TheKernel)

- `iommu::attach`: when units are in use but none claims the function, the kernel now says so, once per function: `[iommu] 00:02.0: in no remapping unit's scope - its DMA is not translated (it may reach all of memory)`. `State::unclaimed` keeps which have been said, so a restarted driver's hand-out doesn't say it again.
- **Not refused:** firmware leaves out a function no unit sits in front of, and its device must still work. The log makes the gap visible instead.
- **Unchanged:** with one unit (QEMU's), every function is claimed (`all` is forced, entry 317's bug 1), so `iommu64-test`'s boots print nothing new. With no IOMMU at all, nothing is said, as before.

## Bugs

1. **A device's DMA could be untranslated with nothing said.**
   - *Evidence:* read in `attach`: `best.filter(.. != Claim::No) else { return true }`, with no log at that path or at its caller (devices.rs:170).
   - *Cause:* the no-claim case was treated as the no-IOMMU case.
   - *Fix:* said once per function.
   - *Proof:* by reading, and `cargo check`. QEMU's one unit claims everything, so no boot here shows the line.

## Tests

- `cargo check`: x86_64 clean (the one warning, `set_energy_saving`, is main's); AArch64 clean.
- `iommu.rs` is in the kernel binary, not the host-tested library, so there's no host test of the path. The DMAR parsing and scope rules it relies on are host-tested in `kernel64::vtd` already.

## What is still missing

- **A boot with two units.** QEMU's `intel-iommu` is one unit for the whole machine, and it can't model a second DRHD or a function outside every scope. That path is for the real PC (K3).
- **The lanes row's correction:** K27's "Left" is done. Held for the user with the other row edits.

## The goals

- **Security, said plainly:** a device the IOMMU doesn't confine is named on the log, never left unconfined quietly.

## Testing note

Tonight, with the batch: `iommu64-test` (one unit: no new line expected), `boot64-test`, `intremap64-test`. QEMU can't show two units or an unclaimed function; that waits for the real PC.
