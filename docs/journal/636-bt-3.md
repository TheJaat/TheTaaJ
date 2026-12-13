# bt-3: Bluetooth split in two - usbbt the transport, btd the host; ACL data over USB

Branch `bt-3`, MaK-WSL/devices (Track E), 2026-12-11, in TheTaaJ and TheKernel (`bt-3` in both). K219's third step. It is stacked on `bt-2` (itself on `bt-1`), with `usbnet-3` merged in (`usb-suspend-1`, `hub-suspend-1`, `usbserial-1`, `usb-hid-report-1`, `usbnet-1`, `usbnet-2`, `usbnet-3`). Merge order: those, `bt-1`, `bt-2`, then this.

## Why

`bt-2` left one program, `usbbt`, doing both halves of Bluetooth: the USB side of a radio and HCI itself, the controller's start and the search for devices. Everything after this - connections, L2CAP, pairing, the HID and audio profiles - reads what a remote device in radio range says. That is the most exposed input a computer has: anyone nearby can send it, with no cable and no consent. Linux's Bluetooth stack has had remote bugs in nearly every one of those parsers (BlueBorne in L2CAP, BleedingTooth in A2MP and advertising reports, the HID injection of CVE-2023-45866).

The design agreed with the coordinator on 2026-12-10 (`~/scratch-taaj/trackE/bt-design.md` on MaK-WSL, summarised below) splits the halves:

| Program | Does | Does not |
|---|---|---|
| `usb` (bus) | moves HCI packets: commands, events, ACL; checks a radio is the one handed out | parse anything Bluetooth |
| `usbbt` (transport, restartable) | puts the radio's events and ACL packets together from USB's pieces, with bounds; passes whole packets to btd, and btd's to usb | read what a remote device says; decide; hold a key |
| `btd` (host, new) | HCI to each radio; later connections, L2CAP, pairing, bonds, the HID host | touch hardware; keep a key on disk unsealed |

So every parser of the air is in a program that holds no device: a bug there costs `btd` a restart, not the USB bus or the radio. A key will never reach `usbbt` or `usb`, except inside the one HCI command that gives a bonded device's link key to its radio. A radio on a UART or SDIO later needs only a new transport.

`bt-2` also drove only the radio's control and event endpoints. A radio's data - L2CAP's frames, so every keyboard, mouse and headset - goes on its bulk endpoints (ACL data, Core volume 4 part B 2.1), which `usb` did not configure.

## What changed

**`usb`, the bus:**
- A radio's two bulk endpoints are configured with its event endpoint (`configure_bulk_and_notify`, as a network adapter's are). A radio without both is refused and not configured: `the radio has no ACL endpoints`. The specification gives every radio them, and without them nothing but commands could be done.
- `usb::class` gains:
  - `AclIn` (bus -> usbbt, code 15): a piece of the radio's ACL stream, at most `ACL_PIECE` (1024) bytes, or a failed transfer;
  - `AclOut` (usbbt -> bus, code 16): one ACL packet, at most `ACL_OUT_MAX` (4 + 1024) bytes, answered with `Done`.
- `What::Radio` carries the ACL endpoints' DCIs and the OUT packet size (the message's kind is now 8, as `usbnet-3` took 4-7).
- `Command` grows to `HCI_COMMAND_MAX` (3 + 255) bytes, from 64 (bug 2). It is now code 14: `usbnet-3` took 10-13.
- Every new message is refused on decoding unless its length is exactly the message's, and within its maximum.
- The `usb` program asks the radio's bulk IN for 1024 bytes at a time and passes each piece on (`radio_said`). A failed one is said as `lost`, the endpoint recovered, and a radio whose ACL endpoint fails ten times running is let go.
- An `AclOut` goes out of that radio's bulk OUT only, at least 4 bytes (a header). It is sent with no zero-length packet after it: the packet's header says its length, and Linux's btusb sends none either. A halted endpoint is recovered.
- usbbt's channel comes in usb's description message, after usbnet's (bug 1). An init from before this sends only usbnet's, and radios are then not driven.

