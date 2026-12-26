/* The `files_unlock` protocol, version 1. The system disk's lock (K109): an encrypted system disk, opened by each user's password (its user slots, `taajfs::slots`). The file service serves two names of it. "files.unlock" (init's shell only, the log-in) takes Unlock. "files.slots" (init's shell and an administrator's session) takes SlotAdd and SlotRemove. Both take State. A plain disk answers PLAIN to all but State. Statuses: 0 OK, 1 REFUSED (not on this channel, or already unlocked), 2 WRONG (a wrong name or password: the same for both, after the same work), 3 DAMAGED (the slots or the volume changed or damaged; the log says which), 4 FULL (32 slots in use), 5 LAST (the last slot is never removed), 6 NO_SUCH (no slot by that name), 7 PLAIN (the disk is not encrypted with user slots), 8 LOCKED (not unlocked yet), 9 DISK (the disk failed the write), 10 BAD (a name of 1 to 64 bytes, a password of 1 to 1024), 11 MEMORY (the password's Argon2id found no memory at that moment: nothing opened or written; try again).
 * Written by tools/idl from idl/files_unlock.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_FILES_UNLOCK_H
#define TAAJ_PROTOCOL_FILES_UNLOCK_H

#include <taaj/wire.h>

#define FILES_UNLOCK_VERSION 1
#define FILES_UNLOCK_OP_VERSION 0
#define FILES_UNLOCK_OP_UNLOCK 1
#define FILES_UNLOCK_OP_SLOT_ADD 2
#define FILES_UNLOCK_OP_SLOT_REMOVE 3
#define FILES_UNLOCK_OP_STATE 4

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_unlock_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* The disk opened by `name`'s `password`, and its files served from then on. Answered Answer. The password is wiped as soon as it is used. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_unlock_unlock_encode(unsigned char *out, size_t room, const void *name, size_t name_length, const void *password, size_t password_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, password, password_length))
        return 0;
    return at;
}

/* `name`'s slot made, or its password changed, with a new slot's costs; written before the answer. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_unlock_slot_add_encode(unsigned char *out, size_t room, const void *name, size_t name_length, const void *password, size_t password_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, password, password_length))
        return 0;
    return at;
}

/* `name`'s slot removed, before the answer. Never the last. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_unlock_slot_remove_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* What the disk is: answered Answer with OK and the state as its one byte of data - 0 plain, 1 locked, 2 unlocked. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_unlock_state_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* What every request is answered: a status, then what it says. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t files_unlock_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

#endif
