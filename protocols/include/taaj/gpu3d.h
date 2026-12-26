/* The `gpu3d` protocol, version 1. The gpu3d protocol (K229, k229-virgl-1): a program's own 3D context on a virtio GPU with VIRGL (the host's OpenGL through QEMU's virglrenderer), served by the GPU's driver (`gpu`). A program given "gpu3d" sends Open on it, with a channel: that channel is then its connection, one context of its own. On it the program asks, and the driver answers each request with one reply, in order. Every resource it makes is its own: it is attached to its context alone, its memory is a piece of the program's own arena, and no request or command naming another's is carried out. Statuses: 0 OK, 1 REFUSED (a command stream or a request naming what is not the program's, or malformed: the driver's log says what and where), 2 NO_ROOM (its arena or its resources are full), 3 DEVICE (the host refused the command), 4 BAD_REQUEST, 5 NO_3D (the device has no VIRGL).
 * Written by tools/idl from idl/gpu3d.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_GPU3D_H
#define TAAJ_PROTOCOL_GPU3D_H

#include <taaj/wire.h>

#define GPU3D_VERSION 1
#define GPU3D_OP_VERSION 0
#define GPU3D_OP_OPEN 1
#define GPU3D_OP_CAPS 2
#define GPU3D_OP_CREATE 3
#define GPU3D_OP_DESTROY 4
#define GPU3D_OP_SUBMIT 5
#define GPU3D_OP_TRANSFER 6
#define GPU3D_OP_SHARE 7

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* On "gpu3d": a context of the program's own, with an arena of `pages` pages (0: the default, 2048 - 8 MiB; at most 4096) for its resources' memory. Answered Opened on `connection`, which is then the program's: closing it ends the context and frees everything it made. Handles: connection. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_open_encode(unsigned char *out, size_t room, uint32_t pages)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u32(out, room, &at, pages))
        return 0;
    return at;
}

/* The context's capability set, as the host gave it: answered Capset. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_caps_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    return at;
}

/* A resource of the host's (RESOURCE_CREATE_3D), its fields as virgl's (Mesa's struct virgl_winsys resource_create), and `size` bytes of the arena for its memory (0: none - a resource only the host holds, never transferred). Answered Created. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_create_encode(unsigned char *out, size_t room, uint32_t target, uint32_t format, uint32_t bind, uint32_t width, uint32_t height, uint32_t depth, uint32_t array_size, uint32_t last_level, uint32_t nr_samples, uint32_t flags, uint32_t size)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u32(out, room, &at, target))
        return 0;
    if (!taaj_put_u32(out, room, &at, format))
        return 0;
    if (!taaj_put_u32(out, room, &at, bind))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    if (!taaj_put_u32(out, room, &at, depth))
        return 0;
    if (!taaj_put_u32(out, room, &at, array_size))
        return 0;
    if (!taaj_put_u32(out, room, &at, last_level))
        return 0;
    if (!taaj_put_u32(out, room, &at, nr_samples))
        return 0;
    if (!taaj_put_u32(out, room, &at, flags))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    return at;
}

/* The program's resource gone: its piece of the arena free again. Answered Done. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_destroy_encode(unsigned char *out, size_t room, uint32_t resource)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u32(out, room, &at, resource))
        return 0;
    return at;
}

/* `length` bytes of virgl commands at `offset` of the arena, for the host to run in the program's context (SUBMIT_3D). The driver copies them out of the arena first and checks the copy: a multiple of 4 bytes, at most 266240 (Mesa's VIRGL_MAX_CMDBUF_DWORDS), every command one it knows, every resource named the program's. Answered Done once the host has taken them. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_submit_encode(unsigned char *out, size_t room, uint64_t offset, uint32_t length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    if (!taaj_put_u64(out, room, &at, offset))
        return 0;
    if (!taaj_put_u32(out, room, &at, length))
        return 0;
    return at;
}

/* A box of the program's resource copied between its memory (at `offset` of the resource's piece, rows `stride` bytes apart, layers `layer_stride`) and the host's copy of it: `direction` 1 to the host (TRANSFER_TO_HOST_3D), 2 from it (TRANSFER_FROM_HOST_3D, done when answered). Answered Done. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_transfer_encode(unsigned char *out, size_t room, uint32_t resource, uint8_t direction, uint32_t level, uint32_t x, uint32_t y, uint32_t z, uint32_t width, uint32_t height, uint32_t depth, uint64_t offset, uint32_t stride, uint32_t layer_stride)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_u32(out, room, &at, resource))
        return 0;
    if (!taaj_put_u8(out, room, &at, direction))
        return 0;
    if (!taaj_put_u32(out, room, &at, level))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u32(out, room, &at, z))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    if (!taaj_put_u32(out, room, &at, depth))
        return 0;
    if (!taaj_put_u64(out, room, &at, offset))
        return 0;
    if (!taaj_put_u32(out, room, &at, stride))
        return 0;
    if (!taaj_put_u32(out, room, &at, layer_stride))
        return 0;
    return at;
}

/* The program's resource `resource` offered to the display as a window's pixels (k229-compose-1, K229 step 3): answered Shared. Only a texture made to be drawn into (a render target, 2D, at most 32768 a side) may be shared. Pass the share's number and its proof to the display with the window (window.idl's Buffer): the display hands both to the driver, which checks the proof and only then lets its own compositor's context read the resource - nothing else ever reaches it, and no other program's context. Shared again: the same number, another proof. Destroyed, or the connection closed, the share is gone and the window shows its memory again. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_share_encode(unsigned char *out, size_t room, uint32_t resource)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    if (!taaj_put_u32(out, room, &at, resource))
        return 0;
    return at;
}

/* Open's answer: the context's number, the arena's size in bytes, and - if OK - the arena itself, a memory object to map READ and WRITE; the capset the context speaks (2 VIRGL2, or 1 VIRGL) and its version. Handles: arena. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_opened_encode(unsigned char *out, size_t room, uint8_t status, uint32_t context, uint64_t bytes, uint32_t capset, uint32_t capset_version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, context))
        return 0;
    if (!taaj_put_u64(out, room, &at, bytes))
        return 0;
    if (!taaj_put_u32(out, room, &at, capset))
        return 0;
    if (!taaj_put_u32(out, room, &at, capset_version))
        return 0;
    return at;
}

/* Caps' answer: the capability set's bytes (virgl's union virgl_caps, as the host wrote it). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_capset_encode(unsigned char *out, size_t room, uint8_t status, const void *data, size_t data_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_bytes(out, room, &at, data, data_length))
        return 0;
    return at;
}

/* Create's answer: the resource's number, to name it in commands, and where its piece of the arena starts. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_created_encode(unsigned char *out, size_t room, uint8_t status, uint32_t resource, uint64_t offset)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, resource))
        return 0;
    if (!taaj_put_u64(out, room, &at, offset))
        return 0;
    return at;
}

/* The answer to Destroy, Submit and Transfer. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_done_encode(unsigned char *out, size_t room, uint8_t status)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    return at;
}

/* Share's answer: the share's number and, if OK, its proof - a channel's sending end; the driver keeps the receiving end, and recognises the proof by what arrives there. Statuses: REFUSED (not the program's resource, or not one that can be shared), NO_ROOM (the driver's shares are full). Handles: proof. Its length, or 0 if it does not fit. */
static inline size_t gpu3d_shared_encode(unsigned char *out, size_t room, uint8_t status, uint32_t share)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, share))
        return 0;
    return at;
}

#endif
