# The `init_power` protocol

*Version 1. Written by `tools/idl` from `idl/init_power.idl`.*

Switching off and resetting, asked of init (K28, abi::power, the off_in handling in user/src/bin/init.rs) on "init.power", which the shell keeps for its own poweroff and reboot. A request is a whole text, with no byte of its own, so it is written here as a message without one; no handles. init stops the services, then asks the power service. init does not serve Version yet.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Ask (a reply)

The whole message is the ask: "power off" (ASK_OFF) or "reboot" (ASK_RESET); "lid" or "lid ACTION" (lid-1), "suspend" (suspend-1) and "battery" (battery-2), which init passes to the power service, and passes its answer back - power's text for lid and suspend, power's Batteries (protocol power) for battery; and "sessions" (login-followups-1, taaj::session::REMOTE_SESSIONS_ASK), which alone brings a handle - a channel init answers on, "sessions " and how many sessions over SSH are open (start channels bound on init.bind.remote), in decimal: the log-in's count for the question before Restart and Shut down; anything else is answered Refused. Asked on init's request channel instead, it is refused there too.

| Byte | Field | Type |
|---|---|---|
| 0 | text | text |

## Refused (a reply)

What an ask is answered, on the same channel, only if it cannot be done: "error: " and why.

| Byte | Field | Type |
|---|---|---|
| 0 | text | text |

