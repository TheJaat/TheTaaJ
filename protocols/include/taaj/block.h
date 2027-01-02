/* The `block` protocol, version 5. The disk's driver protocol (abi::block): what fs and init ask blk, ahci, nvme or usb, a sector of 512 bytes at a time or many at once through a memory object. Every request comes with a channel for the answer first. Read, Stall, Crash and CrashAt are a byte and a u64; the answer is a status (0 OK, 1 IO_ERROR, 2 OUT_OF_RANGE, 3 READ_ONLY, 4 BAD_REQUEST, 5 NO_MEDIUM, 6 UNSUPPORTED) and a payload.
 * Written by tools/idl from idl/block.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_BLOCK_H
#define TAAJ_PROTOCOL_BLOCK_H

#include <taaj/wire.h>

#define BLOCK_VERSION 5
#define BLOCK_OP_VERSION 0
#define BLOCK_OP_INFO 1
#define BLOCK_OP_READ 2
#define BLOCK_OP_WRITE 3
#define BLOCK_OP_READ_MANY 4
#define BLOCK_OP_WRITE_MANY 5
#define BLOCK_OP_STALL 6
#define BLOCK_OP_FLUSH 7
#define BLOCK_OP_CRASH 8
#define BLOCK_OP_CRASH_AT 9
#define BLOCK_OP_SHUT_DOWN 10
#define BLOCK_OP_DISCARD 11
#define BLOCK_OP_WRITE_MANY_FUA 13
#define BLOCK_OP_IDENTITY 14

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* What disk this is: answered Described. The request is its byte alone. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_info_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* One sector, answered Answer with its 512 bytes. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_read_encode(unsigned char *out, size_t room, uint64_t sector)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u64(out, room, &at, sector))
        return 0;
    return at;
}

/* One sector written: its 512 bytes follow. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_write_encode(unsigned char *out, size_t room, uint64_t sector, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u64(out, room, &at, sector))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `count` sectors (1 to SECTORS_MAX) from `first`, into the memory object. Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t block_read_many_encode(unsigned char *out, size_t room, uint64_t first, uint32_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u64(out, room, &at, first))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    return at;
}

/* `count` sectors from the memory object, written from `first`. Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t block_write_many_encode(unsigned char *out, size_t room, uint64_t first, uint32_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u64(out, room, &at, first))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    return at;
}

/* A test: answered, then nothing for `ticks` (STALL_MAX at most). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_stall_encode(unsigned char *out, size_t room, uint64_t ticks)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_u64(out, room, &at, ticks))
        return 0;
    return at;
}

/* Answered once every write answered before is on the medium. Its byte alone; only on the channel that may write. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_flush_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    return at;
}

/* A test (K82): the driver dies in the middle of the `writes`th write from now. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_crash_encode(unsigned char *out, size_t room, uint64_t writes)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_u64(out, room, &at, writes))
        return 0;
    return at;
}

/* A test: the driver dies in the next write that covers `sector`. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_crash_at_encode(unsigned char *out, size_t room, uint64_t sector)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_u64(out, room, &at, sector))
        return 0;
    return at;
}

/* The machine is about to be switched off (K8): flushed, and the disk told. Its byte alone; init sends it. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_shut_down_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 10))
        return 0;
    return at;
}

/* Since version 3 (J117, TRIM): `count` sectors from `first` no longer needed - the disk may throw them away (an SSD erases them ahead of time). Answered OK (taken: reads of them may now return anything) or UNSUPPORTED; never waits for the medium. Only on the channel that may write; a disk whose Described says no discard answers UNSUPPORTED. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_discard_encode(unsigned char *out, size_t room, uint64_t first, uint32_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 11))
        return 0;
    if (!taaj_put_u64(out, room, &at, first))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    return at;
}

/* Since version 4 (j115-commit-2): as WriteMany - the same fields and memory object - but answered only once its sectors are on the medium, not in the disk's cache (the disk's Force Unit Access: what a Flush after the write would give, for this write alone). Says nothing of any other write. Only where Described says the disk takes it - UNSUPPORTED elsewhere; only on the channel that may write. (Request 12, abi::block's FAIL, is a test's, and not described here.) Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t block_write_many_fua_encode(unsigned char *out, size_t room, uint64_t first, uint32_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 13))
        return 0;
    if (!taaj_put_u64(out, room, &at, first))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    return at;
}

/* Since version 5 (installer-gui-1): what the disk says it is, answered Answer - its payload the model's length (u8, at most 40) and bytes, the serial number's length and bytes, and the disk's own logical block size (u32): abi::block::identity_parse reads it. The texts are the disk's, printable ASCII or empty, and untrusted. UNSUPPORTED from a driver that knows nothing of its disk (virtio's blk). Its byte alone; on either channel. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t block_identity_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 14))
        return 0;
    return at;
}

/* What Info is answered; since version 2 (K10), how many requests the driver takes at once - 1 for one that answers each before it reads the next; since version 3 (J117), whether it takes Discard (1) or not (0), the sectors a discard is best aligned to and a multiple of (its granularity, at least 1), and the most sectors one Discard may name; since version 4 (j115-commit-2), whether it takes WriteManyFua (1) or not (0). A client reading only the first fields still works: one that wants the later ones checks the answer's length (abi::block::INFO_SIZE_V2, INFO_SIZE_V3, INFO_SIZE), as version 3's servers answer without the last byte. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t block_described_encode(unsigned char *out, size_t room, uint8_t status, uint64_t sectors, uint8_t read_only, uint8_t depth, uint8_t discard, uint32_t discard_granularity, uint32_t discard_max, uint8_t write_many_fua)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, sectors))
        return 0;
    if (!taaj_put_u8(out, room, &at, read_only))
        return 0;
    if (!taaj_put_u8(out, room, &at, depth))
        return 0;
    if (!taaj_put_u8(out, room, &at, discard))
        return 0;
    if (!taaj_put_u32(out, room, &at, discard_granularity))
        return 0;
    if (!taaj_put_u32(out, room, &at, discard_max))
        return 0;
    if (!taaj_put_u8(out, room, &at, write_many_fua))
        return 0;
    return at;
}

/* What the other requests are answered: a status and, for Read, the sector. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t block_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *payload, size_t payload_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, payload, payload_length))
        return 0;
    return at;
}

#endif
