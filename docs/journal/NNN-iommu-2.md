# The IOMMU everywhere: AMD-Vi, ARM's SMMUv3, several VT-d units, and the disk drivers on clients' memory (iommu-2: K221, K80's rest)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development ("no night test, develop everything today"): Track E's first branch. K221 is one of the items added that day (docs/items/era-15.md on `spawn-1`); K80's rest is its row's "Left" in era-15.*

## Why

- **K27 confined DMA only on Intel PCs with one VT-d unit.** On an AMD PC, on a PC with two units, and on every ARM machine, a driver - a program in ring 3 - could still point its device at any byte of memory. A microkernel's drivers are only as confined as their devices.
- **K80 gave DMA_MAP, but no driver used it.** Every disk read and write was copied between the client's memory and the driver's DMA buffer: 128 KiB copied per request, and the driver mapping the client's memory just to copy.

## What changed

**One walk for three kinds of page tables** (`kernel64::iotables`, host-tested). VT-d's second-level tables, AMD-Vi's tables and ARM's stage 1 are all 4 levels of 512 eight-byte entries over 4 KiB pages; only an entry's bits differ (`Format::{Vtd, Amd, Arm}`). Map, unmap and translate are written once, against a `Memory` trait the kernel gives the direct map to and the tests give a map of pages.

