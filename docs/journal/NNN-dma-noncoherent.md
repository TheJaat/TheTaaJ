# DMA memory uncached for devices that do not see the caches (dma-noncoherent)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Branch `dma-noncoherent`, stacked on `sched-6`. Era 28's K206 ("non-coherent DMA in every driver"), after K164 (entry 306).*

## Why

On a PC every device sees what the CPUs' caches hold. On many ARM and RISC-V boards it does not: a device reads memory the CPU's writes have not reached yet, or the CPU reads a cached copy of memory the device has since written. K164 (entry 306) made the virtio drivers (`blk`, `nic`) correct there: the kernel knows from the device tree whether a device is coherent (`dma-coherent` on its node, or on the PCI bridge for every PCI device), and the virtio queue syncs the caches around each request (`DMA_SYNC`: `dc cvac` before the device reads, `dc civac` around its writing). The other drivers - ahci, nvme, e1000, usb (xHCI, and usbstorage's buffer), hid, gpu and audio - did nothing: on such a board they would read stale descriptors and data.

## What changed

### The kernel maps their DMA memory uncached (TheKernel, `device.rs`)

When a driver asks for DMA memory (`op::DMA`; init asks for each device and hands it over) for a device the tree does not call coherent, the memory object is marked `WRITE_THROUGH`, which on AArch64 is ordinary memory that is not cached (memory kind 2, what a screen's pixels already use). Every mapping of the object takes its cache attribute (`process.rs`'s `map_memory`): the driver's, and any other process's it is handed to - usbstorage's view of the sticks' buffer, the display's of the framebuffer. What the CPU writes there goes to memory; what it reads comes from memory.

The frames were just zeroed through the kernel's direct map, which is cached: they are cleaned and invalidated once (`arch::dma_sync`), so no dirty line from the zeroing is left to be written back later over what the device wrote.

The boot log says it, once: `[dma] 69 pages at 0x... for a device that does not see the caches: mapped uncached (K206)`; and the PCI bridge's line now says what follows from it: `devices do NOT see the caches: their DMA memory uncached`.

On a PC nothing changes: every device there is coherent.

### Why uncached memory, not syncs in each driver

K164's syncs work for virtio's queues because each ring entry is either the CPU's or the device's for a whole request. The other drivers' structures share cache lines between the two. The plainest case is e1000's 16-byte descriptors, four to a 64-byte line: the CPU hands descriptor 3 back (writing its status to 0) while the card writes descriptor 4's "done" bit in the same line. The CPU's write needs the line written back (`dc cvac` or `dc civac`), and writing it back puts the CPU's stale copy of descriptor 4 over the card's write - a lost frame, or a frame taken twice. The same holds for e1000's transmit descriptors (the card writes "done" back into the ones it has sent), and for AHCI's 32-byte command headers, two to a line: the controller writes a finished command's byte count (PRDBC) into its header while the CPU fills the next slot's, with up to eight commands in flight since K9. (NVMe's and xHCI's rings are each written by one side only - submission and transfer rings by the CPU, completion and event rings by the device - and would be safe with syncs.) Syncs would need each driver's shared structures rearranged a cache line apart, and every board's line size checked; one mistake is a fault that comes once in a million transfers on one board.

Uncached memory has no lines to write back. It is what Linux gives such a device (`dma_alloc_coherent` on arm64 maps it non-cacheable, the cacheable alias of the linear map left as it is, with the same clean-and-invalidate first). The cost is speed: copies of disk blocks and frames through uncached memory are slower. No board here needs it yet; correctness comes first, and a later step can map only the rings uncached and sync the data buffers (which never share a line with anything the CPU writes while the device owns them).

K164's virtio syncs stay: on uncached memory they clean nothing and cost a system call per request. A virtio device on a non-coherent node now gets both; taking the syncs out is left for when it is measured.

No driver uses atomic instructions on its DMA memory (checked: ahci, nvme, e1000, usb, hda, virtio crates and the drivers): exclusive and atomic accesses to non-cacheable memory are implementation-defined on Arm.

### Which drivers, and how each is tested

| Driver | Its DMA memory | Tested not coherent |
|---|---|---|
| ahci, nvme, usb (xHCI and a stick through usbstorage) | uncached | `aarch64-noncoherent-test`: `aarch64-pci-test.sh` with `NONCOHERENT=1` - the three machines, every check of `aarch64-pci-test` (disk check, files read and written, a program loaded, the host reading back what was written) |
| e1000 (82574L, e1000e) | uncached | `aarch64-noncoherent-test`: `net-test.sh` with `NONCOHERENT=1` - niccheck, the wire's count, the driver hung and restarted (keeper's same memory, still uncached), and the cable going nowhere |
| blk, nic (virtio, K164) | uncached, and synced | `aarch64-test`'s `disk-noncoherent` boot, as before |
| hid (virtio-input) | uncached when its node is not coherent | not booted not coherent: its queue is a virtio queue, as blk's |
| gpu (virtio-gpu), audio (HDA) | uncached when not coherent | not booted on AArch64 here (its screen is ramfb; no sound card in its tests); on the PC every device is coherent |

