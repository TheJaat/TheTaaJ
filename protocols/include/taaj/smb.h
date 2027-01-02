/* The `smb` protocol, version 1. SMB shares (smb-1, K302), served by smbfs on "smb.admin" (administrators' only): mounting a share of a Windows or Samba server at /mnt/smb/NAME/SHARE, unmounting it, and what is mounted. SMB 3.1.1 alone (never SMB1), NTLMv2 inside SPNEGO, every message after the session's set-up encrypted (AES-256-GCM or AES-128-GCM) or - only with the `sign-only` flag, for a server that cannot encrypt - signed; docs/design/smb.md. Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no such share on the server, or nothing mounted by that name), 2 WRONG_PASSWORD (the server refused the user or password), 3 FAILED (the reason is the text: the connection, a reply refused), 4 UNSUPPORTED (the server cannot give what is required: SMB 3.1.1, encryption, NTLMv2, a session that is not a guest's), 5 REFUSED (a bad name or request, or a mount of that name already), 6 BUSY (a mount is being made). The password is never said back or logged, and kept nowhere: wiped once the session is set up.
 * Written by tools/idl from idl/smb.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_SMB_H
#define TAAJ_PROTOCOL_SMB_H

#include <taaj/wire.h>

#define SMB_VERSION 1
#define SMB_OP_VERSION 0
#define SMB_OP_MOUNT 1
#define SMB_OP_UNMOUNT 2
#define SMB_OP_MOUNTS 3

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t smb_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Mounts `share` of `server` (a DNS name or an address, as typed), on `port` (0: 445), as `name` (empty: the server, IPv6's ':' made '-'), at /mnt/smb/NAME/SHARE, as `user` in `domain` (empty: the server's own accounts). `flags` 1: sign-only (a server that cannot encrypt is taken; one that can is still encrypted). Answered Answer once the share is mounted (OK, with a line saying the cipher and signing) or has failed - the connection (the network service's connect time), then at most 30 s for the set-up; files are served meanwhile. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t smb_mount_encode(unsigned char *out, size_t room, const void *server, size_t server_length, uint16_t port, const void *share, size_t share_length, const void *name, size_t name_length, const void *user, size_t user_length, const void *domain, size_t domain_length, uint8_t flags, const void *password, size_t password_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_text8(out, room, &at, server, server_length))
        return 0;
    if (!taaj_put_u16(out, room, &at, port))
        return 0;
    if (!taaj_put_text8(out, room, &at, share, share_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, user, user_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, domain, domain_length))
        return 0;
    if (!taaj_put_u8(out, room, &at, flags))
        return 0;
    if (!taaj_put_bytes(out, room, &at, password, password_length))
        return 0;
    return at;
}

/* Unmounts `name`: the tree and session ended (a courtesy, a few seconds at most), the connection closed. OK, or NOT_FOUND. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t smb_unmount_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* What is mounted, a line each: the name, the server and port, the share, the user, the cipher and signing algorithm, and up or down (and why). Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t smb_mounts_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    return at;
}

/* What a request is answered: its status, and its text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t smb_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
