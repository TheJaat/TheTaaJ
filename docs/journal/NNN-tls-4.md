# TLS key shares on P-256, and the HelloRetryRequest (tls-4)

*Journal entry #NNN · tls-4, written on TheJat-WSL, 2026-12-11: p256-points-1's Not done, "TLS offers and accepts P-256 key shares". Stacked on tls-3, with p256-points-1 merged in.*

## Why

TheTaaJ's TLS spoke one key exchange, X25519. Nearly every server takes X25519 today, but not all of them do. Some are configured, or certified (FIPS 140), for the NIST curves only. Asked for X25519, such a server answers with a HelloRetryRequest: "send me a share of P-256 instead". Until now our client gave up with handshake_failure at that point, and our server refused a client that offered P-256 alone.

p256-ecdh-1 and p256-points-1 made the pieces: P-256 ECDH, SEC 1's point formats, and a key pair from random bytes. This step puts them into the handshake. A HelloRetryRequest touches the transcript, so it has to be handled exactly as RFC 8446 says, or the Finished messages will not match.

## What it is

- **The client** offers `supported_groups` x25519, then secp256r1. As before, it sends a key share of X25519's only, which is the common default and costs one point.
- **A HelloRetryRequest** (a ServerHello whose random is RFC 8446's fixed `RETRY_RANDOM`) is answered with a second ClientHello (4.1.2, 4.1.4):
  - **The same hello again**: the same random and session id, with only these changes:
    - the key share is one of the group asked for: P-256, 65 bytes, `04 || x || y`;
    - the cookie (extension 44), if the server sent one, is echoed byte for byte.
  - **The transcript** (4.4.1): the first ClientHello is replaced by a synthetic `message_hash` message (type 254) holding its SHA-256, then come the HelloRetryRequest and the second ClientHello.
  - **The ServerHello that follows** must have the HelloRetryRequest's cipher suite and a share of the group asked for.
  - **Refused with an alert**:
    - a second HelloRetryRequest (unexpected_message);
    - one asking for a group not offered, or for X25519, whose share was already sent (illegal_parameter);
    - one that would change nothing: no group and no cookie (illegal_parameter);
    - an empty cookie, or a key_share holding more than the group (decode_error);
    - any other extension (unsupported_extension).
- **The P-256 secret** is made only when a HelloRetryRequest asks for it, by `crypto::p256::keypair`. Its draws are SHA-256(seed || n), from a 32-byte seed that is part of the client's random; `CLIENT_RANDOM` grew from 96 to 128 bytes for it. The seed is wiped once used, or once the ServerHello comes. The `SecretKey` wipes itself when dropped, and it is dropped as soon as the shared secret is made.
- **The peer's P-256 share** must be 65 bytes in the uncompressed form (4.2.8.2). A compressed point, 64 bytes without the 04, another prefix, or a point off the curve is refused with illegal_parameter. The shared secret is the x coordinate (7.4.2).
- **`crypto::Suite::p256_ecdh_uncompressed`** is a provided method: it checks the 04 and calls the suite's `p256_ecdh`. `Ours` overrides it with `p256::ecdh_uncompressed` itself. So the TLS code keeps choosing its suite, and `Audited` (BearSSL) is what `tlsget` and `tlsserve` use for real secrets.
- **The server** takes either group. X25519's share is taken if it came; otherwise P-256's, from a key pair made from the server's 32 random bytes the same way (only one of the two is ever made). A client that supports one of our groups but sent no share of it is still refused with handshake_failure: this server does not send a HelloRetryRequest. A share of a group the client did not list in supported_groups, or two shares of one group, is refused with illegal_parameter (4.2.8).
- **tls-test.sh** (tls64-test and aarch64-tls-test) now exercises both directions on the machine:
  - the host's ECDSA `s_server` takes only P-256 (`-groups P-256`), so the machine's `tlsget` must answer a real HelloRetryRequest;
  - the host's `s_client` sends only a P-256 share to the machine's `tlsserve`, and its "Peer Temp Key: ECDH, prime256v1" is checked;
  - the RSA and P-384 servers still take X25519.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The first ClientHello's shares | X25519's only | Both X25519's and P-256's: a P-256 key pair (a 256-bit ladder) on every connection for the few servers that need it; browsers send one or two shares, and a HelloRetryRequest costs one round trip only when it is needed |
| Where the P-256 secret comes from | SHA-256(seed \|\| n) over a 32-byte seed in `ClientConfig::random` | A callback for random bytes in the connection: the crate takes no I/O and no generator, only bytes given at the start; more raw bytes per draw: `keypair` may need a second draw (about once in 2^32), so the draws have to be a stream |
| `CLIENT_RANDOM` | 128 bytes, always | Drawing the seed only on a retry: the crate cannot ask for randomness mid-handshake; 32 bytes more from the kernel's generator are cheap |
| The point format | Uncompressed only, 65 bytes | Compressed points: RFC 8446 4.2.8.2 allows no other form |
| HelloRetryRequest for X25519 (already shared) | Refused | Answered: 4.1.4 says a client must abort with illegal_parameter |
| A server sending HelloRetryRequest | Not in this step | It needs a stateless cookie (the transcript hash, kept by the client) or state between two hellos; no client tested needs it |
| P-384 key shares | Not in this step | `crypto::p384` (tls-2) is for verifying: it has no SEC 1 parsing of a peer's point with the checks ECDH needs, no key pair, no wiping, no constant-time review, and BearSSL's P-384 is not in `Audited` |
| The message_hash's hash | SHA-256 | The HelloRetryRequest's suite's hash: every suite here is SHA-256's (TLS_AES_256_GCM_SHA384 is not offered) |

## Bugs

### 1. A HelloRetryRequest from OpenSSL was refused as malformed

- **Evidence.** The first run of `our_client_by_group` failed at once: "-groups P-256: Sent(DecodeError)". The unit tests, whose HelloRetryRequests I had built myself, had passed.
- **Cause.** `hello_retry` reads each extension through a `Reader` and checks that nothing is left (`reader.end()`). For supported_versions it read nothing, because the version had already been checked by `server_hello`. So its two bytes, 03 04, were "left over".
- **Fix.** The version's two bytes are read there too.
- **Proof.** `our_client_by_group` passes against `s_server -groups P-256` for both suites, as do the unit tests.

## How I checked it

- **`crypto`, `cargo test --release --features c,audited`**: all pass. New: `p256_ecdh_uncompressed_as_tls_has_it`. For each suite, Wycheproof's 346 uncompressed points (from p256-points-1's file) give its shared secret or are refused as it says. The same point with prefix 02 is refused.
- **`tls`, `cargo test --release`, with and without `audited`**: all pass. New:
  - **`hello_retry_requests`**:
    - the six HelloRetryRequests to refuse (above), each with its alert;
    - one taken: P-256 asked for, with a cookie. The second ClientHello is checked: record version 03 03, the same random, both groups offered, one share of 65 bytes starting 04, the cookie back. Its point is the client's secret times G. The seed is wiped. The transcript is exactly message_hash(SHA-256(ClientHello1)) || HelloRetryRequest || ClientHello2;
    - then a second HelloRetryRequest, refused;
    - ServerHellos after a retry refused: X25519's share, another cipher suite, a point off the curve, x || y without 04, a compressed point;
    - a P-256 share when no retry asked for one.
  - **`a_client_and_a_server_over_p256`**, each suite: a ClientHello with only P-256's share; our server takes it; the handshake completes and data goes both ways. The server refuses a point off the curve, a prefix of 02, a share of a group not in supported_groups, and a hello with none of our groups.
  - **Against OpenSSL 3.5.5** (tests/openssl.rs):
    - `our_client_by_group`, each suite: `s_server -groups` P-256 (a HelloRetryRequest, then P-256), X25519, P-256:X25519 and X25519:P-256. Each handshake completes, which checks the transcript: both Finished messages are MACs over its hash, and OpenSSL computes its own. Then a page is fetched.
    - `openssls_client_to_our_server_by_group`: `s_client -groups` P-256, P-256:X25519 and X25519 to our server. OpenSSL names the group it used, and it is P-256 exactly when P-256 came first.
