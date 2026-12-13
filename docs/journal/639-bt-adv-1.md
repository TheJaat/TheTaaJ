# bt-adv-1: what a search finds - bounded, discoverable only, names safe to show, kinds named

Branch `bt-adv-1`, MaK-WSL/devices (Track E), 2026-12-11, TheTaaJ only (the kernel is unchanged at `be5663f`). K219. Stacked on `bt-sdp-1` (on `bt-4`). Merge order: `bt-4`, `bt-sdp-1`, this.

## Why

`bt scan` (bt-4) lists what a search finds. Every byte of it comes from devices in radio range: advertising reports, scan responses, inquiry results. bt-1 parsed names and appearances, but the parsing had no fuzz target. Reading it again found five things wrong (the Bugs below).

The coordinator's must-haves (2026-12-11):
- names stripped of control characters (ESC included), bidi overrides and invalid UTF-8, capped, and host-tested with an escape sequence;
- a flood of random addresses must not grow memory - the list capped, the weakest dropped, host-tested;
- fuzzing with both in mind.

## What changed

**`bluetooth` (the crate):**
- **`Printable(name)`** shows a name as a terminal may be shown it:
  - every byte sequence that is not UTF-8 becomes `?`;
  - every control character becomes `?` - C0 with ESC, DEL, and C1 with its one-character CSI 0x9B;
  - every character that changes how text around it is shown becomes `?`: bidi marks, embeddings, overrides and isolates (U+061C, U+200E/F, U+202A-E, U+2066-9), the zero-width characters, the line and paragraph separators, BOM, and the interlinear annotation marks (`is_unshowable`);
  - at most `NAME_SHOWN` (32) characters are shown. The name kept is at most 32 bytes, as before.
- **`FOUND_MAX` (64), and `merge` bounded.** With the list full, a new device takes the place of the one heard weakest, but only if it is heard stronger; otherwise it isn't kept. A device with no RSSI known counts as the weakest.
- **Only devices that ask to be found are listed** (Core, volume 3, part C, 9.2):
  - an inquiry's answer, which only discoverable classic devices send;
  - an LE advertisement with the limited or general discoverable flag.

  A scan response, or an advertisement without those flags, only fills in a device already listed. The new `Found::discoverable` says which a report is.
- **`Found::random`:** an LE random address (address types 1 and 3) is not the public address with the same bytes; the two are kept apart.
- **RSSI 127** ("not available", Core 7.7.65.2) is read as none.
- **Advertising data:**
  - `ad::flags`;
  - `ad::tx_power` (kept as `Found::tx_power`);
  - `ad::has_uuid16` over the complete and incomplete 16-bit service UUID lists, used for the HID service (0x1812, `Found::hid_service`), which `is_input` now counts.
- **`Found::kind`:** what a device says it is, in a word or two:
  - from its appearance: keyboard, mouse, joystick, gamepad, drawing tablet, pen, input device, phone, computer, watch, headphones, speaker, media player;
  - else from its class of device: computer, phone, headset, headphones, speaker, audio device; for peripherals keyboard, mouse, keyboard and mouse, joystick, gamepad, drawing tablet; printer or camera;
  - else from the HID service.
- **The layouts,** checked against the Core:
  - **Inquiry Result:** fields array by array; class at 1 + 9n. Already right.
  - **With RSSI and Extended:** one response each; class at 9, RSSI at 14, the extended response at 15. Already right.
  - **LE advertising reports:** the Core lays several reports out field by field. Controllers and the other hosts lay them one after another, and send one at a time, which reads the same either way. This is now written down at the code.

**btd:**
- keeps `FOUND_MAX` devices (16 before);
- shows each name through `Printable`;
- says "LE random" for a random address;
- names a device's kind in brackets ("(keyboard)", "(headset)"), where it said "(a keyboard or mouse)" before.

**The fuzz target `bt_adv`:**
- Each fuzzed piece becomes an event: an LE advertising report (its subevent made right), an Inquiry Result, one with RSSI, or an extended one.
- Every report is merged into a list of `FOUND_MAX`.
- Checked:
  - the list never holds more, nor the same device twice;
  - every name is at most 32 bytes;
  - every name, and the whole input as a name, is shown with no unshowable character and at most 32 characters.
