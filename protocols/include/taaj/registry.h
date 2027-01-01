/* The `registry` protocol, version 1. The service registry: who answers to which name, and who may ask. init tells it, on its admin channel, what each name is and each client's namespace; a client asks on its own channel, where only its names exist. Every request but Register, Namespace and Withdraw comes with a channel for the answer.
 * Written by tools/idl from idl/registry.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_REGISTRY_H
#define TAAJ_PROTOCOL_REGISTRY_H

#include <taaj/wire.h>

#define REGISTRY_VERSION 1
#define REGISTRY_OP_VERSION 0
#define REGISTRY_OP_REGISTER 1
#define REGISTRY_OP_NAMESPACE 2
#define REGISTRY_OP_LOOKUP 3
#define REGISTRY_OP_LIST 4
#define REGISTRY_OP_CRASH 5
#define REGISTRY_OP_NARROW 6
#define REGISTRY_OP_WITHDRAW 7
#define REGISTRY_OP_GIVE 8

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t registry_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* init's: a name, the handle that comes with it, and the rights a client's copy gets. Handles: service. Its length, or 0 if it does not fit. */
static inline size_t registry_register_encode(unsigned char *out, size_t room, uint32_t rights, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u32(out, room, &at, rights))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* init's: a namespace's label, then its names. Handles: client. Its length, or 0 if it does not fit. */
static inline size_t registry_namespace_encode(unsigned char *out, size_t room, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_words(out, room, &at, names, names_length))
        return 0;
    return at;
}

/* The service called `name`: answered Answer with OK and a copy of it, or NOT_FOUND. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t registry_lookup_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The names in the asker's namespace: answered Names. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t registry_list_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* A test: the registry ends, and init starts it again. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t registry_crash_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    return at;
}

/* A new namespace for a program: its label, then pairs of names - the name for the program, the name it means in the asker's namespace. Answered Answer with OK and the new channel. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t registry_narrow_encode(unsigned char *out, size_t room, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_words(out, room, &at, names, names_length))
        return 0;
    return at;
}

/* init's: the name means nothing from now on - its service went (a USB stick pulled out). The registry drops its copy of the handle and closes nothing else: what clients were given stays theirs, and closes when the service closes its end. A lookup then finds nothing; the name may be registered again. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t registry_withdraw_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* A new namespace with handles in it (K108, users-2): `names` is its label, then `given` names each meaning a handle sent after `answer` in the same order (a user's view of the files), then pairs as Narrow's. Only a namespace init made with "registry.give" in it may ask (login's). Each handle must be a channel's sending end; it is moved into the registry. At most 7. Answered Answer with OK and the new channel. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t registry_give_encode(unsigned char *out, size_t room, uint8_t given, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_u8(out, room, &at, given))
        return 0;
    if (!taaj_put_words(out, room, &at, names, names_length))
        return 0;
    return at;
}

/* What Lookup and Narrow are answered: 0 OK, 1 NOT_FOUND, 2 BAD_REQUEST, with a handle if OK. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t registry_answer_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* What List is answered: OK and the names - or NOT_FOUND alone, never an OK with fewer, if they do not fit (k261-cargo-2). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t registry_names_encode(unsigned char *out, size_t room, uint8_t status, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_words(out, room, &at, names, names_length))
        return 0;
    return at;
}

#endif
