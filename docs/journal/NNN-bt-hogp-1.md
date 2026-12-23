# bt-hogp-1 (M7, K219): a paired LE keyboard types, and comes back by itself

*Journal entry · TheJat-WSL, 2026-12-23. On bt-le-1 (4f3ce2132), with bt-att-1 (473a9643a) merged in. TheTaaJ: btd, btd.service, bluetooth (le.rs, lib.rs and their tests), hid (report.rs and its tests), fuzz (hid_report, bt_le and their seeds). No kernel change. K219's fourth step toward M7's test, "Pair a Bluetooth keyboard". It joins bt-le-1's pairing to bt-att-1's HID over GATT client.*

## Why

After bt-le-1, btd could pair with an LE keyboard and encrypt the link, but it read nothing on the link. bt-att-1 gave a HID over GATT client (`bluetooth::hogp`) that nothing ran. Its reports were in the Report Map's own form, and nothing turned that form into keys. This branch closes the gap: a keyboard paired with `bt pair` types into the shell and into windows, as a USB keyboard does.

A keyboard also closes its link whenever it sleeps, and then advertises to be connected again. Before this branch nothing answered, so after every pause the user had to run `bt pair` again. Now btd reconnects a bonded device by itself.

## What changed

- **Merge of bt-att-1:** `bluetooth/src/att.rs` and `hogp.rs`, their tests, and the `bt_att` fuzz target. There were no conflicts; `cd bluetooth && cargo test --release` gives 129 tests.
- **hid/src/report.rs, `keyboard(descriptor, report)`:** any keyboard input report as the boot protocol's 8 bytes, for `input::usb::BootKeyboard`. It reads:
  - array slots (the usual six keys), counted from the field's logical minimum, and only within both the logical range and the usage range;
  - variable bits: modifiers, or a bitmap of every key ("n-key rollover"), each its own usage when set.
  - Rules:
    - Modifiers (0xE0 to 0xE7) go to the first byte.
    - Constant fields are skipped, and so is any field whose usages are not all on the keyboard page (0x07).
    - A key in two places counts once.
    - More than six keys, or a slot saying ErrorRollOver, POSTFail or ErrorUndefined, gives every slot 0x01, as the boot protocol says it. The boot keyboard ignores that report.
    - It returns None for a report with no keyboard field, such as media keys or a mouse report on the same device.
