# PCI on AArch64: bridges, messages through GICv3's ITS, and I/O ports; DMA memory uncached for devices that do not see the caches (arch-k207)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. K207, all three parts. Stacked on `dma-noncoherent` (K206, the same file) and `sched-yield`.*

## What was missing

K167 (entry 306) brought PCI Express to AArch64: the host bridge from the device tree, each BAR placed by the kernel in the bridge's windows, and messages through the GICv2m frame. But only the first bus was looked at. A device behind a bridge - a PCI Express root port, a switch - was never seen. A PC's firmware numbers the bridges and opens their windows before the kernel starts. QEMU's `virt` started with `-kernel` has no firmware, so every bridge stays at bus 0 to 0 with its windows shut, and nothing behind it answers.

Most real machines put their devices behind root ports. On QEMU too, a device added with `bus=` a root port is only reached through it.

## What was done

**`pci::assign_bridges`** (`kernel/kernel64/src/pci.rs`, shared by both architectures; used on AArch64):

1. **Bus numbers**, depth first, as firmware gives them. Each bridge (header type 1) gets the bus it is on as its primary, the next number free as its secondary, and, while what is behind it is numbered, the last bus as its subordinate. Then its subordinate is set to the highest number actually given behind it. The latency timer byte is kept. A bridge for which no number is left (the tree's bus-range is used up) stays shut.
2. **What each bridge needs**, from the bottom up: its devices' memory BARs, and its own bridges' windows. A window is a power of two, at least 1 MiB (a bridge's memory window counts in MiB). An empty bridge needs none.
3. **Placing**, from the top down, in the host bridge's first window below 4 GiB. Each bridge's window is placed largest first, aligned to its size. Inside it the BARs and the windows of the bridges behind it are placed, again largest first. All are powers of two, so nothing needs a gap. The bridge's memory base and limit are written, and it is told to pass memory both ways (memory space and bus master): to its devices, and theirs - DMA, MSI writes - upstream.
4. Every memory BAR behind a bridge goes in the bridge's one memory window, below 4 GiB. A 64-bit or prefetchable BAR may live there; the bridge's prefetchable window and its I/O window are left shut (base above limit). I/O BARs are K207's third part.

The first bus's own devices are not placed here. As before, `devices.rs` places them when it sizes each BAR, from what the bridges left of the window.

**AArch64** (`kernel/kernel64/src/arch/aarch64/pci.rs`):

- Configuration space is mapped a bus at a time (a MiB each), as the numbering first touches it (`Numbering`, a `ConfigSpace` that maps on demand), and only at boot. Afterwards a bus never numbered reads as empty, and nothing is mapped from an interrupt or a system call. Before, the first bus's MiB alone was mapped.
- `init` numbers the bridges before anything is placed, and says so: `[pci] PCI Express: configuration space at 0x4010000000, bus 0; 3 bridges numbered, buses 0 to 3, 1 BAR behind them placed; ...`. A machine with no bridges says what it said before.
- `scan` reads every bus numbered, not the first only.

## How it was checked

- **Host tests** (`pci.rs`, the fake bus now knows a bridge has two BARs and its buses and windows from 0x18 on):
  - `bridges_are_numbered_and_given_windows_with_their_devices_inside`: two root ports on bus 0, one with a device and another port behind it, one with nothing. Checked: the bus numbers (0-1-2, 1-2-2, 0-3-3), each window (4 MiB and 1 MiB, inside one another), the BARs inside them largest first, the empty bridge shut, prefetch and I/O windows shut, memory and bus master on, the first bus's device left to the caller (which then gets the window after the bridges'), and a scan finding all seven functions.
  - `bridges_past_the_last_bus_or_the_window_are_left_shut`: a bus-range of two buses (the second bridge gets no number); a window of 512 KiB (too small for a bridge's 1 MiB: shut, its device's BAR counted as dropped).
  - All 328 of the kernel's host tests pass.
- **`aarch64-pci-test`** now puts the AHCI controller behind a root port and the NVMe controller behind a switch behind a root port (three bridges, one inside another); the USB controller stays on the first bus. On each: the kernel's line with its bridges, the controller at its bus (`01:00.0`, `03:00.0`), the system's disk on it, `disk check`, files read and written, a program loaded from it, and what was written read back by the host. Passed. So did `aarch64-noncoherent-test` (the same three, DMA memory uncached), `aarch64-e1000-test` and `aarch64-test`.
- **The same test on the kernel before this** (the test changed, the kernel's two files as they were): failed at once - `[pci] PCI Express: configuration space at 0x4010000000, bus 0; ...` with no bridge, and the AHCI disk behind the root port never seen (`[fs] ready: files in memory`).

## Part 2: device messages through GICv3's ITS

### What was missing

On a GICv2 machine a PCI device's message (MSI, MSI-X) goes to the v2m frame, which raises a shared interrupt (K167). A GICv3 machine has no v2m frame. It has an ITS (Interrupt Translation Service): the device writes an event number to it, and the ITS looks up (device, event) in tables in memory and raises an LPI. An LPI is an interrupt numbered from 8192 whose state is a byte and a bit in tables in memory, not a line. The kernel set none of this up, so on a GICv3 machine `message` returned None and no driver got a message interrupt. Most ARM servers and newer boards are GICv3 with an ITS.

### What was done

- **The device tree** (`devicetree.rs`): `Machine::its`, the ITS's registers (`arm,gic-v3-its`). The PCI bus's `msi-map` is kept too (`PciHost::msi_map`): it says which device ID the ITS knows each requester ID by. `PciHost::device_id` translates one. With no map the two are the same, which is the binding's default and QEMU's map (`<0 &its 0 0x10000>`). A requester ID outside a map gets no messages. That is safer than messages the ITS would drop.
- **Encodings** (`kernel64::gic`, shared and host-tested):
  - the redistributor's LPI registers and the values for its two tables;
  - the ITS's registers;
  - its table and queue registers;
  - the commands MAPD, MAPC, MAPTI, INV, INVALL and SYNC, each laid out as the architecture's specification gives them;
  - `Kind::Lpi`.
- **Set-up at boot** (`arch/aarch64/gic.rs`, `init_its`, only on a GICv3 with a PCI bus):
  1. The GIC must say it has LPIs and the boot CPU's redistributor that it takes them. If a loader already let LPIs in, the ITS is not used: its tables cannot be moved, and they are not ours.
  2. The ITS is switched off and waited for until quiet.
  3. Its device and collection tables are allocated: flat, 4 KiB pages, enough for every 16-bit requester ID. A table register that does not keep what it was told (another page size, no valid bit) means an ITS this kernel does not know, and it is refused.
  4. A command queue of one page is allocated.
  5. The LPIs' configuration table (8 KiB, LPIs 8192 to 16383) and their pending table (64 KiB-aligned) are given to the boot CPU's redistributor, and LPIs are let in there.
  6. The ITS is switched on. Collection 0 is mapped to the boot CPU's redistributor, by address or by processor number as the ITS asks.
  7. All memory is zeroed and written back past the caches, as for a device that does not see them.
  8. Each command is waited for: the ITS's read pointer passes it, with a limit, and a stalled ITS is reported, not waited on for ever.
  The boot log says `[irq] ITS at 0x8080000: device messages raise LPIs 8192 to 16383`, or why the ITS was not used.
- **A message** (`its_message`):
  - The first time a device asks, it gets an interrupt translation table of 32 events (MAPD).
  - Each message then gets the next event and the next LPI. The LPI's configuration byte is set (priority, enabled), then MAPTI, INV and SYNC are sent.
  - The device is given the ITS's TRANSLATER address and the event number.
  - Every LPI goes to the boot CPU, as every shared interrupt already does.
  - Refusals are logged: `[irq] ITS: no message for device ...: why`. The driver then has no message interrupt, as before.
- **The controller's `message`** now takes the function's requester ID (`pci::Address::requester`: bus << 8 | device << 3 | function), since the ITS tells devices apart by it. x86's local APIC ignores it.
- **Dispatch** (`arch/aarch64/mod.rs`): an LPI is passed to its line and counted, and *not* switched off as a shared line is. A message is one event, so it cannot keep interrupting as a raised level would, and one more while its driver is busy is counted by the line. `enable` of an LPI does nothing (`rearm` calls it). `disable` of an LPI clears its configuration byte and sends INVALL. That is only for an LPI nothing handles.

### How it was checked

- **Host tests:** the command and register encodings checked word by word against the specification's layouts (`its_commands_are_encoded_...`, `its_registers_are_read_and_made`); `kind` of an LPI; the ITS and `msi-map` read from QEMU's GICv3 tree, and `device_id` with no map, a map that moves IDs, and one that leaves some out; `Address::requester`. All 332 of the kernel's host tests pass.
- **`aarch64-its-test`** (new, in `make test64`): `aarch64-pci-test.sh` with `GIC=3`.
  - The same three machines as `aarch64-pci-test`, on `virt,gic-version=3`: AHCI behind a root port (MSI, requester 01:00.0), NVMe behind a switch (MSI-X, 03:00.0) and xHCI on bus 0 (MSI-X).
  - Checked: the ITS line in the log, and no message refused. Each driver says its interrupts are messages, then drives the system's disk: its size, `disk check`, files read and written, a program loaded, and the host reading back what was written.
  - A driver whose interrupt never came would stop answering, and that is checked too.
  - Passed on its first run.
- **Unchanged:** `aarch64-pci-test` (GICv2, the v2m frame), `aarch64-test`, `aarch64-e1000-test`, and on x86 `usb64-test` (MSI-X through the local APIC).

### Seen once, not reproduced: aarch64-test's 'modern' boot stopped

In the regression runs for part 2, `aarch64-test` failed once, in its 'modern' boot: "the kernel did not finish within 20 seconds". This was a GICv2 machine with one CPU and no PCI messages, so the path changed here was not on it.
- **What the log showed:** the self-tests ran up to "a thread that never yields was preempted", then `[clock] CPU 0 had no tick for 360 ms` (the host did not run the machine for that long), and nothing more.
- **Where it stopped:** in `sleep(5)` or the 100-thread churn after it.
- **The code read:** the timer's tick-stop and wake code (`timer.rs`'s `on_interrupt`, `stop_ticks`, `resume_ticks`, `wake_by`) loses no wake-up when a deadline has passed. The warning is printed under the console's IrqLock, which keeps interrupts off, so an interrupted thread cannot hold it.
- **Tried again:** `aarch64-test` passed when run again. 48 more boots of the 1-CPU kernel, eight at once, all finished.
- **Open:** if it comes back, the log to compare is that boot's `build/aarch64/modern.log`.

## Part 3: I/O BARs on AArch64

### What was missing

Some PCI devices' registers are I/O ports, not memory: a legacy virtio device's, older network and disk controllers'. A PC reaches ports with `in` and `out`, and allows a driver its ports by a bitmap. AArch64 has no such instructions. A host bridge passes a window of the CPU's memory on as port addresses (QEMU's `virt`: ports 0 to 0xFFFF at 0x3EFF_0000). The kernel dropped every I/O BAR on AArch64, so these devices could not be driven at all. Bridges' I/O windows were left shut.

### What was done

- **Placing** (`pci.rs`, shared): `assign_bridges` takes the host bridge's I/O window too.
  - Each I/O BAR behind a bridge gets a 4 KiB page of ports of its own (`IO_SLOT`), whatever its size (at most 256 ports).
  - Each bridge's I/O window is sized for what is behind it: a power of two, at least 4 KiB, the bridge's granule.
  - Windows are placed largest first as memory ones are. The bridge's I/O base and limit are written (16-bit ports; the upper halves 0), and its command gets I/O space.
  - A bridge with no window open keeps its command as it was.
  - Memory and I/O are placed in two passes over the same items, since one bridge needs both.
- **The first bus's I/O BARs** (`devices.rs`, `arch::pci::place_io_bar`):
  - On AArch64, always moved to a page of their own, even where firmware placed them: firmware packs several devices' ports into one page. Ports below 0x1000 are never given.
  - A BAR behind a bridge keeps the page `assign_bridges` gave it (bug 1 below).
  - On a PC, unchanged: an I/O BAR stays where firmware put it.
- **A driver's ports, as memory** (`ipc::ioports_enable`, `process::map_ports`):
  - On AArch64, allowing a process its ports also maps their pages, uncached, into a 64 KiB area reserved for it on the first call: port `p` is at that area + `p`. The call returns the area's address; on a PC it returns 0 as before.
  - Only allowed pages are mapped. A port on any other page faults, and the process ends, as an `in` of a port not allowed does on a PC.
  - If the program unmapped the area, a new one is made.
- **The user library** (`user/src/lib.rs`): on AArch64, `ioports_enable` keeps that address. `port::in8`/`out8`/`in16`/`out16`/`in32`/`out32` read and write there, volatile. Drivers are written once for both.
- **`blk`**: its legacy (port) path is no longer for PCs only. On AArch64 a transitional virtio disk is still driven the modern way, through memory. A legacy-only one, which has no modern structures, is driven through its ports.

### How it was checked

- **Host test** `io_bars_behind_bridges_get_a_page_each_in_the_bridges_io_windows` (`pci.rs`):
  - a root port with a device (32 ports) and another port with a device (256);
  - a second root port with memory only;
  - checked: each I/O window (0x2000-0x3FFF and 0x3000-0x3FFF), each BAR's page, the commands, the memory-only port's I/O window shut, and what is left of the window;
  - also: with no I/O window, the ports are not placed and counted as dropped.
  All 333 host tests pass.
- **`aarch64-pci-test`** has a fourth machine, `legacy`: a legacy-only virtio disk (`disable-modern=on,disable-legacy=off`) behind a root port.
  - Checked: its ports at 0x1000 (the root port's I/O window, a page of their own), and `blk` driving the disk through them with MSI-X interrupts.
  - Then the same steps as the other three: disk check, files, a program loaded, the host reading back what was written.
  - `aarch64-noncoherent-test` and `aarch64-its-test` run the same script, so the legacy disk is also driven with uncached DMA memory, and with its messages through the ITS.
  - All three passed, and so did `aarch64-test` and, on the PC (whose ports are unchanged), `boot64-test`.

## Bugs

1. **A legacy virtio disk behind a bridge refused its MSI-X vector** (found by the new `legacy` machine, first run).
   - **Evidence:** `[blk] 01:00.0 1af4:1001: ports 0x2000+0x80 (BAR 0), ...`, then `the device would not start: the device refused the MSI-X vector`, again on each restart. The bridge line said its window was placed.
   - **Cause:** the BAR was placed twice. `assign_bridges` put it at 0x1000, inside the root port's I/O window (0x1000-0x1FFF). Then `devices.rs`, sizing each device's BARs, moved every I/O BAR to a page of its own from the host bridge's window, as it must for the first bus, and gave this one 0x2000: outside the bridge's window. The driver's writes went nowhere, and its reads came back as all ones.
   - **Fix:** `place_io_bar` takes the bus. Only the first bus's BARs are moved; one behind a bridge keeps the page `assign_bridges` gave it.
   - **Proof:** the next run: `ports 0x1000+0x80`, `virtio disk at 01:00.0: 24576 sectors ...` and every step of the machine passed.

## What is left

K207, as `lanes.md` gives it (bridges, the ITS, I/O BARs), is done.

Not K207, but found on the way: **AArch64 on a machine ACPI describes.** With `acpi=on` (AAVMF's default) the firmware gives no device tree, and TheTaaJBoot stops (`aarch64-uefi-test` checks that it says so). The PCI bus would come from the MCFG table. So would everything else the device tree gives today: the GIC from the MADT, the timer from the GTDT, the console from the SPCR, PSCI from the FADT. It is proposed as a new item in `who-does-what.md`.


## Part 4: DMA memory uncached for devices that do not see the caches (K206, dma-noncoherent)

This branch carries `dma-noncoherent`'s commits. One merge adds one journal entry, so its entry is here.

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Branch `dma-noncoherent`, stacked on `sched-6`. Era 28's K206 ("non-coherent DMA in every driver"), after K164 (entry 306).*

### Why

On a PC every device sees what the CPUs' caches hold. On many ARM and RISC-V boards it does not: a device reads memory the CPU's writes have not reached yet, or the CPU reads a cached copy of memory the device has since written. K164 (entry 306) made the virtio drivers (`blk`, `nic`) correct there: the kernel knows from the device tree whether a device is coherent (`dma-coherent` on its node, or on the PCI bridge for every PCI device), and the virtio queue syncs the caches around each request (`DMA_SYNC`: `dc cvac` before the device reads, `dc civac` around its writing). The other drivers - ahci, nvme, e1000, usb (xHCI, and usbstorage's buffer), hid, gpu and audio - did nothing: on such a board they would read stale descriptors and data.

### What changed

#### The kernel maps their DMA memory uncached (TheKernel, `device.rs`)

When a driver asks for DMA memory (`op::DMA`; init asks for each device and hands it over) for a device the tree does not call coherent, the memory object is marked `WRITE_THROUGH`, which on AArch64 is ordinary memory that is not cached (memory kind 2, what a screen's pixels already use). Every mapping of the object takes its cache attribute (`process.rs`'s `map_memory`): the driver's, and any other process's it is handed to - usbstorage's view of the sticks' buffer, the display's of the framebuffer. What the CPU writes there goes to memory; what it reads comes from memory.

The frames were just zeroed through the kernel's direct map, which is cached: they are cleaned and invalidated once (`arch::dma_sync`), so no dirty line from the zeroing is left to be written back later over what the device wrote.

The boot log says it, once: `[dma] 69 pages at 0x... for a device that does not see the caches: mapped uncached (K206)`; and the PCI bridge's line now says what follows from it: `devices do NOT see the caches: their DMA memory uncached`.

On a PC nothing changes: every device there is coherent.

#### Why uncached memory, not syncs in each driver

K164's syncs work for virtio's queues because each ring entry is either the CPU's or the device's for a whole request. The other drivers' structures share cache lines between the two. The plainest case is e1000's 16-byte descriptors, four to a 64-byte line: the CPU hands descriptor 3 back (writing its status to 0) while the card writes descriptor 4's "done" bit in the same line. The CPU's write needs the line written back (`dc cvac` or `dc civac`), and writing it back puts the CPU's stale copy of descriptor 4 over the card's write - a lost frame, or a frame taken twice. The same holds for e1000's transmit descriptors (the card writes "done" back into the ones it has sent), and for AHCI's 32-byte command headers, two to a line: the controller writes a finished command's byte count (PRDBC) into its header while the CPU fills the next slot's, with up to eight commands in flight since K9. (NVMe's and xHCI's rings are each written by one side only - submission and transfer rings by the CPU, completion and event rings by the device - and would be safe with syncs.) Syncs would need each driver's shared structures rearranged a cache line apart, and every board's line size checked; one mistake is a fault that comes once in a million transfers on one board.

Uncached memory has no lines to write back. It is what Linux gives such a device (`dma_alloc_coherent` on arm64 maps it non-cacheable, the cacheable alias of the linear map left as it is, with the same clean-and-invalidate first). The cost is speed: copies of disk blocks and frames through uncached memory are slower. No board here needs it yet; correctness comes first, and a later step can map only the rings uncached and sync the data buffers (which never share a line with anything the CPU writes while the device owns them).

K164's virtio syncs stay: on uncached memory they clean nothing and cost a system call per request. A virtio device on a non-coherent node now gets both; taking the syncs out is left for when it is measured.

No driver uses atomic instructions on its DMA memory (checked: ahci, nvme, e1000, usb, hda, virtio crates and the drivers): exclusive and atomic accesses to non-cacheable memory are implementation-defined on Arm.

#### Which drivers, and how each is tested

| Driver | Its DMA memory | Tested not coherent |
|---|---|---|
| ahci, nvme, usb (xHCI and a stick through usbstorage) | uncached | `aarch64-noncoherent-test`: `aarch64-pci-test.sh` with `NONCOHERENT=1` - the three machines, every check of `aarch64-pci-test` (disk check, files read and written, a program loaded, the host reading back what was written) |
| e1000 (82574L, e1000e) | uncached | `aarch64-noncoherent-test`: `net-test.sh` with `NONCOHERENT=1` - niccheck, the wire's count, the driver hung and restarted (keeper's same memory, still uncached), and the cable going nowhere |
| blk, nic (virtio, K164) | uncached, and synced | `aarch64-test`'s `disk-noncoherent` boot, as before |
| hid (virtio-input) | uncached when its node is not coherent | not booted not coherent: its queue is a virtio queue, as blk's |
| gpu (virtio-gpu), audio (HDA) | uncached when not coherent | not booted on AArch64 here (its screen is ramfb; no sound card in its tests); on the PC every device is coherent |

The tree: QEMU writes out the tree it would make (`dumpdtb`), `dtb-without.py` takes `dma-coherent` out of the `pcie@10000000` node, and QEMU is given the copy (`-dtb`). QEMU's devices see the caches whatever the tree says, so the test shows that every driver works on uncached memory and that the kernel reads the tree; it cannot show a stale cache breaking a driver without the change. No board here has devices that do not see the caches.

### How I checked it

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

### Bugs

#### 1. A check that could only fail (the test's own, found before its first run)

- **Evidence:** reading the new lines of `aarch64-pci-test.sh` before running them. The coherent machines were meant to fail if a `[dma]` line appeared, and the first draft wrote this as `logged $machine '^\[dma\] ' && fail ...`.
- **Cause:** `logged` fails by itself when the pattern is *not* found. Every coherent machine, which rightly has no `[dma]` line, would have failed `aarch64-pci-test`.
- **Fix:** a plain `grep -aq` of the log, failing only when the line is there.
- **Proof:** `aarch64-pci-test` passed, with no `[dma]` line in its logs.

### What is still missing

- Only the rings uncached, the data buffers cached and synced: faster, for when a board needs it and it can be measured.
- The tree's `dma-coherent` is read on the device's own node (or the PCI bridge's). The devicetree specification lets a parent bus say it for all its children; QEMU's virt machine has it on the root node as well. A board that says it only on a parent is now treated as not coherent: slower, never wrong.
- K164's syncs on virtio's uncached memory: not needed now; kept until measured.

## Testing note

- `aarch64-pci-test`: AHCI behind a root port, NVMe behind a switch; their buses (`01:00.0`, `03:00.0`) and the kernel's count of bridges are checked.
- `pci.rs`'s host tests `bridges_are_numbered_...` and `bridges_past_the_last_bus_...`.
- `aarch64-its-test` (new): the same machines on a GICv3, every driver's messages through the ITS as LPIs; no message refused.
- `aarch64-pci-test` (and its two variants): a fourth machine, a legacy-only virtio disk behind a root port, driven through I/O ports mapped as memory (ports at 0x1000).
- `pci.rs`'s host test `io_bars_behind_bridges_get_a_page_each_...`.
