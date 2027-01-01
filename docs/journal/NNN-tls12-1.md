# tls12-1: TLS 1.2 (the safe subset) and ALPN in the tls crate, opt-in, and in taaj/tls.h for WebKit's GIO TLS backend

*Journal entry · TheJat-WSL, 2027-01-01. On main fab70a843. TheTaaJ: tls (tls12.rs new; lib.rs, keys.rs, c.rs, tests12.rs new, tests/openssl12.rs new, tests/c.rs), crypto (Suite::sha384, hmac_sha384), libc (tls_trust.rs, include/taaj/tls.h), wifi (eap.rs: one match arm), user (tlsget.rs, tlsserve.rs), fuzz (bin/tls.rs), tools/fuzz.sh, ports/cargo/curl-taaj-tls-host.c, docs/design/tls12.md new, documentation/14. TheKernel: kernel64/scripts/tls-test.sh, tcp-test.sh.*

## Why

WebKit's network process will reach the web through a GIO TLS backend over `taaj/tls.h` (the WebKit design, section 9, decision 2): "TLS 1.2 and ALPN are added to `tls` first. No certificate exceptions, ever." Many sites still speak only TLS 1.2. libsoup needs ALPN to speak HTTP/2 ("h2", "http/1.1"), and GIO's `peer-certificate` needs the server's chain. `tls` spoke TLS 1.3 alone.

The design came first, as docs/design/tls12.md, and was reviewed clean in two rounds before any code. Its decisions, accepted:
- TLS 1.2 is opt-in, through the options constructors;
- TLS 1.3 is always offered, so the downgrade sentinel is always checked;
- the C options are given at creation (`struct taaj_tls_options`, its size first), not by setters;
- no P-384 ECDHE for now (recorded as a known loss);
- at most 4 warnings in a row;
- the GCM wear-out counted in AES blocks.

## What changed

### 1. TLS 1.2, the safe subset (tls/src/tls12.rs, lib.rs, keys.rs)

