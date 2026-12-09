# Wi-Fi above the card: frames, WPA2's handshake and CCMP (wifi-1)

*Journal entry #NNN · wifi-1, written on TheJat-WSL, 2026-12-09, as the `network` lane's half of K218 ("WPA2/WPA3 with `crypto`'s libraries; the frames handed to the `network` lane's service as from any card"). Stacked on lanes-1. The driver half, Intel's cards and their firmware, is MaK-WSL's, in the `devices` lane.*

## Why

A Wi-Fi card's driver gives the system 802.11 frames, not Ethernet frames. Before anything travels, the station has to join a network: read beacons, authenticate, associate, then run the 4-way handshake that proves both sides know the passphrase and gives them keys. After that, every data frame is encrypted with CCMP. None of this needs the card. It is all bytes in and bytes out, so it can be written and tested on the host now, while the driver is written in parallel. When the driver arrives, the network service gets Ethernet frames from it, as from `e1000` or `virtio`.

## What it is

- **`wifi`, a new `no_std` crate** (forbids unsafe code; uses `alloc` only for the frames it builds). Every read is bounds-checked: a short or strange frame is an `Error`, never a panic.
  - **`frame`**: the MAC header.
    - Frame Control, duration, three addresses, sequence control.
    - Address 4 when both To DS and From DS are set; QoS Control in QoS data frames; HT Control (+HTC) when Order is set in a QoS data or management frame.
    - Read and written back. Control frames are refused: they are the card's.
    - Management bodies read: beacon and probe response (timestamp, interval, capability, elements), authentication, association response (status, AID), and a deauthentication's reason code.
    - Built: a probe request, open-system authentication, an association request carrying the chosen RSN element.
  - **`element`**: information elements.
    - The walk checks once that every element lies whole in the frame.
    - SSID (at most 32 bytes), rates, channel.
    - The RSN element, read and written: version, group cipher, pairwise ciphers, AKMs, capabilities, PMKIDs, group management cipher. Every part after the group cipher is optional; what is there must be whole.
    - `Rsn::choose`: what a station picks from a network's element. CCMP as its pairwise cipher, and the strongest AKM both sides have (SAE, then PSK-SHA256, then PSK). A network with only TKIP is not joined. Management frame protection is asked for with SAE, or when the network requires it.
  - **`llc`**: data frames to Ethernet frames and back (RFC 1042 and 802.1H).
    - Destination and source are taken by To DS and From DS (all four cases).
    - The LLC/SNAP header gives the EtherType. IPX and AARP travel in 802.1H's bridge tunnel (OUI 00-00-F8), so they come back with their type.
    - A body with no SNAP header becomes an 802.3 frame (a length instead of a type).
    - Null frames and A-MSDUs are refused (Unsupported).
    - A frame the station sends must come from the station: it does not bridge.
  - **`eapol`**: EAPOL-Key frames, read and written.
    - RSN key descriptors only.
    - The Key Information bits, the replay counter, the nonce, the RSC, the MIC and the key data.
    - Padding after the EAPOL length is ignored.
    - The key data's KDEs: GTK, IGTK, and the elements it holds (the RSN element); padding (0xDD, then zeros) ends it.
  - **`keys`**: WPA2's keys.
    - The PSK: PBKDF2-HMAC-SHA1(passphrase, SSID, 2^12 rounds, 32 bytes). The passphrase must be 8-63 printable ASCII characters and the SSID 1-32 bytes.
    - 802.11's PRF (HMAC-SHA1) and its KDF (HMAC-SHA256).
    - The PTK (KCK, KEK, TK) for three AKMs:
      - PSK: the PRF, and HMAC-SHA1 for the MIC.
      - PSK-SHA256 and SAE: the KDF, and AES-CMAC for the MIC.
    - The MIC is checked in constant time.
  - **`handshake`**: the station's side (supplicant) of the 4-way handshake and the group key handshake, as a state machine. A frame goes in; out comes a reply to send, or a reply and keys to install, or an error, meaning the frame is dropped and nothing changed.
    - SNonces come from a nonce source the caller gives (the system's random source): a new one for each handshake, rekeys included, and the same one when a message 1 is sent again. The crate has no randomness of its own.
    - Message 3's RSN element is compared with the beacon's (a downgrade is `Error::Downgrade`).
    - Message 3 gives the TK and the group key with its key ID and RSC. The group handshake gives a new group key.
  - **`ccmp`**: CCMP-128.
    - The CCMP header, the nonce (TID, address 2, PN) and the associated data, with the header's changeable bits masked as 12.5.3.3.3 says.
    - `Sender` numbers frames from 1. It refuses to wrap the 48-bit PN: the key must be replaced first.
    - `Receiver` keeps 17 replay counters, one per TID and one for frames without QoS. A frame that fails its MIC does not move the counter. `with_start` begins a group key at the RSC the handshake gave.
- **`crypto`: the primitives WPA2 needs**, as modules of their own, each with its standard's vectors:
  - **`sha1`**. Its docs say it is broken for signatures and here for WPA2's PRF and PSK only. It shares SHA-2's block buffering, now `pub(crate)` in `sha2.rs`.
  - **`Aes::decrypt`**: the inverse cipher, for key unwrap. Like encryption, it uses no tables: the inverse S-box is the affine map undone, then x^254.
  - **`cmac`** (RFC 4493), with a constant-time `verify`.
  - **`pbkdf2`** (RFC 8018), for any `Hash`. It refuses zero rounds or an empty output, and wipes its buffers.
  - **`keywrap`** (RFC 3394). Unwrap compares the IV in constant time, and wipes its output on failure.
  - **`ccm`** (RFC 3610): nonces of 7-13 bytes, tags of 4-16. `open` decrypts in place, and puts the ciphertext back if the tag is wrong.
- **Hooks.**
  - `make kernel64-test` runs `cd wifi && cargo test`.
  - `wifi` is in `tools/coverage.py`, with a floor of 97 in `tools/coverage-floor`.
  - `Aes::decrypt` is in `crypto/tools/branches.py`'s list, with its six branches recorded in `branches.txt` after reading them.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where | A crate of its own, `wifi`, next to `net`; the primitives in `crypto` | Inside `net`: `net` is Ethernet, IP and above, and would grow a second link layer. Inside the driver: then a second card's driver would have to write it again |
| What the network service sees | Ethernet frames, made by `llc` | An 802.11 link type in `net`: every layer above it would have to know two link types, for no gain to a station |
| Randomness | A nonce source given by the caller, called once per handshake | A random source in the crate: it would be a second one, and could not be tested. One SNonce given once: every rekey would reuse it (bug 4) |
| SHA-1 | In `crypto`, its docs saying what it is for | Its own copy in `wifi`: `crypto` is where hashes are reviewed, and where its constant-time and wiping checks apply |
| AES decryption | Computed inverse S-box, no tables | Tables: `crypto`'s AES has none, so the cache leaks nothing about the key; the decryption keeps that |
| Reinstalling keys (KRACK) | A message 3 for keys already installed is answered, not installed again; the same for a group key | Installing again: it resets CCMP's packet number, and the same keystream is used twice (Vanhoef and Piessens, 2017) |
| Message 1 | Its keys are kept as temporary keys until a message 3 with its ANonce proves them; its replay counter is not recorded | Replacing the installed keys: message 1 has no MIC, so anyone could send one and break the next group rekey. Recording its counter: a forged one with the highest counter would make every real message look old |
| Replay counters | 17 per key: one per TID, one for non-QoS | One per key: frames of different TIDs are reordered by the access point, and would be dropped as replays |
| A forged CCMP frame | Changes nothing | Moving the counter first: a forged frame with a high PN would block real ones |
| AKMs | PSK, PSK-SHA256, SAE (the keys and MIC; SAE's PMK given) | WPA's TKIP and its RC4: broken, and the standard deprecates it |

## How it was written

Bottom up: the primitives in `crypto` first, each against its RFC's vectors, then the `wifi` modules in the order a station uses them: elements and frames, LLC, EAPOL, keys, the handshake, CCMP. The handshake's tests use an access point written in the test from the standard, not from the supplicant's code, so one mistake cannot hide in both.

## Bugs

### 1. A rekey with the same group key would not have installed the new pairwise key

- **Evidence.** Self-review of the first `handshake`: it treated a message 3 as "sent again" when its GTK matched the one installed.
- **Cause.** A rekey (a new message 1, a new ANonce, so a new PTK) can carry the same GTK. Its new TK would have been answered and never installed, and the access point would then send frames under a key the station did not have.
- **Fix.** Whether keys are already installed is judged by the PTK itself (its ANonce, and its TK compared in constant time), not by the GTK. The test `a_message_3_sent_again_is_answered_and_not_installed_again` now rekeys with the same GTK and checks the new TK is installed.

### 2. A forged message 1 could break the group rekey, or make real messages look old

- **Evidence.** Self-review: message 1 has no MIC, yet it replaced the PTK in use and recorded its replay counter.
- **Cause.** Anyone in radio range can send a message 1. Replacing the PTK in use meant the access point's next group message would fail its MIC check. Recording a forged counter of `u64::MAX` would make every real message after it a "replay".
- **Fix.** Message 1 derives temporary keys only. They replace the installed keys when a message 3 with the same ANonce passes its MIC. Only frames with a good MIC record a replay counter. The test sends a forged message 1 with the highest counter, and one with another ANonce, then checks that a group rekey still works.

### 3. The group key's RSC was dropped

- **Evidence.** Self-review: the `Keys` returned by message 3 held the GTK and its ID but not the RSC that message 3 carries.
- **Cause.** Without it, a group key's receiver starts at packet number 0. Broadcast frames sent before the station joined could then be replayed to it.
- **Fix.** `GroupKey { key, id, rsc }`, from both message 3 and the group handshake. `ccmp::Receiver::with_start` begins at that RSC. The handshake test checks the RSC arrives.

### 4. Every handshake used the same SNonce (found in review)

- **Evidence.** The coordinator's review of the pushed branch: `Supplicant::new` took one SNonce, and every message 1, rekeys included, used it.
- **Cause.** 802.11 requires a fresh SNonce for each handshake. With the same SNonce, only the replay counter stopped an old message 1 (its old ANonce) from deriving the old PTK again. Installing an old TK again means CCMP's keystream is used twice.
- **Fix.** `Supplicant::new` takes a nonce source (`FnMut() -> [u8; 32]`) instead of one nonce. A message 1 whose ANonce is not the pending one's draws a new SNonce. The same message 1 sent again (message 2 lost) keeps its SNonce, so the access point's retry still matches. The SNonce is wiped on drop.
- **Proof.** The test `every_handshake_takes_a_new_snonce`:
  - message 1 again gives the same message 2;
  - a rekey gives a new SNonce and a new TK;
  - the old message 1 replayed with a forged high counter gets a fresh SNonce, so the old access point's message 3 fails its MIC.

## How I checked it

- **`cargo test` in `wifi/`: 20 tests.**
  - **The standard's examples:**
    - Annex J's three passphrase-to-PSK examples, including `ThisIsAPassword`/`ThisIsASSID`, and its two PRF examples.
    - Annex J's CCMP example: the associated data, the nonce, the CCMP header, the encrypted body and the MIC, byte for byte, sealed and opened.
    - All of these were also computed separately with Python (`hashlib`, `hmac`, `cryptography`'s AESCCM).
  - **The PTK** for PSK and for SAE's KDF, against values computed with a separate Python script. Both sides, in either order, derive the same keys.
  - **A full 4-way handshake and a group rekey** for each of PSK, PSK-SHA256 and SAE, against the test's access point:
    - message 2's and message 4's MICs check on the access point's side;
    - the TK and the GTK, with its ID and RSC, match;
    - a frame sealed with the access point's TK opens with the station's and becomes the Ethernet frame it was.
  - **A new SNonce for each handshake**, the same one for a message 1 sent again, and an old message 1 replayed after a rekey deriving no old keys (bug 4).
  - **KRACK**:
    - message 3 again is a replay;
    - message 3 again with a higher counter is answered, not installed;
    - the same group key again is answered, not installed;
    - a rekey installs a new TK.
  - **Dropped messages**:
    - message 3 before message 1, or a group message before any keys;
    - a MIC from someone without the PMK, and a changed byte anywhere in message 3;
    - a TKIP RSN element in message 3 (Downgrade), and another ANonce;
    - old counters, another descriptor version, a request bit, a missing ACK, Install in message 1, a truncated frame.
  - **Frames**:
    - every header shape (QoS, four addresses, +HTC, management) read and written back;
    - every prefix of a header refused as Truncated; another protocol version and control frames refused;
    - the elements walk, the SSID limit;
    - a real transition network's RSN element (as hostapd writes it), read, written, and chosen from;
    - every prefix of a full RSN element refused, except the prefixes that end exactly where an optional part ends;
    - LLC both ways, the bridge tunnel, 802.3, and the refusals.
  - **CCMP**:
    - every byte of a protected frame changed by one bit, one at a time: refused, except the bytes the standard leaves out of the MIC (duration, the sequence number, the CCMP header's reserved bits);
    - replays per TID; a forged frame does not move the counter;
    - a start RSC; the PN refusing to wrap.
- **`cargo test --release --features c,audited` in `crypto/`**: all pass, with 10 new tests:
  - FIPS 180's SHA-1 vectors, including a million a's;
  - RFC 2202's HMAC-SHA1;
  - FIPS 197's three AES examples, encrypted and decrypted, and a 64-round round trip;
  - RFC 4493's subkeys and four tags;
  - RFC 6070 (PBKDF2-SHA1) and RFC 7914 (PBKDF2-SHA256);
  - all six RFC 3394 wraps, every byte tampered, the wrong KEK;
  - RFC 3610's packets 1-3; a 0xff10-byte AAD and a 7-byte nonce checked against Python's AESCCM; every bad length.
- **`make crypto-ct-test`**: passes. `Aes::decrypt`'s six conditional branches on each CPU were read in the assembly: the round count against the schedule's length, the round loop at two places, the fixed count of the inverse S-box's power, and the 4×4 row and column loops. None is on the key or the data.
- **`python3 tools/coverage.py wifi`**: 98.0% of lines, 99.0% of functions (floor 97).
- **`cargo build`** of `wifi` without its tests: the `no_std` library builds.
- `tools/lanes-check.py`: every open item in one lane.
- boot64-test and aarch64-test (touched-parts: always), since `crypto` is in the booted system: see the testing note.

## Not done

- **The driver half (MaK-WSL's)**: Intel's cards, their firmware, scanning and the radio. This crate starts where the driver hands over a frame.
- **SAE's commit and confirm** (WPA3's Dragonfly exchange over elliptic curves): the AKM's keys and MIC are here, given SAE's PMK, but making that PMK is not.
- **BIP** (management frame protection): the IGTK KDE is read, but nothing checks protected management frames yet. A WPA3 network requires it.
- **A-MSDUs, fragmentation and reassembly, block acknowledgements**: refused or left to the card.
- **GCMP and CCMP-256**, the 802.11ac/ax ciphers: CCMP-128 only.
- **Being an access point** (the authenticator): only the tests' small one exists.
- **The station's join sequence as a whole** (scan, choose, authenticate, associate, handshake) and the network service's side, to be written when the driver exists.

## Testing note

- `cd wifi && cargo test` (also in `make kernel64-test`); `python3 tools/coverage.py wifi`.
- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- boot64-test and aarch64-test were run under `/tmp/taaj-test64.lock`; results are in the commit message.
- `tools/ready-check.py` will find three unnumbered journal entries on this branch (lanes-1's, spawn-1's and this one) until those two are merged and numbered.
