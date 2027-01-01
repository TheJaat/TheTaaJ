# The `smb` protocol

*Version 1. Written by `tools/idl` from `idl/smb.idl`.*

SMB shares (smb-1, K302), served by smbfs on "smb.admin" (administrators' only): mounting a share of a Windows or Samba server at /mnt/smb/NAME/SHARE, unmounting it, and what is mounted. SMB 3.1.1 alone (never SMB1), NTLMv2 inside SPNEGO, every message after the session's set-up encrypted (AES-256-GCM or AES-128-GCM) or - only with the `sign-only` flag, for a server that cannot encrypt - signed; docs/design/smb.md. Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no such share on the server, or nothing mounted by that name), 2 WRONG_PASSWORD (the server refused the user or password), 3 FAILED (the reason is the text: the connection, a reply refused), 4 UNSUPPORTED (the server cannot give what is required: SMB 3.1.1, encryption, NTLMv2, a session that is not a guest's), 5 REFUSED (a bad name or request, or a mount of that name already), 6 BUSY (a mount is being made). The password is never said back or logged, and kept nowhere: wiped once the session is set up.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Mount (request 1)

Mounts `share` of `server` (a DNS name or an address, as typed), on `port` (0: 445), as `name` (empty: the server, IPv6's ':' made '-'), at /mnt/smb/NAME/SHARE, as `user` in `domain` (empty: the server's own accounts). `flags` 1: sign-only (a server that cannot encrypt is taken; one that can is still encrypted). Answered Answer once the share is mounted (OK, with a line saying the cipher and signing) or has failed - the connection (the network service's connect time), then at most 30 s for the set-up; files are served meanwhile.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | server | text8 |
| after | port | u16 |
| after | share | text8 |
| after | name | text8 |
| after | user | text8 |
| after | domain | text8 |
| after | flags | u8 |
| after | password | bytes (secret: never formatted) |

Handles, in order: answer.

## Unmount (request 2)

Unmounts `name`: the tree and session ended (a courtesy, a few seconds at most), the connection closed. OK, or NOT_FOUND.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | name | text8 |

Handles, in order: answer.

## Mounts (request 3)

What is mounted, a line each: the name, the server and port, the share, the user, the cipher and signing algorithm, and up or down (and why). Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: its status, and its text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

