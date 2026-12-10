# PCI interrupt routing from `_PRT`, step 1: worked out by power, applied by the kernel (K14)

> **Author note (2026-12-10, the user's decision):** TheKernel commit(s) 42bc319 on this branch carry the author `TheJat` (a fresh worktree's submodule, before its `user.name` was set). They are re-authored as `The-Jat` when merged; the branch is not rewritten (no force-push).

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10. On `ec-1` (Track C's power service, which loads the firmware's AML; itself on `acpi-aml-1`). A development day (the user's rule): host tests and builds only; the boots are listed for the night.*


> **Author name, to fix at merge (2026-12-10):** this branch's TheKernel commit(s) 42bc319 carry the author `TheJat`, not `The-Jat` (rule 3). The worktree's fresh submodule clone had no local `user.name`, so it used the global one. The email is the usual one. Not force-pushed: whether to re-author them at merge or to rewrite the branch is the user's decision. All six such commits: 98d4cab, 71087c2 (console-fast-1), a9f8649 (tsc-2), 29709f0 (tsc-3), 42bc319 (k14-prt-1), eef0ad7 (k80-nvme-1).

## Why

A PCI function that has no MSI or MSI-X interrupts on one of four pins, INTA#-INTD#. Where each slot's pins arrive is the board's wiring, and only the firmware describes it: a root bridge's `_PRT`, in AML. Until now the kernel handed out MSI-X and MSI only (K75). A driver whose device has neither polls: QEMU's classic e1000, and on real PCs older cards and some onboard controllers.

## The shape (the microkernel rule)

The kernel reads no AML. The power service already loads the DSDT and SSDTs into the `aml` crate (Track C's thermal-1, battery-1, ec-1), so it works the routing out:

1. **power**, after loading the tables, tells the firmware the APIC is used (`\_PIC(1)`). It then evaluates every PCI root's `_PRT` (`aml::routing::routes`), following link devices to their `_CRS`. It logs one line per root, and answers `power::ROUTE` requests: bus, slot and pin in; `device::route(gsi, level, active_low)` out, or nothing.
2. **Whoever holds a device's handle** asks power, and tells the kernel with the new device op **`ROUTE`**. That is once per device, and only before the device has been given an interrupt.
3. **The kernel applies it.** `INTERRUPT` of kind `WIRED` on a PCI device:
   - reads its pin (config 0x3D);
   - wires the GSI at the I/O APIC with the trigger and polarity given (`platform::wire_gsi`);
   - switches the function's INTx on;
   - hands out the line.

   Pins share lines (8 GSIs for 32 slots on q35), so a GSI already wired gives the same line to every device on it.

## What changed

- **`aml::routing`** (new):
  - `routes` covers every PNP0A03/PNP0A08 root, with its `_BBN`;
  - `bridge_routes` reads `_PRT`: a source of 0 is a GSI, level and active low as PCI signals; a name is a link device, whose `_CRS` interrupt descriptor gives the GSI, trigger and polarity;
  - `swizzle` rotates pins for a bridge without its own `_PRT`;
  - `find` looks a route up.
  - Host tests:
    - QEMU's q35 DSDT (from acpi-aml-1's testdata): 128 routes, GSIs 16-23, level and active high, every slot's four pins on four different lines;
    - QEMU's AArch64 `virt` DSDT: sources of 0, four interrupts rotating from slot to slot;
    - the swizzle.
- **abi**:
  - `device::ROUTE` (8), with `device::route` and `route_of`;
  - `power::ROUTE` (4);
  - a round-trip test.
- **The kernel:**
  - `Device` keeps its route (`set_route`, `route`) and `device::call` serves `ROUTE`;
  - `devices::interrupt` serves `WIRED` for PCI;
  - `pci::INTERRUPT_PIN`;
  - `interrupts::wired_line` gives the line already wired for a source;
  - `platform::wire_gsi`, under the I/O APICs' lock, so that two drivers asking at once get one line;
  - `arch::wire_pci`, which is None on AArch64: its PCI devices interrupt by message, and its boot reads the device tree.
- **The power protocol (IDL):** `Route 4` and its reply `Routed`. `make idl` regenerated `protocols/src/power.rs`, `taaj/power.h` and `docs/protocols/power.md`. `make idl-check` passes. **The two new `idl/abi.lock` lines need TheJat-WSL's yes before this merges** (the lock's rule). **Yes given** (2026-12-10, TheJat-WSL's mailbox message 15, through the coordinator): the lines are additions at the lock's end, and `make idl-check` passes.

## Track C's files touched (small additions, as agreed)

- **`user/src/bin/power.rs`:**
  - a `routing` field in `Firmware`, worked out at the end of `Firmware::load`, with its log line;
  - `Firmware::route`;
  - in `main`'s request loop, a 4-byte `power::ROUTE` request answered before the Off/Reset handling.

  Nothing else in the file changed.
- **`idl/power.idl`:** the `Route` request and the `Routed` reply, added before `Failed`.

## Step 2 (not in this branch): who asks

Init holds every device handle before a driver gets it, and power's request channel. Before starting a PCI driver whose device has no MSI-X or MSI, init would:
1. read the device's pin (CONFIG_READ 0x3D);
2. ask power `Route(bus, device, pin)`;
3. call `ROUTE` on the handle.

Drivers would add `WIRED` last to the kinds they try (`claim_pci`). e1000 would be first: QEMU's `-device e1000` has no MSI. A device behind a PCI-PCI bridge with no `_PRT` of its own needs its pin swizzled up to the root bus (`aml::routing::swizzle`), which needs the bridge chain: init's `PciDeviceInfo` does not carry it yet.

These are init's and the drivers' files (the services and network lanes): agree with their owners first. power answers only between its other requests, so init must not be waiting on the same channel for a Button at the time. Its answer comes on that channel; the `Routed` reply's 8 bytes are not a Button's 1.

## How I checked it

- `cd aml && cargo test`: 16 passed (3 new). `cd kernel/abi && cargo test --lib`: 63 passed (1 new).
- `make iso64` (the PC's kernel, power, everything) and `make kernel-aarch64`: built, no warnings.
- `make idl-check`: passed.

## Boot tests: for the night

1. `make boot64-test` and `make thermal64-test` (Track C's power service at boot). Wanted: power's new line, `[power] ACPI: \_SB_.PCI0 (bus 0) routes 128 PCI pins to GSIs 16-23 (_PRT)`, and nothing else changed.
2. `make aarch64-test`: no change wanted (the `virt` board's power service is PSCI's).

No boot can use the route yet: that is step 2.

## Bugs

No bug found at boot: nothing has run at boot yet. One found by the host tests.

1. **The branch's host tests did not build: its kernel and its TheTaaJ commits came from different bases.**
   - Evidence: the sweep of 2026-12-10 (`make kernel64-test` on each branch's tip) failed `fileserver`'s tests: "missing field `wakeups` in initializer of `abi::ProcessEntry`" (`fileserver/src/proc.rs`), on both k14-prt-1 and k14-prt-2.
   - Cause: the kernel commit is built on ec-1's kernel, which has power-2's `ProcessEntry::wakeups`. But the TheTaaJ side was never merged with ec-1's TheTaaJ, so `fileserver` still made a `ProcessEntry` without it.
   - Fix: origin/ec-1 merged into the branch. One conflict, `idl/abi.lock`: ec-1 made the power protocol version 2 (its Description grew), while this branch had added `Route` and `Routed` under version 1. Resolved by taking ec-1's lock and running `tools/idl generate`, which writes the two lines as `power 2 Route 4 ...` and `power 2 Routed reply ...`. The code generated from the IDL is unchanged; only the version in those two lock lines moved from 1 to 2. `idl check` passes.
   - TheJat-WSL said yes to the two lines (mailbox 15) under version 1; they are told of the move (mailbox).
   - Proof: `make kernel64-test` on the merged tree: exit 0, 79 test runs passed (2026-12-10).

## What is still missing

- Step 2, above.
- Bridges without their own `_PRT` (the swizzle is written; the chain to the root is not known to init).
- `_PRS`/`_SRS` (choosing a link's interrupt where the firmware leaves it unset): QEMU's and most boards' links come set.
- AArch64 with ACPI (its PCI devices use MSI through the ITS).

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `cd aml && cargo test`: 16 passed (3 new). `cd kernel/abi && cargo test --lib`: 63 passed (1 new).
- `make iso64` (the PC's kernel, power, everything) and `make kernel-aarch64`: built, no warnings.
- `make idl-check`: passed.

For the night, on this branch as pushed:

1. `make boot64-test` and `make thermal64-test` (Track C's power service at boot). Wanted: power's new line, `[power] ACPI: \_SB_.PCI0 (bus 0) routes 128 PCI pins to GSIs 16-23 (_PRT)`, and nothing else changed.
2. `make aarch64-test`: no change wanted (the `virt` board's power service is PSCI's).

No boot can use the route yet: that is step 2.
