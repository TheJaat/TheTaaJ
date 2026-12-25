# k218-wifi-3 (M7, K218): scanning while connected, roaming within a network, beacon protection and BIP's 256-bit and GMAC ciphers, counters per connection, a failed hand join back to the network it left

*Journal entry · TheJat-WSL, 2026-12-25. K218 (M7), step 3: what k218-wifi-2's "Not done" listed that simulated access points can test. From k218-wifi-2 (TheTaaJ a665e5ffd, TheKernel 80c16b3). TheTaaJ: wifi (roam.rs and tests_roam.rs new, ap.rs, bip.rs, eapol.rs, element.rs, frame.rs, handshake.rs, lib.rs, rejoin.rs, sim.rs, station.rs, tests_sim.rs, tests_station.rs), crypto (cmac.rs: a test), idl/wlan.idl (words only; version 3 unchanged) and what `make idl` writes from it, user (bin/wlan.rs, bin/wifi.rs), docs/items/era-15.md and docs/lanes.md (K218's row). TheTaaJ commits 99e8d2017, c8210bf85, 93f9fc302 and this entry's. TheKernel `k218-wifi-3`: kernel64/scripts/wifi-test.sh (3f3d402, 852f5d0, 7661688).*

## What was there (step 0)

- **Merged**: wifi-1, wifi-2, wifi-card-1, k218-sim-1 (entries 506, 507, 613, 1242). **Not merged**: k218-wifi-1 and k218-wifi-2 (this branch's base). No branch has background scanning, roaming, a PMKSA cache or the BIGTK: nothing is redone.
- **keyring.wifi** stays keyd's startup handle 9, with k218-wifi-2's no-rights stand-in at 8; nothing here touches keyd, keyring or a manifest.
- **Crypto: nothing new written.** BIP-CMAC-256 is `crypto::cmac` with a 32-byte AES key (it took one already; now tested with NIST SP 800-38B's four AES-256 examples, `cmac::tests::sp_800_38bs_aes_256_examples`). BIP-GMAC-128/256 is `crypto`'s AES-GCM over an empty plaintext (GCM is tested with Wycheproof's cases there); the test `bip::the_256_bit_and_gmac_ciphers` also checks it against NIST's gcmEncryptExtIV256 vector (PTlen 0, AADlen 128, count 0: tag 3e5d486aa2e30b22e040b85723a06e76).
- **The BIP vectors.** As in k218-wifi-2 (802.11-2020 Annex J not fetchable from here), the frame-level MICs were computed independently by Python's `cryptography` (OpenSSL's CMAC and GCM) from a script in the session's scratch space - the AAD (frame control with Retry, Power Management and More Data masked, the three addresses), the GMAC nonce (A2, then the IPN high byte first) and, for a beacon, the Timestamp field zeroed: the broadcast deauthentication of k218-wifi-2 (key ID 4, IPN 4) under CMAC-256 de8a5196e037b3340ae1f9fe52d1922a, GMAC-128 d80d9a61f88866de39366d8eeabd7f9d, GMAC-256 4faefe255ef5a6caf58126b588b86700; a beacon under a BIGTK (8d3c1a9e6f0b42d7a5c8e1f20394b6d7, key ID 6, IPN 9) c1b2576ee57e2a92, the same whatever its Timestamp.
- **Enterprise (part 4)**: `tls/` is a TLS 1.3 client and server, but its client never sends a certificate ("asked for, it sends none") and it has no exporter (RFC 5705/8446 7.5), from which EAP-TLS takes its MSK. k261-tls-1 (curl's backend) is unmerged and not depended on. So Enterprise is designed below (Not done), not built.
- **Fuzzing**: the wifi crate has no fuzz targets, and fuzz/ has none for it.

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Scanning while connected | `Station::scan` when connected starts a background scan: the access point told the station dozes (a Null data frame with Power Management, so it keeps the station's frames), 50 ms on each other channel, home 100 ms between them (Power Management cleared: the access point delivers what it kept); frames from the network for the access point held meanwhile (32 at most, then dropped and counted); the time away not counted as beacon loss | Leaving the channel without telling the access point: its frames to us are lost meanwhile. One scan of every channel in one go: 13 x 50 ms with the link silent, longer than a TCP retransmission |
| When to roam | `wifi::roam::Roamer`, driven from wlan's loop: the signal of the access point's own beacons averaged (1/4 each), below -70 dBm a scan of its own at most every 10 s; a candidate is an access point of the same SSID, the same RSN element bytes and privacy, 8 dB stronger than the averaged signal | Roaming to any stronger access point: a hysteresis-less station flaps between two of equal strength. Roaming to an access point offering other security: a downgrade path (a forged "same network" with weaker RSN) |
| How to roam | A Disassociation (reason 8, leaving) to the old access point, sealed under 802.11w; a Reassociation Request (subtype 2, the current access point's address) to the new one; WPA2-PSK's PMK kept (the 4-way handshake makes new keys); SAE made again with the kept password, or skipped by the PMKSA cache: open system authentication and the PMKID in the RSN element; status 53 (invalid PMKID) falls back to SAE. 4 PMKSAs kept by the station, 8 by the access point, wiped on drop | Fast Transition (802.11r): the access point and the station both need the FT key hierarchy (PMK-R0/R1) and the mobility domain; a separate item. A roam with a fresh join: what the station had (DHCP, TCP) would be lost on each |
| A roam that fails | A link lost: the rejoin round joins the network again as after any lost link | A separate retry path: one recovery is enough |
| Beacon protection | Both sides say Beacon Protection Enabled (Extended Capabilities, element 127, bit 84); the BIGTK KDE (type 14, key IDs 6 and 7) in message 3 and in group messages with the IGTK, required once agreed, never installed twice (KRACK's rule); the station believes its access point's beacons only under the BIGTK: one that does not check (forged, unprotected, replayed) is counted (`beacons_forged`) and ignored - it neither keeps the link alive nor changes what the station knows of the network. Probe responses (never protected) count for nothing then | Checking beacons only when the access point's RSN says MFPR: beacon protection is its own capability. Believing an unprotected beacon for the link's liveness: a forger nearby could keep a dead link alive |
| BIP's ciphers | `bip::Cipher`: BIP-CMAC-128 (MIC 8 bytes), BIP-CMAC-256, BIP-GMAC-128, BIP-GMAC-256 (MIC 16, MME 24 bytes). `Rsn::choose` takes any of the four the access point names, and the station names it back; each key must be its cipher's length. The sim's access point can be given any (`with_management_cipher`) | Only BIP-CMAC-128: WPA3-Enterprise's 192-bit mode and some WPA3-Personal access points use GMAC-256 |
| Counters per connection | `Station::counters` is the present connection's (from its join; a roam is the same connection), `Station::totals` the station's. `wifi status` shows the connection's, then a `since wlan started` line. Protected management frames from the access point while the station has no keys (its SA Query to the association before a lost link) are counted `unreadable`, not forged, and said so | One set per run of wlan (k218-wifi-2): a later connection showed an earlier one's forged frames |
| A hand join that fails | `rejoin::hand_join` remembers the network the hand join left (connected, or being joined again); `hand_join_failed` - the join failed, or was refused before it started - sends the round back to it, once. Said: `[wlan] the join asked failed: NAME, the network left, will be joined again` | Leaving the machine offline after a mistyped passphrase. (k218-wifi-2's note said it already came back; it did not: wlan's `start_join` called `rejoin.left()`, which forgot the network) |
| Testing it in a boot | A second access point of TheTaaJ-sim3 (02:54:61:61:4a:a4, channel 3) on the same simulated LAN, out of range until `wifi sim signal NAME|ADDRESS DBM|off`; `wifi sim forge-beacon NAME` | A kernel word per case |

## Bugs

1. **A WPA3 access point (sim) refused open system authentication.**
   - Evidence: writing the PMKSA cache: a station with a PMKSA must authenticate open system and present the PMKID; the sim answered status 13 (algorithm not supported).
   - Cause: k218-sim-1's access point took only SAE on WPA3.
   - Fix: part 1: open system is taken on any network; association then requires the PMKID of a cached PMKSA for an SAE AKM (53 otherwise).
   - Proof: `tests_station::the_access_point_takes_a_pmksa_it_has_and_only_that`; mutant 16.
2. **A failed hand join did not come back to the network it left** (k218-wifi-2's Not done said it did).
   - Evidence: reading wlan.rs: `start_join` called `rejoin.left()` before joining, which drops the network; the drive's lost-link test needs a connection it no longer saw.
   - Cause: a hand join was treated as leaving.
   - Fix: part 3 (`hand_join`, `hand_join_failed`).
   - Proof: `rejoin::tests::a_join_asked_by_hand_that_fails_goes_back_to_the_network_left`, `tests_sim::a_join_asked_by_hand_that_fails_comes_back_to_the_network_left`; boot 3 says it twice; mutants 31-33.
3. **The access point's SA Queries under the old keys were counted as forged** (k218-wifi-2's Not done: boot 2 showed three, said "unprotected, replayed or forged").
   - Evidence: that boot's log; `tests_sim::a_station_back_after_a_lost_link_waits_for_the_access_points_sa_query` counted them in `forged`.
   - Cause: a protected frame without keys to open it went to the forged count.
   - Fix: part 3 (`unreadable`).
   - Proof: that test now asserts `unreadable >= 1` and `forged == 0`; boot 3 says `1 protected management frame from the access point could not be read: no keys with it yet` (three times); mutant 30.
4. **The boot test's check of the background scan never matched** (boot 1).
   - Evidence: boot 1 passed every step, then "FAIL: the scan while connected did not list the second access point".
   - Cause: the check was `grep -ac` (basic regular expressions) with a `+`, which is then a literal.
   - Fix: `grep -acE` (kernel commit 852f5d0).
   - Proof: the same log through the script's checks offline (a scratch harness) passed; boots 2 and 3 passed.

## Tests

Host:
- `cd wifi && cargo test --release`: 112 passed, 19 of them new. New: reassociation and Null frames written and read; the roam policy (the strongest of the same network, by the margin, only while weak); a scan while connected keeps the connection and its frames (held, the access point keeping them while the station dozes); a weak then stronger access point roamed to with the PSK (PMK kept, the old one told); an access point offering other security never roamed to; SAE roams with a new exchange and back with the PMKSA cached; a PMKSA the access point forgot falls back to SAE (53); a roam that fails is a link lost and the round joins again; the time away scanning not counted as beacon loss; the access point takes a PMKSA it has and only that; BIP's 256-bit and GMAC ciphers (vectors above); a beacon under the BIGTK; the BIGTK KDE written and read; the BIGTK with the IGTK when beacon protection is agreed (CMAC-128 and GMAC-256), required then, never installed twice; forged, unprotected and replayed beacons counted and ignored (a probe response in the access point's name too); an access point without beacon protection not checked; each BIP cipher end to end (a protected broadcast deauthentication obeyed, beacons checked); counters per connection and the totals; a failed hand join back to the network left (the round, and wlan's way of driving it in the simulator).
- `cd crypto && cargo test --release cmac`: SP 800-38B's AES-256 examples pass.
- `make idl` then `make idl-check`: passed (wlan.idl's words; layouts and version unchanged).
- `python3 tools/coverage.py wifi`: 97.0% of lines, 98.7% of functions (floor 97); at first 96.9% - three failure descriptions and `bip::Receiver::id` were then tested.
- `cargo clippy --release --all-targets` in wifi: the 8-argument `Joined::new` given an allow; the other warnings are older (k218-wifi-1, -2).

Mutants: 34, by a script in the session's scratch space (each applied alone in a copy of the crate, `cargo test --release`, restored). All 34 caught; 1, 7, 15 (part 1) and 22 (part 2) survived at first, and the tests named for them were written then:

| # | Mutant | Caught by |
|---|---|---|
| 1 | The time away scanning counted as the access point unheard | `tests_roam::the_time_away_scanning_is_not_counted_as_the_access_point_unheard` |
| 2 | No Null frame with Power Management before leaving the channel | `tests_roam::a_scan_while_connected_keeps_the_connection_and_its_frames` |
| 3 | Frames to send not held while away | the same |
| 4 | A background scan counts as settled | the same |
| 5 | No hysteresis | `roam::tests::the_strongest_of_the_same_network_by_the_margin_and_only_while_weak` |
| 6 | An access point with another RSN element roamed to | the same |
| 7 | Roams while heard well | `roam::tests::...`, `tests_roam::weak_then_a_stronger_access_point_of_the_network_is_roamed_to_with_the_psk` |
| 8 | Scans not spaced 10 s | `tests_roam::an_access_point_offering_other_security_is_never_roamed_to` |
| 9 | The PMKSA cache never used | `tests_roam::sae_roams_with_a_new_exchange_and_back_with_the_pmksa_cached`, `tests_roam::a_pmksa_the_access_point_forgot_falls_back_to_sae` |
| 10 | Status 53 ends the roam instead of SAE | `tests_roam::a_pmksa_the_access_point_forgot_falls_back_to_sae` |
| 11 | The access point keeps nothing for a dozing station | `tests_roam::a_scan_while_connected_keeps_the_connection_and_its_frames` |
| 12 | The rejoin round ignores a roam in progress | `tests_roam::a_roam_that_fails_is_a_link_lost_and_the_round_joins_again` |
| 13 | The old access point not told | `tests_roam::weak_then_...`, `tests_roam::sae_roams_...` |
| 14 | The signal not averaged | `tests_roam::weak_then_...` and 3 more |
| 15 | A roam to the access point already joined | `tests_roam::weak_then_...` |
| 16 | The access point takes an SAE AKM without its PMKID | `tests_station::the_access_point_takes_a_pmksa_it_has_and_only_that` |
| 17 | A beacon's Timestamp not masked | `bip::tests::a_beacon_under_the_bigtk` |
| 18 | GMAC's nonce with the IPN low byte first | `bip::tests::the_256_bit_and_gmac_ciphers` |
| 19 | CMAC-256's MIC cut to 8 bytes | the same |
| 20 | A beacon that does not check believed | `tests_roam::forged_unprotected_and_replayed_beacons_are_counted_and_ignored`, `tests_roam::each_bip_cipher_protects_deauthentications_and_beacons` |
| 21 | A frame with no MME taken | `bip::tests::forged_changed_replayed_and_unprotected_frames_are_refused` and 3 more |
| 22 | A probe response keeps the link alive under beacon protection | `tests_roam::forged_unprotected_and_replayed_beacons_are_counted_and_ignored` |
| 23 | The BIGTK not required when beacon protection is agreed | `ap::tests::the_bigtk_goes_with_the_igtk_when_beacon_protection_is_agreed` |
| 24 | A BIGTK in use installed again (KRACK) | the same |
| 25 | Beacon protection never asked for | `tests_roam::forged_unprotected_and_replayed_beacons_are_counted_and_ignored` and 13 more |
| 26 | Only BIP-CMAC-128 taken | `element::tests::the_rsn_element_as_access_points_send_it`, `tests_roam::each_bip_cipher_protects_deauthentications_and_beacons` |
| 27 | A key of the wrong length for the cipher taken | `ap::tests::the_bigtk_goes_with_the_igtk_when_beacon_protection_is_agreed` |
| 28 | The access point does not say it protects its beacons | `tests_roam::each_bip_cipher_...`, `tests_roam::forged_unprotected_...` |
| 29 | A join does not start the connection's counters | `tests_sim::the_counters_are_the_connections_and_the_totals_the_stations` |
| 30 | Frames no keys could open counted as forged | `tests_sim::a_station_back_after_a_lost_link_waits_for_the_access_points_sa_query` |
| 31 | A failed hand join goes back nowhere | `rejoin::tests::a_join_asked_by_hand_that_fails_goes_back_to_the_network_left`, `tests_sim::a_join_asked_by_hand_that_fails_comes_back_to_the_network_left` |
| 32 | Leaving keeps the network left | `rejoin::tests::a_join_asked_by_hand_...` |
| 33 | A connection made keeps the network left | the same |
| 34 | The connection's counters not taken from the totals | `tests_sim::the_counters_are_the_connections_and_the_totals_the_stations` |

Boots (one at a time, one boot slot):
- `make wifi64-test`, boot 1 (part 1): every step passed - `wifi sim signal` brought the second access point of TheTaaJ-sim3 in; no roam while the first was heard well; once it weakened, wlan scanned by itself and `[wlan] roamed to TheTaaJ-sim3 (02:54:61:61:4a:a4) on channel 3, WPA3-Personal: SAE made with it; the link kept`; pings through it; back with `its PMK cached (PMKSA): no new SAE exchange`; `roamed 2 times within the network` - then the script failed on its own check (bug 4).
- `make wifi64-test`, boot 2 (part 2): passed, now with `wifi sim forge-beacon TheTaaJ-sim3`: `[wlan] 1 beacon in the access point's name ignored: it did not check under the BIGTK (beacon protection)`, `beacons protected (BIGTK): ...` and `beacons: 1 forged or replayed dropped` in `wifi status`, and no real beacon ever taken for a forged one.
- `make wifi64-test`, boot 3 (part 3): passed - "... scanned while connected and roamed between two access points of one network (SAE, then the PMKSA cached), the link kept; a forged beacon ignored under beacon protection; counters per connection; a failed hand join back to the network left; a hung wlan replaced by init's watchdog; no passphrase in any log or in the clear on the disk". The first WPA3 connection's forged deauthentication shown once (`management frames: 1 forged or replayed dropped, 1 SA queries`), later connections `0`, the totals line keeping it.
- `make bt-sim64-test`: passed (Bluetooth's simulated keyboards, keyring.bluetooth's bonds; nothing of it changed here).
- `make quickboot64-test`: passed (the shell in 2.321 s).
- Boot 3 ran on the tree of commit 93f9fc302 (TheKernel 7661688); bt-sim64-test and quickboot64-test on it with the tests of the coverage step (`tests_station`'s three descriptions, `bip::Receiver::id`) and `Joined::new`'s clippy allow, committed with this entry; what follows is the journal and the K218 row.

## Not done

- **Enterprise networks (802.1X/EAP)** - designed, not built: `tls` would need (a) a client certificate and its signature (CertificateVerify) when asked, the key kept by the keyring and used through it, never handed to wlan; (b) the exporter (RFC 8446 7.5), from which EAP-TLS for TLS 1.3 (RFC 9190) takes its MSK and EMSK (`EXPORTER_EAP_TLS_Key_Material`, 128 bytes); (c) a way to run over records it is handed rather than a socket (EAP carries TLS records in fragments of at most ~1400 bytes, with the L and M flags). The wifi side: `wifi::eap`, an EAP peer (Identity, the method's exchange with fragmentation and acknowledgement, Success/Failure) inside EAPOL (types 0 packet, 1 Start); AKM 1 (802.1X) and 5 (802.1X SHA-256); the PMK the MSK's first 32 bytes, then the same 4-way handshake; the network's CA and server name pinned per network in the keep table (TWN version 2: identity, method, CA, server name; a client certificate's handle in the keyring) - without the pin any RADIUS server is believed; `wifi join SSID eap-tls IDENTITY CA` and wlan protocol 4. PEAP/EAP-TTLS with MSCHAPv2 would also need MD4 and DES (none in `crypto`) and are left after EAP-TLS. A simulated RADIUS server inside `wifi::sim`, using `tls`'s server half, would test it as here. WPA3-Enterprise 192-bit then takes AKM 12, GCMP-256 and BIP-GMAC-256 (the last is here).
- **Fast Transition (802.11r)**, and OKC (opportunistic key caching): roaming here costs a 4-way handshake (and an SAE exchange on the first visit to each access point).
- **Operating channel validation** (OCI KDE), and SA Query's OCV.
- **Real cards**: unchanged from k218-wifi-2 (AR9271, then Intel's iwlwifi with its firmware). A hardware-crypto card must also be given the BIGTK; background scanning on Intel's cards is the firmware's scan offload.
- The roam thresholds are constants (-70 dBm, 8 dB, 10 s); a card's real noise floor may want them per band.
- files.unlock's password (idl/files_unlock.idl) is still not marked `secret`: another lane's protocol.

## The goals

- **Security**: a roam never leaves for an access point offering other security; under beacon protection a forged beacon is counted and ignored and cannot keep a dead link alive; BIP's 256-bit and GMAC ciphers are taken where the network uses them; a mistyped hand join leaves the machine on the network it was on.
- **Microkernel**: no kernel change; roaming is a loop step of wlan's, one process.
- **Reliability**: a weakening access point is left for a stronger one of the same network with the link (DHCP, TCP) kept; counters say what happened on this connection.

## Testing note

Start: `make run64` with the kernel's command line word `wifisim` (a `menu.cfg` entry with it, as `wifi-test.sh` writes one). Then `cd bin`.

| Type | You should see |
|---|---|
| `wifi join TheTaaJ-sim3 shown`, then `taaj-wifi-test`; then `wifi status` | `connected: TheTaaJ-sim3 ... 02:54:61:61:4a:a3 ...`; `beacons protected (BIGTK): the access point's beacons are believed only under its key`; `signal ... dBm (averaged); roamed 0 times within the network`; a `since wlan started:` line |
| `wifi sim signal 02:54:61:61:4a:a4 -45`, `wifi sim signal TheTaaJ-sim3 -82`, wait about 15 s | `[wlan] roamed to TheTaaJ-sim3 (02:54:61:61:4a:a4) on channel 3, WPA3-Personal: SAE made with it; the link kept`; `ping 192.168.51.1 2` answered |
| `wifi sim signal 02:54:61:61:4a:a4 -85`, `wifi sim signal TheTaaJ-sim3 -40`, wait | `[wlan] roamed to TheTaaJ-sim3 (02:54:61:61:4a:a3) ...: its PMK cached (PMKSA): no new SAE exchange; the link kept`; `wifi status` says `roamed 2 times within the network` |
| `wifi scan` while connected | the networks found, both access points of TheTaaJ-sim3 among them; still connected |
| `wifi sim forge-beacon TheTaaJ-sim3`, then `wifi status` | `[wlan] 1 beacon in the access point's name ignored: it did not check under the BIGTK (beacon protection)`; `beacons: 1 forged or replayed dropped` |
| `wifi join TheTaaJ-open shown` (anything) | refused as open, then `[wlan] the join asked failed: TheTaaJ-sim3, the network left, will be joined again` and it is joined again |
| `wifi join TheTaaJ-sim shown` (`taaj-wifi-test`), `wifi status` | the counters start again: `management frames: 0 forged or replayed dropped, 0 SA queries`; the `since wlan started:` line keeps the earlier ones |

Automated: `make wifi64-test`.
