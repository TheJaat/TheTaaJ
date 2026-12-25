# k218-eap-1 (M7, K218): Enterprise Wi-Fi with EAP-TLS - TLS client certificates and the exporter, the station's EAP peer, AKM 1 and 5, a simulated EAP-TLS server, client keys signing in keyd

*Journal entry · TheJat-WSL, 2026-12-25. K218 (M7), step 4: the Enterprise design of k218-wifi-3's "Not done", built. From k218-wifi-3 (TheTaaJ 045417f82, TheKernel 7661688). TheTaaJ: tls (lib.rs, keys.rs, x509.rs, tests.rs, tests_client_auth.rs and tests/openssl_client_auth.rs new, tests/make-certs.sh, tests/certs: Ed25519 and P-256 client test certificates), wifi (eap.rs and tests_eap.rs new, element.rs, keys.rs, lib.rs, sim.rs, station.rs, tests_station.rs, Cargo.toml), keyring (lib.rs, tests.rs), user (bin/keyd.rs, bin/wlan.rs, bin/wifi.rs, manifests/wifi.manifest), idl/wlan.idl (version 4) and idl/keyring.idl (words; still version 12) with what `make idl` writes from them, fuzz (bin/wifi_eap.rs new, Cargo.toml), tools/fuzz.sh, docs/items/era-15.md and docs/lanes.md (K218's row). TheTaaJ commits c95bb6bfa, d16e57c04, 73634b8ad, 2eabf2807, a10f6c77c, 2811c2bb5 and this entry's. TheKernel `k218-eap-1`: kernel64/scripts/wifi-test.sh (44b72fc).*

## What was there (step 0)

