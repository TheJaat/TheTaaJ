# The `bluetooth_admin` protocol

*Version 1. Written by `tools/idl` from `idl/bluetooth_admin.idl`.*

Bluetooth's administration (K219, bt-le-1), served by btd on "bluetooth.admin": pairing with a device, and the bonds kept. Only what the user runs gets it (bt, from the shell); a program that only looks for devices gets "bluetooth". Answers are text; statuses: 0 OK, 1 NO_RADIO, 2 BUSY (a connection or pairing is already running), 3 FAILED (the reason is the text), 4 REFUSED (no request of this protocol, or nothing to answer: a passkey with no pairing asking for one), 5 SHOW (Pair: the text is six digits to type on the device; more answers follow), 6 ASK (Pair: type the six digits the device shows, as Passkey; more follow), 7 COMPARE (Pair: the text is six digits; does the device show the same? Answer with Confirm; more follow), 8 BAD (an address not as `bt list` writes it).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Pair (request 1)

Connects to a device and pairs with it (Secure Connections only), or, if it has a bond, encrypts the link with it. `random`: 0 for an LE device's public address - or a classic device's, if the last search found it by inquiry and not by LE (bt-classic-1); 1 if the address is a random one (`bt list` says "LE random"); 2 for a classic device. Answered Answer as it goes - SHOW, ASK or COMPARE when the user must act - and last OK (the text says the method and whether it protects against a man in the middle) or FAILED. One at a time.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | address | text8 |
| after | random | u8 |

Handles, in order: answer.

## Passkey (request 2)

The six digits the device shows, after Pair's ASK. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | value | u32 |

Handles, in order: answer.

## Confirm (request 3)

The user's answer to Pair's COMPARE: 1 the same, 0 not. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | same | u8 |

Handles, in order: answer.

## Cancel (request 4)

Gives up the connection or pairing running. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Bonds (request 5)

The bonds kept: a line each - the address paired with, its identity address if it gave one, and whether the pairing protected against a man in the middle. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |

Handles, in order: answer.

## Forget (request 6)

Forgets a device's bond (by any of its addresses). Answered Answer: OK, or FAILED if there was none.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | address | text8 |
| after | random | u8 |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: its status, and its text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

