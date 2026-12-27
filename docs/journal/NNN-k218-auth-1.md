# k218-auth-1 (M7, K218): PEAP and EAP-TTLS with passwords, MSCHAPv2 as legacy crypto, 802.11r fast BSS transition (FT-PSK and FT-802.1X over the air), the simulated RADIUS-like server and a second access point of one mobility domain

*Journal entry · TheJat-WSL, 2026-12-27. K218 (M7): the parts that need no radio. From `origin/k218-eap-2` (TheTaaJ 51703f518, TheKernel 82963402, TheBootloader 6fbb513).*

## What was there (step 0)

- **K218's row** (docs/items/era-15.md) and its journals: k218-sim-1 (entry 1242, merged), k218-wifi-1, -2, -3, k218-eap-1 and k218-eap-2 (NNN entries, unmerged; this branch's base is k218-eap-2, which has them all). k218-eap-1's and k218-eap-2's "Not done" list PEAP/TTLS ("MSCHAPv2 needs MD4 and DES, which `crypto` lacks"), Fast Transition (802.11r), roaming within an Enterprise network, and the anonymous outer identity.
- **Branches**: `git branch -r | grep -i -E 'k218|peap|ttls|mschap|ft-|80211r|auth-1'` gives only k218-sim-1, -wifi-1/2/3, -eap-1/2. `git log origin/main..origin/k218-eap-2` holds k218-wifi-1 to k218-eap-2's commits and the merges they made; none has PEAP, TTLS, MSCHAPv2, MD4, DES, an MDE/FTE or a PMK-R0. Nothing is redone.
- **What is built on**: `wifi::eap` (EAPOL, EAP, EAP-TLS framing and fragments, the peer and the simulated server), `tls::Connection::export` (RFC 8446 7.5, checked against OpenSSL in k218-eap-1), `wifi::keys` (KDF-SHA256, the PTK), `wifi::handshake::Supplicant` and `wifi::ap::Authenticator` (the 4-way handshake), `wifi::station` (roaming, k218-wifi-3), `wifi::sim` (access points, two of one network sharing a LAN), wlan, the `wifi` command, `make wifi64-test`.
- **TLS is 1.3 only** in `tls`. PEAP and TTLS are therefore done as RFC 9427 says for TLS 1.3, not with TLS 1.2's PRF labels ("client EAP encryption", "ttls keying material"): the MSK is the exporter's, with each method's type as the context.

## Design

