/* The `display` protocol, version 1. The display protocol (abi::display): what init, the drivers of keyboards and pointing devices, and the shell send to the display, and to the terminal behind it (term, or the serial port's driver where there is no screen). One message each, its first byte saying what it is; numbers little-endian.
 * Written by tools/idl from idl/display.idl: change that, not this. */
#ifndef TAAJ_PROTOCOL_DISPLAY_H
#define TAAJ_PROTOCOL_DISPLAY_H

#include <taaj/wire.h>

#define DISPLAY_VERSION 1
#define DISPLAY_OP_VERSION 0
#define DISPLAY_OP_INFO 1
#define DISPLAY_OP_TEXT 2
#define DISPLAY_OP_STALL 3
#define DISPLAY_OP_POINTER 4
#define DISPLAY_OP_BENCH 5
#define DISPLAY_OP_KEYS 6
#define DISPLAY_OP_KEY 7
#define DISPLAY_OP_LAYOUT 8
#define DISPLAY_OP_CRASH_TERMINAL 9
#define DISPLAY_OP_SIZE 10
#define DISPLAY_OP_DEAF 11
#define DISPLAY_OP_MODE 12
#define DISPLAY_OP_READ 13
#define DISPLAY_OP_CRASH_WM 14
#define DISPLAY_OP_ACCEL 15
#define DISPLAY_OP_CONTRAST 16
#define DISPLAY_OP_ZOOM 17
#define DISPLAY_OP_READER 18
#define DISPLAY_OP_BLANK 20
#define DISPLAY_OP_THEME 21
#define DISPLAY_OP_PANE 22
#define DISPLAY_OP_MONITORS 23
#define DISPLAY_OP_REDUCE_MOTION 24
#define DISPLAY_OP_DIRECTORY 25
#define DISPLAY_OP_TOUCH 26
#define DISPLAY_OP_CHOSEN 27
#define DISPLAY_OP_SCALE 32
#define DISPLAY_OP_ACCENT 36
#define DISPLAY_OP_SHAPE 37
#define DISPLAY_OP_TRANSPARENCY 38
#define DISPLAY_OP_THEMES 39

