# TLS 1.2 and ALPN in the `tls` crate (tls12-1)

*Design note · TheJat-WSL, 2027-01-01 (`tls12-1`). WebKit's network process will reach the web through a GIO TLS backend over `taaj/tls.h` (webkit design §9, decision 2): "TLS 1.2 and ALPN are added to `tls` first. No certificate exceptions, ever." Many sites still offer only TLS 1.2; libsoup needs ALPN for HTTP/2 ("h2", "http/1.1"), and GIO's `peer-certificate` needs the server's chain.*

## What is there today

- `tls` speaks TLS 1.3 only (RFC 8446), client and server, bytes in and bytes out: X25519MLKEM768, X25519 and P-256 key shares; TLS_AES_128_GCM_SHA256 and TLS_CHACHA20_POLY1305_SHA256; chains checked by `x509::Anchors` (Ed25519, ECDSA P-256/P-384, RSA 2048-4096); client certificates (k218-eap-1); the exporter.
- Its users: `tlsget`, `tlsserve`, `common/connect.rs` (browse, git-remote-https), the wifi crate's EAP-TLS/TTLS/PEAP (which derive keys with the 1.3 exporter, RFC 9190/9427), and C programs through `taaj/tls.h` (NetSurf, curl's vtls backend for cargo).
- The server's certificate is always checked; `taaj/tls.h` has no call that skips it.

## The rule: TLS 1.2 is opt-in, the safe subset only

TLS 1.2 is **offered only by a caller that asks for it**. `Connection::client` and `client_with_identity`, `Connection::server` and `server_asking_client` keep speaking TLS 1.3 alone, exactly as now. This is on purpose:

- the wifi crate's EAP methods need TLS 1.3's exporter and key schedule: a silent fall to 1.2 would give wrong keys;
- curl's backend lets a user ask for "TLS 1.3 at least" and would be broken by a 1.2 that appears under it;
- every existing test and boot keeps its meaning.

