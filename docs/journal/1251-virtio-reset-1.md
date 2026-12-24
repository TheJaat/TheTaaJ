# virtio-reset-1 (M5, virtio-zero-1's Not done): a virtio device in memory is reset when its driver ends, whatever the way; nic resets its card as it ends and gives up on one that needs a reset

*Journal entry · TheJat-WSL, 2026-12-23. On rows-m5-2 (6d44fc708, m5-all-1 34ae22ae7 merged in); TheKernel virtio-reset-1 (d9a53d2) on k285-1 (6ea8ee2, on m5-all-1's 1779f71). TheTaaJ: virtio (`Stuck` and its test), `taaj::device::claim_mmio`, `taaj::nic_service`, nic. TheKernel: device.rs, mmio_devices.rs. MaK-WSL 522 asked for it, from m5-boot-1's bug 11.*

## Why

m5-boot-1's bug 11 (virtio-zero-1): the kernel's self-test ran a blk, which ended and left the system disk's virtio device running, with its queue in memory that was then freed. QEMU looks at a running device's queue when another device starts, not only when told. It read a ring that was no longer one ("zero sized buffers are not allowed"), and the disk stopped. virtio-zero-1 fixed blk: it resets its device as it ends, gives up on NEEDS_RESET or on a request held 30 s, and `Queue::submit` refuses zero-length buffers. Its Not done named the rest, and MaK-WSL 522 handed it here:

- **A driver that is killed cannot reset its device.** That is a fault, init's watchdog, or `kill`. On PCI the kernel already switches bus mastering off when the driver's last handle closes (K77), so the device can reach memory no more. A virtio place in memory has no such switch, and stays running until the next driver resets it.
- **The other virtio drivers** (nic, gpu, hid, vsound, vconsole) do not reset their device when they end, and none reads NEEDS_RESET.

## Design

**The kernel's half: the reset at any end, for virtio places in memory.**

- A virtio-mmio driver now holds the device's bus-master object, as a PCI driver has since K77. `taaj::device::claim_mmio` asks for it after the registers and before the device is touched, and never closes it.
- When its last handle closes, as at the driver's end in any way, `switch_bus_master(off)` writes 0 to the place's status register. Both virtio-mmio interfaces take that as a reset: the device drops its queues and features and does no more DMA.
- The kernel's mapping of the places, made once by `find` and never unmapped, is kept in `Found` and in `Bus::Mmio` (`mapped`). The reset needs no new mapping, so the kernel's bump-allocated device window does not grow with each restart.
- **No reset can land on a new driver's device.** The reset runs under the device's master lock, in `BusMaster::drop`, and only if no bus-master object is alive. A new driver's `claim_mmio` takes that lock to make its own, before it touches the device. So there are only two orders:
  - the old driver's reset, then the new claim (the new driver resets the device again and sets it up);
  - the new claim first, and then the old drop sees one alive and resets nothing.
- An older kernel gives virtio-mmio drivers a bus-master object too (`bus_master` refused only `Fixed` devices). On it the object does nothing, and nothing breaks.

What this covers: blk, nic, hid, vsound and vconsole on AArch64 and RISC-V, wherever their devices are virtio-mmio, whether they end, crash or are killed. hid, which drives several devices, holds one object for each, and each device is reset.

**The drivers' half.**

- **nic** (virtio over legacy ports, a place in memory, or modern PCI):
  - It resets its card as it returns from its service, as blk does. For the modern PCI transport the status byte's place in the common structure is kept (`Registers::Modern::status`), as blk keeps it.
  - It gives up on a card that says NEEDS_RESET. When the card has had no room to send for a second (`nic_service::GONE_WRONG_AFTER`), the service asks the new `Card::gone_wrong`, and then at most once a second while it stays full (`virtio::Stuck`). If the card says it needs a reset, nic says why and ends with `DEVICE_BROKEN`. init then starts it afresh, and the new driver starts the card over.
  - The wait while full used to be `object_wait(lines)` with no deadline. A card that stopped its queue raises nothing, so it waited for ever, and every client's send with it. The wait now has GONE_WRONG_AFTER as its deadline.
  - `gone_wrong` is a default method returning None, so e1000, i219, rtl8168 and usbnet are unchanged.
  - The status is read only after a second with no room to send: never while frames go out, because a register read is an exit to the hypervisor.
- **hid and vsound** are virtio-mmio only, so the kernel's reset covers every way they end. No change.
- **gpu** is PCI only, and vconsole's PCI form likewise: K77's bus-master switch already stops the device's DMA at any end, and the next driver resets it. A reset of the GPU as its driver returns would only blank the screen before the next driver does. No change.

## Bugs

1. **A killed virtio-mmio driver left its device running (virtio-zero-1's Not done).**
   - Evidence: m5-boot-1's bug 11. The same path is open to any driver that does not end through its own return: a crash, `kill`, or init's watchdog, which stopped blk in test64.
   - Cause: nothing reset a virtio place in memory but its next driver, and virtio-mmio has no bus-master switch.
   - Fix: the reset at the bus-master object's last close (Design).
   - Proof: not booted. The kernel's three targets check with no warnings, and every MMIO driver is built for AArch64 and RISC-V (Tests). The order argument is in Design.
2. **nic waited for ever on a card that had stopped its queue.**
   - Evidence: found in review against virtio-zero-1's bug 2. QEMU sets NEEDS_RESET and stops the queue on a buffer it refuses. nic, with every transmit buffer given, waited on its interrupt lines with no deadline, so no client's frame went out again.
   - Cause: `serve_lines`' wait while full had no deadline, and nothing read the status.
   - Fix: `Card::gone_wrong`, asked through `virtio::Stuck`, and the wait bounded (Design).
   - Proof: `a_stuck_device_is_asked_after_a_while_then_once_each_while` checks:
     - never asked while work comes back;
     - asked only after 100 ticks stuck, then once each 100;
     - a stretch unstuck starts over;
     - a clock read earlier than the last ask asks nothing.
     
     Booting it would need a card that stops: QEMU has no switch for that.

## Tests

- `cd virtio && cargo test --release`: all pass (58), one new.
- **Mutants of `Stuck::ask`**, by hand, four, all caught by the test:
  - `>=` as `>` in the first comparison;
  - not forgetting on unstuck;
  - not noting `asked`;
  - `is_none_or` as `is_some_and`.
- `make user64 user-aarch64 kernel-riscv64`: built, no warnings. That covers nic, hid, vsound and vconsole on the three CPUs (kbd on the PC only).
- `cargo check --release` of kernel64 for x86_64, AArch64 and RISC-V: no warnings. On x86_64 `Bus::Mmio` does not exist, so the kernel there is unchanged.
- Not fuzzed: no parser of outside input. The status byte is one register, compared with one bit.
- No stack buffer added. nic_service's two MESSAGE_MAX buffers are as they were (in `serve_lines`' frame, once, not per request).
- **Not booted.**

## Not done

- **NEEDS_RESET in hid, vsound, vconsole and gpu.** An input queue that stops is indistinguishable from nobody typing, so hid would need a status read on a timer. vsound's and gpu's waits are bounded by their clients, not by the device. Each has its own loop; none hangs a client the way a disk or a card did.
- **logd's console** (virtio-zero-1 named it) is the kernel's handed-over console (K280), not a device handle of its own: nothing here to reset.
- A boot that kills a virtio-mmio driver mid-transfer and checks the next one finds its device reset (the testing note's step 3 is the hand form).

## The goals

Reliability: a driver that dies takes its device's DMA with it, so nothing a dead driver left behind can corrupt what runs after. Security as a side effect: a killed driver's device no longer writes into memory that may by then be someone else's.

## Testing note

Not booted. The boot steps, for MaK-WSL (AArch64's and RISC-V's devices are virtio-mmio):

1. `make aarch64-test`, `make aarch64-keys-test`, `make aarch64-net-test` (or `aarch64-e1000-test` for the PCI path) and `make aarch64-sound-test`. All pass as before. Each MMIO driver's start line is as before, and there is no new line.
2. `make riscv64-test riscv64-disk-test riscv64-net-test`. All pass as before.
3. By hand: `make run-aarch64`, then `ps`, then `kill` the PID of `nic`. init restarts it. `ping` (or `http get`) still works after the restart, and the log has no "zero sized buffers" from QEMU. Do the same with `hid` in `make run-aarch64-screen`: keys still type after the restart.
4. `make boot64-test` and `make net64-test` on the PC: nic's legacy and modern paths. They pass as before; nic's reset at its end is seen only when its service returns.

| Type | You should see |
|---|---|
| `kill` nic's PID (step 3) | init's line that nic ended and is restarted; the new nic's start line; the network works |
| (a card that stops, if one is ever seen) | `[nic] the card will send nothing more: it says it needs a reset (...); ending, to be started afresh`, then init restarts it |
