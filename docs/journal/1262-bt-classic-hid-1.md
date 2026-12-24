# bt-classic-hid-1 (M7, K219): a classic Bluetooth keyboard types

*Journal entry · TheJat-WSL, 2026-12-23. On bt-classic-1 (d9399ca8a); TheKernel bt-classic-hid-1 on bt-classic-1's (53047827). TheTaaJ: bluetooth (new hidp.rs and its tests; sim.rs, its tests, and the new sim_classic.rs; lib.rs), btd, btsim, fuzz (bt_hidp), tools/fuzz.sh (its seeds), docs/tier1-tests.md. TheKernel: kernel64/scripts/bt-sim-test.sh. No kernel change, no .service change. This is K219's next step after bt-classic-1: that branch pairs a classic keyboard; this one makes its keys reach the shell.*

## Why

bt-classic-1 pairs a classic (BR/EDR) keyboard with Secure Connections and encrypts the link with AES-CCM and a whole key. But a paired classic keyboard still typed nothing: on classic, HID is not GATT. It is the HID profile (HIDP): an SDP record holds the report descriptor, and there are two L2CAP channels, control (PSM 0x11) and interrupt (PSM 0x13). Many keyboards are classic only, so M7's "Pair a Bluetooth keyboard" needs this.

## What changed

