/* The `imaged` protocol, version 1. Prepared images (K216, docs/shared-libraries.md): imaged links a dynamic program ahead of time with its libraries, all from the package store's sealed objects, into a sealed image init can start as it starts any program. Asked for on "imaged", only by libc's posix_spawn and only for a program with PT_DYNAMIC: a static program never asks. The request as TheJat-WSL decided it (mailbox, TheJat-WSL 7).
 * Written by tools/idl from idl/imaged.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_IMAGED_H
#define TAAJ_PROTOCOL_IMAGED_H

#include <taaj/wire.h>

#define IMAGED_VERSION 1
#define IMAGED_OP_VERSION 0
#define IMAGED_OP_PREPARE 1

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t imaged_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Prepare the program in `file`, its sealed file object (read-only). `version` is 1 and `flags` 0 (reserved, refused otherwise). `path` is the program's resolved path, `length` bytes and at most PATH_MAX, said only in messages: what is prepared is keyed by the object's contents, never by the path. Answered Prepared on `answer`: the channel imaged is asked on is every asker's, as every service's here is, so the answer needs one of its own (written so on shlib-1, MaK-WSL's mailbox; TheJat-WSL 7 said one handle). Handles: file, answer. Its length, or 0 if it does not fit. */
static inline size_t imaged_prepare_encode(unsigned char *out, size_t room, uint16_t version, uint16_t flags, uint16_t length, const void *path, size_t path_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    if (!taaj_put_u16(out, room, &at, flags))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_text(out, room, &at, path, path_length))
        return 0;
    return at;
}

/* What Prepare is answered: 0 IMAGE, with the image (a sealed object, started from as a file is); 1 NOT_DYNAMIC; 2 REFUSED, and why; 3 NOT_NOW (busy, or a version it does not know), and why. A reason is UTF-8 and at most 256 bytes. On 1, 3 or no answer within 200 ms, libc starts the program as it always has. Handles: image. Its length, or 0 if it does not fit. */
static inline size_t imaged_prepared_encode(unsigned char *out, size_t room, uint32_t status, const void *reason, size_t reason_length)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, reason, reason_length))
        return 0;
    return at;
}

#endif
