# The `files_unlock` protocol

*Version 1. Written by `tools/idl` from `idl/files_unlock.idl`.*

The system disk's lock (K109): an encrypted system disk, opened by each user's password (its user slots, `taajfs::slots`). The file service serves two names of it. "files.unlock" (init's shell only, the log-in) takes Unlock. "files.slots" (init's shell and an administrator's session) takes SlotAdd and SlotRemove. Both take State. A plain disk answers PLAIN to all but State. Statuses: 0 OK, 1 REFUSED (not on this channel, or already unlocked), 2 WRONG (a wrong name or password: the same for both, after the same work), 3 DAMAGED (the slots or the volume changed or damaged; the log says which), 4 FULL (32 slots in use), 5 LAST (the last slot is never removed), 6 NO_SUCH (no slot by that name), 7 PLAIN (the disk is not encrypted with user slots), 8 LOCKED (not unlocked yet), 9 DISK (the disk failed the write), 10 BAD (a name of 1 to 64 bytes, a password of 1 to 1024), 11 MEMORY (the password's Argon2id found no memory at that moment: nothing opened or written; try again).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Unlock (request 1)

The disk opened by `name`'s `password`, and its files served from then on. Answered Answer. The password is wiped as soon as it is used.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | name | text8 |
| after | password | bytes (secret: never formatted) |

Handles, in order: answer.

## SlotAdd (request 2)

`name`'s slot made, or its password changed, with a new slot's costs; written before the answer. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | name | text8 |
| after | password | bytes (secret: never formatted) |

Handles, in order: answer.

## SlotRemove (request 3)

`name`'s slot removed, before the answer. Never the last. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | name | text |

Handles, in order: answer.

## State (request 4)

What the disk is: answered Answer with OK and the state as its one byte of data - 0 plain, 1 locked, 2 unlocked.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Answer (a reply)

What every request is answered: a status, then what it says.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | data | bytes |

