/* The `gpu` protocol, version 1. The gpu protocol: the private channel from the display to the driver of a virtio GPU (`gpu`, K123), both MaK-WSL's (k229-1, K229's step 1, agreed in mail 321 as a description of the channel as it is). init makes the channel, gives the driver its receiving end and the display a sending end with Info (idl/display.idl); the driver never answers on it. A message is one byte (Power), or one or more records of 16 bytes, each four u32s; a record's first u32 says what it is: a value below Report is a rectangle's x (Flush). Shape takes the rest of its message after its record. A driver started again (desktop-8) reads on from where the last stopped. No first byte of its own, so every message here is a reply; request 0, Version, is every protocol's and is not served on this channel.
 * Written by tools/idl from idl/gpu.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_GPU_H
#define TAAJ_PROTOCOL_GPU_H

#include <taaj/wire.h>

#define GPU_VERSION 1
#define GPU_OP_VERSION 0

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t gpu_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* Display to driver: this rectangle of the screen's resource was drawn - copy it to the host's resource and show it (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH). x below 0xFFFFFFF3 (every mark is above); cut to the resource. Up to BATCH_MAX in a message, each kept apart (gpu-2). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_flush_encode(unsigned char *out, size_t room, uint32_t x, uint32_t y, uint32_t width, uint32_t height)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    return at;
}

/* Display to driver (`display bench`): print what the flushes since the last report cost, `part` naming the part it closes (0: what came before the bench). mark is 0xFFFFFFFF; the rest 0. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_report_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t part, uint32_t unused, uint32_t unused2)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, part))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused2))
        return 0;
    return at;
}

/* Display to driver (K232): the monitors laid out again - `count` (1 to 4) Flush-shaped records follow, each a monitor's rectangle of the new resource, side by side. mark is 0xFFFFFFFE; the rest 0. What was waiting is dropped: the display draws everything again. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_layout_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t count, uint32_t unused, uint32_t unused2)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused2))
        return 0;
    return at;
}

/* Display to driver (K244): the screen off (0) or on (1), on every scanout showing it. The whole message is this one byte. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_power_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* Display to driver (k229-1): the pointer's hot spot (look-2: the arrow's tip, or a shape's middle) at (x, y) of the screen's resource on the cursor plane, the shape last sent; `shown` 0 hides it. mark is 0xFFFFFFFD. The driver shows it on the scanout whose rectangle holds (x, y), at (x, y) less that rectangle's corner; before any Shape, or without a cursor plane, it is only remembered. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_cursor_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t x, uint32_t y, uint32_t shown)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u32(out, room, &at, shown))
        return 0;
    return at;
}

/* Display to driver (k229-1): does this driver have a cursor plane? mark is 0xFFFFFFFC, sent alone, with the sending end of a channel the driver answers on: one byte, 1 (the cursor queue and a 64x64 cursor resource are set up: the display stops drawing the arrow) or 0 (not: it goes on drawing it). The driver keeps that end while it runs: the display sees it closed when the driver ends, draws the arrow again, and asks the next. The cursor is hidden until the next Cursor. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t gpu_hello_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t unused, uint32_t unused2, uint32_t unused3)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused2))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused3))
        return 0;
    return at;
}

/* Display to driver (k229-1): the pointer's picture, `width` x `height` (1 to 64 each; the display sends at most 60, as 64x64 and the record pass a message's 16 KiB) pixels of 32-bit ARGB, alpha in the top byte - straight, not premultiplied (look-2: smooth edges, alpha the pixel's cover) - row after row; (hot_x, hot_y) its hot spot (the arrow's tip, a shape's middle), inside it. mark is 0xFFFFFFFB. Sent when the shape, its look or its size changes (look-2; a monitor of another scale), and again after each Hello answered 1. Shown at the last Cursor's place, if it was shown. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_shape_encode(unsigned char *out, size_t room, uint32_t mark, uint16_t width, uint16_t height, uint16_t hot_x, uint16_t hot_y, uint32_t unused, const void *pixels, size_t pixels_length)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u16(out, room, &at, width))
        return 0;
    if (!taaj_put_u16(out, room, &at, height))
        return 0;
    if (!taaj_put_u16(out, room, &at, hot_x))
        return 0;
    if (!taaj_put_u16(out, room, &at, hot_y))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    if (!taaj_put_bytes(out, room, &at, pixels, pixels_length))
        return 0;
    return at;
}

/* Display to driver (k229-compose-1, K229 steps 3-5): window `window` (the display's number for it) is to show the program's GPU resource shared as `share` (gpu3d.idl's Share), with the share's proof - the handle the program gave the display with it (window.idl's Buffer). mark is 0xFFFFFFFA. The driver checks the proof is the share's, that the share is bound to no other window, and attaches the resource to its compositor's context, the display's own on the host; it answers Bound on the Hello's channel either way. A window had another share bound: that one is unbound first. Handles: proof. Its length, or 0 if it does not fit. */
static inline size_t gpu_bind_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t window, uint32_t share, uint32_t unused)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, share))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    return at;
}

