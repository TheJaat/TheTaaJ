# The `audit` protocol

*Version 1. Written by `tools/idl` from `idl/audit.idl`.*

The audit log (K113): what init, the registry and the packages service do with their power, kept by auditd. Records come on "audit.in", which only they hold; reading takes "audit".

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Ping (request 1)

Init's watchdog asks: answered Answer with OK.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Record (request 2)

A record: one line of what was done. Never answered.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | text | text |

## Read (request 3)

The records kept from number `from` on; answered Answer with OK and a line each: NUMBER TICKS TEXT.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | from | u64 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: 0 OK, 2 REFUSED; and text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

