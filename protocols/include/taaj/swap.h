/* The `swap` protocol, version 2. Swap (E5): memory a program may have more of than the machine has free, kept by swapd. Its pages go to a file on the disk when memory runs short, and come back when touched. Asked for on "swap".
 * Written by tools/idl from idl/swap.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_SWAP_H
#define TAAJ_PROTOCOL_SWAP_H

#include <taaj/wire.h>

#define SWAP_VERSION 2
#define SWAP_OP_VERSION 0
#define SWAP_OP_MEMORY 1
#define SWAP_OP_PING 2
#define SWAP_OP_HEAP 3
#define SWAP_OP_PIECE 4
#define SWAP_OP_LIVE_MEMORY 5
#define SWAP_OP_HEAP_SESSION 6

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t swap_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Version 1's, refused since version 2 (answered Given REFUSED): `life` was a channel end the asker handed swapd, and an asker that kept a second handle to it could take its own message from under swapd's receive, which then waited for ever - every program's swap with it (swapd-hostile-1). Use LiveMemory. Was: memory of `size` bytes (rounded up to whole pages), zeroed: answered Given with OK and the memory, which the asker maps writable. It lasts while the `life` channel's other end is open: closing it, or ending, gives it back. Handles: answer, life. Its length, or 0 if it does not fit. */
static inline size_t swap_memory_encode(unsigned char *out, size_t room, uint64_t size)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u64(out, room, &at, size))
        return 0;
    return at;
}

/* Init's watchdog asks: answered Given with OK, and no memory. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t swap_ping_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    return at;
}

/* What a request is answered: 0 OK, 1 FULL (the swap file has no room), 2 REFUSED; and the memory, as a handle. Handles: memory. Its length, or 0 if it does not fit. */
static inline size_t swap_given_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* Version 1's, refused since version 2 (answered Given REFUSED), for the reason Memory is: `session` was the asker's channel end. Use HeapSession. Was: a heap's session (K208): the asker's heap made of swap objects of its own. Answered Given with OK and `memory` the sending end of a pager channel of the asker's own (SEND only): it makes each piece of its heap itself - memory_paged with the SWAP flag, asking on that end - so the pages are counted against it, and registers each on `session` (Piece). The session lasts while `session`'s other end is open: closing it, or ending, gives every piece back. Handles: answer, session. Its length, or 0 if it does not fit. */
static inline size_t swap_heap_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    return at;
}

/* Sent on a heap's session, not on "swap": the piece `memory` (a swap object asking on the session's pager channel, with WRITE), `key` the key it was made with - one no other piece of the session has. Answered Given on `answer`: OK, its stretch of the file kept for it; FULL, no room (the asker uses other memory); REFUSED. Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t swap_piece_encode(unsigned char *out, size_t room, uint64_t key, uint64_t size)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u64(out, room, &at, key))
        return 0;
    if (!taaj_put_u64(out, room, &at, size))
        return 0;
    return at;
}

/* Refused since k289-1 (answered Kept REFUSED): swapd made the object, so its pages were counted against swapd, not the asker - 64 objects of up to MEMORY_MAX each, past the asker's own limit (K289). Use a HeapSession of one piece (`taaj::swap::Swap`). Was: memory of `size` bytes (rounded up to whole pages), zeroed: answered Kept with OK, `memory` the memory (which the asker maps writable) and `channel` the sending end of its life: it lasted while that end was open; closing it, or ending, gave it back. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t swap_live_memory_encode(unsigned char *out, size_t room, uint64_t size)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u64(out, room, &at, size))
        return 0;
    return at;
}

/* A heap's session (K208): the asker's heap made of swap objects of its own. Answered Kept with OK, `memory` the sending end of a pager channel of the asker's own (SEND only) - it makes each piece of its heap itself, memory_paged with the SWAP flag asking on that end, so the pages are counted against it - and `channel` the sending end of its session, on which it registers each piece (Piece). The session lasts while `channel` is open: closing it, or ending, gives every piece back. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t swap_heap_session_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    return at;
}

/* What HeapSession (and LiveMemory, refused) are answered: 0 OK, 1 FULL, 2 REFUSED (as Given); with OK, the two handles each says. Handles: memory, channel. Its length, or 0 if it does not fit. */
static inline size_t swap_kept_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

#endif
