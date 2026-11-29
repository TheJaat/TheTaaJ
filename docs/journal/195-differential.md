# Differential tests: ours against the audited libraries, on random inputs

*Journal entry #195 · K178, the `crypto` lane's third item (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "random inputs to ours and the audited one on every host test run; any difference fails the build".*

## What it is

`crypto/tests/differential.rs`, eight tests. Each feeds the same random inputs to `Ours` (K176) and `Audited` (K177, Monocypher and BearSSL) through the `Suite` interface, and fails on any difference: in an output, or in what one refuses and the other does not.

| Test | Random inputs |
|---|---|
| hashes and MACs | SHA-256, SHA-512, HMAC with keys up to 200 bytes; BLAKE2b with output and key lengths 0 to 66, the out-of-range ones included |
| HKDF | Both hashes, outputs up to 300 bytes, and one case in ten near and past the most each may give (255 hash outputs) |
| ChaCha20-Poly1305, AES-GCM | Messages of 0 to 3000 bytes. Sealed, then opened as sealed, with one bit of the tag changed, or with one bit of the ciphertext changed. AES-GCM also with keys of 0 and 20 bytes and nonces of 0 to 40 |
| X25519 | Any scalar and any 32 bytes as the point: off the curve, above p, with the top bit set |
| Ed25519 | The public key and signature from a random seed; then verified as signed, with a bit changed, as S + L (the malleable twin), with another message, with any 32 bytes as the key, or with any 64 bytes as the signature |
| Argon2id | 1 to 4 lanes, 1 to 3 passes, up to 64 KiB more than the least memory; and now and then too little memory, a salt too short or a tag too short |

- **A new seed every run**, from the clock. Each failure names its seed and case, so `CRYPTO_SEED=N cargo test ...` runs it again.
- **The size:** `CRYPTO_ROUNDS` sets how many cases each algorithm gets. The default is 200, and Argon2id gets a tenth of that.
- **When it runs:** `make kernel64-test` runs it with the rest of the crate's host tests (`--features c,audited`), so on every host test run. It takes about 0.1 s in release and 0.9 s in debug.

## What it found

**The reasons differ when a public key is no point.** On the first run, Ed25519 verification with random bytes as the key failed. Ours refuses with `BadKey`; the audited suite says `Forged`, because Monocypher's check says only "no". Both refuse, and that is what matters, so the test compares accepted against refused for verification. `Suite`'s documentation now says the reason may differ.

Nothing else. One long run (`CRYPTO_ROUNDS=20000`, 20,000 cases per algorithm and 2,000 Argon2id cases, about 10 s) found no difference. Neither did several default runs.

The Ed25519 difference K177 found (an R of negative zero) needs a specific encoding. Random inputs won't find it, and the vector tests keep it recorded.

## Does it bite?

As K176's tests did, I broke one bit of AES's affine constant on purpose. The AES-GCM test failed at its third case, naming its seed. Restored, it passes.

## Checked

- `cargo test --features c,audited` in `crypto/`, release and debug: 20 tests (3 unit tests, 9 vector tests, 8 differential).
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `cd crypto && cargo test --release --features c,audited --test differential` | 8 passed: a new seed each time |
| `CRYPTO_ROUNDS=20000` before it | The same, with 100 times as many cases (about 10 s) |
| `CRYPTO_SEED=` and a seed a failure named | That failure again |

Automated: `make kernel64-test` (part of `make test64`).
