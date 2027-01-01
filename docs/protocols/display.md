# The `display` protocol

*Version 1. Written by `tools/idl` from `idl/display.idl`.*

The display protocol (abi::display): what init, the drivers of keyboards and pointing devices, and the shell send to the display, and to the terminal behind it (term, or the serial port's driver where there is no screen). One message each, its first byte saying what it is; numbers little-endian.

Numbers are little-endian. A `text8` or `bytes8` is a length in one byte, then that many bytes; a `text16` a length in two bytes, then that many; a `text` or `bytes` is the rest of the message; `words` the rest too, texts each ending in a zero byte.

## Version (request 0)

The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 0 |
| 1 | version | u16 |

Handles, in order: answer.

## Info (request 1)

From init, first: what to draw on, an abi::FramebufferInfo of 19 bytes. To the display it may bring one handle, the channel of a virtio GPU's flushes (K123), when there is one; the IDL has no optional handle, so it is not listed.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 1 |
| 1 | width | u32 |
| 5 | height | u32 |
| 9 | pitch | u32 |
| 13 | bpp | u8 |
| 14 | red_size | u8 |
| 15 | red_shift | u8 |
| 16 | green_size | u8 |
| 17 | green_shift | u8 |
| 18 | blue_size | u8 |
| 19 | blue_shift | u8 |

## Text (request 2)

Terminal bytes to show, passed on in order to the terminal.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 2 |
| 1 | bytes | bytes |

## Stall (request 3)

A test: the display does nothing for this many ticks (at most STALL_MAX).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 3 |
| 1 | ticks | u64 |

## Pointer (request 4)

From a pointing device's driver: absolute 0 (moved by x, y) or 1 (at x, y, each 0 to 0x7FFF); x and y are i32, here u32 of the same bits; buttons a bit each (1 left, 2 right, 4 middle); wheel an i8, here u8 of the same bits.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 4 |
| 1 | absolute | u8 |
| 2 | x | u32 |
| 6 | y | u32 |
| 10 | buttons | u8 |
| 11 | wheel | u8 |

## Bench (request 5)

The desktop benchmark: one composition and a drag, timed. Nothing follows - but `display bench compose` sends one byte more, 1 (BENCH_COMPOSE): the composition benchmark instead (k229-measure-1), each frame timed at this screen's size; the IDL has no optional field, so it is not listed. Or (k229-blend-2) 2 (BENCH_TEXTURES_OFF) or 3 (BENCH_TEXTURES_ON): windows' memory no longer kept as the GPU's textures, or every window's kept so (by default only translucent windows are) - `display bench textures off|on`. Or (gui-fast-1) 4 (gui::protocol::BENCH_FRAMES): the frames the display draws watched, each timed, and each new window to its first frame; sent again, what was seen said - `display bench frames`.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 5 |

## Keys (request 6)

Time the next `count` keys to the screen (at most KEYS_MAX).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 6 |
| 1 | count | u32 |

## Key (request 7)

From a keyboard's driver: a key code (Linux's numbering), and 1 down or 0 up - or code 0 and 2 (KEYS_UP, K285): the driver has just started, every key it said was down is up. 4 bytes, or 5 (small-display-1): then a last byte, the driver's number (abi::display::KEY_FROM_PS2 1, KEY_FROM_VIRTIO 2, KEY_FROM_USB 3, KEY_FROM_BLUETOOTH 4; below KEY_SOURCES), so that a driver's start lets go of its own keys only. The drivers send the 5-byte form; the display takes both, reading KEY's bytes itself (`key_of`). The layout below is the 4-byte form: the IDL has no optional last field, and `Key::decode` refuses the 5th byte - growing the layout would change display's released version 1, for no reader (nothing decodes KEY through it).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 7 |
| 1 | code | u16 |
| 3 | down | u8 |

## Layout (request 8)

The keyboard layout's name, ASCII, 1 to LAYOUT_NAME_MAX bytes ("us", "dvorak").

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 8 |
| 1 | name | text |

## CrashTerminal (request 9)

A test: passed on to the terminal, which crashes on it. Nothing follows.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 9 |

## Size (request 10)

To the terminal: its size, answered SizeAnswer on the handle.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 10 |

Handles, in order: answer.

## Deaf (request 11)

A test: the display reads no messages for this many ticks (at most STALL_MAX), but answers init's pings.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 11 |
| 1 | ticks | u64 |

## Mode (request 12)

To the terminal: the mode flags, 1 CANONICAL, 2 ECHO, 4 SIGNALS.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 12 |
| 1 | flags | u8 |

## Read (request 13)

To the terminal: the reader waits for the next line, or key in a raw mode. Nothing follows.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 13 |

## CrashWm (request 14)

A test: passed on to the window manager, which crashes on it. Nothing follows.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 14 |

## Accel (request 15)

