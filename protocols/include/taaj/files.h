/* The `files` protocol, version 3. The file protocol: what a file service (fs, tmp, dev, proc) is asked, on the root channels init makes and on each opened file's own. Every request is laid out the same: its byte, a path (from the channel's directory, its length in two bytes), a number and data, whose meaning depends on the request; and a channel for the answer first among its handles. Answers in place (j115-13, an addition to version 3): on an opened file's or directory's own channel - never a root channel, which many share - a request whose byte has 128 added (HERE) brings no answer channel, its handles are only its own, and it is answered on that channel itself; a client sends one only on a channel whose Open took flag 256 (HERE). Every request is answered so but a lock's and a Scrub's or Trim's, refused BadRequest; one marked so on a root channel is let go unanswered, its handles closed.
 * Written by tools/idl from idl/files.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_FILES_H
#define TAAJ_PROTOCOL_FILES_H

#include <taaj/wire.h>

#define FILES_VERSION 3
#define FILES_OP_VERSION 0
#define FILES_OP_LIST 65
#define FILES_OP_READ 66
#define FILES_OP_WRITE 67
#define FILES_OP_TRUNCATE 68
#define FILES_OP_REMOVE 69
#define FILES_OP_STAT 70
#define FILES_OP_STALL 71
#define FILES_OP_ACCESS 72
#define FILES_OP_MKDIR 73
#define FILES_OP_RENAME 74
#define FILES_OP_READ_INTO 75
#define FILES_OP_TOUCH 76
#define FILES_OP_STREAM_OUT 77
#define FILES_OP_STREAM_IN 78
#define FILES_OP_WRITE_FROM 79
#define FILES_OP_OPEN 80
#define FILES_OP_WATCH 81
#define FILES_OP_CHMOD 82
#define FILES_OP_CHOWN 83
#define FILES_OP_UTIMES 84
#define FILES_OP_SYMLINK 85
#define FILES_OP_READLINK 86
#define FILES_OP_CRASH 87
#define FILES_OP_LINK 88
#define FILES_OP_MAP 89
#define FILES_OP_ATTRS 90
#define FILES_OP_ATTR_READ 91
#define FILES_OP_ATTR_WRITE 92
#define FILES_OP_ATTR_REMOVE 93
#define FILES_OP_QUERY 94
#define FILES_OP_INDEXES 95
#define FILES_OP_MKINDEX 96
#define FILES_OP_RMINDEX 97
#define FILES_OP_LIVE 98
#define FILES_OP_SPACE 99
#define FILES_OP_SCRUB 100
#define FILES_OP_TRIM 101
#define FILES_OP_QUOTA_GET 102
#define FILES_OP_QUOTA_SET 103
#define FILES_OP_RESIZE 104
#define FILES_OP_FLOCK 105
#define FILES_OP_LOCK 106
#define FILES_OP_WRITE_WHOLE 107
#define FILES_OP_READ_INTO_AT 108
#define FILES_OP_SNAPSHOT 109
#define FILES_OP_CLONE 110
#define FILES_OP_ROLLBACK 111
#define FILES_OP_USER_KEY 113
#define FILES_OP_SHM_OPEN 114
#define FILES_OP_SHM_SIZE 115
#define FILES_OP_SHM_UNLINK 116
#define FILES_OP_SOCK_BIND 117
#define FILES_OP_SOCK_CONNECT 118
#define FILES_OP_DROP_CACHE 119
#define FILES_OP_RING 120
#define FILES_OP_CHANGES 121
#define FILES_OP_REMOVE_KIND 122
#define FILES_OP_POOL 123

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* The entries of the directory `name`, from entry `number` on: an Answer whose payload is, for each, a text8 name, its kind (u8) and size (u64), as many as fit; an empty payload is the end. With `data` the one byte 1 (LIST_IDS, version 3) each entry is followed by its file (u64, as Described's) and the payload starts with a 0 byte - no name is empty, so an older service's answer, which ignores `data`, is told apart. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_list_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 65))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Up to READ_MAX bytes of `name` from offset `number`: fewer means the end of the file. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_read_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 66))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `data` written into `name` at offset `number` (or APPEND), made if not there: a Written. From fs-meta-1 (an addition to version 3) fs answers it with the Described of the file after the write, whose first word is the Written's count, the new size: a client that reads only the Written reads the same; a writer keeps the rest as the answer to a Stat of the file, tagged as J115 says (Changes) with the count after it if that is one more than before it. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_write_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 67))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s size set to `number`, made if not there; growing fills with zeros. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_truncate_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 68))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name` removed; a directory only if empty. `number` 0: where the service keeps an intent log (fs-meta-1), held as a plain write is - answered before its commit, on the disk within 50 ms or at the next fsync or other change (POSIX's unlink); `number` 2 (REMOVE_COMMIT): on the disk before its answer, for a program that orders other steps after it (a service from before commits every Remove before its answer); bits 4 (REMOVE_FILE) and 8 (REMOVE_DIRECTORY), as RemoveKind's below - which is how a client asks them: a service from before fs-small-1 ignores them here. `number` 1 (k184-wipe-1, `rm --wipe`, for key material): a file - not a directory (IsDirectory), not one open (Busy), not through a user's view (NotPermitted: it writes over the whole free space, as Trim's wipe) - removed and its bytes wiped: the removal and a record that a wipe of the free space is owed go to the disk in one commit, the wipe is stepped between requests, and a crash leaves it owed to the next mount. Answered 0x57495045 ("WIPE", u64 LE) then a byte: 0 the wipe under way, 1 the same but another name or a snapshot still reaches the bytes, 2 removed only (an encrypted volume's free blocks hold nothing readable). A service from before this removes and answers nothing: not wiped. NotSupported where there is no disk of TaajFS's. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_remove_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 69))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* What `name` is: a Described. `number` 1 (STAT_FOLLOW) follows a symbolic link it ends in. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_stat_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 70))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A test: answered, then nothing for `number` ticks (STALL_MAX at most). Only where files may be changed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_stall_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 71))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* What this channel allows: an Answer of one byte, 1 if it is read-only. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_access_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 72))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* An empty directory made at `name`, in a directory that exists. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_mkdir_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 73))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name` given the path in `data` instead, in one step, replacing what is there as POSIX's rename does. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_rename_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 74))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The memory object fills with `name`'s bytes from offset `number`, at the same offset in it, up to READ_INTO_MAX: a Written of how many. Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t files_read_into_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 75))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name` marked changed now, nothing in it changed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_touch_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 76))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name` as a program's output: each stream DATA on `stream` added to its end until it closes; `number` 0 empties it first, 1 keeps it. Handles: answer, stream. Its length, or 0 if it does not fit. */
static inline size_t files_stream_out_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 77))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name` as a program's input: its bytes from offset `number` sent on `stream` as DATA, which closes at the end. Handles: answer, stream. Its length, or 0 if it does not fit. */
static inline size_t files_stream_in_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 78))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Bytes from the memory object written into `name` at offset `number` (or APPEND): `data` is where in the object, u64, and how many, u64; up to WRITE_FROM_MAX. A Written. Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t files_write_from_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 79))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* What `name` names, as a channel of its own (`node`): `number` is open's flags. A Described of it. Flag 128 (NOFOLLOW, version 3): a symbolic link as the last name is refused IsLink (30), in this request, not followed; links on the way are. Flag 256 (HERE, j115-13): the client will ask requests on `node` answered in place; a service that cannot refuses the Open BadRequest, having done nothing, as one from before does - asked again without it. Flag 512 (TWIN, j115-13), with the name "" and only HERE besides: a second channel to the directory the request came on, the same in path, rights and view - a client's private root for its path requests in place; refused BadRequest where not served so, Busy past three quarters of the open-files table. Flag 1024 (SOCKETS, unix-named-2), with TWIN: a twin for the client's named sockets' requests, which go on no other channel: Busy only with the open-files table full. Flag 2048 (FIRST, fs-meta-1, an addition to version 3): the Described is followed by the whole file, read in this request, if it is a plain file of 1 to 4096 bytes opened only to read and not through a user's view - nothing more otherwise; a client whose kept Stat answers (Changes) say the file is unchanged answers its reads from those bytes. A service from before refuses the flag BadRequest, having done nothing, and is asked again without it. Handles: answer, node. Its length, or 0 if it does not fit. */
static inline size_t files_open_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 80))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Each change to `name`, told on `events` after it is on the disk (J69). A Described of it. Handles: answer, events. Its length, or 0 if it does not fit. */
static inline size_t files_watch_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 81))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s mode set to `number` (0o7777 at most; kept, not enforced). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_chmod_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 82))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s owner set to `number`'s low 32 bits, its group to the high. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_chown_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 83))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s times set: `data` is when it was read, then when it changed, u64 nanoseconds since 1970 each; TIME_LEAVE leaves one. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_utimes_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 84))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A symbolic link made at `name`, pointing at `data` (1 to SYMLINK_MAX bytes). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_symlink_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 85))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* What the symbolic link `name` points at: an Answer of those bytes; BadRequest if it is no link. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_readlink_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 86))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A test of K148: the service dies serving it, unanswered; refused (Poisoned) after it has twice. Only where files may be changed. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_crash_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 87))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s file given a second name (J109), the path in `data`: as Rename. Not a directory (IsDirectory); NotPermitted where the store has no hard links. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_link_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 88))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s bytes from offset `number` (a multiple of 4096), for the length in `data` (u64 LE, at most 4 MiB), as a sealed memory object - the same one for everyone asking for the same bytes of the same, unchanged file (J79): a Written of how many of its bytes are the file's, and the object. NotPermitted where the store keeps none; Busy when the service holds all it may. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_map_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 89))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s attributes (J111), by name: an Answer whose payload is, for each, a text8 name, its type (u32, four letters) and its value's size (u16). None where the store keeps none. A directory has them as a file does where the store keeps them (TaajFS version 23, /tmp; taajfs-attrs-2), the root's at the name "". Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_attrs_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 90))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* One attribute of `name`, its name in `data`: an Answer of its type (u32) and value; NoAttribute if there is none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_attr_read_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 91))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name` given an attribute of type `number`: `data` is its name (text8) and then its value. In place of one of the same name; TooBig if they no longer fit; NotSupported where the store keeps none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_attr_write_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 92))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* An attribute taken from `name`, its name in `data`; NoAttribute if there was none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_attr_remove_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 93))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The files under the directory `name` that match the query in `data` (J112: `MAIL:from == "alice" && rating > 3`): an Answer of their paths from that directory, each a text16, from the `number`th match on, as many as fit - none when there are no more. Answered from the volume's indexes: BadQuery if it is not a query, NotIndexed if no index can answer it, NotSupported where the store keeps none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_query_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 94))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The attributes indexed on the volume `name` is on: an Answer of, for each, a text8 name and the type the index holds (u32). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_indexes_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 95))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The attribute named in `data` indexed, of type `number`, on the volume `name` is on. Exists if it is already; BadName for name, size and modified, which a query takes for a file's own. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_mkindex_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 96))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The index of the attribute named in `data` dropped; NoAttribute if there is none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_rmindex_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 97))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A live query (J113): the files under the directory `name` that match the query in `data`, told on `events` - ENTERED (6) and the path from the directory for each, then CURRENT (8) - and after each commit that changes the answer, ENTERED and LEFT (7); ENDED (9) when it cannot be answered any more. `number` is flags: 1 (LIVE_MOVES, live-links-1, an addition to version 3) asks that a match renamed in the directory that still matches be told as MOVED (10), the old path, a 0 byte and the new - not LEFT and ENTERED; a service of before ignores it and says LEFT and ENTERED, and without it none is sent (a client of before takes an event it does not know for ENDED). Any other bit: BadRequest. Refused as Query is; Busy when the service keeps as many as it may. A Status alone. Handles: answer, events. Its length, or 0 if it does not fit. */
static inline size_t files_live_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 98))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* How big the volume `name` is on is, and how much room is left (K227: df, statvfs): an Answer of the block size (u32), the blocks, the free blocks and those a program may use (u64 each), the longest name (u32) and flags (u32: 1 read-only), little-endian; then (volid-1) the volume's id, 16 bytes, zeros where it has none - a client of before reads the first 36. NotSupported where the store cannot say. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_space_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 99))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A scrub of the volume `name` is on (J116): each metadata block read with its copy, and the bad one of a pair written again from the good one - in steps, between other requests. Answered when it is done: an Answer whose payload is four u64s - pairs read, mended, lost (neither good), unknown (no check to tell). A volume without copies: NotSupported; a channel for reading: ReadOnly; a scrub already running: Busy. (99 is left for Space, df-1's request 35 under version 1.) Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_scrub_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 100))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Every free block of the volume `name` is on told to its disk (fstools-1: fstrim), but those a tree a crash could come back to reaches - in steps, between other requests. Answered when done: an Answer of how many (u64). NotSupported for a disk that takes no discards; Busy while one runs. Only on the root channel that may change files (ReadOnly on one for reading, NotPermitted on an opened file's), as QuotaGet, QuotaSet and Resize. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_trim_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 101))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The quotas of the volume `name` is on (fstools-1): `number` an owner, or all (u64 max). An Answer of, for each, the owner (u32), the limits in blocks and files and the blocks and files used (u64 each). NotSupported where the volume keeps none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_quota_get_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 102))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* An owner's limits set (fstools-1): `number` the owner, `data` the limits in blocks and in files (u64 each, 0 for none). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_quota_set_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 103))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The volume `name` is on made bigger, online (fstools-1: growfs): to `number` blocks, or (0) as many as its disk or partition holds. An Answer of the old count and the new (u64 each). Smaller only with `data` [1] (shrink-1: shrinkfs) - what is past the new end moved below it first, Full if it does not fit; smaller without it: BadRequest. Past the disk: TooBig. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_resize_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 104))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* flock's lock of the whole of what this channel has open, held by the channel (locks-1): `number` 1 shared or 2 exclusive, + 4 not to wait; or 8 to let go. Ok when held; WouldBlock (26) when another's is in the way and it may not wait; Deadlock (27) when waiting would never end. Otherwise the answer waits until the lock can be had. Let go when the channel closes. (105: after every number version 2 uses.) Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_flock_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 105))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* fcntl's record locks on this channel's open file, held by the channel: `number` 0 GET, 1 SET, 2 SET_WAIT; `data` the lock, a type (u8: 0 read, 1 write, 2 unlock), its start and length (u64 LE each, length 0 to the end), and optionally the process's key (u64 LE): then the key owns it, on any of its channels, and a close of one lets go of all it holds on the file (POSIX's); else the channel does. GET: an Answer of the first lock in the way, the same three fields (type 2 if none). SET and SET_WAIT: as Flock. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_lock_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 106))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* `name`'s whole contents made `data`, the file made if it is not there (write-whole-1): a TRUNCATE to 0 and a WRITE at 0 in one request, so one commit. A Written: the size. Refused as Write is. (105 and 106 are locks-1's.) Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_write_whole_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 107))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* ReadInto with the object's place named (cp-big-2): `name`'s bytes from offset `number` into the memory object at `data`'s place - where, u64, and how many, u64, up to READ_INTO_MAX - so a big file is read through a window. A Written of how many; a place past the object a BadRequest. Handles: answer, memory. Its length, or 0 if it does not fit. */
static inline size_t files_read_into_at_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 108))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The snapshots of the volume `name` is on (J114, snap-3), by `number`: 0 take, 1 list, 2 delete, 3 list with times (j114-rest-1). Take and delete name the snapshot in `data` (one name, as a path's); list answers an Answer whose payload is each snapshot's name as a text8; list with times, each record when it was taken - nanoseconds since 1970, u64 LE, 0 if not known - then the name as a text8 (an older service: BadRequest). Only on the root channel that may change files, as Resize (ReadOnly on one for reading, NotPermitted on an opened file's); NotSupported where the store keeps none (not TaajFS). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_snapshot_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 109))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The writable clones of the volume `name` is on (J114, snap-3), by `number`: 0 make - `data` the snapshot's name as a text8, then the clone's; 1 list, answered as Snapshot's; 2 delete, `data` the clone's name; 3 list with times (when each was made), as Snapshot's. A clone's files are at `.clones/NAME/...` on the volume (j114-rest-1). Refused as Snapshot is. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_clone_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 110))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The volume `name` is on rolled back to a snapshot (J114, snap-3): `data` the snapshot's name as a text8, then the name to keep the live tree by as a snapshot, in the same commit (empty: one made from the time, rolled-back-SECONDS); `number` 1 keeps none. Answered an Answer whose payload is the kept snapshot's name (empty for none). Refused as Snapshot is. (112 is snap-3's, spare.) Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_rollback_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 111))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Per-user keys on the volume `name` is on (K184, k184-2), by `number`: 0 add - `data` a user's number (u16 LE) then their 32-byte key, from their key ring (keyring's VolumeKey) - and their files open; since k184-3 each add is a session, counted: a user's second session must bring the same key (Exists if not, nothing counted); 1 remove - `data` the number - one session fewer, and when it was the last: what waits to be written of theirs written first, then what is cached of it forgotten and the key let go; 2 set - `name` an empty directory, `data` the number (0: none) - every file and directory made in it takes that key; since k184-wipe-1 `name` may be a directory with files in it (a home made before per-user keys), which needs the user's key loaded (Locked if not): it takes the key at once and its files are sealed with it one by one between requests, a record on the volume keeping what is left for the user's next log-in if their last session ends first; the Answer's payload a byte, 1 if such a re-seal was begun (or is under way), 0 if not; 3 the volume's 16-byte id, which a user's key is derived for, as the Answer's payload. A file whose user's key is not loaded is refused Locked (29). Refused as Snapshot is; NotSupported on a volume made without per-user keys. (113: 112 is snap-3's, spare.) Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_user_key_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 113))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A shared memory object (J59, POSIX shm_open), by name: `name` one name - 1 to 255 bytes, no '/' or NUL, not `.` or `..` (BadName) - in the file service's /shm, kept in memory only: gone when the service is, never on a disk. `number` 1 CREATE (made if not there, `data` its mode, u32 LE, kept as a file's is), 2 EXCLUSIVE (with CREATE: Exists if there), 4 WRITE (to write it). As for files, the channel is the permission: CREATE and WRITE need one that may change files (ReadOnly). A Described: its size (0 until a ShmSize) and mode, and as its stamp the object's id - never given twice while the service runs, and brought back by ShmSize; and, once it has a size, the object - the same one for everyone who opens the name, so what one writes all see: with WRITE and READ if WRITE was asked, READ alone if not. NotFound without CREATE for a name not there; Full past 256 names. Any other service: NotSupported. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_shm_open_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 114))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A shared memory object's size (J59, POSIX ftruncate on it), `number` bytes, 1 to 1 GiB (TooBig), `data` the object's id from its ShmOpen (u64 LE; BadRequest without): NotFound if the name is now another object's, so a program never sizes an object it did not open. The object is made then, zero-filled, and given as with ShmOpen - a Written of its size, and the object. Once made its size does not change (others may have it mapped): the same size again is Ok, another NotSupported. Full past the service's limit on all of /shm together (whole pages), or past an eighth of the memory the service has left; ReadOnly on a channel that may not change files; NotFound for a name not there. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_shm_size_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 115))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A shared memory object's name removed (J59, POSIX shm_unlink): the name is free at once - a ShmOpen with CREATE makes a new object - and the object itself stays for as long as anyone holds it. ReadOnly on a channel that may not change files; NotFound if not there. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_shm_unlink_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 116))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A named AF_UNIX socket's name made (unix-named-1, POSIX bind on a path): `name` becomes a socket node - kind 3 in a Described and a listing, holding nothing - where the channel may make a file, as Open with CREATE would (ReadOnly, NotFound; Exists for any name there, socket or not: C's EADDRINUSE). `number` the socket's type, 1 SOCK_STREAM or 5 SOCK_SEQPACKET; `data` its mode (u32 LE) and the binder's pid (u32 LE). After the answer channel, `port`: an end of a channel whose other end the binder keeps - the listener's port, which the service keeps in memory only, for as long as the node is there (a Remove lets go of it; a Rename moves it) and the binder holds its end, and to which it sends nothing but SockConnect's connections. NotSupported where the store has no socket nodes; Full past the service's table of ports, or past 32 ports of one client - the channel the bind came on and every channel opened from it: a session's view and /tmp, shared by all its programs; a program's private root (a program given a root sends its binds there, each its own client); the root's own, shared by every program that sends one there - asked before the node is made, so a refused bind makes nothing; BadRequest for a port that is not a channel's end with SEND and RECEIVE. A socket's node has one name: Link of it is NotPermitted. Handles: answer, port. Its length, or 0 if it does not fit. */
static inline size_t files_sock_bind_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 117))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A connection to the named socket `name` (unix-named-1, POSIX connect on a path): the channel must reach the node and may write it, as opening it to write would need (NotFound, ReadOnly: C's ENOENT, EACCES). `number` the type, as SockBind's; `data` the connector's pid (u32 LE). After the answer channel, `connection`: the connector's end of a channel it made, which the service sends on to the listener's port - one message, the byte 255 (no request's: HERE with 127, reserved below) and the connector's pid (u32 LE), and the end as its one handle - and keeps nothing of. Answered Ok and the listener's pid (u32 LE). Refused (31, ECONNREFUSED) for a node that is no socket, or whose listener is gone, or whose port was bound for another node than the one at the name now (a roll back, a clone or a mount brought it), or for an end the kernel would not move; WrongType (32, EPROTOTYPE) for a listener of another type; WouldBlock if the port's queue is full or the kernel has no room for now; BadRequest for a connection that is not a channel's end. A pid is what the program's library said, never proof. Handles: answer, connection. Its length, or 0 if it does not fit. */
static inline size_t files_sock_connect_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 118))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* The service's block cache emptied of every block it keeps only to be read again (fs-cache-2, an addition to version 3), each one's page given back to the machine; those held to be written stay, and the cache grows again as it is used; the copies kept for Map go too. `name` empty, `number` 0. An Answer of the bytes given back (u64), what the service's memory fell by; 0 for a service with no cache. For `hibernate`: before the kernel's snapshot, whose image holds every page in use, and before a resume, which needs a free frame for each page of the image. ReadOnly on a channel that may not change files; NotPermitted through a user's view. A service from before refuses it BadRequest. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_drop_cache_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 119))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A ring for this channel's requests (K251 step 3, k251-rings-1): asked only in place (HERE), on an open file's or directory's own channel, `name` "", with one handle, the service's end of a new channel - the doorbell. Answered Ok with a memory object of 135168 bytes: two rings (the `ring` crate's layout), requests from offset 0 (65536 bytes of data), answers from 65728 (65536). A record's tag is the client's number for a request, and its answer's; a request's bytes are the request as it would be sent without HERE, an answer's the answer as it would come. Only List, Read, Write, Truncate, Remove, Stat, Mkdir, Rename, Touch, Chmod, Chown, Utimes, Symlink, Readlink, Link, Attrs, AttrRead, AttrWrite, AttrRemove and WriteWhole come through it (anything else is answered BadRequest there), each served as on this channel; at most 32 owed answers. The client rings the service - a message of one byte on the doorbell - only when the request ring's sleeping word is set, and after reading answers when its waiting word is; the service wakes a client whose answer ring's sleeping word is set with a shared futex on that word. The ring goes when this channel or the doorbell closes. BadRequest on a root channel or without the doorbell; Busy past 16 rings in the service. Handles: answer, doorbell. Its length, or 0 if it does not fit. */
static inline size_t files_ring_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 120))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* What changed where (J115, j115-rest-1, an addition to version 3): asked only in place (HERE), on a client's private root - a twin of the root (Open with TWIN), not through a user's view - `name` "", `number` 0, no handle but the channel. Answered Ok with a memory object of at least 524320 bytes the client may only map to read: the service's table of changes (`fileserver::changes`). Word 0 is "TAAJCHG1"; word 1 the count of changes; word 2 the number of the last change that may have changed anything; then 32768 words, per hash of a path, the number of its last change or a change of a name in it; then 32768 more, the number of its last change that may change what is under it. A client keeps a STAT's answer tagged with word 1 read before it asked, and answers from it again while none of the words its path reaches is past the tag. NotSupported where the service keeps no table, or through a view; BadRequest from a service before it, or asked otherwise. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_changes_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 121))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Remove with unlink's or rmdir's check (fs-small-1, an addition to version 3), laid out as Remove and served as Remove with its `number`: bit 4 (REMOVE_FILE) only if `name` itself - a symbolic link as itself - is not a directory, IsDirectory and nothing removed if it is; bit 8 (REMOVE_DIRECTORY) only if it is one, NotDirectory if not; one of the two, with bit 2 (REMOVE_COMMIT) or without - neither, both, or any other bit is BadRequest. Checked in the same request as the removal, so a directory put there between a look and the removal is never taken by unlink. A request of its own, not Remove's bits alone, so that a service from before refuses it (BadRequest) rather than removing a directory unlink was asked: a client then looks (Stat) and removes (Remove) as before, and remembers the channel for a while. Not through a ring (BadRequest there). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_remove_kind_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 122))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* A pool's administration (fs-pool-1, phase 3, an addition to version 3): `name` the pool's mount point; `number`'s low byte the kind - 0 STATUS (an Answer of text: the groups, the members with their states and counts, the walk), 1 SCRUB (every block the tree reaches read on every side, a bad side mended, in the background; answered at once), 2 REPLACE (`data` text8s: the member, the new disk), 3 ATTACH (the member, the new disk), 4 DETACH, 5 OFFLINE, 6 ONLINE (text8: the member), 7 ADD (columns u16, sides u16, the stripe unit u32, then a text8 per disk; columns and sides 0 finish the EMPTY group), 8 IMPORT (text8s: the members of the side kept, for a pool refused at start for a split brain); bit 8 (FORCE) a new disk that holds something written over, bit 9 (DISCARD) ONLINE's member taken back as a new disk; any other bit BadRequest. A change is answered with a byte - 0 done, 1 refused (nothing changed) - and the words. A member is named by its id (32 hex digits) or its disk; a disk as /mnt names it (disk, disk.2, disk.2:1). Only on the root channel that may change files (ReadOnly on one for reading, NotPermitted on an opened file's), as QuotaSet; NotSupported for a volume on no pool. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t files_pool_encode(unsigned char *out, size_t room, const void *name, size_t name_length, uint64_t number, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 123))
        return 0;
    if (!taaj_put_text16(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_u64(out, room, &at, number))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* What most requests are answered: a Status (0 Ok ... 25 NameTooLong, 26 WouldBlock, 27 Deadlock, 28 NoMedium, 29 Locked, 30 IsLink, 31 Refused, 32 WrongType), then what the request says. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t files_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *payload, size_t payload_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, payload, payload_length))
        return 0;
    return at;
}