- **K218's row and journals**: k218-sim-1 (entry 1242, merged), k218-wifi-1, -2, -3 (unmerged; this branch's base is k218-wifi-3). k218-wifi-3's "Not done" holds the Enterprise design: `tls` lacked (a) a client certificate and CertificateVerify, its key kept by the keyring; (b) the exporter (RFC 8446 7.5) EAP-TLS's MSK comes from; (c) records handed in rather than a socket. (c) was already there: `tls::Connection` takes bytes (`receive`) and hands bytes out (`take_output`), with no socket of its own - nothing to build.
- **No branch** has EAP, 802.1X, a TLS client certificate or an exporter: nothing is redone. k261-tls-1 (curl's backend) and k235 (NetSurf) use `tls` - unmerged and not changed here; every existing constructor, config and answer of `tls` stays as it was (their tests unchanged, and passing).
- **keyring.wifi** is k218-wifi-1's keyring protocol 12 (unmerged; stack.md's "Renumbering done": protocol 12, keyd's startup handle 9). A new keyring version or keyd handle would have needed asking; neither was needed: keyring.wifi's rules widen within version 12 (no message changed), see the design.
- **Crypto: nothing new.** Ed25519 and ECDSA P-256 signing and checking are `crypto`'s; the exporter is HKDF-Expand-Label (`tls::keys`), widened past one block (EAP-TLS's Key_Material is 128 bytes, four SHA-256 blocks).

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the client's key is | `tls::Signer`, a trait: the scheme and `sign(content)`. `tls::ClientIdentity` is the chain and a boxed signer; `KeySigner` wraps a `ServerKey` for tests and for programs that hold their key. wlan's signer asks keyd: the Ed25519 key `wifi.eap.NAME`, opened on keyring.wifi only when TLS signs, closed after | The key handed to `tls` or to wlan: a wlan bug, or anything that reads its memory, would have it |
| When the key is used | Only in the client's CertificateVerify, which TLS 1.3 sends after the server's certificate, CertificateVerify and Finished checked: a server not the one pinned never has the key used for it (the boot checks keyd is not even asked) | Opening the key at the join: the keyring asked for a rogue access point's handshake |
| Which schemes a client signs with | Ed25519 and ECDSA P-256/SHA-256 (`tls::scheme`), the leaf's key type checked against the signer's scheme when the identity is given; the certificate sent only if the server's CertificateRequest names that scheme, an empty Certificate otherwise (the server decides: certificate_required, 116) | RSA client keys: `crypto` signs no RSA |
| The server asking | `Connection::server_asking_client(config, ClientCheck { anchors, now, required })`: a CertificateRequest after EncryptedExtensions; the client's chain checked to the anchors (`Anchors::check_client`: digitalSignature, clientAuth if the certificate has an EKU), its CertificateVerify, then Finished; `client_certificate()` once connected | A separate server type: the old server unchanged is `server_with(config, None)` |
| The exporter | `Connection::export(label, context, out)` (RFC 8446 7.5: Derive-Secret(exporter_master_secret, label, "") then HKDF-Expand-Label("exporter", Hash(context))); `eap_tls_key_material()` (RFC 9190: `EXPORTER_EAP_TLS_Key_Material`, context 0x0D, 128 bytes: MSK the first 64, EMSK the rest) and `eap_tls_method_id()`. Checked against OpenSSL both ways: its key log's EXPORTER_SECRET, and `-keymatexport` | Only EAP's exporter: curl's and others' channel binding want the general one |
| EAP's peer | `wifi::eap::Peer`: EAPOL-Start (again every 3 s, 3 times), Identity, a Nak to EAP-TLS (13) for any other method, Notification answered, a duplicate request answered with the last answer, EAP-TLS's L/M/S flags with fragments of 1300 bytes each way (an empty response acknowledging each), at most 64 KiB in at most 64 pieces. Success only once TLS is connected and the server's commitment (application data 0x00, RFC 9190 2.5) came under TLS's keys; Failure ends it. Its own TLS errors said for what they are: another CA, another name, the client's key refused, the server's alert | Taking EAP-Success as it comes: it is unauthenticated, and a rogue access point could send one before TLS ends |
| The PMK | The MSK's first 32 bytes; AKM 5 (802.1X with SHA-256: KDF-SHA256, AES-CMAC MICs, descriptor 3) preferred to AKM 1 (PRF-SHA1, HMAC-SHA1, descriptor 2); then the same 4-way handshake. Not roamed (`roam` refuses: a new EAP exchange each time - PMKSA caching for 802.1X is not done) | WPA3-Enterprise 192-bit (AKM 12, GCMP-256): not yet |
| Pinning | `Enterprise::is_pinned`: an identity, CA certificates that read, a server name; `Station::join_enterprise` refuses without them (`Failure::NotPinned`), and there is no "accept any server" setting anywhere | Trust on first use, or the system's web CAs: an Enterprise network's RADIUS certificate is from its own CA; believing any server gives a rogue access point the client's handshake |
| How the settings come | `wifi enterprise SSID IDENTITY SERVER CA-FILE [CHAIN-FILE KEY]`: the files DER or PEM (`wifi::eap::certificates`), read by the `wifi` command with the user's rights (`files.look`, read-only) and sent in wlan protocol 4's JoinEnterprise | wlan reading paths it is given: it would read files for anyone who asks, with its rights. Keeping them in the networks table (TWN version 2): not done here (below) |
| The client key in keyd | keyring.wifi, still protocol 12: Open and WaitUnlocked of the system ring's Ed25519 keys named `wifi.eap.*` (never Make: they come with their certificate, imported on keyring.admin by `keyring import sign wifi.eap.NAME FILE`); such a key answers Sign, Public and Describe alone. Other `wifi.*` names stay sealing keys alone | ECDSA P-256 keys in keyd: a new key kind (a keyring version) - asked first, not taken; the client certificates here are Ed25519, which RADIUS servers on OpenSSL 1.1.1+ take |
| The simulated network | `wifi::sim`'s `AccessPoint::enterprise` with `eap::server`, an EAP-TLS server inside the access point (no RADIUS: the access point is its own authenticator and server, as hostapd's integrated EAP server), its certificates tls/tests/certs' committed test chain (labelled test-only there); wlan's fifth access point TheTaaJ-eap, channel 9, 192.168.53.0/24 behind it | A RADIUS server and protocol: nothing would test more of the station |

