# bt-sim-1 (M7, K219): a Bluetooth keyboard pairs and types in a boot, with no radio

*Journal entry · TheJat-WSL, 2026-12-23. On bt-hogp-1 (640a8398a), with bt-hogp-1's reconnection (ee6b0adab) merged in. TheTaaJ: bluetooth (sim.rs and its tests, Cargo.toml), btsim (new), btd (one fix), init, servicefile, the services btsim, usbbt and btd, init.conf, the Makefile, docs/tier1-tests.md. TheKernel (bt-sim-1): programs.rs, qemu-boot.sh (`digits:`), typed_line.py, bt-sim-test.sh. K219's fifth step toward M7's test, "Pair a Bluetooth keyboard": that test, booted, without a radio.*

## Why

bt-le-1, bt-att-1 and bt-hogp-1 made the whole LE keyboard path: pairing, the bonds, HID over GATT, the keys to the shell, reconnecting a keyboard that comes back. Each part was tested on the host against its own harness, but no boot ran them together. QEMU has no Bluetooth device, so nothing in a boot could. This branch gives btd a radio to drive in a boot: `btsim`, a simulated radio with two LE keyboards behind it, in usbbt's place. With it, a boot test pairs, types, lets the keyboard go away and come back, and checks that a Just Works keyboard is refused.

## What changed