/* The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t display_version_encode(unsigned char *out, size_t room, uint16_t version)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 0))
        return 0;
    if (!taaj_put_u16(out, room, &at, version))
        return 0;
    return at;
}

/* From init, first: what to draw on, an abi::FramebufferInfo of 19 bytes. To the display it may bring one handle, the channel of a virtio GPU's flushes (K123), when there is one; the IDL has no optional handle, so it is not listed. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_info_encode(unsigned char *out, size_t room, uint32_t width, uint32_t height, uint32_t pitch, uint8_t bpp, uint8_t red_size, uint8_t red_shift, uint8_t green_size, uint8_t green_shift, uint8_t blue_size, uint8_t blue_shift)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 1))
        return 0;
    if (!taaj_put_u32(out, room, &at, width))
        return 0;
    if (!taaj_put_u32(out, room, &at, height))
        return 0;
    if (!taaj_put_u32(out, room, &at, pitch))
        return 0;
    if (!taaj_put_u8(out, room, &at, bpp))
        return 0;
    if (!taaj_put_u8(out, room, &at, red_size))
        return 0;
    if (!taaj_put_u8(out, room, &at, red_shift))
        return 0;
    if (!taaj_put_u8(out, room, &at, green_size))
        return 0;
    if (!taaj_put_u8(out, room, &at, green_shift))
        return 0;
    if (!taaj_put_u8(out, room, &at, blue_size))
        return 0;
    if (!taaj_put_u8(out, room, &at, blue_shift))
        return 0;
    return at;
}

/* Terminal bytes to show, passed on in order to the terminal. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_text_encode(unsigned char *out, size_t room, const void *bytes, size_t bytes_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 2))
        return 0;
    if (!taaj_put_bytes(out, room, &at, bytes, bytes_length))
        return 0;
    return at;
}

/* A test: the display does nothing for this many ticks (at most STALL_MAX). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_stall_encode(unsigned char *out, size_t room, uint64_t ticks)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 3))
        return 0;
    if (!taaj_put_u64(out, room, &at, ticks))
        return 0;
    return at;
}

/* From a pointing device's driver: absolute 0 (moved by x, y) or 1 (at x, y, each 0 to 0x7FFF); x and y are i32, here u32 of the same bits; buttons a bit each (1 left, 2 right, 4 middle); wheel an i8, here u8 of the same bits. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_pointer_encode(unsigned char *out, size_t room, uint8_t absolute, uint32_t x, uint32_t y, uint8_t buttons, uint8_t wheel)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 4))
        return 0;
    if (!taaj_put_u8(out, room, &at, absolute))
        return 0;
    if (!taaj_put_u32(out, room, &at, x))
        return 0;
    if (!taaj_put_u32(out, room, &at, y))
        return 0;
    if (!taaj_put_u8(out, room, &at, buttons))
        return 0;
    if (!taaj_put_u8(out, room, &at, wheel))
        return 0;
    return at;
}

/* The desktop benchmark: one composition and a drag, timed. Nothing follows - but `display bench compose` sends one byte more, 1 (BENCH_COMPOSE): the composition benchmark instead (k229-measure-1), each frame timed at this screen's size; the IDL has no optional field, so it is not listed. Or (k229-blend-2) 2 (BENCH_TEXTURES_OFF) or 3 (BENCH_TEXTURES_ON): windows' memory no longer kept as the GPU's textures, or every window's kept so (by default only translucent windows are) - `display bench textures off|on`. Or (gui-fast-1) 4 (gui::protocol::BENCH_FRAMES): the frames the display draws watched, each timed, and each new window to its first frame; sent again, what was seen said - `display bench frames`. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_bench_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 5))
        return 0;
    return at;
}

/* Time the next `count` keys to the screen (at most KEYS_MAX). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_keys_encode(unsigned char *out, size_t room, uint32_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 6))
        return 0;
    if (!taaj_put_u32(out, room, &at, count))
        return 0;
    return at;
}

/* From a keyboard's driver: a key code (Linux's numbering), and 1 down or 0 up - or code 0 and 2 (KEYS_UP, K285): the driver has just started, every key it said was down is up. 4 bytes, or 5 (small-display-1): then a last byte, the driver's number (abi::display::KEY_FROM_PS2 1, KEY_FROM_VIRTIO 2, KEY_FROM_USB 3, KEY_FROM_BLUETOOTH 4; below KEY_SOURCES), so that a driver's start lets go of its own keys only. The drivers send the 5-byte form; the display takes both, reading KEY's bytes itself (`key_of`). The layout below is the 4-byte form: the IDL has no optional last field, and `Key::decode` refuses the 5th byte - growing the layout would change display's released version 1, for no reader (nothing decodes KEY through it). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_key_encode(unsigned char *out, size_t room, uint16_t code, uint8_t down)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 7))
        return 0;
    if (!taaj_put_u16(out, room, &at, code))
        return 0;
    if (!taaj_put_u8(out, room, &at, down))
        return 0;
    return at;
}

/* The keyboard layout's name, ASCII, 1 to LAYOUT_NAME_MAX bytes ("us", "dvorak"). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_layout_encode(unsigned char *out, size_t room, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 8))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* A test: passed on to the terminal, which crashes on it. Nothing follows. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_crash_terminal_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 9))
        return 0;
    return at;
}

/* To the terminal: its size, answered SizeAnswer on the handle. Handles: answer. Its length, or 0 if it does not fit. */
static inline size_t display_size_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 10))
        return 0;
    return at;
}

