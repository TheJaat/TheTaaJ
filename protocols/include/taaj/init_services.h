/* The `init_services` protocol, version 1. The services init supervises (K144, abi::init::services, serve_services in user/src/bin/init.rs), on "init.services", which the shell gives the `service` program only. Each request is a byte, then a service's name (all but List), with a channel for the answer first among its handles (others are closed). init does not serve Version yet.
 * Written by tools/idl from idl/init_services.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_INIT_SERVICES_H
#define TAAJ_PROTOCOL_INIT_SERVICES_H

#include <taaj/wire.h>

#define INIT_SERVICES_VERSION 1
#define INIT_SERVICES_OP_VERSION 0
#define INIT_SERVICES_OP_LIST 1
#define INIT_SERVICES_OP_STATUS 2
#define INIT_SERVICES_OP_STOP 3
#define INIT_SERVICES_OP_START 4
#define INIT_SERVICES_OP_RESTART 5
#define INIT_SERVICES_OP_STALL 6
#define INIT_SERVICES_OP_KILL 7
#define INIT_SERVICES_OP_ENABLE 8
#define INIT_SERVICES_OP_DISABLE 9

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Every service: answered Answer with OK and a line each, NAME STATE and what else is known (running, stopped, given-up, absent). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_list_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* One service's line: answered Answer with OK, or NO_SUCH. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_status_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The service stopped, and left stopped until Start. Not the registry, the shell, nor what stays to the end (REFUSED). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_stop_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The service started. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_start_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The service stopped and started at once, its restarts forgotten. Of "init": init ends, for keeper to start the next. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_restart_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* init ("init" only) answers, then does nothing ever again: a hang, for tests. keeper ends it and starts the next. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_stall_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The service's process ended at once, as if it had crashed, and started again by init as after any crash - one more of its restarts: a fault put in, for tests. The registry too; not the shell, nor what stays to the end (REFUSED). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_kill_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* A `start when-asked` service kept on at every boot (sshd-boot-1): init lists it in /etc/init/enabled, which it writes whole, then starts it now if it is not running. Any other service, or one not on this machine, is REFUSED; so is the request if the file could not be written - nothing is changed then. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_enable_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The service taken out of /etc/init/enabled - not started at boot any more - and stopped now if it runs (sshd-boot-1). Only `start when-asked` services (REFUSED otherwise). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_services_disable_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* What each request is answered: 0 OK, 1 NO_SUCH, 2 REFUSED; then text - the lines asked for, or why not. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t init_services_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