## Bugs

1. **The client key was opened before the server was checked.**
   - Evidence: the first wifi64-test boot of the Enterprise joins: for the server of another name, `[wlan] the client certificate's key wifi.eap.ann could not be opened: no key by that name` - keyd was asked during a handshake with a server that was then refused.
   - Cause: wlan's `Credentials::identity` opened the key when TLS's ClientHello was made.
   - Fix: commit 2811c2bb5 - the signer opens the key when TLS signs (after the server's Finished), and closes it after.
   - Proof: boot 2 has no such line; wifi-test.sh now fails if one appears.
2. **wifi-test.sh counted `connected: TheTaaJ-eap` lines** and so took `wifi status`'s line for a second join (boot 1's last check). Fixed in 44b72fc: it counts wlan's `joined TheTaaJ-eap` lines.

## Tests

Host:
- `cd tls && cargo test --features audited`: every test passes - the lib's (48; 11 new in tests_client_auth.rs: Ed25519 and P-256 clients, both ends' exporters equal and differing by label, context and length, NotReady before the handshake, certificate_required, an optional request answered with nothing, a client not asked sending nothing, a forged CertificateVerify, a server-only certificate, an untrusted CA, a missing intermediate, a signer that refuses, identities that cannot be (wrong scheme for the leaf), forged messages, a request naming only schemes the key lacks, HKDF-Expand-Label past one block), tests/openssl.rs (6, unchanged) and tests/openssl_client_auth.rs (3 new): our client with a certificate to `openssl s_server -Verify 1 -verify_return_error` for each suite and X25519MLKEM768, X25519 and P-256, the key log's EXPORTER_SECRET giving the exporter, the Key_Material and the Method-Id computed by hand, and `-keymatexport`; `s_server -client_sigalgs` without Ed25519 ending in certificate_required; `s_client -cert` to our asking server, `-keymatexport` equal to ours.
- `cd wifi && cargo test`: 133 passed (21 new, in tests_eap.rs; tests_station.rs's expectations for 802.1X networks changed): the MSK equal at both ends; fragments both ways; another CA, another name, certificate_required, an optional server; Nak, Notification, a request asked again answered as before; Success refused before the commitment at every step; bad frames and fragment bounds; pinning; a key that cannot sign; a server certificate out of its years; what the server drops; EAP frames after joining dropped; certificate files DER and PEM; the station joining through the simulated access point, refused for each reason, NoAnswer after 3 starts and 30 s, Enterprise and Personal networks not mixed up.
- `cd keyring && cargo test`: 43 passed (2 new, 2 changed): keyring.wifi reaches `wifi.eap.*` signing keys - opened, never made, no other kind - and such a key signs alone.
- `cd protocols && cargo test`, `cd servicefile && cargo test --release` (the manifest): passed.
- `python3 tools/coverage.py wifi`: 97.1% of lines (floor 97; 96.9% before the tests of the key that cannot sign, the expired server, the server's drops and the late EAP frame).
- `python3 tools/coverage.py tls`: 97.8% of lines (floor 96).
- `tools/fuzz.sh run 180 wifi_eap` (the new target: the peer and the server with the fuzzer between them, each frame passed, changed, dropped or made up): 180 s, coverage 3770, corpus 472, no crash.
- `cargo clippy --all-targets --features sim` in wifi: the new code's two warnings (redundant guards) fixed; the rest are older.

Mutants: 21, by a script in the session's scratch space (each applied alone to the tree, the crate's tests run - `--features audited` for the exporter's, which OpenSSL checks - and restored). All 21 caught; 9, 10 and 16 survived at first, and the tests named for them were written then (commit f60aa8fdd):

| # | Mutant | Caught by |
|---|---|---|
| 1 | The server takes a client's CertificateVerify without checking it | `tests::client_auth::clients_a_server_refuses`, `client_messages_a_server_refuses` |
| 2 | A required client certificate not required | `tests::client_auth::no_certificate_for_a_server_that_requires_one` and 1 more |
| 3 | The exporter's second step with another label | `our_client_with_a_certificate_to_s_server`, `s_client_with_a_certificate_to_our_server` (OpenSSL's values) |
| 4 | The exporter's context not hashed | the same |
| 5 | A certificate sent for a scheme the server did not ask for | `s_server_refuses_a_client_with_no_scheme_it_takes` |
| 6 | A server-only certificate taken from a client | `tests::client_auth::clients_a_server_refuses` |
| 7 | HKDF-Expand's blocks without the previous one | `tests::client_auth::expand_label_past_one_block` |
| 8 | EAP-Success taken before the server's commitment | `tests_eap::a_success_without_the_commitment_is_not_believed` |
| 9 | A fragmented message past 64 KiB taken | `tests_eap::fragments_are_counted_and_bounded` (its unlengthed pieces, added) |
| 10 | A request asked again not answered as before | `tests_eap::a_request_again_is_answered_as_before` (added) |
| 11 | Another CA said as another server name | `tests_eap::a_server_not_pinned_is_refused`, `the_station_refuses_what_is_not_pinned_or_not_given` |
| 12 | The PMK from the MSK's second half | `tests_eap::eap_tls_gives_both_sides_one_msk` |
| 13 | An unfinished EAP exchange never timed out | `tests_eap::a_network_that_never_starts_eap` and 1 more |
| 14 | A network joined without its CA pinned | `tests_eap::settings_that_pin_nothing`, `the_station_refuses_what_is_not_pinned_or_not_given` |
| 15 | The server never commits | 6 tests of tests_eap |
| 16 | AKM 1 preferred to AKM 5 | `tests_eap::the_station_joins_an_enterprise_network` (the access point's `last_akm`, added) |
| 17 | A certificate file's DER of another tag taken | `tests_eap::certificate_files_der_and_pem` |
| 18 | Base64's padding not checked | the same |
| 19 | A `wifi.eap.*` sealing key reached on keyring.wifi | `tests::keyring_wifi_answers_its_few_requests_alone`, `keyring_wifi_reaches_client_certificates_signing_keys` |
| 20 | A client certificate's key seals too | `tests::a_client_certificates_key_had_on_keyring_wifi_signs_alone` |
| 21 | A client certificate's key made on keyring.wifi | `tests::keyring_wifi_answers_its_few_requests_alone` |

Boots (one at a time, one boot slot):
- `make wifi64-test`, boot 1: every Enterprise step behaved - refused for another CA (`wifi: refused: the network's server certificate is not signed by the CA pinned for it (another network's server, or a rogue access point)`), for another name (`... not for the server name pinned for it`), without a client certificate (`wifi: the network requires a client certificate, and none it takes was given`); `keyring: imported wifi.eap.ann, a sign key, from /eap.key`; `[wlan] joined TheTaaJ-eap (02:54:61:61:4a:a5) on channel 9, WPA2-Enterprise: the link is up`, 192.168.53.20/24 by DHCP, `2 sent to 192.168.53.1, 2 answered` - then failed on its own count (bug 2), and showed bug 1.
- `make wifi64-test`, boot 2 (2811c2bb5, TheKernel 44b72fc): passed, everything of k218-wifi-1 to -3 as before with four networks scanned (five connected), and no key asked for a server not pinned.
- `make tls64-test` (tlsget and tlsserve on QEMU's network, ML-KEM by mlkem-native): passed - `tls`'s old paths unchanged.
- `make http64-test`: passed.
- `make quickboot64-test`: passed (the shell in 2.016 s).
- tls64, http64 and quickboot64 ran on the tree of f60aa8fdd (TheKernel 44b72fc); what follows is this entry and the K218 row.

## Not done

- **Enterprise networks kept** across boots and joined again by themselves: the networks table (TWN) would need a version 2 with the identity, the CA, the server name and the key's name; wlan's rejoin round forgets an Enterprise network (and the one it replaced). Roaming within an Enterprise network: `roam` refuses (each roam would be a new EAP exchange; PMKSA caching for 802.1X and OKC are not done).
- **ECDSA P-256 client keys in keyd**: `tls` signs with them (tested against OpenSSL), but keyd keeps no such kind - a new key kind and keyring version, to ask for first.
- **PEAP and EAP-TTLS** (MSCHAPv2 needs MD4 and DES, which `crypto` lacks), EAP-TLS over TLS 1.2 (RFC 5216: a different key derivation), WPA3-Enterprise 192-bit (AKM 12, GCMP-256, Suite B).
- **The server certificate's EKU**: checked as `tls` checks any server's (serverAuth if it says); RFC 9190's Enterprise "id-kp-eapOverLAN" is not looked for, and the name is matched against the certificate's DNS names as for HTTPS.
- **A real RADIUS server and real cards**: unchanged (a card's driver: AR9271, then Intel's iwlwifi with its firmware). The EAP exchange is the same over a card; only the simulated access point's integrated server is replaced by the network's.

## The goals

- **Security**: no Enterprise network is joined without its CA and server name pinned; EAP-Success is believed only under TLS's keys; the client's private key stays in keyd and is used only once the server is the one pinned; the certificate files are read with the user's rights, never wlan's.
- **Microkernel**: no kernel change; EAP and TLS run in wlan, signing in keyd, the files read by the `wifi` command.
- **Reliability**: every refusal says which check failed; EAP's fragments, duplicates and timeouts are handled and fuzzed.

## Testing note

Start: `make run64` with the kernel's command line word `wifisim` (a `menu.cfg` entry with it, as `wifi-test.sh` writes one). Put tls/tests/certs' `root.der` on the disk as `/eap-ca.der`, `ec-root.der` as `/eap-other-ca.der`, `ed-client.pem` followed by `intermediate.der` as PEM as `/eap-chain.pem`, and `ed-client.seed` as `/eap.key` (`tfstool put`, as wifi-test.sh does). Then `cd bin`, `keyring unlock < /pass` (or with `shown`), and:

| Type | You should see |
|---|---|
| `wifi scan` | among the networks, `TheTaaJ-eap  02:54:61:61:4a:a5  channel  9 ... WPA2-Enterprise` |
| `wifi enterprise TheTaaJ-eap ann@taaj.test taaj.test /eap-other-ca.der /eap-chain.pem wifi.eap.ann` | `wifi: refused: the network's server certificate is not signed by the CA pinned for it (another network's server, or a rogue access point)` |
| `wifi enterprise TheTaaJ-eap ann@taaj.test other.test /eap-ca.der /eap-chain.pem wifi.eap.ann` | `wifi: refused: the network's server certificate is not for the server name pinned for it` |
| `wifi enterprise TheTaaJ-eap ann@taaj.test taaj.test /eap-ca.der` | `wifi: the network requires a client certificate, and none it takes was given` |
| `keyring import sign wifi.eap.ann /eap.key`, then `rm /eap.key` | `keyring: imported wifi.eap.ann, a sign key, from /eap.key (which can go now)` |
| `wifi enterprise TheTaaJ-eap ann@taaj.test taaj.test /eap-ca.der /eap-chain.pem wifi.eap.ann` | `connected: TheTaaJ-eap ...`; `[wlan] joined TheTaaJ-eap (02:54:61:61:4a:a5) on channel 9, WPA2-Enterprise: the link is up`; `[net] the Wi-Fi station ... is 192.168.53.20/24` |
| `ping 192.168.53.1 2` | `2 sent to 192.168.53.1, 2 answered` |

Automated: `make wifi64-test`.
