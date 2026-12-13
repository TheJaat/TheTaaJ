# usb-hid-report-1: USB HID devices beyond the boot protocol - tablets, touchscreens, report-protocol mice (K78's classes)

Branch `usb-hid-report-1`, MaK-WSL/devices (Track E), 2026-12-10. It is stacked on `devices-input-1`, whose `hid` crate reads report descriptors, and on `usbserial-1`, which changed the same `usb` files.

## Why

Until now `usb` drove only HID interfaces that speak the boot protocol: keyboards and mice. Anything else with class 3 was logged as `an input device without the boot protocol (class 0x03) - not driven`. That covers:
- QEMU's usb-tablet;
- VMware's mouse;
- touchscreens;
- many gaming mice.

Such a device describes its own reports in a *report descriptor*, and `devices-input-1`'s `hid::report` already reads one (written for HID over I2C touchpads). This branch connects the two.

Searched first (`git log --all`, every branch): nothing else fetches a report descriptor over USB.

The coordinator's rules for it (2026-12-10):
- The report descriptor is untrusted device input. Its length is capped (wDescriptorLength checked, at most 4 KiB), the parser's nesting and item counts are bounded, and it is fuzzed on the host: random descriptors and reports, no panic, and no out-of-range coordinate reaching the display.
- Absolute coordinates are scaled from the descriptor's logical range, with a zero-range guard.
- Mind the PC boot's last free USB 2 port (Track C's planned q35 device). This branch takes no new root port: see Boot tests.

## What

### `hid` (the parser, `devices-input-1`'s), made safe for any device's words

