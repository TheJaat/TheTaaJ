# USB selective suspend behind hubs (hub-suspend-1: K83)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `usb-suspend-1`, after Track E checked it. Track E's yes for usb-suspend-1 covered `usb/src/device.rs`. No kernel change.*

## What changed

`usb-suspend-1` suspended undriven devices only on root ports. This step does the same for undriven devices behind a hub, through that hub:

- **`device::suspend_below(controller, hub, port)`:**
  - On a USB 2 hub it sends SET_FEATURE(PORT_SUSPEND).
  - On a USB 3 hub it sends SET_FEATURE(PORT_LINK_STATE) with U3 in wIndex's high byte (USB 3.2, 10.16.2.10).
  - It acts only when a device is there, the port is enabled and the port is not suspended already (on USB 3, the link must be in U0).
  - It returns whether the hub's port status then says suspended: bit 2, or link state U3.
  - It never touches the change bits. The hub's own report says a resume or an unplugging.
- **`descriptor`:** `PORT_SUSPEND`, `PORT_LINK_STATE`, the status bits, and `hub_port_link_state`.
- **`suspend::Beneath`:** a table of the undriven devices behind hubs.
  - Each entry holds the root port, route, the hub's slot and port, since when the device is idle, and whether it is suspended.
  - At most `BENEATH_MAX` (16) devices; beyond that a device is left awake and the bus says so.
  - Operations: `take_due`, `next_due`, `woke`, `gone_within`.
- **`usb.rs`:**
  - An undriven device behind a hub goes into `beneath`. The hub's later reports of that port then do not enumerate it again: a change with the device still there (a resume) makes it idle from then on, and a change with it gone forgets it.
  - Unplugging the hub or the root port forgets everything behind them.
  - Devices that are due are suspended through their hub, after checking that the hub is still the one in that slot (`hub_above`). The bus says `[usb] port P.R: suspended through its hub - nobody drives its device (selective suspend)`.
  - The main loop's wait also ends when the next one behind a hub is due.
  - The same policy as on root ports, from power: off until `power-usb-1` is merged; undriven devices only; never a hub and never a device handed to a class driver.

## How I checked it

- **usb host tests: 53 pass** (50 before, three new).
  - `an_undriven_device_behind_a_hub_is_suspended_through_it`: on a USB 2 hub and on a USB 3 hub. The device is suspended once, an empty port is not, a second try does nothing, and unplugging ends the suspension.
  - `a_device_swapped_on_a_hub_port_between_reports_is_a_connection_change` (Track E's check): a device swapped between two of the hub's reports is reported as connected and changed, and the new device attaches.
  - `devices_behind_hubs_are_kept_until_gone_and_suspended_once_due`: the table's timing, resume, forgetting by route, and the full table.
  - The simulator's hub ports now model suspension: USB 2's status bit 2, USB 3's link state 3, and PORT_LINK_STATE's index. It refuses a suspend of a port that is not enabled or is suspended already.
- `cargo check --release --bin usb`.
- **Boot tests: for the night, after `power-usb-1` merges.** Agreed with Track E: on the q35, a `usb-hub` on root port 3 with `usb-audio` at 3.1 (Track E's tablet is at 2.2 and the stick at 2.1). It should print the line above. On the PC boot, Track E's `usb-ccid` (class 0x0B, undriven) on a root port is the target for usb-suspend-1's root-port line.

## Bugs

- **An undriven device behind a hub could be enumerated again.** Such a device was kept nowhere, so any later report of its port by the hub (a change bit) found it "not present" and enumerated it again, which also resets it. It is now kept in `beneath` and is not enumerated again. No boot has shown this; it was found by reading the code.

- **Found in Track E's check: a device swapped on a kept port was never attached.** For a port with an entry in `beneath`, any report with the device connected only reset its idle time. So if a device was unplugged and another plugged in between two of the hub's reports, or a disconnect was missed, the new device was never enumerated.
  - Cause: the connection-change bit in `hub_port_change`'s answer was ignored.
  - Fix: connected and unchanged (a resume or a link change) re-times the entry; a changed connection forgets it and goes on to `attach_below` as for any port.
  - Proof: the new sim test above.

## Testing note

A resume reported by the hub makes the device idle again, and it is suspended again after the policy's idle time. A device that wakes and stays awake without the hub saying so stays marked as suspended until it is unplugged; that is harmless, because nothing drives it.