### PEAP and EAP-TTLS

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Outer TLS | The same `tls` client EAP-TLS uses, through `eap::Tls` (now with `write` and `export`): the server's chain checked to the pinned CA, its name to the pinned server name. `Enterprise::is_pinned` is unchanged and required for every method: no CA, no name, no join (`Failure::NotPinned`, before anything is sent) | A "no CA" or "any server" setting: the inner password would go to whoever answers, and MSCHAPv2's answer is crackable offline |
| Framing | `wifi::eap`'s EAP-TLS framing (L, M, S flags, 1300-byte fragments, 64 KiB, 64 pieces) for types 25 (PEAP) and 21 (TTLS), the version bits (0-2) answered 0 | A second copy of the fragment code |
| When the password is asked for | Only once TLS is connected: the server's certificate, CertificateVerify and Finished checked. `eap::Credentials::password()` is called then, once; a server refused at TLS never causes it to be asked for, and nothing of it is in any frame (the host tests look for its bytes and its NT hash in every frame; the boot test looks in the simulated server's log) | Taking the password with the join's settings into the peer: it would sit in the peer through a rogue server's handshake |
| Where the password is kept | Given in wlan protocol 5's JoinPassword (`bytes secret`, as Join's passphrase), held in wlan's credentials in a buffer wiped when dropped, handed once to the peer, which wipes it as soon as the inner answer is made (MSCHAPv2 keeps the NT hash's hash only until the server's answer is checked, then wipes it). Never formatted (`eap::Password` has no Debug of its bytes), never logged. Enterprise networks are not kept across boots (k218-eap-1's TWN version 2 is not done), so there is nothing at rest to seal | A new keyd key kind holding the password with MSCHAPv2 done in keyd: a keyring version and keyd requests for a legacy method, and PAP must send the password itself anyway - not taken; said in Not done |
| Methods only inside TLS | The peer is set to one method (`Method::Tls`, `Peap`, `TtlsPap`, `TtlsMschapv2`). Any other outer method - EAP-MSCHAPv2 or MD5 or GTC in the clear included - is answered Nak with the one set; inside PEAP's tunnel only EAP-MSCHAPv2 (26) and Extensions (33) are answered (Nak 26 otherwise) | Answering whatever the server asks: a server could ask for MSCHAPv2 outside TLS |
| PEAP (version 0) | MS-PEAP's tunnel: inner EAP packets without their header except Extensions (33); inner Identity, EAP-MSCHAPv2 (RFC 2759's response, the server's "S=" authenticator response checked in constant time before anything more is believed), then the Result TLV (33/3) answered with Success only when it says Success and MSCHAPv2's success was checked. EAP-Success is believed only after both. MSK = TLS-Exporter("EXPORTER_EAP_TLS_Key_Material", 0x19, 128)[0..64] (RFC 9427 2.1). Crypto binding (MS-PEAP's TLV) not sent | PEAP version 1, crypto binding: neither is needed by the RADIUS servers in use when not asked for; said in Not done |
| TTLS (version 0) | The client sends its AVPs (RFC 5281) with its Finished: PAP - User-Name, User-Password padded with zeros to a multiple of 16; MSCHAPv2 - User-Name, MS-CHAP-Challenge and MS-CHAP2-Response, the challenge and ident from TLS-Exporter("ttls challenge", no context, 17) (RFC 9427 2.4). MSCHAPv2's MS-CHAP2-Success AVP is checked (the server knows the password) and acknowledged; EAP-Success is believed after it. With PAP the server can give no protected success (RFC 9427 2.4): EAP-Success is believed only after the tunnel was up and the AVPs sent, and the 4-way handshake proves the MSK. MSK = TLS-Exporter("EXPORTER_EAP_TLS_Key_Material", 0x15, 128)[0..64] | TLS 1.2's "ttls keying material": `tls` has no TLS 1.2 |
| MSCHAPv2's crypto | `crypto::legacy` behind the crate's `legacy` feature (only `wifi` turns it on): MD4 (RFC 1320), single-block DES encryption (FIPS 46-3), and RFC 2759's functions (NtPasswordHash, ChallengeHash, ChallengeResponse, GenerateNTResponse, GenerateAuthenticatorResponse), each known-answer tested (RFC 1320's MD4 suite, the classic DES vector, RFC 2759 9.2's every intermediate value). Its module says why it is there and that nothing new may use it | MD4/DES beside the other hashes in `crypto`'s default build: a program could pick them up without knowing |
| Failures said | `Why::Password` (MSCHAPv2 failure, E=691, or the Result TLV's failure), `Why::ServerProof` (the server's authenticator response does not check: it does not know the password - a rogue server with a certificate the CA signed), `Why::Method` as before for a server that does not do the method set | One "failed" for all |

### 802.11r fast BSS transition

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is done | FT-PSK (AKM 4) and FT-802.1X (AKM 3), over the air: the initial mobility domain association (MDE in the association request, MDE and FTE with R0KH-ID and R1KH-ID in the response, the 4-way handshake from PMK-R1 with RSNE + PMKR1Name, MDE and FTE in messages 2 and 3), then roams within the mobility domain with the FT authentication (algorithm 2) and reassociation - no 4-way handshake, no EAP | FT over the DS (Action frames through the current access point), FT-SAE, the SHA-384 AKMs, RIC: not done |
| Key hierarchy | 802.11-2020 12.7.1.7: R0-Key-Data = KDF-SHA256(XXKey, "FT-R0", SSIDlength‖SSID‖MDID‖R0KHlength‖R0KH-ID‖S0KH-ID, 384 bits); PMK-R0, PMK-R0Name-Salt; PMKR0Name = Truncate-128(SHA-256("FT-R0N"‖salt)); PMK-R1 = KDF-SHA256(PMK-R0, "FT-R1", R1KH-ID‖S1KH-ID); PMKR1Name = Truncate-128(SHA-256("FT-R1N"‖PMKR0Name‖R1KH-ID‖S1KH-ID)); PTK = KDF-SHA256(PMK-R1, "FT-PTK", SNonce‖ANonce‖BSSID‖STA-ADDR); PTKName. XXKey: the PSK, or the MSK's second 256 bits. `wifi::ft`, host-tested | - |
| Test vectors | 802.11-2020 Annex J has no FT key hierarchy vector that could be had here (the standard is not public; hostapd's module tests have none either - read through a mirror). The derivations are checked instead against an independent computation by Python's hashlib/hmac from the formulas, its values committed in the test, and the two ends (station and simulated access point, written from the standard separately) against each other | Inventing "standard" vectors |
| Who keeps what | The station is S0KH and S1KH: it keeps PMK-R0 and PMKR0Name of the mobility domain (wiped with the connection) and makes a PMK-R1 for each target. The simulated access points of one mobility domain share an R0 key holder (`sim::R0kh`, PMK-R0 by station), standing for the R0KH-R1KH protocol between real access points; each makes PMK-R1 for its own address | - |
| No downgrade | (1) Joined with an FT AKM, a roam is by FT alone: to an access point of the same SSID, RSN element and MDID; one of another mobility domain is refused (`roam` errs, the connection kept). (2) The FT authentication's answer must be FT's (algorithm 2), status 0, with the same MDE, our SNonce, our R0KH-ID and an R1KH-ID; an open-system or SAE answer is dropped, never followed by a 4-way handshake to some other AKM. (3) The reassociation response's FTE MIC (AES-CMAC under the new KCK, over STA‖BSSID‖6‖RSNE‖MDE‖FTE) must check, its nonces and key holders be ours, its RSNE the target's beacon's with PMKR1Name, its MDE ours; otherwise the connection ends (`Failure::FastTransition`), keys never installed. (4) The initial association's message 3 RSNE must be the beacon's with PMKR1Name, and its MDE and FTE the association response's (byte for byte, as wpa_supplicant checks) - an FT network's AKMs cannot be stripped by someone in between. (5) The GTK, IGTK and BIGTK come only in the reassociation response's FTE, wrapped under the KEK; with 802.11w agreed the IGTK must be there | Falling back to an open-system reassociation and a 4-way handshake when FT fails: someone in between could force it each roam |
| AKM preference | SAE, FT-802.1X, 802.1X-SHA256, FT-PSK, PSK-SHA256, 802.1X, PSK (`Rsn::choose`) | FT-PSK over SAE: WPA3's protection of the password matters more than a faster roam |

### The simulated network

| Decision | Chosen |
|---|---|
| RADIUS-like server | The access point's own EAP server (`eap::server`), given a users table (identity and password) beside its certificate (the test chain) and the methods it offers - PEAP first, TTLS on a Nak (`sim::eap_test::password_server`) - stands for the RADIUS server behind a real access point: the access point relays EAP to it and takes the MSK from it, as from RADIUS's MS-MPPE keys. Its log (`AccessPoint::take_eap_log`, printed by wlan as `[wlan] sim radius (NAME): ...`) says what it saw - TLS refused by the peer, a tunnel up, an inner identity, a password or MS-CHAPv2 answer checked or wrong - and never a password. A separate RADIUS protocol between them was not written: nothing would test it that the relay does not |
| Networks added | "TheTaaJ-peap" (WPA2-Enterprise: 802.1X, 802.1X-SHA256 and FT-802.1X; PEAP and TTLS against the RADIUS-like server; two access points of one mobility domain, channels 4 and 8, 192.168.54.0/24) and "TheTaaJ-ft" (WPA2-Personal with PSK and FT-PSK; two access points of one mobility domain, channels 2 and 10, 192.168.55.0/24). All four out of range until `wifi sim signal` brings them in, so the existing scans' counts stay |
| The boot test | `make wifi64-test`, extended: PEAP and both TTLS joins; a wrong CA refused with no inner password sent (the server's log says the peer refused TLS and nothing more); a wrong password refused (MSCHAPv2's failure, said); FT-PSK and FT-802.1X roams between the two access points with no 4-way handshake (the station's and the access points' handshake counters unchanged by the roam, wlan saying "fast transition") |

## What was built

- **`crypto::legacy`** (new, behind `crypto`'s `legacy` feature, which only `wifi` turns on): MD4 (RFC 1320), DES encryption of one block (FIPS 46-3; the S-boxes read by a constant-time scan, the subkeys wiped), and RFC 2759's MSCHAPv2 functions - NtPasswordHash, HashNtPasswordHash, ChallengeHash, ChallengeResponse, GenerateNTResponse, GenerateAuthenticatorResponse, and the check of the server's "S=" text in constant time, either hex case. Its module comment says it is there for MSCHAPv2 alone.
- **`wifi::tunnel`** (new): the inner methods. AVPs (RFC 5281: at most 32, lengths checked, padding), PEAP's Result TLV (an unknown mandatory TLV is a failure), the peer's side (`PeerInner`: PEAP's Identity, EAP-MSCHAPv2 and Result; TTLS's PAP or MSCHAPv2 AVPs and MS-CHAP2-Success) and the simulated server's (`ServerInner`, with a users table and a log of what it saw).
- **`wifi::eap`**: the peer runs one `Method` - Tls, Peap, TtlsPap, TtlsMschapv2 - through the same framing; anything else is answered Nak with it. TLS is the pinned client as before (no client certificate for PEAP/TTLS). The password is asked of `Credentials::password()` only once TLS is connected, inside `tunnel()`; EAP-Success is believed only when the inner method is done (PEAP: MSCHAPv2's server proof checked and the Result TLV's success; TTLS-MSCHAPv2: MS-CHAP2-Success checked; TTLS-PAP: the AVPs sent). New failures: `Why::Password`, `ServerProof`, `NoPassword`. `Password` is wiped when dropped and never formatted. `Msk::xxkey()` gives FT-802.1X its XXKey. The simulated server takes `methods`, `users` and `name`, switches to another configured method on a Nak, and keeps a log.
- **`wifi::ft`** (new): the MDE and FTE (parsing with every known subelement at most once and R1KH-ID/R0KH-ID lengths checked), PMK-R0/PMKR0Name, PMK-R1/PMKR1Name and the FT PTK (all wiped when dropped), the FTE MIC, and the GTK/IGTK/BIGTK subelements wrapped and unwrapped under the KEK.
- **`wifi::keys`, `element`, `handshake`, `ap`**: AKMs 3 and 4 (`Akm::FtPsk`, `Ft8021x`: descriptor 3, CMAC, FT's PTK); `Rsn::choose` prefers SAE, FT-802.1X, 802.1X-SHA256, FT-PSK, PSK-SHA256, 802.1X, PSK; the supplicant's message 3 check with `FtExpected` (RSNE with PMKR1Name, MDE, FTE byte for byte); both ends read their RSN element at the start of RSNE‖MDE‖FTE (`first_rsn`); `after_fast_transition` on both ends so that group key handshakes follow an FT roam.
- **`wifi::station`**: `Network::mde`; FT chosen only when the beacon names a mobility domain; the first association names it, takes the response's R0KH-ID, R1KH-ID and FTE (else `Failure::FastTransition`), makes PMK-R0/R1 (FT-PSK at once, FT-802.1X after EAP) and the 4-way handshake with the FT elements; `roam` within the domain by FT authentication and reassociation (`ft_answer`, `ft_reassociated`: every field and the MIC checked, the group keys from the FTE, the 802.11w IGTK and the BIGTK required where agreed), refused (`Unsupported`) to another domain; never a plain roam for an FT connection. `Counters::handshakes` and `fast_roams`; `Station::akm`.
- **`wifi::roam`**: a candidate must have the same MDE too.
- **`wifi::sim`**: `with_ft`, `in_mobility_domain_of` (an R0 key holder shared), FT-PSK and FT-802.1X associations (54 for a missing or other MDE), the FT authentication (53 for an unknown PMKR0Name, 55 for a bad FTE) and reassociation (55 and the station forgotten for a MIC or field that does not check), `rekey_group`, the EAP log (`take_eap_log`), and test hooks: `SimRadio::tamper` and `tamper_sent` (someone in between) and `without_ft_igtk` (a lying access point). `eap_test::password_server`: PEAP first, TTLS on a Nak, user bob@taaj.test.
- **wlan protocol 5** (`idl/wlan.idl`, `make idl`; abi.lock gains wlan 5, nothing older changed): JoinPassword - method, CA certificates and then the password in one `secret` field (the IDL takes one rest-of-message field). **wlan**: `PasswordCredentials` (wiped when dropped, the password handed over once), `start_password`, `[wlan] sim radius (NAME): ...` lines, "with fast transition (802.11r)" when joined and "fast transition (802.11r): keys in the reassociation, no 4-way handshake" when roamed, a Status line counting fast roams and handshakes, and the four new simulated access points. **wifi**: `wifi password SSID IDENTITY SERVER CA-FILE peap|ttls-pap|ttls-mschapv2 [shown]`, the password from standard input as a passphrase is, its buffers wiped.
- **`make wifi64-test`** (TheKernel's kernel64/scripts/wifi-test.sh): the steps of the design's boot test, its timeout 480 s to 660 s.

## Bugs

Found by this branch's tests, boots and review, all fixed before the commit:

- **The first boot's one failure was the test's**: wlan says the method as `PEAP-MSCHAPv2`, and the script looked for `(PEAP)`. Everything else in that boot already passed - the PEAP, TTLS-PAP and TTLS-MSCHAPv2 joins, the refusals, both fast roams. The regular expression was corrected.
- **Three mutants survived the first tests** (below): message 3's MDE not compared, FT chosen with no MDE in the beacon, the IGTK not required after a fast roam. Each got a test (`message_3_must_carry_the_association_responses_ft_elements`, `no_mobility_domain_said_no_ft`, `a_fast_roam_without_the_igtk_is_left`). The code was right; the tests had not shown it.
- **The review's findings**:
  - TTLS-PAP's padded password was grown with `resize`, which leaves an unwiped copy of the password in freed memory. The AVP holding it was a temporary and was not wiped. Now each buffer is made at full size and wiped.
  - A failed FT roam start, after the old connection was left, kept the phase Connected with no network. It is now ended as a failure. (This path cannot really be reached: an R0KH-ID is at most 48 bytes.)
  - `Station::is_enterprise` did not count FT-802.1X.
- Not fixed, and said in Not done: a PTK rekey (a new 4-way handshake) after an FT roam, and two interop points of PEAP's inner framing.

## Tests

Host:
- `cd crypto && cargo test --release --features legacy --lib legacy`: 4 passed, all new:
  - `rfc_1320s_md4_suite`.
  - `des_known_answers`: 133457799BBCDFF1 / 0123456789ABCDEF gives 85E813540F0AB405; the weak key's single-bit vector; `spread`.
  - `rfc_2759s_example`: every value of RFC 2759 9.2 - the NT hash, its hash, ChallengeHash, the NT-Response, and "S=407A5589115FD0D6209F510FE9C04566932CDA56", either hex case, a changed byte refused.
  - `passwords_beyond_ascii`.
- `cd wifi && cargo test --release`: 161 passed (24 new):
  - `tunnel::tests`: 5 - AVPs written and read back (cut short, too many, a vendor AVP too short), Result TLVs and domains, PEAP's inner side with the right and a wrong password (the password and its NT hash in no byte sent, asked once), a server that does not know the password found out, TTLS's inner PAP and MSCHAPv2.
  - `tests_tunnel`: 5, end to end against the simulated server over TLS 1.3:
    - every method gives both ends one MSK, the password asked once and in no frame on the air, the server's log as expected;
    - another CA or another server name: Failed with ServerCa/ServerName, the password never asked for, the server's log "TLS refused by the peer" and nothing from inside;
    - a wrong password said as `Why::Password` (an empty one as `NoPassword`, nothing sent);
    - EAP-MSCHAPv2 in the clear, EAP-TLS and GTC answered Nak;
    - a forged EAP-Success before each step dropped.
  - `ft::tests`: 3:
    - the key hierarchy against values computed independently (Python hashlib/hmac from 802.11-2020 12.7.1.7, OpenSSL's CMAC for the MIC), through the AKM as well;
    - MDE/FTE written and read back (a duplicate, cut short, a 5-byte R1KH-ID refused);
    - GTK/IGTK subelements wrapped and unwrapped (a wrong KEK is a MIC failure).
  - `tests_ft`: 11:
    - FT-PSK joined and roamed A to B to A with no second handshake, with and without 802.11w, pings through each;
    - a group rekey after a fast roam;
    - FT-802.1X with PEAP, roamed with no EAP and no handshake at B;
    - no roam out of the mobility domain;
    - an association response without its FTE, or with another MDE, left;
    - an FTE changed on the way ends the handshake;
    - a fast roam left for an SNonce, MDE, MIC, ANonce, wrapped GTK or FTE changed, and for an RSN element offering less or naming another PMKR1Name - never a handshake instead;
    - the access point refusing an unknown PMKR0Name (53) and a changed MIC (55);
    - message 3 with another MDE, FTE or RSNE, or none, a downgrade;
    - a beacon without its MDE joined with PSK, never FT;
    - a fast roam without the IGTK left.
  - Changed: `keys::tests` (AKMs 3 and 4 known).
- `cd wifi && cargo clippy --release --features sim --tests`: nothing in the new code (the warnings left are older code's).
- `cd protocols && cargo test --release`: 54 passed.

Mutants: 14, each applied alone, the crate's tests run, then restored (a script in the session's scratch space). 11 were caught at once. The other 3 were caught after the three tests above were added:

| # | Mutant | Caught by |
|---|---|---|
| 1 | The reassociation response's MIC not checked (station) | `a_fast_roam_that_does_not_check_is_left` |
| 2 | The FT authentication answer's SNonce not checked | the same |
| 3 | A roam to another mobility domain allowed | `no_roam_out_of_the_mobility_domain` |
| 4 | Message 3's MDE not compared | `message_3_must_carry_the_association_responses_ft_elements` (added) |
| 5 | PMK-R1's context with the addresses swapped | `the_key_hierarchy_as_computed_elsewhere` |
| 6 | The response's MIC with sequence 5 | `ft_psk_joins_and_roams_with_no_handshake` and 3 more |
| 7 | EAP-Success believed before the inner method is done | `success_before_the_inner_method_is_not_believed` |
| 8 | The server's MS-CHAPv2 proof not checked | `a_server_that_does_not_know_the_password_is_found_out` |
| 9 | Clear-text EAP-MSCHAPv2 answered instead of Nak | `methods_not_set_are_answered_nak` |
| 10 | A DES S-box entry changed | `rfc_2759s_example` |
| 11 | FT chosen with no MDE in the beacon | `no_mobility_domain_said_no_ft` (added) |
| 12 | The access point not checking the reassociation's MIC | `the_access_point_refuses_what_does_not_check` |
| 13 | The IGTK not required after a fast roam with 802.11w | `a_fast_roam_without_the_igtk_is_left` (added) |
| 14 | An FT association response without its FTE taken | `an_association_without_ft_on_an_ft_network_is_left` |

Boots (the image built with `make iso64 cprogs64 tfstool-rs`, KVM):
- `make wifi64-test`: passed. This is the second run. The first run failed only on the script's own `(PEAP)` pattern; every step after it in that log already worked. The run did all of these:
  - TheTaaJ-peap was refused for another CA, and the server's log says alert 48 and then nothing from inside TLS.
  - A wrong password was refused: the log says "MS-CHAPv2 answer wrong for bob@taaj.test" and wifi says "the network refused the identity or password".
  - Joins with PEAP-MSCHAPv2, TTLS-PAP and TTLS-MSCHAPv2, each with DHCP 192.168.54.20 and pings answered.
  - The FT-802.1X roam a6 to a7: "keys in the reassociation, no 4-way handshake", pings across it, Status "1 roam with no 4-way handshake; 1 4-way handshake this connection".
  - FT-PSK on TheTaaJ-ft: joined with fast transition, DHCP 192.168.55.20, roamed a8 to a9 the same way, pings.
  - No password in the serial or system log, and the password files were removed.
  - Every earlier EAP-TLS, WPA2/WPA3 and roaming step was as before.
- `make quickboot64-test`: passed (the shell in 1.9 s).

## Round 2: staying connected

After the first commit, a review for real networks' availability found that a connection did not last. These are fixed in a second commit:

- **802.1X reauthentication** (the main fix). The station dropped the EAP peer once EAP succeeded. Every EAP-Request after that was dropped too. So on every Enterprise network (EAP-TLS, PEAP, TTLS, with FT or not), the RADIUS server's Session-Timeout reauthentication went unanswered, and the access point sent the station away (eduroam: every 1 to 12 hours).
  - Now the peer stays for the life of the connection. It keeps its pinned CA, server name and credentials, and it is dropped with the connection.
  - A new Request/Identity or Start begins a new exchange: a new TLS tunnel to the same pinned server, the same checks. After EAP-Success the peer forgets the last answer, so a new request with the old identifier is answered afresh. A second Success is not believed.
  - The new MSK gives a new PMK and its 4-way handshake. It runs under the keys in use, the station connected throughout. For FT-802.1X there is a new PMK-R0 and PMK-R1, and the handshake carries the FT elements.
  - Once the pairwise key is installed, EAP packets are taken only under it. An EAP request in the clear is anyone's, and it is dropped and counted (`eap_frames_the_station_drops` again).
  - **The password, for PEAP and TTLS**: wlan's `PasswordCredentials` keeps it for the life of the connection and gives the peer a copy (allocated at its exact size) each time a tunnel to the pinned server is up. The peer wipes its copy once used. The holder wipes the password when the connection ends (`Drop`). It is never printed, logged, put in Debug, or kept at rest.
  - Why keep it rather than ask the wlan client again: the client is `wifi password`, a command that has exited by the first reauthentication hours later, and the user who typed the password is gone. Asking would mean a prompt nobody answers and a dropped connection, or a new IPC path that hands the password across processes again. Keeping it in the one process that already had it, in a holder wiped on drop, is the smaller exposure. keyd keeping it (the item's TWN version 2) is the next step, and stays in Not done.
- **A PTK rekey after an FT roam**: the supplicant made at the reassociation now has `FtExpected` (the RSN element with the current PMKR1Name, the MDE, and the reassociation response's FTE). Its message 2 carries the same three, as 12.7.6.4 and hostapd have them. The simulated access point keeps that FTE for the station, and its message 2 check and message 3 use it.
- **Roam candidates by MDID**: access points of one domain may differ in the MDE's capability bits (FT over the DS). `roam::candidate` now compares the MDID alone. The roam takes the target's own beacon MDE: it goes in the FT authentication and is compared exactly in the target's answers.
- **TTLS**: an AVP not known to the peer with its M flag set ends the exchange (RFC 5281 10.1).
- **An EAP restart within one join** (point 6 of the review): a new Request/Identity or Start while an exchange is under way already began a new one (k218-eap-2's `forget`). With the peer kept, the same holds after success. Nothing more was needed; it is tested by `after_success_a_new_exchange_is_answered_afresh` and the reauthentication tests.
- **The simulation**:
  - `AccessPoint::reauthenticate(sta)`: EAP again under the station's keys, then the new PMK's handshake, its data going on under the old keys until message 4.
  - `rekey_pairwise(sta)`, using `Authenticator::rekey(anonce)`.
  - `with_mde_capability`.
  - Counters `reauthenticated` and `ptk_rekeyed`.
- **Fuzzing**: a new target `wifi_auth` (`tools/fuzz.sh` seeds it).
  - Its first byte picks a whole PEAP, TTLS-PAP or TTLS-MSCHAPv2 exchange between the peer and the server, with `wifi_eap`'s steps between them.
  - With bit 7 set, it feeds the rest to `tunnel::avps`, `result_of`, `ft::Mde::parse`, `Fte::parse` (written again and read back), `read_gtk`/`read_igtk`, and `PeerInner`'s TTLS and PEAP sides.
  - Built with libFuzzer as `tools/fuzz.sh build` does, and run 120 s each with 2 jobs: `wifi_auth` reached 4881 edges, `wifi_eap` 1926, no crashes. (`tools/fuzz.sh build` itself stops at `bt_classic`, another lane's target that no longer compiles against its crate; not touched here.)

Tests added: `a_reauthentication_keeps_the_connection_with_new_keys` (EAP-TLS, PEAP and TTLS-MSCHAPv2, each reauthenticated twice: EAP again, the new PMK's keys installed at both ends, a ping under them; PEAP's password asked for once per tunnel), `a_reauthentication_after_a_fast_roam` (FT-802.1X reauthenticated at A, roamed to B, reauthenticated at B, roamed back to A under the new PMK-R0), `a_ptk_rekey_after_a_fast_roam_keeps_the_connection` (FT-PSK, with and without 802.11w, rekeyed after the first association and after each roam), `a_fast_roam_to_an_mde_with_other_capability_bits`, `roam::tests::one_mobility_domain_by_its_mdid`, `after_success_a_new_exchange_is_answered_afresh`, and the TTLS M-flag case in `ttls_inner_pap_and_mschapv2`. `cd wifi && cargo test --release`: 167 passed.

Mutants of round 2, each applied alone then restored. All 9 were caught; the one that survived at first now has a test:

| # | Mutant | Caught by |
|---|---|---|
| 1 | The EAP peer dropped after success (no reauthentication) | `a_reauthentication_keeps_the_connection_with_new_keys`, `a_reauthentication_after_a_fast_roam` |
| 2 | The rekey supplicant after an FT roam without `FtExpected` | `a_ptk_rekey_after_a_fast_roam_keeps_the_connection` |
| 3 | Message 2 after an FT roam without the FTE | the same |
| 4 | Candidates by the whole MDE | `one_mobility_domain_by_its_mdid` |
| 5 | The FT state keeping the old access point's MDE | `a_fast_roam_to_an_mde_with_other_capability_bits` |
| 6 | An unknown mandatory TTLS AVP passed over | `ttls_inner_pap_and_mschapv2` |
| 7 | EAP in the clear taken once keyed | `eap_frames_the_station_drops` |
| 8 | The last answer kept across a success | `after_success_a_new_exchange_is_answered_afresh` (added; it survived before) |
| 9 | The peer not moved along on an FT roam | `a_reauthentication_after_a_fast_roam` |

Boots after round 2, on the image rebuilt with it: `make wifi64-test` passed (every step above as before: PEAP, TTLS-PAP and TTLS-MSCHAPv2, the wrong-CA and wrong-password refusals, both fast roams, no password in the logs); `make quickboot64-test` passed (shell in 1.3 s).

## Round 3: what a re-review of round 2 found

A third commit fixes these:

- **EAPOL in a group frame (a real bug)**: round 2's check counted a frame as protected when it was opened under the GTK, and every station of the network has the GTK. Another station could send a group frame in the access point's name (addr2 the BSSID, FROM_DS) with an EAP-Failure, and every station would leave. A Request/Identity or Start would force reauthentications.
  - Now EAPOL is taken only unicast to this station: a group-addressed EAPOL frame of any type is dropped, and an EAP packet once keyed must come under the pairwise key.
  - EAPOL-Key frames in the clear stay as they were: a message 3 sent again in the clear when message 4 was lost, which their own MIC judges.
  - The first drop is said once: `Station::take_notice`, printed by wlan as a `[wlan]` line. If a real access point sends one this way, it shows.
  - Test: `eapol_to_the_group_is_dropped`.
- **Message 3's FTE after FT**: the station compared the whole FTE with its (re)association response's. hostapd writes it one of two ways:
  - it copies the response's FTE when it kept it (`sm->assoc_resp_ftie`);
  - otherwise it writes one with the R0KH-ID and R1KH-ID alone (`wpa_write_ftie` with no nonces, a zero MIC, no subelements).
  - The station now checks only what means something there: the RSN element with PMKR1Name and the MDE byte for byte (as wpa_supplicant does), and the FTE's R0KH-ID and R1KH-ID. Message 3's MIC under the new KCK covers the rest.
  - The simulated access point writes it either way (`with_ft_holders_only`), and the PTK rekey and FT reauthentication tests run both.
- **Message 2's FTE**: kept as the (re)association response's FTE. This departs from the re-review's suggestion, on the evidence:
  - wpa_supplicant's `wpa_supplicant_send_2_of_4` appends "MDIE and FTIE from (Re)Association Response" (`sm->assoc_resp_ies`).
  - hostapd's `ft_check_msg_2_of_4` compares message 2's FTE byte for byte with the FTE it sent in that response, when it kept it.
  - An FTE written afresh would be refused by such an AP.
  - The wrapped group keys in it are the ones the response already carried, under the KEK, now inside an EAPOL frame under the pairwise key.
  - Read from a GitHub mirror of hostap (michael-dev/hostapd, about 2019; the official cgit refused automated reads). Partly from summaries of the long files, so worth checking against current hostap.git when a real AP is at hand.
- **No group key installed again**: a 4-way handshake's message 3 carries the group keys in use. A PTK rekey or a reauthentication installed them again, resetting their replay counters (KRACK's group form).
  - `Keys::fresh` now says which of the GTK, IGTK and BIGTK are new, and only those are installed.
  - A reauthentication's new supplicant carries the old one's group keys and replay counter (`Supplicant::carrying`).
  - The simulated access point's reauthentication goes on with its replay counter (`Authenticator::continuing`), as hostapd's one state machine does.
  - Test: `group_keys_are_not_installed_again`. A group frame heard before is still a replay after a reauthentication and after a PTK rekey, and a new one is taken. The simulation's `group_frame` makes such frames.
- **Fuzzing**: after both ends succeed, `wifi_auth` starts a new server's exchange with the same peer once (the reauthentication), and has a seed long enough for it. A run of 180 s with 2 jobs reached 6502 edges (round 2: 4881), no crashes. Not done: fuzzing the station's FT authentication answer and reassociation response handlers (they are reached only through a whole station; the host tests tamper each field instead).

Tests: `cd wifi && cargo test --release` gives 169 passed. Mutants of round 3, each applied alone then restored. All 6 were caught:

| # | Mutant | Caught by |
|---|---|---|
| 1 | EAPOL to the group taken | `eapol_to_the_group_is_dropped` |
| 2 | Group keys in use installed again | `group_keys_are_not_installed_again` |
| 3 | A reauthentication's supplicant not carrying the group keys | the same |
| 4 | Message 3's FTE not checked at all | `message_3_must_carry_the_association_responses_ft_elements` |
| 5 | Message 3's FTE byte for byte again | `a_ptk_rekey_after_a_fast_roam_keeps_the_connection`, `a_reauthentication_after_a_fast_roam` |
| 6 | The access point's reauthentication not going on with its replay counter | three reauthentication tests |

Boots after round 3, on the image rebuilt with it: `make wifi64-test` passed (every step as before, and no `[wlan]` drop notice in its log: nothing in the simulated networks came in a way now dropped); `make quickboot64-test` passed (shell in 1.2 s).

## Not done

- **The card's driver** (AR9271, then Intel's iwlwifi): needs the hardware. Everything here runs against the simulated radio.
- **Enterprise networks kept and joined again**, with the password kept by keyd. Today the password is given with each `wifi password` and is not kept at rest; TWN version 2 is still to come.
- **A reauthentication in the boot test**: the host tests drive it, and wlan has nothing to ask the simulated access point for one (a `wifi sim` request would need a new wlan protocol version).
- **A bad FT answer from someone in between** ends the roam (and the connection) instead of being dropped while the real answer may still come: a denial of service only, as for other pre-association frames.
- **PEAP's inner framing**: two inner messages in one round, and a header-less Identity that looks like an Extensions packet, are not read. Both fail closed. Also left: the anonymous outer identity (the outer identity is the user's), PEAP's crypto binding (cryptobinding TLV), PEAP version 1.
- **FT over the DS, FT-SAE, the SHA-384 AKMs**, WPA3-Enterprise 192-bit, operating channel validation, the R0KH/R1KH protocol between real access points (the simulation shares the R0 key holder).

## Testing note

| Step | What you should see |
|---|---|
| `make wifi64-test` | "wifi64-test passed" |
| In a boot, `wifi sim signal TheTaaJ-peap -45`, then `wifi password TheTaaJ-peap bob@taaj.test taaj.test /etc/wifi/eap-ca.pem peap` and the password `taaj-radius-test` | `[wlan] sim radius (TheTaaJ-peap): MS-CHAPv2 answer checked for bob@taaj.test`, then "joined TheTaaJ-peap ... with fast transition (802.11r)" |
| The same with another CA file | "refused: the network's server certificate is not signed by the CA pinned for it", and the server's log has no "inner identity" line |
| `wifi sim signal` to make the second access point stronger, then `wifi status` | "roamed to ... fast transition (802.11r): keys in the reassociation, no 4-way handshake"; Status "1 roam with no 4-way handshake" |
| `cd wifi && cargo test --release` | 169 passed |

Reviewed: the whole diff (`git diff --cached`) by me, and by an independent read-only reviewer looking for certificate gating, FT downgrade, credentials leaked, panics on input and the key derivations. It found the TTLS-PAP buffers that left a copy of the password (fixed), the failed roam start left as Connected (fixed), `is_enterprise` without FT-802.1X (fixed), and the PTK rekey after an FT roam and the inner framing points (in Not done). It found nothing in the certificate checks: the password is asked for only once TLS is connected to the pinned CA and name, and EAP-Success is believed only after the inner method. It also found nothing in the FT downgrade paths: no plain roam or handshake instead of FT, and every reassociation field and the MIC are checked before a key is installed. Round 2 (the coordinator's availability review of the first commit) was then reviewed by me over its whole diff: the kept peer is dropped with the connection; the password holder is wiped on drop, and each copy given is wiped by the peer; EAP in the clear is not taken once keyed; a reauthentication's handshake keeps the old keys until message 4 at both ends. Round 3 (the coordinator's re-review of round 2) was reviewed by me over its whole diff too: EAPOL is taken only unicast to this station; message 3's FTE is checked for its key holders, the RSN element and MDE still exactly; group keys in use are never installed again; message 2's FTE was kept as wpa_supplicant sends it, against the re-review's suggestion, with the evidence above.
