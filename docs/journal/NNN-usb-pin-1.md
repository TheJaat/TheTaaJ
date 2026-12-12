# usb-pin-1: the xHCI on its pin when it has no MSI (K14)

Branch `usb-pin-1`, MaK-WSL/devices (Track E), 2026-12-11, in TheTaaJ and TheKernel (`usb-pin-1` in both). Stacked on Track C's `k14-prt-3` (TheTaaJ cae87e074, TheKernel 9778b86), which merges after `k14-prt-1` and `k14-prt-2`. Merge order: those three, then this.

## Why

`k14-prt-2` and `k14-prt-3` route a PCI function with no MSI or MSI-X to the line the firmware's `_PRT` names, behind bridges too. They moved e1000, nvme, ahci and blk onto their pins. `k14-prt-3`'s journal left one thing for this track: **"`usb`'s pin. The bus driver is Track E's."**

Init already routed the xHCI's pin, but usb never asked for it. Its claim was `[MSI, MSIX]`, so a controller with neither - an older board's, or one whose firmware turned MSI off - was polled. That costs a wake every tick (10 ms) for the life of the system, and puts up to 10 ms on every key and every disk block.

## What changed

**`user/src/bin/usb.rs`:**
- The claim is now `[MSI, MSIX, WIRED]`.
- **Why MSI before MSI-X, unlike the other drivers' `[MSIX, MSI, WIRED]`:** this order is on purpose and kept, as its comment has said since K75. An xHCI's MSI-X table usually sits in BAR 0 among its registers. With MSI, the kernel hands over the whole BAR. With MSI-X, it keeps the table and cuts the BAR short, so only a controller with no MSI (QEMU's `qemu-xhci`) takes MSI-X. The pin comes last.
- The start line says `its pin's interrupts (wired)`.
- **The main loop's order is unchanged, and was checked for a pin.** When the interrupt wakes usb, it takes it (`interrupt_wait`). The top of the loop then says it seen, which clears IMAN's IP and lets the pin down. Only then does the loop wait again. The kernel switches a wired line back on only when it is waited for with nothing pending (`InterruptLine::wait` and `is_pending`). That is after the pin is down, so a level pin does not fire twice. The same holds inside a command's wait (`Bus::pause`, then `wait_for_within`'s top).

**`usb::xhci::Controller::interrupt_seen` now returns whether the interrupt was this controller's, and writes only what is set:**
- It reads IMAN and USBSTS.
- It clears IMAN's IP if it is set (write 1, the enable bit kept), and USBSTS's EINT if it is set (only that bit written).
- **A pin may be shared** with another device on the same line, so a wake may be someone else's. With neither bit set, it was, and the controller's registers get two reads and no write. Before this branch, every call wrote both registers.
- With MSI or MSI-X, the controller clears IP itself once the message is sent (xHCI 5.5.2.1), so only EINT is left to clear. Nothing changes there.

**The simulated controller (`usb/src/tests/sim.rs`):**
- It models USBSTS's EINT: set with IP, cleared only when written as 1.
- It counts every register write.
- It shows its pin: raised while IP and IE are both set.

**TheKernel, `kernel64/scripts/prt-test.sh`:** `prt64-test` puts a `qemu-xhci` with `msi=off,msix=off` and a USB keyboard in slot 3 behind the bridge. Its INTA# leaves the bridge as INTD#. The test checks that:
- init's line names `03.0`, the bridge, INTD# and a q35 GSI;
- usb says `its pin's interrupts (wired)`;
- usbhid gets the keyboard (`keys from 0627:0001`): usb works with its pin wired. (A command's wait also wakes every tick, so this shows a working driver, not by itself that the pin fired; a stuck pin would show as a storm or a hang.)
- init gives no driver up.

## Bugs

1. **A wake on a shared pin that was another device's wrote to the controller.**
   - Evidence: `interrupt_seen` wrote IMAN and USBSTS every time, pending or not. On a shared pin, every one of the other device's interrupts cost two uncached writes to this one.
   - Fix: each register is written only if its bit is set.
   - Proof: `a_pin_is_let_down_when_seen_and_a_shared_wake_is_left_alone`:
     - With nothing pending, `interrupt_seen` returns false, and the simulator's write count is unchanged.
     - A port event raises the simulated pin. It stays up while the event ring is read, and goes down only when `interrupt_seen` returns true.
     - The next wake is again not ours, and again writes nothing.

## How I checked it

- **Host tests:** `usb`, 38 (37 before), including the new test above.
- **The pin's re-arming,** read in TheKernel's `interrupts.rs` (`InterruptLine::wait` and `is_pending`): a line is switched on again only when it is waited for with nothing pending. The two warnings in the test build were there before this branch.
- **Builds:** `user` with `cargo check --release --bins` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, no warnings. On AArch64, `WIRED` is never given (its `wire_pci` is None), and usb falls back to polling as before.
- `sh -n` on `prt-test.sh`.
- No boot was run: development only today (the user's rule). `prt64-test` is for the night.

## Left

- A modern virtio device's pin (`k14-prt-3`'s list) is blk's, not this track's.

## Testing note

- `make prt64-test` (OVMF and clang). Its log is `build/prt64.log`.
- Look for:
  - `[init] usb: 01:03.0 has no MSI: INTA# arrives at GSI N, through 1 bridge as INTD# of 00:08`;
  - `[usb] xHCI 1.0 controller at 01:03.0: ..., its pin's interrupts (wired)`;
  - `[usbhid] port 1: keys from 0627:0001`.
- **If usb says `polled`,** `WIRED` was refused: look for `[init] usb ... started without INTA#`.
- **If the keyboard never comes but usb took its pin,** the line is stuck. Look at `interrupt_seen` first.
- `usb64-test` (MSI-X under QEMU) should not change.
