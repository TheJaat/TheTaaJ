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

## How I checked it

- `cargo test --lib --target x86_64-unknown-linux-gnu` in `kernel/kernel64`: 362 passed, 2 new (`an_io_apic_named_in_a_special_entry`, `interrupt_remapping_encodings`).

## Boot tests: for the night

Nothing yet: part 1 is only encodings, not called.

## Bugs

1. **QEMU's I flag on every page fault.** The first `Event::interrupt()` read the I flag alone, and the existing `a_page_fault_reads_as_qemu_writes_it` (QEMU's own DMA fault, which has I set) failed: "an interrupt with no entry ..." where "nothing mapped there" was right. QEMU's `amdvi_page_fault` ORs `AMDVI_EVENT_IOPF_I` into every page fault. Fix: an interrupt also needs an interrupt's address (0xFEEx_xxxx). Proof: both tests pass.

## Testing note

Host tests, done: `cargo test --lib` in `kernel/kernel64`, 362 passed (2 new: the IVHD's I/O APIC entries; the DTE word, IRTE, message, invalidation command and the interrupt fault). Boot tests: none yet (part 1 is encodings only).
