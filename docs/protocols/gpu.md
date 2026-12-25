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

Display to driver: this rectangle of the screen's resource was drawn - copy it to the host's resource and show it (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH). x below 0xFFFFFFFB; cut to the resource. Up to BATCH_MAX in a message, each kept apart (gpu-2).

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

## Outputs (a reply)

Driver to display, on the channel Hello gave it (desktop-k232-1, hot-plug): which outputs have a monitor now, their sizes and (desktop-k232-2) their monitors' sizes in mm from their EDIDs. `kind` is 2 (gui::screen::OUTPUTS) when the device says its display changed (virtio-gpu's DISPLAY event): the display lays the desktop out again on the enabled ones, in order, with a Layout. `kind` 3 (OUTPUTS_NOW) is sent once after the answer to Hello: only the sizes in mm are taken, each monitor's default scale its dpi's. (The plane's answer is one byte, 0 or 1.) `outputs`: a count, then 13 bytes each - 1 enabled or 0, width and height as u32s, width and height in mm as u16s, 0 x 0 for none (gui::screen::outputs_to_bytes).

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | outputs | bytes |

