# The `wlan` protocol

*Version 1. Written by `tools/idl` from `idl/wlan.idl`.*

Wi-Fi (K218, k218-sim-1), served by wlan, the station, on "wlan": networks found, joining one, leaving, and what it is doing. Its Ethernet frames go to the network service as any card's, on "nic.wlan". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no network of that name answered), 2 WRONG_KEY (the 4-way handshake failed: the passphrase is probably wrong), 3 FAILED (the reason is the text), 4 BUSY (a scan or join is already running), 5 REFUSED (no request of this protocol, or a passphrase WPA2 does not allow). The passphrase is never said back, logged or kept.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Scan (request 1)

Looks for networks on every channel, then answers Answer with what was found, a line each: the network's name, its address, channel, signal and security. Answered when the scan has ended (a few seconds).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Join (request 2)

Joins the network `ssid` (1 to 32 bytes) with `passphrase` (WPA2-Personal: 8 to 63 printable characters): a scan, authentication, association and the 4-way handshake. Answered Answer when connected (OK, with the network's line) or when it has failed (NOT_FOUND, WRONG_KEY, FAILED).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | ssid | bytes8 |
| after | passphrase | bytes |

Handles, in order: answer.

## Leave (request 3)

Leaves the network joined, or stops a join. Answered Answer with OK.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |

Handles, in order: answer.

## Status (request 4)

What the station is doing: a line - connected (to which network), joining, scanning or idle - and why the last join ended, if it failed; then the frames counted. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: its status, and its text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

