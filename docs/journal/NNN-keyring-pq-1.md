# Hybrid signing keys in the keyring (keyring-pq-1)

*Journal entry #NNN · keyring-pq-1, written on TheJat-WSL, 2026-12-12: from pkgsig-pq-1's Not done. Stacked on pkgsig-pq-1.*

## Why

pkgsig-pq-1 made package signatures hybrid: Ed25519 and ML-DSA-65, both required. But the keyring's signing keys (K182) were Ed25519 alone, so a program that signs through keyd could only make the signatures packages are moving away from. This gives the keyring hybrid keys, which sign by the same scheme and are checked by the same rule as packages.

The keyring (entries 327 and 338), keyd, keycheck, the `keyring` command and keyring-test.sh were all written on TheJat-WSL.

## What it is

- **A kind**, `sign-hybrid` (4): 64 secret bytes, an Ed25519 seed and ML-DSA-65's seed ξ. That is the same layout as a hybrid package key's `.seed` file, so the same bytes are the same key in either place.
  - Its public key is the `.pub` file's 1984 bytes (Ed25519's, then ML-DSA's).
  - It signs only **signature blocks**. A raw Ed25519 signature (`Sign`, 18) is refused with `WRONG_KIND`, so its Ed25519 half is never used alone.
- **`keyring::Secret`** holds 32 or 64 bytes, by kind (`Kind::secret_length`), and is wiped on drop as before. `make_for(kind, random)` replaces the kindless `make` (Bug 1). `derive` gives a `sign-hybrid` key 64 bytes of HKDF output; the kind is in what is derived, as before.
- **Kept keys**: a `sign-hybrid` key's file is 9 + 64 + 40 = 113 bytes (`TAAJKEY1`, the kind, the sealed secret). `open_kept` reads the kind, then requires its length. The magic is unchanged: version 1's files read as before, and an older keyd refuses kind 4 as damaged.
- **`keyring::sign_block`**: the block of `docs/signatures.md` for a context and a digest. It is made by `pkg::signature::sign_digest`: version 1 for a `sign` key, version 2 for a `sign-hybrid` one, with ML-DSA's rnd drawn from keyd's random source and wiped. `public_key` gives either kind's `.pub` bytes. pkg gains `sign_digest` (`sign` is it, on the bytes' SHA-256) and `valid_context`.
- **The protocol**, `idl/keyring.idl`, is **version 2**:
  - kind 4;
  - `SignBlock` (22): a context (`text8`, 1 to 64 printable ASCII bytes) and a 32-byte digest, answered with the block;
  - `Public` on a `sign-hybrid` key answers 1984 bytes.

  idl/abi.lock gains version 2's layouts, and version 1's are unchanged.
- **keyd**: `Make` with no name makes a key of the kind asked (Bug 1). `Public` works for either signing kind. `SignBlock` goes to `keyring::sign_block`, and is `WRONG_KIND` on the others.
- **`taaj::keyring::Key`** gains `public_key()` (either length) and `sign_block(context, digest)`.
- **The `keyring` command**:
  - `keyring make sign-hybrid NAME`;
  - `keyring public NAME raw > FILE` writes the `.pub` bytes;
  - `keyring sign NAME CONTEXT... < IN > OUT` copies IN to OUT with the block after it. The bytes are hashed as they go by; only the digest goes to keyd. The context's words are joined by spaces, as the shell has no quotes.

  So a package can be signed on the machine by a kept hybrid key: `keyring sign k TheTaaJ package 1 < unsigned > signed`.
- **Tests**: keyring's host tests (below); keycheck's checks of hybrid keys through keyd's channels; and keyring-test.sh's second boot, which signs a package with a kept hybrid key on the machine and has `pkg add` take it (both CPUs).
- **Docs**: the protocol page (generated), the security chapter's keyring section and try-it table, and its two quotes my changes moved (the keyring's seal code; pkg's `check_block`).

## Design decisions

