# Signatures: one format for everything TheTaaJ signs

*Written with J98 (packages, `crypto-1`), the first to sign. K106 (signed programs and manifests, TheJat-WSL) and K107 (verified boot, MaK-WSL's `boot-4`) use the same keys and blocks: as agreed on 2026-12-03, whoever landed first writes it down. Hybrid keys and version 2 blocks: `pkgsig-pq-1`. Code: `pkg/src/signature.rs`.*

## Keys

A key is one of two kinds:

- **Ed25519** (RFC 8032) alone, the first kind. A private key is its 32-byte seed; a public key is 32 bytes.
- **Hybrid**: an Ed25519 key and an ML-DSA-65 key (FIPS 204) together, used as one. Its private key is 64 bytes: the Ed25519 seed, then ML-DSA's seed ξ (from which ML-DSA makes its key pair). Its public key is 1984 bytes: the Ed25519 public key (32), then ML-DSA's (1952).

**A key's id** is a SHA-256, all 32 bytes, nothing shortened:

- Ed25519 alone: the SHA-256 of its 32-byte public key, as before.
- Hybrid: the SHA-256 of `TheTaaJ hybrid key 1`, a 0 byte, and the 1984-byte public key. So it is one id over both halves, and never an Ed25519 key's id: a key put together from one key's Ed25519 half and another's ML-DSA half has an id of its own.

**Key files**: `NAME.seed` for the private key (32 or 64 bytes), never in a repository. `NAME.pub` for the public key (32 or 1984 bytes). A file's length says its kind. `pkgtool key NAME` makes a hybrid key; `pkgtool key NAME --classic` makes Ed25519 alone.

**The build's key** is `build/signing.seed`, made on first use in each work tree and never committed. A tree made before `pkgsig-pq-1` keeps its Ed25519 key, and signs with it as before, until `build/signing.*` is removed. A release is signed with the release key instead (below).

## The release key

*K106's rest (`k106-release-1`), as k106-rest-1's design says, with one change: the root is kept in a directory of its own, so that it can certify and do nothing else. Code: `pkg/src/release.rs`; on TheTaaJ `taaj::signed::trusted`.*

- **The root** is a hybrid key kept off every machine that builds (an offline machine or a hardware token, two copies apart). It signs two things only:
  - a **certificate** for each release line's **intermediate** key;
  - the **revoked list**.
- **The intermediate** signs the release: its packages, its `/bin/signed`, its indexes - everything `build/signing` signs in a work tree. A stolen intermediate is replaced by a new certificate and its id in the revoked list; the root machines trust stays.
- **On a disk:**

| File | What it is |
|---|---|
| `packages/roots/NAME.pub` | a root's public key: trusted to certify, and for nothing else - never a key a package, an index or a list of programs is checked against |
| `packages/trusted/NAME.cert` | a certificate: `TheTaaJ key 1`, `line LINE`, `key HEX` (the intermediate's public key, lower-case hex), each a line, then a signature block by a root, context `TheTaaJ key 1` |
| `packages/revoked` | `TheTaaJ revoked keys 1`, then `key HEXID` a line - each revoked key's id, sorted, once each - then a signature block by a root, context `TheTaaJ revoked keys 1` |

- **What a machine trusts** (`taaj::signed::trusted`, which the shell, the packages service and `pkg` all ask): each `.pub` key in `packages/trusted`, and the key of each certificate there that a root signed, under the disk's policy - less every key the revoked list names. A root the list names certifies nothing.
  - A revoked list that is there and cannot be read or does not check leaves **no certified key**: which keys it revokes cannot be told, and the answer is never to trust more.
  - A disk with a certificate or a revoked list, of which no key is left, signs **nothing** in /bin: never the "no key, nothing to check" of a disk with no keys at all.
  - A certificate not taken is said in the log: `[signed] /packages/trusted/NAME.cert not taken: WHY`.
- **The tools** (`pkgtool`):
  - `pkgtool key NAME` makes the root and each intermediate (hybrid);
  - `pkgtool certify OUT --key ROOT.seed --line LINE INTERMEDIATE.pub` makes a certificate, and refuses a root certifying itself;
  - `pkgtool revoke OUT --key ROOT.seed PUB...` makes the revoked list;
  - `pkgtool trusted --root PUB... --cert CERT... [--revoked FILE] [--trust PUB...] [--expect PUB]` says what a disk with those files trusts.
- **A release build** is given the intermediate and the root's public key from outside the tree, as make's variables or the environment's - never the root's private key:

```sh
TAAJ_RELEASE_KEY=/media/release/2027.1   # 2027.1.seed, 2027.1.pub, 2027.1.cert
TAAJ_RELEASE_ROOT=/media/release/root.pub
make TAAJ_RELEASE_KEY=... TAAJ_RELEASE_ROOT=... iso64 run-disk
```

  Then everything `SIGNING_KEY` signs is signed by the intermediate, and every disk gets `packages/roots/release.pub` and `packages/trusted/release.cert` - checked first (`pkgtool trusted --expect`) to certify the key that signs - and never `build.pub`. A file missing, or one given without the other, stops make before it builds anything. Without them a build is a development build, as before: the tree's own key, `build.pub` on each disk, and a release machine trusts none of it. A kept run disk moved from one to the other trusts one alone.
- **System updates take the release key alone** (J100's updater, `pkg system update`, pkg::system): the index and every package that replaces a program in /bin must be signed by a certified key, not revoked (`taaj::signed::release_trusted`) - never a `.pub` in packages/trusted (a development build's key, or one trusted for /system's packages), never a developer's; and the release's list `/bin/signed` comes as a package of its own, `system-list`, which must name each new program - a program new to the disk is added only if that list names it (j100-updater-2), so it gets names through the release's list alone. A development disk (no release certificate, `make run64`'s) refuses a system update, saying it needs a release-built disk: the trust is not loosened for it. `make sysupdate64-test` and `make aarch64-sysupdate-test` hold it.
- **The test** (`make release64-test`) makes a root and an intermediate of its own in `build/release64.keys`, builds a test disk with them, boots it, revokes the intermediate and boots again; the keys are deleted when it passes. Nothing in the repository or a log holds a private key; the test checks the disk and its logs for both keys' bytes.
- **Not done:** the root's offline machine or token and the two-person check of a reproducible build (k106-rest-1's design); a certificate's expiry; the revoked list carried by updates (the repository's signed index, J101/J112); a new root signed by the old; K107's kernel key as the intermediate's or one of its own (MaK-WSL's, boot-4); the boot banner saying "development key" (K107). The test scripts' own disks (MaK-WSL's) and `tools/diskbuild-plan.sh` still put `build.pub`, being development builds.

## Publishers' keys

A key an administrator trusts for third-party apps alone (publishers-1, `docs/design/publishers.md`): listed in `/packages/publishers` (`pkg publisher add NAME FILE --fingerprint ID`), hybrid only, with an expiry if wanted, refused if the root's `packages/revoked` names it. It signs packages of its own namespace (`NAME`, `NAME-...`) within a third-party app's rules, and nothing else: `/bin/signed`, a repository's index, a system update and a certificate are checked against the system's keys alone (`taaj::signed::trusted`, `release_trusted`, `packagefile::trusted`), and a package is checked against the system's keys first, the publishers' only if none signed it - never the two sets together. A publisher's key that shares an Ed25519 or ML-DSA half with a key the system trusts is refused.

## The signature block

Appended to the bytes it signs. It is read from the end: its last 102 bytes say its version, and so how long it is.

**Version 1**, by an Ed25519 key, 102 bytes:

| Bytes | Field | Value |
|---|---|---|
| 4 | magic | `TSIG` |
| 1 | version | 1 |
| 1 | algorithm | 1: Ed25519 |
| 32 | key id | the signer's |
| 64 | signature | Ed25519's |

**Version 2**, by a hybrid key, 3411 bytes: ML-DSA-65's signature first, then the same 102 bytes as version 1's, with other values:

| Bytes | Field | Value |
|---|---|---|
| 3309 | signature | ML-DSA-65's |
| 4 | magic | `TSIG` |
| 1 | version | 2 |
| 1 | algorithm | 2: Ed25519 and ML-DSA-65 |
| 32 | key id | the signer's (a hybrid key's) |
| 64 | signature | Ed25519's |

A version and algorithm go together: 1 with 1, 2 with 2. Any other pair is a block not known here.

## What is signed

Not the bytes themselves but a message naming what they are:

```text
  context   ASCII, at most 64 bytes: the kind of thing and its format's version
  0x00
  digest    the SHA-256 of the bytes signed (everything before the block)
  header    version 2 only: the 38 bytes after ML-DSA's signature
            (magic, version, algorithm, key id)
```

Both halves of a version 2 block sign the same message. ML-DSA is also given the context as its own context string (FIPS 204's `ctx`), so its signature names what it signs twice over. The header in the message makes a version 2 block's Ed25519 half no version 1 signature: removing ML-DSA's half and rewriting the rest as version 1 leaves a signature that does not check.

The context keeps a signature on one kind of thing from ever being good for another, whatever their bytes. Each kind takes a context of its own:

| Context | Signs | Item |
|---|---|---|
| `TheTaaJ package 1` | a package: everything before its block (`pkg`) | J98 |
| `TheTaaJ repository 1` | a repository's index: its text, everything before its block (`pkg::repo`) | J101 |
| `TheTaaJ details 1` | a repository's details - its words for people beside its index (category, summary, description, what each package's programs are given and what its files carry): its text, everything before its block; signed by the index's own key and bound to one index by its SHA-256 (`pkg::details`) | appstore-1 |
| `TheTaaJ programs 1` | a disk's list of programs, `/bin/signed`: its text, each program's name, size and SHA-256 (`pkg::programs`). It took the place of the `TheTaaJ program 1` reserved for one signature per program: one list is checked once, and a program's manifest needs no signature of its own, being built into the shell (K105), which is in the list | K106 |
| `TheTaaJ boot 1` | what the machine boots | K107 - reserved for MaK-WSL to define the bytes |
| `TheTaaJ key 1` | a release line's intermediate key, certified by a root (`pkg::release`) | K106 |
| `TheTaaJ revoked keys 1` | the keys a root revokes (`pkg::release`) | K106 |
| `TheTaaJ user programs 1` | a user's own list of the programs they built, `~/bin/signed` (`pkg::developer`) | K106 |

A new kind, or a new version of a format, is a new context. A new version of the block is not a new kind of thing signed: the block's version is in what is signed instead.

## Checking

1. The last 102 bytes are the block's end: refused if there is no `TSIG` there ("not signed"), or if the version and algorithm are not a pair known here ("signed in a way not known here"). Version 2: the 3309 bytes before them are the rest of the block ("not signed" if there are too few bytes).
2. Version 1 under a policy that takes only hybrid signatures: refused ("signed with Ed25519 alone, and hybrid signatures are required").
3. The key id must be a trusted key's, of the block's kind: for a version 1 block only an Ed25519 key's, for a version 2 block only a hybrid key's ("signed by a key not trusted").
4. Version 1: refused if its key is the Ed25519 half of a hybrid key also trusted ("signed with Ed25519 alone by a key trusted only as hybrid"). The hybrid key says both halves are needed, whatever the policy.
5. Every signature in the block must check over the message: Ed25519's, and for version 2 ML-DSA's too ("forged"). Neither half is enough alone.
6. Only then is anything else in the bytes read.

**The policy** is the checker's: whether version 1 blocks are taken. On TheTaaJ it is the file `packages/policy`:

- `hybrid` takes only hybrid signatures;
- `classic`, or no file, takes Ed25519 alone too. This is the default, so packages and keys from before `pkgsig-pq-1` still work;
- anything else in the file, or a file that cannot be read, means hybrid only: a policy not understood is never loosened.

pkgtool takes `--policy classic|hybrid`.

## Not done

- **More than one signature on one thing.** Revoking a key: only certified keys and direct keys a root's revoked list names (above).
- **Where a machine keeps the keys it trusts**: with the key service (K182). Its signing keys are Ed25519 alone.
- **The default policy is not hybrid** yet: that waits until every key trusted is hybrid.
