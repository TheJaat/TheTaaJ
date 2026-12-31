/* The `nic` protocol, version 1. The network card protocol (abi::nic): what a card's driver (e1000, or nic for virtio, both through user/src/nic_service.rs) and its clients say. A client sends frames in pieces with no handle; a question comes with a channel for the answer; a listener gets the frames it asked for, in the same pieces. The driver does not answer Version yet: as any request it does not know, it is answered Answer with BAD_REQUEST.
 * Written by tools/idl from idl/nic.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_NIC_H
#define TAAJ_PROTOCOL_NIC_H

#include <taaj/wire.h>

#define NIC_VERSION 1
#define NIC_OP_VERSION 0
#define NIC_OP_INFO 1
#define NIC_OP_PART 2
#define NIC_OP_LAST 3
#define NIC_OP_LISTEN 4
#define NIC_OP_STATS 5
#define NIC_OP_STALL 6
#define NIC_OP_DROP_FRAME 7
#define NIC_OP_CRASH 8
#define NIC_OP_HINT 9
#define NIC_OP_CHECKED 10
#define NIC_OP_LISTEN_RING 11
#define NIC_OP_RING_READY 12
#define NIC_OP_RING_SEND 13
#define NIC_OP_GROUPS 14

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t nic_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* What the card is: answered InfoAnswer, or Answer with BAD_REQUEST. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t nic_info_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    return at;
}

/* Bytes of a frame, with more to come. From a client to the driver, or from the driver to a listener; no handle, no answer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_part_encode(unsigned char *out, size_t room, const void *bytes, size_t bytes_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_bytes(out, room, &at, bytes, bytes_length))
        return 0;
    return at;
}

/* The last bytes of a frame, or all of it; as Part. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_last_encode(unsigned char *out, size_t room, const void *bytes, size_t bytes_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_bytes(out, room, &at, bytes, bytes_length))
        return 0;
    return at;
}

/* From now on, frames of these types come to `frames`, and no longer to whoever listened for them before. Not answered. The types are big-endian u16s (the frame's bytes 12 and 13), at most 4; none means every frame no one else asked for. Handles: frames. Its length, or 0 if it does not fit. */
static inline size_t nic_listen_encode(unsigned char *out, size_t room, const void *types, size_t types_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_bytes(out, room, &at, types, types_length))
        return 0;
    return at;
}

/* What the driver has counted: answered StatsAnswer. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t nic_stats_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    return at;
}

/* A test: answered Answer with OK, then the driver does nothing for `ticks` (1 to abi::STALL_MAX). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t nic_stall_encode(unsigned char *out, size_t room, uint64_t ticks)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_u64(out, room, &at, ticks))
        return 0;
    return at;
}

/* The pieces so far are of a frame that will not be finished. No handle, no answer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_drop_frame_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    return at;
}

/* A test (K82): answered Answer with OK, then the driver dies in the middle of the `frames`th frame it is given to send from now (1 to 1000000). Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t nic_crash_encode(unsigned char *out, size_t room, uint64_t frames)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_u64(out, room, &at, frames))
        return 0;
    return at;
}

/* Before the pieces of a frame to send (K58): the card is to finish its checksum - the sum from `checksum_start`, put at `checksum_offset` past it - and, if `segment` is not 0, cut it into frames of that much TCP data. No handle, no answer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_hint_encode(unsigned char *out, size_t room, uint16_t checksum_start, uint16_t checksum_offset, uint16_t segment)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    if (!taaj_put_u16(out, room, &at, checksum_start))
        return 0;
    if (!taaj_put_u16(out, room, &at, checksum_offset))
        return 0;
    if (!taaj_put_u16(out, room, &at, segment))
        return 0;
    return at;
}

/* From the driver to a listener, in place of Last: the last bytes of a frame whose checksums the card checked and found right (K58). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_checked_encode(unsigned char *out, size_t room, const void *bytes, size_t bytes_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 10))
        return 0;
    if (!taaj_put_bytes(out, room, &at, bytes, bytes_length))
        return 0;
    return at;
}

/* Frames through shared rings (K54), in place of messages: as Listen, with `memory`, abi::nic::RING_MEMORY bytes, zeroed, for two rings - the frames received at RING_IN, written by the driver, and the frames to send at RING_OUT, written by the client (the ring crate's layout). Not answered: the client asks Info after it, and finds abi::nic::RING_TAKEN at the memory's start if the driver took the rings; a driver that did not closed both handles. A memory RING_SEND_SIZE bytes longer for each (K203 step 5, at most RING_SENDS_MAX) asks for further rings of frames to send, one a client's thread, the k-th's frames on the card's queue pair k; the driver says how many it took at RING_SENDS_AT (0: none). After those, a further RING_SEND_SIZE bytes for each ring of frames received a client's thread asks for (K228, at most RING_RECEIVES_MAX, `ring_receive_at`), each with one more handle after `memory`: a channel for that ring's RingReady doorbells; a TCP segment the card took in on queue pair p goes to the (p mod taken)-th, everything else to RING_IN; the driver says how many it took at RING_RECEIVES_AT. With at least two, the client may ask the card to steer each connection to one of them (RSS): their count at RING_STEER_AT and the Toeplitz key, RSS_KEY bytes, at RING_KEY_AT; the driver writes 1 at RING_STEERED_AT if the card does. A driver that takes no rings of frames received closes every handle, and the client asks again without them. RING_CAPACITY_LARGE at RING_CAPACITY_AT (net-fast-2; 0 asks RING_CAPACITY) asks for rings of that size, laid out by `ring_memory(capacity)` and the functions after it; the driver then sets RING_TAKEN_LARGE in place of RING_TAKEN, and closes both handles for any other value there. Handles: frames, memory. Its length, or 0 if it does not fit. */
static inline size_t nic_listen_ring_encode(unsigned char *out, size_t room, const void *types, size_t types_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 11))
        return 0;
    if (!taaj_put_bytes(out, room, &at, types, types_length))
        return 0;
    return at;
}

