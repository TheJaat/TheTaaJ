# The `mdns` protocol

*Version 1. Written by `tools/idl` from `idl/mdns.idl`.*

Multicast DNS and DNS-SD (mdns-1, RFC 6762 and 6763; docs/design/mdns.md): what programs ask of the machine's mdnsd - `.local` names' addresses, the services on the link, and (on "mdns.publish", administrators') a service of this machine's announced. Each request comes with a channel for the answer first among its handles; each waits at most `wait_ms` (5000 at most) for answers from the link, and at most 32 wait at once (NO_ROOM past that). Statuses (mdns::client): 0 OK, 1 BAD_REQUEST, 2 NO_SUCH (nothing answered by then), 3 NO_ROOM, 4 NOT_ALLOWED, 5 HELD (announcing is off: published when it is turned on). Names and TXT strings come from the link: a program writing them to a terminal escapes them (mdns::client::escape).

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Resolve (request 1)

`name`'s addresses (a `.local` name; BAD_REQUEST otherwise): `family` 4, 6 or 0 for both. Answered Addresses, or Answer with NO_SUCH.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | family | u8 |
| 2 | wait_ms | u16 |
| 4 | name | text |

Handles, in order: answer.

## Browse (request 2)

The instances of service type `kind` (`_ipp._tcp.local`) heard by the deadline: answered Instances.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | wait_ms | u16 |
| 3 | kind | text |

Handles, in order: answer.

## Lookup (request 3)

Instance `instance` of `kind`: its host, port, TXT and the host's addresses. Answered Service, or Answer with NO_SUCH.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | wait_ms | u16 |
| 3 | instance | text8 |
| after | kind | text |

Handles, in order: answer.

## Status (request 4)

What mdnsd is doing: answered Answer with OK and its lines - the name announced, announcing on or off, the interfaces, the cache, the counters.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |

Handles, in order: answer.

## Publish (request 5)

On "mdns.publish" only: `instance` of `kind` on `port`, with the TXT strings `txt` (each a length byte and its bytes; 1300 bytes at most), announced while `keep` is open - closed, it is said goodbye to. Answered Published once it is probed (with the name taken after any rename), or at once with HELD; or Answer (BAD_REQUEST, NO_ROOM: 16 at most, NOT_ALLOWED on "mdns").

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |
| 1 | port | u16 |
| 3 | instance | text8 |
| after | kind | text8 |
| after | txt | bytes |

Handles, in order: answer, keep.

## Answer (a reply)

A failure, or Status's lines.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | text | text |

## Addresses (a reply)

Resolve's answer: OK, then each address, 16 bytes (an IPv4 one as ::ffff:a.b.c.d).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | addresses | bytes |

## Instances (a reply)

Browse's answer: OK, then each instance's label, a length byte and its bytes - a label may hold any byte, dots too.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | instances | bytes |

## Service (a reply)

Lookup's answer: OK, the port, the host's name, its addresses (16 bytes each), then the TXT strings (each a length byte and its bytes).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | port | u16 |
| 3 | host | text8 |
| after | addresses | bytes8 |
| after | txt | bytes |

## Published (a reply)

Publish's answer: OK or HELD, and the instance's name now.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | instance | text |

