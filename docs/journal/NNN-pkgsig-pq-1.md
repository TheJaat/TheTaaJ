# Hybrid package signatures: Ed25519 and ML-DSA-65 (pkgsig-pq-1)

*Journal entry #NNN · pkgsig-pq-1, written on TheJat-WSL, 2026-12-12: the first use of ML-DSA (mldsa-1, mldsa-2). Stacked on mldsa-2.*

## Why

Every package TheTaaJ installs is checked with Ed25519 (J98, `docs/signatures.md`). A large enough quantum computer would forge Ed25519 signatures, and a package signature has to hold for as long as the package is trusted. mldsa-1 and mldsa-2 added ML-DSA-65 (FIPS 204), the post-quantum signature, in both suites; this puts it to use.

ML-DSA is young, and the code that runs it is new. So it does not replace Ed25519 but joins it: a **hybrid** key is an Ed25519 key and an ML-DSA-65 key used as one, and a hybrid signature checks only if both halves do. A forger must break both: Ed25519, which a quantum computer would break, and ML-DSA, which a flaw not yet found might break.

pkg, the keyring, pkgtool and the programs that check packages on the machine were all written on TheJat-WSL (entries 324, 327 and 357), so this branch changes them.

## What it is

- **Keys** (`pkg/src/signature.rs`):
  - `PublicKey`: `Ed25519([u8; 32])` as before, or `Hybrid`, an Ed25519 key and an ML-DSA-65 key (1952 bytes). Its file is 32 or 1984 bytes long; the length says the kind.
  - `Signer`, a private key: a 32-byte Ed25519 seed, or 64 bytes: the Ed25519 seed, then ML-DSA's seed ξ. ML-DSA's key pair is made from ξ when the key is read, and ξ is wiped. The seeds are wiped when the `Signer` is dropped.
  - A hybrid key's id: SHA-256 of `TheTaaJ hybrid key 1`, a 0 byte, and both public keys. An Ed25519 key's id is unchanged.
- **The version 2 block**, 3411 bytes: ML-DSA's 3309-byte signature, then the 102 bytes of version 1's layout with version 2, algorithm 2 (Ed25519 and ML-DSA-65), the hybrid key's id and Ed25519's signature. A block is read from its end: its last 102 bytes say its version and so its length (`block_length`, `signed_length`).
- **What is signed** for version 2: the context, a 0 byte, the SHA-256 of the bytes, and the block's 38-byte header (magic, version, algorithm, key id). Both halves sign that message; ML-DSA is also given the context as its own `ctx`.
- **`Policy`**: `AcceptClassic` (the default: Ed25519 alone is taken from a key trusted as Ed25519 alone) or `RequireHybrid`. Two new refusals:
  - `ClassicOnly`: a version 1 block under `RequireHybrid`;
  - `Downgraded`: a version 1 block by a key that is the Ed25519 half of a hybrid key also trusted, under either policy.