The tree: QEMU writes out the tree it would make (`dumpdtb`), `dtb-without.py` takes `dma-coherent` out of the `pcie@10000000` node, and QEMU is given the copy (`-dtb`). QEMU's devices see the caches whatever the tree says, so the test shows that every driver works on uncached memory and that the kernel reads the tree; it cannot show a stale cache breaking a driver without the change. No board here has devices that do not see the caches.

## How I checked it

- **`aarch64-noncoherent-test`** (new, in `make test64`) passed. Each of its machines said the bridge was not coherent (`[pci] ... devices do NOT see the caches: their DMA memory uncached`) and mapped its driver's memory uncached:
  - ahci: 257 pages;
  - nvme: 284 pages;
  - usb (the xHCI controller's): 69 pages;
  - e1000: 26 pages.

  Every check of the coherent tests passed on them:
  - ahci, nvme and usb each drove the system's disk: disk check, files read and written, a program loaded, and the host read back what was written;
  - e1000's niccheck: `1173 checks, all passed`, the wire's count agreeing, the driver hung and restarted, and the cable going nowhere.
- **The coherent runs, unchanged:** `aarch64-pci-test` and `aarch64-e1000-test` passed. The bridge said `device memory coherent with the caches`, and no `[dma]` line appeared: `aarch64-pci-test.sh` now fails if one does.
- **`aarch64-test`** passed, including the `disk-noncoherent` boot (virtio, K164's syncs on memory that is now uncached as well).
- **`smp64-test`** passed (the PC: `device.rs` builds there too, and nothing changes).
- **The whole `make test64`** was then run.

What this cannot show: QEMU's devices see the caches whatever the tree says, so no boot here can show a stale cache breaking a driver without the change. The tests show that the kernel reads the tree, that the memory is mapped uncached, and that every driver works on it. The mapping itself goes through the same `WRITE_THROUGH` -> memory kind 2 path as a screen's pixels, which the screen tests check on every run.

## Bugs

### 1. A check that could only fail (the test's own, found before its first run)

- **Evidence:** reading the new lines of `aarch64-pci-test.sh` before running them. The coherent machines were meant to fail if a `[dma]` line appeared, and the first draft wrote this as `logged $machine '^\[dma\] ' && fail ...`.
- **Cause:** `logged` fails by itself when the pattern is *not* found. Every coherent machine, which rightly has no `[dma]` line, would have failed `aarch64-pci-test`.
- **Fix:** a plain `grep -aq` of the log, failing only when the line is there.
- **Proof:** `aarch64-pci-test` passed, with no `[dma]` line in its logs.

## What is still missing

- Only the rings uncached, the data buffers cached and synced: faster, for when a board needs it and it can be measured.
- The tree's `dma-coherent` is read on the device's own node (or the PCI bridge's). The devicetree specification lets a parent bus say it for all its children; QEMU's virt machine has it on the root node as well. A board that says it only on a parent is now treated as not coherent: slower, never wrong.
- K164's syncs on virtio's uncached memory: not needed now; kept until measured.