/* What Write, WriteWhole, WriteFrom, ReadInto and ReadIntoAt are answered: the new size, or how many bytes. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t files_written_encode(unsigned char *out, size_t room, uint8_t status, uint64_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, count))
        return 0;
    return at;
}

/* What Stat, Open and Watch are answered: the kind 0 file, 1 directory, 2 symbolic link, 3 socket (unix-named-1); the change stamp and its time (ns); then the owner, group, mode, the times changed and read (ns), and the link count; then (version 3) which file it is on the service's volume - the same for every name of it, 0 where the path it was reached by says it (a file with one name). An older service sends the first 26 bytes, or (version 2) the first 58. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t files_described_encode(unsigned char *out, size_t room, uint8_t status, uint64_t size, uint8_t kind, uint64_t stamp, uint64_t modified, uint32_t owner, uint32_t group, uint32_t mode, uint64_t changed, uint64_t accessed, uint32_t links, uint64_t file)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, size))
        return 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u64(out, room, &at, stamp))
        return 0;
    if (!taaj_put_u64(out, room, &at, modified))
        return 0;
    if (!taaj_put_u32(out, room, &at, owner))
        return 0;
    if (!taaj_put_u32(out, room, &at, group))
        return 0;
    if (!taaj_put_u32(out, room, &at, mode))
        return 0;
    if (!taaj_put_u64(out, room, &at, changed))
        return 0;
    if (!taaj_put_u64(out, room, &at, accessed))
        return 0;
    if (!taaj_put_u32(out, room, &at, links))
        return 0;
    if (!taaj_put_u64(out, room, &at, file))
        return 0;
    return at;
}

/* What a request through a symbolic link is answered (status 16, Link): how many bytes of the name sent reach the link, then its target, for the client to go on from (J77). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t files_linked_encode(unsigned char *out, size_t room, uint8_t status, uint16_t consumed, uint16_t length, const void *target, size_t target_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u16(out, room, &at, consumed))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, target, target_length))
        return 0;
    return at;
}

#endif