- **pkg's API**: `open`, `stream::index` and `Check::finish` take `&[PublicKey]` and a `Policy`; `build` takes a `Signer` and 32 random bytes (ML-DSA's rnd); `Check::new` takes the last 102 bytes too, to know where the block starts. `Package.signer` and `Index.signer` are `PublicKey`s.
- **pkgtool**:
  - `key NAME` makes a hybrid key; `key NAME --classic`, Ed25519 alone. It prints the kind and the id.
  - `--key` reads a private key of either kind and `--trust` a public key of either kind.
  - `show` and `install` take `--policy classic|hybrid`; `show` says which kind of signature a package has.
  - Each package is signed with a fresh rnd from /dev/urandom (FIPS 204's hedged signing).
- **On the machine**:
  - `packagefile::trusted` (used by `pkg` and the `packages` service) reads `.pub` files of 32 or 1984 bytes, and the policy from `/packages/policy` (`pkg::active::POLICY`, read by `active::policy`): `hybrid` means hybrid only; `classic`, or no file, the default; anything else, or a file that cannot be read, hybrid only.
  - `packagefile::check` reads the package's last 102 bytes first, then streams it as before and reads a block of the length they say.
- **The build's key**, `build/signing`, is made by `pkgtool key`, so it is hybrid in a new tree; a tree that has an Ed25519 key keeps it.
- **Docs**: `docs/signatures.md` has the keys, both blocks, the message, the checking order and the policy. documentation/16-security.md has the new diagram, the attacks closed, and quotes of `check_block` and `open` (its two older quotes of the code were stale). Its quotes of `crypto/src/audited.rs` and `tls/src/keys.rs`, moved by mlkem-1 and mldsa-2, are updated too.

## Design decisions

| Question | Chosen | Why |
|---|---|---|
| A key | an Ed25519 key and an ML-DSA-65 key, with one id over both: SHA-256("TheTaaJ hybrid key 1" ‖ 0 ‖ Ed25519 public ‖ ML-DSA public) | One id names both halves, so a key put together from two keys' halves is another key. The prefix keeps a hybrid id from ever being an Ed25519 key's id (that is SHA-256 of 32 bytes; this hashes 2005). |
| A signature | both signatures over the same message: the context, 0, the SHA-256 of the bytes, and the block's header | Each half signs everything the other does. The header makes the Ed25519 half a version 2 signature only: rewritten as version 1, it does not check. |
| ML-DSA's context string | the package context, "TheTaaJ package 1" | FIPS 204's ctx is its domain separation. The same string as in the message, so a package signature is not good for anything else signed with the same ML-DSA key in either of its two places. |
| Checking | both halves must pass; Ed25519 first, ML-DSA only if it passed | Neither half is enough alone. The order costs nothing in safety: either failing refuses the same block, and everything checked is public. It does save ML-DSA's verification of a block that is already refused (Bug 1). |
| Old keys and packages | still good under the default policy, `AcceptClassic` | `docs/signatures.md` says nothing that stops an old block being taken, and every disk and package made before has version 1 blocks. Breaking them all would gain nothing until every key trusted is hybrid. |
| The stricter policy | `RequireHybrid`, set by the file `/packages/policy` (`hybrid`) on the machine and `--policy hybrid` in pkgtool | A machine whose keys are all hybrid can refuse Ed25519 alone. A file, like the trusted keys beside it: whoever can change the keys can change it. |
| A policy file not understood, or not readable | `RequireHybrid` | A typo or a failing read must not loosen what is checked. Only "no such file" means the default. |
| A stripped ML-DSA half | refused even under `AcceptClassic` when the key trusted is hybrid | The key says both halves are needed. Version 1 blocks are looked up only among Ed25519 keys, so a hybrid key's id never matches one. A version 1 block by the Ed25519 half, where that half is also trusted on its own, is `Downgraded`. |
| Ids looked up | only among keys of the block's kind | A version 1 block with a hybrid key's id, or a version 2 block with an Ed25519 key's id, is "not trusted", never checked with the wrong kind of key. |
| New keys | hybrid from `pkgtool key`; Ed25519 alone with `--classic` | The directive: the key tool makes hybrid keys. `--classic` is for tests, and for checkers that cannot take version 2 yet. |
| The format's version | the block's version byte: 2, with algorithm 2; the context stays "TheTaaJ package 1" | The house rule ("a new kind, or a new version of a format, is a new context") is about what is signed. The package format (TAAJPKG1) did not change. The block's version and header are signed instead, so a version 2 signature can never be taken as version 1's. Version 1's bytes and meaning are unchanged, so old checkers refuse version 2 as "not known here". |
| Where ML-DSA's signature goes | before the 102-byte tail, which stays last | A reader learns the block's length from its last 102 bytes and needs nothing else. Put after the tail, a version 2 block would be found by looking 3411 bytes back, and a version 1 package whose bytes held a header there would be misread. |
| The hybrid private key | 64 bytes: the Ed25519 seed, then ξ | The same random-seed form as Ed25519's file. The ML-DSA key (4032 bytes) is made again from ξ when needed, and the file stays small. |
| ML-DSA's rnd | 32 random bytes per package in pkgtool; given by the caller in pkg | FIPS 204's hedged signing, the default it recommends. pkg is no_std and has no random source, so the caller gives it, as the crypto crate's functions all do. The tests give fixed bytes, so their blocks repeat. |
| The keyring's signing keys | unchanged, Ed25519 alone | They sign for keyd, not packages. |

## Bugs

### 1. The streaming tests took a minute in a debug build

**Evidence:** `cargo test --features audited` (debug) ran for 57 s, and `stream::tests::refused_as_open_refuses` alone for 38 s. In release, 2.7 s.

**Cause:** two costs, both new with ML-DSA:

- `check_block` checked both halves before refusing, so every changed byte cost an ML-DSA verification;
- the stream tests' `public()` made the hybrid key again each time it was called (an ML-DSA key generation, three times for each byte tried).

Debug builds of ML-DSA are slow.

**Fix:**

- Ed25519's half is checked first, and ML-DSA's only if it passed;
- the tests make the key once (a `OnceLock`);
- the loops over the ML-DSA half try every 331st byte, not every 11th.

**Proof:** 14.5 s in debug, 1.6 s in release. That test still takes most of it: it hashes the 70 KB package for each byte it changes, as it did with Ed25519. The checks still see a wrong ML-DSA half (the mutation "ML-DSA unchecked", below, fails 3 tests).

### 2. The boot test's "changed byte" would have landed in the signature

**Evidence:** reading packages-test.sh while adding cases. It makes `broken.pkg` by changing the byte at `size - 102 - 2`: "in its last file's bytes, so that what it says it is can still be read".

**Cause:** the test's key is now hybrid, so its block is 3411 bytes, and that byte is in ML-DSA's signature. The package would still be refused, as forged, and the test would still pass. But it would no longer test what it says: that a package whose signature is good but whose bytes inside are wrong is refused.

**Fix:** `size - 3411 - 2`.

**Proof:** packages64-test passed on both CPUs, with "broken 1.0.0: not used" said once.

### 3. A policy file that could not be read would have meant the default

**Evidence:** reading my first `packagefile::trusted`: any error reading `/packages/policy` fell back to `AcceptClassic`.

**Cause:** "no file" and "the file service did not answer" were the same case. A machine set to hybrid only would take Ed25519 alone again for as long as the read failed.

**Fix:** only `NotFound` means the default; any other error means `RequireHybrid`.

**Proof:** reading the code, and `the_policy_file`'s test that text not understood is never loosened. A failing file service is not simulated.

### 4. Two of the security chapter's quotes were stale from my earlier branches

**Evidence:** `doc-check.py` on documentation/16-security.md: `crypto/src/audited.rs:69-80` not found (mlkem-2 and mldsa-2 added declarations above it); `tls/src/keys.rs:103-111` not found (mlkem-1 made `handshake_secret` take a slice).

**Fix:** the line numbers, and the quote and its sentence for the hybrid key exchange.

**Proof:** `doc-check.py` passes for both, and for the new quotes. One problem is left, not mine: `user/src/bin/init.rs:2183-2192`, which is MaK's code and changed by more than its lines moving.

## How I checked it

- **pkg's tests** (`cargo test --release`, and with `--features audited`): 31 and 33 tests, all passing; also in debug. New and changed:
  - `hybrid_signed_and_checked`, `a_hybrid_package`: a hybrid-signed package checks under both policies, in either suite (the deterministic block is byte for byte the same from both, and either suite checks the other's);
  - `either_half_wrong_is_refused`: a bit changed in each half; each half taken from another key's block; an ML-DSA half made over other bytes; bytes changed all along the package. All `Forged`;
  - `classic_only_under_each_policy`, `a_classic_package_under_each_policy`: an Ed25519-only package is taken under `AcceptClassic` and refused as `ClassicOnly` under `RequireHybrid`;
  - `a_stripped_ml_dsa_half_is_refused`, `a_hybrid_package_downgraded_is_refused`: the ML-DSA half removed and the tail rewritten as version 1, or the package signed again with the Ed25519 half alone. Under `AcceptClassic` too: "not trusted" when only the hybrid key is trusted, `Downgraded` when its half is trusted as well (in either order), `ClassicOnly` under `RequireHybrid`. With only the half trusted, the rewritten block is `Forged`: its signature was over a version 2 message;
  - `a_key_id_collision_attempt`: a hybrid key's id is not its Ed25519 half's. A key spliced from one key's Ed25519 half and another's ML-DSA half has a new id. An attacker's block carrying the victim's id is `Forged`. Ids of the wrong kind are "not trusted";
  - `keys_from_their_files`, `the_policy_file`, and the streaming tests, which now use a hybrid key, so `Check` reads the longer block in pieces.
- **Mutations** of signature.rs, each run against the tests (a script, the file restored after). All 9 caught:

  | Mutation | Tests failed |
  |---|---|
  | the policy ignored | 4 |
  | the downgrade rule removed | 2 |
  | ML-DSA's half not checked | 3 |
  | Ed25519's half of a version 2 block not checked | 3 |
  | the header left out of the message | 8 |
  | ML-DSA verified with an empty context | 8 |
  | a hybrid key's id the Ed25519 half's | 1 |
  | a hybrid key's id without the ML-DSA key | 1 |
  | version 1 blocks looked up among hybrid keys too | 1 |

- **Coverage** (`tools/coverage.py pkg`): lines 99.6%, functions 100% (floor 99).
- **pkgtool by hand**: a hybrid key (64 and 1984 bytes, 0600 and 0644) and a classic one (32 and 32). A hybrid package is 3560 bytes and a classic one 251 for the same file. `show` under each policy, an untrusted key, and `--policy x` refused.
- **Builds**: pkg, pkgtool, and the user programs for x86_64 and AArch64, warning-free.
- **packages64-test** (both CPUs, under the lock), with the test's key hybrid. New:
  - `/downgraded.pkg`, signed with the Ed25519 half of the trusted hybrid key, that half also trusted: "signed with Ed25519 alone by a key trusted only as hybrid";
  - `/classic.pkg`, by an Ed25519 key trusted as such: in use under the default;
  - after `echo hybrid > /packages/policy`, `/classic2.pkg`: "signed with Ed25519 alone, and hybrid signatures are required".

  The old cases are unchanged: every package but the classic ones is hybrid-signed now. The three new lines are in both CPUs' logs.
- **boot64-test** (under the lock), with this tree's build key hybrid: passed. Every test-disk package (78) had a version 2 block, checked by `pkgtool install` with the Audited suite; the disk's install records name the hybrid key's id (`952aefd1…`, the same as `pkgtool show` gives for a package signed with `build/signing.seed`). The disk holds what is installed, not the packages, so the larger blocks cost no room on it.

## Not done

- **The default policy is not hybrid.** It stays `AcceptClassic` until every key trusted is hybrid. Then `/packages/policy` (or a changed default) makes Ed25519 alone refused.
- **Packages already in use are not checked again when the policy is made stricter**, as before when a trusted key is removed: the `packages` service checks a package when its file changes. It takes effect for each package added after the change.
- **The keyring's signing keys** (K182) are Ed25519 alone; a hybrid `Kind::Sign` is for when keyd signs something that must last.
- **Signed programs (K106) and the boot (K107)** use neither block yet. When they do, they can take version 2 as it is.
- **Trees with an Ed25519 `build/signing`** keep signing version 1 until it is removed. That is deliberate: an existing tree's disks stay as they were.
- **Package size:** a hybrid block adds 3309 bytes to each package file (a one-file package goes from 251 bytes to 3560). Test disks hold installed files, not packages, so they do not grow.
- **Merge note:** the pkgfs lane's other branches (query-1, live-1 and those after) change `pkg/src/lib.rs`, `stream.rs` and `packagefile.rs` too; expect conflicts in the signatures of `open`, `index` and `trusted`.

## Testing note

`cargo test` in pkg runs the signature and package tests (add `--features audited` to compare the suites). `make packages64-test` boots both CPUs with a hybrid test key and checks the downgrade, a classic package under the default, and the same refused after `echo hybrid > /packages/policy`. To try by hand: `pkgtool key k` (hybrid) or `pkgtool key k --classic`, `pkgtool pack p.pkg --key k.seed ...`, `pkgtool show p.pkg --trust k.pub --policy hybrid`. A tree's `build/signing.*` from before this branch is Ed25519 alone; remove both files to get a hybrid one.
