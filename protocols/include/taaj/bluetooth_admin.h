/* The `bluetooth_admin` protocol, version 1. Bluetooth's administration (K219, bt-le-1), served by btd on "bluetooth.admin": pairing with a device, and the bonds kept. Only what the user runs gets it (bt, from the shell); a program that only looks for devices gets "bluetooth". Answers are text; statuses: 0 OK, 1 NO_RADIO, 2 BUSY (a connection or pairing is already running), 3 FAILED (the reason is the text), 4 REFUSED (no request of this protocol, or nothing to answer: a passkey with no pairing asking for one), 5 SHOW (Pair: the text is six digits to type on the device; more answers follow), 6 ASK (Pair: type the six digits the device shows, as Passkey; more follow), 7 COMPARE (Pair: the text is six digits; does the device show the same? Answer with Confirm; more follow), 8 BAD (an address not as `bt list` writes it).
 * Written by tools/idl from idl/bluetooth_admin.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_BLUETOOTH_ADMIN_H
#define TAAJ_PROTOCOL_BLUETOOTH_ADMIN_H

#include <taaj/wire.h>

#define BLUETOOTH_ADMIN_VERSION 1
#define BLUETOOTH_ADMIN_OP_VERSION 0
#define BLUETOOTH_ADMIN_OP_PAIR 1
#define BLUETOOTH_ADMIN_OP_PASSKEY 2
#define BLUETOOTH_ADMIN_OP_CONFIRM 3
#define BLUETOOTH_ADMIN_OP_CANCEL 4
#define BLUETOOTH_ADMIN_OP_BONDS 5
#define BLUETOOTH_ADMIN_OP_FORGET 6

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Connects to a device and pairs with it (Secure Connections only), or, if it has a bond, encrypts the link with it. `random`: 0 for an LE device's public address - or a classic device's, if the last search found it by inquiry and not by LE (bt-classic-1); 1 if the address is a random one (`bt list` says "LE random"); 2 for a classic device. Answered Answer as it goes - SHOW, ASK or COMPARE when the user must act - and last OK (the text says the method and whether it protects against a man in the middle) or FAILED. One at a time. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_pair_encode(unsigned char *out, size_t room, const void *address, size_t address_length, uint8_t random)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_text8(out, room, &at, address, address_length))
        return 0;
    if (!taaj_put_u8(out, room, &at, random))
        return 0;
    return at;
}

/* The six digits the device shows, after Pair's ASK. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_passkey_encode(unsigned char *out, size_t room, uint32_t value)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u32(out, room, &at, value))
        return 0;
    return at;
}

/* The user's answer to Pair's COMPARE: 1 the same, 0 not. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_confirm_encode(unsigned char *out, size_t room, uint8_t same)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u8(out, room, &at, same))
        return 0;
    return at;
}

/* Gives up the connection or pairing running. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_cancel_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* The bonds kept: a line each - the address paired with, its identity address if it gave one, and whether the pairing protected against a man in the middle. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_bonds_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    return at;
}

/* Forgets a device's bond (by any of its addresses). Answered Answer: OK, or FAILED if there was none. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_forget_encode(unsigned char *out, size_t room, const void *address, size_t address_length, uint8_t random)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_text8(out, room, &at, address, address_length))
        return 0;
    if (!taaj_put_u8(out, room, &at, random))
        return 0;
    return at;
}

/* What a request is answered: its status, and its text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_admin_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
