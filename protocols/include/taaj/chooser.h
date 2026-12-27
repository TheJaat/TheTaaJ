/* The `chooser` protocol, version 1. The file chooser (K279, gui::chooser): the display passes a window's request for a file on "chooser.in", a channel only the display and the chooser have (init's pair, never a name in the registry), with a channel made for that one choice. On the choice's channel the chooser opens its window and answers (display protocol Chosen, 27); the display then sends a save's end - Done or Abandoned - and closes it. A choice's channel closed before its end gives the save up.
 * Written by tools/idl from idl/chooser.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_CHOOSER_H
#define TAAJ_PROTOCOL_CHOOSER_H

#include <taaj/wire.h>

#define CHOOSER_VERSION 1
#define CHOOSER_OP_VERSION 0
#define CHOOSER_OP_FORWARD 1
#define CHOOSER_OP_DONE 2
#define CHOOSER_OP_ABANDONED 3
#define CHOOSER_OP_FORWARD_KINDS 4

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t chooser_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Display to chooser, on "chooser.in": window `window` asks for a file - `save` 1 a save, 0 an open; its title (at most 48 bytes) and suggested plain name (window protocol Choose). The handle: the choice's channel, the chooser's end. Handles: choice. Its length, or 0 if it does not fit. */
static inline size_t chooser_forward_encode(unsigned char *out, size_t room, uint32_t window, uint8_t save, const void *title, size_t title_length, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u8(out, room, &at, save))
        return 0;
    if (!taaj_put_text8(out, room, &at, title, title_length))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* Display to chooser, on a save's choice channel: the program wrote the file (`kept` 1) - FILE.saving is renamed over FILE in one step - or gave it up (0) - FILE.saving is removed. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t chooser_done_encode(unsigned char *out, size_t room, uint8_t kept)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_u8(out, room, &at, kept))
        return 0;
    return at;
}

/* Display to chooser, on a choice's channel: the window that asked has closed - a save is given up, FILE.saving removed. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t chooser_abandoned_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    return at;
}

/* Display to chooser, on "chooser.in" (K279's extension rules, small-power-1): Forward for a window's ChooseKinds - the same, and the kinds of file it takes (window protocol ChooseKinds; never empty). The handle: the choice's channel, the chooser's end. Handles: choice. Its length, or 0 if it does not fit. */
static inline size_t chooser_forward_kinds_encode(unsigned char *out, size_t room, uint32_t window, uint8_t save, const void *title, size_t title_length, const void *name, size_t name_length, const void *kinds, size_t kinds_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u8(out, room, &at, save))
        return 0;
    if (!taaj_put_text8(out, room, &at, title, title_length))
        return 0;
    if (!taaj_put_text8(out, room, &at, name, name_length))
        return 0;
    if (!taaj_put_text(out, room, &at, kinds, kinds_length))
        return 0;
    return at;
}

#endif
