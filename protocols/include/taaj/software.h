/* The `software` protocol, version 1. The Software window's changes (K236, appstore-1; docs/design/software-window.md), served by softwared on "software.admin" - an administrator's alone (session::ADMIN_ONLY). Each request is a change `pkg` can make, checked by the service itself: names well formed, bound to what the window showed (the index's and the details' SHA-256s, the versions, the set kept), every package fetched described by the repository and holding to it. One change at a time. Every request is answered Answer on the channel it carries - PROGRESS as it goes, then one last. The first PROGRESS of a change is "started"; a change whose channel is closed by then (its window gave up waiting) is dropped, nothing done. The window gives up after 5 minutes with no answer of any kind, so a long change keeps saying PROGRESS. Statuses: 0 OK (done; the text says what, a line a package), 1 PROGRESS (more follow: the text is the step, `done` of `total`), 2 FAILED (not done, nothing changed: the text says why), 3 UNREACHABLE (the repository could not be reached: nothing changed), 4 REFUSED (something did not check, or what the window showed has changed: nothing changed), 5 BAD (no request of this protocol, or a name, version or digest not well formed). `names` and `from` are "NAME X.Y.Z" pairs separated by single spaces, at most 64; `index`, `details` and `set` SHA-256s in 64 lowercase hex digits.
 * Written by tools/idl from idl/software.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_SOFTWARE_H
#define TAAJ_PROTOCOL_SOFTWARE_H

#include <taaj/wire.h>

#define SOFTWARE_VERSION 1
#define SOFTWARE_OP_VERSION 0
#define SOFTWARE_OP_REFRESH 1
#define SOFTWARE_OP_INSTALL 2
#define SOFTWARE_OP_REMOVE 3
#define SOFTWARE_OP_UPDATE 4
#define SOFTWARE_OP_CONFIRM 5
#define SOFTWARE_OP_ROLLBACK 6

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* The kept source's index taken, as `pkg update SOURCE` takes it (checked, what was seen of its repository moved on, kept), and its `details` with it. Nothing is installed or updated. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_refresh_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* The packages named put in use as one change, fetched from the kept index: every package the install fetches - those chosen and each that comes with them, at the index's versions. Refused if the kept index is not `index` or its kept details not `details` (the words the page showed), if what the service works out itself is not exactly `names`, or if any is in use or would update one in use. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_install_encode(unsigned char *out, size_t room, const void *index, size_t index_length, const void *details, size_t details_length, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text8(out, room, &at, index, index_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, details, details_length))
        return 0;
    if (!taaj_put_text(out, room, &at, names, names_length))
        return 0;
    return at;
}

/* The packages named, at the versions in use, no longer in use, as one change. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_remove_encode(unsigned char *out, size_t room, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text(out, room, &at, names, names_length))
        return 0;
    return at;
}

/* The packages named, at the index's newer versions, put in use as one change, the set before kept (J102) until Confirm: `names` every package fetched, `from` the versions in use that the window showed for those it replaces; `index` and `details` as for Install. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_update_encode(unsigned char *out, size_t room, const void *index, size_t index_length, const void *details, size_t details_length, const void *from, size_t from_length, const void *names, size_t names_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_text8(out, room, &at, index, index_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, details, details_length))
        return 0;
    if (!taaj_put_text16(out, room, &at, from, from_length))
        return 0;
    if (!taaj_put_text(out, room, &at, names, names_length))
        return 0;
    return at;
}

/* The set an update kept let go, its snapshot deleted (`pkg confirm`) - if `set` is the SHA-256 of that set's list. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_confirm_encode(unsigned char *out, size_t room, const void *set, size_t set_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_text8(out, room, &at, set, set_length))
        return 0;
    return at;
}

/* The set an update kept put back in use (`pkg rollback`) - if `set` is the SHA-256 of that set's list. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t software_rollback_encode(unsigned char *out, size_t room, const void *set, size_t set_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_text8(out, room, &at, set, set_length))
        return 0;
    return at;
}

/* What a request is answered, as it goes and last. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t software_answer_encode(unsigned char *out, size_t room, uint8_t status, uint64_t done, uint64_t total, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, done))
        return 0;
    if (!taaj_put_u64(out, room, &at, total))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
