# cargo fetches crates over HTTPS on AArch64 TheTaaJ too (k261-arm-1: K261)

*Journal entry · k261-arm-1, written on TheJat-WSL, 2026-12-25. K261's leftover from k261-tls-1 (journal NNN-k261-tls-1, "Not done": "cargo for AArch64 not rebuilt with the backend; no AArch64 HTTPS boot"). Branch `k261-arm-1`, on `k261-tls-1` daef11d9a (pushed, unmerged). Repos: TheTaaJ only (no kernel change).*

## What was there first (no rework)

- k261-tls-1: curl's TLS on TheTaaJ is a vtls backend over the C library's `taaj/tls.h` (`ports/cargo/curl-taaj-tls.c`), compiled into curl-sys for every `-taaj` target by `ports/cargo/cargo-taaj.patch`; `tools/build-cargo.sh OUT ARCH` already copies the backend into the tree for either architecture, and the C library (with `taaj/tls.h`) is the same for both. So nothing in the code was x86_64-only: AArch64's cargo had only not been built again, and `tools/cargo-https-test.sh` took only `host` or `x86_64`.
- The AArch64 cargo boots: `aarch64-cargo-test` (cargo-1, rustc-aarch64-1) and `aarch64-cargo-mirror-test` (cargo-mirror-1), both under TCG.
- AArch64 on the network in a boot: lldb-native-test.sh's virtio-net card in memory (`virtio-net-device`; aarch64-boot.sh gives no card by itself).

## Why

K261 is cargo on TheTaaJ, on both architectures it runs on; crates.io over HTTPS was checked on x86_64 only.

## Design

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The test | The same script, `tools/cargo-https-test.sh`, with ARCH `aarch64`: the same registry, CA, projects and checks; the boot as cargo-mirror-test.sh's AArch64 boot (aarch64-boot.sh, the disk in memory, 2 CPUs, SLOTS=3) plus lldb-native-test.sh's card; the typed steps waited on longer (TCG), a 1500 s limit | A second script for AArch64: the checks would drift apart |
| The target | `make aarch64-cargo-https-test`, as aarch64-cargo-mirror-test is to cargo64-mirror-test (cargo-aarch64, rustc-aarch64, AArch64's lld; the disk signed for cargo and rustc, so the shell gives cargo its manifest's `net`) | - |

## What changed

- `tools/cargo-https-test.sh`: ARCH `aarch64` (its wait, the AArch64 boot with a `virtio-net-device` card); its head says so.
- `Makefile`: `aarch64-cargo-https-test` (with its comment).
- Notes: K261's row, who-does-what.

## Bugs

None found: the first AArch64 boot passed, every check.

## How I checked it

- `strings` on the new AArch64 cargo: the backend's "taaj-tls" is in it.
- **`aarch64-cargo-https-test`** (TCG): **passed** on the first run - `cargo fetch`: config.json and the two index files from index.taaj.test, both `.crate` files from static.taaj.test ("Downloaded 2 crates (15.7KiB) in 0.42s"); `cargo build --offline` compiled itoa, taaj-greet and app ("Finished ... in 17.08s"), and app said "greet: 2 crates fetched over HTTPS" and "itoa: 18446744073709551615"; /wrong: `[60] ... (TLS: the server's certificate was refused: a certificate that is not good, or not for this name)`, 101, the server logged `TLS-FAILED SSLV3_ALERT_BAD_CERTIFICATE` and no request under that name; /other: `(TLS: the server's certificate was refused: a certificate signed by no one trusted)`, 101, `TLS-FAILED TLSV1_ALERT_UNKNOWN_CA`; /pem resolved with the CA from `http.cainfo`. Cargo.lock has both crates' checksums.
- The existing AArch64 cargo boots and x86_64: see the testing note.

## Not done

- **proc-macros** (K216 step 7, MaK-WSL's shared-library rustc): as in k261-tls-1.
- **git over HTTPS**: as in k261-tls-1.
- **crates.io itself from AArch64 TheTaaJ**: as on x86_64, not in a test (no internet in tests); the same code was checked against the real crates.io from the host in k261-tls-1.

## The goals

Reliable: the same HTTPS checks on both architectures cargo runs on, from one script. Secure: AArch64's cargo checks certificates as x86_64's does (the same backend, the same refusals seen).

## Testing note

TheJat-WSL, the boots under the shared boot slots; this branch's kernel, user programs, C library, ISO, and both cargos built here (`tools/build-cargo.sh`, through `make cargo-aarch64` and `make cargo64`: the trees from fix10's build/cargo-aarch64 and build/cargo copied first; the std stamps differed, so every crate built for the target was compiled again, 2-3 minutes each); fix10's rustc 1.100.0 release (stage 1, std for both targets, the AArch64 and x86_64 rustc for TheTaaJ) and its lld for both read, not written; libc++ for AArch64 built here.

- **`aarch64-cargo-https-test`**: passed (above).
- **`aarch64-cargo-test`** with the new AArch64 cargo: passed (built offline, ran, nothing built again; after an edit incremental 18.83 s against 103 s in full; cargo test).
- **`aarch64-cargo-mirror-test`** with the new AArch64 cargo: passed (6 crates from the local mirror, the build script run on aarch64-unknown-taaj; cargo tree, cargo test).
- **`cargo64-https-test`** (x86_64, KVM): passed - x86_64 unchanged.
- **`quickboot64-test`**: passed (the shell in 1.421 s).
- **Host**: `tools/ready-check.py` ready. No .service or .manifest change.

Not run: the night's full test.
