/* The `imaged` protocol, version 4. Prepared images (K216, docs/shared-libraries.md): imaged links a dynamic program ahead of time with its libraries, all from the package store's sealed objects, into a sealed image init can start as it starts any program. Asked for on "imaged", only by libc's posix_spawn and only for a program with PT_DYNAMIC: a static program never asks. The request as TheJat-WSL decided it (mailbox, TheJat-WSL 7).
 * Written by tools/idl from idl/imaged.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_IMAGED_H
#define TAAJ_PROTOCOL_IMAGED_H

#include <taaj/wire.h>

#define IMAGED_VERSION 4
#define IMAGED_OP_VERSION 0
#define IMAGED_OP_PREPARE 1
#define IMAGED_OP_LOAD 2
#define IMAGED_OP_IMAGE 3
#define IMAGED_OP_RESERVE 4
#define IMAGED_OP_LOAD_FILE 5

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

/* Version 2 (shlib-8): a library loaded later, for libc's dlopen. Link the library `name` (`length` bytes; a name in /system/lib, never a path) for the asking process, against the images it already has: they come on `images`, a channel of the asker's own, as `count` Image messages, before this request is sent. `flags` bit 0 is RTLD_GLOBAL (the new library's; kept by libc - imaged only says it back), the rest 0. Answered Prepared on `answer`: 0 IMAGE, with the late image - sealed, and marked with the kernel's linker handle, so that PROCESS_MAP_IMAGE maps it; 2 REFUSED, and why (not in /system/lib, a symbol nobody has, thread-locals, already loaded); 3 NOT_NOW (no linker handle, busy). Nothing in the process changes until the asker maps the image. Handles: answer, images. Its length, or 0 if it does not fit. */
static inline size_t imaged_load_encode(unsigned char *out, size_t room, uint16_t version, uint16_t flags, uint8_t count, uint16_t length, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    if (!taaj_put_u16(out, room, &at, flags))
        return 0;
    if (!taaj_put_u8(out, room, &at, count))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* One of the asking process's images, for Load, on its `images` channel: `index` its number (k: 0 the start image, then the late ones in the order they were mapped - the kernel's numbering, PROCESS_IMAGE's), `global` 1 if it is in the global scope (the start image always is), and the image itself, read-only (PROCESS_IMAGE's handle). Handles: image. Its length, or 0 if it does not fit. */
static inline size_t imaged_image_encode(unsigned char *out, size_t room, uint8_t index, uint8_t global)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u8(out, room, &at, index))
        return 0;
    if (!taaj_put_u8(out, room, &at, global))
        return 0;
    return at;
}

/* Version 3 (shlib-9): thread-locals in a library loaded later. With a Load of version 3, after its `count` Image messages, one Reserve on the same `images` channel: the free part of the static reserve libc keeps in every thread's area, from the thread pointer (signed, `low` to `high`). imaged places each new library's thread-locals in it (x86_64 from the top down, AArch64 from the bottom up, at most 64-byte aligned), writes their offsets as constants, and says where each went in a PT_TAAJ_LATE_TLS header of the image. A Load of version 2 has no Reserve: a library with thread-locals is refused for it. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t imaged_reserve_encode(unsigned char *out, size_t room, int64_t low, int64_t high)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_i64(out, room, &at, low))
        return 0;
    if (!taaj_put_i64(out, room, &at, high))
        return 0;
    return at;
}

/* Version 4 (k261-macros-2, the user's option A for Rust proc-macros): a library that is not in /system/lib - a file the asker hands over, unsigned (a proc-macro cargo has just built in target/) - linked into the asker as Load links one. Asked only on "build-code", imaged's second channel, which init alone holds and hands - as a startup handle (abi::startup::CODE, k261-cargo-2), never through the registry - to the signed, dynamic /bin/rustc only: on "imaged" it is REFUSED. `name` is the file's last part (`length` bytes, a name, never a path): what dlopen and later loads know it by; it may not be the name of a library in /system/lib, nor of one the process has. `library` is the file's image (read-only; imaged copies it before it reads it). The rest as Load of version 3: `count` Image messages and a Reserve on `images` first; what the library needs comes from /system/lib only, signed. Answered Prepared on `answer`. Handles: answer, images, library. Its length, or 0 if it does not fit. */
static inline size_t imaged_load_file_encode(unsigned char *out, size_t room, uint16_t version, uint16_t flags, uint8_t count, uint16_t length, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    if (!taaj_put_u16(out, room, &at, flags))
        return 0;
    if (!taaj_put_u8(out, room, &at, count))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

#endif
