/* The `wlan` protocol, version 1. Wi-Fi (K218, k218-sim-1), served by wlan, the station, on "wlan": networks found, joining one, leaving, and what it is doing. Its Ethernet frames go to the network service as any card's, on "nic.wlan". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no network of that name answered), 2 WRONG_KEY (the 4-way handshake failed: the passphrase is probably wrong), 3 FAILED (the reason is the text), 4 BUSY (a scan or join is already running), 5 REFUSED (no request of this protocol, or a passphrase WPA2 does not allow). The passphrase is never said back, logged or kept.
 * Written by tools/idl from idl/wlan.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_WLAN_H
#define TAAJ_PROTOCOL_WLAN_H

#include <taaj/wire.h>

#define WLAN_VERSION 1
#define WLAN_OP_VERSION 0
#define WLAN_OP_SCAN 1
#define WLAN_OP_JOIN 2
#define WLAN_OP_LEAVE 3
#define WLAN_OP_STATUS 4

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Looks for networks on every channel, then answers Answer with what was found, a line each: the network's name, its address, channel, signal and security. Answered when the scan has ended (a few seconds). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_scan_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* Joins the network `ssid` (1 to 32 bytes) with `passphrase` (WPA2-Personal: 8 to 63 printable characters): a scan, authentication, association and the 4-way handshake. Answered Answer when connected (OK, with the network's line) or when it has failed (NOT_FOUND, WRONG_KEY, FAILED). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_join_encode(unsigned char *out, size_t room, const void *ssid, size_t ssid_length, const void *passphrase, size_t passphrase_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, ssid, ssid_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, passphrase, passphrase_length))
        return 0;
    return at;
}

/* Leaves the network joined, or stops a join. Answered Answer with OK. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_leave_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    return at;
}

/* What the station is doing: a line - connected (to which network), joining, scanning or idle - and why the last join ended, if it failed; then the frames counted. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_status_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* What a request is answered: its status, and its text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t wlan_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