/* A test: the display reads no messages for this many ticks (at most STALL_MAX), but answers init's pings. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_deaf_encode(unsigned char *out, size_t room, uint64_t ticks)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 11))
        return 0;
    if (!taaj_put_u64(out, room, &at, ticks))
        return 0;
    return at;
}

/* To the terminal: the mode flags, 1 CANONICAL, 2 ECHO, 4 SIGNALS. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_mode_encode(unsigned char *out, size_t room, uint8_t flags)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 12))
        return 0;
    if (!taaj_put_u8(out, room, &at, flags))
        return 0;
    return at;
}

/* To the terminal: the reader waits for the next line, or key in a raw mode. Nothing follows. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_read_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 13))
        return 0;
    return at;
}

/* A test: passed on to the window manager, which crashes on it. Nothing follows. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_crash_wm_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 14))
        return 0;
    return at;
}

/* The pointer's acceleration, 0 (off) to ACCEL_MAX. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_accel_encode(unsigned char *out, size_t room, uint8_t level)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 15))
        return 0;
    if (!taaj_put_u8(out, room, &at, level))
        return 0;
    return at;
}

/* High contrast: 1 on, 0 off. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_contrast_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 16))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* The magnifier, 1 (none) to 3. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_zoom_encode(unsigned char *out, size_t room, uint8_t zoom)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 17))
        return 0;
    if (!taaj_put_u8(out, room, &at, zoom))
        return 0;
    return at;
}

/* The screen reader (K127): 1 on, 0 off. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_reader_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 18))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* The screen off after this many minutes without a key or the pointer (K244): 0 never, at most 240. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_blank_encode(unsigned char *out, size_t room, uint8_t minutes)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 20))
        return 0;
    if (!taaj_put_u8(out, room, &at, minutes))
        return 0;
    return at;
}

/* The theme (K231): 0 dark, 1 light. High contrast, when on, wins over both. (19 is desktop-3's display crash test, 20 power-1's Blank.) Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_theme_encode(unsigned char *out, size_t room, uint8_t look)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 21))
        return 0;
    if (!taaj_put_u8(out, room, &at, look))
        return 0;
    return at;
}

/* To the terminal, from one of its shells (K271): a new tab's or pane's shell - the channel its screen comes on and the one its keys go to. Asked for by the terminal on the shell's keys (abi::stream::PANE). (19 is CRASH, 20 BLANK, 21 THEME.) Handles: screen, keys. Its length, or 0 if it does not fit. */
static inline size_t display_pane_encode(unsigned char *out, size_t room)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 22))
        return 0;
    return at;
}

/* The monitors (K232): the desktop on 1 to 4 of a virtio GPU's outputs, side by side. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_monitors_encode(unsigned char *out, size_t room, uint8_t count)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 23))
        return 0;
    if (!taaj_put_u8(out, room, &at, count))
        return 0;
    return at;
}

/* Reduce motion (K231): 1 the windows' animations off, 0 on again. High contrast turns them off too. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_reduce_motion_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 24))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* To the terminal, from its shell (term-18): the shell's directory, told at a prompt when it changed - absolute, at most 240 bytes, UTF-8 with no control character (abi::stream::directory_of); empty when the shell's cannot be told, and the terminal forgets the one it had. The terminal keeps each pane's for the next start. (24 is desktop-18's ReduceMotion.) Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_directory_encode(unsigned char *out, size_t room, const void *path, size_t path_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 25))
        return 0;
    if (!taaj_put_bytes(out, room, &at, path, path_length))
        return 0;
    return at;
}

/* From a touchscreen's driver (K232): every finger on the screen now, five bytes each - its number (the same while it is down), x and y as u16 on 0 to 0x7FFF - at most TOUCH_MAX (10); none, the touch has ended. What the fingers mean is the display's (gui::gesture). Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_touch_encode(unsigned char *out, size_t room, const void *contacts, size_t contacts_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 26))
        return 0;
    if (!taaj_put_bytes(out, room, &at, contacts, contacts_length))
        return 0;
    return at;
}

/* From the file chooser, on a choice's own channel only (K279) - the channel the display made for one window's Choose, never "display": the user's answer, `status` as the window protocol's Chosen, the plain name picked, and when picked the one file, passed on to the window that asked. On that channel the chooser also opens its window (window protocol OPEN), which the display then keeps for the user's own keys and clicks. Handles: file. Its length, or 0 if it does not fit. */
static inline size_t display_chosen_encode(unsigned char *out, size_t room, uint8_t status, const void *name, size_t name_length)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 27))
        return 0;
    if (!taaj_put_u8(out, room, &at, status))
        return 0;
    if (!taaj_put_text(out, room, &at, name, name_length))
        return 0;
    return at;
}

