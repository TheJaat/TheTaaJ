# The `swap` protocol

*Version 2. Written by `tools/idl` from `idl/swap.idl`.*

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

Version 1's, refused since version 2 (answered Given REFUSED): `life` was a channel end the asker handed swapd, and an asker that kept a second handle to it could take its own message from under swapd's receive, which then waited for ever - every program's swap with it (swapd-hostile-1). Use LiveMemory. Was: memory of `size` bytes (rounded up to whole pages), zeroed: answered Given with OK and the memory, which the asker maps writable. It lasts while the `life` channel's other end is open: closing it, or ending, gives it back.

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

## Heap (request 3)

Version 1's, refused since version 2 (answered Given REFUSED), for the reason Memory is: `session` was the asker's channel end. Use HeapSession. Was: a heap's session (K208): the asker's heap made of swap objects of its own. Answered Given with OK and `memory` the sending end of a pager channel of the asker's own (SEND only): it makes each piece of its heap itself - memory_paged with the SWAP flag, asking on that end - so the pages are counted against it, and registers each on `session` (Piece). The session lasts while `session`'s other end is open: closing it, or ending, gives every piece back.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |

Handles, in order: answer, session.

## Piece (request 4)

Sent on a heap's session, not on "swap": the piece `memory` (a swap object asking on the session's pager channel, with WRITE), `key` the key it was made with - one no other piece of the session has. Answered Given on `answer`: OK, its stretch of the file kept for it; FULL, no room (the asker uses other memory); REFUSED.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | key | u64 |
| 9 | size | u64 |

Handles, in order: answer, memory.

## LiveMemory (request 5)

Refused since k289-1 (answered Kept REFUSED): swapd made the object, so its pages were counted against swapd, not the asker - 64 objects of up to MEMORY_MAX each, past the asker's own limit (K289). Use a HeapSession of one piece (`taaj::swap::Swap`). Was: memory of `size` bytes (rounded up to whole pages), zeroed: answered Kept with OK, `memory` the memory (which the asker maps writable) and `channel` the sending end of its life: it lasted while that end was open; closing it, or ending, gave it back.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | size | u64 |

Handles, in order: answer.

## HeapSession (request 6)

A heap's session (K208): the asker's heap made of swap objects of its own. Answered Kept with OK, `memory` the sending end of a pager channel of the asker's own (SEND only) - it makes each piece of its heap itself, memory_paged with the SWAP flag asking on that end, so the pages are counted against it - and `channel` the sending end of its session, on which it registers each piece (Piece). The session lasts while `channel` is open: closing it, or ending, gives every piece back.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |

Handles, in order: answer.

## Kept (a reply)

What HeapSession (and LiveMemory, refused) are answered: 0 OK, 1 FULL, 2 REFUSED (as Given); with OK, the two handles each says.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

Handles, in order: memory, channel.

