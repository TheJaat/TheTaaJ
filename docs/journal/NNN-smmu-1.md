# AArch64's IOMMU: an SMMUv3 driver behind the same map/unmap interface (K27)

> **Superseded by `iommu-2`/`iommu-3`; kept for reference; not to merge.** (2026-12-10, the coordinator's decision: the same work was found done and boot-tested on `iommu-2`/`iommu-3`, 2026-12-09. What only this branch had is carried to `iommu-4` or `vtd-ir-2`.)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) eef0ad7 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

Branch `smmu-1`, on `k80-blk-1` (it needs `vtd::Access`, `Tables` and DMA_MAP's read-only mappings from `k80-nvme-2`). MaK-WSL/devices, 2026-12-10. TheKernel: the same branch name.

## Why

On the PC every PCI function is confined by VT-d: it reaches its own DMA memory and what its driver maps for it, and nothing else; DMA_MAP (K80) can map a page read-only. AArch64 had none of this: the call sites were `#[cfg(target_arch = "x86_64")]`, and DMA_MAP answered NotFound, so the drivers always copied. QEMU's `virt` has an Arm SMMUv3 when started with `-machine virt,iommu=smmuv3`, as most Arm servers do.

## Stage 1, not stage 2

Both stages confine a device equally well. Stage 1 was chosen because:

- every SMMUv3 that translates has it. Stage 2 is optional in the architecture; QEMU's model has it only since 8.1, and only with `stage=2` (the default is stage 1);
- its tables are the CPU's own AArch64 format, with AP[2] as the read-only bit DMA_MAP's Access::Read needs;
- one context descriptor per stream costs 64 bytes. With stage 2, VMIDs and the STE's S2 fields would do the same job, and the CPU's hypervisor format would add nothing here.

The SMMU uses 4 KiB granules whatever the kernel's page size: a 16 or 64 KiB kernel page is mapped as 4 or 16 entries (`GRANULE`). Device addresses are 39 bits (T0SZ 25, three levels), as VT-d walks at least. One-to-one mappings above 2^39 are refused.

## What changed

TheKernel:

- `kernel64/src/smmu.rs` (new, in the library, host-tested): what the unit reads and writes.
  - register offsets and IDR fields;
  - `stream_entry` (an STE: valid, Config 0b101 = stage 1 translates and stage 2 is bypassed, one CD, fetched write-back);
  - `context_descriptor` (T0SZ 25, TG0 4K, write-back walks, EPD1, IPS from IDR5.OAS, AA64, R and A = record and abort, ASET, ASID; MAIR attr 0 normal write-back);
  - `page_entry`, `table_entry`, `map_page`, `leaf`, `unmap_page` (AP 0b01 read-write, AP 0b11 read-only, AF set, inner shareable, XN);
  - commands: CFGI_STE, CFGI_ALL, TLBI_NH_ASID, TLBI_NSNH_ALL, CMD_SYNC;
  - queue base and index helpers (the wrap bit), the two-level stream table's configuration and level-1 descriptor (SPLIT 8);
  - `Event::from_words` and its words for the log.
- `kernel64/src/iommu_smmu.rs` (new, the kernel's `iommu` module on AArch64 via `#[path]`), with the same functions as `iommu.rs`: `init`, `attach`, `map_own`, `map`, `unmap`, `enable`, `faults`.
  - `init` uses the unit only if it has stage-1 AArch64 tables, 4 KiB granules, two-level stream tables and coherent walks (COHACC); otherwise it says why it does not and devices reach all of memory, as on a PC without VT-d. It writes the stream table, the command queue (256 entries) and the event queue (128), starts the queues, and runs CFGI_ALL, TLBI_NSNH_ALL and a sync.
  - The stream table has two levels: a bus's 256 STEs (16 KiB) are made when its first function is attached. A linear table for QEMU's 16-bit stream IDs would be 4 MiB in one piece.
  - `attach` gives each PCI function a stream ID (the tree's `iommu-map` of its requester ID), an ASID, a CD and empty tables, plus **the MSI doorbell mapped one to one**: the GICv2m frame and/or the ITS's GITS_TRANSLATER page. Through an SMMU an MSI is a DMA write like any other; without this no device behind it gets an interrupt. The STE's first word, with its valid bit, is written last, then CFGI_STE and a sync.
  - `map` takes device addresses from the same 16 MiB to 4 GiB window as VT-d; Access::Read leaves AP[2] set. `unmap` clears the entries, then runs TLBI_NH_ASID for the function's ASID and waits for the sync before it returns, so the device cannot reach the memory once the handle is closed.
  - `enable` turns on the event-queue and global-error interrupts and SMMUEN, then forgets everything cached.
  - `faults` (from the interrupt, with no unit lock and no allocation) reads each event and logs it like VT-d's lines: `[iommu] refused: 00:02.0 writing 0x1000000 - not allowed there (read-only) (event 0x13)`. It acknowledges an event-queue overflow and any GERROR.
- `devicetree.rs`: `Machine.smmu` ("arm,smmu-v3": registers, and the "eventq" and "gerror" interrupts by name) and `PciHost.iommu_map` with `stream_id(requester)`, parsed like `msi-map`. The test tree `testdata/qemu-virt-smmuv3-gicv3.dtb` comes from QEMU 10.2's `dumpdtb`, cut to its used size.
- `main.rs`: AArch64 calls `iommu::init(&machine)` after the PCI bus is set up and logs what it found (`[iommu] SMMUv3 at 0x9050000: stage-1 tables, 4 KiB pages, 16-bit stream IDs`). After `devices::offer` it calls `iommu::enable()`, turns on the unit's interrupt lines and logs the same "translation on" line as the PC.
- `arch/aarch64/mod.rs`: the interrupt handler sends the SMMU's lines to `iommu::faults` (edge-triggered, left on). `enable_kernel_interrupt` is new.
- `devices.rs` and `device.rs`: the x86-only `cfg`s around `attach`, `map_own`, `map` and `unmap` are gone, so DMA_MAP works on AArch64 through the SMMU. A virtio-mmio device is behind no IOMMU, and `map_own` skips it.
- `programs.rs`: `edu` is built into the AArch64 kernel too.
- `scripts/aarch64-iommu-test.sh` (new): two machines booted at once, `virt,iommu=smmuv3` with GICv2 (v2m) and with GICv3 (ITS). Each has the system disk on NVMe and QEMU's **edu** device (`-device edu,dma_mask=0xffffffff`) on virt's PCIe. edu is QEMU's generic PCI test device and works on any PCI bus, so it is the edu-equivalent test asked for, and the same driver as on the PC; pci-testdev cannot do DMA. The test checks:
  - the SMMU found and translation on;
  - NVMe's MSI-X working, which needs the doorbell mappings;
  - disk check, files read and written;
  - NVMe's lent clients' memory (K80);
  - all of edu's checks;
  - exactly two refusals with the right reasons: "nothing mapped there" after the mapping closed, and "not allowed there (read-only)" for the read-only page.

TheTaaJ:

- `Makefile`: `aarch64-iommu-test`, added to the test64 list.
- `docs/items/era-15.md` (K27), `documentation/09-drivers-and-devices.md`, `documentation/16-security.md`: AArch64's SMMUv3 noted.

## How I checked it

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 340 passed, 6 new:
  - `a_read_only_page_has_ap2_set_and_a_read_write_one_does_not`: map_page and leaf through three levels; AP, AF, SH, XN and AttrIndx in both kinds; remapping flips the bit; unmap leaves 0;
  - `a_stream_entry_points_at_its_context_descriptor_for_stage_1`;
  - `a_context_descriptor_says_its_tables_size_and_asid`;
  - `commands_queues_and_events`: command encodings, queue base, wrap bit and full, the two-level configuration and level-1 descriptor, and event decoding for a write and a read;
  - `the_units_registers_are_read`: the IDR0, IDR1 and IDR5 fields;
  - `qemus_smmu_its_interrupts_and_the_buses_stream_ids` (devicetree): QEMU's own tree with an SMMU, with its registers, edge-triggered eventq and gerror, and `iommu-map` one to one; no SMMU and no stream IDs on a tree without one; a map that moves IDs.
- `make kernel-aarch64` and `make kernel64`: both built, no warnings.
- `bash -n` on `aarch64-iommu-test.sh`.

## Boot tests: for the night

1. `make aarch64-iommu-test` (new): both machines (v2m and ITS) as above; the v2m machine logs that its interrupts are not isolated (Limits), the ITS machine does not.
2. `make aarch64-test`, `aarch64-pci-test`, `aarch64-its-test`: no SMMU there, so one new line, `[iommu] none: devices reach all of memory`, and nothing else changed.
3. `make iommu64-test` (and its ahci and blk variants): the x86 code is unchanged apart from the removed `cfg`s, with the same results.

## Limits

- **Interrupts on GICv2m are not isolated.** Each domain maps the MSI doorbell one to one, or no MSI would get through. GICv3's ITS isolates devices by DeviceID: the ITS looks the writing device's ID up, so a device can raise only the events it was given. GICv2m has no such isolation. A write of any SPI number to the frame's SETSPI raises that SPI, so on a v2m machine a malicious device can inject any of the frame's interrupts, another driver's included. Its DMA is still confined. The kernel says this once at boot when the SMMU runs with v2m: `[iommu] MSIs through GICv2m: a device can raise any of the frame's interrupts, not only its own (an ITS would tell devices apart)`. Closing the gap would need a frame per device, or an ITS.
- One SMMU, and only the PCI bus behind it (virtio-mmio devices are behind none). Stage 2, PRI, ATS and stalls are not used.
- One-to-one mappings must lie below 2^39; a function's own DMA memory above that is refused, and said.

## Bugs

1. **`crate::kprintln!` does not exist in the kernel binary.** The first `make kernel-aarch64` failed with seven E0433 errors. Cause: the macro is `#[macro_use]` from `console.rs` and is used bare; `iommu.rs` writes `kprintln!`. Fix: use it bare. Proof: the next build passed.
2. **Allocation in the fault interrupt (found while writing it).** The first version of `say` built the device's name with `format!`. That allocates, inside an interrupt that may have interrupted the heap's own lock holder. Fix: four `kprintln!` forms with no allocation. Proof: by reading; there is no test for it.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 340 passed, 6 new (smmu.rs's encodings: STE, CD, page and table entries with AP[2] for read-only, commands, queues, events, ID registers; devicetree's SMMU node and `iommu-map` from QEMU's own tree).
- `make kernel-aarch64` and `make kernel64`: both built, no warnings.
- `bash -n` on `aarch64-iommu-test.sh`.

For the night, on this branch as pushed:

1. `make aarch64-iommu-test` (new): the SMMU found and on, NVMe's MSI-X and disk through it, K80's lending, edu's checks, and exactly the two refusals - on GICv2 (v2m) and GICv3 (ITS); on v2m the line saying its interrupts are not isolated, and on the ITS machine not.
2. `make aarch64-test`, `aarch64-pci-test`, `aarch64-its-test`: only the new `[iommu] none` line.
3. `make iommu64-test` and its ahci and blk variants: unchanged.
