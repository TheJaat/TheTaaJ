/* The `audit` protocol, version 1. The audit log (K113): what init, the registry and the packages service do with their power, kept by auditd. Records come on "audit.in", which only they hold; reading takes "audit".
 * Written by tools/idl from idl/audit.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_AUDIT_H
#define TAAJ_PROTOCOL_AUDIT_H

#include <taaj/wire.h>

#define AUDIT_VERSION 1
#define AUDIT_OP_VERSION 0
#define AUDIT_OP_PING 1
#define AUDIT_OP_RECORD 2
#define AUDIT_OP_READ 3

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t audit_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Init's watchdog asks: answered Answer with OK. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t audit_ping_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* A record: one line of what was done. Never answered. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t audit_record_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* The records kept from number `from` on; answered Answer with OK and a line each: NUMBER TICKS TEXT. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t audit_read_encode(unsigned char *out, size_t room, uint64_t from)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u64(out, room, &at, from))
        return 0;
    return at;
}

/* What a request is answered: 0 OK, 2 REFUSED; and text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t audit_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
