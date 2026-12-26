# k218-eap-2 (M7, K218): k218-eap-1 on today's base - keyd signs a TLS 1.3 client CertificateVerify alone, P-256 client keys, the EAP fragments and failure reasons

*Journal entry · TheJat-WSL, 2026-12-26. On `k218-eap-2`: `origin/ecdsa-keyd-1` (f2336efb9: keyd-lock-1, j102-kernel-1 and stack-night-1 6bc4ac3fe, keyring protocol 14), with `origin/stack-night-1` (caa700246, TheKernel cc28ac63) and then `origin/k218-eap-1` (b1e5ae484, TheKernel 44b72fc) merged in. TheTaaJ: keyring (lib.rs, tests.rs), idl/keyring.idl (version 15) with what `make idl` writes from it, protocols/src/tests_keyring.rs, tls (lib.rs, tests_client_auth.rs, tests/make-certs.sh, tests/certs/ec-client.scalar new), wifi (eap.rs, sim.rs, tests_eap.rs), fuzz/src/bin/wifi_eap.rs, user (bin/keyd.rs, bin/wlan.rs). TheKernel `k218-eap-2`: kernel64/scripts/wifi-test.sh. TheBootloader `k218-eap-2`: unchanged (ecdsa-keyd-1's 6fbb513, which has stack-night-1's and k218-eap-1's bootloader in it).*

## What was there (step 0)

- **K218's row** (docs/items/era-15.md) and its journals: k218-sim-1 (merged), k218-wifi-1 to -3 and k218-eap-1 (unmerged). k218-eap-1's journal (NNN-k218-eap-1.md, kept as it is) is this branch's whole design; nothing here redoes it.
- **origin/k218-eap-1** (b1e5ae484) was pushed on 2026-12-25 without a review or a DONE, on a base 561 commits behind. A review found no real bugs, but the weaker points below. Its branch is built on here, not redone: `git log origin/main..origin/k218-eap-1` is its 8 commits, all merged in by this branch.
- **No other branch** has EAP, 802.1X or a TLS client certificate (`git branch -r | grep -i -E 'k218|eap'`: files-heap-1 and heap-coverage-1 match only by name).
- **keyring protocol 14** (ecdsa-keyd-1) brought kind 5, sign-p256: what lets an Enterprise client key be P-256 now. k218-eap-1 had left that out ("a new key kind, to ask for first").

## The merges

1. **origin/stack-night-1 (caa700246)** - one conflict:
   - `user/src/bin/kernels.rs`: ecdsa-keyd-1 (from j102-kernel-1) moved `State` into `taajfs::boot_state`; stack-night-1 changed the old copy (`then`, not `then_some`, so that a corrupt boot.state's non-digit below b'0' does not underflow `left - b'0'`). Resolved: kernels.rs kept as ecdsa-keyd-1 has it, and stack-night-1's fix moved into `taajfs::boot_state::State::parse`.
   - TheKernel: cc28ac63 merged on k218-eap-2 (8473b6cc), no conflict. TheBootloader: stack-night-1's 63a6576 already in ecdsa-keyd-1's.
   - `docs/lanes.md` merged by itself, but with K296's row twice (each side had put it in the crypto lane), which ready-check's lanes-check refuses. Found at this entry's ready-check; stack-night-1's row kept, the other taken out (this entry's commit).
2. **origin/k218-eap-1 (b1e5ae484)** - the expected conflicts:
   - `idl/keyring.idl`: version 14's header words kept, with k218-eap-1's sentence ("Still version 12 ...: keyring.wifi also opens - never makes - ... `wifi.eap.*`") put after version 12's; Open's comment merged by itself. `protocols/src/keyring.rs`, `protocols/include/taaj/keyring.h` and `docs/protocols/keyring.md` written again by `make idl`, not merged by hand.
   - `idl/abi.lock`: both sides' lines kept (HEAD's window, gpu3d, gpu, block, power and keyring 13/14 lines; k218-eap-1's wlan 4 lines).
   - `fuzz/Cargo.toml`: both sides' dependencies (protocols, swapkeep, tpm2; wifi with `sim`).
   - `keyring/src/tests.rs`: merged by itself, both sides' tests kept.
   - TheKernel: 44b72fc merged on k218-eap-2 (2844aa82), no conflict.
   - Kept as they were: keyd's WIFI (u64::MAX - 8) and PINGS (u64::MAX - 9) handles, the `wifi_signer` check at Open, kind 5. Version 14 at the merge, then 15 (below).
   - After the merge, `cd wifi && cargo test` (133) and `cd keyring && cargo test --features audited` (77) passed as they were.

## The fixes

| # | The weak point | Fixed so |
|---|---|---|
| 1 | **Confused deputy, (a).** Any holder of `uses wlan` could have wlan sign, with any `wifi.eap.*` key, the CertificateVerify for a server the caller chose. keyd would sign any bytes with such a key on keyring.wifi. | keyd's Sign with a client certificate's key had on keyring.wifi takes only what a TLS 1.3 client CertificateVerify signs (RFC 8446, 4.4.3): 64 spaces, "TLS 1.3, client CertificateVerify", 0x00, a 32- or 48-byte transcript hash; REFUSED for anything else (`keyring::is_client_certificate_verify`, in `wifi_key_refuses`). The key cannot sign for another protocol (a server's CertificateVerify, an SSH session id, a document), and what it signs is of bounded length. Keyring version 15. |
| 2 | **Confused deputy, (b): the key bound to its network.** | **Not done** (below): it needs a place for each network's pin that the caller cannot write. |
| 3 | **The fragment state.** After a refused piece, `Fragments` kept what had come and the length it said. One spoofed fragment (L of another length) left every later piece of the server's refused until EAP_WAIT. A new EAP-TLS Start reset the pieces only if a new client could be made. | `Fragments::came` forgets the pieces and the length after any refused piece (`forget_incoming`); the server's piece sent again is then taken. `begin` forgets TLS, the commitment and the pieces first, before a client is made. |
| 4 | **The failure reason.** Every internal_error TLS sent was said as `Why::Certificate` ("is the keyring unlocked?"), whatever caused it. A commitment that is not 0x00 ended the join but kept `self.tls`. | `tls::Connection::signer_refused()` (new): true only when the `Signer` refused the CertificateVerify. The peer says `Why::Certificate` for that, and the new `Why::Internal` ("this station's TLS failed with a fault of its own") for any other internal_error. A bad commitment clears `self.tls` and the commitment: a Failure after it is the method's, an EAP-TLS piece after it is dropped. |
| 5 | **P-256 client keys.** wlan's signer was Ed25519 only; keyd refused kind 5 for `wifi.eap.*`. | `keyring::wifi_signs`: kind 2 or 5 for `wifi.eap.*` (`wifi_key_allowed`, keyd's Open check, `wifi_key_refuses`). wlan's `KeydSigner` takes its scheme from the leaf certificate's key (`leaf_scheme`: Ed25519 or P-256; none sent for another). It checks that the opened key is of the matching kind (REFUSED, said, otherwise), and turns keyd's r \|\| s into DER (`crypto::ecdsa::encode_der`). The simulated access point's EAP server also trusts the test ECDSA root for client certificates (`eap_test::CLIENT_EC_CA`), never for itself. `tls/tests/certs/ec-client.scalar`: the test P-256 client's scalar, as `keyring import sign-p256` takes it (make-certs.sh writes it). |
| 6 | **The MSK.** `Msk`'s field was public and its `PartialEq` derived. | The field is private; `pmk()` is the only way out. `PartialEq` compares in constant time (`crypto::ct::equal`); it is kept because `Step` derives `PartialEq` for the tests. Tests make one with `Msk::new` (`cfg(test)`); the fuzz target compares `Msk`s, no longer their bytes. |
| 7 | **The keyring protocol.** keyring.wifi's behaviour changed. | Version 15 per the idl rules: `protocol keyring 15`, its words; `make idl` added `keyring 15` to abi.lock (no message changed, so nothing else moved); `make idl-check` passes; protocols' test says 15. |

## Bugs

None found by this branch's tests or boots beyond the weak points above, which were the review's. One older break turned up, outside this branch's scope: `tools/fuzz.sh build` stops at `fuzz/src/bin/bt_classic.rs` (k219-reconnect-1 gave `bluetooth::classic::Bond` a `class` field the fuzz target does not set). That is the Bluetooth lane's, so it is not fixed here. The wifi_eap target was built alone (`--bin wifi_eap`, fuzz.sh's flags) for its run.

## Tests

Host:
- `cd keyring && cargo test --features audited`: 78 passed (1 new, 3 changed).
  - New: `keyring_wifi_signs_a_client_certificate_verify_alone` - both hash sizes signed with both kinds; refused: other lengths (0, 1, 20, 31, 33, 47, 49, 64), the server's role, 63 spaces, a tab, no zero byte, another role, nothing, the head alone, an SSH session id; a sealing key signs none.
  - Changed: `a_client_certificates_key_had_on_keyring_wifi_signs_alone` (both kinds; Sign of other data refused), `keyring_wifi_reaches_client_certificates_signing_keys` (P-256 yes, derive and hybrid no) and `keyring_wifi_answers_its_few_requests_alone` (Make of kind 5 refused too).
- `cd wifi && cargo test`: 137 passed (4 new):
  - `one_spoofed_fragment_does_not_spoil_the_join`: a spoofed first piece taken, the server's own piece refused, then taken when sent again; Success.
  - `a_new_start_forgets_what_came_before`: a spoofed start and piece, then the server's start; Success.
  - `tls_failures_said_for_what_they_are`: a fake TLS - internal_error said as Internal, a signer's as Certificate, a bad commitment as Tls(10); after each, a Failure is the method's and a piece is dropped.
  - `a_p256_client_certificate_joins`: the committed scalar and the ECDSA chain, the MSKs equal, the server's client certificate ec-client.der.
  - `msk_is_wiped_and_never_shown` also checks the constant-time equality, the second half included.
- `cd tls && cargo test --features audited`: lib 49 (1 new: `a_signer_is_asked_to_sign_the_client_certificate_verify_content_alone` - one signature a handshake, of 4.4.3's content; no refusal said after a good handshake; `clients_a_server_refuses` checks `signer_refused`), tests/openssl.rs 6, tests/openssl_client_auth.rs 3: all pass.
- `cd protocols && cargo test`: 54 passed. `make idl-check`: passed.
- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (the merged kernel): 1188 passed, 3 ignored.
- `cd servicefile && cargo test --release`: 56 and 6 passed (no service or manifest changed).
- The fuzz target wifi_eap, 60 s (fuzz.sh's run, two jobs): coverage 3716, corpus 327, no crash.

Mutants, 13, each applied alone, the crate's tests run, then restored (a script in the session's scratch space). All 13 were caught:

| # | Mutant | Caught by |
|---|---|---|
| 1 | Any length after the head taken | `keyring_wifi_signs_a_client_certificate_verify_alone` |
| 2 | The 64 spaces not checked | the same |
| 3 | The zero byte not checked | the same |
| 4 | The role not checked | the same |
| 5 | keyring.wifi's Sign of any data | the same, `a_client_certificates_key_had_on_keyring_wifi_signs_alone` |
| 6 | `wifi.eap.*` Ed25519 only again | `keyring_wifi_reaches_client_certificates_signing_keys` |
| 7 | A refused piece not forgetting | `one_spoofed_fragment_does_not_spoil_the_join` |
| 8 | A new start not forgetting | `a_new_start_forgets_what_came_before` |
| 9 | Every internal_error said as Certificate | `tls_failures_said_for_what_they_are` |
| 10 | A bad commitment keeping TLS | the same |
| 11 | `signer_refused` never set | `tests::client_auth::clients_a_server_refuses` |
| 12 | The MSK compared by its first half | `msk_is_wiped_and_never_shown` |
| 13 | Internal said as Tls(80) | `tls_failures_said_for_what_they_are` |

Boots (one boot slot, one after another, on the tree of e202177b8 and TheKernel 82963402):
- `make wifi64-test`: passed, first boot. Everything of k218-wifi-1 to -3 and k218-eap-1 as before (the Enterprise refusals for another CA, another name and no certificate; the join with wifi.eap.ann, DHCP and pings). Both joins signed through keyd under the new rule (a CertificateVerify's content alone), so (a) is exercised on the machine. Then the new steps:
  - `[wlan] the client certificate's key wifi.eap.ann could not be used: a sign key, and the certificate's is sign-p256` and `wifi: the client certificate's key could not be used ...` for the P-256 certificate with the Ed25519 key.
  - `[keyd] imported wifi.eap.ec, a sign-p256 key`.
  - `[wlan] joined TheTaaJ-eap (02:54:61:61:4a:a5) on channel 9, WPA2-Enterprise: the link is up` with the P-256 certificate, then `192.168.53.20/24` by DHCP and `2 sent to 192.168.53.1, 2 answered`.
  - Neither key in a log; the key files removed.
- `make keyring64-test` (keycheck, the ring kept across two boots): passed.
- `make tls64-test`, `make http64-test`: passed - tls's other paths unchanged.
- `make quickboot64-test`: passed (the shell in 2.819 s).

## Not done

- **(b) Each `wifi.eap.*` key bound to its network** (the CA and server name stored with it on the admin path, wlan using the stored pin, not the caller's). This needs a place for the pin that a holder of `uses wlan` cannot write, and that does not exist yet. keyd keeps a name and a secret per key: storing a CA and a name beside it is a new ring file record (keyd's format, its migration and keyring.admin's requests for it). In wlan, it is k218-eap-1's own Not done: Enterprise networks kept in the networks table (TWN version 2), configured through a channel only an administrator holds (wlan has one request channel today, the same for every `uses wlan` holder). Either is a redesign larger than this step. Until then, (a) bounds what the key signs: only TLS 1.3 client CertificateVerify content, for a server the caller pinned. Such a holder can still have wlan prove the key's possession to a server of their choosing; who holds `uses wlan` is the boundary (the `wifi` command, a user's).
- **An anonymous outer identity** (RFC 9190's privacy section: `@realm` in EAP-Response/Identity, the real name only inside TLS). Simple in `wifi::eap`, but whether to send it is a network's setting: some RADIUS servers route or authorize by the outer user name. That is a new JoinEnterprise field, so wlan protocol 5, and the `wifi` command's syntax. Not done here.
- **Whoever holds keyring.wifi itself** (wlan; a compromised wlan) can have keyd sign a valid TLS 1.3 client CertificateVerify over any transcript hash, so it could log in as the certificate to the real network's server, or to any TLS 1.3 service that accepts the same certificate. keyd cannot see the transcript, so this is inherent: keyring.wifi is the boundary, and binding a key to its network in wlan (above) would not change it. (The independent review, rated as expected.)
- k218-eap-1's own Not done list stands (kept networks, roaming, PEAP/TTLS, WPA3-Enterprise 192-bit, id-kp-eapOverLAN, real RADIUS and cards).

## Testing note

As k218-eap-1's (its journal), and then, after its join with wifi.eap.ann:

Put tls/tests/certs' `ec-client-chain.pem` on the disk as `/eap-ec-chain.pem` and `ec-client.scalar` as `/eap-ec.key` (`tfstool put`, as wifi-test.sh does).

| Type | You should see |
|---|---|
| `wifi enterprise TheTaaJ-eap ann@taaj.test taaj.test /eap-ca.der /eap-ec-chain.pem wifi.eap.ann` | `[wlan] the client certificate's key wifi.eap.ann could not be used: a sign key, and the certificate's is sign-p256`; `wifi: the client certificate's key could not be used (is the keyring unlocked?)` |
| `keyring import sign-p256 wifi.eap.ec /eap-ec.key`, then `rm /eap-ec.key` | `keyring: imported wifi.eap.ec, a sign-p256 key, from /eap-ec.key (which can go now)` |
| `wifi enterprise TheTaaJ-eap ann@taaj.test taaj.test /eap-ca.der /eap-ec-chain.pem wifi.eap.ec` | `[wlan] joined TheTaaJ-eap (02:54:61:61:4a:a5) on channel 9, WPA2-Enterprise: the link is up`; `[net] the Wi-Fi station ... is 192.168.53.20/24` |
| `ping 192.168.53.1 2` | `2 sent to 192.168.53.1, 2 answered` |

Automated: `make wifi64-test` (its Enterprise steps, the P-256 join included), `make keyring64-test`.

Reviewed: the whole diff of both merges and the fixes, read as a reviewer would.
- keyd: the rule is checked on the key's channel (`use_key`), not only at Open, so a key opened before cannot get around it. keyring.admin's and other channels are unchanged.
- Bounds: `is_client_certificate_verify` subtracts only after checking the length.
- Errors: a key of the wrong kind is closed (dropped) before anything is signed.
- The fragments: forgotten only on a refused piece, never in the middle of a good message.
- No ambient authority added: wlan still reaches keyd only through keyring.wifi.
- No debug output left.
Found: nothing more than the fixes above.
