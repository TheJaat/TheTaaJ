/* The `init` protocol, version 2. init's requests (abi::init, serve_request in user/src/bin/init.rs): a program started, on the channel the shell holds as "init". A Run has no fixed first byte: its first byte is `kind`, so it is written here as a message without one. init.services and init.power are protocols of their own (init_services, init_power). init does not serve Version yet.
 * Written by tools/idl from idl/init.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_INIT_H
#define TAAJ_PROTOCOL_INIT_H

#include <taaj/wire.h>

#define INIT_VERSION 2
#define INIT_OP_VERSION 0

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* A program started. `kind` is BUILT_IN (1) or IMAGE (2), plus REPLY 0x80, ENVIRONMENT 0x40, DESCRIPTORS 0x20 and LOG 0x10; `flags` (two bytes, little-endian, since version 2) are abi::startup's handle flags (STDOUT, SERVICES, STDIN, STDERR, KEYBOARD, SCREEN), and GROUP (1 << 10, K100): a group of processes to start the program in; and SHELL (1 << 15), which is not one: a shell asks, and init's log says so. `name` is not empty. Without ENVIRONMENT, `arguments` is the command line, words each ending in a zero byte; with it, see RunWithEnvironment. The handles vary, so none are listed: the image if IMAGE, one per flag set, the descriptors' channel if DESCRIPTORS, the group if GROUP, and last a channel for the answer if REPLY. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t init_run_encode(unsigned char *out, size_t room, uint8_t kind, uint16_t flags, const void *name, size_t name_length, const void *directory, size_t directory_length, const void *file, size_t file_length, const void *arguments, size_t arguments_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u16(out, room, &at, flags))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, directory, directory_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, file, file_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, arguments, arguments_length))
        return 0;
    return at;
}

/* A Run whose `kind` has ENVIRONMENT (abi::init::pack): `length` is how many bytes of `rest` are the arguments; the environment follows them, NAME=value words each ending in a zero byte. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t init_run_with_environment_encode(unsigned char *out, size_t room, uint8_t kind, uint16_t flags, const void *name, size_t name_length, const void *directory, size_t directory_length, const void *file, size_t file_length, uint16_t length, const void *rest, size_t rest_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u16(out, room, &at, flags))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, directory, directory_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, file, file_length))
        return 0;
    if (!taaj_put_u16(out, room, &at, length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, rest, rest_length))
        return 0;
    return at;
}

/* What a Run is answered, on the request channel or (REPLY) the asker's own: "ok" with the new process's handle, or "error: " and why, with none. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t init_answer_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
