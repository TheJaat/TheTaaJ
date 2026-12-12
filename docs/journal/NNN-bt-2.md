# Bluetooth radios driven: usbbt, the usb bus handing them over, L2CAP's basics (bt-2: K219's second step)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09 (night). Wave 2 of the user's day of development. **Stacked on `bt-1`** (it uses the `bluetooth` crate): merge `bt-1` first.*

## Why

`bt-1` made HCI - packets, a controller's start, finding devices - with nothing in the running system to use it. A radio plugged in was still `[usb] port N: ..., a wireless adapter (class 0xe0) - not driven`.

## What changed

**`usb` hands Bluetooth radios to a class driver of their own**, as sticks go to `usbstorage` (K78):
- `usb::device`: an interface wireless / RF / Bluetooth (E0/01/01) with an interrupt IN endpoint is a radio (`bluetooth_interface`); the device is configured and its event endpoint asked for its first packet (`Attached::radio`). Its bulk endpoints (ACL data) and its isochronous interface (audio) are not configured yet.
- `usb::class`: `What::Radio { interface, dci, packet }`, and a new message, `Command { seq, slot, length, data }` (usbbt -> bus): an HCI command, which the bus sends as the class request to the radio's interface (Core, volume 4, part B, 2.2) and answers with `Done`. The bus checks the slot is a radio it handed to usbbt. Events come as `Report`s, as a keyboard's do. `MESSAGE_MAX` grows by 4 bytes for `Command`'s header.
- The `usb` program: a sixth startup handle, the channel to usbbt - optional: without it (an older set of service files) radios are not driven, as before. Reports from a radio's endpoint go to usbbt, a radio's `Detached` too.
- `usbhid` passes radios and `Command`s over.

**`usbbt`** (new program, `user/src/bin/usbbt.rs`; `user/services/usbbt.service`, started after usbstorage, watched by pings): says `Hello`, takes the radios it is handed, and for each - through `bluetooth::usb::Hci`, over a `Pipe` whose real end is the channel to `usb` - starts the controller, says what it is, looks for devices for 5 s and says what it found:
`[usbbt] port 3: Bluetooth radio 00:1A:7D:DA:71:13, HCI version 12 (revision 0x1234), maker 0x0002, LE, ACL 8 x 1021 bytes`, then a line per device found. Event packets that arrive while a command's `Done` is awaited are kept (32 of them), so an event is never lost between two commands; init's pings are answered during the seconds a search takes.

**`bluetooth`:**
- `usb::{Pipe, Hci}`: the driver program's side, put together from the endpoint's packets - the part of usbbt that is not system calls, tested on the host.
- `discover`: inquiry and LE scanning until Inquiry Complete or the time is up (`Controller::inquiry_complete`), then scanning off.
- **`l2cap`** (new): frames (length, channel); a frame cut into ACL packets of the controller's size and put together again (boundary flags 2 then 1; a continuation without a start, a frame left half-made, and one claiming more than 1 KiB are dropped and counted); signalling commands read and written, several to a frame; the MTU in a configuration request; and `Signaller`, the answers a host owes before it serves anything - echo, information (the connectionless MTU, no extended features, signalling as the only fixed channel), "PSM not supported" to every connection, "invalid CID" to configuration and disconnection of channels never made, and a reject for unknown commands.

`kernel/kernel64/src/programs.rs`: usbbt on both architectures. init: the two channels (`usb.bt.link`, `usbbt.ping.tx`).

## How I checked it

