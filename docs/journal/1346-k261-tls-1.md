# cargo fetches crates over HTTPS on TheTaaJ, curl speaking TheTaaJ's own TLS (k261-tls-1: K261)

*Journal entry · k261-tls-1, written on TheJat-WSL, 2026-12-25. K261's row: "Left: proc-macros, crates.io and TLS" - this is crates.io and TLS (proc-macros still wait for MaK-WSL's shared-library rustc, K216 step 7, and are not built here). Branch `k261-tls-1`, on main 831046758. Repos: TheTaaJ only (no kernel change).*

## What was there first (no rework)

- `origin/k261-1` (cargo-mirror-1, journal 1119) and `origin/cargo-curl-1` (journal 1144): **both already merged** into main (`git merge-base --is-ancestor` true for each; `git log origin/main..origin/<branch>` empty). Nothing of either to merge in; K261's row still called cargo-curl-1 "unmerged" - corrected.
- So the base was: cargo 1.100.0 for TheTaaJ with curl 8.21 built **without TLS** (curl-sys with no `ssl` feature), curl's wake-up pair a pipe (cargo-curl-1), a local registry mirror (cargo-mirror-1). With no mirror, cargo went for crates.io and ended with "Unsupported protocol".
- TheTaaJ's TLS: its own `tls` crate (TLS 1.3, X25519 and P-256, RSA and ECDSA chains; tls-2/3/4), the public roots as DER files in /etc/tls (https-roots-1, 898), and since k235-web-1 (1267) a C API in the C library, `taaj/tls.h` - bytes in and bytes out, the certificate always checked - which NetSurf's fetcher uses. No OpenSSL, mbedTLS or rustls on TheTaaJ.

## Why

cargo's registry is crates.io, reached over HTTPS only (index.crates.io's sparse index, static.crates.io's `.crate` files). cargo's HTTP is libcurl, so the piece missing was curl's TLS.

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Whose TLS | TheTaaJ's own, through a new curl **vtls backend** (`ports/cargo/curl-taaj-tls.c`, copied into curl-sys's curl as `lib/vtls/taaj.c`) over the C library's `taaj/tls.h` | OpenSSL or mbedTLS ported (cargo-1 and cmake-2 named this): a second TLS stack and a second set of roots in the system, and OpenSSL's Perl configure for a new system. rustls (curl's rustls backend needs rustls-ffi; a second TLS too). A local HTTPS-to-HTTP gateway service for cargo: cargo would speak plain HTTP to it, certificates checked out of cargo's sight, and every other curl user (CMake) left without |
| The backend's shape | As curl's rustls backend (also bytes in, bytes out): TLS records moved between `taaj_tls_*` and the connection filter below; its own 16 KiB buffer for records taken from the client but not yet sent, so a send never blocks and a record is never cut | Blocking until the socket takes them: curl's multi interface (cargo's downloads) must not block |
| Certificate checking | Always, by `taaj/tls.h` (chain to a trusted root, the time, the name); CURLOPT_SSL_VERIFYPEER or VERIFYHOST turned off is **refused** with "cannot be turned off", not silently ignored | Honouring them: taaj/tls.h has no call that skips the check, by design (k235-web-1) |
| The roots | CURLOPT_CAINFO_BLOB or CAINFO (PEM certificates, or one DER) - cargo's `http.cainfo`; else CAPATH (a directory of `*.der`); else **/etc/tls**, the system's (https-roots-1) | Reading a PEM bundle at a fixed path: TheTaaJ keeps its roots as DER files |
| TLS versions | 1.3 only (what taaj/tls.h speaks); a maximum below 1.3 (`http.ssl-version`) refused | - |
| ALPN, HTTP/2 | None: curl here has no nghttp2; HTTP/1.1, cargo told so by default on TheTaaJ (Bugs 2); `http.multiplexing = true` still asks, and fails | nghttp2 ported: a separate piece of work; HTTP/1.1 is enough for a registry |
| cargo's network | A manifest for cargo (`user/manifests/cargo.manifest`): what `with programs` gives, plus `net`; cargo run **by name** may fetch | A `with net` grant in the shell: a shell change for one program; `with programs cargo` stays offline as before (cargo64-test, cargo64-nomirror-test unchanged) |
| The test's registry | `tools/cargo-https-host.py` on the host: a sparse index and `.crate` downloads as crates.io serves them, from two names (index.taaj.test, static.taaj.test, like index/static.crates.io), TLS 1.3 only, a test CA made each run; the registry itself made by cargo-mirror-1's `tools/cargo-mirror.py` | The real crates.io in a test: the internet in a test |

## What changed

