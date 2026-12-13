# bt-4: L2CAP's state machines in btd, the host's defaults, the `bluetooth` protocol and `bt`

Branch `bt-4`, MaK-WSL/devices (Track E), 2026-12-11, TheTaaJ only (the kernel is unchanged: TheKernel at bt-3's `be5663f`). K219's fourth step. It is stacked on `bt-3`. Merge order: `bt-3`'s order (`usb-suspend-1`, `hub-suspend-1`, `usbserial-1`, `usb-hid-report-1`, `usbnet-1`, `usbnet-2`, `usbnet-3`, `bt-1`, `bt-2`, `bt-3`), then this.

## Why

After `bt-3`, btd started a radio, searched for five seconds and stopped listening. Before any pairing or profile can be built, the host needs three things:
- a loop that reads everything a radio says and answers what must be answered;
- L2CAP, the layer every profile and pairing runs over, which reads what a remote device sends;
- a way for the user to ask for a search.

The second is where the Bluetooth stacks of other systems have had their remote bugs (BlueBorne was L2CAP's configuration). So it is written here with every count bounded, and a fuzz target from the start. Pairing does not exist yet, so the defaults refuse everything a device in range may ask.

## What changed

**`bluetooth::l2cap::Engine`** replaces `bt-1`'s `Signaller`, which answered echoes and refused every connection. It holds:
- **Links:** up to `LINKS` (4) - a keyboard, a mouse, a headset, one more. Each has its own reassembly and its security: none, encrypted, or authenticated.
- **Channels:** up to `CHANNELS` (16) over every link. Each goes Connecting, Configuring (both directions: ours sent, theirs taken), Open, Disconnecting.
- **Requests of ours waiting for an answer:** at most `PENDING` (8), each given up after `RTX` (5 s). A request that would be a ninth is not sent (`Refusal::Busy`).
- **A policy:** the PSMs served, and how secure a link must be for each. A floor cannot be lowered: HID's control and interrupt PSMs need an authenticated link whatever the caller asks, SDP needs nothing, and everything else needs at least encryption. A channel asked for on a link below its PSM's need is refused with "security block" (3), either way. When a link's security drops (`set_security`), the channels that needed more are closed.

What it reads:
- **Signalling (CID 1):**
  - A frame over 672 bytes gets Command Reject "signalling MTU exceeded" with the MTU.
  - At most `COMMANDS_PER_FRAME` (16) commands are read from one frame; the rest are skipped and counted.
  - Identifier 0 is no command's, so it is skipped.
  - A command too short for its code gets Command Reject "not understood". So does an unknown code.
  - A request about a CID that is not open gets Command Reject "invalid CID".
  - Echo answers at most 44 bytes, within any peer's least MTU.
  - Information answers "nothing extended".
- **Configuration**, read strictly:
  - an MTU below 48 is "unacceptable", with 48 proposed;
  - a mode other than basic is "unacceptable", with basic proposed;
  - an option this host does not know, and is not told it may skip (a hint), is "unknown", with the option named;
  - an option running past the end, an MTU option of the wrong length, or the continuation flag is "rejected".
  - Our own MTU refused with a proposal is retried once with it.
- **LE signalling (CID 5):**
  - frames over 23 bytes are rejected;
  - a connection-parameter update request is refused;
  - an LE credit-based channel gets "LE_PSM not supported";
  - classic signalling on an LE link, or LE signalling on a classic one, is dropped.
- **SMP (CID 6 on LE, 7 on classic):** a Pairing Request or Security Request gets Pairing Failed "pairing not supported" (5). This holds until bt-5.
- **ATT (CID 4):**
  - the MTU exchange is answered 23;
  - an indication is confirmed;
  - every request gets an Error "request not supported";
  - commands are ignored.
- **Data on an open channel:** given on (`Out::Data`) if within our MTU (672). Otherwise it is dropped and counted.

What it says (`Out`): frames to send, whole (`Frame`), and channels opened, closed, refused and data, for the profiles to come.

**`bluetooth::policy`**, the defaults before any pairing:
- **`start`** turns inquiry and page scan off (Write Scan Enable 0). This host is not discoverable and not connectable. It also deletes every link key stored in the radio; a radio without that command is not refused for it.
- **`on_event`** answers what the radio asks of the host with a negative reply:
  - a PIN request (legacy pairing, never);
  - a link-key request (no bonds yet);
  - an I/O capability request, with reason "pairing not allowed" (0x18);
  - a numeric comparison;
  - a passkey request;
  - an LE long-term-key request.
  - A connection request is rejected, with reason "unacceptable BD_ADDR".

  It also tells btd about links up and down, encryption changes and completed ACL packets for each handle. An event too short for what it says is ignored and gets no reply.
- **The event mask** now enables those events (Connection Request, Encryption Change, PIN, Link Key, IO Capability, User Confirmation, User Passkey). The controller reads LE's own ACL buffer size (LE Read Buffer Size).

**`Controller`:**
- Events that come while a command's answer is waited for are kept: up to `DEFERRED` (8), the oldest dropped and counted. `next_event` gives them out (Bug 1).
- `send` sends a command without waiting for its answer, for the negative replies.
- `stop_scan` cancels an inquiry still running, for a search shorter than its inquiry units.
- `merge` is now public.

**`link::Host`:**
- It keeps its own radio's ACL packets in a ring of their own (`ACL_KEPT`, 16), for L2CAP; `next_acl` gives them out (Bug 2).
- A full ring drops the newest packet and counts it. It never touches the ring where a radio's `Gone` waits (Bug 3).

**btd**, rewritten around one loop:
- **One radio at a time:** the first announced. Others are listed as "not used" until it is gone. A radio that will not start, or fails (Hardware Error), is not tried again until it is plugged in again.
- **Driving it:** the start, then `policy::start`. Then, each time round the loop:
  1. every event: `policy::on_event`, devices found while a search runs, links to the Engine;
  2. its ACL packets to the Engine;
  3. the Engine's tick every half second;
  4. the Engine's frames cut to the radio's ACL size (LE's own if it has one) into a queue of 16. The queue is sent no faster than the radio has buffers. Credits are counted per link and returned by Number of Completed Packets, never more than were sent, and all of a link's at once when the link goes down.
- **Waiting:** with nothing to do, it waits on the link, init's pings and the requests until the next deadline.
- **Policy:** nothing is served yet (`Policy::none()`), so every channel a peer asks for is refused. A link beyond the Engine's four is disconnected.
- **Requests** on "bluetooth" (startup handle 2):
  - `Radios`;
  - `Scan`: 1 to 30 s, else 10. The inquiry runs in units of 1.28 s within that time; LE scanning runs the whole time. It is answered when it ends, with the devices found. A second scan while one runs gets `BUSY`. With no radio, the answer is `NO_RADIO`.
  - `Devices`: the last search's list.
  - `Ping` and `Version`.
- **Device names** are the device's to say: control characters become `?` before they reach a terminal.

**`idl/bluetooth.idl`**, protocol `bluetooth` 1:
- Requests: `Ping` 1, `Radios` 2, `Scan` 3 (`seconds: u8`), `Devices` 4, each with `handle answer`.
- Reply: `Answer` (`status: u8`, `text: text`).
- Statuses: 0 OK, 1 NO_RADIO, 2 BUSY, 3 FAILED, 4 REFUSED.
- `make idl` wrote `protocols/src/bluetooth.rs`, `protocols/include/taaj/bluetooth.h` and `docs/protocols/bluetooth.md`, and updated `idl/abi.lock`.

**`bt`**, a disk program, with the manifest `uses bluetooth`:
- `bt radios`;
- `bt scan [SECONDS]` (waits as long as the search, and 5 s more);
- `bt list`.

**Wiring:**
- init pairs `bluetooth.in` (its named table is now 129).
- `btd.service` grants `bluetooth.in` and serves `bluetooth`.
- `shell.service` uses `bluetooth`.
- The Makefile adds `bt` to `DISK_PROGRAMS`.

**The fuzz target `bt_l2cap`:**
- Input: a stream of steps - links up and down, a peer's ACL packets (headers made to match, so that the inside is what is fuzzed), time passing, security changing, channels asked for, data sent and channels closed by this host.
- Checked after every step:
  - every frame sent is whole and at most `FRAME_MAX`;
  - every signalling frame is within its channel's MTU (23 on LE);
  - pending requests and channels stay within their bounds.
- `tools/fuzz.sh` seeds it with a peer opening and configuring an SDP channel, and with LE pairing and a credit-based channel asked for.

## Bugs

1. **The controller dropped every event that came while a command was waited for.**
   - Evidence: `Controller::run_answer` (bt-1) read events until its command's answer and threw away the rest ("another's, or a device found: not waited for"). A PIN request, a connection request, or a Number of Completed Packets that came during any command - the start, a search's start - was lost. The radio would wait for an answer to the PIN until its own timeout. Lost Completed counts would leak ACL credits until nothing more could be sent.
   - Cause: written when the host sent commands and waited for nothing else.
   - Fix: they are kept (8, the oldest dropped and counted) and `next_event` gives them out before the transport's next.
   - Proof: `events_that_come_while_a_command_is_waited_for_are_kept`: a PIN request arrives during Write Scan Enable and comes out of `next_event` afterwards.
2. **The host dropped its own radio's ACL packets** (`link::Host::event`, bt-3: "not read until there are connections - dropped").
   - Fix: they are kept for L2CAP.
   - Proof: `what_comes_for_others_while_a_radio_starts_is_kept_for_later` now also reads the ACL packet back from `next_acl`.
3. **Found while writing bug 2's fix: ACL packets kept with the other messages could push out a radio's `Gone`.**
   - Evidence: `Host`'s one ring of `KEPT` (32) messages drops the oldest when full. A peer sending ACL as fast as the radio takes it would fill it, and the `Gone` kept before would be lost. btd would go on driving a radio that is not there.
   - Fix: ACL has its own ring of 16. When it is full, the newest packet is dropped: a frame missing a piece is dropped whole by L2CAP's reassembly anyway.
   - Proof: `a_flood_of_acl_cannot_push_out_a_radio_gone`: 100 ACL packets, then `Gone`. The radio is gone, `Gone` is kept, 84 packets are counted as dropped and the oldest 16 are kept.

## How I checked it

- **Host tests,** `bluetooth`: 34 (21 before).
  - **Engine,** against a simulated peer:
    - echo, information and a refused PSM, and identifier 0 skipped;
    - a channel the peer asks for, configured both ways and opened;
    - data within and past each MTU, on an unopened CID, and the peer closing it;
    - no HID channel without an authenticated link, either way, and an open one closed when the link drops to encrypted;
    - eight requests then `Busy`, and all given up after RTX and not before;
    - a channel we ask for, through "pending", answers that are not ours, and our MTU refused and retried;
    - every strict configuration case;
    - an oversized signalling frame;
    - twenty echoes in one frame (16 answered);
    - a long echo cut to 44 bytes;
    - a short command;
    - SMP on LE and on classic, ATT's answers, and LE signalling's refusals;
    - a link gone taking its channels and requests with it;
    - links bounded.
  - **Policy:**
    - the start's two commands, and a radio without Delete Stored Link Key;
    - all seven refusals, each with its exact command and parameters, and an event too short to answer;
    - links up (classic and LE), a failed and an SCO link ignored, down, encryption on and off, and completed packets for two handles and for a lying count.
  - **Controller:** events kept during a command (bug 1).
  - **Host:** ACL kept apart (bugs 2 and 3).
- **Fuzzing:** `FUZZ_JOBS=1 nice -n 19 tools/fuzz.sh run 120 bt_l2cap`: 120 s, coverage 637, 1502 inputs kept, no crash.
- **IDL:** `idl check` passes. The C header compiles alone with `-Wall -Werror`. `protocols`' tests pass (42), including the generated round trip.
- **Builds:** `user` with `cargo check --release --bins` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, no warnings.
- **QEMU has no Bluetooth device:** btd's loop and `bt` have not met a radio, simulated or real. The loop's parts - Controller, policy, Engine, Host - are host-tested. Their wiring in btd is checked by its build only.
- No boot was run: development only today (the user's rule).

## Left

- **bt-5,** stacked on TheJat-WSL's `wifi-2` (P-256 with point validation, AES-CMAC, AES-CCM; their answer in the mailbox, 26):
  - LE Secure Connections only, also on every reconnection (BLUFFS);
  - the pairing window, with the user confirming by name;
  - Just Works only for devices without keyboard usages;
  - a rate limit per address;
  - bonds sealed with the keyring key `bluetooth.bonds`, lent to btd with Seal and Unseal only (proposed in MaK-WSL's post 160 for their review);
  - `crypto::p256::ecdh` (asked of them in post 160);
  - HOGP keyboards and mice.

  btd will then serve SDP and HID in its Policy, and take `Bonds` and pairing on "bluetooth.admin".
- **bt-6:** classic SSP with Secure Connections, HID over L2CAP with SDP.
- **More than one radio at a time,** if ever needed.

## Testing note

- `btd` now takes requests on "bluetooth". With no radio (QEMU has none), `bt radios` and `bt scan` say "no Bluetooth radio is plugged in", and `bt list` says "no devices found". This is a quick check that btd answers, on any machine with a USB controller: run them in the shell during `usb64-test` or by hand.
- Night check: `usb64-test` and `stick64-test`. init's log should name `btd` among the started services, answering pings throughout and stopping in order at `poweroff`. A `bt` in the shell should answer within a second.
- `[btd] started without "bluetooth"` means init and the service files are older than the program.
