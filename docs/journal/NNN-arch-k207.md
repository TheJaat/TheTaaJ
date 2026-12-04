# PCI on AArch64 behind bridges: the kernel numbers them and opens their windows (arch-k207)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. K207's first part. Stacked on `dma-noncoherent` (K206, the same file) and `sched-yield`.*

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

## What is left of K207

- Messages through GICv3's ITS (a GICv3 machine without a v2m frame).
- I/O BARs through a bridge's I/O window.
- The bus on a machine ACPI describes (MCFG) instead of a device tree.

## Testing note

- `aarch64-pci-test`: AHCI behind a root port, NVMe behind a switch; their buses (`01:00.0`, `03:00.0`) and the kernel's count of bridges are checked.
- `pci.rs`'s host tests `bridges_are_numbered_...` and `bridges_past_the_last_bus_...`.
