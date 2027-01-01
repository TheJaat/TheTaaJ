# The `login` protocol

*Version 1. Written by `tools/idl` from `idl/login.idl`.*

Logging in from another machine (K185 step 4, logind-1; docs/design/k185-terminal-and-login.md, sections 4 and 5). logind serves "login.remote", given by init to the machine's sshd only: sshd carries the bytes and logind decides who a connection may start a session for. A session is started only with a proof - the bytes the client signed (RFC 4252 7: the session id, then the request up to its signature) and the signature, which logind checks again itself - by a key in the user's list, etc/ssh/authorized/NAME, and only once per session id. Every request is answered Answer. Statuses: 0 OK (started, or for Check: the key would do), 1 REFUSED (no such user, the key not listed, the proof not good or used before, an administrator while that is off, no user ever made, as many sessions as may be: which of these is logind's log's, never told), 2 LOCKED (the user's files are locked and there is no terminal to ask their password on: step 6), 3 BAD (not a request of this protocol, or its fields out of bounds), 4 FAILED (the session could not be made: its names, its home or its start; logind's log says which). On a started session's `session` channel logind sends Ended once, when the session's program has ended; sshd closing its end ends the session - a command at once, a shell after its hang-up.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Check (request 1)

Would `key` (an Ed25519 public key, 32 bytes, or an ECDSA P-256 point in SEC 1's uncompressed form, 65 bytes: ssh-ecdsa-1) let `user` in? For the client's question before it signs (USERAUTH_PK_OK). Answered Answer: OK or REFUSED. Limited per name in a minute (users::remote::CHECKS_PER_MINUTE): more are refused.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | user | text8 |
| after | key | bytes8 |

Handles, in order: answer.

## Shell (request 2)

`user`'s shell on a terminal: `keys` is its standard input (receive), `screen` its standard output (send) - the pty's shell ends - with TERM `term`. `peer` is the client's address, for logind's log. `proof` (the bytes the client signed) and `signature` (64 bytes: Ed25519's, or ECDSA's r || s over SHA-256 for a P-256 `key`) are the proof, by `key` (32 or 65 bytes, as Check's). Answered Answer; the handles are taken whatever it answers.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | user | text8 |
| after | peer | text8 |
| after | key | bytes8 |
| after | signature | bytes8 |
| after | proof | bytes8 |
| after | term | text8 |

Handles, in order: answer, keys, screen, session.

## Exec (request 3)

`user`'s `command` (`sh -c COMMAND`), with `input` (receive), `output` and `errors` (send) as its standard streams, and no terminal. The rest as Shell. Answered Answer; the handles are taken whatever it answers.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | user | text8 |
| after | peer | text8 |
| after | key | bytes8 |
| after | signature | bytes8 |
| after | proof | bytes8 |
| after | command | bytes |

Handles, in order: answer, input, output, errors, session.

## Answer (a reply)

What every request is answered.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

## Ended (a reply)

On a session's channel, once: its program ended, with this status (0-255 as the program gave it; a signal or a fault as the kernel's code, which sshd sends the client as 255).

| Byte | Field | Type |
|---|---|---|
| 0 | status | i64 |