/* A monitor's scale (K232, desktop-k232-1): `output` 0 to 3 (the GPU's scanout order; 0 the one monitor of any other screen), `scale` 1 to 3 chosen by hand or 0 automatic (the one its size calls for). The desktop is laid out again; each window that draws at its monitor's scale is told the new one. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_scale_encode(unsigned char *out, size_t room, uint8_t output, uint8_t scale)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 32))
        return 0;
    if (!taaj_put_u8(out, room, &at, output))
        return 0;
    if (!taaj_put_u8(out, room, &at, scale))
        return 0;
    return at;
}

/* The accent colour (look-1): red, green and blue - the focused window's title bar and edge, the start button, every window's focus ring and selection (each program told, window event Accent). Any colour; high contrast, when on, wins. Kept by settingsd as desktop.accent. (35 is login-screen-1's Forget; provisional.) Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_accent_encode(unsigned char *out, size_t room, uint8_t red, uint8_t green, uint8_t blue)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 36))
        return 0;
    if (!taaj_put_u8(out, room, &at, red))
        return 0;
    if (!taaj_put_u8(out, room, &at, green))
        return 0;
    if (!taaj_put_u8(out, room, &at, blue))
        return 0;
    return at;
}

/* The corners and the shadows (look-1's theme packs): the radius 0 to 8, the shadows' strength 0 to 3 (2 as before). Kept by settingsd as desktop.shape. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_shape_encode(unsigned char *out, size_t room, uint8_t corners, uint8_t shadow)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 37))
        return 0;
    if (!taaj_put_u8(out, room, &at, corners))
        return 0;
    if (!taaj_put_u8(out, room, &at, shadow))
        return 0;
    return at;
}

/* Transparency (look-1): 1 on, 0 off - the panel and the start menu frosted glass, windows' own opacity shown; off, all solid. High contrast turns it off whatever it says. Kept by settingsd as desktop.transparency. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_transparency_encode(unsigned char *out, size_t room, uint8_t on)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 38))
        return 0;
    if (!taaj_put_u8(out, room, &at, on))
        return 0;
    return at;
}

/* The cursor's and the icons' themes (look-2): the cursor's theme (0 thetaaj, 1 dark), its size 1 to 4, the icons' theme (0 thetaaj, 1 mono); 255 in any leaves that part as it is. High contrast draws its own cursor and mono icons whatever they say; the lock keeps the thetaaj cursor at the size chosen. Kept by settingsd as desktop.themes. (Provisional: the next free on 2027-01-01.) Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_themes_encode(unsigned char *out, size_t room, uint8_t cursor, uint8_t size, uint8_t icons)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, 39))
        return 0;
    if (!taaj_put_u8(out, room, &at, cursor))
        return 0;
    if (!taaj_put_u8(out, room, &at, size))
        return 0;
    if (!taaj_put_u8(out, room, &at, icons))
        return 0;
    return at;
}

/* The terminal's answer to Size: `kind` is SIZE (10) again, then its columns and rows. Handles: none. Its length, or 0 if it does not fit. */
static inline size_t display_size_answer_encode(unsigned char *out, size_t room, uint8_t kind, uint16_t columns, uint16_t rows)
{
    size_t at = 0;
    if (!taaj_put_u8(out, room, &at, kind))
        return 0;
    if (!taaj_put_u16(out, room, &at, columns))
        return 0;
    if (!taaj_put_u16(out, room, &at, rows))
        return 0;
    return at;
}

#endif
