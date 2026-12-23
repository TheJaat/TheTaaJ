/* The `settings` protocol, version 1. The machine's settings (K150), kept by settingsd: "settings" to read and watch, "settings.change" to change them too - all but the guarded ones - and "settings.admin" to change the guarded ones too (settings-guard-1: names under servicefile::settings::GUARDED_PREFIXES, `ssh.` - ssh.admins lets administrators log in over SSH; only an administrator's session holds settings.admin). A setting is a name and a one-line value.
 * Written by tools/idl from idl/settings.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_SETTINGS_H
#define TAAJ_PROTOCOL_SETTINGS_H

#include <taaj/wire.h>

#define SETTINGS_VERSION 1
#define SETTINGS_OP_VERSION 0
#define SETTINGS_OP_PING 1
#define SETTINGS_OP_GET 2
#define SETTINGS_OP_SET 3
#define SETTINGS_OP_LIST 4
#define SETTINGS_OP_WATCH 5
#define SETTINGS_OP_CHANGED 6

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t settings_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Init's watchdog asks: answered Answer with OK. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t settings_ping_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* A setting's value: answered Answer with OK and the value, or NO_SUCH. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t settings_get_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* `name=value`: the setting changed, kept and told to its watchers. Only on settings.change or settings.admin; a guarded name only on settings.admin - on settings.change it is REFUSED with the text `guarded: changed in an administrator's session only (settings.admin)`, and nothing changes. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t settings_set_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* The settings whose names begin with `prefix`: answered Answer with a `name=value` line each. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t settings_list_encode(unsigned char *out, size_t room, const void *prefix, size_t prefix_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_text(out, room, &at, prefix, prefix_length))
        return 0;
    return at;
}

/* Each change to a setting whose name begins with `prefix`, told on `events` as Changed. Handles: answer, events. Its length, or 0 if it does not fit. */
static inline size_t settings_watch_encode(unsigned char *out, size_t room, const void *prefix, size_t prefix_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_text(out, room, &at, prefix, prefix_length))
        return 0;
    return at;
}

/* A change, told to a watcher: `name=value`. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t settings_changed_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* What a request is answered: 0 OK, 1 NO_SUCH, 2 REFUSED; and text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t settings_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