- **Mutations**, each caught, then undone:
  - allowing a HelloRetryRequest for X25519 fails `hello_retry_requests`;
  - leaving out the message_hash replacement fails `our_client_by_group` with bad_record_mac. OpenSSL's Finished no longer matches, which shows the OpenSSL test checks the transcript.
- **Coverage**: `tools/coverage.py tls` 97.1% (floor 96); crypto 97.5% (floor 97).
- **`make crypto-ct-test`**: passed. Crypto changed by one provided trait method, whose one branch is on the public point's prefix; branches.py: "every branch is one that was read".
- **Boot tests** (tls64 and aarch64-tls, as for tls-3, with P-256 both ways; touched-parts: crypto-ct, boot64, aarch64): see the testing note.

## Not done

- **P-384 (secp384r1) key shares**: see the design table. It needs P-384 ECDH, with point checks, a key pair, wiping and a constant-time review, plus BearSSL's in `Audited`. That is a step like p256-ecdh-1 and p256-points-1 together.
- **A server that sends a HelloRetryRequest**, for a client that supports one of our groups but sent no share of it, or to ask for a cookie.
- **Hybrid post-quantum key exchange** (X25519MLKEM768), which browsers now offer first.
- **The docs book** (chapters 14 and 16) still describes TLS's key exchange as X25519 only. Its HelloRetryRequest rows are quotes of entry 323's decision table, so they stay as they are; the text around them is for the docs lane.

## Testing note

- `cargo test --release --features audited` in tls/ runs the unit tests and the OpenSSL ones (passed over where there is no `openssl`); `--features c,audited` in crypto/.
- `make tls64-test` and `make aarch64-tls-test`: s_client's view of the machine's server is `build/tls64.log.sclient` (and aarch64's); it should say "Peer Temp Key: ECDH, prime256v1".
- Run on TheJat-WSL, 2026-12-11, one at a time under `/tmp/taaj-test64.lock`:
  - tls64-test and aarch64-tls-test passed. On both CPUs s_client said "Verify return code: 0 (ok)" and "Peer Temp Key: ECDH, prime256v1, 256 bits" and got the page, and tlsget's three connections were checked, the ECDSA one after a HelloRetryRequest for P-256;
  - crypto-ct-test passed; boot64-test passed; aarch64-test "all passed";
  - no openssl was left after them.