| Question | Chosen | Why |
|---|---|---|
| A key kind for hybrid | a new kind, 4 `sign-hybrid`; `sign` (2) stays Ed25519 alone | Old keys stay usable as they are, kept ones included. A kind is what a key may do, and a hybrid key does something else: blocks only. |
| Its secret | 64 bytes: the Ed25519 seed, then ML-DSA's ξ | The same as pkgsig-pq-1's hybrid `.seed`. ML-DSA's 4032-byte signing key is made again from ξ for each block (and wiped by its drop), so the store holds 64 bytes, not 4096. |
| What it signs | signature blocks only (`SignBlock`), made by pkg's own `sign_digest` | "The same scheme and verification rule as packages" is easiest to keep true by having one function make both. A raw hybrid signature over any bytes would be a second scheme. |
| The context | given by the program, 1 to 64 printable ASCII bytes (`pkg::signature::valid_context`) | pkg's message rules hold one context of up to 64 bytes; ML-DSA takes 255. The context is its owner's to choose, as the key is: keyd does not limit which kinds of thing a key signs. |
| The digest, not the bytes | the program sends SHA-256 of what it signs | A request is one message, under 16 KiB; a package is not. pkg signs a digest anyway (context ‖ 0 ‖ SHA-256). |
| ML-DSA's rnd | 32 bytes from keyd's random source for each block, wiped after | FIPS 204's hedged signing, as pkgtool does. |
| Old Ed25519 keys | unchanged; they also make version 1 blocks through `SignBlock` | A program can move to blocks before it moves to hybrid keys, and back-compat costs nothing. |
| Size limits | a kept file of 113 bytes; answers of 1984 (`Public`) and 3411 (`SignBlock`) bytes | All far inside a message (16 KiB) and the store (files of any size). KEPT_MAX (200) counts keys, not bytes. |
| The protocol's version | 2 | A new kind and a new request: a client can ask `Version` to know whether keyd has them. Nothing in version 1 changed. |
| The kept-key file's magic | unchanged, `TAAJKEY1` | The file's form is the same: magic, kind, sealed secret. Its length follows the kind, and the kind is in the seal's additional data. |
| pkgtool signing through the keyring | not done | pkgtool runs on the build host; the keyring is on the machine. `keyring sign` is the machine's way to the same result. |
| keycheck's checks of hybrid blocks | their form, not their verification | Verifying in keycheck links ML-DSA's verification into it: 86 KiB on every test disk, which then had less room than the disks must keep (Bug 2). `pkg add` verifies the block in the boot test, and the host tests cover every refusal. |

## Bugs

### 1. keyd made a key with no name with 32 bytes, whatever its kind

**Evidence:** reading keyd while adding `SignHybrid`: `Make` with no name called `keyring::make(&mut TaajRandom)`, and `make` made 32 bytes.

**Cause:** before this, every kind was 32 bytes, so `make` took no kind. A `sign-hybrid` key made for the moment would have had 32 secret bytes, and every block it was asked for would have been refused (`signer` checks the length against the kind).

**Fix:** `make` is gone; `make_for(kind, random)` is the only way to make a secret, so a kindless one cannot be made by mistake again.

**Proof:** keycheck's hybrid checks run on keys made with no name (`ring.make(Kind::SignHybrid)`), and its blocks are 3411 bytes with the key's id. The mutation "made 32 always" fails 4 host tests.

### 2. keycheck grew past what a test disk has room for

**Evidence:** the first keyring64-test: "FAIL: disk-room: build/keyring64.log.disk has 175 blocks free of 3072 (700 KiB) after its files; its tests need 192 at least".

**Cause:** keycheck is on every test disk (DISK_PROGRAMS). My first keycheck verified the keyring's blocks with `pkg::signature::check_block`, which links ML-DSA's verification: keycheck went from 191,632 to 278,032 bytes. That is 22 blocks more, on disks that had 6 to spare.

**Fix:** keycheck checks the blocks' form: length, version, algorithm, the key's id, and the Ed25519 half's signature over pkg's message for a version 1 block (Ed25519 was linked already). That the hybrid blocks verify is `pkg add`'s to show in the same test. keycheck is now 196,112 bytes.

