# The `gpu` protocol

*Version 1. Written by `tools/idl` from `idl/gpu.idl`.*

The gpu protocol: the private channel from the display to the driver of a virtio GPU (`gpu`, K123), both MaK-WSL's (k229-1, K229's step 1, agreed in mail 321 as a description of the channel as it is). init makes the channel, gives the driver its receiving end and the display a sending end with Info (idl/display.idl); the driver never answers on it. A message is one byte (Power), or one or more records of 16 bytes, each four u32s; a record's first u32 says what it is: a value below Report is a rectangle's x (Flush). Shape takes the rest of its message after its record. A driver started again (desktop-8) reads on from where the last stopped. No first byte of its own, so every message here is a reply; request 0, Version, is every protocol's and is not served on this channel.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Flush (a reply)

Display to driver: this rectangle of the screen's resource was drawn - copy it to the host's resource and show it (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH). x below 0xFFFFFFF7 (every mark is above); cut to the resource. Up to BATCH_MAX in a message, each kept apart (gpu-2).

| Byte | Field | Type |
|---|---|---|
| 0 | x | u32 |
| 4 | y | u32 |
| 8 | width | u32 |
| 12 | height | u32 |

## Report (a reply)

Display to driver (`display bench`): print what the flushes since the last report cost, `part` naming the part it closes (0: what came before the bench). mark is 0xFFFFFFFF; the rest 0.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | part | u32 |
| 8 | unused | u32 |
| 12 | unused2 | u32 |

## Layout (a reply)

Display to driver (K232): the monitors laid out again - `count` (1 to 4) Flush-shaped records follow, each a monitor's rectangle of the new resource, side by side. mark is 0xFFFFFFFE; the rest 0. What was waiting is dropped: the display draws everything again.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | count | u32 |
| 8 | unused | u32 |
| 12 | unused2 | u32 |

## Power (a reply)

Display to driver (K244): the screen off (0) or on (1), on every scanout showing it. The whole message is this one byte.

| Byte | Field | Type |
|---|---|---|
| 0 | on | u8 |

## Cursor (a reply)

Display to driver (k229-1): the arrow's tip at (x, y) of the screen's resource on the cursor plane, the shape last sent; `shown` 0 hides it. mark is 0xFFFFFFFD. The driver shows it on the scanout whose rectangle holds (x, y), at (x, y) less that rectangle's corner; before any Shape, or without a cursor plane, it is only remembered.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | x | u32 |
| 8 | y | u32 |
| 12 | shown | u32 |

## Hello (a reply)

Display to driver (k229-1): does this driver have a cursor plane? mark is 0xFFFFFFFC, sent alone, with the sending end of a channel the driver answers on: one byte, 1 (the cursor queue and a 64x64 cursor resource are set up: the display stops drawing the arrow) or 0 (not: it goes on drawing it). The driver keeps that end while it runs: the display sees it closed when the driver ends, draws the arrow again, and asks the next. The cursor is hidden until the next Cursor.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | unused | u32 |
| 8 | unused2 | u32 |
| 12 | unused3 | u32 |

Handles, in order: answer.

## Shape (a reply)

Display to driver (k229-1): the arrow's picture, `width` x `height` (1 to 64 each) pixels of 32-bit ARGB, alpha in the top byte (0 clear, 255 solid), row after row; (hot_x, hot_y) its tip, inside it. mark is 0xFFFFFFFB. Sent when the shape changes (a monitor of another scale), and again after each Hello answered 1. Shown at the last Cursor's place, if it was shown.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | width | u16 |
| 6 | height | u16 |
| 8 | hot_x | u16 |
| 10 | hot_y | u16 |
| 12 | unused | u32 |
| 16 | pixels | bytes |

## Bind (a reply)

