# Devices plugged into a USB hub while the system runs

*Journal entry #261 · a step, the rest of MaK-WSL/devices' K2 (USB hubs). The user's order of 2026-12-01: "build K132, then K133's rest and K2". Written on MaK-WSL/sched's session, branch `devices-usb-hub`, not merged. It is built on `devices-manager` (K2's first part, hubs driven at start), which is to be merged first.*

## Why

`devices-manager` drove hubs, but only what was on them when the hub was found. A keyboard or stick plugged into a hub afterwards was never seen, and one taken out was never let go. A real PC often has its front ports, a monitor's ports or a dock behind a hub, so this is the usual way a device arrives.

A hub says what changed on its interrupt IN endpoint, the *status-change endpoint*. Each report is a bitmap: bit 0 for the hub itself, bit N for port N. The port's own status then says what happened (connected or not), with *change bits* the driver must clear (USB 2.0, 11.24.2.7.2), or the hub reports the port again and again.

## What changed

**The `usb` crate:**
- `set_up_hub` configures the hub's status-change endpoint (from its interface descriptor) with the same Configure Endpoint as a keyboard's, and asks it for a report of `hub_bitmap_bytes(ports)` bytes. `Attached::hub_status` is its DCI (0 for a hub without one).
- `hub_port_change(hub, port)` reads the port's status and change, clears every change bit set (connection, enable, suspend, over-current, reset), and returns whether a device is connected and whether that changed.
- `make_hub` keeps the hub's flag and port count in the slot's state, so the endpoint's Configure Endpoint, which rewrites the slot context, keeps them.

**The driver (`usb`):**
- A report from a hub's status endpoint goes to `hub_report`. For each port it names:
  - a device connected that the driver does not have at that route: enumerated (`attach_below`) and adopted (a hub behind it is driven the same way, its own status endpoint included);
  - one it has, no longer connected: let go with `detach_below`, which takes every device whose route starts with that port's (whatever was behind a hub that was pulled out);
  - otherwise nothing, and the change bits are still cleared.
- The hub is then asked for its next report. An endpoint error is recovered and asked again.
- `detach(port)`, for root ports, is `detach_below(port, 0)`.

**The simulator** (the crate's host tests):
- hub ports have a connection change bit, set by `plug_below` and the new `unplug_below`, and cleared by CLEAR_FEATURE C_PORT_CONNECTION;
- the hub's report has no HID report ID in front (bug 1).

**`qemu-boot.sh`**: in a monitor command (`!...`), `+` stands for a comma, since the comma already stands for a space. `device_add` needs commas between its options to put a device on a hub's port.

## Bugs

1. **The simulator gave the hub's report a HID report ID.**
   - *Evidence:* the new host test read the hub's bitmap as `[1]` where `[4]` (port 2) was sent.
   - *Cause:* the simulator puts a report ID (1) in front of every report on endpoint 0x81 of a device not switched to the boot protocol, as a keyboard in the report protocol sends it. A hub is no HID device, and its status endpoint is 0x81 too.
   - *Fix:* only devices that are not hubs get the report ID.
   - *Proof:* the test passes, and so do the keyboard tests that need the ID.

Nothing else was found: the boot tests passed on their first run.
## How I checked it

On MaK-WSL, in a built tree (TheTaaJ-night), under the test lock, KVM:
- **Host:** `cargo test` in `usb` passes 30 of 30. The new one, `a_hub_reports_a_device_plugged_in_later_and_taken_out`:
  - the hub's status endpoint is set up, and every port reads "nothing, no change";
  - a keyboard is plugged into port 2 and the hub reports bit 2;
  - the port reads "connected, changed" once and "connected, not changed" after, its change bit cleared in the simulated hub;
  - the keyboard is enumerated behind the hub and its report arrives;
  - it is taken out, the hub reports again, and the port reads "not connected, changed".
- **`coverage` passed:** `usb` 93.0% of lines (floor 92), every crate at or above its floor.
- **`usb64-test` passed**, all six machines. `hothub`'s log: "[usb] port 5: a hub (0409:55aa, full speed), 8 ports", then after `device_add` "[usb] port 5.3: keyboard (0627:0001, full speed) ready"; "behind the hub" typed on it; after `device_del` "[usb] port 5.3: unplugged"; "ps2 after the hub".
- **`stick64-test` passed** (booted from a USB stick, BIOS and UEFI: the driver's other side).
- **Not run:** the full `make test64`.

## What is still missing

- **USB 3 hubs.** A SuperSpeed hub has its own descriptor (0x2A), port status bits and link states. QEMU's `usb-hub` is a USB 2 (full-speed) hub, and so is everything tested here.
- **A hub behind a hub** in a boot test: the code is the same (`adopt` drives any hub it finds), and the routes grow a tier at a time (`devices-manager`'s host test), but no QEMU machine here has one.
- **Over-current**: the change is cleared and nothing else is done. A port that reports it should be switched off and the user told.

## Testing note

`usb64-test` gained a sixth machine, `hothub`: an xHCI controller with a hub on port 1 and nothing else. Once the hub is driven, the monitor adds a keyboard on its third port (`device_add usb-kbd,bus=xhci.0,port=1.3`). It must be enumerated as "port N.3", typed on, removed (`device_del`), seen to go, and the PS/2 keyboard must type again.
