# usb-hub-deep-1: a slow device behind a full-speed hub behind a high-speed one goes through the high-speed hub's translator (K2)

*Journal entry #1069 · MaK-WSL/devices, 2026-12-18. On `main` (63ee58680). TheTaaJ: usb/src/device.rs, usb/src/xhci.rs, usb/src/tests/mod.rs. No kernel, ABI or test-script change.*

## Why

K2's row says what is left: "real hardware, a hub behind a hub in a boot test". The boot test turned out to exist already: `usb-two-test.sh` (k76-usb-two, entry 822, 2026-12-14) puts a hub on the second controller's port 2, a hub on its port 2.1, and six mice and a keyboard on ports 2.1.1-2.1.7, requires `[usb] port N.1: a hub (0409:55aa, full speed), 8 ports` and every device's `ready` line, and types on that keyboard. Depth two is booted every full test; K2's row is stale on that point (left as it is: no row edit without the user's say - for the next rows audit).

What QEMU cannot boot is the other half of depth: its `usb-hub` is a USB 1.1, full-speed hub, so the transaction translator - the high-speed hub that carries a low- or full-speed device's traffic as split transactions - is never used in any boot. Reading that path for depth two found a bug a real PC would meet: a keyboard behind a monitor's full-speed hub, behind a high-speed hub.

## What changed

- `device::translator_for` (new, pure): the translator a device goes through, as the slot context's TT Hub Slot ID and TT Port Number (xHCI 6.2.2). Only a low- or full-speed device has one. Behind a high-speed hub: that hub, on that port. Behind a full- or low-speed hub: the one that hub goes through - a full-speed hub is no translator, so the split transactions are the nearest high-speed hub's, on the port its branch hangs from. A full-speed hub on a root port (QEMU's): none, at any depth.
- `Controller::translator(slot)` (new): the translator a slot's device goes through, read back for the hub's children.
- `attach_below` uses both instead of "only if the hub itself is high speed".

## Bugs

**A full- or low-speed device behind a full-speed hub behind a high-speed hub was addressed with no translator.**
- *Evidence:* reading `attach_below` (device.rs): `translator = (hub.speed == High && speed is Low/Full).then_some((hub.slot, port))`. For a full-speed hub on a high-speed hub's port 2, the full-speed hub itself got (high-speed hub, 2) - right; but a keyboard on that full-speed hub's port then got `None`, since its own hub is not high speed. xHCI 6.2.2: "TT Hub Slot ID: if this device is Low-/Full-speed and connected through a High-speed hub, this field shall contain the Slot ID of the parent High-speed hub", and TT Port Number "the port number of the parent High-speed hub" the device is reached through.
- *Cause:* the translator was taken from the device's own hub only, not inherited down a full-speed branch.
- *Fix:* `translator_for` inherits the full-speed hub's own translator.
- *Proof:* `slow_devices_go_through_the_nearest_high_speed_hub` - (4, 2) for a keyboard on a full-speed hub on high-speed hub 4's port 2; none behind QEMU's full-speed hub on a root port, none for high- and SuperSpeed devices. Mutation: the full-speed case answering `None` (the old behaviour) fails it. No boot can show it: QEMU has no high-speed hub.

Also read for depth, found right: `route_below` (a nibble a tier, port capped at 15, at most five tiers), `tiers` for SET_HUB_DEPTH, the hub bit and port count in the slot context. Left as they are: MTT (0: a multi-TT hub's default interface is single-TT) and TTT (0: 8 full-speed bit times, the shortest think time; a high-speed hub's own, in its hub descriptor, is not yet read - see What is still missing).

## Tests

- usb's host tests: 126 pass (one new).
- The mutation above, caught.
- `usb`'s clippy release build: no warning in the new lines.
- journal-check, lanes-check.

## What is still missing

- A high-speed hub's TT think time (its hub descriptor's wHubCharacteristics bits 5-6) is not put in the slot context's TTT; 0 is the shortest. A hub that needs more would see split transactions too close together - write it when a real PC's hub shows one.
- Multi-TT hubs used as multi-TT (alternate setting 1, MTT set): one TT per port, better for several full-speed devices at once.
- K2's real-hardware part: a real PC with a high-speed hub and a full-speed device behind a full-speed hub on it - the first boot of this fix.

## The goals

A keyboard or mouse behind a chain of hubs - a monitor's, a dock's - works on a real PC, not only in QEMU, where every hub is full speed.

## Testing note

No boot covers the changed path (QEMU's `usb-hub` is full speed, so no translator is ever set there); `usb64-test` and `usb-two64-test` should pass unchanged - their hubs are on root ports, where nothing changed. On a real PC: a full-speed device (a keyboard) behind a full-speed hub behind a high-speed hub types in the shell.