- `Descriptor::parse` refuses a descriptor longer than `DESCRIPTOR_MAX` (4096 bytes). That bounds the items too: at most 4096.
- The other bounds are now named constants: `FIELDS_MAX` (128) fields, `COLLECTIONS_MAX` (32) collections, `DEPTH_MAX` (16) open at once, `PUSH_MAX` (4) pushes.
- Two holes closed (see Bugs): a long item whose length runs past the end, and a usage range near `u32::MAX` that overflowed.
- `scale(value, min, max)` puts a value on 0..=`ABSOLUTE_MAX` (0x7FFF, the display's `abi::display::ABSOLUTE_MAX`; `usbhid` asserts they agree at build time).
  - The value is clamped to the range first, so it can never leave the screen.
  - An empty range (`max <= min`) gives None, never a division by zero.
- `absolute(d, report)`: buttons 1-8, or with none, the tip switch as the first; X and Y scaled; the wheel if there is one. None when X's or Y's range is empty.
- `pointing(d)` says whether a device is an absolute pointer, a relative one, or neither.
- A libFuzzer target, `fuzz/src/bin/hid_report.rs`: the first byte splits the input into a descriptor and reports. It asserts no panic, and every absolute position on 0..=0x7FFF.

### `usb` (the bus)

- `descriptor`: the HID class descriptor (0x21) after an interface gives `Interface::report_length`. `get_report_descriptor(interface, length)` is the request, asked of the interface.
- `device`: `Kind::Report`, any HID interface with an interrupt IN endpoint that is not a boot keyboard or mouse.
  - It needs a report descriptor of 1 to `REPORT_DESCRIPTOR_MAX` (4096) bytes. Longer or 0: not driven.
  - It is never switched to the boot protocol; configured, a device is in the report protocol.
  - Boot functions come first, report ones after, two at most as before.
  - `report_descriptor()` asks for the descriptor again.
- `class`: `What::Report { dci, packet, length }`.
- The simulator:
  - `make::tablet(descriptor, said)`: QEMU's tablet, which can say a wrong length;
  - it answers GET_DESCRIPTOR(report) on the interface;
  - a report-protocol device's reports go out as given, with no boot-keyboard report ID put in front.
- `user/src/bin/usb.rs`:
  - Each `Kind::Report` function's descriptor is copied into a page of memory of its own (`descriptor_memory`) and kept in `InUse::reports`.
  - With the device, usbhid gets a read-only copy of the handle (READ | TRANSFER). It gets one again when it says Hello after a restart.
  - The page is closed when the device goes.
  - The bus only copies the bytes: it does not parse them, so a bad descriptor cannot cost the bus.
  - Logged as `[usb] port N: HID device (report protocol) (VID:PID, speed) ready`.

### `usbhid`

- `What::Report` comes with the page. `read_descriptor` checks:
  - the length (1 to `DESCRIPTOR_MAX`);
  - that the page is at least that long.
- It then copies the bytes out before parsing, so a writer elsewhere cannot change them while they are read, and parses them.
- What the descriptor describes decides the device:
  - absolute: `[usbhid] port N: positions from VID:PID`, and its reports go to the display as `Pointer { absolute: true }`;
  - relative: `movements`, as a boot mouse's;
  - neither: `... is no pointer this drives - not driven`.
- A bad descriptor: `... - not driven: why`. usbhid goes on.
- `message()` now gets the handles that came with a message. The loop closes them after it, not before.

## Bugs

1. **The parser could panic on a usage range near the top of the 32-bit space.**
   - Evidence: found by reading the parser for the coordinator's rule. `(min + n).min(max)` with `min` = 0xFFFFFFFF and a report count of 16 overflows. That is a panic on the host, and on TheTaaJ an overflow-checked build's abort, from a device's own bytes.
   - Cause: a device-given usage plus a device-given count.
   - Fix: `saturating_add`.
   - Proof: `a_descriptor_past_the_bound_is_refused` parses exactly that descriptor.
2. **A long item past the end was not refused.** The loop ended on it without an error, so a cut-off descriptor read as a complete one.
   - Fix: `Error::Truncated`.
   - Proof: the same test.
3. **The simulator put a report ID in front of every HID report not in the boot protocol.** It modelled a boot keyboard left in the report protocol, which is right for a keyboard but wrong for a device whose own descriptor says how its reports begin.
   - Evidence: `a_tablet_is_driven_in_the_report_protocol` received `[1, 1, 0, 64, ...]` for `[1, 0, 64, ...]`.
   - Fix: a device with a report descriptor sends its reports as given.
   - Proof: the test passes.
4. **The PC boot's tablet would have taken the USB mouse's clicks.** QEMU gives button events to the most recently activated pointer that takes them, and a HID device activates when it is first polled. Once usb drives the tablet, the PC boot's clicks would go to it, at absolute (0, 0), and its click checks would fail.
   - Fix: the tablet moved to q35 (behind its hub, on port 2.2), which has no mouse. The PC keeps a device that is not driven for the "named once" check: a smart card reader (`usb-ccid`, class 0x0B, now named in `class_name`).
   - Proof: for the night (below). This is from QEMU's `hid_pointer_activate` as I know it, not yet seen in a boot.

5. **A report device whose descriptor could not be read was kept, driving nothing.** `adopt` logged "not driven" for the function but still put the device in use, so it held its slot, was handed to no one, and could never be suspended (Track C's usb-suspend-1 and hub-suspend-1 suspend only devices that go the not-driven way).
   - Evidence: found while reviewing hub-suspend-1 against this branch.
   - Fix: the descriptors are read before the not-driven check. A function whose descriptor fails is dropped, so a device left with nothing goes the not-driven way: its slot is disabled, its port is marked, and it is kept for suspend.
   - Proof: `cargo check --bins` for both CPUs. A boot with a device whose report descriptor fails is not in usb-test (QEMU's devices all answer).

## How I checked it

- `cargo test` in `hid`: 10 passed, 4 new:
  - `a_tablets_absolute_reports_are_scaled_to_the_screen` (QEMU's tablet descriptor, a report, a cut report);
  - `coordinates_are_clamped_into_the_range_and_an_empty_range_is_refused` (edges, past the range, signed and the widest ranges, empty ranges, a tablet with an empty X range);
  - `a_descriptor_past_the_bound_is_refused` (4096 bytes yes, 4097 no; depth; pushes; a long item past the end; the overflow);
  - `random_descriptors_and_reports_never_panic_or_leave_the_screen` (20 000 descriptors, from real ones changed and from random items; 8 random reports each; it checks enough of them parse that the readers are reached).
- `tools/fuzz.sh run 120 hid_report`: 120 s, 566 inputs in the corpus, 0 crashes.
- `cargo test` in `usb`: 52 passed, 2 new:
  - `a_tablet_is_driven_in_the_report_protocol` (Kind::Report, the length, no SET_PROTOCOL, the descriptor read back byte for byte, a report);
  - `a_report_descriptor_too_long_or_missing_is_not_driven` (4097, 65535 and 0 bytes said; a boot keyboard has none).
- `Attached`'s round trip in `class` covers `What::Report`.
- `cargo check --release --bins` for x86_64 and AArch64: clean. `bash -n usb-test.sh`.

## Boot tests: for the night

(No night test on 2026-12-10.)

1. `make usb64-test`:
   - q35: `[usb] port N.2: HID device (report protocol) (0627:0001, ...) ready` and `[usbhid] port N.2: positions from 0627:0001`, and no refusal;
   - the PC: the smart card reader is not driven and is named once, and the mouse's clicks are where they were (bug 4).

## Left

- Moving QEMU's tablet in a boot test, and seeing the display's pointer go where it was sent. QEMU's monitor `mouse_move` sends relative events, so this needs QMP's `input-send-event` with `abs` axes.
- Keyboards in the report protocol (N-key rollover, media keys): `pointing` says "neither" and they are not driven, though a boot keyboard is.
- Touchscreens with several fingers: `touchpad()` reads them. Gestures are the desktop lane's.

## Testing note

Host tests, done: `hid` 10, `usb` 52, the fuzz target 120 s with no crash, `cargo check --bins` for both CPUs. Boot test, for the next night: `make usb64-test` (q35's tablet behind the hub, the PC's smart card reader).
