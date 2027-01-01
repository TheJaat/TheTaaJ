/* The `mdns` protocol, version 1. Multicast DNS and DNS-SD (mdns-1, RFC 6762 and 6763; docs/design/mdns.md): what programs ask of the machine's mdnsd - `.local` names' addresses, the services on the link, and (on "mdns.publish", administrators') a service of this machine's announced. Each request comes with a channel for the answer first among its handles; each waits at most `wait_ms` (5000 at most) for answers from the link, and at most 32 wait at once (NO_ROOM past that). Statuses (mdns::client): 0 OK, 1 BAD_REQUEST, 2 NO_SUCH (nothing answered by then), 3 NO_ROOM, 4 NOT_ALLOWED, 5 HELD (announcing is off: published when it is turned on). Names and TXT strings come from the link: a program writing them to a terminal escapes them (mdns::client::escape).
 * Written by tools/idl from idl/mdns.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_MDNS_H
#define TAAJ_PROTOCOL_MDNS_H

#include <taaj/wire.h>

#define MDNS_VERSION 1
#define MDNS_OP_VERSION 0
#define MDNS_OP_RESOLVE 1
#define MDNS_OP_BROWSE 2
#define MDNS_OP_LOOKUP 3
#define MDNS_OP_STATUS 4
#define MDNS_OP_PUBLISH 5

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mdns_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* `name`'s addresses (a `.local` name; BAD_REQUEST otherwise): `family` 4, 6 or 0 for both. Answered Addresses, or Answer with NO_SUCH. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mdns_resolve_encode(unsigned char *out, size_t room, uint8_t family, uint16_t wait_ms, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u8(out, room, &at, family))
        return 0;
    if (!taaj_put_u16(out, room, &at, wait_ms))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The instances of service type `kind` (`_ipp._tcp.local`) heard by the deadline: answered Instances. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mdns_browse_encode(unsigned char *out, size_t room, uint16_t wait_ms, const void *kind, size_t kind_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u16(out, room, &at, wait_ms))
        return 0;
    if (!taaj_put_text(out, room, &at, kind, kind_length))
        return 0;
    return at;
}

/* Instance `instance` of `kind`: its host, port, TXT and the host's addresses. Answered Service, or Answer with NO_SUCH. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mdns_lookup_encode(unsigned char *out, size_t room, uint16_t wait_ms, const void *instance, size_t instance_length, const void *kind, size_t kind_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u16(out, room, &at, wait_ms))
        return 0;
    if (!taaj_put_text8(out, room, &at, instance, instance_length))
        return 0;
    if (!taaj_put_text(out, room, &at, kind, kind_length))
        return 0;
    return at;
}

/* What mdnsd is doing: answered Answer with OK and its lines - the name announced, announcing on or off, the interfaces, the cache, the counters. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t mdns_status_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* On "mdns.publish" only: `instance` of `kind` on `port`, with the TXT strings `txt` (each a length byte and its bytes; 1300 bytes at most), announced while `keep` is open - closed, it is said goodbye to. Answered Published once it is probed (with the name taken after any rename), or at once with HELD; or Answer (BAD_REQUEST, NO_ROOM: 16 at most, NOT_ALLOWED on "mdns"). Handles: answer, keep. Its length, or 0 if it does not fit. */
static inline size_t mdns_publish_encode(unsigned char *out, size_t room, uint16_t port, const void *instance, size_t instance_length, const void *kind, size_t kind_length, const void *txt, size_t txt_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    if (!taaj_put_text8(out, room, &at, instance, instance_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, kind, kind_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, txt, txt_length))
        return 0;
    return at;
}

/* A failure, or Status's lines. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t mdns_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* Resolve's answer: OK, then each address, 16 bytes (an IPv4 one as ::ffff:a.b.c.d). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t mdns_addresses_encode(unsigned char *out, size_t room, uint8_t status, const void *addresses, size_t addresses_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, addresses, addresses_length))
        return 0;
    return at;
}

/* Browse's answer: OK, then each instance's label, a length byte and its bytes - a label may hold any byte, dots too. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t mdns_instances_encode(unsigned char *out, size_t room, uint8_t status, const void *instances, size_t instances_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, instances, instances_length))
        return 0;
    return at;
}

/* Lookup's answer: OK, the port, the host's name, its addresses (16 bytes each), then the TXT strings (each a length byte and its bytes). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t mdns_service_encode(unsigned char *out, size_t room, uint8_t status, uint16_t port, const void *host, size_t host_length, const void *addresses, size_t addresses_length, const void *txt, size_t txt_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    if (!taaj_put_text8(out, room, &at, host, host_length))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, addresses, addresses_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, txt, txt_length))
        return 0;
    return at;
}

/* Publish's answer: OK or HELD, and the instance's name now. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t mdns_published_encode(unsigned char *out, size_t room, uint8_t status, const void *instance, size_t instance_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, instance, instance_length))
        return 0;
    return at;
}

#endif