**`bluetooth` crate:**
- `link` (new): the messages between usbbt and btd.
  - The messages: `Hello` (either side: "I started again"), `Radio`, `Gone`, `Packet` (one whole HCI packet: a command, an event or an ACL packet), `Undelivered`.
  - Decoding checks the packet as HCI lays it out (`well_formed`): its own length field is exactly the bytes there are; a command has at most 255 bytes of parameters; ACL data is at most 1024 bytes. A message that is not exactly right is no message.
  - `Host`: the host's `Transport` to one radio over the link. While a command is waited for, what comes for others (another radio's packets, a radio plugged in) is kept, at most 32 messages, oldest dropped and counted. `Gone` or `Hello` ends the talk.
- `usb` (rewritten): the transport's side.
  - `Radio`: a radio's events put together from the interrupt endpoint's packets (the `Assembler` of `bt-1`).
  - `AclStream`: its ACL packets cut from the bulk IN's stream by their own headers. An ACL packet that is a whole number of USB packets long can run on into the next transfer; Linux's btusb joins them the same way.
  - Unlike btusb, the stream is checked. A header claiming more than 1024 bytes drops what is held and the rest of its transfer. A packet still unfinished when a transfer ends short is dropped too. The next transfer starts afresh, so one lie cannot leave the stream misaligned for the packets after it. A failed transfer drops the packet it was in. Each case is counted.
- `Transport` for `&mut T`: btd lends its `Host` to the `Controller`, and keeps what the host kept, whether the start worked or failed.

**`usbbt`** (rewritten, a transport only):
- Events and ACL packets go from usb to btd as link `Packet`s, each well-formed.
- btd's commands and ACL packets go to usb as `Command` and `AclOut`, for a radio it was handed only; anything else is `Undelivered`.
- A failed `Done` is said back as `Undelivered`. The last 32 requests are remembered for this; an older one's failure is not said, and btd's command times out.
- Drops are logged the first time, then at 2, 4, 8, ... occurrences, so a radio sending nonsense cannot fill the log.
- Restarted, it says `Hello` to usb and to btd.
- Startup handle 2 is the link to btd. An init without it (older service files) leaves radios undriven, and its pings are still answered.

**`btd`** (new, `user/src/bin/btd.rs`, `user/services/btd.service`; on both architectures in the kernel's program table):
- For each radio the transport announces, it starts the controller, says what it is, looks for devices for 5 s and says what it found. That is `bt-2`'s usbbt behaviour, now in the host, as `[btd] radio N: ...`.
- Pings are answered during the seconds that takes.
- What came meanwhile - another radio, one gone, usbbt restarted - is handled after.

**init:** the pairs `bt.hci.link` (`usbbt.hci`, `btd.hci`) and `btd.ping.tx`; `start btd` after usbbt. `usbbt.service` gets `usbbt.hci` as its third handle.

**Fuzzing:** a new target, `bt_link` (`fuzz/src/bin/bt_link.rs`, seeds in `tools/fuzz.sh`), with three inputs:
- a link message: decoded, and if it is one, encoded back to exactly the same bytes;
- a radio's ACL stream, piece by piece: every packet given on must be well-formed;
- an event endpoint's packets: every event must be well-formed.

## Pairing and bonding: the design (bt-5, bt-6 - not built here)

Recorded here as the coordinator agreed it (2026-12-10), so the steps that build it follow one text.

**Secure Connections only:**
- BR/EDR:
  - Simple Pairing on, Secure Connections Host Support on.
  - Every PIN_Code_Request is answered with a negative reply: no legacy PIN pairing, ever.
  - A link key is accepted only if it is of type 7 or 8 (P-256). Others are refused and the link dropped.
  - A controller without Secure Connections is not used for BR/EDR pairing.
- LE: the Pairing Request sets SC. A legacy Pairing Response fails with "Authentication Requirements".

**Enforced on every reconnection, not only at pairing** (BLUFFS, CVE-2023-24023). A session key derived without Secure Connections is refused:
- Classic: the bond's link key must be type 7 or 8, the encryption AES-CCM (Encryption Change v2's mode), and the key size checked each time.
- LE: the stored LTK must come from SC pairing.
- Otherwise: disconnect, and say so on the log.