- **Does this QEMU have a Bluetooth device?** No: `qemu-system-x86_64 -device help` (QEMU 10.2) lists none - `usb-bt-dongle` was removed upstream (deprecated in 5.x, gone since); the only "bt" names are IPMI's block transfer interface (`isa-ipmi-bt`, `pci-ipmi-bt`), which is not Bluetooth. So the radio side is host-tested only.
- **Host tests:** `bluetooth` (13): the driver's logic through a simulated pipe - every event cut into 16-byte packets, Extended Inquiry Result's 257 bytes in 17 - starting a radio and finding a keyboard by name; discovery that ends at its time with no Inquiry Complete, scanning switched off; L2CAP's fragmenting and reassembly, the signaller's answers, the MTU option. `usb` (38): a radio enumerated in the simulated controller - configured, event endpoint 0x81 at DCI 3 with 16-byte packets, its second interface left alone - and an event packet arriving there; `Radio` and `Command` messages round-trip, cut short anywhere they are refused.
- **Boot tests** (the parts touched: `usb`, init, the service files): `usb64-test`, `stick64-test`, `boot64-test` - `make usb64-test stick64-test boot64-test` (KVM, under the test lock): all passed. On all five machines of `usb64-test` init's log has `started: ... usb usbhid usbstorage usbbt power`, and on the stick machine's `poweroff` `stopped usbbt` - the new service starts, answers its pings for the whole test, and stops in order; no radio is on any of them (QEMU has none), so it waits. `boot64-test` has no USB controller: `usbbt absent`, as `usb` and `usbhid` are. The AArch64 programs (`usbbt`, `usb`, `usbhid`, `init`) build cleanly (`cargo check --target aarch64-unknown-none-softfloat`)..

## Bugs

1. **The simulated controller put a HID report ID in front of every device's interrupt data.** Evidence: the new radio test got `[1, 14, 4, 1, 3, 12, 0]` for the event `[14, 4, 1, 3, 12, 0]`. Cause: the simulator's, not the driver's - it took every device that is not a hub for a HID device in the report protocol. Fix: only a device with a HID interface (class 3) gets a report ID (`has_hid_interface` in `tests/sim.rs`). Proof: the test passes, and the keyboard tests with report IDs still do.
2. **init's table of named handles has its length written in its type** (`[(&str, Handle); 109]`): four names added, the build said `mismatched types` until it was 113. Not a bug in the running system; noted because every channel added to init meets it.

## Design notes: Bluetooth input and audio (not built)

- **Input (keyboards, mice).** Classic: HID over L2CAP (PSMs 0x11 control and 0x13 interrupt) after pairing - SDP to read the HID descriptor, then reports on the interrupt channel, which are USB HID's reports: they go to `usbhid`'s decoding (`input::usb`) unchanged, so usbbt would hand reports to the same `keys.out` / display channels usbhid uses, or to usbhid itself as a second source. LE: HID over GATT (the attribute protocol on CID 4): discover the HID service (0x1812), read its Report Map, subscribe to its Input Reports; same reports again. Order: LE first (most new keyboards and mice), then classic.
- **Pairing** needs keys kept: Secure Simple Pairing (classic) and LE Secure Connections both use P-256 ECDH and AES-CMAC - `crypto` (TheJat-WSL's) has P-256 and AES; the bonds go to a file of root's (`/etc/bluetooth/bonds`) through `keyring` (K-series). "Just works" for keyboards would let anyone in range type: a keyboard must use passkey entry (the user types six digits on it), as Linux's BlueZ asks.
- **Audio (headsets).** A2DP over AVDTP (PSM 0x19), SBC codec at least (mandatory; written from the specification, a few hundred lines), from the sound service's mixer (K47/K48's `audio` service) as a second output; HFP for the microphone needs SCO over the isochronous USB interface (interface 1), which `usb` would have to drive (isochronous transfers: not yet in `usb`). LE Audio (LC3) after that.
- **Where it runs:** all of it in usbbt (one process per radio's link layer), with a service channel `bluetooth` for a settings window to scan, pair and forget; the IOMMU already confines the radio's DMA through `usb`.

## What is still missing

Pairing, L2CAP channels' state machines, HID and A2DP (the design above), the radio's ACL bulk endpoints in `usb`, vendor firmware loading (Intel's and Realtek's radios need theirs sent by vendor commands before HCI works fully), a window for it - and a real radio: nothing here has met one.

## Testing note

`usbbt` starts on every machine with a USB controller and waits; with no radio it says nothing. No boot test drives a radio (QEMU has none).