- `tools/fuzz.sh` seeds it with a keyboard's advertisement, its scan response (a name with an escape and a right-to-left override in it), and an extended inquiry result.

## Bugs

1. **btd let a name reorder or disguise itself on the screen.**
   - Evidence: bt-4's `devices_text` replaced `char::is_control` characters only. U+202E (right-to-left override) is not a control character (it is Cf), so a name "Kbd\u{202E}txt.exe" shown in the shell reversed what followed it. Zero-width characters could make two names look alike.
   - Fix: `Printable`, in the crate where it is host-tested, used by btd.
   - Proof: `a_name_is_shown_without_escapes_reordering_or_bad_bytes`:
     - ESC [2J, ESC ]0;…BEL and a C1 CSI become `?`;
     - an RLO, an LRI, an RLM, an ALM and a BOM become `?`;
     - bad bytes and a cut character become `?`;
     - 100 bytes, or 33 two-byte characters, show as 32 characters.
2. **A full list could not take the device that mattered.**
   - Evidence: `merge` (bt-1) dropped any new device once its 16 slots were full. One advertiser cycling random addresses - an ordinary phone does it every 15 minutes; a hostile one every 20 ms - filled the list first, and the keyboard next to the computer was never shown.
   - Fix: 64 slots, the weakest giving way to a stronger signal.
   - Proof: `a_flood_of_made_up_addresses_grows_nothing_and_cannot_hide_a_near_device`:
     - 10 000 advertisements from different random addresses at -90 dBm, and the list holds 64;
     - a device at -50 dBm is then listed;
     - one at -100 dBm, or with no RSSI, pushes nothing out.
3. **A random address and a public one with the same six bytes were one device.**
   - Evidence: `merge` matched on the bytes only, so a random address chosen to equal a known device's public one would have filled in or renamed it.
   - Fix: the address type is kept and matched.
   - Proof: `a_random_address_is_not_the_public_one_with_the_same_bytes`.
4. **RSSI 127 was shown as "127 dBm".**
   - Evidence: an advertising report's RSSI of 127 means "not available". bt-1 kept it as a value, and it would have been the strongest signal in any comparison.
   - Fix: read as none.
   - Proof: in the flood test, a report with 127 counts as weakest.
5. **Devices that do not ask to be found were listed,** as were scan responses for devices never listed.
   - Fix: the discoverable flags.
   - Proof: `le_scanning_finds_a_keyboard_and_its_name_from_the_scan_response` (changed): its mouse now advertises with flags, its keyboard's name now comes in a scan response, and a device with no flags, with a scan response of its own, is not listed.

## How I checked it

- **Host tests,** `bluetooth`: 46 (42 before). There are four new tests (the four named above) and one changed.
- **Kinds:** `what_a_device_is_comes_from_its_appearance_class_or_services` covers:
  - appearances: keyboard, mouse, gamepad, headphones, phone;
  - the HID service in a UUID list, with TX power, and in an odd-length list;
  - classes of device: keyboard, mouse, combo, gamepad, headset, computer.
- **Fuzzing:** `FUZZ_JOBS=1 nice -n 19 tools/fuzz.sh run 120 bt_adv`: 120 s, coverage 335, 482 inputs kept, no crash.
- **Builds:** `user` with `cargo check --release --bins` for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, no warnings.
- No boot was run (development only today). QEMU has no Bluetooth device, so `bt scan`'s output is checked through the crate's tests only.

## Left

- **Extended advertising reports** (LE meta 0x0D): btd turns on legacy scanning, which Bluetooth 5 controllers still answer with legacy reports. Extended scanning (longer data, the coded PHY) is a later step.
- **Classic names:** a classic device without an extended inquiry response has no name until a Remote Name Request is sent to it, which is a later step.

## Testing note

- Host-only: `cd bluetooth && cargo test` and `tools/fuzz.sh run 60 bt_adv`.
- On a machine with a radio, `bt scan` lists devices as `ADDRESS LE|LE random|classic RSSI dBm "NAME" (KIND)`. A name with odd characters shows `?` in their place.