**The kernel's `iommu` module split in two** (`iommu.rs`, `iommu/{intel,amd,arm}.rs`):
- `iommu.rs` is what all kinds share: each function's domain (its tables, its window for DMA_MAP), `attach`, `map_own`, `map`, `unmap`, `enable`, and the `Unit` trait each kind implements (`claims`, `attach`, `flush`, `enable`, `reserved`).
- **Intel** (`intel.rs`, K27's code moved): several units now, up to 8. A function goes to the unit that names it in the DMAR, else to the one that takes "all the rest"; each unit its own root table and domain numbers; the fault interrupt reads every unit's records. With one unit it takes every function, named or not (QEMU 10 names each, entry 317's bug 1).
- **AMD-Vi** (`amd.rs`, `kernel64::amdvi`): the IVRS (IVHD 10h/11h/40h, the same unit described twice kept once; device entries as ID ranges; IVMD unity ranges mapped one to one, as RMRRs). A 2 MiB device table, every entry "valid, reaching nothing" until attached; a command ring (COMPLETION_WAIT to a word of the kernel's, waited for), INVALIDATE_DEVTAB_ENTRY, INVALIDATE_IOMMU_PAGES per domain, INVALIDATE_IOMMU_ALL when the unit has it; the event log read at each tick.
- **SMMUv3** (`arm.rs`, `kernel64::smmuv3`): found in the device tree ("arm,smmu-v3"), stream IDs through the PCI host's `iommu-map` (`kernel64::devicetree`). A two-level stream table with SPLIT 6, so every table is one page from the ordinary frame allocator (15-bit stream IDs: buses 0-127); one context descriptor per device, its domain the ASID; stage 1 in the CPU's own format; commands with CMD_SYNC waited for; the event queue read at each tick. The interrupt controller's doorbell page (v2m frame, ITS translater) is mapped in every domain: on ARM a device's message is an ordinary write, and goes through the SMMU.
- **Faults said the same way:** `[iommu] refused: BB:DD.F writing|reading|reaching PAGE - why`. AMD-Vi's and the SMMU's queues are read at CPU 0's tick, not by interrupt: the SMMU's interrupt is wired or a message board by board, AMD-Vi's is an MSI of its own PCI function - a tick is soon enough for a report, and costs one register read when there is nothing.
- **AArch64 gets the IOMMU at all:** `devices::offer` attaches, `Device::dma` maps one to one, DMA_MAP works, `enable` after the functions are handed out - the same as the PC.

**DMA_MAP for reading only.** A handle with READ but not WRITE is now mapped for the device to read only (a disk write's data, lent read-only by fs); bit 0 of the address given back says so. A handle with neither is refused as before.

**The disk drivers on the clients' memory (K80's rest).** `block_service::Queued` has `direct` (the device's handle) and `start_at` (a transfer at an address in the device's space). For READ_MANY and WRITE_MANY the service maps the client's memory object for the device and starts the transfer on it; the mapping is closed - the IOMMU flushed - before the answer goes. Without an IOMMU DMA_MAP says NotFound once and every request is copied, as before; a read into memory lent read-only is refused, as the copy's mapping was; a transfer the driver cannot do so (NVMe's part of a block) is copied. Said once on the log: `[block] clients' memory mapped for the device through the IOMMU (K80): no copies`.
- `ahci`: `Disk::begin_at`, one PRD entry at the client's memory.
- `nvme`: `Disk::begin_at`; the slot's part of the PRP list written for each command (`list_for`), and written back to the slot's own pages by the next copied one.
- `blk`: `start_on`, the data descriptor at the client's memory.
- Only for a device that sees the CPUs' caches: an uncached-DMA device (K206) keeps copying through its synced slots.

## How I checked it

- **Host tests:** `kernel64` (iotables in all three formats, the IVRS, the SMMU's entries, commands, queue indexes and events, QEMU 10.2's `virt,iommu=smmuv3` tree read from its own dump - `testdata/qemu-virt-smmuv3.dtb`), `ahci` (27), `nvme` (25): passed.
- **`iommu64-test`** (VT-d, the disk on NVMe), passed: NVMe's driver on the clients' memory, edu's three checks, its write after the mapping closed the only refusal.
- **`iommu64-amd-test`** (new): AMD-Vi with the disk on q35's SATA controller, and on a modern virtio disk, both at once - passed: each driver on the clients' memory, `disk check` all 10, files read and written, edu's three checks, only edu's DMA refused.
- **`aarch64-smmu-test`** (new, `aarch64-pci-test.sh` with SMMU=1): four machines on `virt,iommu=smmuv3` - AHCI behind a root port, NVMe behind a switch, a USB stick on xHCI, a legacy virtio disk - each found the SMMU, switched translation on, passed `disk check`, read and wrote files, with not one refusal; ahci and nvme on the clients' memory. Passed.

## Bugs

1. **A read into memory lent read-only was accepted.** Evidence: the first `iommu64-test` run: `disk check: FAILED - memory it may not write was accepted for a read`, and `[iommu] refused: 00:03.0 writing 0x1000000 - not writable`. Cause: DMA_MAP now maps a READ-only handle for the device to read; the block service started a read on it, and the IOMMU refused the device's writes - right for the machine, wrong for the client, who should have been told BAD_REQUEST at once as the copy path does. Fix: DMA_MAP says, in bit 0 of the address, that the device may only read (`device::dma_map_for`); the service refuses a read into such memory before starting it. Proof: the next `iommu64-test` passed, `disk check` with it.
2. **QEMU 10's AMD-Vi does not translate unless asked.** Evidence: the first `iommu64-amd-test`: edu's own DMA memory worked, but `the device did not read the program's page`, and `disk check: sectors read together differ` - with no fault said. The devices were reaching *physical* address 0x1000000, not the mapped pages: no translation at all. Cause: `-device amd-iommu` has `dma-remap=off` by default in QEMU 10 (`qemu-system-x86_64 -device amd-iommu,help`): emulated devices' DMA passes untranslated. Fix: the test machine is `-device amd-iommu,dma-remap=on`. (A real unit has no such switch. A test that passed with translation silently off would prove nothing - which is why the checks include edu's page and its refused write, which cannot pass untranslated.)
3. **...and switches a device to translated only when told of its entry.** Evidence: with `dma-remap=on`, the same failures, the same silence. Cause: the kernel wrote each device's entry before translation was on, and at `enable` sent INVALIDATE_IOMMU_ALL alone (the unit has it); QEMU moves a device from untranslated to translated when INVALIDATE_DEVTAB_ENTRY names it, not on INVALIDATE_ALL. Fix: `enable` sends INVALIDATE_DEVTAB_ENTRY for every attached device too - right on any unit (the specification asks for it after a DTE changes), not only QEMU's. Proof: the next run, edu's checks passed and the AHCI machine's `disk check` with them.
4. **A legacy virtio disk ignores the IOMMU.** Evidence: on the blk machine, with AMD-Vi translating: `disk check: FAILED - sectors read together differ from sectors read one by one`, while edu, on the same machine, passed. Cause: a virtio device that has not agreed VIRTIO_F_ACCESS_PLATFORM (feature 33) uses physical addresses, IOMMU or not - QEMU's does - so the client's mapping's address (0x1000000...) was taken as memory's, and the disk read into whatever was there. Nothing outside the VM is at risk, but inside it this is memory corruption. Fix: `blk` asks for ACCESS_PLATFORM on a modern disk and gives the device clients' memory only if it was agreed (`Disk::translated`); a legacy disk is copied for, as before. The test's virtio disk is modern with `iommu_platform=on`. Proof: the next run, `disk check: all 10 checks passed` on blk, with `[block] clients' memory mapped`.
5. **QEMU's AMD-Vi page-fault records.** Evidence: edu's one refused write gave 16 records `0x200a000000000020 0x0000000000000000`: the right device (00:04.0) and code (IO_PAGE_FAULT), but address 0, a record per piece of the copy, and no RW flag. Cause: QEMU's, not the kernel's - its records leave the address out. The kernel prints what the unit says; the test for AMD-Vi checks that edu's, and only edu's, DMA was refused, and not the address. (On VT-d the record names the page, and the test checks it.)

## What is still missing

- **Interrupt remapping** on all three (MSIs pass untranslated on the PC; on ARM the doorbell page is every device's, so a device can raise another's SPI through a v2m frame).
- **Several SMMUs,** PCI segments other than 0, stream IDs past bus 127; a device behind an SMMU that is not on the PCI bus (the device tree's `iommus` on a platform device).
- **USB storage and the network drivers** still copy: they are not `block_service` queues; each needs its own `start_at`.
- **edu behind the SMMU:** its driver is not among AArch64's programs (`kernel64/src/programs.rs` lists it for the PC only, and init's launcher did not find it there when it was added to the kernel's list - not followed further tonight). So on ARM the refusal of a write to an unmapped page is not yet shown by a test; the four machines show only that nothing which should pass was refused.
- **Real hardware:** nothing here has run on a real AMD-Vi unit or SMMU; QEMU is all there was.

## Testing note

`iommu64-amd-test`: two q35 machines at once with `-device amd-iommu,dma-remap=on`, the disk on ahci and on blk, edu on each; `iommu-test.sh`'s checks with IOMMU=amd and DISK_ON. `aarch64-smmu-test`: aarch64-pci-test.sh's four machines on `virt,iommu=smmuv3`; any refusal fails the test. The `dma-remap=on` is needed by QEMU 10; QEMU 8 translated without it.
