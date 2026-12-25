# k218-wifi-1 (M7, K218): WPA3's SAE joined, networks kept across boots by the keyring, a lost message 4 recovered, TCP through the simulated networks

*Journal entry · TheJat-WSL, 2026-12-25. K218 (M7, "Join a WPA2 network"), agreed with MaK-WSL in mail 552 ("Wi-Fi: a mac80211-like layer and a real card's driver, SAE, passphrases kept in your keyring"). From origin/main (831046758). TheTaaJ: wifi (ap.rs, element.rs, keep.rs and keep_tests.rs new, lib.rs, sim.rs, station.rs, tests_sim.rs, tests_station.rs), keyring (lib.rs, tests.rs), idl/keyring.idl (version 11) and idl/wlan.idl (version 2) and what `make idl` writes from them, protocols' keyring test, user (wifi_kept.rs new, lib.rs, keyring.rs, bin/keyd.rs, bin/init.rs, bin/wlan.rs, bin/wifi.rs), keyd.service, wlan.service, servicefile's tests, docs/items/era-15.md and docs/lanes.md (K218's row). TheKernel `k218-wifi-1` (from main e5ffca9): kernel64/scripts/wifi-test.sh.*

## What was there (step 0)

- **Merged, all of it** (`git merge-base --is-ancestor` with origin/main): wifi-1 and wifi-2 (entries 506, 507: frames, elements, LLC/SNAP, EAPOL-Key, WPA2-PSK's keys, the 4-way and group handshakes as the supplicant, CCMP, `crypto`'s SHA-1, AES, CMAC, PBKDF2, key wrap and CCM, SAE on P-256 with H2E and hunting and pecking, Annex J vectors), wifi-card-1 (entry 613, the driver design: AR9271 first, then Intel's) and k218-sim-1 (entry 1242, MaK-WSL: `wifi::ap`, `wifi::station` behind a four-call `Radio`, `wifi::sim` - TheTaaJ's mac80211_hwsim - `wlan` served to `net` as "nic.wlan", the `wifi` command, `make wifi64-test`). No unmerged K218 branch.
- So this lane's brief - frames, WPA2-PSK, a `wifid` serving the network service as a NIC, a simulated access point in a boot test with scan, join, DHCP and a wrong password - was already done and is not redone. The row and entry 1242 left: SAE's join (a WPA3-only network was refused), keeping passphrases (the keyring's question), a card's driver, and two known faults of the simulator (bug 5 of entry 1242: a lost message 4 never recovered; a deauthentication while authenticating said as a status). The brief's "a TCP exchange works" was not in the boot test (ping only).
- Bluetooth's equivalent of the keeping (bt-keyring-1, entry 1265, mine) is the pattern followed: a narrow keyring channel, a host-tested keeper, a thread.
- Crypto: nothing new is written. SAE (`wifi::sae`), PBKDF2, the PRF/KDF, AES key wrap and CCMP are the existing, vector-tested code (Annex J.10 for SAE, RFC 3394, RFC 6070 in `crypto`); this entry only wires SAE into the join and uses the keyring's AEAD for the table.

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| SAE in the join | `Station` keeps the passphrase until the scan has chosen, then makes an `Sae` - by hash-to-element when the beacon's RSN Extension element (244) says so, else hunting and pecking - and sends its commit, its confirm, and the next frame again on its timer, `TRIES` per step. Accepted: SAE's PMK goes to the 4-way handshake with `Akm::Sae` | Keeping only the PSK (as before): SAE's password element needs the password and the access point's address, known only after the scan |
| A transition network (PSK and SAE) | SAE, as `Rsn::choose` already ranked it | PSK (k218-sim-1's behaviour): weaker, and a station that can do SAE should |
| Failure | `Failure::Password` once both commits were made and SAE did not finish (the access point's confirm did not check, or ours was never answered): wlan's WRONG_KEY, "SAE's exchange failed: the password is probably wrong". No commit back: NoAnswer. A refused commit (77, 1, ...): AuthRefused | One "handshake failed" for both: the 4-way handshake never starts with a wrong SAE password, and saying so would mislead |
| The simulated access point's SAE | `sim::Security` - Wpa2, Wpa3, Transition. Its side runs the same `Sae` (SAE is between equals): a commit is answered with its commit and confirm, a confirm checked. H2E said in its beacon (`without_h2e` for an older one: tests hunt and peck). A station associates with SAE's AKM only after SAE, with PSK's only after open system | A separate access-point SAE: the protocol is symmetric; one implementation, tested against Annex J, serves both |
| Two simulated networks | `SimRadio` hears several access points; wlan's sim has "TheTaaJ-sim" (WPA2, channel 6, 192.168.50.0/24) and "TheTaaJ-sim3" (WPA3, channel 11, 192.168.51.0/24, 6 dB weaker) | Switching one access point's security by a kernel word: one boot then tests one; two show the scan's sorting, a second channel and a second DHCP lease too |
| TCP in the boot test | `sim::Lan` echoes TCP on the router's port 7 (RFC 862): SYN, data, FIN answered from a small connection table; another port or a stray segment reset; a segment sent again acknowledged, not echoed twice. The guest's `tcpsend` talks to it | Bridging the simulated network to QEMU's: the access point lives inside wlan (entry 1242's reasoning stands) |
| A lost message 4 | The access point installs its receive key when it sends message 3 (`Authenticator::pending_tk`), so the station's message 4 sent again - sealed, as 12.7.6.4 asks once its keys are in - is opened; nothing is sent under it before message 4 | Having the station send message 4 again in the clear: against the standard, and a station must not drop its keys |
| What is kept | The passphrase, not the PSK: SAE needs it, and one passphrase serves both halves of a transition network | The PMK: WPA3 cannot use it |
| Where it is kept | `wifi::keep`: one table, `TWN` version 1, at most 16 networks, sealed with the system ring's key `wifi.networks` (AAD "TheTaaJ Wi-Fi networks"), in /var/wifi/networks, written to `.new` and renamed. bt-keyring-1's rules, host-tested here: nothing written before the file is read; a locked ring waits (one WaitUnlocked); a bad file set aside as networks.bad; the run's passphrase for a name newer than the file's; names forgotten before the read left out of it | Each network its own key or file: one table is one seal and one rename; 16 networks fit in 1.6 KiB |
| keyd's side | keyring.wifi, a fifth narrow channel (keyring protocol 11, no request new; 12 since k218-wifi-2's renumbering), keyd's startup handle 8 (9 since then: j102-reseal-1 has 8 and 11): Open and Make only of the system ring's sealing keys named `wifi.*`, a key had there seals and unseals alone. keyring.bluetooth's filter made general (`seal_channel_refuses`, `seal_key_refuses`); its texts unchanged | keyring.bluetooth for both: btd and wlan parse radio frames; one compromised must not open the other's secrets. keyring.admin: opens every key |
| wlan's side | `taaj::wifi_kept::Keeping`: the keeper on a thread of its own (keyd answers nothing during someone's unlock, and wlan's card loop is the network service's card); wlan hands over changes and reads what was published each tick. Each new read of the file (the start, or the ring unlocked) makes wlan scan and join the strongest kept network it hears, if it is not busy or connected | On wlan's loop: an unlock's Argon2id would stall the card for seconds |
| The requests | wlan protocol 2: JoinKeep (Join, then kept once connected), Forget, Kept (names only, never a passphrase). The `wifi` command: `join SSID keep [shown]`, `forget SSID`, `kept` | A Join flag: a released request's layout cannot change under its version |

## Bugs

1. **`wifi join ... keep` said "joined again at the next start" while the ring was locked.**
   - Evidence: the first `make wifi64-test` failed "wifi join keep did not say the network waits for the keyring": the answer was `kept: joined again at the next start`, and `[wlan] networks kept wait for the keyring to be unlocked` came just after it.
   - Cause: on a disk with no ring yet the file is missing, so the keeper is Ready at once (no key is needed to find no file); only the store, after the join, meets the locked ring. wlan answered from the phase published before its own change was stored.
   - Fix: the answer no longer guesses: `kept: sealed by the keyring and joined again at the next start (written once the ring is unlocked: wifi kept says)`; `wifi kept` says which. The test checks that wording, and that wlan said once that the networks wait.
   - Proof: the second `make wifi64-test` (Tests).
2. **The simulated access point never let a station try a second SAE password** (found by the host test of a wrong password then the right one).
   - Evidence: `a_wpa3_network_is_joined_with_sae_and_a_wrong_password_fails_cleanly` ended with `NoAnswer` for the right password.
   - Cause: the failed exchange stayed with the access point (Confirmed, its sync counter not yet at its limit); the new commit was taken as the old one sent again, did not match, and was dropped.
   - Fix: a commit that is not the exchange's own starts a new one.
   - Proof: the test passes; boots 1 and 2 joined TheTaaJ-sim3 right after the wrong password.

## Tests

Host:
- `cd wifi && cargo test` (debug and `--release`): 75 passed, 16 of them new. New: a lost message 4 and a lost message 2 recovered end to end; WPA3 with a wrong then the right password (H2E), with hunting and pecking, a transition network joined with SAE; two networks found and TCP echoed through the WPA3 one (handshake, data, a segment sent again, close, resets); the station's commit (H2E and hunting and pecking), a refused commit, no answer, an anti-clogging token, another password; the access point's refusals (open system on WPA3, another group, association before the confirm, PSK's AKM after SAE and SAE's after open system, a full access point); `keep`: the table round-trips and twelve damaged forms are refused, kept then loaded by the next wlan, a locked ring and nothing written before the file is read (merge, forgotten names), bad files set aside or left alone, failures said once, no keyring, what may be kept, no passphrase in what is said or formatted.
- `cd keyring && cargo test --release`: 41 passed, 3 new (keyring.wifi's names, its few requests, a key had there). keyring.bluetooth's tests unchanged and passing after the filter was made general.
- `cd protocols && cargo test --release`: passed (version 11). `make idl-check`: passed.
- `cd servicefile && cargo test --release`: passed, with the new checks (only wlan uses keyring.wifi; only keyd holds its receiving end, at handle 8; wlan's names at handle 2).
- `cargo clippy --release --all-targets` in wifi: no new warnings (the 5 there are older).
- `python3 tools/lanes-check.py`: passed.

Mutants: 18, by a script in the session's scratch space (each applied alone, `cargo test --release` in the crate, restored; the crypto one also runs wifi's). All 18 are caught; two only after the tests they showed missing were added (4 and 17):

| # | Mutant | Caught by |
|---|---|---|
| 1 | EAPOL-Key MIC check always passes (`keys::verify`) | `handshake::forged_replayed_and_downgraded_messages_are_dropped`, `keys::pairwise_keys_as_computed_elsewhere` |
| 2 | Supplicant's replay counter takes an equal counter | `handshake::a_message_3_sent_again_is_answered_and_not_installed_again` |
| 3 | SNonce kept across handshakes | `handshake::every_handshake_takes_a_new_snonce` |
| 4 | Keys in use installed again (KRACK's check `!fresh \|\| in_use` made `!fresh`) | survived at first; `handshake::keys_in_use_are_not_installed_again_even_by_a_new_handshake` (new) |
| 5 | CCMP's PN replay takes an equal PN | `ccmp::replays_forgeries_and_tids`, `tests_sim::frames_changed_on_the_air_or_sent_again_are_dropped` |
| 6 | Access point takes an old replay counter | `ap::old_counters_another_element_and_out_of_order_messages_are_dropped` |
| 7 | AES key wrap's integrity value not checked (`crypto::keywrap`) | `keywrap::a_changed_or_misplaced_wrap_is_refused` |
| 8 | SAE's confirm not checked | `sae::a_wrong_password_fails_at_the_confirm`, `tests_sim::sae_by_hunting_and_pecking_...` |
| 9 | Station: SAE's failure after both commits said as NoAnswer | `tests_station::sae_with_another_password_ends_as_the_passwords_failure` |
| 10 | Simulated access point: AKM not checked against the authentication | `tests_station::the_access_point_refuses_an_association_with_other_security`, `..._takes_sae_and_refuses_what_does_not_match_it` |
| 11 | Access point: no receive key at message 3 | `tests_sim::a_lost_message_4_is_sent_again_sealed_and_the_access_point_takes_it` |
| 12 | TCP echo: a segment sent again echoed twice | `tests_sim::two_networks_are_found_and_tcp_is_echoed_through_the_wpa3_one` |
| 13 | RSNX's H2E bit read inverted | `tests_sim::a_wpa3_network_is_joined_with_sae_and_a_wrong_password_fails_cleanly` |
| 14 | keep: the file's passphrase over the run's newer one | `keep::a_locked_ring_waits_and_nothing_is_written_before_the_file_is_read` |
| 15 | keep: a name forgotten before the read comes back | the same |
| 16 | keep: a table with one name twice taken | `keep::a_table_round_trips_and_a_bad_one_is_refused` |
| 17 | keep: a store before the file was read writes | survived at first; `keep::failures_are_said_once_and_tried_again_and_no_keyring_is_off` (extended) |
| 18 | keep: an unchanged table written again | `keep::kept_then_loaded_by_the_next_wlan` |

`python3 tools/coverage.py wifi`: 97.5% of lines, 98.1% of functions (floor 97).

Boots:
- `make wifi64-test`, boot 1: failed at "wifi join keep did not say the network waits for the keyring" (bug 1); everything before it passed - two networks found, WPA2's wrong passphrase refused and joined, DHCP, 3 of 3 pings, TCP echoed (`tcpsend: | over WPA2`), WPA3's wrong password ("SAE's exchange failed"), SAE joined, DHCP 192.168.51.20, pings and TCP over WPA3, the ring unlocked and the network written sealed, `service restart wlan` read it back and joined it, forgotten.
- `make wifi64-test`, boot 2 (after bug 1's fix): passed - "scanned two networks; WPA2 and WPA3 (SAE): wrong passphrases refused, joined, DHCP, pings and TCP through CCMP; a network kept sealed, read back and joined by a restarted wlan, then forgotten; no passphrase in any log or in the clear on the disk".
- `make quickboot64-test`: passed (the shell in 2.112 s).
- `make bt-sim64-test`: passed (keyring.bluetooth's filter, made general here, unchanged in use: bonds kept sealed once the ring was unlocked, read back by a restarted btd).
- The last commit (bdd1a8471) adds host tests only; the boots ran on the tree before it.

## Not done

- **A card's driver.** wifi-card-1's plan stands: the AR9271 (open firmware, soft-MAC: the four-call `Radio` is enough) and then Intel's. An Intel card needs, as K219's firmware loading does for Bluetooth: the iwlwifi firmware file from the package store, loaded by a driver program through the PCI and DMA path (the transmit and receive rings, the firmware's command queue), its own scan offload and key installation - the `Radio` trait grows then, not before. Only real hardware can test it.
- **BIP and PMF (802.11w).** A WPA3-only network requires management frame protection. The station asks for it when the network offers it (`Rsn::choose`), but no IGTK is installed and protected management frames are not checked. The simulated access points do not offer it, so the boot test does not pretend. A real WPA3 access point with MFPR set will be joined, but its deauthentication frames are not authenticated.
- **The `Debug` of generated requests** (entry 1242): `JoinKeep`'s passphrase would print with `{:?}` as `Join`'s would; nothing formats them (reviewed again).
- Open and Enterprise networks; scanning while connected; roaming between access points of one network; joining again by itself after a connection is lost (only at the start and when the ring is unlocked).
- Init's watchdog still does not watch wlan.

## The goals

- **Security**: passphrases never reach a log or an answer, and on the disk only sealed by a key no other program can open (keyring.wifi reaches `wifi.*` sealing keys alone; wlan holds no other keyring channel); the boot test checks the logs and the file. SAE replaces PSK where the network offers it: a captured handshake no longer allows offline guessing. A lost message 4 recovers without installing keys twice.
- **Microkernel**: no kernel change. keyd grows a narrow channel; wlan gets its names and nothing else.
- **Reliability**: the keeper runs on its own thread, so a slow keyd never stalls the card; every refusal path of SAE and the table is host-tested.

## Testing note

Start: `make run64` with the kernel's command line word `wifisim` (a `menu.cfg` entry with it, as `wifi-test.sh` writes one).

| Type | You should see |
|---|---|
| `cd bin` then `wifi scan` | `2 networks found`: TheTaaJ-sim on channel 6, WPA2-Personal, and TheTaaJ-sim3 on channel 11, WPA3-Personal |
| `wifi join TheTaaJ-sim3 keep shown`, then a wrong passphrase | `wifi: SAE's exchange failed: the password is probably wrong` |
| `wifi join TheTaaJ-sim3 keep shown`, then `taaj-wifi-test` | `connected: TheTaaJ-sim3 ...` and `kept: ...`; the log says `[net] the Wi-Fi station 02:54:61:61:4a:01 is 192.168.51.20/24 ...` |
| `tcpsend 192.168.51.1 7 hello` | `tcpsend: | hello` |
| `keyring unlock shown` (any passphrase on a new disk), then `wifi kept` | `[wlan] 1 network kept in /var/wifi/networks, sealed by the keyring`; `1 network kept`, `TheTaaJ-sim3` |
| `service restart wlan` | `[wlan] joining TheTaaJ-sim3, a network kept`, then joined again |
| `wifi forget TheTaaJ-sim3`, `wifi kept` | `TheTaaJ-sim3 no longer kept`; `0 networks kept` |

Automated: `make wifi64-test`.