- **btd:**
  - `Keyboards` holds up to 4 `hogp::Client`s, one per paired or secured LE link.
  - A client is started on `Do::Paired` and `Do::Secured`, with the link's security (Authenticated only after passkey entry or a comparison) and `needs: Authenticated`. ATT on that link goes to the client (`att_client`), and its PDUs go out through `send_fixed`.
  - Ready:
    - The Report Map is parsed with `hid::report` and must have a keyboard application. Otherwise the link is closed: "a HID device, not a keyboard" (nothing else is driven yet).
    - A device without a Report Map uses the boot protocol.
  - Reports go to `hid::report::keyboard`, then `BootKeyboard`, then the PS/2 decoder (layout, Shift and Ctrl as every keyboard has them). Their bytes go to the keys' channel and their codes to the display, through `taaj::keys::Out`, as usbhid sends them.
  - Held keys repeat, as in usbhid. Keys that a lagging reader did not take are held and tried again (`flush`, a deadline of the next tick).
  - **Just Works keyboards type nothing.** If the client needs Authenticated and the link has only Encrypted (a keyboard paired without a passkey), btd closes the link with Authentication Failure and logs "a keyboard must be paired with a passkey; this one was not (bt forget it, then bt pair it again)". This is the CVE-2023-45866 rule: a device that can pair without user input must not type. hogp also passes no report from a link below `needs`.
  - **Teardown:**
    - When a link goes down, its encryption is lost, the client fails, or the radio goes, every key still down is said up (`let_go`), the ATT client is turned off, and the client's counts are logged if not zero.
    - With Security None, the central already closes the link, so btd does not send a second Disconnect.
  - Startup handles 4 (the keys' channel) and 5 (the display) are new. **btd.service** grants `keys.out send` and `display.tx send`, as usbhid.service does. Without them, btd still pairs but types nothing.

- **Reconnecting bonded devices: `le::Central`'s `watch`, `pause`, `advertised`, `is_busy`, `is_scanning`.**
  - **The scan.** While the host watches and a bonded device has no link, the central runs a passive LE scan (it never sends a scan request). The scan is off:
    - while a connection is being made, and before LE Create Connection is sent (a controller may refuse a connection while it scans);
    - while a pairing runs;
    - while the host's own `bt scan` has the scanner (`pause`).
  - **Answering.** A connectable advertisement (ADV_IND or ADV_DIRECT_IND, the new `Found::connectable`) from a bonded device without a link gets a connection. The device may be on its own address, its identity, or a private address that its IRK resolves. Then the link is encrypted with the bond's key, as `bt pair` of a bonded device already did.
  - **A reconnection never pairs.** If the bond is forgotten while the connection is being made, the link is closed.
  - **Backoff per bond.** A reconnection that fails waits before the next try: `RETRY_FIRST_MS` (5 s), doubling up to `RETRY_MAX_MS` (5 min). A failure is no connection, encryption refused (a device claiming a bonded address without its key), or the link lost before encryption. A success starts the backoff over, and `retry` moves with the bond table in `keep`, `add_bond` and `forget`.
  - **The controller's duplicate filter.** It reports each device once per scan, so when a backoff ends during a scan, the scan is turned off and on again. Otherwise a device that advertised during its backoff would never be reported again.
- **btd:**
  - watches from the start of each radio's drive;
  - hands LE advertising reports to the central while it scans, logging "a bonded device is back, at ...: reconnecting";
  - pauses the scan around `bt scan`;
  - answers Pair with BUSY while the central `is_busy()` (also while a bond's encryption runs), so a reconnection's answer never goes to a Pair request.

## Bugs

1. **Seven gaps in `keyboard()`'s first tests, found by mutants.** 7 of 13 mutants survived:
   - six slots treated as five;
   - no duplicate check;
   - the logical-range check removed;
   - the usage-range check removed;
   - constant fields read;
   - the logical minimum not subtracted;
   - the page check removed.

   Cause: the first tests used only the specification's boot keyboard, whose logical and usage ranges match, which has no constant field with usages, and whose logical minimum is 0. Fix: three tests (`six_keys_fit_and_one_key_twice_is_one_key`, `an_arrays_value_is_read_within_both_its_ranges`, `constants_and_other_pages_are_no_keys`) with descriptors that differ in each of those ways.

   While writing them I also changed the page rule. A field is now read only if its first and last usages are both on the keyboard page; before, either was enough, and an inner check per usage covered the rest. A 14th mutant (the first usage's check dropped) then survived. A case running from the page before into the keyboard page now catches it. Proof: all 14 mutants fail a test, and the unchanged code passes.

2. **A lost link would have been closed twice.** Found in review of the diff. When encryption is lost or pairing fails, `Central` closes the link and says `Security::None`. Passing that to the client would have made it ask for Authenticated again, so btd would have sent a second Disconnect. Now Security None lets the keyboard go and leaves the closing to the central.


3. **A device waiting out its backoff would never have been tried again.** I found this while wiring the scan into btd. `Controller::scan`, and so the central's scan, asks the controller to filter duplicates: each device is reported once per scan enable. Advertisements during a device's wait are ignored, and with the filter on the device is then never reported again, so it would have waited for ever. Fix: `tick` restarts the scan when a wait ends. Proof: `the_scan_starts_again_when_a_wait_is_over` (off, passive parameters, on, all at the right tick and only once), and the mutant without the restart fails it.
4. **Four gaps in the reconnection tests, found by mutants.** 21 mutants of the new code in le.rs and lib.rs; 4 survived the first tests:
   - the scan kept off while connecting;
   - the scan kept off while pairing;
   - a link lost while encrypting counted as a failure;
   - `is_busy` while encrypting.

   Cause: the harness's controller answered encryption at once, and no test looked at the scanner in the middle of a connection or a pairing. Fix: the harness gained a `silent` controller, plus `no_scan_while_a_connection_is_made_or_a_pairing_runs` and `a_reconnection_lost_before_it_is_encrypted_counts_as_failed`. One survivor is equivalent: `forget` clearing the bond's retry. A freed place's retry is reset when it is filled, and a restart for it ends the same way as the tick's own `rewatch`. Proof: 20 of 21 caught; the unchanged code passes.## Tests

- `cd hid && cargo test --release`: 18 pass (5 new: `a_boot_keyboards_report_is_read_as_the_boot_protocol`, `a_keyboard_with_ids_bitmaps_and_media_keys_is_read`, and the three above).
- Mutants of `keyboard()`: 14, all caught (listed in Bugs 1, plus the modifier bit, rollover usages, the rollover fill, None without a keyboard field, the report ID filter, and a variable bit read as set).
- `cd bluetooth && cargo test --release`: 139 pass: bt-le-1's 96, bt-att-1's 33, and 10 new. Nine are le.rs tests of reconnecting:
  - the keyboard back on a private address;
  - pausing;
  - the backoff growing to its cap and starting over;
  - what is never answered;
  - no pairing on a reconnection;
  - no scan while pairing;
  - the restart;
  - no scan while connecting or pairing;
  - a link lost while encrypting.

  The tenth is `only_undirected_and_directed_advertising_is_connectable`.
- Mutants of the reconnection: 21, 20 caught, 1 equivalent (Bugs 4).
- `tools/fuzz.sh run 300 bt_le`: no crash, coverage 2858, 1367 inputs kept.
  - It has three new steps: watch, pause, and an advertisement, plus a new seed (`back`).
  - New invariants: the scanner is turned on only when off and off only when on; never on while the host's search has it; passive; and no connection is asked for while it scans.
- `cd servicefile && cargo test --release`: 52 and 4 pass, with btd.service's two new grants.
- `cd user && cargo clippy --release --bin btd`: nothing in btd.rs. `cargo check` for x86-64 and aarch64-unknown-none: no warning.
- `tools/fuzz.sh run 240 hid_report`: coverage 445, 1159 inputs kept, no crash.
  - It has a new seed: the boot keyboard with two reports.
  - The target now checks that every keyboard report it reads comes out in the boot form: a zero second byte; keys between 4 and 0xDF, each once, keys first and then zeros; or all ErrorRollOver.
- **Not tested here:**
  - btd's glue (Keyboards, board_out) is in a binary and has no host test. bt-sim-1 is to boot it against a simulated radio and keyboard.
  - **Not booted.**

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (boot) | btd starts as before; no `started without` line. The boot test's btd checks pass. |
| `bt bonds` | `no bonds` (bt-le-1's checks unchanged) |
| With a USB Bluetooth radio passed through and an LE keyboard pairing: `bt pair ADDRESS random`, then type the digits shown on the keyboard and press its Enter | `paired with ... (passkey entry: ...); bonded`; the log says `[btd] link 0x..: a keyboard (N bytes of Report Map), typing` |
| Type on that keyboard | the letters appear at the shell prompt, Shift and Ctrl work, and a held key repeats |
| Turn the keyboard off while holding a key | the key does not stay held; the log says the link is down |
| Let the keyboard sleep (or turn it off and on), then press a key | the log says `a bonded device is back, at ...: reconnecting`, then `connected, encrypted with its bond`, then `a keyboard ..., typing`; keys work again with no `bt pair` |
| `bt scan` while a bonded keyboard is away | the search works as before; afterwards the keyboard still comes back by itself |
| A keyboard that pairs with Just Works (no digits asked) | `[btd] link 0x..: a keyboard must be paired with a passkey; this one was not ...: closed`, and it types nothing |

Automated: `cd hid && cargo test --release`, `cd bluetooth && cargo test --release`, `cd servicefile && cargo test --release`, `tools/fuzz.sh run 120 hid_report`, and `make boot64-test`.