Display to driver (k229-compose-1, K229 steps 3-5): window `window` (the display's number for it) is to show the program's GPU resource shared as `share` (gpu3d.idl's Share), with the share's proof - the handle the program gave the display with it (window.idl's Buffer). mark is 0xFFFFFFFA. The driver checks the proof is the share's, that the share is bound to no other window, and attaches the resource to its compositor's context, the display's own on the host; it answers Bound on the Hello's channel either way. A window had another share bound: that one is unbound first.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | window | u32 |
| 8 | share | u32 |
| 12 | unused | u32 |

Handles, in order: proof.

## Unbind (a reply)

Display to driver (k229-compose-1): window `window` shows no share any more (it closed, or went back to its memory): its resource taken out of the compositor's context. mark is 0xFFFFFFF9.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | window | u32 |
| 8 | unused | u32 |
| 12 | unused2 | u32 |

## Blit (a reply)

Display to driver (k229-compose-1), two records: window `window`'s pixels from (src_x, src_y), `size`'s low 16 bits wide and high 16 bits tall, drawn at (x, y) of the screen's resource, each a `scale` x `scale` square (1 to 9: a monitor's scale times the magnifier's, k229-blend-1) - a virgl BLIT in the compositor's context, after the batch's copies and before its flushes, cut to the shared resource and to the screen. mark is 0xFFFFFFF8. For a window with no share bound, nothing.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | window | u32 |
| 8 | x | u32 |
| 12 | y | u32 |
| 16 | src_x | u32 |
| 20 | src_y | u32 |
| 24 | size | u32 |
| 28 | scale | u32 |

## Show (a reply)

Display to driver (k229-compose-1): this rectangle of the screen's resource is drawn by blits alone - show it (RESOURCE_FLUSH) without copying the guest's memory to the host. `size` as Blit's. mark is 0xFFFFFFF7.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | x | u32 |
| 8 | y | u32 |
| 12 | size | u32 |

## Present (a reply)

Display to driver (k229-compose-1, K229 step 6): when this batch is on the screen - its last command's fence answered by the host, its GL done - answer Presented with `serial`. mark is 0xFFFFFFF6.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | serial | u32 |
| 8 | unused | u32 |
| 12 | unused2 | u32 |

## Shade (a reply)

Display to driver (k229-blend-1): lay one premultiplied colour `colour` (0xAARRGGBB: its red, green and blue already times its alpha - a shadow black with its alpha, a grip's line opaque) over the rectangle at (`place`'s low 16 bits, high 16 bits) of the screen's resource, `size` as Blit's: the screen's pixel becomes colour + pixel * (1 - alpha). Drawn in the compositor's context after every Blit of the batch - the shadows of windows above a GPU window and its grip, over its blitted picture - cut to the screen. At most 512 a batch. mark is 0xFFFFFFF5.

| Byte | Field | Type |
|---|---|---|
| 0 | mark | u32 |
| 4 | place | u32 |
| 8 | size | u32 |
| 12 | colour | u32 |

## Bound (a reply)

Driver to display, on the Hello's channel (k229-compose-1): a record after its one-byte answer. `kind` 1: Bind's answer for `window` - `status` 0 bound (the resource `size`'s low 16 bits wide, high 16 tall), 1 no such share, 2 the handle is not its proof, 3 bound to another window, 4 the compositor's context could not be made or the resource attached, 5 the device has no 3D.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u32 |
| 4 | window | u32 |
| 8 | status | u32 |
| 12 | size | u32 |

## Unbound (a reply)

Driver to display (k229-compose-1): `kind` 2, window `window`'s share `share` is gone - `why` 1 its resource destroyed, 2 its program's connection closed: the display shows the window's memory again, unless the window has another share by now (a resized window's program shares its new picture, and the old one is destroyed).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u32 |
| 4 | window | u32 |
| 8 | why | u32 |
| 12 | share | u32 |

## Presented (a reply)

Driver to display (k229-compose-1): `kind` 3, the batch that asked Present with `serial` is on the screen: its last command's fence answered (the host's GL done with it) at `time`, the monotonic clock's nanoseconds.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u32 |
| 4 | serial | u32 |
| 8 | time | u64 |

## Outputs (a reply)

Driver to display, on the channel Hello gave it (desktop-k232-1, hot-plug): which outputs have a monitor now, their sizes and (desktop-k232-2) their monitors' sizes in mm from their EDIDs. `kind` is 2 (gui::screen::OUTPUTS) when the device says its display changed (virtio-gpu's DISPLAY event): the display lays the desktop out again on the enabled ones, in order, with a Layout. `kind` 3 (OUTPUTS_NOW) is sent once after the answer to Hello: only the sizes in mm are taken, each monitor's default scale its dpi's. (The plane's answer is one byte, 0 or 1.) `outputs`: a count, then 13 bytes each - 1 enabled or 0, width and height as u32s, width and height in mm as u16s, 0 x 0 for none (gui::screen::outputs_to_bytes). Told apart from k229-compose-1's records on the same channel (Bound, Unbound, Presented: RECORD, 16 bytes, whose u32 kinds 2 and 3 begin as OUTPUTS and OUTPUTS_NOW do) by its length: 2 + 13 x count is never 16.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | outputs | bytes |

