# The crypto chain in one branch (crypto-chain-c1)

*Journal entry #800 · crypto-chain-c1, written on TheJat-WSL, 2026-12-13. Asked for by the coordinator. On main 40d2da76 (TheKernel e6ff5143): the post-quantum, TLS, SSH, package-signing, repository and update lines merged, in TheKernel first and then in TheTaaJ, with `kernel` at the kernel's merge.*

## Why

The lines below were made on main of 2026-12-11 (TheKernel's of 2026-12-10), each stacked on the one before. They are merged here into today's main as one branch, so that they are tested together and merge as one.

## The lines

They are one stack and two forks, in both repositories:

- `tls-4` < `mlkem-1` < `mlkem-2` < `mldsa-1` < `mldsa-2` < `pkgsig-pq-1` < `keyring-pq-1`;
- then `pq-avx2-1` < `aes-ni-1` < `ssh-1` on `keyring-pq-1`;
- and `repo-1` < `update-1` on `keyring-pq-1`.

Merged in this order, each line's own tip (not cherry-picked): `tls-4`, `pq-avx2-1` (which brings `mlkem-1` to `keyring-pq-1`), `aes-ni-1`, `ssh-1`, `repo-1`, `update-1`. TheKernel's lines (`tls-4`, `pq-avx2-1`, `ssh-1`, `repo-1`, `update-1`; the others are in them) are test scripts only and merged cleanly.

**mlkem-2 and mldsa-2.** Both are in: `pkgsig-pq-1` is built on `mldsa-2`, which is built on `mlkem-2`, so they come with it. Both are finished: their "Not done" lists are later steps (the AVX2 builds, which `pq-avx2-1` made; ML-DSA in packages and the keyring, which `pkgsig-pq-1` and `keyring-pq-1` made; AArch64 timing on real hardware), and their host tests pass here (below).

## Conflicts

- **`crypto/src/suite.rs`, `crypto/tests/vectors.rs`** (tls-4): main's RSA and ECDSA methods and tls-4's `p256_ecdh_uncompressed`, both; its Wycheproof test beside main's.
- **`keyring/src/tests.rs`** (pq-avx2-1, from keyring-pq-1): main's two hibernate-key tests and the hybrid signing tests, both.
- **`idl/abi.lock`**: both. keyring-pq-1's `keyring 2` lines were made before main's `Hibernate 9` (keyd-hibernate-1); `idl/keyring.idl` has both, so the version 2 lines were written again by `make idl` (version 2 is not released on main).
- **`documentation/16-security.md`**: the signature-checking section is pkgsig-pq-1's, which describes the code as it now is (the version 2 block, the policy); main's described the Ed25519-only `check_block`.
- **`fuzz/Cargo.toml`, `fuzz/Cargo.lock`** (ssh-1): main's pattern, flac, wav, bluetooth and hid with ssh-1's crypto and ssh.
- **`tools/coverage.py`** (ssh-1): main's crate list with `ssh` added.

## Fixes made here

- `crypto/Cargo.toml`: the `pq_speed` example (pq-avx2-1) uses `crypto::audited`, so it needs the `audited` feature. `cargo test` without features stopped at it.
- Chapter 16's quotes of `keyring/src/lib.rs`, `pkg/src/lib.rs` and `crypto/src/audited.rs` at their lines in the merged tree.
- **The boot tests' disks** (`BOOT_TEST_DISK_BLOCKS`): 16 MiB to 20 MiB. boot64-test failed: its disk started with 326 blocks free, and clib's big-read checks failed (8 of 464) when it wrote its 300 KB file, the same failure the 12 MiB disks had on 2026-12-05. ML-KEM and ML-DSA, ours and the audited builds (portable and AVX2), made ccrypto (+328 KiB), keyd (+316 KiB), pkg (+457 KiB) and tlsget (+328 KiB) bigger, about 350 blocks. At 20 MiB it starts with 1350 free and passes.
- **keyring-test's disks**: keyring-pq-1 gave them 4096 blocks for the package its second boot puts on them; on today's main that left 116 free of the 192 the script asks. They are `BOOT_PUT_DISK_BLOCKS` (24 MiB) now.

## Checks

All on TheJat-WSL, the boots one at a time under the machine's test lock.

- **`make unsafe-check`** and **`make idl-check`**: passed.
- **Host tests**, all passing:
  - `crypto`: `cargo test --release --features c,audited`; the same vectors and differential tests with `TAAJ_CRYPTO_HW=portable`; and `cargo test --release` without features (after the `pq_speed` fix);
  - `tls --features audited`, `ssh --release --features audited`, `pkg --features audited`, `keyring --features audited`, `tools/pkgtool`, `protocols`;
  - `fuzz`'s `ssh` target builds (`cargo check`).
- **Constant time:** `make crypto-ct-test` passed (every branch one that was read). `make crypto-timing` (CT_SECONDS=2) and ssh's `constant_time` example: no leak seen in any row, the control leaking at |t| 6464 and 4552.
- **Boots**, passed: tls64-test, aarch64-tls-test, ssh64-test, aarch64-ssh-test, keyring64-test, aarch64-keyring-test, packages64-test (both CPUs), repo64-test, update64-test, boot64-test, aarch64-test and aarch64-keys-test. keyring64-test and boot64-test passed after the disk fixes above; aarch64-tls, aarch64-ssh, aarch64-keyring and aarch64-keys passed before the boot disk grew, the rest after.
- `tools/marker-check.py`, `tools/lanes-check.py` and `tools/journal-check.py`: passed.

update-1 needs nothing of init: `pkg rollback` and `pkg confirm` are run by its test, and init's own fallback is a later item (update-1's Not done).

## Testing note

- The whole chain: `make crypto-ct-test`; `cargo test --release --features c,audited` in `crypto`, `--features audited` in `tls`, `ssh`, `pkg` and `keyring`.
- The boots: `make tls64-test aarch64-tls-test ssh64-test aarch64-ssh-test keyring64-test aarch64-keyring-test packages64-test repo64-test update64-test`.
