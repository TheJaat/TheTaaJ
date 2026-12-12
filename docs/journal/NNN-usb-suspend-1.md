# USB selective suspend, step 1: the bus suspends root ports whose device nobody drives, when power's policy allows (usb-suspend-1: K83)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on Track E's `usbserial-1` (TheTaaJ bc85aec6, TheKernel 868f71c), as Track E asked. Track E agreed the files through the coordinator. No kernel change.*

## Why

K83's last device item is USB. A device that is plugged in but idle keeps its link up and draws its full power. Linux suspends idle devices after 2 s (`usbcore.autosuspend`), with each class driver deciding whether its devices may be suspended.

Here the split is the coordinator's: **the policy is in `power`, the mechanism in the bus.** Track E set the conditions:
- a device handed to a class driver is never suspended: HID must wake the machine, a stick may be in use, and a serial adapter's port may be open;
- the bus takes `usb.power` as startup handle 7;
- the test device goes on the q35 boot, since the PC boot's USB 2 ports are 7 of 8 used.

## What changed

- **`usb::suspend` (new, host-tested):**
  - PORTSC's link state (PLS) and the link write strobe (LWS).
  - `may_suspend`: a device on the port, the port enabled, and its link in U0.
  - `suspend_value`: what to write. It keeps `port::KEEP`, sets LWS and U3, and never writes PED as 1 (that disables the port) or any change bit (that clears it).
  - `Ports`: each undriven root port's idle start and whether it is suspended, with `due` and `next_due`.
- **`usb::xhci`:** `portsc(port)` and `suspend_port(port)`. Nothing is written unless `may_suspend` holds.
- **`devices::usb_power` (new, host-tested):** power's policy message.
  - The format: `usbp`, version 1, the idle time in ms, then a byte per class (unclaimed, HID, storage, serial, hub).
  - `Policy::step1()` allows only unclaimed devices, after 2 s.
  - Decoding refuses a message that is not one and raises an idle time under 500 ms. It reads a later version's longer message as far as it knows.
- **`usb` (the bus driver):**
  - A device it does not drive (its slot already given back, its root port marked not driven) starts its idle time.
  - When power's policy allows unclaimed devices and the time has passed, the port's link goes into U3, and the log says `[usb] port N: suspended - nobody drives its device (selective suspend)`.
  - A port is tried once. The mark is cleared when the device is unplugged.
  - The bus waits with a deadline when a port is due, so it needs no polling.
  - A policy that allows HID, storage, serial or hubs is said and not taken. That class rule is in the bus too, not only in power.
  - The policy channel (handle 7) is dropped from the wait if it closes, so the loop never spins on it.
- **`init`:** the `usb.power.tx` pair, named `usb.power.rx` and `usb.power.tx`, kept by keeper.
- **`usb.service`:** `grant usb.power.rx receive`, the eighth handle. TheJat-WSL said yes to that line (mailbox 123, their 22), as service files may count as theirs.

**Nothing is suspended on this branch alone: selective suspend stays off until `power-usb-1` is merged too.** That branch, on the power stack, has `power.service`'s `grant usb.power.tx send` and power's sending, and until a policy comes the bus suspends nothing.

`suspend_due` takes at most 8 due ports a pass, with no allocation in the loop. Any more stay due and are taken at the next pass, a moment later. Track E checked this branch and found nothing to change.

**Why only unclaimed devices:**
- **No resume path is needed:**
  - nothing sends such a device a transfer;
  - unplugging takes its link out of U3, and the port event clears the mark;
  - a controller reset puts every link back in U0.
- **Hubs:** a hub's own port is never suspended, because hubs are kept as driven.
- **Devices below a hub:** they are not suspended yet. That needs the hub's SET_FEATURE(PORT_SUSPEND), which is a later step.

## How I checked it

- **`usb` (50 tests, 3 new):**
  - `suspend::tests`: the written value keeps power and the wake bits, and writes neither PED nor a change bit; `may_suspend` is refused for a link not in U0, a disabled port and an empty port; `Ports` handles idle times, `due`, `next_due`, a policy that allows none, and unplugging.
  - `an_undriven_devices_port_is_suspended_once`: on the simulator, whose PORTSC now models PLS, LWS and PLC, and checks xHCI 1.2 5.4.8's rules by assertion. An audio device nobody drives has its slot disabled and its port suspended. The port stays enabled, the link change is said, and the port is not suspended again.
- **`devices`:** `usb_power` round trip, refusals, a later version's longer message, and the minimum idle time.
- `cargo check --release` of usb and init.
- **Boot tests: for the night.** The q35 boot test with an undriven device (e.g. `-device usb-audio`) comes with `power-usb-1`, since a boot of this branch alone suspends nothing.

## Bugs

None found in this step.

## What is still missing

- **power's side** (`power-usb-1`): it sends `Policy::step1()` at start and again every 60 s, which covers a restart of the bus.
- **Devices below hubs.**
- **The classes**, each only once a boot proves it safe:
  - HID with remote wake armed;
  - sticks when not mounted, through usbstorage;
  - serial adapters with no port open, through usbserial.
  - Resume-before-transfer then has to cover every class message, SerialOut included (Track E's condition).

## Testing note

If a device that should work is reported `suspended`, it was not driven. Look for its `not driven` line just before. Unplugging and plugging it back wakes it.
