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

**The build's key** is `build/signing.seed`, made on first use in each work tree and never committed. A tree made before `pkgsig-pq-1` keeps its Ed25519 key, and signs with it as before, until `build/signing.*` is removed. Real releases will have keys of their own, kept apart from any machine that builds.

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
| `TheTaaJ programs 1` | a disk's list of programs, `/bin/signed`: its text, each program's name, size and SHA-256 (`pkg::programs`). It took the place of the `TheTaaJ program 1` reserved for one signature per program: one list is checked once, and a program's manifest needs no signature of its own, being built into the shell (K105), which is in the list | K106 |
| `TheTaaJ boot 1` | what the machine boots | K107 - reserved for MaK-WSL to define the bytes |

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

- **Revoking a key**, and **more than one signature on one thing**.
- **Where a machine keeps the keys it trusts**: with the key service (K182). Its signing keys are Ed25519 alone.
- **The default policy is not hybrid** yet: that waits until every key trusted is hybrid.
