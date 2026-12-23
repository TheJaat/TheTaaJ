# bt-classic-1 (M7, K219): btd pairs with a classic Bluetooth device, Secure Connections only

*Journal entry · TheJat-WSL, 2026-12-23. On bt-hogp-1 (ee6b0adab), with bt-sim-1 (37046dd57, TheKernel 5d66cee) merged in; TheKernel bt-classic-1 (53047827) on bt-sim-1's. TheTaaJ: bluetooth (new classic.rs and its tests; lib.rs, policy.rs and their tests), btd, bt, idl/bluetooth_admin.idl (its documentation only; the layout is unchanged), fuzz (bt_classic). No kernel change. This is K219's next step for M7's "Pair a Bluetooth keyboard": many keyboards are classic (BR/EDR) only.*

## Why

Before this branch, btd paired only with LE devices. Policy refused every step of a classic pairing (PIN, link key, I/O capabilities, confirmation, passkey), which was right while nothing could pair properly. Classic keyboards (most multi-device ones, and older ones) could not be paired at all. This branch adds classic pairing, as strict as LE's. The keyboard's keys over classic (the HID control and interrupt channels) are the next branch.

## What changed

- **bluetooth/src/classic.rs, `Pairer`:** classic links out, and their security. Like le.rs, it does no I/O.
  - **Connecting.** `connect(peer)` sends Create Connection only to the device the user names, one at a time, with a 30 s limit per step. `accepts` then `start` ask for authentication.
  - **Answering the controller's Secure Simple Pairing events for that device:**
    - The link key comes from its bond, otherwise a negative reply.
    - The I/O capability reply is DisplayYesNo, MITM required, dedicated bonding. So:
      - a keyboard is paired by Passkey Entry (`Do::Show`: the user types the digits on it);
      - a device with a display, or one that only displays, by Numeric Comparison (`Do::Compare`, asked of the user here);
      - one with neither by Just Works, agreed to without asking because the user chose the device, and only `Encrypted`.
    - A passkey asked of this side (`Do::Ask`) is sent only if it is six digits.
  - **Only a Secure Connections key is kept:** type 8 (authenticated P-256) or 7 (Just Works P-256). P-192 (4, 5), legacy combination keys (0, 6) and debug keys (3) close the link, and the key is forgotten.
  - **Encryption must be AES-CCM** (Encryption Change's value 2) **with a 16-byte key** (Read Encryption Key Size). A shorter key is what the KNOB attack (CVE-2019-9506) makes both sides agree to. Only then:
    - `Do::Security` is sent: Authenticated for type 8, Encrypted for type 7;
    - the bond is kept and `Do::Paired` is sent, or `Do::Secured` for a bond's link.
  - **A bond's device that lost its key** fails authentication; the link is closed and the bond kept. If the controller then asks to pair, the IO capability request gets "pairing not allowed": a device cannot make the host pair again by claiming it lost its key.
  - **Events for any other address** are not taken (`on_event` returns false), so policy refuses them as before.
- **policy.rs:**
  - `start` turns on Simple Pairing and Secure Connections host support. A radio that refuses them is not refused for that; its pairings then give keys that are not Secure Connections ones, which classic never keeps.
  - `Act::Encryption` gained `enabled` (`REFRESHED` after a key refresh).
  - New `Act::ClassicFailed { address, status }`.
- **lib.rs:** the classic opcodes and SSP events, and their event-mask bits.
- **btd:**
  - a `Pairer` per radio, with classic bonds kept across radios in `Bonds { le, classic }`;
  - classic events to the pairer first;
  - classic links not asked for are closed;
  - the security of classic links comes only from the pairer. Before, any encryption made a link `Encrypted`, before its key size was known.
  - **Pair:** a device is classic if asked so, or if `bt scan` found it by inquiry and not by LE. Passkey, Confirm and Cancel go to the classic pairer while it is busy. `bt bonds` lists classic bonds, and `bt forget` forgets either kind.
  - Failures are explained in words, for example "the link's key is 7 bytes, not 16: closed (a man in the middle may have shortened it)".
- **bt:** `bt pair ADDRESS [random|classic]`. The admin protocol's address type now documents 2 as classic; the layout is the same (`make idl-check` passes).

## Bugs

1. **A downgrade to E0 after AES-CCM made a link secure. Found by the fuzzer.** The first 300 s run of `bt_classic` found 24 crash inputs, all failing the same invariant: "secure without AES-CCM and a whole key". Cause: `encryption` checked the mode only in the Encrypting step. An Encryption Change to E0 (enabled 1) while the key size was being read was taken as "the controller repeating itself", and a size of 16 then made the link `Authenticated` on E0. Also, once a link is secure the pairer no longer tracks it, so a later downgrade went unnoticed. Fix:
   - anything but AES-CCM on, at any step, closes the link;
   - btd drops the security of any classic link whose encryption leaves AES-CCM (not a key refresh) and closes the link.

   Proof:
   - `a_downgrade_to_e0_at_any_step_closes_the_link`;
   - all 24 crash inputs replay without a crash after the fix;
   - a second 300 s run: coverage 2045, 884 inputs kept, no crash.

2. **The test harness modelled the HCI wrongly, and a mutant showed it.** My fake controller answered a DisplayOnly device with a passkey request to this host. In fact, a DisplayYesNo host and a DisplayOnly device do Numeric Comparison, confirmed automatically on the device's side only (Core, vol 3, part C, 5.2.2.6), so this host gets a confirmation request. Under the wrong harness, the mutant "auto-confirm any device that is not DisplayYesNo" survived. That mutant would agree to a DisplayOnly device's pairing without the user. Fix: the harness follows the table; `a_device_with_a_display_is_compared_and_one_that_shows_is_typed_here` checks that the user is asked for a DisplayOnly device; a separate test drives Ask directly. Proof: the mutant now fails.
3. **Four more test gaps, found by mutants.** None of these was checked:
   - an Encryption Change with a failure status but "AES-CCM";
   - a key-size answer with a failure status but 16;
   - `accepts` before the link is up;
   - a Command Status of 0 for Create Connection.

   Each now has a case. Proof: 23 of 24 mutants are caught. The one left is equivalent: `close` clearing the key, which no step reads after Closing.
4. **A classic link was called `Encrypted` before its key size was known.** Found in review of btd. Before this branch, any Encryption Change on a classic link set L2CAP's security to `Encrypted` straight away, so a KNOB-shortened key would have counted. No classic channel was served yet, so nothing could use it, but the HID channels (next) would have. Now only the pairer gives a classic link its security, after AES-CCM and a 16-byte key.

5. **A Just Works keyboard was reconnected about 400 times a minute.** Found by bt-sim-1's host test of btd's glue, which was ignored until a fix (bt-sim-1's journal, bug 2). btd closed a Just Works keyboard ("a keyboard must be paired with a passkey") but kept its bond. Every time the keyboard advertised, the central (bt-hogp-1's reconnection) connected it and encrypted with that bond. That counted as a success, so the backoff started over, and btd closed it again. Nothing was typed, but each round cost four log lines and the radio's time. Fix: btd forgets the bond of a keyboard it closes for that reason. `Keyboards` notes the device; the drive loop forgets the bond and logs "its Just Works bond forgotten". The device is recorded, not the link, because the link may already be down when the note is read. The bond was of no use anyway: the user must pair again, with a passkey, and the log line now says so. Proof:
   - `a_just_works_keyboard_closed_for_its_pairing_is_not_reconnected_over_and_over` is no longer ignored, and passes with 0 reconnects in a minute;
   - bt-sim-test.sh (TheKernel 53047827) checks for the forgetting line, that `bt bonds` no longer lists the device, and that it is never reconnected.

## Tests

- `cd bluetooth && cargo test --release` (and `--features sim`): 166 pass, with bt-sim-1's tests merged in, none ignored. 14 of them are new in classic_tests.rs. A fake controller there runs SSP's events in the order a real one does, for each I/O capability, key type, encryption mode and key size. The tests cover:
  - Passkey Entry: bonded, in order;
  - a wrong passkey: closed, nothing kept;
  - comparison, yes and no;
  - DisplayOnly asked;
  - a passkey asked here: sent only as six digits;
  - Just Works without asking, and only Encrypted;
  - key types 0, 3, 4, 5 and 6 never kept;
  - E0, off, a failure status, and key sizes 1, 7 and 15 all closed;
  - a bond secured without pairing;
  - a lost key: closed and kept;
  - a bond asked to pair: refused;
  - other devices' events left to policy;
  - timeouts at connecting and at the prompt, cancelling, and Command Status;
  - a link lost while pairing;
  - keys not in Debug;
  - a downgrade to E0 at any step.
- The policy tests were updated for the new start commands, `ClassicFailed` and `enabled`.
- Mutants of classic.rs: 24, 23 caught, 1 equivalent (Bugs 3).
- `tools/fuzz.sh run 300 bt_classic` (new target, with two seeds: a whole pairing, then a reconnection with the bond): after the fix in Bugs 1, coverage 2045 and no crash. Invariants:
  - every command is one the pairer makes, with its length;
  - a link key is given only as a bond's own, to its device;
  - Paired and Secured come only just after their security, and only after AES-CCM and a 16-byte key;
  - at most 8 bonds;
  - digits at most six.
- `make idl-check` passes.
- btd and bt: clippy shows nothing in them; check passes for x86-64 and AArch64.
- **Not booted.**

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (boot) | btd starts as before. |
| `bt pair 01:02:03:04:05:06 classic` with no radio | `bt: no Bluetooth radio is plugged in` |
| `bt pair 01:02:03:04:05:06 sideways` | the usage line, with `[random\|classic]` |
| With a USB Bluetooth radio passed through and a classic keyboard pairing: `bt scan`, then `bt pair ADDRESS` (as `bt list` writes it) | `Type NNNNNN on the device, then Enter on it.`; after typing it on the keyboard: `paired with ADDRESS classic (Secure Connections, protected against a man in the middle); bonded` |
| Then `bt bonds` | `ADDRESS classic, protected against a man in the middle` |
| A keyboard (or radio) without Secure Connections | `... paired without Secure Connections (key type 4): refused, nothing kept`; `bt bonds` does not list it |

The keyboard's keys over classic come with the next branch (HID control and interrupt channels). Until then a paired classic keyboard is connected, encrypted, and types nothing.

Automated: `cd bluetooth && cargo test --release`, `tools/fuzz.sh run 120 bt_classic`, `make idl-check`, and `make boot64-test`.