/* Display to driver (k229-compose-1): window `window` shows no share any more (it closed, or went back to its memory): its resource taken out of the compositor's context. mark is 0xFFFFFFF9. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_unbind_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t window, uint32_t unused, uint32_t unused2)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused2))
        return 0;
    return at;
}

/* Display to driver (k229-compose-1), two records: window `window`'s pixels from (src_x, src_y), `size`'s low 16 bits wide and high 16 bits tall, drawn at (x, y) of the screen's resource, each a `scale` x `scale` square (`scale`'s low 8 bits, 1 to 9: a monitor's scale times the magnifier's, k229-blend-1), and (k229-blend-2) its bits 8-15 `clear`, 255 less the window's opacity: 0 an opaque window, its pixels BLITted as they are; more, laid over what is below with blending (a textured quad, each texel times the opacity, premultiplied; the display composed what is below on the CPU or the GPU blits it) - bits from 16 refused. Opaque: a virgl BLIT in the compositor's context, after the batch's copies and before its flushes, cut to the shared resource and to the screen. mark is 0xFFFFFFF8. For a window with no share bound - and (k229-blend-2) no memory adopted - nothing. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_blit_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t window, uint32_t x, uint32_t y, uint32_t src_x, uint32_t src_y, uint32_t size, uint32_t scale)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u32(out, room, &at, src_x))
        return 0;
    if (!taaj_put_u32(out, room, &at, src_y))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    if (!taaj_put_u32(out, room, &at, scale))
        return 0;
    return at;
}

/* Display to driver (k229-compose-1): this rectangle of the screen's resource is drawn by blits alone - show it (RESOURCE_FLUSH) without copying the guest's memory to the host. `size` as Blit's. mark is 0xFFFFFFF7. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_show_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t x, uint32_t y, uint32_t size)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    return at;
}

/* Display to driver (k229-compose-1, K229 step 6): when this batch is on the screen - its last command's fence answered by the host, its GL done - answer Presented with `serial`. mark is 0xFFFFFFF6. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_present_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t serial, uint32_t unused, uint32_t unused2)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, serial))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused))
        return 0;
    if (!taaj_put_u32(out, room, &at, unused2))
        return 0;
    return at;
}

/* Display to driver (k229-blend-1): lay one premultiplied colour `colour` (0xAARRGGBB: its red, green and blue already times its alpha - a shadow black with its alpha, a grip's line opaque) over the rectangle at (`place`'s low 16 bits, high 16 bits) of the screen's resource, `size` as Blit's: the screen's pixel becomes colour + pixel * (1 - alpha). Drawn in the compositor's context after every Blit of the batch - the shadows of windows above a GPU window and its grip, over its blitted picture - cut to the screen. At most 512 a batch. mark is 0xFFFFFFF5. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_shade_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t place, uint32_t size, uint32_t colour)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, place))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    if (!taaj_put_u32(out, room, &at, colour))
        return 0;
    return at;
}

/* Display to driver (k229-blend-2, K229 part 4): window `window`'s own memory - the handle sent with the record, READ (and TRANSFER) only - is to be its texture: `size`'s low 16 bits wide, high 16 tall (1 to 8192 each), rows `stride` bytes apart (a multiple of 4, at least the width's), 0x00RRGGBB pixels. mark is 0xFFFFFFF4. The driver makes a texture of the screen's format; with an IOMMU the device reads the memory itself (mapped read-only, nothing copied), without one the driver copies the rows each Upload names into its own memory (the screen's budget). It answers Bound for the window on the Hello's channel, its status with bit 8 (0x100) set - an Adopt's answer, not a Bind's - and `size` the size asked (so an answer to an older Adopt of the same window is told apart): 0, or 4, 5 (also when the driver has no 3D side at all), 6 the memory too small for the size, 7 no room (16 textures at most), 8 not plain memory (a pager's or a device's: a copy would wait on its pager). Blit and Show then draw the window from it; Unbind lets it go (a resize, or the program's share bound instead). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_adopt_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t window, uint32_t size, uint32_t stride)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    if (!taaj_put_u32(out, room, &at, stride))
        return 0;
    return at;
}

/* Display to driver (k229-blend-2): window `window`'s program drew the rectangle at (`place`'s low 16 bits, high 16 bits) of its memory, `size` as Blit's - copied (without an IOMMU) and sent to its texture (TRANSFER_TO_HOST_3D) before the batch's blits; cut to the window. mark is 0xFFFFFFF3. A batch keeps one rectangle a window, the union of its uploads; past 32 windows they are dropped (and said once). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_upload_encode(unsigned char *out, size_t room, uint32_t mark, uint32_t window, uint32_t place, uint32_t size)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, mark))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, place))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    return at;
}

/* Driver to display, on the Hello's channel (k229-compose-1): a record after its one-byte answer. `kind` 1: Bind's answer for `window` - `status` 0 bound (the resource `size`'s low 16 bits wide, high 16 tall), 1 no such share, 2 the handle is not its proof, 3 bound to another window, 4 the compositor's context could not be made or the resource attached, 5 the device has no 3D; to an Adopt (k229-blend-2) also 6 the memory does not hold the size, 7 no room for another texture. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_bound_encode(unsigned char *out, size_t room, uint32_t kind, uint32_t window, uint32_t status, uint32_t size)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, status))
        return 0;
    if (!taaj_put_u32(out, room, &at, size))
        return 0;
    return at;
}

/* Driver to display (k229-compose-1): `kind` 2, window `window`'s share `share` is gone - `why` 1 its resource destroyed, 2 its program's connection closed: the display shows the window's memory again, unless the window has another share by now (a resized window's program shares its new picture, and the old one is destroyed). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_unbound_encode(unsigned char *out, size_t room, uint32_t kind, uint32_t window, uint32_t why, uint32_t share)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, window))
        return 0;
    if (!taaj_put_u32(out, room, &at, why))
        return 0;
    if (!taaj_put_u32(out, room, &at, share))
        return 0;
    return at;
}

/* Driver to display (k229-compose-1): `kind` 3, the batch that asked Present with `serial` is on the screen: its last command's fence answered (the host's GL done with it) at `time`, the monotonic clock's nanoseconds. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_presented_encode(unsigned char *out, size_t room, uint32_t kind, uint32_t serial, uint64_t time)
{
    size_t at = 0;
    if (!taaj_put_u32(out, room, &at, kind))
        return 0;
    if (!taaj_put_u32(out, room, &at, serial))
        return 0;
    if (!taaj_put_u64(out, room, &at, time))
        return 0;
    return at;
}

/* Driver to display, on the channel Hello gave it (desktop-k232-1, hot-plug): which outputs have a monitor now, their sizes and (desktop-k232-2) their monitors' sizes in mm from their EDIDs. `kind` is 2 (gui::screen::OUTPUTS) when the device says its display changed (virtio-gpu's DISPLAY event): the display lays the desktop out again on the enabled ones, in order, with a Layout. `kind` 3 (OUTPUTS_NOW) is sent once after the answer to Hello: only the sizes in mm are taken, each monitor's default scale its dpi's. (The plane's answer is one byte, 0 or 1.) `outputs`: a count, then 13 bytes each - 1 enabled or 0, width and height as u32s, width and height in mm as u16s, 0 x 0 for none (gui::screen::outputs_to_bytes). Told apart from k229-compose-1's records on the same channel (Bound, Unbound, Presented: RECORD, 16 bytes, whose u32 kinds 2 and 3 begin as OUTPUTS and OUTPUTS_NOW do) by its length: 2 + 13 x count is never 16. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t gpu_outputs_encode(unsigned char *out, size_t room, uint8_t kind, const void *outputs, size_t outputs_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_bytes(out, room, &at, outputs, outputs_length))
        return 0;
    return at;
}

#endif
