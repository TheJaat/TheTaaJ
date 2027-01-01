# The `registry` protocol

*Version 1. Written by `tools/idl` from `idl/registry.idl`.*

The service registry: who answers to which name, and who may ask. init tells it, on its admin channel, what each name is and each client's namespace; a client asks on its own channel, where only its names exist. Every request but Register, Namespace and Withdraw comes with a channel for the answer.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Register (request 1)

init's: a name, the handle that comes with it, and the rights a client's copy gets.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | rights | u32 |
| 5 | name | text |

Handles, in order: service.

## Namespace (request 2)

init's: a namespace's label, then its names.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | names | words |

Handles, in order: client.

## Lookup (request 3)

The service called `name`: answered Answer with OK and a copy of it, or NOT_FOUND.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | name | text |

Handles, in order: answer.

## List (request 4)

The names in the asker's namespace: answered Names.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Crash (request 5)

A test: the registry ends, and init starts it again.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |

Handles, in order: answer.

## Narrow (request 6)

A new namespace for a program: its label, then pairs of names - the name for the program, the name it means in the asker's namespace. Answered Answer with OK and the new channel.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | names | words |

Handles, in order: answer.

## Withdraw (request 7)

init's: the name means nothing from now on - its service went (a USB stick pulled out). The registry drops its copy of the handle and closes nothing else: what clients were given stays theirs, and closes when the service closes its end. A lookup then finds nothing; the name may be registered again.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |
| 1 | name | text |

## Give (request 8)

A new namespace with handles in it (K108, users-2): `names` is its label, then `given` names each meaning a handle sent after `answer` in the same order (a user's view of the files), then pairs as Narrow's. Only a namespace init made with "registry.give" in it may ask (login's). Each handle must be a channel's sending end; it is moved into the registry. At most 7. Answered Answer with OK and the new channel.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | given | u8 |
| 2 | names | words |

Handles, in order: answer.

## Answer (a reply)

What Lookup and Narrow are answered: 0 OK, 1 NOT_FOUND, 2 BAD_REQUEST, with a handle if OK.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

## Names (a reply)

What List is answered: OK and the names - or NOT_FOUND alone, never an OK with fewer, if they do not fit (k261-cargo-2).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | names | words |

