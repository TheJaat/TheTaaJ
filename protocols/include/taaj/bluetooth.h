/* The `bluetooth` protocol, version 1. Bluetooth (K219), served by btd, the host, on "bluetooth": the radios, looking for devices, and what was found. Answers are text, a line each; statuses: 0 OK, 1 NO_RADIO (none is driven), 2 BUSY (a search is already running), 3 FAILED (the radio refused; the reason is the text), 4 REFUSED (no request of this protocol). Pairing, connecting and forgetting come with bt-5 and bt-6, on "bluetooth.admin".
 * Written by tools/idl from idl/bluetooth.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_BLUETOOTH_H
#define TAAJ_PROTOCOL_BLUETOOTH_H

#include <taaj/wire.h>

#define BLUETOOTH_VERSION 1
#define BLUETOOTH_OP_VERSION 0
#define BLUETOOTH_OP_PING 1
#define BLUETOOTH_OP_RADIOS 2
#define BLUETOOTH_OP_SCAN 3
#define BLUETOOTH_OP_DEVICES 4

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Init's watchdog asks: answered Answer with OK. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_ping_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* The radios driven: a line each - its number, where it is plugged in, its address, HCI version, maker, LE or not. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_radios_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    return at;
}

/* Looks for devices for `seconds` (1 to 30; others are taken as 10), classic inquiry and LE scanning, then answers Answer with what was found, a line each: address, LE or classic, the signal, the name if it said one, and whether it is a keyboard or mouse. Found devices stay listed for Devices. Nothing is connected to. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_scan_encode(unsigned char *out, size_t room, uint8_t seconds)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u8(out, room, &at, seconds))
        return 0;
    return at;
}

/* What the last search found, as Scan answers it, without looking again. Answered Answer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_devices_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    return at;
}

/* What a request is answered: its status, and its text. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t bluetooth_answer_encode(unsigned char *out, size_t room, uint8_t status, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
