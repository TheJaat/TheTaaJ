# usbnet-1: USB network adapters (CDC-ECM), served as a network card

Branch `usbnet-1`, MaK-WSL/devices (Track E), 2026-12-10, in TheTaaJ and TheKernel (TheBootloader unchanged).

It is stacked on `usb-hid-report-1`, with Track C's `hub-suspend-1` (and so `usb-suspend-1`) merged in. **Merge order:** `usb-suspend-1`, `hub-suspend-1`, `usb-hid-report-1`, then `usbnet-1`. TheJat-WSL's `net-usb-1` (net's side) is stacked on this branch.

## Why

A USB network adapter is the only network many machines can have: a laptop without a port, or a phone tethered by cable. QEMU emulates one (`usb-net`), and so do many dongles. All of them speak CDC-ECM, the Ethernet Control Model, which is a plain one (RNDIS and NCM come later).

Searched first (`git log --all`, every branch, `docs/items`): there was no earlier USB network, CDC-ECM, RNDIS or NCM work.

The coordinator's conditions (2026-12-10):
- Every frame and notification from the device is untrusted: lengths are checked against the buffer and Ethernet's limits, and fuzzed on the host.
- The address from the iMACAddress string is validated: 12 hex digits, not multicast, not all zeros. Otherwise the adapter is refused; an address is never made up silently.
- The adapter is served through the existing card protocol unchanged, as rtl8168 does.
- net's service files and `net.rs` are TheJat-WSL's. I asked in the mailbox (140 and 141); they answered (their 25) that they write net's side themselves on `net-usb-1`.

## What

### `usb::net` (new): what an ECM adapter says, checked

The specification is USB CDC 1.2's ECM 1.2:
- section 3 for the transfers;
- 5.4 for the Ethernet Networking descriptor;
- 6.2.4 for the packet filter;
- 6.3 for the notifications.

`ecm(bytes)` finds the adapter in a configuration's bytes:
- the control interface: class 0x02, subclass 0x06;
- its Union descriptor, which names the data interface, and its Ethernet Networking descriptor, which gives the address string and the largest frame;
- its interrupt endpoint for notifications;
- the data interface's alternate setting that has both bulk endpoints.

Lengths are walked as `descriptor::configuration` walks them: a descriptor of length 0, or one that runs past the end, ends the walk. Refusals, each with a reason for the log:
- no Union, or one that names the control interface itself;
- no Ethernet descriptor, or address string 0;
- no data setting with bulk IN and OUT (setting 0, ECM's "off", does not count);
- frames said to be shorter than Ethernet's (wMaxSegmentSize below 1514).

`address(string)` reads the address:
- exactly 12 UTF-16 characters, each a hexadecimal digit;
- not multicast (the group bit, which all-FF has too);
- not all zeros.

`notification(bytes, control)` reads NETWORK_CONNECTION (the cable) and CONNECTION_SPEED_CHANGE. A notification is read only when it is well-formed (request type 0xA1, lengths exact) and for the adapter's own control interface. Anything else is ignored.

`Assembler` puts frames back together from the pieces their bulk IN transfers bring. Each transfer asks for `PIECE` (1024) bytes, a whole number of packets at every speed, so a piece shorter than that is the frame's end:
- a short packet, or a zero-length one after a frame that filled its last packet.
- A frame that would grow past 1514 bytes is dropped whole at its end. It is never written past the buffer.
- A frame shorter than 14 bytes is dropped.
- A failed transfer drops the frame it was part of.
- A piece longer than asked for is not one, and drops its frame.

`zero_length_after(length, packet)` says when a frame sent must be ended by a zero-length packet: when it fills its last packet.

### `usb`: found, set up, a third endpoint

- `descriptor`: `get_descriptor_at` (configuration *n*), `get_string`, `set_interface`, `class_to_interface`.
- `device::set_up` looks for ECM in the first configuration, then in the others (up to 4). QEMU's usb-net, and many phones, have RNDIS's configuration first. `set_up_network`:
  1. reads and checks the address first, so an adapter with a bad address is never configured;
  2. chooses the configuration and sets up the endpoints;
  3. puts the data interface in its bulk setting (SET_INTERFACE);
  4. sets the packet filter (frames to it, broadcasts, all multicast). An adapter that stalls this keeps its own filter, which ECM says passes at least those;
  5. asks the bulk IN and the notification endpoint for their first piece.
- `xhci`:
  - a device has up to three endpoints beyond endpoint 0. The third ring and its 512-byte buffer sit in the endpoint page's unused room (`layout::THIRD_RING`, `THIRD_BUFFER`), so no new DMA memory is needed.
  - `configure_bulk_and_notify` sets up the bulk pair and an interrupt IN with one Configure Endpoint. It refuses a notification endpoint numbered 0 or at the bulk IN's DCI.
  - `bulk_out_frame` sends a frame in pieces of the endpoint's buffer (1 KiB, a whole number of packets), then a zero-length packet when one is owed (`bulk_zero`: one TRB of no bytes; `bulk_at` gives none for a length of 0).
- `class`, in the protocol between the bus and its class drivers:
  - `What::Network` (out and in DCIs, the notification DCI, the OUT packet size, the control interface, the checked address);
  - `Message::NetIn` (a piece, or "lost");
  - `Message::NetOut` (a whole frame, answered with `Done`).
  - Notifications travel as `Report`s. `MESSAGE_MAX` is now `NetOut`'s 1522 bytes, still far under a channel's 16 KiB. `SERIAL_OUT_MAX` stays what it was (bug 3).

### Programs

- `usb`:
  - hands an adapter to `usbnet` and passes each piece and notification on as it came, asking for the next;
  - sends a `NetOut` out of usbnet's own adapter only (any other slot is refused and logged);
  - lets go of an adapter whose endpoints only fail, as it does a HID device.
  - Its channel to usbnet comes in init's description message, not as a startup handle (bug 4).
- `usbnet` (new) serves the adapter with `taaj::nic_service::serve`, the same as e1000 and rtl8168, as "nic.usb":
  - It does not read its request channel until an adapter is attached, so INFO is only ever answered with a checked address.
  - It serves one adapter at a time.
  - Pulled out: the link is down and sends are refused. The same adapter back: served again. A different one (another address): usbnet ends and init starts it again, so a card's address never changes under the network stack while it is served.
  - It has no interrupt to wait on (usb's channel is not one), so `serve` runs polled: usb's messages are taken each time round and at least once a tick. A frame may wait up to a tick (10 ms) before net sees it. Every waiting piece is taken each time, so throughput is not bounded by this.
  - At most 8 frames are in flight to usb; past that the card is "full".
  - It answers init's pings from `receive`, since `serve` has no place for them.
- `usbhid`: the new kinds and messages are not its own (exhaustive matches).

### init and the service files (shared; announced in mailbox 140 and 141 and to the coordinator)

- `init.rs`: the pairs `usb.net.link`, `usbnet.ping.tx` and `usbnet.in`, and their names. usb's end of `usb.net.link` goes in usb's description message as its last handle.
- `init.conf`: `start usbnet`, after usbserial.
- `usbnet.service` (new): `when usb`, `unless recovery`, `serves nic.usb usbnet.out send`, watched by pings.
- `usb.service` is unchanged (bug 4). Mailbox 141 proposed one line there; it was not needed after all.
- TheKernel: `usbnet` in both program tables (`programs.rs`).

**A known limit: usb has every startup handle a program can be given.** It has all eight (`abi::SPAWN_HANDLES_MAX`): its controller, DMA, description, the hid and storage links, pings, the serial link, and power's policy (Track C, 7). That is the limit on TheKernel's `main` as of 2026-12-10 (8). TheKernel `desktop-3` (K204, 1a88c67) raises it to 16, and the desktop and browse branches carry that, but `main` does not yet. So "at the limit" holds only until `desktop-3` is merged.
  - Until then, the next class driver's channel must come the same way, in init's description message.
  - After it, the usbnet link could be a plain startup handle (8). The description-message route stays for now: it works under either limit, and keeps this branch independent of `desktop-3`. Moving it is a small follow-up once both are on `main`.

## Bugs

1. **A refused serial adapter, or a refused network adapter, was logged as "mass storage - not driven".**
   - Evidence: found by reading `adopt` while adding the network case. The not-driven line printed "mass storage" for any `storage_problem`, and serial adapters' refusals use that field too.
   - Cause: the label was fixed text from before usbserial-1.
   - Fix: the device's class name (`class_name`): "mass storage", "a modem or network adapter", and so on.
   - Proof: `cargo check --bins` for both CPUs. No test script looks for the old text (`grep`).
2. **The simulator put a HID report ID in front of a network adapter's notification.**
   - Evidence: `notifications_are_read_and_checked` received `[None]` for `[Some(Link(false))]`. The 9-byte notification began with a 1, so its request type was wrong and it was rightly ignored.
   - Cause: the simulator treats any report from endpoint 0x81 of a device without a report descriptor or hub as a report-protocol keyboard's.
   - Fix: not for a network adapter.
   - Proof: the test passes.
3. **Making the class messages longer would have broken usbserial's output.**
   - Evidence: `every_message_comes_back_as_it_went` failed on `SerialOut` with length 235 and the bytes past it zeroed.
   - Cause: `SERIAL_OUT_MAX` was `MESSAGE_MAX - 7`. With `MESSAGE_MAX` at 1522 it became 1515, and the message's length is one byte.
   - Fix: `SERIAL_OUT_MAX` is written out as before (61).
   - Proof: the test passes; usbserial's sizes are unchanged.
4. **usb cannot be given a ninth startup handle.**
   - Evidence: `user/build.rs` refused `usb.service`: "more than 8 grants". The service file check is `abi::SPAWN_HANDLES_MAX` (8), the kernel's limit for a spawn.
   - Cause: usb had eight already, with Track C's power policy as the eighth.
   - Fix (the coordinator agreed): init hands usb its end of `usb.net.link` in the description message, as its last handle, after the sticks' buffer when there is one. usb tells them apart by the message's length (the buffer's address is there only with a buffer) and closes anything else. `usb.service` needs no new line, and there is no clash with Track C's handle 7.
   - Proof: `cargo check --bins` for both CPUs, and the build's service file check passes. The boot check is usb64-test's q35 lines (below).

## How I checked it

- `cargo test` in `usb`: 70 passed, 12 of them new (`tests::net`), plus the new messages in `class`'s round trip and refusals:
  - `qemus_usb_net_is_found_in_its_second_configuration_and_set_up`: full, high and SuperSpeed; configuration 1 chosen, not RNDIS's 2; setting 1; the filter; the address; DCIs 5, 4, 3.
  - `a_refused_packet_filter_is_not_a_failure`.
  - `frames_come_in_whole_and_bad_ones_are_dropped`, at each speed:
    - frames of 60, 1024 (a zero-length packet after it), one packet, 1514, 14 and 1025 bytes come out whole and in order;
    - frames of 1515 and 3072 bytes are dropped as too long, 13 bytes as too short, and the next one arrives intact.
  - `frames_go_out_whole_with_a_zero_length_packet_when_needed`: the simulated adapter's wire receives each frame exactly; the zero-length packets counted.
  - `an_adapter_with_a_bad_address_is_not_driven`: multicast, all-FF, zero, 11 and 13 digits, a non-hex digit, colons, empty, no string at all. Each is refused with its reason and never configured.
  - `addresses_are_read_as_ecm_says`: mixed case; not a string descriptor; a lying length byte; a UTF-16 character beyond ASCII.
  - `unusable_ecm_descriptors_are_refused`: each refusal; ACM is not ECM; a configuration cut short; a total longer than the bytes.
  - `a_notification_endpoint_on_the_bulk_in_one_is_refused`.
  - `notifications_are_read_and_checked`, directly and through the simulated controller.
  - `the_assembler_never_makes_a_frame_it_was_not_given`.
  - `everything_an_adapter_says_is_fuzzed`:
    - 20 000 configurations, mutated from a good one or made of noise, with address strings and notifications;
    - then 50 000 pieces of every length with lost transfers mixed in;
    - every frame is 14 to 1514 bytes and exactly the pieces since the last end.
  - `adapters_with_mutated_descriptors_are_driven_or_refused`: 400 mutated adapters attached through the simulated controller. No panic, and every driven one has an address that passed the checks.
- `cargo check --release --bins` for x86_64 and AArch64: clean. Clippy: nothing new in the files changed.
- The kernel's `cargo check` for both CPUs (the program table).
- `bash -n usb-test.sh`.

## Boot tests: for the night

(No night test on 2026-12-10.)

1. `make usb64-test`, its q35 boot, with QEMU's `usb-net` behind the hub on port 2.3 (`-netdev user,id=usbnet0 -device usb-net,bus=xhci.0,port=2.3,netdev=usbnet0,mac=52:54:00:12:34:58`). Expected:
   - `[usb] port N.3: a network adapter (0525:a4a2, full speed), 52:54:00:12:34:58 - to usbnet`;
   - `[usbnet] port N.3: CDC-ECM adapter (0525:a4a2), address 52:54:00:12:34:58 - served as nic.usb`;
   - no refusal, and no `[init] usbnet ended`.

   The speed and the IDs are QEMU's `dev-network.c` as I know it. If the boot shows otherwise, the pattern is what changes.
2. Frames over it: with TheJat-WSL's `net-usb-1` (net uses `nic.usb`), DHCP from QEMU's user network on the adapter. That test is theirs, on their branch.

## Left

- RNDIS (QEMU's first configuration, and Windows-era phones) and NCM (newer phones; several frames per transfer).
- Several adapters at once; usbnet serves the first.
- An interrupt-like wake for usbnet: a way for `nic_service::serve` to wait on a channel as well as an interrupt, so frames do not wait up to a tick. That is `nic_service`'s owner's to decide.
- ECM's multicast filter list (SET_ETHERNET_MULTICAST_FILTERS): all multicast is asked for, and net filters.
- usb is at the 8-handle spawn limit of `main` today (above); `desktop-3` raises it to 16.

## Testing note

Host tests, done: `usb` 70 (12 new for usbnet-1, two of them fuzzing), `cargo check --bins` for both CPUs, the kernel's check for both. Boot test, for the next night: `make usb64-test`, q35's usb-net behind the hub (port 2.3), handed to usbnet and served as nic.usb.
