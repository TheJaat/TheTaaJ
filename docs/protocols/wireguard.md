# The `wireguard` protocol

*Version 1. Written by `tools/idl` from `idl/wireguard.idl`.*

WireGuard (wireguard-1), served by the wireguard service on "wireguard": tunnels imported from wg-quick's files, brought up and down, and shown - for the `wg` command. The tunnel itself reaches the network service as a card, "nic.wg". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no tunnel of that name), 2 BAD_CONFIG (the file is refused: the text says on which line and for which key, never a value), 3 FAILED (the reason is the text), 4 BUSY (another tunnel is up), 5 REFUSED (no request of this protocol), 6 LOCKED (the keyring is locked: its keys cannot be sealed or unsealed yet). A private or preshared key is never said back or logged: it is sealed by keyd (keyring.wireguard's key wireguard.keys) into /var/wireguard/NAME.key as soon as it comes, and the configuration kept without it in /var/wireguard/NAME.conf.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Import (request 1)

The wg-quick file `config` (its text, at most 12 KiB) kept as the tunnel `name` (1 to 15 letters, digits, `_`, `=`, `+`, `.` and `-`, as Linux's interface names): read strictly - PostUp and the other commands wg-quick runs are refused, as are keys it does not know - its secrets sealed and written apart. A tunnel of that name is replaced (not one that is up: BUSY). Answered Answer: OK with what was kept and any warning (DNS not applied, IPv6 not carried), BAD_CONFIG, LOCKED or FAILED.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | name | text8 |
| after | config | bytes (secret: never formatted) |

Handles, in order: answer.

## Up (request 2)

The tunnel `name` up: its keys unsealed, its socket bound, the card's link up - net then asks its address by DHCP, which the card answers with the configuration's. The routes are `wg up`'s to set (it holds net.admin; this service does not): the answer's lines `lease ADDRESS/PREFIX GATEWAY`, `route NETWORK/PREFIX` for each IPv4 AllowedIP, `endpoint ADDRESS` for each peer's, and `all` if a peer's AllowedIPs take every address. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | name | text8 |

Handles, in order: answer.

## Down (request 3)

The tunnel `name` down: every session's keys wiped, the socket closed, the card's link down. Answered Answer with the same lines as Up, for `wg down` to take its routes away by - also when this service was started again since (the tunnel is then already down).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | name | text8 |

Handles, in order: answer.

## Show (request 4)

What `wg show` says: the tunnel up, if one is - its public key, port, and each peer's public key, endpoint, AllowedIPs, last handshake, bytes in and out and persistent keepalive - then the tunnels kept. Never a private or preshared key. Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Set (request 5)

A setting of the tunnel up, `words`: `rekey-after SECONDS` - REKEY_AFTER_TIME shortened (1 to 120; a test's, to see a rekey soon; never lengthened). Answered Answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | words | text |

Handles, in order: answer.

## Answer (a reply)

What a request is answered: its status, and its text.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

