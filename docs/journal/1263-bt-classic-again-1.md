# bt-classic-again-1 (M7, K219): a bonded classic keyboard comes back by itself

*Journal entry · TheJat-WSL, 2026-12-23. On bt-classic-hid-1 (535251770); TheKernel bt-classic-again-1 on bt-classic-hid-1's (3db30f2). TheTaaJ: bluetooth (classic.rs and its tests, hidp.rs and its tests, sim_classic.rs, sim.rs and its tests, policy.rs's documentation only, lib.rs's opcode), btd, btsim, fuzz (bt_classic, bt_hidp), tools/fuzz.sh (their seeds), docs/tier1-tests.md. TheKernel: kernel64/scripts/bt-sim-test.sh. No kernel change, no .service change; btd's bond store (keep_bonds, the startup load) and bonds.rs are untouched (bt-keyring-1's).*

## Why

After bt-classic-hid-1, a paired classic keyboard typed until it slept, or was turned off. Then it was gone for good: this host neither page scanned nor took a connection it had not asked for, so the keyboard had to be paired again. A classic keyboard comes back by paging its host, and then opens its HID channels itself (HID 1.1, 5.4.5). LE keyboards have reconnected since bt-hogp-1; this does the same for classic ones.

## What changed

- **Page scan while a classic bond exists.** `Pairer::page_scan()` is true while any classic bond is kept. btd turns Write Scan Enable to 0x02 (page scan only; never inquiry scan, so the host stays undiscoverable) when it becomes true, and back to 0 when the last bond is forgotten. It logs "radio 0: page scan on (...)" or "off (...)".
  - It is not turned off while `bt scan`'s inquiry or a pairing runs. The controller interleaves inquiry, paging and page scan by itself (Core, vol 2, part B, 8.3-8.4), and a page that comes in during a pairing is simply rejected (below). That keeps it simple.
- **Connection Request (classic.rs).** The pairer takes the event before `policy` sees it, but only if it is from an address with a classic bond, its class of device is a peripheral (major class 5), and the link type is ACL. Anything else goes to `policy`, which rejects it at once with 0x0F (unacceptable BD_ADDR) and keeps nothing for it.
  - A bonded peripheral is rejected with **0x0D, limited resources**, while the pairer is busy or while the device's wait is not over. 0x0F would say "not you", which is not the case: "not now" is the truer reason.
  - Otherwise it is accepted with role **0x01, stay the peripheral**. A keyboard needs nothing of this host as its central; a role switch is one more step that can fail; and BlueZ also stays peripheral by default.
- **The incoming path in the pairer (classic.rs).** The link comes up as `Do::Back`, not `Connected`. Then:
  - The device, which made the link, authenticates it. Its Link Key Request is answered with the bond's key, as before.
  - Its Encryption Change (AES-CCM) is taken in the Authenticating step on an incoming link, but only once the key has been given. The controller encrypts only a link that the current key authenticated; with Secure Connections, that authentication is mutual.
  - If the device does neither within `AUTH_WAIT_MS` (2 s), the host sends Authentication Requested itself, once, and the outgoing path follows.
  - The key size must then be 16, as on the way out, and the link ends in `Do::Secured`.
  - **A device that asks to pair instead** (an IO Capability Request, with or without a Link Key Request before it) is refused with 0x18 and closed at once. No Authentication Complete comes to this side, because the device asked. A Link Key Notification on an incoming link also closes it. The bond is kept in both cases: never a silent pairing.
- **Rate limit.** Each bonded address that fails a reconnection waits 5 s before its next one is taken, then twice as long each time, up to 5 min, as LE's `retry` does. Failing means:
  - the link never comes up (timeout, Connection Complete's status, or Accept's Command Status);
  - it is lost before it is secure;
  - it is closed for any reason (wrong key, pairing asked for, not AES-CCM, short key).

  A page rejected while the device waits does not make the wait longer; otherwise a keyboard that keeps paging could never get back. A success clears the wait, and so does `forget`. Only bonded addresses get a place: at most `BONDS` of them, and the one whose wait ends first gives way. Unbonded pages cost nothing.
- **HID channels the device opens (hidp.rs, btd).** btd's L2CAP policy now serves PSMs 0x11 and 0x13 at `Authenticated` (they were `Policy::none()`). L2CAP gives security block (3) to any link short of that.
  - On a `Secured` that follows `Back`, btd starts the client with the new `Client::again` instead of `start`. SDP is not asked again. The client waits `WAIT_MS` (3 s) for the device's control channel and then its interrupt channel. Each channel the device has not opened by then, the client asks for itself, as after a pairing.
  - Only those two are taken, in that order. Any other channel, a second control channel, or an interrupt channel opened before control, is closed, as before.
  - The descriptor: btd keeps the report descriptor that each classic keyboard's pairing read, in memory (`Keyboards::descriptors`), and hands it to `again`. With none kept (btd restarted since the pairing), it uses the boot protocol (`Fallback::NotKept`). I chose memory because bt-keyring-1 owns the bond store. **For the keyring:** keep the descriptor with the classic bond. Up to 4 KiB each; only a report-protocol keyboard needs it.
  - A channel opened on an authenticated link with no keyboard behind it (more than `KEYBOARDS` of them) is now closed by btd. Before this branch no such channel could open.
  - The Just Works keyboard's own interrupt channel is still refused, now with 3 (security block) instead of 2 (PSM not supported): its link is only `Encrypted`. The boot test's check was changed to say so.
- **btsim (sim_classic.rs).** 00:54:61:61:4A:03 now goes away 500 ms after typing (it drops its link with 0x13). 1 s later it pages the host, and it is heard only while the host page scans. It tries again each second, ten times at most, while rejected, unheard or closed.
  - Once taken, it asks the host for its key, encrypts the link (AES-CCM), and 300 ms later opens its control channel, then its interrupt channel. Then it types `echo bt-classic-again-ok`. It goes away only once.
  - The simulated radio now honours Write Scan Enable, and answers Accept and Reject Connection Request.
  - btsim prints each step: "goes away", "pages the host", "back on link X, authenticated with its bond's key, encrypted (AES-CCM, 16 bytes)", "asks the host for PSM 0x0011", "its connection rejected by the host (0x0d)".
- **The boot test (TheKernel bt-sim-test.sh).** After `bt-classic-ok` it waits for `bt-classic-again-ok`, then checks:
  - page scan on;
  - the keyboard went away and paged the host;
  - btd took it back and secured it with its bond;
  - btsim's line: its bond's key, AES-CCM, 16 bytes;
  - one passkey only, on both sides;
  - btd waited for the keyboard's own channels, with the descriptor kept;
  - both channels were the keyboard's own, and none was refused;
  - SDP was read only once;
  - the line ran and was printed.

  The SDP-control-interrupt order check now reads only the pairing's three channels.

### What changed in classic.rs, exactly

- New constants: `AUTH_WAIT_MS`, `RETRY_FIRST_MS`, `RETRY_MAX_MS`, `ROLE_STAY_PERIPHERAL`, `LIMITED_RESOURCES`, `MAJOR_PERIPHERAL`. The module doc gained a paragraph.
- `Do::Back { handle, peer }`.
- `Current` gained `incoming` and `asked`. `Pairer` gained `again: [Option<(Address, u8, u64)>; BONDS]`.
- `on_event`:
  - a new `CONNECTION_REQUEST` arm;
  - in the `IO_CAPABILITY_REQUEST` arm, after the existing refusal, `close` on an incoming link;
  - in the `LINK_KEY_NOTIFICATION` arm, `close` on an incoming link;
  - the `COMMAND_STATUS` arm also takes `ACCEPT_CONNECTION_REQUEST`, each opcode only for its own kind of link.
- `start`: for an incoming link, `Do::Back`, the deadline `AUTH_WAIT_MS`, and no command.
- `give_up`: an incoming link that is not up yet is dropped (there is nothing to cancel).
- `connect_failed`, `close` and `link_down`: `wait_longer` for an incoming link.
- `encryption`: also taken in Authenticating on an incoming link once the key was given.
- `secure`: clears the wait of an incoming link.
- `tick`: Authentication Requested, once, for an incoming link at its deadline.
- `forget`: clears the wait.
- New: `page_scan`, `wait_of`, `wait_longer`.

The outgoing path is unchanged: every bt-classic-1 test passes as it was. The one test that changed asserted that a Create Connection Command Status is not taken while an incoming link waits; it now calls `on_event` directly instead of the "must be taken" helper.

Also: `op::ACCEPT_CONNECTION_REQUEST` in lib.rs, and policy.rs's documentation (no code).

## Bugs

1. **A channel on a link with no keyboard would have stayed open.** Found in review of btd's glue, once the HID PSMs became served. A device on an authenticated link with no board (`KEYBOARDS` full) could open control and interrupt. `Keyboards::classic` returns early when there is no board, so nothing closed them. That cost a channel each in L2CAP's table, and their frames were dropped. Fix: btd (and the host test's mirror of it) disconnects an `Opened` for a handle with no keyboard. Proof: the code path is in both. No test fills `KEYBOARDS` with classic links, so this one is proved by reading.
2. **The simulated keyboard stopped coming back once the host closed it.** Found by `a_classic_keyboard_back_with_the_wrong_key_is_refused_and_waits_longer_each_time`: after the first refusal, nothing paged again. Cause: in sim_classic.rs, `classic_disconnect` dropped the link without scheduling a page. Fix: a keyboard that came back pages again `CLASSIC_PAGE_MS` after the host closes it. Proof: the test sees the second page rejected with 0x0D, then taken after the 5 s wait, then failing into a 10 s wait.
3. **Four test gaps, found by mutants.** These survived at first:
   - accepting with `bonded: false`;
   - taking an outgoing link's early Encryption Change as secure;
   - asking for authentication again instead of timing out;
   - not extending the deadline after asking.

   The first one is not equivalent. A device back that asks to pair with no Link Key Request first would have been paired. New tests:
   - `a_device_back_that_asks_to_pair_before_any_key_is_refused_too`;
   - `a_link_out_is_not_taken_as_secure_by_encryption_before_its_authentication`;
   - `a_device_back_asked_to_authenticate_has_the_whole_timeout_to_answer_and_is_asked_once`.

   Proof: all 39 mutants are caught (30 of classic.rs, 9 of hidp.rs).

No bug found in bt-classic-1's classic.rs. Its outgoing path needed no change. Only one thing there is stale: policy.rs documented `Act::LinkUp`'s `central` as always true for classic because classic connections were rejected. It still says true, and Connection Complete gives no role, so the documentation now says so.

## Tests

- **`cd bluetooth && cargo test --release`: 213 pass, none ignored.**
  - 14 are new in classic_tests.rs. The World harness gained a device that pages, authenticates the link itself or not, and has the key or not; and a controller that can stay silent. The tests cover:
    - taken as the peripheral, secured with the key, never paired;
    - asked to authenticate after `AUTH_WAIT_MS`, and encryption before the key not taken;
    - a lost key: refused (0x18), closed, the bond kept, a 5 s wait;
    - pairing anyway: closed;
    - pairing asked before any key: refused;
    - unbonded, non-peripheral, SCO and short requests left to the policy, nothing kept;
    - waits of 5, 10, 20 ... 300 s, not lengthened while rejected, cleared by a success;
    - busy: 0x0D, the connection out goes on;
    - never up, a status, Accept's Command Status, lost: each fails and waits;
    - E0, and a 7-byte key: closed;
    - page scan follows the bonds, and `forget` clears the wait;
    - waits kept for bonded devices only;
    - an outgoing link's early encryption not taken;
    - asked once, with the whole timeout.
  - 5 are new in hidp_tests.rs:
    - the device's own channels, with the descriptor kept;
    - none kept (none, empty, too long): boot;
    - nothing opened: asked for at `WAIT_MS`, also when only control was opened;
    - control first, nothing else taken; closed while waiting;
    - short of authenticated: refused at once; started once.
  - 4 are new in sim_tests.rs, through the host harness that mirrors btd's glue:
    - the keyboard goes away, pages, and types again with its bond: one passkey, SDP once, its own channels in order, the descriptor kept;
    - an unbonded keyboard paging: rejected 0x0F at once, no wait kept, nothing typed;
    - with no classic bond, no page scan, and nobody gets in;
    - the wrong key: refused 0x18, then 0x0D while waiting, then a longer wait, the bond kept, never paired again.
  - Changed: the report-protocol test uses a keyboard that does not come back, and the boot-test-order test expects `bt-classic-again-ok`. The Just Works test expects result 3.
- **Mutants:** 39 (30 of classic.rs's new code, 9 of hidp.rs's), all caught after the tests in Bugs 3.
- **Fuzz, 300 s each:**
  - `tools/fuzz.sh run 300 bt_classic`: coverage 536, 1152 inputs, no crash. The model gained step 13: device D pages, with a keyboard's or a phone's class and a link type. Its invariants:
    - Accept only when allowed, with role 1;
    - Reject only for a bonded device, with 0x0D;
    - taken exactly for a bonded peripheral's ACL request;
    - no IO Capability Reply and no `Paired` for a device back;
    - `Back` only after an Accept.

    It has a new seed: pair, down, page, back, key, AES-CCM, 16 bytes.
  - `tools/fuzz.sh run 300 bt_hidp`: coverage 1478, 482 inputs, no crash. The model gained bit 6 of the first byte: start with `again`, the descriptor kept or not. A keyboard back must never be asked for SDP. Two new seeds: its own channels in report mode and in boot mode.
- **btd and btsim:** `cargo check` passes for x86-64 and `aarch64-unknown-none` with no warnings, and clippy shows nothing in them. Clippy on the bluetooth crate shows nothing in the changed files.
- **bt-sim-test.sh against a stub.** Run against the stub qemu-boot.sh and stub mkiso, with the expected log extended by the return, it passes. Each of 13 one-line changes fails it with its own message: no page scan; no page; not taken; not with its bond; no Secured line; a second passkey (either side); not waited for; no own control channel; its own channel refused; SDP read again; the line not printed; the Just Works refusal result 2.
- **Not booted.**

## Testing note

Start: `make run64` with `btsim` on the kernel's command line, or `make bt-sim64-test`.

| Type | You should see |
|---|---|
| `bt pair 00:54:61:61:4A:03 classic` | `Type NNNNNN on the device, then Enter on it.`; then `paired with 00:54:61:61:4A:03 classic (...); bonded`; the shell runs `echo bt-classic-ok`; the log says `[btd] radio 0: page scan on (a classic bond exists: its device may come back)` |
| (wait about two seconds, typing nothing) | `[btsim] classic keyboard 00:54:61:61:4A:03: goes away ...`, `pages the host`, `[btd] link 0x..: 00:54:61:61:4A:03 classic is back (it connected to this host): securing it with its bond`, `... classic connected, encrypted with its bond (protected against a man in the middle)`, `a keyboard back: its channels awaited (its report descriptor kept)`; then the shell runs `echo bt-classic-again-ok`. No second passkey is shown |
| `bt forget 00:54:61:61:4A:03` | `forgotten`; the log says `page scan off (no classic bond)` |
| With a real classic keyboard paired: turn it off and on, or let it sleep, then press a key | it comes back by itself and types, with no passkey |

Not yet:
- The report descriptor is kept in memory only. After btd restarts, a keyboard that comes back types in the boot protocol, until the keyring keeps the descriptor with the bond.
- A keyboard that opens its channels before the host has read the key size gets security block (3). Most wait, or retry; the host opens them after `WAIT_MS` anyway.

Automated: `cd bluetooth && cargo test --release`, `tools/fuzz.sh run 300 bt_classic bt_hidp`, and `make bt-sim64-test`.
