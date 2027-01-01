# The `nic` protocol

*Version 1. Written by `tools/idl` from `idl/nic.idl`.*

The network card protocol (abi::nic): what a card's driver (e1000, or nic for virtio, both through user/src/nic_service.rs) and its clients say. A client sends frames in pieces with no handle; a question comes with a channel for the answer; a listener gets the frames it asked for, in the same pieces. The driver does not answer Version yet: as any request it does not know, it is answered Answer with BAD_REQUEST.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Info (request 1)

What the card is: answered InfoAnswer, or Answer with BAD_REQUEST.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |

Handles, in order: answer.

## Part (request 2)

Bytes of a frame, with more to come. From a client to the driver, or from the driver to a listener; no handle, no answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | bytes | bytes |

## Last (request 3)

The last bytes of a frame, or all of it; as Part.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | bytes | bytes |

## Listen (request 4)

From now on, frames of these types come to `frames`, and no longer to whoever listened for them before. Not answered. The types are big-endian u16s (the frame's bytes 12 and 13), at most 4; none means every frame no one else asked for.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | types | bytes |

Handles, in order: frames.

## Stats (request 5)

What the driver has counted: answered StatsAnswer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |

Handles, in order: answer.

## Stall (request 6)

A test: answered Answer with OK, then the driver does nothing for `ticks` (1 to abi::STALL_MAX).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | ticks | u64 |

Handles, in order: answer.

## DropFrame (request 7)

The pieces so far are of a frame that will not be finished. No handle, no answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |

## Crash (request 8)

A test (K82): answered Answer with OK, then the driver dies in the middle of the `frames`th frame it is given to send from now (1 to 1000000).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | frames | u64 |

Handles, in order: answer.

## Hint (request 9)

Before the pieces of a frame to send (K58): the card is to finish its checksum - the sum from `checksum_start`, put at `checksum_offset` past it - and, if `segment` is not 0, cut it into frames of that much TCP data. No handle, no answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |
| 1 | checksum_start | u16 |
| 3 | checksum_offset | u16 |
| 5 | segment | u16 |

## Checked (request 10)

From the driver to a listener, in place of Last: the last bytes of a frame whose checksums the card checked and found right (K58).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |
| 1 | bytes | bytes |

## ListenRing (request 11)

Frames through shared rings (K54), in place of messages: as Listen, with `memory`, abi::nic::RING_MEMORY bytes, zeroed, for two rings - the frames received at RING_IN, written by the driver, and the frames to send at RING_OUT, written by the client (the ring crate's layout). Not answered: the client asks Info after it, and finds abi::nic::RING_TAKEN at the memory's start if the driver took the rings; a driver that did not closed both handles. A memory RING_SEND_SIZE bytes longer for each (K203 step 5, at most RING_SENDS_MAX) asks for further rings of frames to send, one a client's thread, the k-th's frames on the card's queue pair k; the driver says how many it took at RING_SENDS_AT (0: none). After those, a further RING_SEND_SIZE bytes for each ring of frames received a client's thread asks for (K228, at most RING_RECEIVES_MAX, `ring_receive_at`), each with one more handle after `memory`: a channel for that ring's RingReady doorbells; a TCP segment the card took in on queue pair p goes to the (p mod taken)-th, everything else to RING_IN; the driver says how many it took at RING_RECEIVES_AT. With at least two, the client may ask the card to steer each connection to one of them (RSS): their count at RING_STEER_AT and the Toeplitz key, RSS_KEY bytes, at RING_KEY_AT; the driver writes 1 at RING_STEERED_AT if the card does. A driver that takes no rings of frames received closes every handle, and the client asks again without them. RING_CAPACITY_LARGE at RING_CAPACITY_AT (net-fast-2; 0 asks RING_CAPACITY) asks for rings of that size, laid out by `ring_memory(capacity)` and the functions after it; the driver then sets RING_TAKEN_LARGE in place of RING_TAKEN, and closes both handles for any other value there.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |
| 1 | types | bytes |

Handles, in order: frames, memory.

## RingReady (request 12)

A doorbell, from the driver on a ring listener's channel: frames are in its ring (K54). Sent only when the listener has said it sleeps.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 12 |

## RingSend (request 13)

A doorbell, from a client with rings: frames to send are in its ring (K54). Sent only when the driver has said it sleeps. No handle, no answer.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 13 |

## Groups (request 14)

The groups whose frames this card takes from now on (K36: IPv6's), as well as its own and everyone's, in place of those before: `groups` is six bytes each, abi::nic::GROUPS_MAX at most. Answered Answer: OK, or BAD_REQUEST for too many or an address that is not a group's.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 14 |
| 1 | groups | bytes |

Handles, in order: answer.

## Answer (a reply)

What Stall and Crash are answered, and any request the driver does not know: 0 OK, 1 BAD_REQUEST.

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |

## InfoAnswer (a reply)

What Info is answered: OK, the card's six-byte address in order, 1 if the link is up, and what the card does itself (abi::nic's OFFLOAD_ bits: 1 checksum, 2 checked, 4 segment).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | address0 | u8 |
| 2 | address1 | u8 |
| 3 | address2 | u8 |
| 4 | address3 | u8 |
| 5 | address4 | u8 |
| 6 | address5 | u8 |
| 7 | link_up | u8 |
| 8 | offloads | u8 |

## StatsAnswer (a reply)

What Stats is answered: OK and the counters since the driver started (abi::nic::Stats).

| Byte | Field | Type |
|---|---|---|
| 0 | status | u8 |
| 1 | received | u64 |
| 9 | delivered | u64 |
| 17 | not_ours | u64 |
| 25 | dropped | u64 |
| 33 | sent | u64 |
| 41 | refused | u64 |