- `ports/cargo/curl-taaj-tls.c` (new): the backend (`Curl_ssl_taaj`, name "taaj", version "taaj-tls"): connect, recv, send, shutdown, close, data_pending, random (getrandom), the roots as above.
- `ports/cargo/cargo-taaj.patch`: curl-sys's build script compiles `vtls/taaj.c` with `USE_TAAJTLS` for `-taaj` targets; `curl_setup.h` counts `USE_TAAJTLS` as TLS (`USE_SSL`); `vtls.c` names `Curl_ssl_taaj`. The Cargo.toml comments say so (no OpenSSL `ssl` feature on TheTaaJ). Everywhere else, cargo as before.
- The same patch: cargo's `http_config` turns multiplexing off on TheTaaJ when curl has no HTTP/2 and the config does not say (Bugs 2).
- `tools/build-cargo.sh`: copies the backend into the tree; the backend is part of the tree's stamp.
- `user/manifests/cargo.manifest` (new), `user/manifests/list.rs`.
- Tests: `tools/cargo-https-test.sh` and `tools/cargo-https-host.py` (new; `make cargo64-https-test`, `make cargo-https-host-test`); `tools/curl-taaj-tls-test.sh`, `ports/cargo/curl-taaj-tls-test.c`, `ports/cargo/curl-taaj-tls-host.c` (new; `make curl-taaj-tls-host-test`).
- Notes: `ports/cargo/UPSTREAM`, the Makefile's cargo comments, `tools/cargo-nomirror-test.sh`'s head, K261's row, who-does-what.

### How cargo is told about a registry on TheTaaJ

crates.io itself needs nothing: with network and /etc/tls's roots, `cargo build` of a project naming `itoa = "1"` goes to `https://index.crates.io/` as anywhere. Another registry (the test's), in `/.cargo/config.toml`:

```toml
[source.crates-io]
replace-with = "taaj-test"
[source.taaj-test]
registry = "sparse+https://index.taaj.test:PORT/"
```

## Bugs

1. **CURLOPT_CAPATH silently ignored** (found by the host test, case `capath`: "no certificate this machine trusts in /etc/tls"). Cause: curl's setopt refuses CAPATH unless the backend says `SSLSUPP_CA_PATH`, and the first version said only `SSLSUPP_CAINFO_BLOB`. Fix: both. Proof: `capath` and the four cases over CAPATH pass; mutant 2 below.
2. **cargo on TheTaaJ asked curl for HTTP/2 and stopped** (the first `cargo64-https-test` boot: `download of config.json failed ... [1] Unsupported protocol`, TLS never reached). Cause: cargo's sparse downloads ask for HTTP/2 when `http.multiplexing` is not set, and treat curl's refusal as fatal everywhere but macOS (`try_old_curl_http2_pipewait!`); TheTaaJ's curl has no nghttp2. The same "[1] Unsupported protocol" was read before as "no TLS" (cargo-mirror-1, cargo-curl-1): it was this. Fix: cargo-taaj.patch, `GlobalContext::http_config` on TheTaaJ - when curl lacks HTTP/2 (`curl::Version::feature_http2`) and the config says nothing, `multiplexing = false` (HTTP/1.1). Proof: the boot before (control) and after, below.
3. **The test server did not see a refused certificate** (cargo-https-host.py, host run). In TLS 1.3 the server's side of the handshake ends before the client checks the certificate, so the client's alert comes at the server's first read, not in its handshake. Fix: a connection that ends with a TLS or socket error before serving a request is logged `TLS-FAILED`.

## How I checked it

