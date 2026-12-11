# The `swap` protocol

*Version 1. Written by `tools/idl` from `idl/swap.idl`.*

Swap (E5): memory a program may have more of than the machine has free, kept by swapd. Its pages go to a file on the disk when memory runs short, and come back when touched. Asked for on "swap".

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Memory (request 1)

Memory of `size` bytes (rounded up to whole pages), zeroed: answered Given with OK and the memory, which the asker maps writable. It lasts while the `life` channel's other end is open: closing it, or ending, gives it back.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | size | u64 |

Handles, in order: answer, life.

## Ping (request 2)

Init's watchdog asks: answered Given with OK, and no memory.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |

Handles, in order: answer.

## Given (a reply)

What a request is answered: 0 OK, 1 FULL (the swap file has no room), 2 REFUSED; and the memory, as a handle.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

Handles, in order: memory.

