# bt-le-1 (M7, K219): btd connects to the LE device the user names, pairs with it, and keeps the bond

*Journal entry · TheJat-WSL, 2026-12-23. On bt-smp-1 (a9aa3d294). TheTaaJ: bluetooth (le.rs, l2cap.rs, policy.rs, lib.rs), btd, bt, init, idl/bluetooth_admin.idl, btd.service, shell.service, bt.manifest, servicefile's tests, fuzz (bt_le). No kernel change. K219's second step toward M7's test, "Pair a Bluetooth keyboard". It uses bt-smp-1's security manager.*

## Why

bt-smp-1 gave the pairing protocol, but nothing used it. btd could not connect to an LE device, start encryption, or route the security manager's channel to itself. l2cap.rs refused every pairing, and no request let a user ask to pair. This branch adds all of that. The keyboard's keys (ATT, HOGP) are bt-hogp-1, and keeping bonds across boots is bt-bond-1.

## What changed

**bluetooth/src/le.rs, `Central`:** the LE links this host makes. Like l2cap and smp, it does no I/O: HCI commands and PDUs come out through a callback.

- **`connect`:** sends LE Create Connection to the one device asked for. Only one connection is made at a time, and none to a device that already has a link. One not made within 30 s is cancelled.
  - Parameters: scan every 60 ms for 30 ms; a connection interval of 30 to 50 ms; no latency; a 5 s supervision timeout.
- **`accepts`:** a link is kept only if this host is its central and the device is the one asked for, with the same address type. Every other LE link is closed.
- **`start`:**
  - with a bond for the device, it sends LE Enable Encryption with the bond's key (Rand and EDIV zero, as Secure Connections keys have none) and runs no pairing;
  - otherwise it opens the security manager's channel to the host and starts `smp::Pairing` as initiator, with `host_config()`: KeyboardDisplay, MITM and bonding asked for, the device's identity asked for, none of ours given.
- **What pairing needs from the user** comes out as `Do::Show`, `Do::Ask` and `Do::Compare`, answered with `passkey` and `confirm`. The pairing's own `Encrypt` becomes LE Enable Encryption.
- **The security a link gets** comes out as `Do::Security`. It is `Authenticated` only after a pairing or bond that protected against a man in the middle, and `Encrypted` after Just Works. The pairing channel is closed again after the pairing.
- **Bonds** are matched by the address connected to, by the identity address, or, for a resolvable private address, by the identity key the device gave (`smp::resolves`). A public address is never tested against an IRK.
  - A new pairing replaces the device's earlier bond. When all eight places are full, the oldest bond gives way.
  - A pairing in which either side did not ask to bond keeps none.
