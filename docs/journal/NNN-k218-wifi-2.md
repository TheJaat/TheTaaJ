# k218-wifi-2 (M7, K218): management frame protection (802.11w), joining again after the link drops, open networks only when asked, secret protocol fields never formatted, init's watchdog on wlan

*Journal entry · TheJat-WSL, 2026-12-25. K218 (M7), step 2: the "Not done" list of k218-wifi-1 that simulated access points can test. From k218-wifi-1 (TheTaaJ 988f07d5c, TheKernel 50b3985). TheTaaJ: wifi (bip.rs and rejoin.rs new, ap.rs, ccmp.rs, eapol.rs, element.rs, frame.rs, handshake.rs, keep.rs, keep_tests.rs, lib.rs, sim.rs, station.rs, tests_sim.rs, tests_station.rs), tools/idl (lib.rs, tests.rs), idl/wlan.idl (version 3) and idl/keyring.idl (secret fields; version unchanged) and what `make idl` writes from them, user (bin/wlan.rs, bin/wifi.rs, bin/niccheck.rs), wlan.service, shell.service, docs/items/era-15.md and docs/lanes.md (K218's row). TheKernel `k218-wifi-2`: kernel64/scripts/wifi-test.sh.*

## What was there (step 0)

- **Merged**: wifi-1, wifi-2, wifi-card-1, k218-sim-1 (entries 506, 507, 613, 1242). **Not merged**: k218-wifi-1 (3 commits, this branch's base). No branch anywhere has PMF, BIP or a rejoin: nothing is redone.
- **Crypto: nothing new.** BIP-CMAC-128 is AES-CMAC truncated to 8 bytes: `crypto::cmac`, already tested against RFC 4493's four vectors. CCMP for management frames is the existing `wifi::ccmp` with the nonce's management bit (802.11-2020 12.5.3.3.4) and a replay counter of its own.
- **The BIP vector.** 802.11-2020 Annex J.9's BIP example could not be fetched from here (the hostap tree's test vectors behind a bot wall, the mirrors gone). The test `bip::the_broadcast_deauthentication_example` therefore uses a frame built as J.9 describes (a broadcast deauthentication, IGTK 4ea9543e09cf2b1eca66ffc58bdecbcf, key ID 4, IPN 4) with its MIC computed independently by Python's `cryptography` (its own CMAC, OpenSSL's): 48dfbfa7b8278872. The unicast management frame under CCMP has a vector made the same way (`AESCCM`, TK 000102..0f, PN 1). Both scripts are in the session's scratch space; neither the AAD nor the nonce comes from this crate's code.

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which frames are protected | 802.11w's robust management frames: deauthentication, disassociation, and action frames but for the categories 11.x calls not robust (public 4, HT 7, ...). Unicast ones under CCMP with the pairwise key; group-addressed ones under BIP with the IGTK (the MME, element 76) | Beacon protection (802.11-2020's BIGTK): few access points offer it; listed under Not done |
| The IGTK | From the IGTK KDE in message 3 and in group handshakes, key IDs 4 or 5, its IPN the receive counter's start. Once PMF is agreed a message 3 or group message 1 without it is Malformed; an IGTK in use is never installed again (KRACK's rule, as for the GTK) | Taking PMF without an IGTK: the station would then believe every forged broadcast deauthentication |
| MFPC/MFPR | `Rsn::choose`: PMF when both can (and the group management cipher is BIP-CMAC-128 or absent); a network with MFPR is joined only with it; MFPR without MFPC is a malformed element; SAE is taken only with PMF (WPA3 requires it); the station's own RSN says MFPC, and MFPR too for SAE | Joining a WPA3 network without PMF, as k218-wifi-1 did: WPA3 forbids it, and its point is that a deauthentication cannot be forged |
| An unprotected deauthentication on a protected link | Counted (`forged`), and if it claims the access point ended the connection, the station asks it under the keys (SA Query, 11.13): an answer means the frame was forged, the link stays; no answer in 1 s means the access point lost our keys, and the connection ends | Ignoring it silently: an access point that rebooted would never be left. Believing it: what PMF exists to stop |
| The access point's side (sim) | The same rules: a protected client's authentication starts its SA Query to the old association; association answered 30 with a comeback time (Timeout Interval 56) while it runs; 31 for a station that does not meet its policy; deauthentications sealed or under BIP | A simulator that only sends: the station's comeback handling would go untested |
| Joining again | `wifi::rejoin`, a round driven from wlan's loop: the same network after 1, 2, 4 s (3 tries), then a scan for it and every network kept, joined by signal; the waits double to 30 s. A refused passphrase is not tried again that round; a network kept with a passphrase that now answers open is never joined; a `wifi leave` ends the round; a `wifi join` asked meanwhile takes over. Beacon loss in the station: 2 s with nothing heard from the access point | Joining again only at the start (k218-wifi-1); trying the same network forever: the user may have moved to another kept one |
| Open networks | Joined only by `wifi join SSID open [keep]` (wlan protocol 3's JoinOpen). A passphrase join that finds an open network of that name fails (`Failure::Open`), an open join that finds an encrypted one fails (`Failure::Encrypted`): an open network named like the user's home network is never joined in its place. Kept with an empty passphrase, and joined again only as open. Every line about one says `NOT ENCRYPTED: anyone nearby can read what is sent` | Joining open networks when nothing else answers: the evil-twin attack |
| A passphrase in `{:?}` | `secret` on an IDL field: tools/idl writes that message's Debug by hand, the field as `<N bytes, not shown>`; the layout, abi.lock and the C side unchanged. wlan's Join and JoinKeep passphrases and keyring's Unlock, Import, Session and Rewrap marked. The written test of each message checks its sample is not in what `{:?}` shows | A rule "never format a request": k218-wifi-1 relied on it, and nothing enforced it |
| Init's watchdog | wlan.service: `watch wlan.nic.out nic-info 200` and `priority watched`, as card.service's - the card protocol's INFO, answered from wlan's loop | A ping protocol of wlan's own: INFO already crosses the loop that matters |
| Testing it in a boot | wlan protocol 3's Simulate (`wifi sim forge-deauth NAME`, `deauth-all NAME`, `drop NAME SECONDS`), served only by the simulated radio; `niccheck stall nic.wlan` makes wlan hang (the shell is given nic.wlan for it) | A kernel word per case: one boot would test one |
| keyd's handle and the keyring version for keyring.wifi | Renumbered after the stack plan found j102-reseal-1 (stacked earlier) taking the same ones for keyring.kernels: keyring.wifi is keyd's startup handle 9 (port key `u64::MAX - 8`) and keyring protocol 12 (11 is j102's TpmNext). Until j102 is merged, keyd.service holds handle 8 with `grant files.out none`, which keyd never reads; servicefile's test asks for keyring.kernels.in or a grant with no rights there | Keeping 8 and 11 and leaving the merge to renumber: two branches would claim the same port key and version, and both servicefile tests would assert "at handle 8" |

## Bugs

1. **A WPA3 network was joined without management frame protection.**
   - Evidence: k218-wifi-1's `Rsn::choose` took SAE whatever the capabilities said; its own Not done said a WPA3 access point's deauthentications were not authenticated.
   - Cause: PMF was not implemented.
   - Fix: part 1 (SAE only with PMF, MFPR enforced).
   - Proof: `element::tests::the_rsn_element_as_access_points_send_it`, `tests_sim::protection_is_required_where_the_network_requires_it`; mutants 8, 9 and 17.
2. **An association request without RSN said "privacy".**
   - Evidence: found writing open networks: `frame::assoc_request` always set the capability's privacy bit.
   - Cause: open networks were never joined before.
   - Fix: privacy only with an RSN element.
   - Proof: `tests_sim::an_open_network_is_joined_only_as_open` (the simulated access point compares the bit with its security).
3. **A generated request with a passphrase printed it under `{:?}`** (entry 1242, k218-wifi-1's Not done).
   - Evidence: `#[derive(Debug)]` on wlan's Join and JoinKeep and keyring's Unlock.
   - Cause: the IDL had no way to say a field is secret.
   - Fix: part 4.
   - Proof: `tools/idl` test `a_secret_field_is_never_formatted` and each secret message's written test in protocols; the mutant that formats the field is caught.

4. **The boot test's `niccheck stall nic.wlan` found no nic.wlan** (boot 1).
   - Evidence: `[registry] niccheck asked for "nic.wlan": it is not in its namespace`; "FAIL: init's watchdog did not replace a hung wlan". Every step before it had passed.
   - Cause: a program started from a file gets the names its manifest lists, not all the shell's; only shell.service was given nic.wlan.
   - Fix: niccheck.manifest `uses nic.wlan` (servicefile's manifest test caught a first try with two names on one `uses` line).
   - Proof: boot 2 passed.

## Tests

Host:
- `cd wifi && cargo test --release`: 93 passed, 18 of them new. New: the BIP example (above) and forged, changed, replayed, other-key and unprotected frames refused; which frames are robust; unicast robust management frames under CCMP (the vector, the management nonce, their own replay counter, non-robust ones refused protected); the IGTK KDE written and read; the IGTK with the group key once PMF is agreed, required then, never installed twice; MFPC/MFPR chosen for each combination; end to end in the simulator: a forged deauthentication ignored with PMF (SA Query answered) and obeyed without; a protected broadcast deauthentication obeyed once, its replay not; an unanswered SA Query ends the connection; a station back after a lost link waits for the access point's SA Query (comeback 30); protection required where the network requires it (31); an authentication forged in a protected station's name; the link dropped joined again with backoff, then another kept network; an open network joined only as open; a network kept with a passphrase never joined open by the round; the rejoin round's waits, states and stop; nothing secret in its `{:?}`; open networks kept round-trip in `keep`.
- `cd tools/idl && cargo test --release`: 6 passed (1 new). `cd protocols && cargo test --release`: 51 passed (the written tests of the secret messages). `make idl` then `make idl-check`: passed (layouts unchanged; wlan's version 3 in abi.lock).
- `cd servicefile && cargo test --release`: 54 + 5 passed (wlan.service's watch, shell.service's nic.wlan).
- `cargo clippy --release --all-targets` in wifi: no new warnings (the older ones stay).
- `python3 tools/coverage.py wifi`: 97.2% of lines, 98.4% of functions (floor 97); at first 96.3%, below its floor - the two tests of commit 7c11387a3 were written for what it showed.

Mutants: 18, by a script in the session's scratch space (each applied alone, `cargo test --release` in the crate, restored). All 18 caught:

| # | Mutant | Caught by |
|---|---|---|
| 1 | BIP's MIC never checked | `bip::forged_changed_replayed_and_unprotected_frames_are_refused` |
| 2 | BIP's IPN takes an equal one (replay) | the same, `bip::the_broadcast_deauthentication_example`, `tests_sim::a_protected_broadcast_deauthentication_is_obeyed_once_and_its_replay_is_not` |
| 3 | BIP's receiver ignores the KDE's IPN | `bip::forged_...`, `tests_sim::a_protected_broadcast_...` |
| 4 | CCMP: management frames share the data replay counter | `ccmp::unicast_robust_management_frames_under_the_pairwise_key` |
| 5 | CCMP: the nonce without the management bit | the same |
| 6 | Station obeys an unprotected deauthentication under PMF | `tests_sim::a_forged_deauthentication_is_ignored_with_protection_and_obeyed_without` and 2 more |
| 7 | The SA Query's timeout never ends the connection | `tests_sim::an_unanswered_sa_query_ends_the_connection` |
| 8 | SAE chosen without PMF | `element::the_rsn_element_as_access_points_send_it` |
| 9 | The network's MFPR not enforced | the same |
| 10 | The IGTK not required once PMF is agreed | `ap::the_igtk_goes_with_the_group_key_once_protection_is_agreed` |
| 11 | An IGTK in use installed again (KRACK) | the same |
| 12 | The rejoin backoff never grows | `rejoin::the_same_network_with_backoff_then_the_strongest_kept`, `rejoin::the_waits_and_no_passphrase_in_what_is_formatted` |
| 13 | The round tries a refused passphrase again | `rejoin::a_refused_passphrase_open_networks_and_leaving` |
| 14 | The round joins a kept network that now answers open | the same, `tests_sim::a_network_kept_with_a_passphrase_is_never_joined_open_by_the_rejoin_round` |
| 15 | The station joins an open network with a passphrase | `tests_sim::an_open_network_is_joined_only_as_open` and 2 more |
| 16 | Beacon loss never noticed | `tests_sim::the_link_dropped_is_joined_again_with_backoff_then_another_network_kept`, `tests_sim::a_station_back_after_...` |
| 17 | The simulated access point's PMF policy not enforced (31) | `tests_sim::protection_is_required_where_the_network_requires_it` |
| 18 | tools/idl formats a secret field in its Debug | `tests::a_secret_field_is_never_formatted` |

Boots (one at a time, one boot slot):
- `make wifi64-test`, boot 1: failed only at its last new step (bug 4). Before it, all passed: three networks scanned, TheTaaJ-open's line saying NOT ENCRYPTED; the k218-wifi-1 steps; on WPA3 `wifi sim forge-deauth` answered by `[wlan] an unprotected deauthentication: the access point asked under the keys (SA Query) ...` and `1 management frame ignored`, the connection kept, `management frames: 1 forged or replayed dropped, 1 SA queries`, pings answered; `wifi sim drop TheTaaJ-sim3 6`: the link lost after 2 s, a first try failed ("no network of that name answered"), the second joined (after the access point's SA Query to the old association - the comeback), DHCP again, pings; WPA2 `forge-deauth` obeyed ("reason 7") and TheTaaJ-sim joined again; the open network refused with a passphrase, the WPA2 one refused as open, TheTaaJ-open joined as open with DHCP 192.168.52.20 and pings.
- `make wifi64-test`, boot 2 (after bug 4's fix): passed - "scanned three networks; WPA2 and WPA3 (SAE): wrong passphrases refused, joined, DHCP, pings and TCP through CCMP; a network kept sealed, read back and joined by a restarted wlan, then forgotten; 802.11w: a forged deauthentication checked by an SA Query and ignored on WPA3, obeyed on WPA2 and joined again; the link dropped and joined again with DHCP; an open network only as open, said unencrypted; a hung wlan replaced by init's watchdog; no passphrase in any log or in the clear on the disk".
- `make quickboot64-test`: passed (the shell in 1.618 s).
- `make bt-sim64-test`: passed (keyring's requests, now with their secret fields' hand-written Debug: the ring unlocked, bonds kept sealed, read back by a restarted btd).
- All three boots ran on the tree of commit fa48ef55b (TheKernel 80c16b3); what follows it is the journal and the K218 row.

## Not done

- **Enterprise networks (802.1X/EAP)** would need: EAPOL-Start and an EAP peer state machine (identity, method negotiation, EAP-Success/Failure); the methods - EAP-TLS (a TLS 1.2/1.3 client and the user's certificate and key, kept by the keyring), PEAP and EAP-TTLS (TLS tunnels with MSCHAPv2 or PAP inside: MD4 and DES for MSCHAPv2, none in `crypto` yet); a certificate store with the network's CA pinned per network (without it any RADIUS server is believed); the PMK from the MSK (its first 32 bytes) for the 4-way handshake, AKM 1 and 5 (and 12/13 for Suite B, SHA-384 and GCMP-256); the keep table growing an identity, a method and a CA per network (TWN version 2); a simulated RADIUS server inside `wifi::sim` to test it as here.
- **Real cards**: wifi-card-1's plan stands (AR9271, soft-MAC, the four-call `Radio`; then Intel's iwlwifi with its firmware from the package store, key installation and scan offload growing `Radio`). For 802.11w a hardware-crypto card must also be given the IGTK and told which frames it protects; the AR9271 does it in software, as here.
- Beacon protection (BIGTK), BIP-GMAC-256 / BIP-CMAC-256 (WPA3-Enterprise 192-bit), operating channel validation; scanning while connected and roaming between access points of one network (the rejoin round joins the strongest heard, but only after the link is lost).
- A hand `wifi join` that fails starts the round for the network it left (the previous link counts as lost): it comes back by itself. Arguably right; said in the log.
- The station's counters are per run of wlan, not per connection: `wifi status` on a later connection still shows the forged frames of an earlier one. And while a station comes back after a lost link, the access point's SA Queries under the old keys cannot be opened and are counted among the frames ignored (boot 2 shows three) - true, but the log line names them "unprotected, replayed or forged".
- files.unlock's password (idl/files_unlock.idl) is not yet marked `secret`: another lane's protocol; one word when its owner agrees.

## The goals

- **Security**: on a WPA3 (or PMF-capable) network a deauthentication can no longer be forged to throw the machine off; forged and replayed frames are counted and said. An open network is never joined in place of an encrypted one of the same name, nor without being asked. Passphrases cannot reach `{:?}` from a generated request.
- **Microkernel**: no kernel change; wlan stays one process, now watched by init like the wired cards.
- **Reliability**: a dropped link is joined again by itself, with backoff; a hung wlan is restarted and joins its kept networks.

## Testing note

Start: `make run64` with the kernel's command line word `wifisim` (a `menu.cfg` entry with it, as `wifi-test.sh` writes one). Then `cd bin`.

| Type | You should see |
|---|---|
| `wifi scan` | `3 networks found`: TheTaaJ-sim (WPA2), TheTaaJ-sim3 (WPA3), TheTaaJ-open, its line ending `open  NOT ENCRYPTED: anyone nearby can read what is sent` |
| `wifi join TheTaaJ-sim3 shown`, then `taaj-wifi-test`; then `wifi status` | `connected: TheTaaJ-sim3 ...`; `management frames protected (802.11w): ...` |
| `wifi sim forge-deauth TheTaaJ-sim3`, then `wifi status` | `[wlan] an unprotected deauthentication: the access point asked under the keys (SA Query) ...`, `[wlan] 1 management frame ignored ...`; still connected; `management frames: 1 forged or replayed dropped, 1 SA queries` |
| `wifi sim drop TheTaaJ-sim3 6` | `[wlan] the access point was not heard for 2 s: the link was lost`, `[wlan] TheTaaJ-sim3 will be joined again: the first try in 1 s`, `[wlan] joining TheTaaJ-sim3 again` (more than once), `[wlan] TheTaaJ-sim3 joined again`, a new DHCP lease |
| `wifi join TheTaaJ-sim shown` (`taaj-wifi-test`), then `wifi sim forge-deauth TheTaaJ-sim` | without 802.11w it is obeyed: `[wlan] the access point ended the connection (reason 7)`, then `[wlan] TheTaaJ-sim joined again` |
| `wifi join TheTaaJ-open shown` (anything) | `wifi: the network is open - not encrypted: joined only when asked for as open (wifi join SSID open)` |
| `wifi join TheTaaJ-open open`, then `ping 192.168.52.1 2` | `connected: TheTaaJ-open ... NOT ENCRYPTED ...`, `an open network: nothing is encrypted - ...`; pings answered |
| `niccheck stall nic.wlan` | `[niccheck] stall: the driver was stopped, and another answers`; init's audit says wlan did not answer its watchdog; a new `[wlan] a simulated Wi-Fi card ...` line |

Automated: `make wifi64-test`.