**Key size and curve checks:**
- Key size must be 16 after every Encryption Change (Read_Encryption_Key_Size), or the link is dropped (KNOB, CVE-2019-9506). LE: a Maximum Encryption Key Size of 16 is required both ways.
- The peer's P-256 public key is checked to be on the curve (CVE-2018-5383). The specification's debug key is refused.

**Association models:**
- Keyboards: authenticated only - Passkey Entry, or Numeric Comparison where possible. Never Just Works: anyone in range could pair one and type.
- Mice and headsets with no input or output: Just Works, the bond marked unauthenticated, only after the user confirms that device by name in the pairing window. A device bonded that way that later offers keyboard usages (a keyboard or keypad collection in its HID descriptor or Report Map) has its link dropped, and the user is told.

**Pairing only when asked:**
- Non-discoverable and non-pairable by default. Pairing only in a 60 s window the user opens, for the one device chosen.
- An unsolicited pairing request outside it is refused without prompting the user: a negative IO_Capability_Request_Reply, or LE's Pairing Failed "Pairing Not Supported".
- Pairing attempts are rate-limited per address: after a failure the address waits 2 s, then 4, 8, ... up to 60 s. After 5 failures it is refused until a window is opened again. The table is bounded (64 entries, oldest dropped).

**HID only on an encrypted link with a bond** (CVE-2023-45866): an authenticated bond for keyboards.

**Bonds in the keyring:**
- One record per identity address in `/etc/bluetooth/bonds/`, sealed with one kept keyring key, `bluetooth.bonds`. The AAD is the peer's address and the record's version, so a record cannot be swapped onto another device.
- Plaintext keys only in btd's memory. Keys are never stored in the controller: Delete_Stored_Link_Key (all) at start.
- Ring locked: no bonded device reconnects, no new bond is kept.
- Forget: the record removed, the key removed from the controller, disconnected.
- The bonds key's handing-over (the session opens `bluetooth.bonds` at unlock and gives btd a channel to that key only) is asked of TheJat-WSL, whose `keyd` it is: mailbox post MaK-WSL 155.

**Crypto** (P-256 with point checks, AES-CMAC, AES-CCM) is `crypto`'s, TheJat-WSL's lane. It will never be copied here: bt-5 waits for it on main, or stacks on their branch, as they answer (MaK-WSL 155).

## Bugs

1. **bt-2 and `usbserial-1` both made usb's seventh startup handle theirs.**
   - Evidence: merging `usbnet-3` into `bt-2` conflicted in `user/services/usb.service` - bt-2's `grant usb.bt.link` and usbserial's `grant usb.serial.link` both as the line after `usb.ping.rx`, so both `startup_handle(6)`. `usb-suspend-1` had taken the eighth for power's policy, so usb had no handle left: a program gets at most eight (`abi::SPAWN_HANDLES_MAX`, 8 on main).
   - Cause: each branch was written on a base where the handle was free.
   - Fix: usbbt's channel goes in usb's description message after usbnet's, as `usbnet-1` did for its own. init sends `[buffer], usbnet, usbbt`; usb takes one link (an older init) or two. `usb.bt.link` is no longer a named handle, and init's named table holds usbbt's, btd's and the link's ends instead.
   - Proof: `user` builds for both architectures; the description message's handling is the same code path as usbnet's, which `usb64-test` boots (night).