**Proof:** the default test disks are back above their floor (keyring64-test's first boot ran); `pkg add` takes the keyring-signed package.

### 3. The second boot's disk was full

**Evidence:** the second keyring64-test: "keyring: the disk refused" for `keyring make sign-hybrid packager`, and then every later step "no key by that name". `tfstool dump` on the disk: "35 of 3072 free".

**Cause:** the script now puts `bin/pkg` (310 KB) and a package on the disk between the boots, after the disk-room check that ran when the disk was made.

**Fix:** both keyring targets make a 4096-block disk, and the script runs `tools/disk-room.sh` again after its own puts, so too little room fails there, plainly.

**Proof:** keyring64-test and aarch64-keyring-test pass (below).

### 4. The packages service's line in the middle of a typed command

**Evidence:** the first aarch64-keyring-test: "FAIL: the packages service did not take it". The log had `taaj:/> keyring sign[packages] in use at /system: hello 1.0.0`.

**Cause:** the service writes from its own process when it has read the new list. On AArch64 that was while the test was typing its next command, after the shell had echoed "keyring sign". My check allowed the line after a prompt (as keyd's are, entry 338), not after part of a command.

**Fix:** the line is matched anywhere on a line, as packages-test.sh matches it.

**Proof:** aarch64-keyring-test passes; x86_64's line was at the start of its line, and still matches.

### 5. Two of the security chapter's quotes were moved by this branch

**Evidence:** `doc-check.py`: `keyring/src/lib.rs:222-249` and `pkg/src/signature.rs:286-319` not found.

**Fix:** the keyring's seal code quoted again, from the file. `message_key` was simplified first, to write HKDF's output straight into a `Secret`. The `check_block` quote's line numbers moved too.

**Proof:** `doc-check.py` passes for both. Left: MaK's `user/src/bin/init.rs:2183-2192`, reported with pkgsig-pq-1.

## How I checked it

- **keyring's host tests** (`cargo test --release`, and with `--features audited`): 16 and 18, all passing. New:
  - `a_hybrid_key_signs_blocks_pkg_checks`, in each suite:
    - a hybrid key's public key is pkgtool's for the same 64 bytes;
    - its block is version 2 and `pkg::signature::verify` takes it under either policy;
    - another context, other bytes, or a bit changed in either half: forged;
    - a `sign` key's block is version 1, taken under `AcceptClassic` and `ClassicOnly` under `RequireHybrid`;
  - `either_suite_checks_the_others_blocks`: the same block from both suites, and each checks the other's;
  - `signing_blocks_refused`:
    - seal and derive keys (`WrongKind`);
    - secrets not their kind's length; contexts empty, with a tab, not ASCII, or of 65 bytes;
    - digests of 31, 33 and 0 bytes (`Length`);
    - no random bytes (`Random`);
  - `hybrid_keys_derived_and_kept`:
    - derived: 64 bytes, the same each time, not a `sign` key's;
    - kept: 113 bytes on the disk, neither seed in it, opened as made;
    - a kind byte changed either way: damaged.
- **pkg's tests**: 35 with `--features audited`, including `signed_from_a_digest` (`sign_digest` gives `sign`'s block; `valid_context`'s edges).
- **Mutations** of keyring/src/lib.rs, each run against the tests, the file restored after (a script). 10 of 11 caught:

  | Mutation | Tests failed |
  |---|---|
  | a hybrid key signing with its Ed25519 half alone | 2 |
  | a secret of any length signing | 1 |
  | the context not checked | 1 |
  | the digest hashed again, of any length | 3 |
  | ML-DSA's rnd not drawn | 1 |
  | every secret made 32 bytes | 4 |
  | every derived secret 32 bytes | 1 |
  | the kind not in what is derived | 2 |
  | a hybrid key's public key only its Ed25519 half | 2 |
  | seal and derive keys signing | 1 |
  | the kept file's length not checked against its kind | **survived** |

  The survivor: the kind is in the seal's additional data, so a file whose kind byte was changed fails to open whatever its length. A file whose length disagrees with its kind and still opens could only be written by someone holding the master key, and `signer` would refuse its secret's length anyway. The check stays as the earlier, plainer refusal.
- **Coverage** (`tools/coverage.py keyring pkg`): keyring 100% of lines and functions (floor 100), pkg 99.6% (floor 99).
- **Protocols**: the round-trip test covers `SignBlock` and checks version 2 and request 22 (41 tests). `make idl-check` passes: no released layout changed.
- **Builds**: keyring, pkg, pkgtool, protocols, and the user programs for x86_64 and AArch64, warning-free.
- **keyring64-test** (x86_64) and **aarch64-keyring-test**, under the lock. The first boot's keycheck: 61 checks, the new hybrid ones among them, on both CPUs. The second boot:
  1. `keyring make sign-hybrid packager`;
  2. `keyring public packager raw > /packages/trusted/packager.pub`;
  3. `keyring sign packager TheTaaJ package 1 < /unsigned.pkg > /hello.pkg`: "a block of 3411 bytes";
  4. `pkg add /hello.pkg`: "pkg: hello 1.0.0 in use", and the packages service shows it at /system;
  5. a sealing key asked to sign: "not something this kind of key does".

  Then from the host:
  - `/var/keys/packager.key` is 113 bytes and `packager.pub` 1984;
  - the signed package is the unsigned bytes unchanged, then 3411 bytes;
  - `pkgtool show --policy hybrid` takes it: "signature hybrid: Ed25519 and ML-DSA-65".

  Both passed: x86_64 on its third run, AArch64 on its second (Bugs 2 to 4). In the log: "keyring: 237 bytes signed by packager, a sign-hybrid key: a block of 3411 bytes", "pkg: hello 1.0.0 in use", "[packages] in use at /system: hello 1.0.0".

## Not done

- **pkgtool signing through the keyring**: pkgtool runs on the build host, keyd on the machine. A host-side signer (an agent pkgtool asks, or the build's key kept in a keyring the host can reach) is a larger piece of work. On the machine, `keyring sign` does it.
- **Which contexts a key may sign** is not limited: a program holding a key's channel signs whatever kind of thing it names. When names have owners (K108), a key could be bound to its contexts.
- **Hedging is keyd's**: a program cannot ask for a deterministic block. Nothing needs one.
- **keycheck does not verify hybrid blocks** itself (Bug 2); `pkg add` and the host tests do.

## Testing note

`cargo test --release --features audited` in keyring runs the hybrid tests in both suites. `make keyring64-test` / `make aarch64-keyring-test` boot twice, now on 4096-block disks; the second boot signs a package with a kept hybrid key and `pkg add`s it. To try at the shell: `keyring unlock < pass`, `keyring make sign-hybrid k`, `keyring public k raw > /packages/trusted/k.pub`, `keyring sign k TheTaaJ package 1 < UNSIGNED > SIGNED`, then `pkg add SIGNED`. An unsigned package is any package with its block cut off (`head -c -102` for an Ed25519-signed one, `-3411` for a hybrid one).
