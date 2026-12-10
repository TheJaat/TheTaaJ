# PCI interrupt routing from `_PRT`, step 2: init asks power, tells the kernel (K14)

Branch `k14-prt-2`, on `k14-prt-1` (which is on `ec-1`). MaK-WSL/devices, 2026-12-10.

## Why

Step 1 (`k14-prt-1`) made power work out where each PCI pin arrives (`_PRT`) and answer `power::ROUTE`, and made the kernel wire a pin told with `device::ROUTE`. Nobody asked yet. Init holds every device handle before its driver does, and power's request channel, so it is the one to ask.

## What changed

- `user/src/device.rs` (the drivers' library), two small functions:
  - `wired_only_pin(handle)`: the pin (1-4) of a PCI function with neither MSI-X nor MSI, read from its configuration space (status bit 4, the capability list from 0x34, the pin at 0x3D); None if it has either, or no pin. A looping list ends after 48 entries.
  - `route(handle, route)`: `device::ROUTE`.
- `user/src/bin/init.rs`, the hunk in the driver-start path (the loop that launches the services, and one new function, `route_pin`):
  - Before the loop, the services that drive a PCI device of init's - the disk's driver, the card's, `card2`, `usb` - whose device has a pin and no MSI are put in `held_back`. Not when init starts again (K147): the first init told the kernel, which keeps the route.
  - The loop skips them. After it (power is the last service in `init.conf`, so it is running by then), for each: if power was started, `route_pin` sends `[ROUTE, bus, slot, pin-1]` on power's request channel and waits up to 10 s for the answer (power answers only after loading the AML). Eight bytes: `device::ROUTE` on the handle, and `[init] card: 00:03.0 has no MSI: INTA# arrives at GSI 16`. Empty: the firmware does not say; nothing is told. Then the driver starts.
  - A Button word (power's only unasked message) arriving during that wait is printed, "press it again", and not acted on: supervising has not begun. Said here as a known gap of a few moments at start.
  - The services started line keeps its order (the services' list is unchanged).
- Not touched: `stop_service`, `shut_down`, `end_gently` (Track B's stop-1 is editing those).

On a machine where every device has MSI-X or MSI (every QEMU test machine except the e1000 ones, see below), `held_back` is empty and nothing changes.

## Not in this step

- The drivers started before the services' loop - the GPU (MSI-X only), the installer's other disks (`start_target`), the sound card (no interrupt) and the test device - are not held back. Of those only the other disks could want a pin (an old AHCI controller); it is the next part.
- Drivers asking for `WIRED`: e1000 is TheJat-WSL's - the change is proposed in the mailbox (message 59): `&[abi::device::MSI]` becomes `&[abi::device::MSI, abi::device::WIRED]` in `user/src/bin/e1000.rs`'s `claim_pci`. Until then an e1000 without MSI gets its route told and still runs without an interrupt, as today.
- Bridges without their own `_PRT` (the swizzle): unchanged from step 1.

## How I checked it

- `make user64` and `make user-aarch64`: built, no warnings (one `mut` too many, fixed).
- `make kernel64-test`: every crate it reached passed (aml's 16, abi's 63, the kernel's 344, ...), then it stopped at `fileserver`'s tests: `missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (`fileserver/src/proc.rs:262`). Not this branch's: TheKernel's power-2 (b88e152) added the field, and `ec-1`'s superproject, which this is on, has not updated that test yet. Told to the coordinator.

## Boot tests: for the night

1. `make boot64-test`, `make ahci64-test`, `make usb64-test`, `make nvme64-test`: no `[init] ... has no MSI` line wanted, and nothing else changed.
2. The e1000 tests (`e1000-64-82540em-test`, `-82574l-test`, `-ip-test`, `-tcp-test`): if QEMU's 82540EM has no MSI, the card's driver now starts after power, with `[init] card: 00:0N.0 has no MSI: INTA# arrives at GSI 1N` and the kernel's `[pci] ... wired` not yet (e1000 does not ask). Watch that `net` copes with its card's driver starting a second or two later.
3. `make power64-test` and a press during start (if the test can press that early).

## Bugs

None found: nothing has run at boot yet.

## What is still missing

- Holding back the installer's other disks' drivers (`start_target`).
- e1000 and the other drivers trying `WIRED` last (proposed for e1000).
- The swizzle for devices behind bridges.