/* A doorbell, from the driver on a ring listener's channel: frames are in its ring (K54). Sent only when the listener has said it sleeps. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_ring_ready_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 12))
        return 0;
    return at;
}

/* A doorbell, from a client with rings: frames to send are in its ring (K54). Sent only when the driver has said it sleeps. No handle, no answer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_ring_send_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 13))
        return 0;
    return at;
}

/* The groups whose frames this card takes from now on (K36: IPv6's), as well as its own and everyone's, in place of those before: `groups` is six bytes each, abi::nic::GROUPS_MAX at most. Answered Answer: OK, or BAD_REQUEST for too many or an address that is not a group's. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t nic_groups_encode(unsigned char *out, size_t room, const void *groups, size_t groups_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 14))
        return 0;
    if (!taaj_put_bytes(out, room, &at, groups, groups_length))
        return 0;
    return at;
}

/* What Stall and Crash are answered, and any request the driver does not know: 0 OK, 1 BAD_REQUEST. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_answer_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* What Info is answered: OK, the card's six-byte address in order, 1 if the link is up, and what the card does itself (abi::nic's OFFLOAD_ bits: 1 checksum, 2 checked, 4 segment). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_info_answer_encode(unsigned char *out, size_t room, uint8_t status, uint8_t address0, uint8_t address1, uint8_t address2, uint8_t address3, uint8_t address4, uint8_t address5, uint8_t link_up, uint8_t offloads)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u8(out, room, &at, address0))
        return 0;
    if (!taaj_put_u8(out, room, &at, address1))
        return 0;
    if (!taaj_put_u8(out, room, &at, address2))
        return 0;
    if (!taaj_put_u8(out, room, &at, address3))
        return 0;
    if (!taaj_put_u8(out, room, &at, address4))
        return 0;
    if (!taaj_put_u8(out, room, &at, address5))
        return 0;
    if (!taaj_put_u8(out, room, &at, link_up))
        return 0;
    if (!taaj_put_u8(out, room, &at, offloads))
        return 0;
    return at;
}

/* What Stats is answered: OK and the counters since the driver started (abi::nic::Stats). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t nic_stats_answer_encode(unsigned char *out, size_t room, uint8_t status, uint64_t received, uint64_t delivered, uint64_t not_ours, uint64_t dropped, uint64_t sent, uint64_t refused)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u64(out, room, &at, received))
        return 0;
    if (!taaj_put_u64(out, room, &at, delivered))
        return 0;
    if (!taaj_put_u64(out, room, &at, not_ours))
        return 0;
    if (!taaj_put_u64(out, room, &at, dropped))
        return 0;
    if (!taaj_put_u64(out, room, &at, sent))
        return 0;
    if (!taaj_put_u64(out, room, &at, refused))
        return 0;
    return at;
}

#endif
