# The `block` protocol

*Version 3. Written by `tools/idl` from `idl/block.idl`.*

The disk's driver protocol (abi::block): what fs and init ask blk, ahci, nvme or usb, a sector of 512 bytes at a time or many at once through a memory object. Every request comes with a channel for the answer first. Read, Stall, Crash and CrashAt are a byte and a u64; the answer is a status (0 OK, 1 IO_ERROR, 2 OUT_OF_RANGE, 3 READ_ONLY, 4 BAD_REQUEST, 5 NO_MEDIUM, 6 UNSUPPORTED) and a payload.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Info (request 1)

What disk this is: answered Described. The request is its byte alone.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Read (request 2)

One sector, answered Answer with its 512 bytes.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | sector | u64 |

Handles, in order: answer.

## Write (request 3)

One sector written: its 512 bytes follow.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | sector | u64 |
| 9 | data | bytes |

Handles, in order: answer.

## ReadMany (request 4)

`count` sectors (1 to SECTORS_MAX) from `first`, into the memory object.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | first | u64 |
| 9 | count | u32 |

Handles, in order: answer, memory.

## WriteMany (request 5)

`count` sectors from the memory object, written from `first`.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | first | u64 |
| 9 | count | u32 |

Handles, in order: answer, memory.

## Stall (request 6)

A test: answered, then nothing for `ticks` (STALL_MAX at most).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | ticks | u64 |

Handles, in order: answer.

## Flush (request 7)

Answered once every write answered before is on the medium. Its byte alone; only on the channel that may write.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |

Handles, in order: answer.

## Crash (request 8)

A test (K82): the driver dies in the middle of the `writes`th write from now.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | writes | u64 |

Handles, in order: answer.

## CrashAt (request 9)

A test: the driver dies in the next write that covers `sector`.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | sector | u64 |

Handles, in order: answer.

## ShutDown (request 10)

The machine is about to be switched off (K8): flushed, and the disk told. Its byte alone; init sends it.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |

Handles, in order: answer.

## Discard (request 11)

Since version 3 (J117, TRIM): `count` sectors from `first` no longer needed - the disk may throw them away (an SSD erases them ahead of time). Answered OK (taken: reads of them may now return anything) or UNSUPPORTED; never waits for the medium. Only on the channel that may write; a disk whose Described says no discard answers UNSUPPORTED.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |
| 1 | first | u64 |
| 9 | count | u32 |

Handles, in order: answer.

## Described (a reply)

What Info is answered; since version 2 (K10), how many requests the driver takes at once - 1 for one that answers each before it reads the next; since version 3 (J117), whether it takes Discard (1) or not (0), the sectors a discard is best aligned to and a multiple of (its granularity, at least 1), and the most sectors one Discard may name. A client reading only the first fields still works.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | sectors | u64 |
| 9 | read_only | u8 |
| 10 | depth | u8 |
| 11 | discard | u8 |
| 12 | discard_granularity | u32 |
| 16 | discard_max | u32 |

## Answer (a reply)

What the other requests are answered: a status and, for Read, the sector.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | payload | bytes |

