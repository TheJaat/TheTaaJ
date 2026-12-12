# RISC-V 64, the IOMMU as a PCI function (rv-iommu-2)

*Journal entry #439 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-11. On top of `rv-iommu-1`. Development only: built and host-tested, not booted.*

## Why

`rv-iommu-1`'s Risks said it: QEMU's other form of the RISC-V IOMMU, `riscv-iommu-pci`, was not found. That form puts the IOMMU on the PCI bus, where real RISC-V boards are expected to put it too. The coordinator chose it over LoongArch's second step, because it does not stack on LoongArch's unbooted assumptions. The coordinator added three conditions for an IOMMU that is itself a PCI function:

1. the kernel claims it before any driver can, and it is never handed to a program;
2. it is never placed behind itself;
3. it is set up before any other device's bus mastering goes on - host-tested, if the ordering can be.

Searched first: no branch on either repository had this work (`git log --all --grep`, `git grep` on every origin branch).

## Merge order

On `rv-iommu-1`: merge after it (its journal gives the whole RISC-V stack's order). `arch-loongarch64` is also on `rv-iommu-1`. The two touch different files except `docs/who-does-what.md`, which both add a row to.

## What was done

**The tree** (`devicetree.rs`): QEMU names the PCI form with a child of the PCI host, `riscv,pci-iommu`, whose `reg` is the function's address. That address is kept as `riscv.pci_iommu`, a requester ID. The host's `iommu-map` then leaves the IOMMU's own ID out: `<0 .. 8>`, `<9 .. 0xfff7>`. Test: `qemus_risc_v_iommu_as_a_pci_function_is_found_and_left_out_of_its_own_map`, using QEMU 10.2.1's own tree (`dumpdtb`, kept in `testdata/qemu-virt-riscv-iommu-pci.dtb`).

**`kernel64::riscviommu`**:
- `PCI_CLASS`, 08.06.00: the specification's class for the PCIe form, which QEMU sets (`RISCV_PCI_CLASS_SYSTEM_IOMMU 0x0806`).
- `PCI_REGISTERS_BAR`, BAR 0.
- `is_pci_iommu`.
- `translates(map, own, requester)`: never itself, whatever the map says.
- Test: `the_pci_form_is_known_by_its_class_and_never_translates_itself`.

**`kernel64::pci::Gate`** (condition 3): the three rules, kept apart from any bus so they can be tested.
- A function the kernel keeps is never handed out, and no driver may turn its bus mastering on.
- While a kept IOMMU is not decided, no other function's bus mastering goes on. Decided means translating, or found unusable and left aside.
- With nothing kept, nothing changes.
- Tests:
  - `with_nothing_kept_every_function_is_handed_out_and_may_master`;
  - `a_kept_iommu_is_never_handed_out_and_others_wait_for_it`;
  - `keeping_an_iommu_again_closes_the_gate_until_it_is_decided`.

**In the kernel**:
- `devices.rs`:
  - The gate.
  - `keep_iommu`: the function kept, its BARs placed once, its decoding and its own bus mastering switched on. QEMU's IOMMU reads its tables through its own address space, not the function's bus-master one; a real one needs the bit.
  - `offer` skips a kept function. It does not even size its BARs again: sizing switches decoding off for a moment, under a live IOMMU.
  - `may_master`: a driver asking for bus mastering on a kept function is refused (AccessDenied). Before the IOMMU is decided, the driver waits. It is not refused: init may already be starting drivers while the boot CPU finishes the IOMMU, and a refusal would fail them for good.
- `device.rs`: BUS_MASTER asks `may_master` first.
- `iommu.rs`:
  - The gate opens in `settle` when there is no unit, or none usable.
  - Where there is a unit, it opens at `enable`, after translation is on. This closes the window that had been open between handing devices out and switching translation on. The window was open on every CPU, but the gate binds only where an IOMMU is kept.
  - `init_tree` (RISC-V) takes the IOMMU's own function.
- `iommu/riscv.rs`: `claims` and `attach` say no for the IOMMU's own function (condition 2). It is never attached, so it never gets a context of its own. QEMU's `riscv_iommu_find_as` does the same, by class.
- `boot_riscv64.rs`, `pci_iommu`:
  - When the tree names a PCI IOMMU, its function is found on the bus and its class checked. A function of another class is not taken for one, and is handed out as any other.
  - It is kept, its BAR 0 is placed, and it is set up by the same code as the system-bus form (condition 1). All of this happens right after the bus is numbered, and before any driver exists.
  - Its BAR not placeable: kept all the same, and unused ("not used - why", Track E's policy).
- **`riscv64-pci-test.sh`, `IOMMU=pci`**: `-device riscv-iommu-pci`, first, so that it is 00:01.0. The test checks:
  - the IOMMU's line;
  - "kept by the kernel, not handed to init";
  - that no driver turned its bus mastering on;
  - translation on, and no refusal.

## Bugs

None found by the host tests and builds. A dead-code warning on x86 and AArch64 (`keep_iommu` is used only on RISC-V) was silenced as `allow_message`'s was.

## Risks (known only by booting)

- **Never booted.**
- **Where the BAR lands:** BAR 0 is a 64-bit memory BAR, non-prefetchable (`riscv_iommu_pci_realize`). Its size is QEMU's register block rounded up to a page; the kernel needs at least `reg::SIZE` (4 KiB). The MSI-X table is in the same BAR; it is not used, since faults are read at the tick.
- **00:01.0** only because the test gives the device first. The kernel takes whatever function the tree names.
- **QEMU's IOMMU starts Off** (its `off` property, default true): all DMA refused until the kernel sets Bare, as with the system-bus form.
- **The wait in `may_master`** yields until `enable`. If `enable` were never called with a unit in place, a driver would wait for ever. It is called right after `offer`, on the same path, on every CPU.
- **AMD-Vi** is also class 08.06 on a PC; nothing there changes, since only RISC-V keeps an IOMMU (x86 hands AMD-Vi's function out as before).

## Testing note

- **Host tests:** all 397 of the kernel's pass (392 before; 1 in `devicetree`, 1 in `riscviommu`, 3 in `pci`).
- **Builds:** `make kernel64 kernel-aarch64 kernel-riscv64`, with no new warnings once the dead-code one was fixed; `make unsafe-check`.
- **For the night, once merged:**
  - `IOMMU=pci make riscv64-pci-test` (new);
  - `IOMMU=1 make riscv64-pci-test` and `make riscv64-pci-test` (unchanged in what they check);
  - Track E's IOMMU boots (`iommu64-test`, `iommu64-amd-test`, `aarch64-smmu-test`): `settle` and `enable` now open the gate, which binds nowhere there, and BUS_MASTER asks it first.
