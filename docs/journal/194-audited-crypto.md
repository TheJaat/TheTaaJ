# The audited libraries beside ours: Monocypher and BearSSL

*Journal entry #194 · K177, the `crypto` lane's second item (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "one ported (RustCrypto, `rustls`, or Monocypher/BearSSL), behind the same interface, so a program or service can use either". The libraries were the user's choice: Monocypher and BearSSL.*

## Why two libraries, and these

The Era's rule (the user's decision, 2026-11-26) is that real secrets use an audited library until ours (K176) has also passed the differential tests (K178) and the constant-time checks (K179). The item offered three choices. The user took the two small C libraries: they go in `ports/` as zlib and tcc did, and the project still has no crates from outside.

| Library | Gives | Audit |
|---|---|---|
| **Monocypher 4.0.3** | BLAKE2b, SHA-512, HMAC-SHA-512, HKDF-SHA-512, ChaCha20-Poly1305, X25519, Ed25519, Argon2id | Cure53, 2020 |
| **BearSSL 0.6** | SHA-256, HMAC-SHA-256, HKDF-SHA-256, AES-128/192/256-GCM (`aes_ct64`, `ghash_ctmul64`: constant time) | None published that I know of; written for constant time throughout, and long studied |

When I offered the choice I called both "audited", and that was wrong for BearSSL. I know of no published third-party audit of it. It is here for what Monocypher lacks (SHA-256 and AES-GCM), and for its constant-time design. **BLAKE2s** is in neither; the audited suite says `Unsupported` for it.

## What it is

- **`ports/monocypher`, `ports/bearssl`:** the files copied unchanged. Each tarball's checksum was checked against the one its site publishes: Monocypher's SHA-512, BearSSL's SHA-256. Each `UPSTREAM` says what was copied, from where, and why.
  - Monocypher: `monocypher.c` and `.h`, and the optional `monocypher-ed25519.c` and `.h`. That optional file is RFC 8032's Ed25519; Monocypher's own EdDSA hashes with BLAKE2b.
  - BearSSL: all its public headers, and 15 of its 280-odd source files. I found the 15 by linking a program that uses SHA-256, HMAC, HKDF and GCM, then leaving out each file in turn.
- **`crypto/c/audited.c`:** a flat interface over both, pointers and lengths in and 0 or -1 out. No library's structures cross into Rust, so their layout stays C's business. One detail: BearSSL decrypts while it hashes, so its GCM knows the tag only after decrypting. On a wrong tag, the shim encrypts the data again (counter mode is its own inverse), so `open` gives the data back as it came, as ours does.
- **`crypto/build.rs`, the `audited` feature:**
  - It compiles the 18 C files with clang, for the host's tests or for TheTaaJ, with the C library's own flags (`-ffreestanding -nostdlibinc -isystem libc/include`, no red zone on x86_64). BearSSL's CPU-specific paths are switched off: AES-NI, SSE2, RDRAND and POWER8.
  - It archives them with `llvm-ar`. There is no `cc` crate, because no crates come from outside.
  - libc turns the feature on, so `libc.a` carries both libraries.
- **`crypto::Suite`:** one interface, two types, `Ours` and `Audited`. A program written as `fn seal_note<S: Suite>(..)` uses either by naming one. `Audited` checks the same lengths ours refuses before it calls C, because the libraries assume their callers are right, and both suites should refuse the same things.
- **The C names:** `c.rs` is now one macro over `Suite`, instantiated twice: `taaj_*` (ours) and `taaj_audited_*`. `taaj/crypto.h` declares both sets. Its audited prototypes are generated from ours, so the two can't drift apart.

## Checked

- **The same 3,300 cases for both suites.** Every test in `crypto/tests/vectors.rs` now runs once per suite: the standards' examples, the 1,886 Wycheproof cases, the 1,392 OpenSSL answers, and the refusals (lengths; a wrong tag leaves the data unchanged). All pass, in release and debug. One difference is recorded, below.
- **On TheTaaJ:** `ccrypto` runs its 25 checks for each suite, through one table of function pointers. `boot64-test` and `aarch64-keys-test` say `crypto: 50 checks, all passed`. So both libraries compile freestanding, inside `libc.a`, on both CPUs.
- **`unsafe-check`**, now with the `audited` feature: the FFI calls each say why they are sound.
- The full `make test64` is for the night.

## Found: Monocypher accepts one signature Wycheproof refuses

Wycheproof's Ed25519 case with `R = 01 00 … 00 80`, flagged InvalidEncoding, must be refused. That R encodes the point with y = 1 and x = 0, but with x's sign bit set: "negative zero", which RFC 8032's decoding (5.1.3) rejects.
- **Ours refuses it.** `ed25519.rs`'s decode is strict.
- **Monocypher accepts it.** Why, in its code, I have not looked: what is recorded is what it does.

It isn't a forgery: only the key's owner could have made the signature it is a twin of. But a verifier that must accept exactly one encoding of each signature (a ledger, say, or deduplication by signature) can't use Monocypher's check as it is.

The test records it in `ED25519_KNOWN`, by suite and signature, so:
- any other difference fails the test;
- this one fails too, once it is gone (a newer Monocypher).

That is K178's work, differences between the two, found one item early.

## In other lanes' files

- `libc/Cargo.toml` (the `audited` feature), `libc/include/taaj/crypto.h`, `libc/programs/ccrypto.c`: the `libc` lane, also run from here.
- `ports/` (new directories), `tools/unsafe-check.sh`, the `Makefile`'s host-test line.

## What is still missing

- **K178:** random inputs to both suites on every host test run. The `Suite` interface and the known-difference list are ready for it.
- **BLAKE2s** has no audited twin.
- **Nothing uses either suite yet.** The first users are TLS (K37), signed programs (K106) and the key service (K182).

## Found by the night test: the TCC test's disk

The TCC and libmake tests build the C library with tcc on TheTaaJ, and link every C program with the whole Rust half (`libc-rust.o`), now with Monocypher and BearSSL in it. Each program is bigger by them (cmem 630 KB), and their 16 MiB disks filled up at clib: 6 blocks of 4096 left, clib on the disk 149 888 bytes of what it should be, and "src/libc/programs/clib is not a program". Both disks are 32 MiB now (`tcc-test.sh`, `libc-make-test.sh`, TheKernel).

tcc on TheTaaJ wrote the program short and still exited 0: a full disk there is not always reported to the program writing. Recorded for the files lane.

## Testing note

| Do | You should see |
|---|---|
| `cd crypto && cargo test --release --features c,audited` | 12 tests passed, each for both suites |
| `ccrypto` at TheTaaJ's prompt | `crypto: 50 checks, all passed` |
| `sha256sum` and `sha512sum` of the two tarballs | The sums in `ports/bearssl/UPSTREAM` and `ports/monocypher/UPSTREAM` |

Automated: `make kernel64-test` (the host tests, both suites), `make boot64-test` and `make aarch64-keys-test` (`ccrypto`), all part of `make test64`.
