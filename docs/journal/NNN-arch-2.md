# Page tables of any shape, the page size asked, PCI Express on AArch64, and DMA that does not see the caches

*Journal entry #NNN · K162, K161, K167 and K164, in one branch (`arch-2`), stacked on `memory-7`. Written on TheJat-WSL/ci. Era 28's second wave. K161 was cut by the user (2026-12-02): the parameter now, a kernel with bigger pages later (K205).*

## Why

TheTaaJ runs on two CPUs, and on each of them took things for granted that the next ones break:

- **K162.** Every page table walk was four levels of 512, written out by hand: x86_64 with five-level paging, and RISC-V's Sv39 (three) and Sv57 (five), could not be described.
- **K161.** Programs knew a page was 4096 bytes, in some forty places. AArch64 machines often use 16 or 64 KiB pages; a program built that way would be wrong on them.
- **K167.** On AArch64 the kernel knew only the devices the device tree lists one by one (virtio's). QEMU's `virt` machine, and most AArch64 servers, have a PCI Express bus: no SATA, NVMe, Intel network card or USB controller was reachable there.
- **K164.** Every driver assumed that a device sees what the CPU's caches hold. On a PC it does. On many ARM and RISC-V boards it does not, and a device reads stale memory, or the CPU reads stale cache, unless the driver says when.

## What it is

### K162: page tables of any shape

A `Format` now says its tree's shape as well as its entries:

| Format | Levels | Address bits |
|---|---|---|
| `X86_64`, `AArch64`, `Sv48` | 4 | 48 |
| `X86_64La57`, `Sv57` | 5 | 57 |
| `Sv39` | 3 | 39 |

- `levels()`, `index_bits()` (9 on all of them; AArch64 with 16 KiB pages would have 11), `covers(level)` and `index(address, level)`.
- **Every walk goes from the format's root down**: map, unmap, translate, split, a 2 MiB window, the tables freed. Level 1 is always the last; the root is level `levels()`.
- **A table is a slice** of the format's length, not a fixed array of 512.
- **RISC-V's entries**: valid, read, write, execute, user, global, accessed and dirty, the owner bit in the two bits the OS keeps, the page number at bit 10, and the kind of memory (Svpbmt) for devices.
- **Room for tables that are not a tree**: nothing outside `PageTables` reads an entry or walks a table. A CPU with hashed tables (older PowerPC) implements the same methods instead.

### K161: the page size asked at run time

- **`page_size()`**, call 61, answers the kernel's page size; any program may ask.
- **`abi::PAGE_SIZE` is gone.** No program can build the number in by mistake. `abi::PAGE_SIZE_MIN` (4096) stays, for what must fit in one page when a program is built.
- **Programs ask:**
  - `taaj::page_size()` (asked once, then remembered);
  - libc's `getpagesize`, `sysconf(_SC_PAGESIZE)` and `AT_PAGESZ`;
  - `mmap`, `munmap` and `mprotect`'s rounding;
  - a thread's stack, and its guard's size when asked.
- **Every page-sized 4096 in `user/`** now asks: the allocator, thread stacks, the window and display memory, the crash page, the drivers' register offsets, virtio's guest page size, and the tests.
- **The kernel's page size** is a constant per CPU (4 KiB on both today), and the ELF loader's page is it.

### K167: PCI Express on AArch64

- **The device tree.** A `pci-host-ecam-generic` node gives:
  - the configuration space (ECAM, a MiB a bus), the buses, and its windows (`ranges`: ports, memory below 4 GiB, memory above);
  - whether its devices see the caches (`dma-coherent`, K164).

  An `arm,gic-v2m-frame` node gives the frame that turns a message into an interrupt.
- **Configuration space through ECAM** (`arch/aarch64/pci.rs`), the same `ConfigSpace` the PC's ports implement. `devices.rs` now serves both CPUs.
- **The BARs are placed by the kernel.** Started without firmware, every BAR is 0. Each memory BAR gets a place in a window: below 4 GiB first, above it for a 64-bit BAR when that is full, aligned to its size. A BAR firmware already placed in a window (UEFI's) stays.
- **Interrupts are messages through the GICv2m frame**: a device writes a shared interrupt's number to the frame's register. `message()`, which said "not set up yet", hands out the frame's interrupts (80 to 143 on QEMU), one per device, edge-triggered. MSI and MSI-X both work, as on the PC.
- **The drivers come along:**
  - ahci, nvme, e1000, usb, gpu and audio are built into the AArch64 kernel too;
  - nic and blk drive a transitional virtio device the modern way where there are no port instructions;
  - QEMU's own network card is left off the AArch64 boots (`-nic none`), so each test keeps the machine it had.
- **A UEFI boot's own disk is seen now.** The firmware reads the loader from a virtio-blk-pci disk, which the kernel had no way to reach. It is on the bus now: blk drives it, and init gives it to the installer as `install.disk`, the second disk, as on a PC. The firmware placed its BAR (above 4 GiB), and the kernel keeps that place.
- **Without the GICv2m frame** (a GICv3 machine), PCI devices have no interrupt: their drivers poll, and say so.

```
[pci] PCI Express: configuration space at 0x4010000000, bus 0; device memory coherent with the caches
[irq] v2m frame at 0x8020000: device messages raise interrupts 80 to 143
[nvme] 00:01.0 1b36:0010: registers 0x10000000+0x2000 (BAR 0), 160 KiB DMA at 0x40880000, MSI-X
[nvme] NVMe 1.4 controller at 00:01.0: QEMU NVMe Ctrl; namespace 1, 24576 sectors (12 MiB), blocks of 512 bytes, 128 KiB a command, MSI-X interrupts
```

### K164: DMA that does not see the caches

- **A device knows whether its DMA is coherent:** the tree's `dma-coherent` for a virtio place or the PCI bridge; on a PC, always. A driver asks: `device::COHERENT`, `taaj::device::coherent`.
- **`dma_sync(memory, offset, length, direction)`**, call 62, goes through one `arch::dma_sync` per CPU:
  - on a PC, nothing;
  - on AArch64, `dc cvac` (written back) before the device reads, and `dc civac` (written back and forgotten) around its writing, a cache line at a time, then a barrier.
- **The virtio queue syncs itself** once a driver gives it a hook (`Queue::sync_with`):
  - on submit, each buffer the device reads is written back, each it writes forgotten, then the descriptors and the ring entry, then the index - in that order, so the device never sees an index before what it points to;
  - on take, the used ring and the buffers the device wrote are forgotten before they are read.
- **blk and nic** turn it on when their device is not coherent (`taaj::device::sync_queues`), forgetting all of their DMA memory once first, for the buffers offered before.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K162: where the shape lives | In `Format`, with the entries | A trait per CPU: the walk is the same code for all of them; only numbers differ |
| K161: how far | The parameter: programs ask, the kernel's is a constant per CPU | Running AArch64 at 16 and 64 KiB pages now: most of the kernel changes (frames, tables, heap, big pages, programs' alignment). The user moved it to K205 |
| K161: how programs ask | A call of its own | `system_info`: it needs a handle most programs do not have |
| K161: the guard size by default | "A page", told as the page size when asked | A number in a `const` initialiser: it would be 4096 again |
| K167: BARs without firmware | Placed by the kernel, from the bridge's windows | Asking for firmware (UEFI) on every AArch64 boot: slower tests, and boards without it |
| K167: buses | The first only | Numbering bridges' buses: no firmware has; nothing on QEMU's machine needs it (K207) |
| K167: messages | The GICv2m frame | GICv3's ITS: tables in memory, commands, a device ID per device - a project of its own (K207) |
| K167: QEMU's own card on AArch64 | Off (`-nic none`) | Kept: every AArch64 test would gain a network card it never had, driven or failing |
| K164: who syncs | The driver, through the virtio queue for virtio's | The kernel at every interrupt: it does not know which memory a device touched |
| K164: how a test shows it | A tree without `dma-coherent`, the disk read and written through the syncs | A board that needs it: none here; QEMU's devices see the caches whatever the tree says |

## Bugs met

- **Every PCI driver on AArch64 was "NotFound".** The driver programs were built into the PC's kernel only. They are in both now.
- **nic restarted for ever on a plain AArch64 boot.** QEMU's default card, a transitional virtio-net, became visible with the bus, and nic asked for its I/O ports, which do not exist there. nic and blk now take such a device the modern way, and the boots no longer have the card.
- **ahci found no disk on AArch64.** A port says what it holds (its signature) only once it receives FISes, and firmware switches that on - on a PC, before the kernel starts. With no firmware, every signature read all ones. ahci now gives each port with a device somewhere to receive and asks again (host-tested: a machine whose ports say nothing until asked).
- **K200's AArch64 slowdown** was in `memory-7`; nothing here was slower.

## How I checked it

- **Host:**
  - kernel64, 302 tests, among them:
    - each shape's walk, LA57's and Sv39's index split, RISC-V's entries bit for bit and read back, big pages split and given back in every shape;
    - QEMU's PCI Express node and v2m frame read from its own tree, a small ECAM limiting the buses;
    - ECAM offsets, BARs placed in a window and set.
  - virtio: the queue's syncs, in order.
  - ahci: ports that say nothing until asked.
  - Coverage: kernel64 93.0%, virtio 94.2%, ahci 97.4% (floors 91, 92, 97).
- **New boot tests, all passed:**
  - `aarch64-pci-test`: AHCI, NVMe and a USB stick on xHCI, each the system's disk on AArch64's PCI bus - its size, `disk check`, files read and written, a program loaded, and the host reading back what was written;
  - `aarch64-e1000-test`: an e1000e card on it, through the whole network test;
  - `aarch64-test`'s disk-noncoherent boot: blkcheck's 348 checks through the syncs.
- **Boot tests, all passed:**
  - AArch64: aarch64, aarch64-uefi, aarch64-net, aarch64-pages, aarch64-power, aarch64-screen, aarch64-gui, aarch64-thread;
  - PC: boot64, smp64, pages64, fault64, bigmem64, ahci64, nvme64, usb64, e1000-64, net64, virtio-modern64, audio64, power64, screen64, gui64, thread64, conformance64, tcc64, top64, handles64, kill64;
  - unsafe-check, idl-check.
- **A flake, not this branch:** `e1000-64-tcp-test` once said "the real-time clock was not written (K156)" with twenty boots at once; it passed alone.

## Not done

- **K205: bigger pages and five levels, booted.** An AArch64 kernel with 16 and 64 KiB pages, and a PC with LA57 (which the loader must switch on, before the kernel).
- **K206: non-coherent DMA in the other drivers.** ahci, nvme, e1000, usb, hid, gpu and audio sync nothing yet: on a board whose PCI devices do not see the caches they would be wrong.
- **K207: PCI on AArch64, the rest.** Buses behind bridges, GICv3's ITS (so a `gic-version=3` machine has no PCI interrupts yet: its drivers poll), I/O BARs, and the bus on a machine described by ACPI rather than a device tree (its MCFG table).
- **The shell's two 4096s** (`shell.rs`: the frames shown in MiB, a small test object), left for the desktop lane, whose file it is.

## What I learned

Firmware does more than boot. On a PC every BAR had an address and every SATA port had said what it held before the kernel ran. TheTaaJ had been relying on that without knowing it. Starting an AArch64 machine with no firmware at all showed each of those quiet assumptions one after another.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `top` | memory in MiB, from the page size the kernel answers |

On AArch64, with a disk on NVMe: `make aarch64-pci-test` boots three machines whose disks are on AHCI, NVMe and a USB stick, each on the PCI bus the kernel found in the device tree.

Automated: `cargo test` in `kernel/kernel64/`, `virtio/`, `ahci/`; `make aarch64-pci-test`, `make aarch64-e1000-test`, `make aarch64-test`, `make test64`.
