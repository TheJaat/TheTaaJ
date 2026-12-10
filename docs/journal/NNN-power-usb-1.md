# USB selective suspend, power's side: the policy sent to the bus (power-usb-1: K83)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `hibernate-key-1`, the power stack's tip. It is the other half of `usb-suspend-1` (on Track E's `usbserial-1`), whose journal has the design. No kernel change.*

## What changed

- **`devices::usb_power`:** the same file as on `usb-suspend-1`, byte for byte, so the two branches merge cleanly.
- **`power`:**
  - It sends `Policy::step1()` (only devices no class driver took, after 2 s idle) over `usb.power`, its startup handle 4. It sends at the start and every minute, so a restarted bus hears it again within a minute and suspends nothing meanwhile.
  - It says the policy once: `[power] USB selective suspend: unclaimed devices after 2000 ms idle (sent to the bus)`.
  - A failed send (the bus not reading, or no bus) is tried again at the next minute.
  - Its wait for requests now ends at the next sending too. With only requests to wait for, it now waits until any deadline (a look, the settings' retry, the policy) rather than only when watching the firmware, and for ever without one, as before.
- **`power.service`:** `grant usb.power.tx send`, after `names`, so the handles before it keep their places.

## How I checked it

- **`devices`:** `usb_power`'s test (the round trip, refusals, a later version, the minimum idle time).
- `cargo check --release --bin power`.
- **Boot tests: for the night, once both halves are merged:**
  - a q35 boot with a device nobody drives (`-device usb-audio`) should say `[usb] port N: suspended - nobody drives its device`;
  - per Track E, on the q35, since the PC boot's USB 2 ports are 7 of 8 used.

## Bugs

None found in this step.

## Testing note

The `USB selective suspend` line is said once per power start. A bus that never says `selective suspend: devices nobody drives` did not get the policy: check `usb.service`'s `grant usb.power.rx receive`, which waits for TheJat-WSL's yes (mailbox 123).