- **Opt-in.** `Connection::client`, `client_with_identity`, `server` and `server_asking_client` speak TLS 1.3 alone, exactly as before. With `tls12` false and no ALPN, the ClientHello is byte for byte the old one. `client_with_options` and `server_with_options` take `ClientOptions` and `ServerOptions` (`tls12`, `alpn`). The wifi crate's EAP methods need 1.3's exporter; `export` and the EAP key calls on a 1.2 connection say `Error::Unsupported`.
- **Downgrade.** The client always offers 1.3. A 1.2 ServerHello ending in `DOWNGRD\x01` or `\x00` is refused (RFC 8446 4.1.3). Our server sets the sentinel. TLS_FALLBACK_SCSV is inappropriate_fallback. A 1.2 ServerHello after a HelloRetryRequest is refused.
- **What 1.2 speaks.**
  - Key exchange: ECDHE only, X25519 or P-256.
  - Suites: six AEAD ones, ECDHE_ECDSA and ECDHE_RSA with AES-128-GCM, AES-256-GCM (SHA-384) and ChaCha20-Poly1305.
  - Required: the extended master secret (RFC 7627) and the renegotiation indication (RFC 5746).
  - Never: CBC, RSA key transport, DHE, SHA-1 or MD5 signatures, compression, resumption.
  - Renegotiation: refused with a warning no_renegotiation (none after close_notify).
  - ChangeCipherSpec: taken in one state a side only (CVE-2014-0224's early CCS), never with handshake bytes waiting.
  - Our server: ECDHE_ECDSA only (P-256 or Ed25519 keys); `tls` has no RSA signing.
- **Records.** GCM's explicit nonce is the sequence number; ChaCha20-Poly1305's nonce is the IV XOR it. After the read side switches, every record is opened, and a record in the clear is bad_record_mac. 1.2 has no KeyUpdate: an AES-GCM key that has sealed 2^34 AES blocks (each record counted as ceil(length / 16) + 1) sends close_notify and refuses writes (`worn_out()`). Reading goes on.
- **ALPN** (RFC 7301), in both versions. It is answered in the 1.2 ServerHello or the 1.3 EncryptedExtensions, with exactly one name, one that was offered. The server picks by its own preference; no name in common is no_application_protocol.
- **Read back, once connected:** `version()`, `suite_name()` (IANA), `alpn()`, `peer_certificates()` (the chain as sent, which checked).
- **Alerts.** A warning unrecognized_name (misconfigured servers) or user_canceled in 1.2 is passed over, at most 4 in a row. A client that offered 1.2 passes unrecognized_name over in front of its first ServerHello too (review rounds 1 and 2).
- `crypto::Suite` gained `sha384` and `hmac_sha384`, provided from `crypto`'s own, with known answers.

### 2. taaj/tls.h (tls/src/c.rs, libc/src/tls_trust.rs, libc/include/taaj/tls.h)

- `struct taaj_tls_options { size_t size; int min_version; const char *const *alpn; size_t alpn_count; }`, given at creation to `taaj_tls_client_options` (libc: the clock and the kernel's random bytes) or `taaj_tls_client_options_with` (tests).
  - The size must be at least this version's, and at most 4096.
  - Bytes past the fields this library knows must be zero (a later field asked for is refused, never ignored). Fields are only added at the end.
  - `min_version`: 0 or TAAJ_TLS_1_3, TLS 1.3 alone; TAAJ_TLS_1_2, 1.2 as well. Nothing else.
  - ALPN names: 1 to 255 bytes, none twice. They are copied at creation. A count larger than the list can hold is refused before any pointer is read.
  - NULL options give the old client. `taaj_tls_client` and `taaj_tls_client_with` pass NULL.
- `taaj_tls_version`, `taaj_tls_cipher_name`, `taaj_tls_alpn`, `taaj_tls_peer_certificate_count` and `taaj_tls_peer_certificate` answer once connected. What they hand out is kept from that moment until `taaj_tls_free`, whatever happens to the connection after.
- A worn-out key's words (static) are in `taaj_tls_error`; a fault after them is said in their place.
- Nothing skips or loosens the certificate check, in either version.
- The curl host shim (ports/cargo/curl-taaj-tls-host.c) has `taaj_tls_client_options` too, for curl's opt-in.

### 3. Programs, fuzzing, boots

- `tlsget` offers 1.2 beside 1.3 and says `tlsget: TLS 1.x with NAME, SUITE; its certificate checked`, the suite by its IANA name (it printed `Aes128Gcm` before). `tlsserve` takes 1.2 and says `served a page over TLS 1.x`.
- `connect.rs` (browse, git-remote-https), NetSurf's fetcher and curl's backend are unchanged: TLS 1.3. Each opting in is a one-line follow-up for its owner.
- fuzz/src/bin/tls.rs has five new choosers (6-10):
  - a peer of a client offering 1.2, and of a server taking it, from their first bytes;
  - a 1.2 client after a good ServerHello, Certificate and ServerKeyExchange made in the harness;
  - records after whole good 1.2 handshakes, each way, sealed under the 1.2 keys.
  - tools/fuzz.sh seeds each.
- tls-test.sh (TheKernel):
  - tlsget to `openssl s_server -tls1_2` with the ECDSA and the RSA chains;
  - `openssl s_client -tls1_2` to tlsserve, which now serves three connections.
- tcp-test.sh reads tlsget's new suite names.

## Known loss

No P-384 ECDHE. RFC 8422 5.3 ties a 1.2 ECDSA certificate's curve to the client's groups, so a 1.2-only server whose only certificate is P-384 ECDSA will not choose a suite for us. It is added when `crypto` has P-384 ECDH with point checks.

## Bugs

Found by the two independent review rounds and fixed on the branch:
1. A warning unrecognized_name sent in front of the ServerHello, as OpenSSL 1.0-era misconfigured servers do, ended the handshake, because the 1.2 pass-over only applied once 1.2 was chosen. A client that offered 1.2 now passes it over there too, at most 4 in a row (test `unrecognized_name_in_front_of_the_server_hello`).
2. A HelloRequest after our close_notify was answered with a sealed no_renegotiation warning, a record after close_notify (RFC 5246 7.2.1). Now nothing is sent.
3. `taaj_tls_error`'s worn-out words were kept in the connection's message buffer, so a real fault after them (reading goes on) could not be said. The words are now a static string, and a fault takes their place without freeing anything a program may hold.
4. An `alpn_count` larger than any ALPN list reached `slice::from_raw_parts` before a bound; it is now refused first.

## Tests (only what ran)

On TheJat-WSL, 2027-01-01:
- `cd tls && cargo test --release` with no features (ours), `--features audited` (ours, Audited, Chosen) and `--features audited,c`; and `cargo test --features audited,c` (debug). All pass: 67 unit tests (18 of them TLS 1.2, one of them the C calls over 1.2 in memory), 9 of the C calls (options refused, ClientHello unchanged, 1.3 with ALPN, 1.2 against `openssl s_server -tls1_2`), 4 TLS 1.2 interop with OpenSSL 3.5.5 both ways (all six suites, X25519 and P-256, ALPN, refused CBC/RSA-kex/no-EMS servers, fallback SCSV), and the 1.3 and client-auth interop unchanged.
- `cd crypto && cargo test --release --features c,audited`; `cd wifi && cargo test --release` (169).
- clippy's SAFETY lints over `tls --lib --features c` (tools/unsafe-check.sh's).
- The tls fuzz target from the 1.2 seeds: 12 minutes (-fork=2), about 1.1 million inputs, coverage 3520, no crash; then 6 minutes more on the final library, about 0.6 million inputs, no crash.
- tls64-test, passed:
  - tlsget: three 1.3 connections, one refused chain, then `TLS 1.2 with taaj.test, TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256` and `TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256`;
  - tlsserve: two pages over 1.3 and one over 1.2 (s_client: `New, TLSv1.2, Cipher is ECDHE-ECDSA-AES128-GCM-SHA256`, verified).
- aarch64-tls-test, passed: the same five tlsget lines and three tlsserve pages (two 1.3, one 1.2), ML-KEM on the Neon build.
- tcp64-test (tlsget's new suite name read), browse64-test (`connect.rs`, 1.3), githttp64-test (git-remote-https, 1.3, refused names and CAs still refused), netsurf-web64-test (NetSurf over `taaj/tls.h`, 1.3, a certificate for another name refused): all passed.
- Not run: tools/curl-taaj-tls-test.sh (curl-taaj-tls-host-test) needs the patched curl tree that tools/build-cargo.sh makes, and none exists on this machine. curl's backend calls `taaj_tls_client`, whose ClientHello tests/c.rs checks is unchanged byte for byte.
- Two independent review rounds with security explicit (state machine, records, nonces, downgrade, ALPN, the C API's memory safety). Round 1, two reviewers: no must-fix; its should-fix and nits are Bugs 1-4. Round 2: no must-fix or should-fix; its nit (the pass-over after a HelloRetryRequest) was fixed. Two nits were left on purpose:
  - if one `taaj_tls_receive` buffer holds the server's last flight and then a broken record, `taaj_tls_connected` never says 1 and nothing of what was agreed is kept. This is what the header says.
  - no_renegotiation warnings are not counted against the 2^34-block bound. Passing it would take about 2^32 HelloRequests from the authenticated peer itself.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | 1.2 only for a caller that asks, only ECDHE with AEAD suites, the extended master secret and renegotiation indication required, the downgrade sentinel always checked, the same certificate check; no verify-skip in the C API; reviewed twice with security explicit, fuzzed |
| Fast | Nothing changes for 1.3 callers; 1.2 is as cheap as 1.3's records |
| Reliable | Existing callers' bytes on the wire unchanged (tested); interop with OpenSSL both ways; boots |
| Small kernel | Nothing in the kernel |

## Testing note

This branch's final build, on TheJat-WSL, 2027-01-01, all passed: tls64-test, aarch64-tls-test, tcp64-test, browse64-test, githttp64-test, netsurf-web64-test; tls's host tests in every variant (`cargo test --features audited,c` is the Makefile's).

For the full test: tls64-test and aarch64-tls-test are the ones that speak TLS 1.2 (they need the host's `openssl` 1.1.1 or later with TLS 1.2 on). A failure at `tlsget did not speak TLS 1.2 to the ... s_server` reads `$LOG.ec-server1_2` or `$LOG.rsa-server1_2` first. tcp64-test now expects the suite's IANA name (`TLS_AES_128_GCM_SHA256`) in tlsget's line, not `Aes128Gcm`. This needs TheKernel's tls12-1 with TheTaaJ's: both scripts read the new line.
