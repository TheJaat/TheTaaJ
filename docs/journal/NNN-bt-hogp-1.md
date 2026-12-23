# bt-hogp-1 (M7, K219): a paired LE keyboard types

*Journal entry · TheJat-WSL, 2026-12-23. On bt-le-1 (4f3ce2132), with bt-att-1 (473a9643a) merged in. TheTaaJ: btd, btd.service, hid (report.rs and its tests), fuzz (hid_report and its seed). No kernel change. K219's fourth step toward M7's test, "Pair a Bluetooth keyboard". It joins bt-le-1's pairing to bt-att-1's HID over GATT client.*

## Why

After bt-le-1, btd could pair with an LE keyboard and encrypt the link, but it read nothing on the link. bt-att-1 gave a HID over GATT client (`bluetooth::hogp`) that nothing ran. Its reports were in the Report Map's own form, and nothing turned that form into keys. This branch closes the gap: a keyboard paired with `bt pair` types into the shell and into windows, as a USB keyboard does.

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

## Tests

- `cd hid && cargo test --release`: 18 pass (5 new: `a_boot_keyboards_report_is_read_as_the_boot_protocol`, `a_keyboard_with_ids_bitmaps_and_media_keys_is_read`, and the three above).
- Mutants of `keyboard()`: 14, all caught (listed in Bugs 1, plus the modifier bit, rollover usages, the rollover fill, None without a keyboard field, the report ID filter, and a variable bit read as set).
- `cd bluetooth && cargo test --release`: 129 pass (bt-le-1's 96 plus bt-att-1's 33).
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
| A keyboard that pairs with Just Works (no digits asked) | `[btd] link 0x..: a keyboard must be paired with a passkey; this one was not ...: closed`, and it types nothing |

Automated: `cd hid && cargo test --release`, `cd bluetooth && cargo test --release`, `cd servicefile && cargo test --release`, `tools/fuzz.sh run 120 hid_report`, and `make boot64-test`.
