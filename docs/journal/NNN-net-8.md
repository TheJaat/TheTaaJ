# Sockets that outlive the network service, and TLS 1.3

*Journal entry #NNN · K59 and K37, in a branch (`net-8`) stacked on `taajfs-10`. Written on TheJat-WSL/ci, the night of 2026-12-03 (the user asleep, building the planned items while MaK-WSL's night test ran).*

## Why

- **K59.** When the network service ended - a crash, a restart by `service` - every program's sockets went with it, and each learned so only by its channel closing: EIO from a read, ECONNRESET from a write, nothing that said "the network went away". A server listening on a port had to be started again by hand. K146 (entry 300) gave services a *hold*, and the file service already uses it to keep open files across its restarts. The network service did not use it yet.
- **K37.** Nothing on TheTaaJ could speak to a server that wants TLS, which today is nearly every server. Era 29's crypto (K176, ours; K177, the audited libraries) had all the algorithms TLS 1.3 needs except certificates' RSA and ECDSA. What was missing was the protocol.

## What it is

### K59: what survives, and what is told

- **Each UDP socket and each port listened on** is left in net's hold as it is made: its channel, its port, whether it is IPv6's and - for a listener - how many connections its program has said it will take. That last number is kept again whenever it changes. Each entry is forgotten when the program closes it.
- **A network service started again** takes them all back before its first request, binds each to its port again, and keeps them anew: `[net] taken back from the last one: sockets 2, listeners 1; gone 0`. Its programs never know. Datagrams that came meanwhile are lost, as any network may lose them; a listener's connection is handed over without its program asking again.
- **A connection cannot go on**: what was sent, acknowledged and windowed went with the old process. Its channel closes without a word, and the client library now says what that means:
  - in Rust, `NetError::Unreachable(PeerClosed)`, "no network", from a read or a write - a write first reads what the service may still have said (a failure, the end), so that a connection ended in order still says so;
  - in C, ENETDOWN.
