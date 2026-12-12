# Bluetooth's HCI over USB: commands, events, a controller started, devices found (bt-1: K219's first step)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09. The user's day of development: Track E's fourth branch. K219 ("Bluetooth: USB controllers, keyboards, mice and headsets") is one of the items added that day (docs/items/era-15.md, on `lanes-1`).*

## Why

- **Every laptop's Bluetooth is a USB device** - the radio soldered inside is on the internal USB bus, as a dongle is on an external port - and speaks one protocol: HCI, the Bluetooth Core Specification's Host Controller Interface. A Bluetooth keyboard or mouse is the common case K219 names.
- **The first step is the part with no hardware in it:** packets, the controller's start and finding devices are pure protocol, and can be built and tested on the host before anything is plugged in. QEMU no longer has a Bluetooth device (`usb-bt-dongle` was removed), so the host tests are all there is until a real radio.

## What changed

**The `bluetooth` crate** (new, host-tested):
- **Packets:** commands (`Command`: opcode - group and command - length, parameters), events (`Event::parse`, `command_complete`, `command_status`), ACL data headers (handle, boundary flags, length). Opcodes and event codes for what is used, named as the Core specification names them.
- **`Assembler`:** over USB events come from an interrupt endpoint in packets of 16 or 64 bytes; an event of up to 257 bytes is put together from them, the header itself possibly split, and anything past the event's length dropped.
- **`Controller::start`** against `Transport` ("send this command; the next event; wait a little"): Reset, Read Local Version, Read Local Features (LE or not), Read BD_ADDR, Read Buffer Size, Set Event Mask (inquiry, connections, names, LE meta), and for an LE controller LE Host Supported and the LE event mask. Each answer is the Command Complete with *its* opcode - other events coming meanwhile are passed over - and a status of 0; a failure, no answer in a second, or a Hardware Error event is said.
- **Finding devices** (`scan`, `next_found`): LE active scanning (the name comes in the scan response, after the advertisement - merged into the same device) and classic inquiry (the General Inquiry Access Code; Inquiry Result's arrays, Inquiry Result with RSSI, Extended Inquiry Result's name). Each device: its address, LE or classic, its RSSI, name, appearance (LE) or class (classic), and `is_input` - a keyboard, mouse or gamepad, by the HID appearance category or the "peripheral" major class.
- **Advertising data** (`ad`): the length-type-value fields, the name (complete, else short), the appearance; a field whose length runs past the end ends the reading.
- `is_usb_controller`: class E0, subclass 01, protocol 01 - for `usb` to know one when it sees one.

`kernel64-test`, the big-endian list and the coverage list run `bluetooth`'s tests.

## How I checked it

**Host tests** (`bluetooth`, 8): a simulated controller answering as the Core specification says, every event cut into 16-byte packets and put together by `Assembler` on its way: the start's commands in order and the answers read (address printed most significant first, version, maker, buffers, LE); a controller without LE not asked for it; a failing status, a silent controller (timed out after a second), a hardware error; LE scanning finding a keyboard, a mouse and something else, a name arriving after the appearance; classic inquiry with two devices in one Inquiry Result (the arrays one after another) and one Extended Inquiry Result with its name; an event put together from one-byte packets, the next event after it, and a packet longer than its event; commands, Command Status and ACL headers byte for byte; advertising data with a bad length. All passed.

**No boot test:** nothing in the running system uses the crate yet, and QEMU has no Bluetooth device.

## Bugs

None found: the eight tests passed on their first run.

## What is still missing

- **`usb` handing a Bluetooth device to a class driver** of its own - a `bluetooth` program, as sticks go to `usbstorage` (K78) - with the control requests and the interrupt and bulk endpoints as the transport.
- **Pairing** (Secure Simple Pairing, LE Secure Connections) and the keys kept on disk; **L2CAP** and its channels; **HID** over L2CAP (classic keyboards) and over GATT (LE ones), into `input`'s events; **A2DP** for headsets, into the sound service.
- A window or command to scan and pair; a real radio (Intel's and Realtek's need their firmware loaded first, by vendor commands).

## Testing note

`bluetooth`'s host tests are part of `kernel64-test`; there is no boot test.
