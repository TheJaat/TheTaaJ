# bt-att-1 (M7, K219): the ATT client, GATT discovery and HID over GATT

*Journal entry · TheJat-WSL, 2026-12-23. On bt-smp-1 (a9aa3d294). TheTaaJ: bluetooth (att.rs, hogp.rs, their tests, lib.rs), fuzz (bt_att), tools/fuzz.sh. No kernel change. K219's next step toward M7's test, "Pair a Bluetooth keyboard": what an LE keyboard is asked once its link is up. btd's LE connection (bt-le-1) is a separate branch. That branch is where this code gets wired in.*

## Why

An LE keyboard has no SDP record and no HID interrupt channel. It has a GATT server instead: a table of attributes, asked for over the attribute protocol (ATT, Core Vol 3 Part F) on L2CAP's channel 4. HID over GATT (HOGP) says where in that table a keyboard keeps its report descriptor (the Report Map) and its reports, and how its key presses come: as notifications of input Report characteristics, once the host has turned them on.

Until now, l2cap.rs only served ATT (with no attributes). Nothing on this host could ask a peripheral for anything, so no LE keyboard could type.

## What changed

**bluetooth/src/att.rs** (no_std, no alloc): the client's side of ATT.

- **The PDUs**, read strictly by `parse`. Each opcode has its one length: Error Response 5, Exchange MTU 3, Write Response 1. Find Information, Read By Type and Read By Group Type need whole entries of the width they give (Find Information only formats 1 and 2), at least one of them, and a width that holds a handle (and an end handle for groups). Notifications and indications need a handle. Read and Read Blob take any value.
- **The requests**, made as on the air: `exchange_mtu_request`, `find_information_request`, `read_by_type_request`, `read_by_group_type_request`, `read_request`, `read_blob_request`, and `write` (a Write Request or a Write Command, into a caller's buffer).
- **`Uuid`**: 16 bytes little-endian. A 16-bit UUID is the base UUID with its two bytes in place, so the short and long spellings compare equal (`as_short`).
- **`Bearer`**, ATT's rules:
  - one request at a time;
  - 30 seconds for its answer, after which the bearer is dead for good (`tick`, and a late answer is not taken either);
  - the MTU is 23 until Exchange MTU, then the smaller of the two sides', within 23..=247. 247 is `l2cap::FIXED_MAX` in bt-le-1, one LE data-length packet less L2CAP's header;
  - a PDU longer than the MTU, a wrong length, a response not to the request waiting, or one with no request waiting all end the bearer.
  - An indication is confirmed here, whatever its handle. With bt-le-1's client mode, l2cap no longer confirms them.
  - If the peer's requests are routed here, each gets one answer: MTU answered; a search finds nothing; a handle is not one; anything else is not supported. Commands are dropped.
- **`security_wanted`**: what an Error Response for want of security asks.
  - Insufficient authentication asks for an authenticated link.
  - Insufficient encryption or key size asks for an encrypted link, or an authenticated one if the link is encrypted already. This host's keys are all 16 bytes, so an authenticated key is the only better one.

**bluetooth/src/hogp.rs**: `Client`, one link's HOGP client, fed PDUs, time and the link's security, with no I/O of its own (smp.rs's shape).

- **Discovery**, one request at a time:
  1. Exchange MTU. A server without it stays at 23.
  2. Primary services, Read By Group Type 0x2800. The first HID service (0x1812) is kept. A second is counted and skipped.
  3. Its characteristics, Read By Type 0x2803. Kept: HID Information, Report Map, Protocol Mode, up to 8 Reports, Boot Keyboard Input and Output (the first of each).
  4. Each Report's and the boot input's descriptors, Find Information. CCCD (0x2902) and Report Reference (0x2908) are taken.
  5. HID Information (exactly 4 bytes).
  6. The Report Map: Read, then Read Blob from where it stopped, until a piece shorter than a whole response (MTU - 1). An empty piece, Attribute Not Long or Invalid Offset also ends it. At most 4096 bytes (`hid::report::DESCRIPTOR_MAX`), then read by `hid::report::Descriptor::parse`, which also says whether the reports carry IDs.
  7. Each Report Reference (exactly 2 bytes: ID, type 1 input, 2 output, 3 feature).
  8. Then, once the link is secure enough, Protocol Mode is written without response (report protocol). Each input report's CCCD gets a Write Request of 0x0001, after which `Out::Ready` comes.
  9. If there is no Report Map, or it cannot be read for a reason other than security, the boot keyboard input is used (boot protocol written) if the device has one.
- **Reports out** (`Out::Report`): a notification (or indication) of an enabled input report's handle becomes the report as a classic HID device sends it after its 0xA1 header, and as a USB device sends it: the Report Reference's ID byte first when the Report Map uses IDs, and the value as it is in the boot protocol. So whatever reads the descriptor reads LE, classic and USB reports alike (`Field::value(report, has_ids)`).
- **Output reports** (`output(id, data)`): the keyboard's LEDs. It uses a Write Command if the characteristic allows one. Otherwise it uses a Write Request, sent when the bearer is free, the latest one kept. A refused LED write is counted, not fatal.
- **Security**:
  - `Config::needs` is never less than `Encrypted` (btd is meant to ask for `Authenticated`).
  - No CCCD is written, and no Protocol Mode either, while the link is short of it. `Out::NeedsSecurity` says so, and the client waits, sending nothing and with no timer running, until `security` says the link is enough.
  - A peer's insufficient-authentication or insufficient-encryption error gives `NeedsSecurity` with what it asked for, and the same request is asked again once the link has it.
  - A peer still refusing when the link already has what was asked fails with `Insecure`, rather than asking forever: at most two rounds, None to Encrypted to Authenticated.
  - Reports are dropped (counted) while the link is short of `needs`, and from any handle not discovered here as an enabled input report.
- **Bounds**:
  - Fixed tables: 16 characteristics, 8 reports, one HID service, a 4096-byte map.
  - Handles must go up, from the start asked, within the range. A characteristic's value must be the handle after its declaration (GATT Part G 3.3.2). Each request therefore starts past the last answer, and a server cannot make discovery go back or stand still.
  - At most 1024 requests (`STEPS_MAX`). A keyboard needs about 20, plus at most 187 pieces of a 4096-byte map at MTU 23. A server that answers each request with one more attribute runs out of steps (`TooMany`).
  - Every `+ 1` on a handle is guarded at 0xFFFF.
- **`Out`**: `Send(pdu)`, `NeedsSecurity(level)`, `Ready(Keyboard { report_map, has_ids, boot, information })`, `Report(bytes)`, `Failed(Failure)`. After `Failed`, nothing more is said or sent. btd should disconnect the link, as ATT on it is not to be used again.

**fuzz/src/bin/bt_att.rs**: a client against an honest keyboard server (its own table, with or without a map or IDs), the fuzzer between them.

- Its steps answer the client's requests honestly or with a byte changed, send PDUs and notifications of its own, change the link's security, move time, drop requests and write LEDs.
- It checks that nothing panics, that every PDU is within the MTU of its step, that the end comes once and exactly when `is_over` says, that Ready comes at most once, and that no report comes out on a link short of authenticated.
- tools/fuzz.sh seeds it with three whole runs: a keyboard with report IDs typing a key and getting its LEDs written; the same on a link authenticated half way; a boot-only keyboard at MTU 247. A debug build of the target (not pushed) printed each seed's writes, `Ready` and the report out.

## Bugs

No bug was found in the pushed code by its tests or the fuzzer. Found and fixed during development:

1. **Handle arithmetic could overflow at 0xFFFF** (found in review of the diff, before the first build).
   - Cause: discovery of a characteristic's descriptors computed `value + 1` before checking that the characteristic had any room after its value. The characteristics' step set `start: last + 1` before checking that `last` was the service's end. A service ending at 0xFFFF with a characteristic value at 0xFFFF would have overflowed.
     - With overflow checks (the fuzz build has them), that is a panic.
     - Without them (the crate's release tests, and btd), it wraps to 0: a Find Information from handle 0, which is no handle.
   - Fix: both check first (`value >= end` skips the characteristic; `last >= end` ends the step), and handle steps use `saturating_add`.
   - Proof: `a_second_hid_service_is_skipped_and_the_last_handle_ends_discovery`, a server whose HID service and last characteristic end at 0xFFFF. It runs to `NotHid` with one request of each discovery kind and no Find Information.
     - The old order, put back as `wrapping_add` (a mutant run on 2026-12-23): FAILED, a Find Information asked.
     - On the branch: passes.
2. **Two test fixtures were wrong** (found by the tests failing on their first run):
   - The keyboard map was described as 92 bytes. It is 90 (four whole pieces and 2 bytes at MTU 23), so a test meant to end on a piece one byte short of whole did not. The map's comment was corrected and the test's map extended to 109 bytes.
   - The bearer test expected an Error Response to Execute Write to name handle 1. Execute Write's body is one flags byte and names no handle, so 0 is right. The test was corrected, not the code.

**How the tests were checked:** 24 mutants of att.rs and hogp.rs, each run against `cargo test --release --lib -- att:: hogp::`. All 24 failed a test. They were:

- in hogp.rs: a notification taken from a report not enabled, or on an insecure link; no security gate before the CCCD writes; security asked for forever; services going back taken; a value not right after its declaration; a descriptor outside its characteristic; no step bound; the Report Map's end off by one; the report ID never put first; an ID 0 report enabled in a map with IDs; Protocol Mode always "report"; an output report's ID ignored; the reports' table unbounded; an output Write Request not queued;
- in att.rs: any response taken for the request; the timeout a millisecond late; the peer's MTU not capped by ours; two requests at once; a PDU longer than the MTU taken; an indication not confirmed; an Error Response longer than 5 bytes taken; insufficient encryption at Encrypted asking for Encrypted again; entries not whole.

The first run found two that passed: the Report Map's end off by one (it only cost one more, empty, Read Blob) and the reports' table unbounded (bounded anyway by the characteristics' table). Two tests were added for them (`a_piece_one_short_of_whole_is_the_last`, `reports_past_the_table_are_skipped`), and each then failed its mutant.

## Tests

- **bluetooth/src/att_tests.rs, 10 tests**: UUIDs short and long; each PDU's length; entries whole; the requests' bytes; one request at a time; an answer must be the one asked for; the 30 s; the MTU the smaller and bounded, and a PDU past it refused; the peer's requests answered once each; `security_wanted`.
- **bluetooth/src/hogp_tests.rs, 23 tests**, against a simulated keyboard. The keyboard is a GATT server answering from a table of attributes: GAP, Battery, a 128-bit vendor service, HID with a 90-byte Report Map (Read Blob at MTU 23), two input reports with IDs 1 and 2, an output report, the boot keyboard, and Device Information. The tests:
  - a whole discovery, then CCCD writes, a key's notification and `Report` [1, ...], checked against the parsed map;
  - MTU 185 and 247 with the map read whole; the MTU's edges (10, 0xFFFF, 2000 asked, a server without Exchange MTU);
  - maps ending on an empty piece, on Attribute Not Long, and one byte short of whole;
  - encryption wanted by the peer, then given; no CCCD written on a link short of `needs`, even when the peer would allow it; security lost and back; a peer still refusing at the most;
  - notifications of handles not discovered or not enabled; an indication confirmed;
  - a map without IDs; ID 0 in a map with IDs; the boot keyboard fallback, without a map and with one that cannot be read; LEDs by Write Command and by Write Request queued;
  - error responses that end discovery and ones that are skipped; no HID service; no input report; a map past 4096 bytes and one the parser refuses;
  - wrong lengths; answers out of order and twice; the timeout, and no timeout while waiting for pairing;
  - seven kinds of handles going back; endless characteristics and endless services, both bounded by `STEPS_MAX`; a second HID service; the 0xFFFF edge; reports past the table.
- `cd bluetooth && cargo test --release`: 111 passed (the crate's 78 old tests and the 33 new ones).
- `cd user && cargo check --release --bin btd` (x86-64): no warning.
- `tools/fuzz.sh run 300 bt_att`: see the testing note's command. 300 s, no crash.

## Testing note

Host-only: nothing on the machine uses att.rs or hogp.rs yet. btd's LE connection (bt-le-1) will feed `hogp::Client` its link's ATT PDUs and security, and hand `Out::Report` to the input path.

Automated: `cd bluetooth && cargo test --release` and `tools/fuzz.sh run 120 bt_att`.