- **bluetooth/src/hidp.rs (new): the host's side of HIDP, as a state machine.** It does no I/O, is no_std, and works like hogp::Client: its callers hand in channel and data events and carry out what it says (`Connect`, `Send`, `Disconnect`).
  1. **SDP first, on any security.** It opens PSM 1 and asks for the HID record (service 0x1124, attributes 0x0000-0xFFFF), following the continuation state through pieces. The record is read with bt-classic-1's `sdp::Collector` and `HidRecord`. The descriptor is copied into the client's own buffer (up to hid::report's `DESCRIPTOR_MAX`).
  2. **No HID record means `Failed(NotHid)`:** the device is closed, and its bond kept. So a classic device that is not HID is not mistaken for "a Just Works keyboard".
  3. **The boot protocol as a fallback.** It is used when SDP is refused or closed, times out (10 s a step), gets an MTU too small for the request, fails to parse, or has a record with no descriptor. The fallback says why (`Fallback`), and btd's log line names it.
  4. **Then the HID channels, only on an Authenticated link.** A link that is short of that gets `NeedsSecurity`, and btd closes it as on LE ("a keyboard must be paired with a passkey ...") and forgets its Just Works bond. The control channel is opened first, then the interrupt channel. In boot mode, SET_PROTOCOL(boot) (0x70) goes on the control channel, and the client waits for its HANDSHAKE. SUCCESSFUL gives `Ready`; any other result is `Failed(Handshake(r))`.
  5. **Reports.** On the interrupt channel, `DATA|Input` (0xA1) followed by the report, with its ID if the descriptor has IDs. In boot mode, only `A1 01` and 8 bytes count. Reports are taken only once `Ready`; everything else is counted and dropped.
  6. **The control channel.**
     - VIRTUAL_CABLE_UNPLUG gives `Unplugged`: btd closes the link and keeps the bond.
     - The device's own requests (GET/SET_REPORT, GET/SET_PROTOCOL, GET/SET_IDLE) are answered HANDSHAKE ERR_UNSUPPORTED_REQUEST.
     - A HANDSHAKE nobody asked for, and other HID_CONTROLs, are counted as unexpected.
     - The rest is dropped.
  7. **Robustness.**
     - A channel opened that nobody asked for is disconnected.
     - The link losing its security while active ends the client with `Insecure`.
     - A HID channel refused, closed or slow ends it.
     - Nothing panics; every length is checked.
- **btd: a keyboard is either kind.** `Keyboards`' boards hold `Client::Le(hogp::Client)` or `Client::Classic(Box<hidp::Client>)`, and `Peer::Le` or `Peer::Classic`.
  - **Classic.** `start_classic` starts on the pairer's `Paired` or `Secured`. The engine's `Opened`, `Closed` and `Data` for the link are handed to the client. A refused `connect` is fed back as a closed channel (cid 0). The Just Works case notes the peer, and the drive loop forgets its bond through `classic.forget`.
  - **What it logs.**
    - "a classic keyboard (N bytes of report descriptor), typing", or "a classic keyboard (the boot protocol: why), typing";
    - "not a HID device (its SDP record says so): not driven, closed";
    - "the device unplugged its virtual cable: closed (its bond is kept; bt forget forgets it)";
    - "the HID profile failed (...): closed".
  - **A report descriptor that does not parse as a keyboard closes the link.** The typing itself is the same function as LE's (`typed`).
  - **Security.** Encryption turned off, or changed from AES-CCM, on a classic link ends its keyboard.
  - **LE's path is unchanged:** the same calls, in the same order, with the same lines.
- **The simulation (bluetooth/src/sim_classic.rs, new, included in sim.rs).**
  - **Two classic keyboards are added to the radio.**
    - 00:54:61:61:4A:03 is KeyboardOnly: the host shows a passkey, the keyboard "types" it after a second (User Passkey Notification), and it pairs with key type 8. It has an SDP server with a HID record (the 63-byte boot keyboard descriptor), sent in 64-byte pieces. Once its HID channels are open, it types `echo bt-classic-ok`.
    - 00:54:61:61:4A:04 is Just Works only. Once encrypted, it opens its own interrupt channel to the host and types `echo bt-classic-justworks-typed` anyway.
  - **The simulated controller.**
    - Inquiry gives Extended Inquiry Results with the names and class 0x2540.
    - Page, authentication, the link key request and reply, SSP's IO capability exchange, encryption (AES-CCM, enabled 2) and the key size (16).
    - Classic L2CAP signalling with configuration both ways. The keyboards refuse HID PSMs on a link that is not authenticated and encrypted.
  - **btsim** prints each step of the classic keyboards, e.g. "classic keyboard X: types the passkey NNNNNN the host shows".
- **fuzz: bt_hidp (new).** An honest keyboard and a fuzzer-driven world share a client: SDP pieces of any size, every result, channels refused, closed or not asked for, junk on any channel, time, and security changes.
  - It watches that:
    - nothing is said after the end;
    - `Ready` comes once;
    - no HID channel is asked for short of Authenticated;
    - the interrupt channel is asked for only after control is open;
    - every `Send` is on an open channel and within its MTU;
    - reports come only after `Ready`, and are 8 bytes in boot mode.
  - tools/fuzz.sh seeds it with four whole runs: report protocol, boot, Just Works, and unplug.
- **The boot test (TheKernel kernel64/scripts/bt-sim-test.sh).** After the LE steps, `bt pair 00:54:61:61:4A:03 classic` and then `bt pair 00:54:61:61:4A:04 classic`. It checks:
  - the six digits bt shows are the ones btsim's keyboard types;
  - type 8 and AES-CCM;
  - SDP read in pieces, then closed;
  - the channels opened in the order SDP, control, interrupt;
  - "63 bytes of report descriptor";
  - `bt-classic-ok` run and printed;
  - the Just Works one: closed, its bond forgotten, its own channel refused (2), no HID channel asked for, nothing typed;
  - `bt bonds` lists only the passkey one.

## Bugs

1. **The simulated keyboard's SDP server never sent a second piece.** Found by the first classic sim test: the keyboard typed in the boot protocol, and btd's log said "the boot protocol: Some(Sdp(..))", although the keyboard has a descriptor. Cause: in sim_classic.rs, the continuation state was read from byte 20 of the request. In an SDP ServiceSearchAttributeRequest with a 3-byte pattern and a range, the continuation length is byte 19 and the state follows it. Fix: 19. Proof: the report-protocol test passes with "its SDP record sent from byte 64" in its notes, and `an_answer_in_pieces_is_asked_for_with_its_continuation` checks the client's side (bt-classic-1's `sdp::Collector` was right).
2. **The fuzz harness gave one CID to two channels.** The first 300 s run of bt_hidp stopped with 5482 crash inputs in three places ("sent on the interrupt channel", the SDP header assert, "interrupt before both"). Each one: the world opened a channel nobody asked for on a CID the control channel already had, and the client then took a SET_PROTOCOL for SDP. L2CAP never does that, so this was the harness, not hidp. Fix: the world skips an unasked-for channel on a CID in use. Proof: all 5482 replay with no crash; the second 300 s run gave coverage 1301, 426 inputs kept, and no crash.
3. **Five test gaps, found by mutants.** Of 32 mutants of hidp.rs, five survived at first:
   - the interrupt channel's header not checked in report mode (any first byte taken as 0xA1);
   - the boot report's ID not checked (a mouse's ID 2 taken);
   - a second control channel opening while the interrupt one is awaited taken as the control channel;
   - another SDP channel's closing (or a refusal) taken as SDP's own;
   - the "SDP data only while Asking" check, which no test could tell apart.

   The first four now have cases (other headers on the interrupt channel; a boot report with ID 2 that would otherwise be valid; a stray control channel; channels closing while SDP runs). The fifth check was redundant: SDP's CID is known only between its opening and the answer, so I removed it, with a comment. Proof: the 31 mutants left are all caught.