- **`bluetooth::sim`** (new, no_std, no allocation; the `sim` feature, and the tests):
  - **The controller.** `Radio` answers HCI as a controller does:
    - the start-up commands (Reset, version, features, address, buffers, event masks), with Command Complete. It reports itself as HCI 5.0, company 0xFFFF (the SIG's "for tests"), LE only, and 4 LE buffers of 251 bytes;
    - LE Create Connection gets a link only for a keyboard's address. Any other address gets nothing until the host cancels, as a controller does;
    - LE Enable Encryption gets Encryption Change, on only if the keyboard holds the same key (its pairing's or its bond's), else status 0x06;
    - Disconnect is answered too;
    - LE Set Scan Parameters and Scan Enable. While scanning, each keyboard without a link is reported once per Scan Enable (ADV_IND, its own random static address, name, the HID service, keyboard appearance), as a controller filtering duplicates reports;
    - Number of Completed Packets for every ACL packet the host sends;
    - the keyboards' frames go out in 27-byte ACL packets, so the host puts them back together.
  - **The keyboards.** Each has a security manager responder (`smp::Pairing`) and a GATT server: GAP, HID (a boot keyboard's 63-byte Report Map without IDs, one input report with its CCCD, one output report, Protocol Mode, HID Information, Control Point) and Battery. The MTU is 23, so the Report Map is read with Read Blob. The server answers Exchange MTU, Find Information, Read By Group Type, Read By Type, Read, Read Blob, Write and Write Command, and gives the usual errors for the rest.
    - **C2:54:61:61:4A:01**, DisplayOnly. It shows the passkey and the host's user types it. Its HID service is open only on an authenticated link. Once its link is authenticated and its input report's notifications are on, it waits 1.5 s and types `echo bt-typed-ok` and Enter, one report a key down, one a key up, 40 ms apart. Two seconds later it goes away: it drops the link (Disconnection Complete, 0x13) and advertises a second later. Reconnected and encrypted with its bond, it types `echo bt-again-ok` and stays.
    - **C2:54:61:61:4A:02**, NoInputNoOutput: Just Works only, so its link is never authenticated. Its HID service needs only encryption, and it is pushy. It types `echo bt-justworks-typed` as soon as its link is encrypted, notifications on or not, as a keyboard pretending to be one would (CVE-2023-45866).
  - What happens is said as `Note`s (connected, passkey, paired, encrypted, typing, went away, advertised, ...) for the log.
- **`btsim`** (new program): `bluetooth::sim` on usbbt's link to btd. It answers each of btd's Hellos with its one `Radio`. It holds what btd's channel cannot take yet and sends it in order. It logs the notes; the passkey line is `[btsim] passkey NNNNNN: shown by the keyboard C2:54:61:61:4A:01`. The lines the keyboards type are never logged: the test looks for the shell's. After a keyboard's third connection, only every hundredth is logged (see Bugs 2).
- **How btsim is chosen at boot**, as K218's `wifisim` is:
  - a new fact `btsim` (servicefile's FACTS; init's `holds`: the word `btsim` on the kernel's command line);
  - `btsim.service`: `when btsim`, granted usbbt's link to btd (`usbbt.hci`) and its pings;
  - `usbbt.service`: `unless btsim`;
  - `btd.service`: `when usb btsim`, so btd runs on a machine with no USB too;
  - init.conf starts btsim after usbbt;
  - the kernel embeds btsim (TheKernel's programs.rs).

  Without the word, nothing changes: btsim is never started.
- **btd**: one fix, Bugs 1.
- **The boot test, `bt-sim64-test`** (TheKernel's `kernel64/scripts/bt-sim-test.sh`; in `test64`; in docs/tier1-tests.md as not yet on AArch64). One x86_64 boot from a CD whose menu.cfg says `btsim`. The steps and checks are in the Testing note.
- **qemu-boot.sh's `digits:TEXT`**. It waits up to 90 s for TEXT in the log after the last key, then types the digits that follow it: here, the passkey btsim shows, typed at `bt pair`'s prompt. typed_line.py takes the line it is part of as not plain text.

## Bugs

1. **btd listed the radio it was driving as "not used".** Found while writing btsim's start. Every transport says `Hello` and announces its radios, and answers btd's `Hello` by announcing them again. When btd starts after the transport, btd's `Hello` is answered after the first announcement had come. btd took the second announcement for a new radio (`Radios::add`: remove, then add as waiting) while it drove the first. `bt radios` then said `not used (one radio at a time)` for the radio in use. usbbt hits the same when a radio is plugged in before btd starts.
   - **Fix** (btd.rs, `Radios::add`): the radio being driven, announced again with the same identity and place, stays driven.
   - **Proof**: by reading the code only. btd has no host tests, and the boot test's `bt radios` step checks it.
2. **btd's glue, not fixed: a Just Works keyboard is reconnected over and over.** Found by the host test of the whole path (`a_just_works_keyboard_closed_for_its_pairing_is_not_reconnected_over_and_over`, ignored until btd changes). btd closes a Just Works keyboard (`a keyboard must be paired with a passkey`) but keeps its bond.
   - Whenever the keyboard advertises, the central reconnects it and encrypts the link with that bond. For the central that is a success, so its backoff starts over. Then HID over GATT is read, and btd closes the link again.
   - Against btsim this came to **400 times a minute**. btsim advertises once per scan, and the central scans again after every link it loses. Nothing is typed, but btd's log gets four lines each time, and the radio is never idle.
   - **Fix: not mine to choose** (btd's logic). Either forget the bond btd refuses, or count that close as a failed reconnection so the backoff grows. The boot test pairs the Just Works keyboard last and ends with `bt forget`, the remedy btd's message names. btsim logs only the first three connections of a keyboard, then every hundredth.
3. **The host harness first took the keyboard's keys before the link's encryption.** I found this when the first full run failed: `Pairing { reason: 8 }`, the host refusing the keyboard's identity.
   - **Cause**: the harness delivered the radio's ACL packets apart from its events. So the keyboard's Identity Information, sent after the Encryption Change event, was read before it.
   - btd does not do this. `link::Host` keeps ACL packets only as it reads events, so they are read in order.
   - **Fix**: the harness's air is now one queue in order, read as `link::Host` reads it. This was not a bug in btd, but a real controller's race would hit the same: Linux handles ACL that comes before Encryption Change, and btd does not.
4. **typed_line.py took `see~~:` and `next~~:` for keys.** Found by checking the boot test's lines against the stub. A line typed after a long wait was then "not plain text", so it was waited for by counting run lines, not by its own text. Since `bt-sim-test.sh`'s keyboards run lines of their own, that count could be off by one. Fix: both are skipped, as `see:` and `next:` are. Proof: typed_line.py on the test's keys gives each line's text, `bt pair C2:54:61:61:4A:02 random` and `bt bonds` included.
5. **Six gaps in the sim's first tests, found by mutants.** 15 mutants of sim.rs; 6 survived the first tests:
   - typing without notifications on;
   - typing on an unauthenticated link;
   - no Number of Completed Packets;
   - advertising with a link;
   - reported again on every tick;
   - Find Information past the MTU.

   Fix: `the_passkey_keyboard_types_only_once_asked_for_its_reports`, `a_keyboard_that_is_not_pushy_types_nothing_on_a_just_works_link`, the packets counted both ways in the passkey test, `each_keyboard_without_a_link_is_reported_once_a_scan`, and a Find Information of every handle. Proof: 15 of 15 caught.

Mutants: 15 of sim.rs (the security gate, encryption by key, the typing conditions, the scan, the server's offsets and MTU, completed packets, the second link's line): all caught.

## Tests

- `cd bluetooth && cargo test --release`: 151 pass, 1 ignored (Bugs 2). 12 of them are new, in sim_tests.rs. Their harness, `Host`, follows btd's `drive`, `act`, `board_out` and `press` step by step: `Controller`, `policy`, `l2cap::Engine`, `le::Central` (watching for bonded devices), `hogp::Client`, then `hid::report::keyboard`, `BootKeyboard`, the PS/2 `Decoder` and `terminal_bytes` (the `input` crate, now a dev-dependency). The new tests:
  - the radio starts, and a search finds both keyboards with their names;
  - **the passkey keyboard**: it shows six digits and the host asks for them. It is paired and bonded, its 63-byte Report Map is read, and the screen gets exactly `echo bt-typed-ok\n`, each key down then up. Then it goes away, the scan finds it, and it is reconnected with its bond, no pairing. The screen gets `echo bt-again-ok\n`, and the link stays. Every ACL packet the host sent was completed;
  - **the Just Works keyboard**: bonded (Just Works) and closed with Authentication Failure. It tried to type, and nothing reached the screen, in a minute of its reconnections;
  - a wrong passkey: the pairing fails, no bond, nothing typed;
  - an address nobody has: the connection times out after 30 s, and the next one works;
  - both keyboards one after the other, as the boot test runs them: two bonds, and only the passkey keyboard's lines;
  - with no HID client, the passkey keyboard types nothing; a keyboard that is not pushy types nothing on a Just Works link, even with notifications on;
  - each keyboard without a link is reported once per scan;
  - the GATT server's answers and errors byte for byte (services, characteristics three at a time, descriptors, the HID service closed to an unencrypted link);
  - encryption with a key the keyboard does not have is refused;
  - every character typed has a key.
- `cd bluetooth && cargo clippy --release --features sim --all-targets`: nothing in sim.rs or its tests.
- `cd servicefile && cargo test --release`: 52 and 4 pass (the new fact, btsim.service, usbbt's `unless btsim`, btd's `when usb btsim`).
- `cd user && cargo check --release --bin btsim --bin btd --bin init` and `cargo clippy --release --bin btsim`: clean. Linking needs crypto-c's `libtaaj_audited.a`, which this tree has not built: the tester's `make` builds it.
- **bt-sim-test.sh against a stub qemu-boot.sh** (and a stub mkiso). The stub writes what a passing boot logs and checks that the CD's menu.cfg says `btsim`. The test passes. With one change at a time it fails, each with its own reason:
  - a second passkey line: `the keyboard was paired again when it came back`;
  - no reconnection line: `btd did not reconnect the bonded keyboard when it advertised`;
  - the Just Works line run: `what the Just Works keyboard typed reached the shell`.
- qemu-boot.sh's `digits:` (its awk, on a log with CRs): it takes the digits after the text that comes after the mark (`004217`), not an earlier line's. typed_line.py gives the boot test's seven lines: the passkey's line has no text, and every other line has its own.

Not tested here: the boot itself (the tester's).

## Testing note

- **Automated:**
  - `cd bluetooth && cargo test --release`: 151 pass, 1 ignored.
  - `cd servicefile && cargo test --release`: passes.
  - `make bt-sim64-test`: one x86_64 boot. It must end with `bt-sim64-test passed`. It boots a CD whose menu.cfg has one entry with the command line `btsim` (a 1 s menu), with the test disk, and types:
    1. waits for `[btd] radio 0: Bluetooth radio 00:54:61:61:4A:B0`, then `cd bin`, then `bt radios`;
    2. `bt pair C2:54:61:61:4A:01 random`. When btsim logs `[btsim] passkey NNNNNN`, qemu-boot.sh's `digits:` types those six digits and Enter at bt's prompt;
    3. waits for the shell's `[shell] ran "echo bt-typed-ok"`, typed by the simulated keyboard through btd;
    4. waits for `a bonded device is back` (the keyboard went away), then for `[shell] ran "echo bt-again-ok"`;
    5. `bt pair C2:54:61:61:4A:02 random`, then waits for `a keyboard must be paired with a passkey`;
    6. `bt bonds`, then `bt forget C2:54:61:61:4A:02 random`.

    Then it checks the log for:
    - btsim's start line, and no usbbt line;
    - btd's radio line (HCI 9, maker 0xffff, LE), and `bt radios` showing the radio driven;
    - the passkey line and bt's prompt;
    - `paired with C2:54:61:61:4A:01 random (passkey entry: ...); bonded` from btd and from bt;
    - `a keyboard (63 bytes of Report Map), typing`, and notifications on;
    - `bt-typed-ok` printed;
    - the keyboard gone, `a bonded device is back, at C2:54:61:61:4A:01 random: reconnecting`, `... connected, encrypted with its bond (protected ...)`;
    - exactly one passkey line;
    - `bt-again-ok` printed;
    - the Just Works keyboard paired (Just Works), closed by btd, having tried to type, and `justworks` nowhere in the log;
    - both bonds listed, and `forgotten`.

    Its last line counts how often the Just Works keyboard was reconnected (Bugs 2). Expect a large number, and nothing typed.
- **By hand**: nothing more. Without the `btsim` word a boot is as before: no `[btsim]` line, and btd starts only where there is USB.
