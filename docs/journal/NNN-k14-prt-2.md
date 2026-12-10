# PCI interrupt routing from `_PRT`, step 2: init asks power, tells the kernel (K14)

Branch `k14-prt-2`, on `k14-prt-1` (which is on `ec-1`). MaK-WSL/devices, 2026-12-10.

## Why

Step 1 (`k14-prt-1`) made power work out where each PCI pin arrives (`_PRT`) and answer `power::ROUTE`, and made the kernel wire a pin told with `device::ROUTE`. Nobody asked yet. Init holds every device handle before its driver does, and power's request channel, so it is the one to ask.

## What changed

- `user/src/device.rs` (the drivers' library), two small functions:
  - `wired_only_pin(handle)`: the pin (1-4) of a PCI function with neither MSI-X nor MSI, read from its configuration space (status bit 4, the capability list from 0x34, the pin at 0x3D); None if it has either, or no pin. A looping list ends after 48 entries.
  - `route(handle, route)`: `device::ROUTE`.
- `user/src/bin/init.rs`: the driver-start path and init's loop, without blocking either:
  - Init checks the devices of the drivers it starts: the disk's, the card's, `card2`, `usb`, and the installer's other disks (`start_target`). If a device has a pin and no MSI, its driver goes into a small list (`Routes`, of `Held` drivers) and is not started yet. Nothing is held when init starts again (K147): the first init told the kernel, which keeps the route.
  - The other services start as before. Power is the last one. Init then asks it about every held driver at once (`[ROUTE, bus, slot, pin-1]` each) on power's request channel, and goes straight on into its loop. The loop keeps serving everything: restarts, requests, the watchdog, holds, `init.services`, `init.power`, and the power button.
  - Power answers in order, so each answer belongs to the oldest question. An 8-byte answer gives `device::ROUTE` on the handle, with `[init] card: 00:03.0 has no MSI: INTA# arrives at GSI 16`, then the driver starts. An empty answer starts the driver with no route ("the firmware does not say where its pin arrives"). A 1-byte Button word is a press, handled as before.
  - The 10 s timeout: the loop's wait wakes at the deadline. Every driver still held then starts without its pin, with "power did not say in time where its pin arrives". The answers that come late are counted (`late`) and dropped, so a later question never gets an earlier question's answer.
  - When power cannot be asked (not on this machine, or the send fails), the held drivers start at once, with "power cannot be asked".
  - No event is lost. While switching off (the button, or `init.power`), `Routes::settle` first takes the answers power still owes off the channel. It waits until the deadline, plus 1 s for late answers. That way the answer `shut_down` waits for from power is not one of them. When nothing is owed it returns at once.
  - A held service has no process yet (process 0). The loop does not wait on it and the watchdog does not ping it. Before the change, a 0 in the wait list would have made init give up.
- Not touched: `stop_service`, `shut_down` and `end_gently` (Track B's stop-1 is editing those). `shut_down` is only called after `settle`, in the two places that already called it.

On a machine where every device has MSI-X or MSI (every QEMU test machine except perhaps the e1000 ones, see below), the list is empty and nothing changes.

## Not in this step

- The GPU (MSI-X only), the sound card (no interrupt) and the test device are not held back: none can want a pin.
- `[init] started:` names a held service as started a moment early: its driver starts when its answer comes.
- Drivers other than e1000 asking for `WIRED` (below).
- Bridges without their own `_PRT` (the swizzle): unchanged from step 1.

## How I checked it

- `make user64` and `make user-aarch64`: built, no warnings.
- `make kernel64-test`: every crate it reached passed (aml's 16, abi's 63, the kernel's 344, ...), then it stopped at `fileserver`'s tests: `missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (`fileserver/src/proc.rs:262`). Not this branch's: TheKernel's power-2 (b88e152) added the field, and `ec-1`'s superproject, which this is on, has not updated that test yet. Told to the coordinator.

## Boot tests: for the night

1. `make boot64-test`, `make ahci64-test`, `make usb64-test`, `make nvme64-test`: no `[init] ... has no MSI` line wanted, and nothing else changed.
2. The e1000 tests (`e1000-64-82540em-test`, `-82574l-test`, `-ip-test`, `-tcp-test`): if QEMU's 82540EM has no MSI, the card's driver now starts after power, with `[init] card: 00:0N.0 has no MSI: INTA# arrives at GSI 1N`, then the kernel's `[pci] ...: pin INTA# wired to GSI 1N (level, active low)` when e1000 asks for WIRED, and the card working on that line. Watch that `net` copes with its card's driver starting a second or two later.
3. `make power64-test`, and a press while a route is owed (on an e1000 machine, if QEMU's 82540EM has no MSI): it must switch off as before.
4. `make ahci64-test` with two disks (the installer's other disk held, if its controller had no MSI - QEMU's ICH9 has MSI, so no change wanted).


## e1000 tries WIRED last (TheJat-WSL's yes)

e1000 is TheJat-WSL's driver. The change was proposed in mailbox message 62, and they said yes in their message 15 of 2026-12-10, through the coordinator. They checked `nic_service`: it reads ICR on every wake, so a wake on a shared line, with cause 0, costs one look and needs nothing more. A counter of such wakes would be welcome but is optional, and is not done here.

- `user/src/bin/e1000.rs`: `claim_pci`'s kinds become `&[abi::device::MSI, abi::device::WIRED]`, and the comment above says why.
- So an e1000 without MSI, whose route init told the kernel, now gets its pin as its interrupt. Without a route, WIRED is NotFound and the driver goes on without an interrupt, as before.
- Built: `make user64`, no warnings.

## Bugs

### 1. (found in review, before any boot): the first version blocked init

The first push of this branch (070b64a5) asked power from the launch loop and waited for each answer, up to 10 s per driver. All that time init served nothing: no restarts, no requests, and a power button press was only printed. The coordinator caught it in review. The fix is the asynchronous list above.

None at boot yet: nothing has run at boot.

## What is still missing

- e1000 and the other drivers trying `WIRED` last (proposed for e1000).
- The swizzle for devices behind bridges.

## Testing note

Copied from this entry's "How I checked it" and "Boot tests: for the night" above, so that `docs/testing-notes.md` has it. The user's rule for the day (2026-12-04): develop only, tests at night - no boot of this branch has run yet.

Host tests and builds, done:

- `make user64` and `make user-aarch64`: built, no warnings.
- `make kernel64-test`: every crate it reached passed (aml's 16, abi's 63, the kernel's 344, ...), then it stopped at `fileserver`'s tests: `missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (`fileserver/src/proc.rs:262`). Not this branch's: TheKernel's power-2 (b88e152) added the field, and `ec-1`'s superproject, which this is on, has not updated that test yet. Told to the coordinator.

For the night, on this branch as pushed:

1. `make boot64-test`, `make ahci64-test`, `make usb64-test`, `make nvme64-test`: no `[init] ... has no MSI` line wanted, and nothing else changed.
2. The e1000 tests (`e1000-64-82540em-test`, `-82574l-test`, `-ip-test`, `-tcp-test`): if QEMU's 82540EM has no MSI, the card's driver now starts after power, with `[init] card: 00:0N.0 has no MSI: INTA# arrives at GSI 1N`, then the kernel's `[pci] ...: pin INTA# wired to GSI 1N (level, active low)` when e1000 asks for WIRED, and the card working on that line. Watch that `net` copes with its card's driver starting a second or two later.
3. `make power64-test`, and a press while a route is owed (on an e1000 machine, if QEMU's 82540EM has no MSI): it must switch off as before.
4. `make ahci64-test` with two disks (the installer's other disk held, if its controller had no MSI - QEMU's ICH9 has MSI, so no change wanted).