New calls take options: `Connection::client_with_options(config, ClientOptions)` and `Connection::server_with_options(config, ServerOptions)`. Each options struct has `tls12: bool` (offer or accept TLS 1.2 beside 1.3; default false) and `alpn: Vec<Vec<u8>>` (default empty). There is no public way to turn TLS 1.3 off: a client always offers 1.3, so the downgrade sentinel always protects it. (The crate's own unit tests reach a 1.2-only client and server through a crate-private switch, to test the other side; `openssl -tls1_2` plays that part in the interop tests.)

Client certificates stay TLS 1.3-only: `client_with_identity` and `server_asking_client` do not take options. A 1.2 CertificateRequest is answered with an empty Certificate, which RFC 5246 §7.4.6 allows; the server then decides.

## Version negotiation

- **Client.** `legacy_version` 0x0303 and `supported_versions` {0x0304, 0x0303} (with `tls12`), 1.3 first. ServerHello:
  - with `supported_versions`: it must be 0x0304 (any other value, 0x0303 included, is illegal_parameter: RFC 8446 §4.2.1); the 1.3 path as today;
  - without it: `legacy_version` must be 0x0303, else protocol_version; TLS 1.2 - only if `tls12` was asked for (else protocol_version, as today), only as the first ServerHello (after a HelloRetryRequest a 1.2 ServerHello is illegal_parameter), never with `RETRY_RANDOM`;
  - **the downgrade sentinel** (RFC 8446 §4.1.3): a 1.2 ServerHello whose random ends in `44 4F 57 4E 47 52 44 01` or `... 00` is refused with illegal_parameter. The client always offered 1.3, so this check is unconditional.
- **Server.** With `supported_versions` in the ClientHello, only it counts (`legacy_version` ignored, §4.2.1): 0x0304 listed gives 1.3; else 0x0303 listed and `tls12` gives 1.2; else protocol_version. Without the extension, `legacy_version` 0x0303 (or above) and `tls12` gives 1.2; anything else protocol_version. Versions below 1.2 are never spoken.
  - A server that negotiates 1.2 while it could speak 1.3 (always, outside the crate-private test switch) ends its random with `DOWNGRD\x01` (§4.1.3).
  - **TLS_FALLBACK_SCSV** (0x5600, RFC 7507) from a client that did not offer 1.3: inappropriate_fallback (86). Our client never sends it (it never retries with a lower version).

## What TLS 1.2 speaks

| | Allowed | Refused |
|---|---|---|
| Key exchange | ECDHE only: X25519 (preferred), secp256r1 (uncompressed points, 65 bytes). The pre-master secret is X25519's 32-byte result, or P-256's x coordinate (RFC 8422 5.10) | RSA key transport, DHE, static ECDH, PSK; secp384r1 - `crypto` has P-384 verifying only, no ECDH with point checks and no audited P-384 (tls-4's note); X25519MLKEM768 chosen in 1.2 (it is a 1.3 group): illegal_parameter. **A known loss**: RFC 8422 5.3 ties a 1.2 ECDSA certificate's curve to the client's supported_groups, so a 1.2-only server whose only certificate is a P-384 ECDSA one will not pick an ECDHE_ECDSA suite for us (it fails, or uses an RSA certificate if it has one). P-384 ECDH, when built, is added to the list - nothing here changes |
| Cipher suites | TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256 (C02B), TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256 (C02F), TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256 (CCA9), TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256 (CCA8), TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384 (C02C), TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384 (C030), in that order | every CBC, RC4, 3DES, NULL, export, anonymous, non-ECDHE suite: never offered; chosen anyway, illegal_parameter |
| Server signatures (ServerKeyExchange) | ecdsa_secp256r1_sha256 (0403), ecdsa_secp384r1_sha384 (0503) - in 1.2 these name the hash, the curve is the key's: P-256 or P-384 with either; ed25519 (0807, RFC 8422); rsa_pss_rsae_sha256/384/512 (0804-0806); rsa_pkcs1_sha256/384/512 (0401/0501/0601) | SHA-1 and MD5 of any kind, never offered; a scheme not offered, or not of the leaf's key, or not of the suite's kind (ECDSA suites: ECDSA or Ed25519 keys; RSA suites: RSA keys): illegal_parameter. A signature that does not check: decrypt_error |
| Our server signs | ecdsa_secp256r1_sha256 with a P-256 key, ed25519 with an Ed25519 key - the ECDHE_ECDSA suites only | ECDHE_RSA as a server: `tls` has no RSA signing |
| Compression | null only | anything else chosen: illegal_parameter |
| Extended master secret (RFC 7627) | **required**: offered by the client; a ServerHello without it: handshake_failure; a ClientHello without it: handshake_failure | the RFC 5246 master secret |
| Renegotiation indication (RFC 5746) | **required**: the client sends `renegotiation_info` with an empty renegotiated_connection (not the SCSV); a ServerHello must carry it, empty, else handshake_failure. Our server takes the extension or TLS_EMPTY_RENEGOTIATION_INFO_SCSV (00FF), empty, and answers with the empty extension; neither: handshake_failure; non-empty: handshake_failure | renegotiation itself - below |
| Session resumption | none: no session tickets offered, no session ids cached. The client's session id is the random 32 bytes 1.3 sends; a 1.2 ServerHello's session id is not compared with it (some servers echo it on a full handshake), but must be at most 32 bytes (else decode_error). An abbreviated handshake shows itself as a ChangeCipherSpec where the Certificate must come: unexpected_message. Our server sends an empty session id | tickets, ids |
| Other extensions in a 1.2 ServerHello | server_name (empty), extended_master_secret (extension_data empty, else decode_error), renegotiation_info (extension_data exactly `00`, else handshake_failure), application_layer_protocol_negotiation, ec_point_formats (RFC 8422 5.1.2: offered as {uncompressed} with `tls12`; an answer must list uncompressed, else illegal_parameter) - only if offered. A ServerHello with no extensions block at all reads as none: handshake_failure (no extended master secret) | anything else (session_ticket, key_share, supported_versions, pre_shared_key, encrypt_then_mac...): unsupported_extension |
| Heartbeat, truncated HMAC, encrypt-then-MAC, max_fragment_length | not offered | - |

**Renegotiation is refused.** A HelloRequest while connected is answered with a warning no_renegotiation (100), sent at level 1 and without ending the connection, and otherwise ignored (RFC 5246 §7.4.1.1 lets the server decide; most close). A HelloRequest is never put in the transcript. A HelloRequest during the handshake: unexpected_message - stricter than RFC 5246, which says to ignore it; no server does that. Our server, given a ClientHello after its 1.2 handshake, answers the same warning and ignores it (after a 1.3 handshake it stays unexpected_message). We never send HelloRequest.

**Alerts.** close_notify as today; user_canceled as today in 1.3. In a 1.2 connection a warning (level 1) unrecognized_name (112) is passed over - at level 2 it ends the connection - (misconfigured servers send it in their first flight, some in front of their ServerHello, so a client that offered 1.2 passes it over there too; the certificate is still checked for the name), and user_canceled with it; together at most 4 in a row (RFC 5246 gives no limit; CVE-2016-8610's "death alert" flood) - the 5th ends it with unexpected_message; the count goes back to 0 at any record that is not an alert. No no_renegotiation warning is sent after close_notify (RFC 5246 7.2.1). Every other alert, a warning included, ends the connection.

## The TLS 1.2 handshake here

Client: ClientHello → ServerHello, Certificate, ServerKeyExchange, [CertificateRequest], ServerHelloDone → [empty Certificate], ClientKeyExchange, ChangeCipherSpec, Finished → ChangeCipherSpec, Finished.

- **Certificate**: the chain as 1.2 sends it (no context, no per-certificate extensions), checked by the same `Anchors::check` with the same name and time as 1.3. An empty chain is decode_error; a certificate refused ends the connection with the same alert as in 1.3.
- **ServerKeyExchange**: `curve_type` named_curve (3), a group we offered for 1.2 (X25519 or secp256r1), the point (32 bytes; 65 with 04), then the signature over client_random ‖ server_random ‖ params (RFC 8422 §5.4), checked with the leaf's key. Nothing may follow.
- **ClientKeyExchange**: our ephemeral point. The X25519 secret is the one whose share the ClientHello carried (one ephemeral key, used for one exchange, whichever version wins); P-256's from the same seed as the HelloRetryRequest path. An all-zero X25519 result or an invalid P-256 point: illegal_parameter.
- **Secrets** (RFC 5246 §5, §8; RFC 7627 §4): the PRF is P_SHA256 (P_SHA384 for the AES-256 suites). session_hash = Hash(handshake messages through ClientKeyExchange); master_secret = PRF(pre_master, "extended master secret", session_hash)[0..48]; key_block = PRF(master, "key expansion", server_random ‖ client_random): client key, server key, client IV, server IV (AES-GCM: 16 or 32-byte keys, 4-byte salts; ChaCha20-Poly1305: 32-byte keys, 12-byte IVs). Finished verify_data = PRF(master, "client finished" / "server finished", Hash(messages so far))[0..12], compared with `crypto::ct::equal`. The pre-master, master and key block are wiped as soon as they are used; once both Finished check, nothing of the handshake is kept.
- **ChangeCipherSpec** is a real message in 1.2: exactly one byte 01, taken only in one state a side - the client's after its own Finished is sent, the server's after the ClientKeyExchange is handled (the master secret made; CVE-2014-0224's early CCS is the bug this rules out) - and never with handshake bytes waiting (RFC 5246 7.1). It switches the read side to the new keys, with its sequence number 0. Anywhere else - between ServerHello and ServerHelloDone, a second one, before ClientKeyExchange - unexpected_message. Once 1.2 is chosen, 1.3's rule that passes a CCS over (RFC 8446 D.4) never applies; a CCS before the ServerHello is settled is passed over as today, and never counts as 1.2's.
- **Which hash**: every "Hash(...)" above is the suite's PRF hash: SHA-384 for C02C and C030, SHA-256 for the others - the session hash and both Finished. The master secret is 48 bytes, kept apart from 1.3's 32-byte secrets.
- **Message order** (client): Certificate, ServerKeyExchange, then CertificateRequest or ServerHelloDone; after a CertificateRequest, ServerHelloDone. ServerHelloDone's body is empty, else decode_error. A 1.2 CertificateRequest is read whole (certificate_types, supported_signature_algorithms, certificate_authorities), else decode_error.
- **Suites by version**: the 1.2 suites are never offered or taken in 1.3's place and the reverse: a 1.3 ServerHello choosing a 1.2 suite, or a 1.2 one choosing 0x13xx, is illegal_parameter. AES-256-GCM is not offered in 1.3.
- **The ML-KEM key** is dropped (it wipes itself) as soon as a 1.2 ServerHello is taken.

Server: the mirror image, with our key's suite and group chosen by our preference among the client's; a 1.2 ClientHello must offer null compression, an ECDHE_ECDSA suite we have, supported_groups with X25519 or secp256r1, signature_algorithms naming our key's scheme (without it, 1.2 means SHA-1: refused), the extended master secret and the renegotiation indication, and, if it sends ec_point_formats, uncompressed.

## Records

- **AES-GCM** (RFC 5288): nonce = the 4-byte salt from the key block ‖ an 8-byte explicit nonce sent in front of the ciphertext. **Ours is the record's sequence number**: never reused under one key, since the number only rises and a connection cannot wrap it (`u64::MAX` is refused, as in 1.3). The peer's explicit nonce is taken as sent.
- **ChaCha20-Poly1305** (RFC 7905): nonce = the 12-byte IV XOR the sequence number; no explicit part.
- **Additional data**: seq_num (8) ‖ type ‖ 03 03 ‖ plaintext length (2). The record's real type is in the header (1.2 has no inner type); handshake, alert and application data records are all protected once keys are on.
- **Limits**: a protected record longer than 2^14 + 256 is record_overflow before it is opened; a plaintext longer than 2^14, record_overflow after; too short for nonce and tag, bad_record_mac. Empty application data records are taken (1.2 allows them), empty handshake records not.
- **Keys wear out**: 1.2 has no KeyUpdate. RFC 8446 §5.5's AES-GCM bound is about 2^34.5 AES blocks (2^24.5 full records). Each record sealed counts ceil(length / 16) + 1 blocks, so small records (HTTP/2, WebSocket) are counted as what they cost. At 2^34 blocks under one AES-GCM key, close_notify is sent and further writes are refused (`Error::Closed`; `Connection::worn_out()` says why, and `taaj_tls_error`'s words say "a new connection is needed"), but reading goes on until the peer closes: the reply to what was sent is not lost. ChaCha20-Poly1305 has no such limit in practice.
- **Per-version record rules.** 1.3's record rules stay 1.3's: an outer type of application data, the inner type, the size limit for application data only, alerts in the clear during the handshake. In 1.2, once the read side has switched, every record (handshake, alert, application data) is opened with the keys, the size limit applies to all, and a record in the clear - an alert included - is bad_record_mac (it does not open). The incoming header's version is not checked apart; the additional data carries 03 03, so a record sent with another does not open.
- The AEAD's tag is checked inside `crypto` in constant time; a bad tag is bad_record_mac with nothing of the record used.

## ALPN (RFC 7301), in 1.2 and 1.3

- **Client**: `ClientOptions::alpn` - each name 1 to 255 bytes, no duplicates, the list at most 2^16 - 3 bytes encoded; anything else and the connection is not made. Sent only if non-empty. The server's answer - in the 1.2 ServerHello or the 1.3 EncryptedExtensions, only if offered - must hold exactly one name, one we offered; else illegal_parameter (a list that does not parse: decode_error). No answer: no protocol (the application decides; HTTP/1.1 for libsoup).
- **Server**: `ServerOptions::alpn`, its preference list. A client's list that does not parse, is empty, or holds an empty name: decode_error. The first of the server's names that the client offered is chosen and answered (1.2 ServerHello, 1.3 EncryptedExtensions); none in common: no_application_protocol (120). A server with no list ignores the client's.
- **Read back**: `Connection::alpn() -> Option<&[u8]>`, once connected.

## What the API gains

Rust (`tls`):

- `ClientOptions`, `ServerOptions` (`Default`), `client_with_options`, `server_with_options`;
- `version() -> Option<Version>` (`Tls12`, `Tls13`), once connected; `suite_name() -> &'static str`, the IANA name of the suite agreed;
- `alpn()`;
- `peer_certificates() -> &[Vec<u8>]`: a client's view of the server's chain, DER **as the server sent it** (which may hold certificates `Anchors::check` did not need), leaf first, **only once connected** - that is, only a chain that checked (both versions); empty before, and on a server (which has `client_certificate`). The GIO backend builds `peer-certificate` from it and never raises or honours `accept-certificate`; channel binding answers not-implemented until an exporter for 1.2 exists;
- `Alert::InappropriateFallback` (86), `NoRenegotiation` (100), `NoApplicationProtocol` (120); `Error::Unsupported`: `export` and the EAP-TLS calls on a 1.2 connection (RFC 5705's exporter is not built; EAP needs 1.3 anyway).
- `crypto::Suite` gains `sha384` and `hmac_sha384`, provided methods from `crypto`'s own SHA-384 and HMAC in every suite - `Chosen`'s table already takes SHA-2 and HMAC from ours.

C (`taaj/tls.h`):

- **Options at creation** (the review's point: creation stays atomic, existing callers byte-identical, no random bytes kept): `struct taaj_tls_options { size_t size; int min_version; const char *const *alpn; size_t alpn_count; }`, whose first field the caller sets to `sizeof(struct taaj_tls_options)` so that fields can be added later without breaking compiled callers (a size smaller than this version's is refused; later fields a newer caller sets past what this library knows are refused unless zero); `options` may be NULL (today's 1.3 client); the ALPN strings are copied at creation with `TAAJ_TLS_1_2` (0x0303) and `TAAJ_TLS_1_3` (0x0304) for min_version (0 means 1.3); `taaj_tls_client_options(host, trust, options)` (libc: the clock and the kernel's random bytes, as `taaj_tls_client`) and `taaj_tls_client_options_with(host, trust, options, now, random)` for tests. NULL if the options are not ones allowed (a min version other than these; an ALPN name empty, longer than 255 bytes, or twice). There is no maximum below 1.3: no 1.2-only client. GIO's backend knows its ALPN list and versions before `g_tls_connection_handshake`, so a setter after creation is not needed.
- `taaj_tls_alpn(tls)`: the chosen protocol as a string, or NULL; `taaj_tls_version(tls)`: 0x0303, 0x0304, or 0 before it is connected (Rust's `version()` too: once connected); `taaj_tls_cipher_name(tls)`: the suite's IANA name, or NULL before;
- `taaj_tls_peer_certificate_count(tls)` and `taaj_tls_peer_certificate(tls, index, &length)`: the server's chain, DER, leaf first, once connected; NULL and 0 otherwise. Valid until `taaj_tls_free`.
- **Nothing skips or loosens the certificate check**: the same trust, the same `Anchors::check`, the same name and time in both versions. There is still no call to turn it off, and none to accept a refused certificate.

Programs: `tlsget` offers 1.2 (it says "TLS 1.2 with ..." or "TLS 1.3 with ..."), `tlsserve` accepts it (it says which it served). `connect.rs`, NetSurf's fetcher and curl's backend are unchanged (1.3) in this step; each opting in is a one-line follow-up for its owner, curl's with its version range mapped onto `min_version` in `taaj_tls_options`.

## ALPN and 1.3's messages, exactly

- With `tls12` false and no ALPN, the ClientHello is byte for byte today's. `tls12` adds the 1.2 suites, 0x0303 in supported_versions, extended_master_secret, renegotiation_info and ec_point_formats; ALPN adds its extension, in either version.
- In a 1.3 ServerHello, HelloRetryRequest or EncryptedExtensions, extended_master_secret, renegotiation_info and ec_point_formats are illegal_parameter (RFC 8446 4.2: recognised, in the wrong message); ALPN in a 1.3 ServerHello or HelloRetryRequest likewise. ALPN belongs in EncryptedExtensions.
- Our server does not answer ec_point_formats (optional, RFC 8422 5.1.2); one it is sent must list uncompressed, else illegal_parameter.
- Our server, with 1.2 chosen, requires a P-256 key's curve, secp256r1, in the client's supported_groups (RFC 8422 5.3), as well as an ECDHE group.
- All six 1.2 suites are ECDHE with an AEAD: RFC 7540 9.2's rules for HTTP/2 over 1.2 hold, so libsoup may speak h2 on either version.

## Tests

- Known answers: the 1.2 PRF (P_SHA256 and P_SHA384 against the vectors posted to the IETF TLS list in 2009, each checked here with `openssl kdf TLS1-PRF`), the extended master secret and the Finished against a handshake recorded here whose values OpenSSL also computes (the interop), record protection for each AEAD with its nonce rule (GCM's explicit nonce is the sequence number; ChaCha's XOR).
- Refused, each with its alert: a server without the extended master secret; without the renegotiation indication; a CBC or RSA-key-transport suite chosen; the downgrade sentinel with 1.3 offered; a 1.2 ServerHello after a HelloRetryRequest; a resumption; renegotiation (HelloRequest connected and mid-handshake, ClientHello to our server after its handshake); a bad Finished; a truncated record; a changed record (bad MAC); a ChangeCipherSpec out of turn or mid-message; an unexpected message; a ServerKeyExchange signature that does not check, or by a scheme not offered, or SHA-1; ALPN answered with a name not offered, or two names; a fallback SCSV; a 1.3 server sending extended_master_secret or renegotiation_info in EncryptedExtensions; a suite of the other version; a CCS right after a 1.2 ServerHello, and a client's CCS before its ClientKeyExchange; a record in the clear after the CCS; a ServerHello with no extensions; warnings: unrecognized_name passed over, the fifth in a row refused. Handshakes with each suite, SHA-384's among them.
- Interop on the host (tests/openssl.rs): our client to `openssl s_server -tls1_2` with each allowed suite (ECDSA and RSA chains), X25519 and P-256, and `-alpn h2,http/1.1`; `openssl s_client -tls1_2` to our server with each ECDSA suite and ALPN; `s_server` offering only CBC suites, only RSA key transport, `-no_ems`, or asking to renegotiate - each refused; the 1.3 tests unchanged.
- Fuzzing: fuzz/src/bin/tls.rs gains choosers for a 1.2 client's and a 1.2 server's peer.
- Boots: tls-test.sh adds `openssl s_server -tls1_2` for `tlsget` and `openssl s_client -tls1_2` to `tlsserve`, on the same boot.
