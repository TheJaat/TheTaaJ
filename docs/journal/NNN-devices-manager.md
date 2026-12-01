# The device manager's table, USB hubs, and two of the fuzzer's finds

*Journal entry #NNN · a step, MaK-WSL/devices: K76's table (its first part), K2 (USB hubs), K196 and K197 (found by `ci`'s fuzzing, entry 162). Written on MaK-WSL/sched's session in the devices tree, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

K76 is the `devices` lane's one first-wave item: a device manager, a table of drivers instead of init's chains of tests. K2 (hubs) is the second wave's: on real PCs, keyboards and sticks are often behind one, and until now a hub was "not driven". K196 and K197 were found by `ci`'s fuzzer and left for this lane.

## What changed

**1. The device manager's table** (K76, its first part; the `devices` crate).
- Which driver takes which device was three things in init: an `if` chain for PCI functions, a `match` for virtio devices in memory, and `DRIVER_DMA_PAGES`. Now it is one table, `devices::DRIVERS`. Each row is a driver's name, its kind (disk, card, USB, GPU, input), its DMA pages, and what it matches: PCI vendor and device numbers, a PCI class, subclass and interface, an Intel card the e1000 driver knows, or a virtio kind in memory.
- `devices::Taken` counts the devices of each kind as they are found: the first disk, the first card, one controller, one GPU, up to four inputs - as init did by hand, with `disk.is_none()` and the like.
- init asks the table (`for_pci`, `for_mmio`, `dma_pages`), and gives a device back to the count if its DMA memory cannot be had.
- Host tests: every device the boot tests give QEMU gets its driver; the host bridge, a VGA card, a virtio console, an unknown interface version, an EHCI controller and an unknown Intel card get none; each driver's rows agree on its DMA; the counts.

**2. USB hubs** (K2).
- A hub is configured, the controller told it is one (Hub and Number of Ports in its slot context, by Configure Endpoint), and every port powered.
- Each port with a device is reset through the hub (SET_FEATURE PORT_RESET, then its status polled until it is enabled), and the device behind it is enumerated as one on a root port is - with its **route string** (a nibble per hub tier, xHCI 8.9) in its slot context, and through the hub's transaction translator when it is low- or full-speed behind a high-speed hub.
- The log names a place as its root port and the hub ports below it: "port 2.1".
- Unplugging a hub's root port lets go of everything behind it.
- `usb64-test`: the PC's hub is driven (8 ports, nothing on them); q35's stick is now behind a hub, on its first port, and must be started there.
- Host tests, against the `usb` crate's simulated controller, which now has hubs: a hub's descriptor, port power, reset and status; Address Device follows a route string down through hub ports and refuses one not powered and reset, and checks the translator - present for a slow device behind a high-speed hub, absent otherwise. A keyboard behind a full-speed hub reports through it; behind a high-speed hub a low-speed mouse uses the translator, a high-speed keyboard does not, a device with an impossible endpoint 0 gives its slot back, and a port that never enables is given up on.
- The `usb` crate's coverage was 91.5% with the hub code and only the first test - under its floor of 92; with the second, 93.0%. The `devices` crate is in `tools/coverage.py` with a floor of 100.

**3. A USB configuration shorter than its own descriptor** (K197).
- `descriptor::configuration` cut the bytes to the total length the device gave, then read byte 5. A total under 6 read past the end: the `usb` program panicked, and again at every restart. The fuzzer's input: `09 02 02 00 00 00 00 00 00`.
- A total under 9 (the configuration's own descriptor) is refused. A host test with the fuzzer's input and an 8-byte total; it panics without the fix.

**4. An interrupt number the GIC cannot have** (K196).
- `devicetree::gic_interrupt` added 16 or 32 to the tree's number unchecked: `interrupts = <0 0xffffffff 4>` wrapped round to interrupt 31 in the kernel's build.
- The GIC numbers interrupts below 1020, so a private one must be under 16 and a shared one under 988. Anything else is None: the device gets no interrupt (a timer slot stays empty, a virtio device polls, the serial port has none). A host test; the old code's overflow panics in the host build.

**Merged with main on 2026-12-01** (the night test): `boot-install` (entry 257) had added a second disk to init's old table, for the installer (K12), while this branch replaced that table with the `devices` crate. The two now meet in the crate: `Kind::Disk` drives two, and `Taken::take` gives each its number among its kind. Number 0 is the system's disk (fs's), number 1 the installer's target (`install.disk`). On AArch64's virtio-mmio a second disk is given back at once: it has no target there, and would have replaced the system's disk.

## Bugs

**1. K197** - above, 3: evidence the fuzzer's input; cause the unchecked length; fix and proof the test.
**2. K196** - above, 4.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (KVM for the PC boots):

- **The full `make test64`:** every part passed but one, `gdb64-test` ("gdb did not read the stopped kernel's rip").
- **`gdb64-test` run again by itself:** passed (11 s). This branch does not touch the debugger or COM2.
- **Its cause, as far as can be told:** the failing log was overwritten by the passing run. Entry 241 saw the same message in a full run and read its logs: gdb, on the host, timed out connecting to QEMU's second serial port while the kernel waited for it. A host-side race under load, not this branch's.
- **Not yet traced:** that race has not been looked into further.

## What is still missing

- **K76's rest:** the table is in init's place, but init still keeps one slot per kind and hands each driver numbered handles. "Several devices of a kind" waits for their clients: fs takes one disk (`files`' J67, a second disk), net one card. A device manager as a program of its own, which init asks, is the next step.
- **K2:** devices plugged into a hub after it was enumerated are not seen: the hub's status-change endpoint is not read yet. Hubs behind hubs are enumerated (the route grows a tier), but no test has one.
- **K78** (USB as a bus, class drivers as programs of their own): not started.

## Testing note

```
make usb64-test
```

| Look for | You should see |
|---|---|
| `build/usb-64.pc` | `[usb] port N: a hub (0409:55aa, full speed), 8 ports` |
| `build/usb-64.q35` | `[usb] port N.1: disk "QEMU QEMU HARDDISK" (46f4:0001, full speed), 24576 sectors (12 MiB) ready` |

Automated: `make kernel64-test` (the `devices` and `usb` crates' tests), `make usb64-test`, `make test64`.
