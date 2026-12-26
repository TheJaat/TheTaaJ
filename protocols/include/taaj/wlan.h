/* The `wlan` protocol, version 3. Wi-Fi (K218, k218-sim-1), served by wlan, the station, on "wlan": networks found, joining one, leaving, and what it is doing. Its Ethernet frames go to the network service as any card's, on "nic.wlan". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no network of that name answered), 2 WRONG_KEY (the 4-way handshake failed: the passphrase is probably wrong), 3 FAILED (the reason is the text), 4 BUSY (a scan or join is already running), 5 REFUSED (no request of this protocol, or a passphrase WPA2 does not allow). The passphrase is never said back or logged, and kept only when asked (JoinKeep), sealed by the keyring. Version 2 (k218-wifi-1): WPA3-Personal (SAE) networks are joined too, and networks are kept across boots - JoinKeep, Forget and Kept - in /var/wifi/networks, sealed with keyring.wifi's key wifi.networks; wlan joins the strongest network kept that it hears when it starts, or once the ring is unlocked. Version 3 (k218-wifi-2): open networks, joined only when asked for as open (JoinOpen), and the simulated radio's tests (Simulate); a connection that ends by itself is joined again, and 802.11w's management frame protection is used where the network offers it (Status says). Still version 3 (k218-wifi-3, no message changed): a Scan while connected scans without leaving; wlan roams by itself to a stronger access point of the network joined; beacon protection (BIGTK) is used where the network offers it; Simulate's actions forge-beacon and signal.
 * Written by tools/idl from idl/wlan.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_WLAN_H
#define TAAJ_PROTOCOL_WLAN_H

#include <taaj/wire.h>

#define WLAN_VERSION 3
#define WLAN_OP_VERSION 0
#define WLAN_OP_SCAN 1
#define WLAN_OP_JOIN 2
#define WLAN_OP_LEAVE 3
#define WLAN_OP_STATUS 4
#define WLAN_OP_JOIN_KEEP 5
#define WLAN_OP_FORGET 6
#define WLAN_OP_KEPT 7
#define WLAN_OP_JOIN_OPEN 8
#define WLAN_OP_SIMULATE 9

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

/* Looks for networks on every channel, then answers Answer with what was found, a line each: the network's name, its address, channel, signal and security. Answered when the scan has ended (a few seconds). Connected, the connection stays (since k218-wifi-3): each other channel is visited briefly. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_scan_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* Joins the network `ssid` (1 to 32 bytes) with `passphrase` (WPA2- or WPA3-Personal: 8 to 63 printable characters): a scan, authentication (open system, or SAE since version 2), association and the 4-way handshake. Answered Answer when connected (OK, with the network's line) or when it has failed (NOT_FOUND, WRONG_KEY, FAILED). Handles: answer. Its length, or 0 if it does not fit. */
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

/* Since version 2: as Join, and once connected the network is kept - its name and passphrase, sealed by the keyring - to be joined again at the next start. Kept for this run alone while the ring is locked, and written once it is unlocked. Answered Answer as Join, its text saying whether it was kept. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_join_keep_encode(unsigned char *out, size_t room, const void *ssid, size_t ssid_length, const void *passphrase, size_t passphrase_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, ssid, ssid_length))
        return 0;
    if (!taaj_put_bytes(out, room, &at, passphrase, passphrase_length))
        return 0;
    return at;
}

/* Since version 2: the network `ssid` no longer kept (and written so). OK, or NOT_FOUND if it was not kept. A connection to it stays. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_forget_encode(unsigned char *out, size_t room, const void *ssid, size_t ssid_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, ssid, ssid_length))
        return 0;
    return at;
}

/* Since version 2: the networks kept, a name a line - never a passphrase - and whether the keyring has been read yet. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_kept_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    return at;
}

/* Since version 3 (k218-wifi-2): joins the open network `ssid` (1 to 32 bytes) - no passphrase, nothing encrypted: anyone near can read what is sent, and the answer says so. Only a network with no RSN element and no Privacy bit is joined so (an encrypted one of that name: FAILED); Join never joins an open network. `keep` 1: kept as open, joined again at the next start (only open). Answered Answer as Join. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_join_open_encode(unsigned char *out, size_t room, const void *ssid, size_t ssid_length, uint8_t keep)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_bytes8(out, room, &at, ssid, ssid_length))
        return 0;
    if (!taaj_put_u8(out, room, &at, keep))
        return 0;
    return at;
}

/* Since version 3: the simulated radio's tests (the kernel's `wifisim` only; REFUSED with a card's radio). `action`, words: `forge-deauth NAME` (a deauthentication in the access point NAME's name, unprotected, to this station - what anyone in range can send), `deauth-all NAME` (the access point sends every station away, under BIP if it has 802.11w), `drop NAME SECONDS` (the access point out of the air that long: the link lost); since k218-wifi-3 `forge-beacon NAME` (a beacon in NAME's name under a key the forger made up) and `signal NAME|ADDRESS DBM|off` (an access point heard so, or out of range - for roaming). Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t wlan_simulate_encode(unsigned char *out, size_t room, const void *action, size_t action_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_text(out, room, &at, action, action_length))
        return 0;
    return at;
}

#endif