2. **HCI commands were limited to 64 bytes.**
   - Evidence: bt-2's `Command` carried `[u8; REPORT_MAX]` (64), and usbbt refused any longer command (`bytes.len() > REPORT_MAX` returned "not sent").
   - Cause: sized for the start's commands, all short. Commands the coming steps need are longer: LE Set Advertising Data (35 bytes), the OOB data replies (up to 70), the extended advertising and EIR writes (up to 258). They would have failed as "not sent", with no reason given.
   - Fix: `Command` carries `HCI_COMMAND_MAX` (3 + 255) bytes with a 16-bit length, checked to be exactly the message's. usbbt asserts at compile time that the bus's limits and the crate's are the same (`ACL_PIECE`, `ACL_OUT_MAX`, `HCI_COMMAND_MAX`).
   - Proof: `usb::class`'s round-trip test sends a 258-byte command; the malformed test refuses 259 and a length that is not the message's.
3. **The simulated controller in the `usb` tests had a radio with no ACL endpoints** (bt-2's `make::config` only describes interrupt endpoints). It is not a radio the specification allows, and with this branch it is refused.
   - Fix: `make::radio()` describes one as the specification lays it out (interrupt 0x81, bulk 0x82 and 0x02, the audio interface).
   - The old one is kept as the refusal test, `a_radio_without_acl_endpoints_is_not_driven`.

## How I checked it

- **Host tests:**
  - `usb`: 95.
    - `a_bluetooth_radio_is_configured_and_its_event_endpoint_asked`, now with the ACL DCIs 5 and 4.
    - `a_radios_acl_data_comes_in_and_goes_out_on_its_bulk_endpoints`: a packet from the radio arrives in the piece the bus asked for; one to it leaves the bulk OUT whole.
    - `a_radio_without_acl_endpoints_is_not_driven`.
    - `class`'s round trip and its malformed-message test for `Command`, `AclIn`, `AclOut` and `Radio`.
  - `bluetooth`: 21.
    - The host starts a radio and finds a keyboard over the link, simulated whole: each command through the link's encoding to the simulated controller, each event cut into 16-byte packets, put together by `usb::Radio`, and back through the encoding.
    - Discovery ending at its time.
    - Messages for another radio kept in order while one starts, and this radio's own ACL packet not kept.
    - A radio gone mid-talk: nothing more is sent.
    - Every link message's round trip, and every malformed one refused.
    - `AclStream`:
      - packets cut from one transfer and joined across two;
      - a packet ending on a full transfer's edge, then a zero-length packet;
      - a lying header costing only its transfer, including one that spans two full transfers;
      - unfinished and failed transfers;
      - 20 000 random pieces, every packet given on well-formed.
  - `servicefile`: 11.
- **Fuzzing:** `tools/fuzz.sh run 30 bt_link`: 30 s, coverage 122, 114 inputs kept, no crash.
- **Builds:** `user` with `cargo check --release --bins` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, no warnings.
- **QEMU has no Bluetooth device** (`usb-bt-dongle` was removed upstream; bt-2's journal). The radio's side is host-tested only. Nothing here has met a real radio.
- No boot was run: 2026-12-10 and that night were development only (the user's rule). The boot checks for the night are below.

## Left

- **bt-4:** connections and L2CAP channel state machines in btd. Policy defaults: non-pairable, non-discoverable. The `bluetooth` service protocol (IDL) and a `bt` tool to scan and list.
- **bt-5:** LE Secure Connections, sealed bonds, HOGP keyboards and mice. Waits on the keyring answer and `crypto`.
- **bt-6:** classic SSP with Secure Connections, HID over L2CAP with SDP.
- **Later:** A2DP and SBC, isochronous transfers in usb, LE privacy, vendor firmware loading (Intel, Realtek), a radio on real hardware.

## Testing note

- `usbbt` and `btd` start on every machine with a USB controller and wait. With no radio (QEMU has none), they say nothing.
- Night check: `usb64-test` and `stick64-test`. init's log should name `usbbt` and `btd` among the started services; both should answer pings for the whole test and stop in order at `poweroff`. This also boots usb's description message with two links (usbnet's and usbbt's).
- AArch64: `btd` and `usbbt` are in its program table too. Its USB tests (`aarch64-usb-test` where run) should show the same.
- If `[usbbt] no link to btd` appears, init's service files are older than the program.