- **A device whose encryption with its bond fails** (it lost its key, or another device uses its address) is disconnected (authentication failure), and **its bond is kept**. Only the user forgets a bond (`forget`). Otherwise a device could make this host drop a bond, and pair again, just by claiming it had lost its key.
- **Failures** come out as `Do::Failed` with a `Why`: busy, not connected (the controller's status), timed out, cancelled, pairing failed (its reason, and who said so), encryption failed, link lost. The link is closed, its security set to none, and its channel taken back.

**l2cap.rs:**

- `allow_pairing(handle, on)`: the security manager's PDUs on that LE link go to the host as the new `Out::Fixed`; otherwise they are refused as before ("pairing not supported", counted). A link that goes down and comes back up starts refused.
- `att_client(handle, on)`: the attribute protocol's PDUs meant for a client go to the host as `Out::Fixed`. These are the answers (odd opcodes), notifications and indications; the host's client confirms indications itself. Requests from the device are still answered here, because this host serves no attributes.
- `send_fixed(handle, cid, payload)`: sends one PDU of the host's own, only on those channels and only while they are allowed. A PDU must be 1 to `FIXED_MAX` (247) bytes.

**policy.rs:** `Act::LinkUp` now carries the address type and the role, so a link where this host is the peripheral is told apart. The other changes:
- `Act::ConnectFailed { status }`: an LE connection that did not come up.
- Encryption Key Refresh Complete is read as encryption on or off, and is added to the event mask.

**lib.rs:** the opcodes LE Create Connection, LE Create Connection Cancel and LE Enable Encryption; and `Address::parse`, which reads an address as `Display` writes it.

**idl/bluetooth_admin.idl, served on "bluetooth.admin":**
- `Pair` is answered as it goes: SHOW (six digits to type on the device), ASK (type the six digits the device shows), COMPARE (six digits to compare), then OK or FAILED.
- The other requests: `Passkey`, `Confirm`, `Cancel`, `Bonds`, `Forget`.
- A separate name from "bluetooth", so that a program that only searches for devices cannot pair. servicefile's test checks that only `bt` is given it, under that name.
- The shell can give it (shell.service), init makes its channel pair, and btd takes it as startup handle 3.

**btd:**
- Runs a `Central` per radio; the bonds outlive the radio's drive, so they survive btd driving the radio again.
- Gives L2CAP's `Out::Fixed` SMP PDUs to the central; ATT PDUs are dropped until bt-hogp-1.
- Answers the admin requests.
- **The passkey is never written to the log**, only to the Pair request's answer channel.
- Random bytes come from the kernel. If there are none, btd stops (init starts it again) rather than pair with guessable keys.

**bt:** `bt pair ADDRESS [random]` shows "Type 123456 on the device, then Enter on it.", or asks for the digits the device shows, or asks "Does the device show 123456? [y/n]". It ends with the method and whether it protects against a man in the middle. Also new: `bt bonds`, `bt forget ADDRESS [random]`, `bt cancel`.

**fuzz/src/bin/bt_le.rs:** feeds `Central` arbitrary orders of the user's requests, links up and down (either role, four devices, two of them random), encryption on and off, SMP PDUs, passkeys, comparisons, cancels, time, forgets and added bonds. It checks:
- an SMP PDU goes out only on a link whose pairing channel is the host's, and only while it is;
- the security given just before `Paired` or `Secured` is `Authenticated` exactly when that pairing or bond is, and never none;
- every command is one the central makes, with the right length;
- at most eight bonds are kept.

## Bugs

1. **An LE link nobody asked for was taken** (from bt-4; found while writing `accepts`).
   - Evidence: `policy::on_event` turned every LE Connection Complete with status 0 into `LinkUp`, and btd gave the link to L2CAP. The role and address type were not read.
   - Cause: until now no LE connection was ever made by this host, so every LE link was one it had not asked for. Nothing closed it, contrary to policy.rs's own rule "no connection taken that was not asked for".
   - Fix: `LinkUp` says the role and address type; btd closes an LE link that `Central::accepts` refuses (`TERMINATED`).
   - Proof: `links_not_asked_for_are_not_taken`: refused when this host is the peripheral, for another device, for the same bytes as a public address, and when nothing was asked. Mutants "accept peripheral" and "accept any peer" both fail it.
2. **The shell could not give "bluetooth.admin"** (found by servicefile's `the_manifests_the_shell_is_built_with_are_right` before the push).
   - Evidence: `bt.manifest: the shell cannot give bluetooth.admin`.
   - Fix: added to shell.service's uses, with the test's new rule that only `bt` gets it.
3. **Two of the central's checks had no test** (found by the mutants).
   - The cases: a public address tested against an identity key, and a pairing without bonding kept as a bond. Both mutants passed every test at first.
   - Added: `a_public_address_is_never_taken_for_a_private_one` and `a_pairing_without_a_bond_asked_keeps_none`. Each now fails its mutant.

**How the tests were checked:** 16 mutants of le.rs, each run against `cargo test --release le::`, and all 16 now fail a test. The list:
- accept a peripheral-role link; accept any peer;
- no private-address resolving; resolving without the random check;
- Just Works as authenticated; a bond as authenticated always;
- a failed encryption kept; the pairing channel left open;
- no disconnect on failure; a bond forgotten on a failed encryption;
- no connection timeout; cancelled twice;
- a bond kept without bonding; the cancel's reason lost;
- EDIV not zero; a device's bond not replaced.

An unchanged copy, run the same way as a control, passed.

## Tests

- **bluetooth/src/le_tests.rs, 18 tests.** A host and a keyboard, the keyboard's side an `smp::Pairing` responder, and between them a controller made in the test. It makes the connection asked for, and says the link is encrypted only if the keyboard has the same key. The tests:
  - a keyboard paired by the passkey shown, and bonded with its identity;
  - reconnected with its bond and not paired again;
  - reconnected on a private address, known by its identity key, while another key's private address pairs as a new device;
  - a keyboard that lost its key: closed, bond kept, paired again only after `forget`;
  - a wrong passkey; numeric comparison answered no and yes; Just Works encrypted but not authenticated, also with its bond;
  - one connection at a time and one link per device; the connection timeout (cancelled once); the user's cancel, and the controller's own failure status;
  - links not asked for; a link lost while pairing; a pairing never answered (30 s);
  - encryption lost on a secure link;
  - bonds kept one per device, the oldest giving way, found by identity; no bond without bonding asked; a public address never taken for a private one;
  - keys not in `Debug`.
- **bluetooth/src/tests.rs:**
  - `pairing_and_an_attribute_client_take_their_channels_when_allowed`: SMP and ATT routed only when allowed, and only on LE links; `send_fixed`'s limits; refused again after being turned off, and after the link goes down and comes back.
  - `addresses_are_read_as_written`.
  - The policy test, extended with the role, the address type, failed connections and key refresh.
- `cd bluetooth && cargo test --release`: 96 pass.
- `cd servicefile && cargo test --release`: 52 and 4 pass.
- `make idl-check` passes.
- `cd user && cargo check --release --bin btd --bin bt --bin init`, on x86-64 and on aarch64-unknown-none: no warning.
- Fuzzing, with no crash:
  - `tools/fuzz.sh run 300 bt_le`: coverage 522, 970 inputs kept;
  - `bt_l2cap` 60 s, `bt_smp` 60 s and `bt_link` 30 s again, because L2CAP and policy changed.
- `python3 tools/ready-check.py` passes.
- **Not booted here.** Two other lanes were building on this machine, and no boot runs during builds. The boot checks are below, for the tester.

## Testing note

Start: `make run64`. No Bluetooth radio is needed for the first three rows.

| Type | You should see |
|---|---|
| `bt bonds` | `no bonds` |
| `bt pair 01:02:03:04:05:06` | `bt: no Bluetooth radio is plugged in` |
| `bt pair 01:02:03:04:05` | `bt: an address is six pairs of hex digits, as bt list writes it` |
| With a USB Bluetooth radio passed through and an LE keyboard pairing: `bt scan`, then `bt pair ADDRESS random` (as `bt list` writes it) | `Type NNNNNN on the device, then Enter on it.`; after typing it on the keyboard: `paired with ADDRESS random (passkey entry: protected against a man in the middle); bonded`. The log has `[btd] link 0x..: paired with ...` and never the digits |
| Then `bt bonds` | the keyboard's address, its identity address, `protected against a man in the middle` |

The keyboard's keys reaching the system is bt-hogp-1; until then a paired keyboard is connected and encrypted, but types nothing.

Automated: `cd bluetooth && cargo test --release`, `cd servicefile && cargo test --release`, `tools/fuzz.sh run 120 bt_le`, and `make boot64-test` (btd's start with the new startup handle).
