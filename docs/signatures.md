# Signatures: one format for everything TheTaaJ signs

*Written with J98 (packages, `crypto-1`), the first to sign. K106 (signed programs and manifests, TheJat-WSL) and K107 (verified boot, MaK-WSL's `boot-4`) use the same keys and blocks: as agreed on 2026-12-03, whoever landed first writes it down. Code: `pkg/src/signature.rs`.*

## Keys

- **Ed25519** (RFC 8032). A private key is its 32-byte seed; a public key is 32 bytes.
- **A key's id** is the SHA-256 of its 32-byte public key: all 32 bytes, nothing shortened.
- **A key file**: `NAME.seed` (32 bytes) for the private key, never in a repository; `NAME.pub` (32 bytes) for the public key. The tools make both (`pkgtool key NAME`).
- **The build's key** is `build/signing.seed`, made on first use in each work tree and never committed. Real releases will have keys of their own, kept apart from any machine that builds.

## The signature block

Appended to the bytes it signs, 102 bytes:

| Bytes | Field | Value |
|---|---|---|
| 4 | magic | `TSIG` |
| 1 | version | 1 |
| 1 | algorithm | 1: Ed25519 |
| 32 | key id | the SHA-256 of the signer's public key |
| 64 | signature | Ed25519's |

## What is signed

Not the bytes themselves but a message naming what they are:

```text
  context   ASCII, at most 64 bytes: the kind of thing and its format's version
  0x00
  digest    the SHA-256 of the bytes signed (everything before the block)
```

The context keeps a signature on one kind of thing from ever being good for another, whatever their bytes. Each kind takes a context of its own:

| Context | Signs | Item |
|---|---|---|
| `TheTaaJ package 1` | a package: everything before its block (`pkg`) | J98 |
| `TheTaaJ program 1` | a program file and its manifest | K106 - reserved |
| `TheTaaJ boot 1` | what the machine boots | K107 - reserved for MaK-WSL to define the bytes |

A new kind, or a new version of a format, is a new context.

## Checking

1. The last 102 bytes are the block: refused if there is no `TSIG` there ("not signed"), or if the version or algorithm is not one known ("signed in a way not known here").
2. The key id must be a trusted key's ("signed by a key not trusted").
3. The signature must check over the message ("forged").
4. Only then is anything else in the bytes read.

## Not done

- **Revoking a key**, and **more than one signature on one thing**.
- **Where a machine keeps the keys it trusts**: with the key service (K182).