- **init lets go of a service's hold once it gives up on it** (too many ends, or one it could not start again). Before this, the held channels waited for a service that would never come, and so did their clients - for the file service too. A service stopped by `service stop` keeps its hold: it may be started again.
- **`RESTART`** (abi::net 15, net.admin's): the service answers and ends, and init starts another - the test's way to do what a crash does.
- **The card's protocol (abi::nic) is unchanged**, as MaK-WSL's agreement asked to be told.

### K37: the `tls` crate

- **Bytes in, bytes out** (`tls/src/lib.rs`): `Connection::client` or `::server`; `receive` what came, `take_output` what to send, `read` and `write` application data, `close`. No channels, no clock, no randomness of its own - the caller gives it random bytes and the time. So the whole of it runs on the host.
- **What it speaks**:
  - X25519, the one group it offers and accepts;
  - TLS_AES_128_GCM_SHA256 and TLS_CHACHA20_POLY1305_SHA256, a server preferring them in that order;
  - Ed25519 certificates and signatures;
  - KeyUpdate both ways, including one it sends itself before 2^24 records go under one key (the AES-GCM limit, RFC 8446 5.5);
  - NewSessionTicket read and passed over;
  - close_notify, after which nothing more is read.
- **The key schedule** (`keys.rs`) is HKDF over the suite's HMAC-SHA-256. Every secret is wiped when it is no longer needed. A record's number is taken only once the record has opened.
- **Certificates** (`x509.rs`): DER read strictly, refusing:
  - an indefinite or longer-than-needed length, or a tag of more than one byte;
  - another key or signature algorithm, or an unknown critical extension.

  A chain is checked from the leaf to an anchor:
  - every signature and every validity;
  - each issuer a CA, its key usage allowing certificates, its path length kept;
  - the leaf's key usage and extended key usage allowing a server.

  The name is checked as RFC 6125 says: subject alternative names only, a wildcard only as a whole first label, IPv4 addresses as addresses. An anchor may also be the server's own certificate (pinned).
- **Either suite**: `Connection<crypto::Ours>` or `Connection<crypto::Audited>`. `tlsget` uses the audited libraries, as the Era's rule says real secrets must.
- **`tlsget ADDRESS PORT NAME ANCHOR [PATH]`**: an HTTP GET over it, through `taaj::net`.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What survives a restart | Sockets and listeners: a port and a channel is all they are | Connections too: their sequence numbers, windows and unacknowledged bytes would have to be kept as they change, at every segment - a second stack's worth of state in the hold |
| How a lost connection is told | Its channel closed without a word, read as "the network went away" | A STREAM_FAILED from the new service, from held stream channels: a hold message per connection made and ended, for a word the closed channel already says |
| A listener's count of connections wanted | Kept again each time it changes | Not kept: a program that had asked would wait for a connection never handed over |
| The TLS crate's shape | Bytes in and out, no I/O | Over `taaj::net` directly: then neither the host tests nor RFC 8448's trace could drive it |
| Certificates | Ed25519 only, ours checked strictly | RSA and ECDSA now: big-number and P-256 arithmetic, not in either suite; a server with such a certificate is refused with UnsupportedCertificate |
| HelloRetryRequest | Refused (HandshakeFailure) | Answered: the client offers X25519 with its share, so only a cookie could be asked for, and no server tested asks for one |
| A CertificateRequest | Answered with no certificate, as the standard allows | Refused: a server that would go on without one could not be reached |

## Bugs

- **The first test of a changed ServerHello failed on byte 1**, the record's legacy version, and the client was right: RFC 8446 says to ignore it. The test now expects that.
- **A nonce's number was taken before the record was known to open**, in the first version of `Protection::open`. Nothing could go on after such a failure, but a number used is a number used. It is now taken after the record opens.
- **libc said EIO** for a connection whose service went away; it says ENETDOWN now.
- **A review of the crate, by a second reader who had not written it, found these:**
  - **A pinned certificate could sign others.** An anchor was taken as an issuer without being a CA, so the key of a leaf trusted as itself could sign a certificate for any name, and the client took it. This was shown with OpenSSL. An anchor now signs only if it is a CA allowed to sign certificates; a pinned leaf trusts only itself.
  - **EncryptedExtensions were not checked.** An extension the client had not offered, or one that belongs to the hellos, is now refused, as section 4.2 says.
  - **A CertificateRequest's context and its signature list were not checked** (4.3.2).
  - **Records in the clear were allowed 256 bytes too many**: that slack is a protected record's (5.1).
  - **A record of another kind was taken between two pieces of one handshake message** (5.1).
  - Smaller things: an alert in the clear during the handshake now keeps its reason; an explicit version 1 is refused (DER leaves it out); a name with an empty label is not sent.

## How I checked it

- **Host:**
  - `tls`: 29 tests, with ours and with the audited libraries:
    - **RFC 8448's trace, byte for byte**: the key schedule step by step; the server's records given to the client exactly as the RFC lists them, and the client's Finished, application data and close_notify records equal to the RFC's to the last byte;
    - a client and a server of the crate talking: 100 KB, a KeyUpdate asked for, closed each way;
    - by address and by wildcard; eight chains refused, each with its own alert, and the server told; a pinned certificate; the wrong key;
    - every byte of a real ServerHello flipped three ways (never connected, never a panic, but for the legacy version);
    - every byte of a leaf flipped; leaves refused for an unknown critical extension, no names, the wrong key usage, a client's extended key usage, an RSA key;
    - records out of turn, too long, too short; ClientHellos a server must refuse; KeyUpdates that say nothing right; user_canceled then close_notify; the key moved on at 2^24 records.
  - **Against OpenSSL 3.5** (`tests/openssl.rs`):
    - our client to `openssl s_server` with each cipher suite, and with `-verify 1` (a CertificateRequest);
    - `openssl s_client` to our server with each cipher suite, checking our chain to the root and the name (`Verify return code: 0 (ok)`) and the echoed line.
  - Coverage 96.7% (floor 96); clippy clean.
- **Boot tests** (`tcp64-test`, `aarch64-tcp-test`):
  - `tlsget` fetched `openssl s_server`'s page from the host: `TLS 1.3 with taaj.test, Aes128Gcm; its certificate checked`, `HTTP/1.0 200 ok`, closed in order;
  - `netsurvive`, 13 checks on both CPUs: two sockets and a listener kept across a RESTART; both ends of a connection told the network went away, at a read and a write; a datagram each way after; a connection to the same port taken by the same listener without asking again; a line both ways on it.
  - Also boot64 and handles64 (net now has a hold).

## Not done

- **Certificates with RSA or ECDSA keys** - most of the Web's. They need big-number arithmetic (RSA-PSS) and P-256 (ECDSA), in neither suite yet. A new item, after `crypto`.
- **Resumption, 0-RTT, HelloRetryRequest, client certificates, ALPN.**
- **A system trust store**: `tlsget` is given its anchor. Which roots a machine trusts, and where they live, comes with the key service (K182).
- **TLS in libc** (an OpenSSL-like API for C programs): with the trust store.
- **Connections across a restart of net** (see the decisions).

## What I learned

RFC 8448 made the hardest part of TLS the easiest to test. Every secret and every record of a real handshake is written down, so the key schedule and the record layer were right or wrong by comparison, not by argument - and they were right the first time it ran, which is what such a trace is for.

## Testing note

Start: `make run64` with a server on the host: `openssl s_server -www -tls1_3 -accept 4433 -cert tls/tests/certs/leaf.pem -key tls/tests/certs/leaf.key.pem -cert_chain tls/tests/certs/intermediate.pem`, and root.der on the disk (`tfstool put DISK root.der tls/tests/certs/root.der`)

| Type | You should see |
|---|---|
| `tlsget 10.0.2.2 4433 taaj.test root.der` | `tlsget: TLS 1.3 with taaj.test, ...; its certificate checked`, then `HTTP/1.0 200 ok` and OpenSSL's page |
| `tlsget 10.0.2.2 4433 other.test root.der` | `tlsget: refused: a certificate that is not good, or not for this name` |
| `netsurvive` | `[netsurvive] 13 checks, all passed` |

Automated: `cargo test --features audited` in `tls/`; `make tcp64-test`.