- **Host, cargo against the registry** (`make cargo-https-host-test`, rustup's cargo 1.100.0 with its OpenSSL, the CA as CARGO_HTTP_CAINFO): passed - fetch (config.json, two index files, two `.crate`s), build, run; `localhost` refused (not in the leaf), another CA refused, the right CA from `http.cainfo` resolves. This checks the server and its index against cargo itself.
- **Host, the backend itself** (`make curl-taaj-tls-host-test`): the backend compiled into a host build of the same patched curl (CMake, static, no TLS library) over the tls crate's own C names (`tls --features c`, the code in TheTaaJ's C library) and a host shim for the two calls that need the machine (`taaj_tls_trust_load`, `taaj_tls_client`). 21 cases, all pass: backend "taaj" alone; roots from CAPATH, CAINFO, a blob; 2 MiB whole, twice on one connection (NUM_CONNECTS 0 the second time); a 300 KiB POST, and the same with a 4 KiB send buffer and a server reading slowly (sends block: EAGAIN seen 24 times in a probe) - the same length and hash; 2 MiB read with curl's buffer at 1 KiB; four transfers at once through a multi handle; a body ended by close_notify whole; one ended by a TCP close without close_notify refused (CURLE_RECV_ERROR, "close_notify"); wrong name, other CA (CURLE_PEER_FAILED_VERIFICATION with taaj/tls.h's words), no roots, an unreadable CA file (CURLE_SSL_CACERT_BADFILE), VERIFYPEER off, VERIFYHOST off, TLS 1.2 maximum (refused). The server logs a TLS failure and no request for the wrong name.
- **Mutants** (hand, each run through the host test): 12, 9 caught - PEM not decoded, CAPATH ignored, a CA file with nothing read accepted, the certificate fault not told apart (CURLE_SSL_CONNECT_ERROR instead of PEER_FAILED_VERIFICATION), VERIFYPEER off honoured, VERIFYHOST off honoured, TLS 1.2 maximum not refused, a blocked send's bytes forgotten (data sent twice), EOF without close_notify taken as the end. Survived: (a) a partial send counted whole - on Linux's loopback a non-blocking send of at most 16 KiB never came back partial (a probe: 0 partial, 24 EAGAIN), so the line is not reached there; (b) `data_pending` always false and (c) the read loop stopping after one record - curl reads a filter until EAGAIN each time, so neither changes what arrives; both kept as they are, as curl's other backends have them. A first mutant (a fault check after the handshake's flush) survived because it was redundant: the line was taken out.
- **The real crates.io, by hand, from the host** (the network allowed it): the same backend and tls code (the host harness) with Mozilla's roots (`make roots`, 108): `https://index.crates.io/config.json` 200, `/3/s/syn` 660 KB, and `https://static.crates.io/crates/itoa/1.0.18/download` - its sha256 8f42a60c...685682, the release's vendored itoa's own checksum. "TLS 1.3 to index.crates.io, its certificate checked". (wrong.host.badssl.com: the connection reset - that server speaks no TLS 1.3.)
- **Boots**: see the testing note.

## Not done

- **proc-macros** (K216 step 7, MaK-WSL's shared-library rustc): not built, as agreed.
- **AArch64**: cargo for AArch64 not rebuilt with the backend (the same patch builds it); no AArch64 HTTPS boot.
- **git over HTTPS** (git registries, git dependencies): gix still has no HTTP transport (`http-transport-none`), git2 no HTTPS. Sparse registries, crates.io's default, work.
- **crates.io from TheTaaJ itself** in a boot: checked from the host with the same code only (a test must not need the internet); by hand, `make run64` with network: `cargo new x`, `itoa = "1"` in its Cargo.toml, `cargo build`.
- **HTTP/2**: none (no nghttp2), as before.

## The goals

Secure: certificates always checked against the machine's roots, no way to turn checking off; one TLS stack and one set of roots for the system. Reliable: tested without the internet, on the host and on TheTaaJ.

## Testing note

TheJat-WSL, KVM, the boots under the shared boot slots; this branch's ISO (main 831046758 and this branch's manifest), this branch's cargo (`tools/build-cargo.sh build/cargo`: curl-sys, curl and cargo compiled again - the tree from fix10's build/cargo copied first; fix10's rustc 1.100.0 release, std, lld and libc++ read, not written).

- **`cargo64-https-test`, control** (cargo with the backend but without Bugs 2's fix): **failed**, `cargo fetch` ended `download of config.json failed ... [1] Unsupported protocol` - cargo asked for HTTP/2.
- **`cargo64-https-test`, fixed**: every step as it should - `[registry] shell gave cargo: files tmp dev proc packages init net swap imaged`; `cargo fetch`: config.json and two index files from index.taaj.test, both `.crate` files from static.taaj.test ("Downloaded 2 crates (15.7KiB) in 0.13s"); `cargo build --offline` compiled itoa, taaj-greet and app (3.00 s), and app said "greet: 2 crates fetched over HTTPS" and itoa's line; /wrong: `[60] ... (TLS: the server's certificate was refused: a certificate that is not good, or not for this name)`, the server logged `TLS-FAILED SSLV3_ALERT_BAD_CERTIFICATE` and no request under that name; /other: `(TLS: the server's certificate was refused: a certificate signed by no one trusted)`, `TLS-FAILED TLSV1_ALERT_UNKNOWN_CA`; /pem resolved with the CA from `http.cainfo`. The script itself said FAIL there only on its own checks (`^ *Downloaded`: cargo's progress line shares the terminal line); the checks loosened, and run again over that boot's log: all pass. Then the whole `make cargo64-https-test` once more on the final script and cargo: **passed**.
- **`cargo64-nomirror-test`** with this cargo: passed (cargo `with programs` has no network: "download of config.json failed", 101, no panic).
- **`cargo64-test`** with this cargo: passed (offline build, incremental 3.74 s, cargo test).
- **`quickboot64-test`** on this branch's ISO: passed.
- **Host**: `cargo-https-host-test` passed; `curl-taaj-tls-host-test` 21 of 21 (on the final sources); `cd servicefile && cargo test --release` passed (the new manifest); `tools/ready-check.py` ready.

Not run: AArch64 (Not done), the night's full test.
