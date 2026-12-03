# The serial port's own interrupt, a queue per CPU, and an IOMMU (K22, K79, K27, K80)

*Journal entry #317 · MaK-WSL/sched, 2026-12-03. The user's list of 2026-12-03: the fourth branch, after `boot-3`, on which it is stacked.*

## Why

Four things the devices lane had left:
- **K22, the PC's serial port written by its interrupt.** Programs' output waits in the kernel's queue and goes to COM1 from the idle loop and the timer tick (entry 263). Both write byte by byte, each waiting until the port can take the next: a CPU stands still for the line, 87 µs a byte at 115200 baud. A 16550 says when its FIFO is empty - an interrupt - and takes 16 bytes at once.
- **K79, several interrupt vectors and queues per device.** A device had one interrupt for good: MSI-X entry 0, always on the boot CPU. NVMe is made for a queue per CPU, each with its own vector (K10 left it at one queue with 8 commands).
- **K27, an IOMMU.** A driver is a program in ring 3, confined by the kernel - but its device can write any byte of memory, and the driver chooses the address. K77 switches a dead driver's DMA off; nothing confined a live one.
- **K80, DMA into a program's own memory.** A driver copies everything through the one contiguous region init gave its device. With an IOMMU the kernel can map a program's own pages for the device - scattered in memory, one run in the device's addresses - and take them back.

## What changed

### K22: COM1 written by its transmit interrupt (x86)

- The kernel routes ISA IRQ 4 (COM1, wherever the MADT says it arrives) to a vector of its own, `SERIAL_VECTOR` 0x22, on the boot CPU, and says so: "[irq] COM1 on GSI 4: programs' output written as its transmitter asks (K22)".
- **While programs' output waits, the port's transmit interrupt is on** (`console::kick`, from `write_later` and the tick). Each interrupt finds the FIFO empty and puts the next bytes in (up to 16, "\n" as "\r\n") without waiting (`transmit_ready`, `arch::console_fill`); with the queue empty, the interrupt goes off.
- **The idle loop and the tick no longer write** once the interrupt is routed (`console::transmit_by_interrupt`): they only waited on the line for what the interrupt writes without waiting. The kernel's own messages are still written at once, as before - they are few, and a panic must reach the line.
- **A lost interrupt is asked for again.** IRQ 4 is an edge: one lost would leave the queue standing. A tick that finds the transmitter empty, bytes waiting and no interrupt since the last tick turns the interrupt off and on, which makes the 16550 raise it again. An interrupt that comes while the FIFO still has bytes (two asks crossing) writes nothing: more would overrun it.
- **A boot self-test** queues a line as a program's and waits for the interrupts to write it: "[selftest] serial: 78 bytes by 7 transmit interrupts in 0 ticks; 0 lost ones asked again".
- `wire_isa` refuses IRQs 1, 4 and 12: the kernel's own.
- AArch64 is unchanged: the PL011's one interrupt line is the `serial` driver's, receiving; the tick writes there (entry 263).

### K79: several MSI-X vectors per device, NVMe with a queue per CPU

- **INTERRUPT takes an entry** (`abi::device::interrupt(kind, index)`): `interrupt(MSIX, n)` is the device's MSI-X entry n, a line of its own. A device keeps every line it was given, for good, as it kept its one. MSI stays one line; a device in memory (AArch64) has the tree's one.
- **Entry n is raised on CPU n** (round the CPUs there are): `InterruptController::message(cpu)`, the local APIC id from `smp::apic_id_of`. The kernel says where each extra entry's message goes: "[pci] 00:04.0: MSI-X entry 1, a line of its own, message to 0xfee01000". AArch64's v2m messages still all go to the boot CPU.
- **48 device lines** instead of 16 (vectors 0x30..0x60), for a few devices' queues.
- **The `nvme` crate** makes up to `QUEUES_MAX` (4) I/O queue pairs (`Disk::start_queues`): it tells the controller how many first (SET FEATURES, "number of queues") and makes as many as it allows; queue q's completion queue raises vector q % vectors. The more pairs are at the end of the DMA memory, a page for each SQ and CQ (`layout::MORE_QUEUES`; init's memory for nvme grew by those 6 pages). Slot n's commands go to queue n % queues; `poll` looks at each queue in turn, starting after the last that answered. A reset makes them all again. Commands sent start to finish (`transfer`, `flush`) use the first.
- **The driver** asks for MSI-X entries 1-3 besides 0, as many as the controller's table and the doorbells given have room for, and waits on all of them (`Registers::pause`, `Queued::more_interrupts`). The block service waits on every interrupt a driver has (`wait_for_news`). The boot line says "8 at once in 4 queue(s)".
- **The simulator** knows SET FEATURES and several queues; four new host tests: four queues each with its page and vector, eight reads spread and landing in their slots; fewer vectors than queues; the controller deciding how many (two; refusing SET FEATURES: one; one asked for: no SET FEATURES); a reset making all four again.

