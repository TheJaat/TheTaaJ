/* vplay-test.c - the host's checks of vplay.h (K236, k236-video-1):
 * `make vplay-test` compiles this with the host's cc and runs it. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "vplay.h"

static int failures;

#define CHECK(condition)                                                     \
    do {                                                                     \
        if (!(condition)) {                                                  \
            printf("vplay-test: %s:%d: %s\n", __FILE__, __LINE__, #condition); \
            failures++;                                                      \
        }                                                                    \
    } while (0)

static void fit(void)
{
    uint32_t w, h;
    vplay_fit(640, 360, VPLAY_FIT_WIDTH, VPLAY_FIT_HEIGHT, &w, &h);
    CHECK(w == 640 && h == 360); /* fits: its own size */
    vplay_fit(800, 560, 800, 560, &w, &h);
    CHECK(w == 800 && h == 560); /* exactly */
    vplay_fit(1920, 1080, 800, 560, &w, &h);
    CHECK(w == 800 && h == 450); /* wide: the width decides */
    vplay_fit(1080, 1920, 800, 560, &w, &h);
    CHECK(w == 315 && h == 560); /* tall: the height decides */
    vplay_fit(801, 100, 800, 560, &w, &h);
    CHECK(w == 800 && h == 99);
    vplay_fit(100, 561, 800, 560, &w, &h);
    CHECK(w == 99 && h == 560);
    vplay_fit(8000, 1, 800, 560, &w, &h);
    CHECK(w == 800 && h == 1); /* never a side of 0 */
    vplay_fit(1, 8000, 800, 560, &w, &h);
    CHECK(w == 1 && h == 560);
    vplay_fit(10000000, 6000000, 800, 560, &w, &h);
    CHECK(w == 800 && h == 480); /* 6000000 * 800 needs 64 bits */
    vplay_fit(0, 100, 800, 560, &w, &h);
    CHECK(w == 0 && h == 0);
    vplay_fit(4294967295u, 4294967295u, 800, 560, &w, &h);
    CHECK(w == 560 && h == 560); /* no overflow */
}

static void rgb(void)
{
    uint8_t r, g, b;
    vplay_rgb(16, 128, 128, &r, &g, &b);
    CHECK(r == 0 && g == 0 && b == 0); /* black */
    vplay_rgb(235, 128, 128, &r, &g, &b);
    CHECK(r == 255 && g == 255 && b == 255); /* white */
    vplay_rgb(126, 128, 128, &r, &g, &b);
    CHECK(r == 128 && g == 128 && b == 128); /* grey */
    /* BT.601's red, green and blue (limited range) come back. */
    vplay_rgb(81, 90, 240, &r, &g, &b);
    CHECK(r >= 254 && g <= 1 && b <= 1);
    vplay_rgb(145, 54, 34, &r, &g, &b);
    CHECK(r <= 1 && g >= 254 && b <= 1);
    vplay_rgb(41, 240, 110, &r, &g, &b);
    CHECK(r <= 1 && g <= 1 && b >= 254);
    /* Out of range values are clamped, not wrapped. */
    vplay_rgb(255, 255, 255, &r, &g, &b);
    CHECK(r == 255 && b == 255);
    vplay_rgb(0, 0, 0, &r, &g, &b);
    CHECK(r == 0 && b == 0 && g == 136);
}

static void pixel(void)
{
    struct vplay_format xrgb = { 8, 16, 8, 8, 8, 0 };
    CHECK(vplay_pixel(&xrgb, 0x12, 0x34, 0x56) == 0x123456);
    struct vplay_format rgb565 = { 5, 11, 6, 5, 5, 0 };
    CHECK(vplay_pixel(&rgb565, 0xff, 0x00, 0x00) == 0xf800);
    CHECK(vplay_pixel(&rgb565, 0x00, 0xff, 0x00) == 0x07e0);
    CHECK(vplay_pixel(&rgb565, 0x00, 0x00, 0xff) == 0x001f);
}

/* A 4x2 picture: left half Y 16 (black), right half Y 235 (white);
 * chroma neutral except the right column of chroma, red-ish. */
static void draw(void)
{
    uint8_t y[2 * 8], cb[1 * 4], cr[1 * 4];
    memset(y, 0, sizeof y);
    for (int row = 0; row < 2; row++)
        for (int x = 0; x < 4; x++)
            y[row * 8 + x] = x < 2 ? 16 : 235;
    cb[0] = 128, cb[1] = 128;
    cr[0] = 128, cr[1] = 128;
    struct vplay_format xrgb = { 8, 16, 8, 8, 8, 0 };
    uint32_t out[4 * 5];
    for (int i = 0; i < 20; i++)
        out[i] = 0xdeadbeef;
    /* Same size, a stride of 5: the fifth pixel of each row untouched. */
    vplay_draw420(y, 8, cb, 4, cr, 4, 4, 2, out, 5, 4, 2, &xrgb);
    CHECK(out[0] == 0x000000 && out[1] == 0x000000 && out[2] == 0xffffff && out[3] == 0xffffff);
    CHECK(out[4] == 0xdeadbeef);
    CHECK(out[5] == 0x000000 && out[8] == 0xffffff && out[9] == 0xdeadbeef);
    CHECK(out[10] == 0xdeadbeef); /* only out_height rows */
    /* Made smaller, 2x1: the nearest pixels, black then white. */
    for (int i = 0; i < 20; i++)
        out[i] = 0xdeadbeef;
    vplay_draw420(y, 8, cb, 4, cr, 4, 4, 2, out, 2, 2, 1, &xrgb);
    CHECK(out[0] == 0x000000 && out[1] == 0xffffff && out[2] == 0xdeadbeef);
    /* Made larger, 8x2: each pixel twice. */
    uint32_t big[8 * 2];
    vplay_draw420(y, 8, cb, 4, cr, 4, 4, 2, big, 8, 8, 2, &xrgb);
    CHECK(big[0] == 0 && big[3] == 0 && big[4] == 0xffffff && big[7] == 0xffffff && big[15] == 0xffffff);
    /* The chroma of the right half: Cr 240 takes green out of its white. */
    cr[1] = 240;
    vplay_draw420(y, 8, cb, 4, cr, 4, 4, 2, out, 4, 4, 1, &xrgb);
    CHECK(out[0] == 0x000000 && (out[3] >> 16) == 0xff && ((out[3] >> 8) & 0xff) < 0xb0 && (out[2] >> 8 & 0xff) < 0xb0);
    /* A picture of no size draws nothing. */
    out[0] = 0xdeadbeef;
    vplay_draw420(y, 8, cb, 4, cr, 4, 0, 2, out, 4, 4, 1, &xrgb);
    CHECK(out[0] == 0xdeadbeef);
}

static void when(void)
{
    CHECK(vplay_when(100, 140, 40, 0) == VPLAY_WAIT); /* early */
    CHECK(vplay_when(140, 140, 40, 0) == VPLAY_SHOW); /* on time */
    CHECK(vplay_when(179, 140, 40, 0) == VPLAY_SHOW); /* late, less than a frame */
    CHECK(vplay_when(180, 140, 40, 0) == VPLAY_PASS); /* a whole frame late */
    CHECK(vplay_when(500, 140, 40, 1) == VPLAY_SHOW); /* the first, however late */
    CHECK(vplay_when(100, 140, 40, 1) == VPLAY_WAIT);
}

int main(void)
{
    fit();
    rgb();
    pixel();
    draw();
    when();
    if (failures) {
        printf("vplay-test: %d failed\n", failures);
        return 1;
    }
    printf("vplay-test: all passed\n");
    return 0;
}
