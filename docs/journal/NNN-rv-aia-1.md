# RISC-V 64, the AIA: device messages for PCI (rv-aia-1)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `rv-disk-1` (and so on `hardfloat-1`). Development only: built and host-tested, not booted.*

## Why

The coordinator asked what RISC-V still lacks next to AArch64. Searched first:
- **Already there:** several harts (HSM), the timer (Sstc or the SBI), pokes between harts (the SBI's IPIs), and PCI's enumeration and BARs (AArch64's `pci.rs`, shared). Network cards on virtio-mmio are already handed to init.
- **Missing:** interrupts for PCI devices.
  - TheTaaJ's PCI drivers use only messages (MSI/MSI-X; `devices.rs`: "no pin interrupts"), and RISC-V's `message()` returned None.
  - So NVMe, AHCI, e1000, xHCI and virtio-pci had no interrupts on RISC-V.
  - On RISC-V, messages go to an IMSIC, part of the AIA (Advanced Interrupt Architecture), which the kernel did not drive.

## What was done

**`kernel64::riscv64::aia`** (new, host-tested, 3 tests). The numbers:
- the CSRs (`siselect`, `sireg`, `stopei`) and the IMSIC's indirect registers;
- an identity's enable or pending register and bit (RV64's even-numbered registers);
- `stopei`'s identity;
- a hart's file address from its index, with guest files and groups;
- the APLIC's registers, its source modes, and its MSI target encoding.

**`devicetree.rs`:**
- **The supervisor's IMSIC** (`Imsic`) is the one whose `interrupts-extended` raises cause 9. Each CPU gets its file by its controller's phandle, as the PLIC's contexts are found. The tree's `riscv,num-ids` and the index bits are kept.
- **The APLIC** (`Aplic`) is the one whose `msi-parent` is that IMSIC.
- **Ssaia:** whether the first CPU says it has the extension.
- **Two-cell interrupts:** a device's `interrupts` in two cells (an APLIC's: the source and its kind) are understood.
- **Host test** `a_risc_v_machine_with_the_aia`: QEMU's layout, both privilege levels, CPUs listed out of order.

**`arch/riscv64/aia.rs`** (new): the kernel's driver.
- **`init`:**
  - The APLIC is turned off; every source is set inactive; then the APLIC is turned on in MSI mode.
  - The boot hart's file is set up: nothing pending, every identity enabled, threshold 0, delivering.
- **`init_here`:** each other hart's file the same way (smp.rs).
- **`wired(source, edge)`:**
  - A source gets its mode (an edge or a level) only when a driver is set up for it, from the tree's description. If the mode does not stay (the firmware did not delegate the source to this domain), the line is refused with a message.
  - It gets an identity of its own and is sent to the boot hart's file, off until its driver waits.
- **`message(cpu)`:** an identity and a device line. The address is that CPU's file, the data the identity.
- **`rearm(source)`:** the source is turned on again (`setienum`). For a level, `setipnum` makes it pending again if it is still raised (the AIA specification's 4.9.2).
- **`claim_all`:**
  - every identity waiting is claimed through `stopei`;
  - a message's identity wakes its line;
  - a wired line's is turned off at the APLIC first, as the PLIC's are;
  - an identity no line holds is counted and dropped.

**`controller.rs`, `mod.rs`, `smp.rs`:**
- The AIA is used when the tree has both parts and the CPU has Ssaia; otherwise the PLIC, as before.
- The boot line names whichever is used: `[irq] PLIC: ...` or `[irq] AIA (APLIC and IMSIC): ...`.
- Each hart is started with its IMSIC file, or its PLIC context.

**`riscv64-pci-test.sh`** (`make riscv64-pci-test`, asked for by name only) boots `virt,aia=aplic-imsic` with `-cpu rv64,ssaia=true,smaia=true`, and:
- the RISC-V disk on NVMe behind a root port;
- a virtio-net-pci card;
- the serial port, through the APLIC.

It checks the AIA's line, the prompt, `primes 50` and `cat welcome` from the NVMe disk, and the card's "link up". It also checks that no identity arrived for no line and that no source was refused.

`riscv64-test` keeps booting the PLIC's machine, so both ways are tested.

## The coordinator's conditions

1. **Identities are handed out per device, like x86's vectors.**
   - Each identity goes to one device line, which only the device's handle reaches.
   - Device lines are never taken back (interrupts.rs), so identities are never reused, and the case "a freed identity disabled before reuse" does not arise.
   - Each file lets every identity in, so that a message never needs a CSR written on another hart. An identity no line holds is dropped and counted.
   - **If lines are ever freed:** the identity must first be turned off on every hart (each hart's `eie`, by a poke), then reused.
2. **APLIC lines get MSI mode only for lines the tree names.**
   - Every source starts inactive.
   - A source is given a mode only by `wired`, which is called with the numbers the tree gives: the serial port, the virtio-mmio devices.
3. **No AIA in the tree means the PLIC.**
   - The PLIC path is unchanged, and `riscv64-test` boots it.
   - The AIA needs the supervisor IMSIC, its APLIC and Ssaia together.
   - A tree with an AIA but no Ssaia, and no PLIC, says why and has no device interrupts. It does not fault on CSRs the CPU lacks.
4. **The IOMMU:** see Risks.

## Bugs

None found by the host tests and builds.

## Risks (known only by booting)

- **No IOMMU on RISC-V here: PCI devices' DMA is not isolated on RISC-V yet.** A PCI device, or its driver, can make the device read or write any memory, as on a PC without VT-d. On x86 this is K27 (VT-d), and on AArch64 the SMMU's item.
  - A device can also raise any identity by writing to an IMSIC file. Nothing stops this without an IOMMU (or the IMSIC's own interrupt remapping).
  - QEMU has had the RISC-V IOMMU (`riscv-iommu-pci`) since 9.x. Driving it is an item for later.
- **Never booted:** everything here comes from the AIA specification and QEMU's device tree layout, read, not seen working.
  - **OpenSBI's part** may differ: delegating the sources to the supervisor's domain, and setting the supervisor's MSI address (`smsiaddrcfg`). A source it did not delegate is refused, with a message.
- **The CPU's extensions:** QEMU's default `rv64` CPU may not say Ssaia; the test asks for it. A machine whose tree lists the AIA but whose CPU lacks Ssaia falls back to the PLIC, or has no device interrupts if there is none.
- **All on the boot hart:** every wired line goes to the boot hart, as with the PLIC. Messages go to the CPU the driver asks for.
- **One group:** several sockets (IMSIC groups) are handled by the address formula (host-tested), but QEMU's single-socket layout is the only one written out in a test.

## Testing note

- **Host tests:** all 361 of the kernel's pass, among them 6 for RISC-V's tree and the AIA's numbers.
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`; `make unsafe-check`.
- **For the night, once merged:**
  - `riscv64-test` (the PLIC's way, unchanged);
  - `make riscv64-pci-test` (the AIA, NVMe and the network card on PCI).