No bug found in bt-classic-1's classic.rs, sdp.rs or l2cap.rs. The pairer's Passkey Entry, AES-CCM and key-size checks, and `sdp::Collector`'s continuation, all worked as they are against the new simulated keyboard.

## Tests

- **`cd bluetooth && cargo test --release`: 190 pass, none ignored.**
  - 18 of them are new in hidp_tests.rs:
    - the report protocol, and IDs kept;
    - an SDP answer in pieces;
    - the boot fallback for each SDP failure (refused, closed, failed, silent, no descriptor, MTU too small);
    - not HID;
    - Just Works asked for no HID channel;
    - started once;
    - handshake errors and silence;
    - HID channels refused, closed or slow;
    - unplug;
    - the device's requests answered;
    - channels not asked for;
    - other channels closing during SDP;
    - SDP data while its channel opens;
    - security lost;
    - descriptor lengths at the parser's limit.
  - 6 are new in sim_tests.rs, through the host harness that mirrors btd's glue (`Keyboards::classic`):
    - the classic keyboard pairs with the passkey shown and types in the report protocol;
    - without SDP, it types in the boot protocol;
    - the Just Works one is closed, its bond forgotten, its own channel refused;
    - the LE keyboards, then the classic one, in the boot test's order;
    - an address nobody has is paged until the pairer gives up;
    - the HID record is read as a keyboard's.
- **Mutants of hidp.rs:** 32 at first; 31 now, all caught (Bugs 3).
- **`tools/fuzz.sh run 300 bt_hidp`:** after the harness fix (Bugs 2), coverage 1301, 426 inputs kept, no crash.
- **btd and btsim:** `cargo check` passes for x86-64 and AArch64 (`aarch64-unknown-none`), and clippy shows nothing new in them or in the new bluetooth files.
- **bt-sim-test.sh against a stub.** It was run with a stub qemu-boot.sh that writes a prepared log and a stub mkiso. With the expected log it passes. Each of twelve one-line changes to that log fails it with its own message: a passkey other than the one shown; the channels out of order; SDP in one piece; SDP not closed; a HID channel asked of the Just Works one; its line typed; its bond listed; `bt-classic-ok` not printed; its own channel not refused; key type 7; its bond not forgotten; no descriptor line.
- **Not booted.**

## Testing note

Start: `make run64`, or `make bt-sim64-test` for the simulated radio.

| Type | You should see |
|---|---|
| (boot, with `btsim` on the kernel's command line) | `[btsim] a simulated Bluetooth radio ...; classic keyboards 00:54:61:61:4A:03 (types the passkey shown) and 00:54:61:61:4A:04 (Just Works only)` |
| `bt pair 00:54:61:61:4A:03 classic` | `Type NNNNNN on the device, then Enter on it.`; after a second, `paired with 00:54:61:61:4A:03 classic (Secure Connections, protected against a man in the middle); bonded`; then the shell runs `echo bt-classic-ok` |
| `bt pair 00:54:61:61:4A:04 classic` | `paired ... (Just Works: not protected against a man in the middle); bonded`, then in the log "a keyboard must be paired with a passkey; this one was not: closed" and "00:54:61:61:4A:04 classic: its Just Works bond forgotten"; nothing typed |
| `bt bonds` | `00:54:61:61:4A:03 classic, protected against a man in the middle`, and not the 4A:04 one |
| With a USB Bluetooth radio passed through and a real classic keyboard pairing: `bt scan`, then `bt pair ADDRESS` | the passkey to type on the keyboard; then "a classic keyboard (N bytes of report descriptor), typing" in the log, and its keys in the shell |

Not yet: a bonded classic keyboard that comes back by itself (page scan, accepting its connection) is not reconnected. Pair it again after it goes away.

Automated: `cd bluetooth && cargo test --release`, `tools/fuzz.sh run 300 bt_hidp`, and `make bt-sim64-test`.