The pointer's acceleration, 0 (off) to ACCEL_MAX.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 15 |
| 1 | level | u8 |

## Contrast (request 16)

High contrast: 1 on, 0 off.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 16 |
| 1 | on | u8 |

## Zoom (request 17)

The magnifier, 1 (none) to 3.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 17 |
| 1 | zoom | u8 |

## Reader (request 18)

The screen reader (K127): 1 on, 0 off.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 18 |
| 1 | on | u8 |

## Blank (request 20)

The screen off after this many minutes without a key or the pointer (K244): 0 never, at most 240.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 20 |
| 1 | minutes | u8 |

## Theme (request 21)

The theme (K231): 0 dark, 1 light. High contrast, when on, wins over both. (19 is desktop-3's display crash test, 20 power-1's Blank.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 21 |
| 1 | look | u8 |

## Pane (request 22)

To the terminal, from one of its shells (K271): a new tab's or pane's shell - the channel its screen comes on and the one its keys go to. Asked for by the terminal on the shell's keys (abi::stream::PANE). (19 is CRASH, 20 BLANK, 21 THEME.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 22 |

Handles, in order: screen, keys.

## Monitors (request 23)

The monitors (K232): the desktop on 1 to 4 of a virtio GPU's outputs, side by side.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 23 |
| 1 | count | u8 |

## ReduceMotion (request 24)

Reduce motion (K231): 1 the windows' animations off, 0 on again. High contrast turns them off too.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 24 |
| 1 | on | u8 |

## Directory (request 25)

To the terminal, from its shell (term-18): the shell's directory, told at a prompt when it changed - absolute, at most 240 bytes, UTF-8 with no control character (abi::stream::directory_of); empty when the shell's cannot be told, and the terminal forgets the one it had. The terminal keeps each pane's for the next start. (24 is desktop-18's ReduceMotion.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 25 |
| 1 | path | bytes |

## Touch (request 26)

From a touchscreen's driver (K232): every finger on the screen now, five bytes each - its number (the same while it is down), x and y as u16 on 0 to 0x7FFF - at most TOUCH_MAX (10); none, the touch has ended. What the fingers mean is the display's (gui::gesture).

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 26 |
| 1 | contacts | bytes |

## Chosen (request 27)

From the file chooser, on a choice's own channel only (K279) - the channel the display made for one window's Choose, never "display": the user's answer, `status` as the window protocol's Chosen, the plain name picked, and when picked the one file, passed on to the window that asked. On that channel the chooser also opens its window (window protocol OPEN), which the display then keeps for the user's own keys and clicks.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 27 |
| 1 | status | u8 |
| 2 | name | text |

Handles, in order: file.

## Scale (request 32)

A monitor's scale (K232, desktop-k232-1): `output` 0 to 3 (the GPU's scanout order; 0 the one monitor of any other screen), `scale` 1 to 3 chosen by hand or 0 automatic (the one its size calls for). The desktop is laid out again; each window that draws at its monitor's scale is told the new one.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 32 |
| 1 | output | u8 |
| 2 | scale | u8 |

## Accent (request 36)

The accent colour (look-1): red, green and blue - the focused window's title bar and edge, the start button, every window's focus ring and selection (each program told, window event Accent). Any colour; high contrast, when on, wins. Kept by settingsd as desktop.accent. (35 is login-screen-1's Forget; provisional.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 36 |
| 1 | red | u8 |
| 2 | green | u8 |
| 3 | blue | u8 |

## Shape (request 37)

The corners and the shadows (look-1's theme packs): the radius 0 to 8, the shadows' strength 0 to 3 (2 as before). Kept by settingsd as desktop.shape.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 37 |
| 1 | corners | u8 |
| 2 | shadow | u8 |

## Transparency (request 38)

Transparency (look-1): 1 on, 0 off - the panel and the start menu frosted glass, windows' own opacity shown; off, all solid. High contrast turns it off whatever it says. Kept by settingsd as desktop.transparency.

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 38 |
| 1 | on | u8 |

## Themes (request 39)

The cursor's and the icons' themes (look-2): the cursor's theme (0 thetaaj, 1 dark), its size 1 to 4, the icons' theme (0 thetaaj, 1 mono); 255 in any leaves that part as it is. High contrast draws its own cursor and mono icons whatever they say; the lock keeps the thetaaj cursor at the size chosen. Kept by settingsd as desktop.themes. (Provisional: the next free on 2027-01-01.)

| Byte | Field | Type |
|---|---|---|
| 0 | (what it is) | u8 = 39 |
| 1 | cursor | u8 |
| 2 | size | u8 |
| 3 | icons | u8 |

## SizeAnswer (a reply)

The terminal's answer to Size: `kind` is SIZE (10) again, then its columns and rows.

| Byte | Field | Type |
|---|---|---|
| 0 | kind | u8 |
| 1 | columns | u16 |
| 3 | rows | u16 |

