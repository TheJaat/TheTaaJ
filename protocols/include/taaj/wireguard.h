/* The `wireguard` protocol, version 1. WireGuard (wireguard-1), served by the wireguard service on "wireguard": tunnels imported from wg-quick's files, brought up and down, and shown - for the `wg` command. The tunnel itself reaches the network service as a card, "nic.wg". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no tunnel of that name), 2 BAD_CONFIG (the file is refused: the text says on which line and for which key, never a value), 3 FAILED (the reason is the text), 4 BUSY (another tunnel is up), 5 REFUSED (no request of this protocol), 6 LOCKED (the keyring is locked: its keys cannot be sealed or unsealed yet). A private or preshared key is never said back or logged: it is sealed by keyd (keyring.wireguard's key wireguard.keys) into /var/wireguard/NAME.key as soon as it comes, and the configuration kept without it in /var/wireguard/NAME.conf.
 * Written by tools/idl from idl/wireguard.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_WIREGUARD_H
#define TAAJ_PROTOCOL_WIREGUARD_H

#include <taaj/wire.h>

#define WIREGUARD_VERSION 1
#define WIREGUARD_OP_VERSION 0
#define WIREGUARD_OP_IMPORT 1
#define WIREGUARD_OP_UP 2
#define WIREGUARD_OP_DOWN 3
#define WIREGUARD_OP_SHOW 4
#define WIREGUARD_OP_SET 5

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wireguard_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* The wg-quick file `config` (its text, at most 12 KiB) kept as the tunnel `name` (1 to 15 letters, digits, `_`, `=`, `+`, `.` and `-`, as Linux's interface names): read strictly - PostUp and the other commands wg-quick runs are refused, as are keys it does not know - its secrets sealed and written apart. A tunnel of that name is replaced (not one that is up: BUSY). Answered Answer: OK with what was kept and any warning (DNS not applied, IPv6 not carried), BAD_CONFIG, LOCKED or FAILED. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wireguard_import_encode(unsigned char *out, size_t room, const void *name, size_t name_length, const void *config, size_t config_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, config, config_length))
        return 0;
    return at;
}

/* The tunnel `name` up: its keys unsealed, its socket bound, the card's link up - net then asks its address by DHCP, which the card answers with the configuration's. The routes are `wg up`'s to set (it holds net.admin; this service does not): the answer's lines `lease ADDRESS/PREFIX GATEWAY`, `route NETWORK/PREFIX` for each IPv4 AllowedIP, `endpoint ADDRESS` for each peer's, and `all` if a peer's AllowedIPs take every address. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wireguard_up_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* The tunnel `name` down: every session's keys wiped, the socket closed, the card's link down. Answered Answer with the same lines as Up, for `wg down` to take its routes away by - also when this service was started again since (the tunnel is then already down). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wireguard_down_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* What `wg show` says: the tunnel up, if one is - its public key, port, and each peer's public key, endpoint, AllowedIPs, last handshake, bytes in and out and persistent keepalive - then the tunnels kept. Never a private or preshared key. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wireguard_show_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* A setting of the tunnel up, `words`: `rekey-after SECONDS` - REKEY_AFTER_TIME shortened (1 to 120; a test's, to see a rekey soon; never lengthened). Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wireguard_set_encode(unsigned char *out, size_t room, const void *words, size_t words_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_text(out, room, &at, words, words_length))
        return 0;
    return at;
}

/* What a request is answered: its status, and its text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t wireguard_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