### K27: the IOMMU (Intel VT-d)

- **`kernel64::vtd`** (host-tested): the DMAR table (remapping units, their scopes, RMRRs), the registers and their bits, root, context and second-level entries, fault records, and `Window`, the free runs of a device's own addresses.
- **`iommu.rs`** (the PC): at boot, the DMAR is read; a machine with one remapping unit for every function (QEMU's, many PCs) gets a root table and translation set up, still off: "[iommu] VT-d 1.0 at 0xfed90000: 4-level tables, 65536 domains". More units, or none: devices reach all of memory as before, and the log says so.
- **Every function gets a domain of its own** as it is handed to init (`devices::offer` -> `iommu::attach`): a context entry and its own page tables, empty, with any RMRR memory the firmware names for it mapped one to one.
- **Then translation goes on**, its fault interrupt to the boot CPU (`IOMMU_VECTOR` 0x23): "[iommu] translation on: each device reaches only the memory given to it".
- **A device's DMA memory** (`Device::dma`, abi::device::DMA) is mapped for it one to one as init asks for it: the address a driver is told is still the physical one, so no driver changed.
- **A refused DMA is said**: "[iommu] refused: 00:04.0 writing 0x1000000 - not writable (reason 0x05)", each fault record read and cleared.
- Every table change is followed by invalidating the context cache and the IOTLB (global, waiting for writes in flight to drain).

### K80: DMA into a program's own memory

- **`abi::device::DMA_MAP`** (`taaj::device::dma_map`): a memory object the driver holds with WRITE - plain memory, not a pager's, not a device's, not sealed - mapped for its device at an address of the device's own, below 2^bits (32 for a 32-bit device), from a window of 16 MiB..4 GiB that the device's own DMA memory is kept out of. Returned: a handle, and that address.
- **While the handle is open** the object is held (its frames stay put) and counted as a writable mapping (it cannot be sealed). **Closed**, the pages are taken out of the device's tables and the IOTLB invalidated before the call returns: the device reaches them no more.
- **Only through an IOMMU:** without one, NotFound - a driver copies through its DMA memory as before.
- **The test driver `edu`** (QEMU's teaching device, a row of its own in the device table, `Kind::Test`): its own DMA memory through the IOMMU, a page of its own mapped, read and written by the device, and the device's write after the mapping closed - refused, the page untouched.

## How I checked it

On MaK-WSL, under the test lock (KVM for the PC):

| Test | Result |
|---|---|
| host tests, `kernel64` | 326 passed, with `vtd`'s 8 (QEMU's DMAR, a unit naming a device, malformed tables, entries, capabilities, fault records, the window) |
| host tests, `nvme` | 25 passed, with the 4 new: four queues each with its page and vector, vectors shared, the controller deciding how many, a reset making all again |
| host tests, `abi`, `devices` | 59 and 5 passed |
| `smp64-test`, `boot64-test` (K22 alone) | passed: "[selftest] serial: 78 bytes by 7 transmit interrupts in 0 ticks", no output missing |
| `nvme64-test` | passed, with its new lines: "8 at once in 4 queue(s)", 1136 KiB of DMA memory, MSI-X entries 1 and 3 to the second CPU (0xfee01000) and 2 to the first, on both machines; the restarted driver took its four lines again |
| `kill64-test` | passed: nvme killed mid-I/O with four queues, nothing acknowledged lost |
| `iommu64-test` (new) | passed after bugs 1 and 2: VT-d 1.0, 4-level tables; NVMe's disk checked, files read and written through it; edu: its own memory, a page mapped at 0x1000000, read and written by the device, and after the close "[iommu] refused: 00:04.0 writing 0x1000000 - not writable (reason 0x05)" - the only refusal |
| `ahci64-test`, `install64-test`, `audio64-test`, `aarch64-test` | passed |
| `boot64-uefi-test` | failed once (bug 3); after its fix passed three times in a row |
| `boot64-test` | after bug 3's fix: failed once more with the same stall, then passed six times in a row - see bug 3 |
| `aarch64-thread-test` | failed once: `threadcheck`'s K98 check (from `sched-contexts-2`) measured "from a client on 5 ms in 50: 30 ms"; passed twice right after, 250 ms both times - not this branch's, see "What is still missing" |

## Bugs

**1. The IOMMU was not used on QEMU's q35: "[iommu] not used - its remapping unit is not for every function".**
- **Evidence:** the first `iommu64-test`. The kernel's new line for each DMAR unit said "a remapping unit at 0xfed90000, segment 0, for 8 named function(s)" - QEMU 10 names each function on the bus in the unit's scope, rather than setting INCLUDE_PCI_ALL as the specification's example and many PCs do. `edu`'s own DMA memory worked (nothing was translated); its DMA_MAP was refused, NotFound.
- **Cause:** `iommu::init` took only a unit "for every function", a rule written from the specification, not from QEMU's table.
- **Fix:** one unit, on segment 0, is used whatever its scope. Every function gets a domain in it: one the unit does not cover never reaches it, and its context entry is simply never read. (Several units - one for the graphics, as on many Intel PCs - are still not handled.)
- **Proof:** "[iommu] VT-d 1.0 at 0xfed90000: 4-level tables, 65536 domains", "translation on", and every one of `edu`'s checks passed; NVMe's disk worked through it.

**2. `iommu-test.sh` looked for `edu`'s lines at the start of a line.**
- **Evidence:** "FAIL: the device did not reach the program's page", with the line in the log as "ho ==[edu] the device read the program's page and wrote into it": the shell's echo of "== check ==", typed just then, came first.
- **Cause:** the test's own pattern. `edu` writes while the test types; the other scripts already look for such lines anywhere in a line (nvme-test.sh: "Not at the start of a line").
- **Fix:** `edu`'s lines and the refusal are looked for anywhere in a line.
- **Proof:** `iommu64-test` passed.

**3. K22's own: programs' output stopped for good on a UEFI boot - "qemu-boot: the last line typed did not run".**
- **Evidence:** `boot64-uefi-test`, once in the day's runs (the BIOS boots, the SMP boots and the q35s passed). The serial log ends with `cat long`'s 300 lines and "[process] 262 "cat" exited with code 0" - a kernel message - and nothing after: not the shell's "ran", not one more key's echo. The screen (`serial64-uefi.log.ppm`) still showed the 300 lines: the test's `clear` never ran, and the screen check failed ("5229 sampled pixels of text").
- **Cause:** two gaps together.
  - The kernel's own messages are still written by polling, which also empties the queue - with the transmit interrupt on. The interrupt that then came found the FIFO not yet empty and returned without writing, as it must (more would overrun it). But IRQ 4 is an edge, and the 16550's line stayed up: it is cleared by writing the FIFO or reading IIR, and neither happened. When the FIFO emptied, no new edge came.
  - The rescue for a lost interrupt was the tick's (`write_on_tick`) - and an idle CPU has no tick since K72. With every CPU idle, and the idle loop told not to write (K22), nothing asked the port again: the queue stood, the shell's output with it.
- **Fix:** both gaps closed (`console.rs`):
  - an interrupt that finds the FIFO busy turns the interrupt off and on, which drops the line, so the FIFO's emptying raises a new edge;
  - the idle loop, before halting, asks the port again if bytes wait and the transmitter is empty (`ask_again`).
- **Proof, partial:** `boot64-uefi-test` passed three times in a row after the fix, and `boot64-test` six. But `boot64-test` stalled once more at the same place after it: the screen then also showed no new prompt - the shell had not come back either, so the gaps above may not be the whole story (a missed wake-up, or a lock held, would look the same: nothing more on the line, not even the kernel's own messages). It is now an open item, **K?-cat-stall**, with what the next one needs: `qemu-boot.sh` now records every CPU's registers twice, a second apart (`$LOG.cpus`), whenever a typed line does not run - which CPU is where, and whether it moved. About 1 boot in 10 here; whether it is older than this branch is not known yet.

## What is still missing

- **K?-cat-stall** (bug 3): a boot whose shell, after `cat long`, never came back, and whose serial line said nothing more - twice in about twenty boots of the PC today, before and after bug 3's fix. The next one leaves each CPU's registers (`$LOG.cpus`).
- **`threadcheck`'s K98 check** (sched-contexts-2) failed once on AArch64 - "30 ms" where at least 150 were wanted - and passed twice right after (250 ms): a flaky measurement or a rare miss of the charge; for the night test to show.

- K22 on AArch64: the PL011's one interrupt is shared with the `serial` driver's receiving.
- K79: network cards' rings (`nic`, `e1000`) with a vector each; AArch64's v2m messages spread over CPUs; a CPU count for drivers (the NVMe driver asks for 4 entries whatever the CPUs, and the kernel goes round them).
- K27: machines with several remapping units (one for the graphics, as on many Intel PCs); interrupt remapping; AMD-Vi and AArch64's SMMU; the kernel's own devices (none DMA today).
- K80: the drivers themselves (blk, nvme, ahci) still copy through their DMA memory; using DMA_MAP for fs's buffers is the next step.

## Testing note

- `iommu64-test` (new): a q35 with QEMU's VT-d, the disk on NVMe and QEMU's edu device. Its last line:
  - "the IOMMU confined each device: NVMe's disk worked through it, edu reached its own memory and a page mapped for it, and its write after the mapping closed was refused".
- `nvme64-test`: "8 at once in 4 queue(s)", and "[pci] ...: MSI-X entry N, a line of its own, message to 0xfee0N000" - the queues' interrupts round the CPUs (K79).
- `[selftest] serial: N bytes by M transmit interrupts` (every PC boot): programs' output written by COM1's interrupt (K22).
- A typed line that did not run now leaves `$LOG.cpus`: each CPU's RIP, RSP and CS, twice a second apart (`qemu-boot.sh`).
