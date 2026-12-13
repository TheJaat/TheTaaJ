# VT-d's scopes followed through bridges: the graphics unit, RMRRs behind root ports (iommu-3: K27/K221's rest for Intel GPUs)

*Journal entry #436 · MaK-WSL/devices, 2026-12-09 (night). Wave 3 of the user's day of development. **Stacked on `iommu-2`** (TheKernel and TheTaaJ): merge that first.*

## Why

`gfx-intel-1`'s design note named two things the IOMMU must do before any Intel GPU driver: more than one remapping unit (Intel puts the integrated graphics behind a DRHD of its own) and RMRRs (the firmware's "keep this memory mapped for this device": the graphics' stolen memory, the USB controller's legacy keyboard emulation). Looking again at `iommu-2` (not yet merged when that note was written): both are there - several VT-d units, each function to the unit naming it, else the catch-all; RMRRs mapped one to one in the device's domain when it is attached, before translation is switched on. What was left wrong is the scope's **path**: a DMAR names a device behind a bridge by a path from its start bus - (root port 00:1C.0, then device 00.0 on the bus behind it) - and `iommu-2` read only the first step. So an RMRR for a device behind a root port (Thunderbolt controllers and some discrete GPUs have them) was mapped for the root port, a different function, and the device itself found its firmware's memory unmapped - a DMA fault, or a dead device, the moment translation went on. And a unit that names a bridge "and everything below it" (scope type 2) claimed only the bridge.

## What changed

- `kernel64::vtd` (host-tested): a scope is kept as its whole `Path`; `Path::resolve` follows it through the bridges (each step but the last a bridge, its secondary bus the next step's bus); `Dmar::resolve` does it for every unit's scope and every RMRR, and gives a unit that names a bridge as a bridge the buses below it (`Unit::below`, from the bridge's secondary to subordinate bus). Before `resolve`, a path of more than one step is **left out**, never read as its first step. `unit_for` and the Intel unit's `claims` count those buses as named.
- `iommu/intel.rs`: the DMAR resolved at boot with the bridges' bus numbers read from configuration space (header type 1; secondary and subordinate at 0x19 and 0x1A) - as the firmware numbered them, before any driver runs. A unit that takes buses below a bridge says so in its boot line.

## How I checked it

- Host tests (`kernel64` library, `vtd`, 9): a laptop's DMAR as Intel's of the Skylake to Raptor Lake years are laid out - a unit for 00:02.0 alone (the graphics), a catch-all unit (with an IOAPIC scope, which is not a PCI function and is skipped), a unit naming bridge 00:1D.0 as a bridge; RMRRs for the USB controller (00:14.0), the graphics' 64 MiB of stolen memory (00:02.0), and a device behind root port 00:1C.0. Before resolving: the two-step RMRR is not there, and nothing is reserved for 00:1C.0. After: it is reserved for 02:00.0; the graphics goes to its own unit with its stolen memory reserved; everything on buses 3-5 and the bridge itself go to the bridge's unit; 02:00.0 and the USB controller to the catch-all; a path through a function that is not a bridge resolves to nothing. QEMU's one-unit table and the earlier two-unit test unchanged.
- `cargo check` of the kernel: clean.
- Boot: `make iommu64-test iommu64-amd-test` (KVM, under the test lock): both passed. QEMU's q35 with `intel-iommu` has one unit and one-step scopes, so its boot line is the same as before (`[iommu] DMAR: a remapping unit at 0xfed90000, segment 0, for 8 named function(s)`), translation on, and the edu device's write to read-only memory refused (`[iommu] refused: 00:04.0 writing 0x1000000 - not writable (reason 0x05)`) - the multi-hop paths and bridge ranges are proved by the host test, as no QEMU machine has them.
- QEMU's `intel-iommu` cannot show any of this - its DMAR has one unit and no RMRR, every scope one step - so the boot test shows only that nothing changed for it.

## Bugs

1. **A scope's path read as its first step** (iommu-2's, found writing this). Evidence: the laptop test's RMRR for 02:00.0, read by `iommu-2`'s parser, came out as `(0, 0x1C, 0, ...)` - reserved for the root port. Cause: `scopes()` pushed `(start bus, first device, first function)` for every path. Fix: paths kept whole and followed through the bridges; unresolved ones left out. Proof: `a_laptops_units_and_rmrrs_through_bridges`.

## What is still missing

- Devices behind a PCIe-to-PCI bridge DMA with the bridge's requester id (a conventional PCI bus has none of its own): such a device needs the bridge's context entry too. Rare on anything recent; not done.
- Interrupt remapping (not used: MSIs pass untranslated).
- Linux's per-generation quirks for the graphics unit (some generations' graphics remapping is broken and Linux leaves that unit off): to be looked up when a driver for that generation exists.

## Testing note

`make kernel64-test` runs the `vtd` tests; `iommu64-test` and `iommu64-amd-test` boot with QEMU's IOMMUs.
