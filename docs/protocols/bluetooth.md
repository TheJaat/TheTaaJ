# The `bluetooth` protocol

*Version 1. Written by `tools/idl` from `idl/bluetooth.idl`.*

Bluetooth (K219), served by btd, the host, on "bluetooth": the radios, looking for devices, and what was found. Answers are text, a line each; statuses: 0 OK, 1 NO_RADIO (none is driven), 2 BUSY (a search is already running), 3 FAILED (the radio refused; the reason is the text), 4 REFUSED (no request of this protocol). Pairing, connecting and forgetting come with bt-5 and bt-6, on "bluetooth.admin".

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Ping (request 1)

Init's watchdog asks: answered Answer with OK.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Radios (request 2)

The radios driven: a line each - its number, where it is plugged in, its address, HCI version, maker, LE or not. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |

Handles, in order: answer.

## Scan (request 3)

Looks for devices for `seconds` (1 to 30; others are taken as 10), classic inquiry and LE scanning, then answers Answer with what was found, a line each: address, LE or classic, the signal, the name if it said one, and whether it is a keyboard or mouse. Found devices stay listed for Devices. Nothing is connected to.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | seconds | u8 |

Handles, in order: answer.

## Devices (request 4)

What the last search found, as Scan answers it, without looking again. Answered Answer.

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

