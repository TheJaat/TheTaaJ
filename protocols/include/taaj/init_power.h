/* The `init_power` protocol, version 1. Switching off and resetting, asked of init (K28, abi::power, the off_in handling in user/src/bin/init.rs) on "init.power", which the shell keeps for its own poweroff and reboot. A request is a whole text, with no byte of its own, so it is written here as a message without one; no handles. init stops the services, then asks the power service. init does not serve Version yet.
 * Written by tools/idl from idl/init_power.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_INIT_POWER_H
#define TAAJ_PROTOCOL_INIT_POWER_H

#include <taaj/wire.h>

#define INIT_POWER_VERSION 1
#define INIT_POWER_OP_VERSION 0

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t init_power_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* The whole message is the ask: "power off" (ASK_OFF) or "reboot" (ASK_RESET); "lid" or "lid ACTION" (lid-1), "suspend" (suspend-1) and "battery" (battery-2), which init passes to the power service, and passes its answer back - power's text for lid and suspend, power's Batteries (protocol power) for battery; and "sessions" (login-followups-1, taaj::session::REMOTE_SESSIONS_ASK), which alone brings a handle - a channel init answers on, "sessions " and how many sessions over SSH are open (start channels bound on init.bind.remote), in decimal: the log-in's count for the question before Restart and Shut down; anything else is answered Refused. Asked on init's request channel instead, it is refused there too. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t init_power_ask_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

/* What an ask is answered, on the same channel, only if it cannot be done: "error: " and why. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t init_power_refused_encode(unsigned char *out, size_t room, const void *text, size_t text_length)
{
    size_t at = 0;
    if (!taaj_put_text(out, room, &at, text, text_length))
        return 0;
    return at;
}

#endif
