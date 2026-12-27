/* vplay-test.c - the host's checks of vplay.h (K236, k236-video-1, -2
 * and -3): `make vplay-test` compiles this with the host's cc and runs
 * it. */
#include <math.h>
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

static void full_range(void)
{
    uint8_t r, g, b;
    vplay_rgb_full(0, 128, 128, &r, &g, &b);
    CHECK(r == 0 && g == 0 && b == 0);
    vplay_rgb_full(255, 128, 128, &r, &g, &b);
    CHECK(r == 255 && g == 255 && b == 255);
    vplay_rgb_full(128, 128, 128, &r, &g, &b);
    CHECK(r == 128 && g == 128 && b == 128); /* no 16-235 stretch */
    /* JPEG's red (76, 85, 255), green (150, 44, 21), blue (29, 255, 107). */
    vplay_rgb_full(76, 85, 255, &r, &g, &b);
    CHECK(r >= 254 && g <= 1 && b <= 1);
    vplay_rgb_full(150, 44, 21, &r, &g, &b);
    CHECK(r <= 1 && g >= 254 && b <= 1);
    vplay_rgb_full(29, 255, 107, &r, &g, &b);
    CHECK(r <= 1 && g <= 2 && b >= 254);
    /* Unclamped: 128 + 1.402 * 64, 128 - 0.714136 * 64; and with Cb. */
    vplay_rgb_full(128, 128, 192, &r, &g, &b);
    CHECK(r == 218 && g == 82 && b == 128);
    vplay_rgb_full(128, 64, 128, &r, &g, &b);
    CHECK(r == 128 && g == 150 && b == 15);
}

/* 4:4:4 and 4:2:2 pictures, drawn at an offset. */
static void draw_any(void)
{
    struct vplay_format xrgb = { 8, 16, 8, 8, 8, 0 };
    /* 2x2, full range: Y 0 255 / 255 0, chroma neutral but one red pixel. */
    uint8_t y[4] = { 0, 255, 255, 0 }, cb[4] = { 128, 128, 128, 128 }, cr[4] = { 128, 128, 128, 255 };
    struct vplay_picture p = { { y, cb, cr }, { 2, 2, 2 }, 2, 2, 0, 0, 1 };
    uint32_t out[4 * 4];
    for (int i = 0; i < 16; i++)
        out[i] = 0xdeadbeef;
    vplay_draw(&p, out, 4, 1, 1, 2, 2, &xrgb);
    CHECK(out[0] == 0xdeadbeef && out[4] == 0xdeadbeef && out[3] == 0xdeadbeef); /* outside: untouched */
    CHECK(out[5] == 0x000000 && out[6] == 0xffffff && out[9] == 0xffffff);
    CHECK((out[10] >> 16) >= 0xb0 && (out[10] & 0xff) == 0); /* 4:4:4: its own chroma */
    CHECK(out[11] == 0xdeadbeef && out[15] == 0xdeadbeef);
    /* 4:2:2: one chroma sample for two pixels across, one a row. */
    uint8_t y2[4] = { 128, 128, 128, 128 }, cb2[2] = { 128, 128 }, cr2[2] = { 128, 255 };
    struct vplay_picture q = { { y2, cb2, cr2 }, { 2, 1, 1 }, 2, 2, 1, 0, 1 };
    vplay_draw(&q, out, 4, 0, 0, 2, 2, &xrgb);
    CHECK(out[0] == 0x808080 && out[1] == 0x808080); /* row 0: neutral */
    CHECK((out[4] >> 16) == 0xff && (out[5] >> 16) == 0xff); /* row 1: red-ish, both */
    /* 4:2:0, 2x4: chroma row 0 neutral for picture rows 0 and 1, row 1
     * coloured (Cb and Cr both) for rows 2 and 3. */
    uint8_t y3[8] = { 128, 128, 128, 128, 128, 128, 128, 128 }, cb3[2] = { 128, 200 }, cr3[2] = { 128, 255 };
    struct vplay_picture t = { { y3, cb3, cr3 }, { 2, 1, 1 }, 2, 4, 1, 1, 1 };
    vplay_draw(&t, out, 4, 0, 0, 1, 4, &xrgb);
    CHECK(out[0] == 0x808080 && out[4] == 0x808080 && (out[8] >> 16) == 0xff && (out[12] >> 16) == 0xff);
}

static void place(void)
{
    uint32_t x, y, w, h;
    vplay_place(640, 360, 640, 360, &x, &y, &w, &h);
    CHECK(x == 0 && y == 0 && w == 640 && h == 360);
    vplay_place(640, 360, 1280, 1000, &x, &y, &w, &h);
    CHECK(w == 1280 && h == 720 && x == 0 && y == 140); /* larger, bars above and below */
    vplay_place(640, 360, 400, 400, &x, &y, &w, &h);
    CHECK(w == 400 && h == 225 && x == 0 && y == 87);
    vplay_place(360, 640, 1000, 400, &x, &y, &w, &h);
    CHECK(h == 400 && w == 225 && y == 0 && x == 387); /* tall: bars at the sides */
    vplay_place(1000, 1, 10, 10, &x, &y, &w, &h);
    CHECK(w == 10 && h == 1 && y == 4);
    vplay_place(0, 360, 640, 360, &x, &y, &w, &h);
    CHECK(w == 0 && h == 0);
    vplay_place(640, 360, 0, 360, &x, &y, &w, &h);
    CHECK(w == 0 && h == 0);
}

static void decide(void)
{
    double none = -1e300;
    CHECK(vplay_decide(-1, 0, 40, 1, none) == VPLAY_SHOW);   /* the first, no sound heard yet */
    CHECK(vplay_decide(-1, 40, 40, 0, none) == VPLAY_WAIT);  /* the others wait for the clock */
    CHECK(vplay_decide(30, 40, 40, 0, none) == VPLAY_WAIT);
    CHECK(vplay_decide(40, 40, 40, 0, none) == VPLAY_SHOW);
    CHECK(vplay_decide(79, 40, 40, 0, none) == VPLAY_SHOW);
    CHECK(vplay_decide(80, 40, 40, 0, none) == VPLAY_PASS);  /* a frame-time late */
    CHECK(vplay_decide(5000, 40, 40, 1, none) == VPLAY_SHOW);
    /* An exact seek to 1000: frames ending at or before it skipped. */
    CHECK(vplay_decide(-1, 960, 40, 1, 1000) == VPLAY_SKIP);
    CHECK(vplay_decide(-1, 961, 40, 1, 1000) == VPLAY_SHOW); /* it covers 1000 */
    CHECK(vplay_decide(-1, 1000, 40, 1, 1000) == VPLAY_SHOW);
}

static void drift(void)
{
    struct vplay_drift d = { 0, 0, 0 };
    vplay_drift_add(&d, 3);
    vplay_drift_add(&d, -7);
    vplay_drift_add(&d, 2);
    CHECK(d.count == 3 && d.sum == 12 && d.most == 7);
}

static void seek(void)
{
    CHECK(vplay_seek_target(15000, 10000, 60000) == 25000);
    CHECK(vplay_seek_target(15000, -10000, 60000) == 5000);
    CHECK(vplay_seek_target(4000, -10000, 60000) == 0);       /* not before the start */
    CHECK(vplay_seek_target(55000, 10000, 60000) == -1);      /* past the end: stays */
    CHECK(vplay_seek_target(50000, 10000, 60000) == -1);      /* the end itself */
    CHECK(vplay_seek_target(49999, 10000, 60000) == 59999);
    CHECK(vplay_seek_target(55000, 10000, 0) == 65000);       /* no duration known */
}

static void samples(void)
{
    CHECK(vplay_s16_of_float(0) == 0);
    CHECK(vplay_s16_of_float(1.0) == 32767);
    CHECK(vplay_s16_of_float(-1.0) == -32768);
    CHECK(vplay_s16_of_float(2.0) == 32767 && vplay_s16_of_float(-3.0) == -32768); /* clamped */
    CHECK(vplay_s16_of_float(0.5) == 16384);
    CHECK(vplay_s16_of_float(-0.5) == -16384);
    CHECK(vplay_s16_of_float(1.0 / 32768 * 0.6) == 1 && vplay_s16_of_float(-1.0 / 32768 * 0.6) == -1); /* rounded */
    CHECK(vplay_s16_of_float(1.0 / 32768 * 0.4) == 0);
    double nan = 0.0 / 0.0;
    CHECK(vplay_s16_of_float(nan) == 0);
    uint8_t u8[2] = { 0, 255 };
    CHECK(vplay_s16_of(VPLAY_U8, u8) == -32768 && vplay_s16_of(VPLAY_U8, u8 + 1) == 32512);
    int32_t s32 = 0x12345678;
    CHECK(vplay_s16_of(VPLAY_S32, (const uint8_t *)&s32) == 0x1234);
    double d = -0.25;
    CHECK(vplay_s16_of(VPLAY_DBL, (const uint8_t *)&d) == -8192);
    CHECK(vplay_sample_size(VPLAY_U8) == 1 && vplay_sample_size(VPLAY_S16) == 2 && vplay_sample_size(VPLAY_S32) == 4
          && vplay_sample_size(VPLAY_FLT) == 4 && vplay_sample_size(VPLAY_DBL) == 8);
    CHECK(vplay_out_channels(1) == 1 && vplay_out_channels(2) == 2 && vplay_out_channels(6) == 6);
    CHECK(vplay_out_channels(8) == 8 && vplay_out_channels(10) == 2 && vplay_out_channels(0) == 0);
    /* The decoded format taken before anything was taken (K238), never after; never one not played. */
    CHECK(vplay_sound_adopts(0, 44100, 2) && vplay_sound_adopts(0, 1, 1) && vplay_sound_adopts(0, 192000, 8));
    CHECK(!vplay_sound_adopts(1, 44100, 2) && !vplay_sound_adopts(0, 0, 2) && !vplay_sound_adopts(0, 192001, 2));
    CHECK(!vplay_sound_adopts(0, 44100, 0) && !vplay_sound_adopts(0, -1, 2) && !vplay_sound_adopts(0, 44100, -2));

    /* Planar float, 2 channels, 3 frames: interleaved. */
    float left[3] = { 0.5f, -0.5f, 0 }, right[3] = { 1, -1, 0.25f };
    const uint8_t *planes[2] = { (const uint8_t *)left, (const uint8_t *)right };
    int16_t out[8];
    for (int i = 0; i < 8; i++)
        out[i] = 0x5555;
    vplay_interleave(VPLAY_FLT, 1, planes, 2, 2, 3, out);
    CHECK(out[0] == 16384 && out[1] == 32767 && out[2] == -16384 && out[3] == -32768 && out[4] == 0 && out[5] == 8192);
    CHECK(out[6] == 0x5555);
    /* Interleaved s16, 3 channels, the first two kept. */
    int16_t in[6] = { 1, 2, 3, 4, 5, 6 };
    const uint8_t *one[1] = { (const uint8_t *)in };
    vplay_interleave(VPLAY_S16, 0, one, 3, 2, 2, out);
    CHECK(out[0] == 1 && out[1] == 2 && out[2] == 4 && out[3] == 5);
    /* Planar s16, the first two of three planes. */
    int16_t a[2] = { 10, 11 }, b[2] = { 20, 21 }, c[2] = { 30, 31 };
    const uint8_t *three[3] = { (const uint8_t *)a, (const uint8_t *)b, (const uint8_t *)c };
    vplay_interleave(VPLAY_S16, 1, three, 3, 2, 2, out);
    CHECK(out[0] == 10 && out[1] == 20 && out[2] == 11 && out[3] == 21);
}

/* The sound's clock against a model of the audio service: 48000 Hz, a
 * queue of 400 ms (19200 frames), pieces of 20 ms (960 frames). */
static void aclock(void)
{
    struct vplay_aclock c;
    vplay_aclock_start(&c, 48000, 500, -1);
    CHECK(vplay_aclock_ms(&c, 0) < 0); /* nothing sent: not started */
    /* The first pieces go at once (the queue is short): the clock runs
     * on the monotonic one from the first send. */
    double t = 1000;
    CHECK(vplay_aclock_sent(&c, 960, t, t + 0.2) == 0);
    CHECK(vplay_aclock_ms(&c, t) == 500);
    CHECK(vplay_aclock_ms(&c, t + 10) == 510);
    /* ... but never past what was sent: an underrun holds it. */
    CHECK(vplay_aclock_ms(&c, t + 100) == 520);
    /* A wait too early (a busy machine) measures nothing. */
    CHECK(vplay_aclock_sent(&c, 960, t + 1, t + 5) == 0 && c.depth < 0);
    /* Filled to 400 ms ahead: 20 pieces more sent at once, at t + 6. */
    for (int i = 0; i < 20; i++)
        vplay_aclock_sent(&c, 960, t + 6, t + 6.1);
    CHECK(c.depth < 0 && c.sent == 22 * 960);
    /* The next waits 20 ms: the queue was full. Sent 23 pieces (460
     * ms) by t + 26: 434 ms ahead of the monotonic clock. */
    CHECK(vplay_aclock_sent(&c, 960, t + 6.1, t + 26) == 1);
    CHECK(c.depth > 20831 && c.depth < 20833); /* 460 - 26 ms = 434 ms */
    CHECK(vplay_aclock_ms(&c, t + 26) > 525.9 && vplay_aclock_ms(&c, t + 26) < 526.1);
    /* The vplay adds the card's lead: 10 ms. */
    c.depth += 480;
    /* A later fix that disagrees by 9 ms moves the clock 1 ms only. */
    double before = vplay_aclock_ms(&c, t + 46);
    vplay_aclock_sent(&c, 960, t + 40, t + 46); /* fix: sent - depth */
    double fixed = vplay_aclock_ms(&c, t + 46);
    double fix = 500 + (c.sent - c.depth) * 1e3 / 48000;
    CHECK(fixed < before && before - fixed <= 1.0001); /* the fix says earlier: slewed 1 ms */
    CHECK(fix < fixed);
    /* Steady: each fix agrees, the clock follows sent - depth. */
    for (int i = 0; i < 50; i++)
        vplay_aclock_sent(&c, 960, t + 46 + 20 * i, t + 66 + 20 * i);
    double steady = vplay_aclock_ms(&c, t + 66 + 20 * 49);
    double want = 500 + (c.sent - c.depth) * 1e3 / 48000;
    CHECK(steady - want < 0.5 && want - steady < 0.5);
    CHECK(c.fixes > 50);
    /* The sound all sent: the clock runs on past it. */
    double last = vplay_aclock_ms(&c, t + 66 + 20 * 49);
    CHECK(vplay_aclock_ms(&c, t + 10000) == 500 + c.sent * 1e3 / 48000); /* held at what was sent */
    c.ended = 1;
    CHECK(vplay_aclock_ms(&c, t + 10000) > 500 + c.sent * 1e3 / 48000);
    CHECK(last > 500);
    /* Started again (a seek) with the depth kept: no wait needed to know it. */
    double depth = c.depth;
    vplay_aclock_start(&c, 48000, 7000, depth);
    CHECK(c.depth == depth && c.sent == 0 && vplay_aclock_ms(&c, t) < 0);
    vplay_aclock_sent(&c, 960, t, t + 0.1);
    CHECK(vplay_aclock_ms(&c, t) == 7000);
}

/* The audio service as the mixer behaves (k236-video-2's journal): a
 * send is taken at once while the stream's queue holds less than its
 * most, else held until the card has taken some; the card takes the
 * queue at the sound's rate. Time goes in steps of `step` ms. */
struct service {
    double rate, most, queue, heard, now;
};

static void service_run(struct service *v, double ms, double step)
{
    for (double t = 0; t < ms; t += step) {
        double take = v->rate * step / 1e3;
        if (take > v->queue)
            take = v->queue;
        v->queue -= take;
        v->heard += take;
        v->now += step;
    }
}

/* One piece sent through the service, timed as vplay's thread times it. */
static void service_send(struct service *v, struct vplay_aclock *c, double frames)
{
    double before = v->now;
    while (v->queue >= v->most)
        service_run(v, 0.05, 0.05);
    service_run(v, 0.01, 0.01); /* the answer's way back */
    v->queue += frames;
    vplay_aclock_sent(c, frames, before, v->now);
}

/* Pausing with the sound kept (k236-video-3): the clock says what was
 * heard; what was taken and not heard is sent again first, from the
 * frame the ear left off at, and the clock starts again there - against
 * the service above, whose STOP drops the queue. */
static void pause_kept(void)
{
    CHECK(vplay_replay(1000, 400, 2000) == 600);
    CHECK(vplay_replay(1000, 399.6, 2000) == 600); /* rounded to the nearest frame */
    CHECK(vplay_replay(1000, 400.6, 2000) == 599);
    CHECK(vplay_replay(1000, 400.4, 2000) == 600); /* 599.6: up, not cut */
    CHECK(vplay_replay(1000, 1200, 2000) == 0);    /* heard past it (the sound ended): nothing */
    CHECK(vplay_replay(1000, -5, 2000) == 1000);   /* never more than was taken */
    CHECK(vplay_replay(1000, 400, 599) == -1);     /* the history too short: seek instead */
    CHECK(vplay_replay(1000, 400, 600) == 600);
    double nan = 0.0 / 0.0;
    CHECK(vplay_replay(1000, nan, 2000) == 0);

    for (int trial = 0; trial < 4; trial++) {
        struct service v = { 48000, 19200, 0, 0, 1000 };
        struct vplay_aclock c;
        vplay_aclock_start(&c, 48000, 2000, -1); /* playing from film time 2 s */
        double play_ms = 700 + 900 * trial;      /* 0.7 to 3.4 s, then the pause */
        double taken = 0;
        while (v.now < 1000 + play_ms) {
            service_send(&v, &c, 960);
            taken += 960;
        }
        /* A piece taken and on its way when the pause comes: in the
         * history, not yet counted by the clock. */
        double inflight = trial % 2 ? 960 : 0;
        taken += inflight;
        double heard = vplay_aclock_heard(&c, v.now);
        long back = vplay_replay(taken, heard, 48000);
        CHECK(back > 0);
        /* The frame sent first again is the one the card was at, within a
         * millisecond (48 frames). */
        double first = taken - (double)back;
        CHECK(first > v.heard - 48 && first < v.heard + 48);
        double at = vplay_pause_position(&c, taken, back);
        double truth = 2000 + v.heard * 1e3 / 48000;
        CHECK(at > truth - 1 && at < truth + 1);
        double before = vplay_aclock_ms(&c, v.now);
        CHECK(before > at - 1 && before < at + 1); /* the clock where the pause left it */

        /* Paused a while, then played again: STOP dropped the queue; the
         * clock starts again at the paused time, the depth kept. */
        v.queue = 0;
        service_run(&v, 1500, 0.5);
        double depth = c.depth;
        vplay_aclock_start(&c, 48000, at, depth);
        CHECK(vplay_aclock_ms(&c, v.now) < 0); /* until the first send */
        double heard_at_resume = v.heard;
        service_send(&v, &c, 960);
        double joined = vplay_aclock_ms(&c, v.now);
        CHECK(joined > at - 0.5 && joined < at + 0.5); /* no jump across the pause */
        for (int i = 0; i < 100; i++)
            service_send(&v, &c, 960);
        double film = at + (v.heard - heard_at_resume) * 1e3 / 48000;
        double clock = vplay_aclock_ms(&c, v.now);
        CHECK(clock > film - 2 && clock < film + 2); /* in step with the ear after it */
    }

    /* Paused after all the sound was heard: the clock runs on. */
    struct vplay_aclock c;
    vplay_aclock_start(&c, 48000, 0, 4000);
    vplay_aclock_run_on(&c, 5000, 100);
    CHECK(vplay_aclock_ms(&c, 100) == 5000);
    CHECK(vplay_aclock_ms(&c, 350) == 5250);
    CHECK(vplay_aclock_ms(&c, 99) == 5000); /* never before it */
}

/* The progress bar (k236-video-3). */
static void bar(void)
{
    CHECK(vplay_bar_fill(0, 30000, 300) == 0);
    CHECK(vplay_bar_fill(15000, 30000, 300) == 150);
    CHECK(vplay_bar_fill(29999, 30000, 300) == 299);
    CHECK(vplay_bar_fill(30000, 30000, 300) == 300);  /* the end: all */
    CHECK(vplay_bar_fill(90000, 30000, 300) == 300);  /* never more */
    CHECK(vplay_bar_fill(-5, 30000, 300) == 0);
    CHECK(vplay_bar_fill(-5000, 30000, 300) == 0);   /* before the start (a negative share is no count) */
    CHECK(vplay_bar_fill(1000, 0, 300) == 0);         /* no length known */
    CHECK(vplay_bar_fill(1000, -1, 300) == 0);
    CHECK(vplay_bar_fill(0.0 / 0.0, 30000, 300) == 0);
    CHECK(vplay_bar_seek(150, 300, 30000) == 15000);
    CHECK(vplay_bar_seek(0, 300, 30000) == 0);
    CHECK(vplay_bar_seek(-20, 300, 30000) == 0);
    CHECK(vplay_bar_seek(300, 300, 30000) == 29999);  /* the end, a step short */
    CHECK(vplay_bar_seek(1000, 300, 30000) == 29999);
    CHECK(vplay_bar_seek(299, 300, 30000) == 29900);
    CHECK(vplay_bar_seek(10, 300, 0) == -1);
    CHECK(vplay_bar_seek(10, 0, 30000) == -1);
    char text[16];
    CHECK(vplay_time_text(0, text) == 4 && strcmp(text, "0:00") == 0);
    CHECK(vplay_time_text(65999, text) == 4 && strcmp(text, "1:05") == 0);
    CHECK(vplay_time_text(599000, text) == 4 && strcmp(text, "9:59") == 0);
    CHECK(vplay_time_text(600000, text) == 5 && strcmp(text, "10:00") == 0);
    CHECK(vplay_time_text(3599999, text) == 5 && strcmp(text, "59:59") == 0);
    CHECK(vplay_time_text(3600000, text) == 7 && strcmp(text, "1:00:00") == 0);
    CHECK(vplay_time_text(3600000.0 * 123 + 61000, text) == 9 && strcmp(text, "123:01:01") == 0);
    CHECK(vplay_time_text(-500, text) == 4 && strcmp(text, "0:00") == 0);
    CHECK(vplay_time_text(0.0 / 0.0, text) == 4 && strcmp(text, "0:00") == 0);

    struct vplay_format x8 = { 8, 16, 8, 8, 8, 0 };
    CHECK(vplay_blend(&x8, 0x000000, 255, 255, 255, 255) == 0xffffff);
    CHECK(vplay_blend(&x8, 0x123456, 255, 255, 255, 0) == 0x123456);    /* none: as it was */
    CHECK(vplay_blend(&x8, 0x000000, 255, 255, 255, 128) == 0x808080);  /* half */
    CHECK(vplay_blend(&x8, 0xff0000, 0, 0, 255, 51) == 0xcc0033);       /* a fifth of blue over red */
    CHECK(vplay_blend(&x8, 0x000000, 1, 1, 1, 128) == 0x010101);        /* 0.502 rounds to 1 */
    struct vplay_format r565 = { 5, 11, 6, 5, 5, 0 };
    CHECK(vplay_blend(&r565, 0xffff, 0, 0, 0, 0) == 0xffff);           /* 5 and 6-bit white stays white */
    CHECK(vplay_blend(&r565, 0x0000, 255, 255, 255, 255) == 0xffff);
    CHECK(vplay_blend(&r565, 0xf800, 0, 0, 0, 0) == 0xf800);
    CHECK(vplay_expand(31, 5) == 255 && vplay_expand(0, 5) == 0 && vplay_expand(16, 5) == 132);
    CHECK(vplay_expand(1, 1) == 255 && vplay_expand(5, 3) == 182 && vplay_expand(1023, 10) == 255);
}

static int cue_is(const char *text, const struct vplay_cue *c, double start, double end, const char *words)
{
    return c->start == start && c->end == end && c->length == strlen(words) && memcmp(text + c->at, words, c->length) == 0;
}

/* Subtitles (k236-video-3): SubRip read and timed. */
static void srt(void)
{
    struct vplay_cue cues[8];
    const char *a = "1\n00:00:01,000 --> 00:00:04,500\nHello\nthere\n\n2\n00:00:05,250 --> 00:00:06,000\n<i>Second</i>\n";
    CHECK(vplay_srt_parse(a, strlen(a), cues, 8) == 2);
    CHECK(cue_is(a, &cues[0], 1000, 4500, "Hello\nthere"));
    CHECK(cue_is(a, &cues[1], 5250, 6000, "<i>Second</i>"));
    CHECK(vplay_srt_at(cues, 2, 999) == -1);
    CHECK(vplay_srt_at(cues, 2, 1000) == 0);  /* from its start */
    CHECK(vplay_srt_at(cues, 2, 4499) == 0);
    CHECK(vplay_srt_at(cues, 2, 4500) == -1); /* to its end, not at it */
    CHECK(vplay_srt_at(cues, 2, 5500) == 1);
    CHECK(vplay_srt_at(cues, 2, 9000) == -1);

    /* A BOM, CR LF, '.' before the milliseconds, positions after the
     * time, no index, two blank lines, hours past 99, no blank at the end. */
    const char *b = "\xef\xbb\xbf" "1\r\n00:00:02.5 --> 00:00:03.25 X1:10 X2:20\r\nCR LF\r\n\r\n\r\n"
                    "00:01:00,000 --> 00:01:02,000\r\nno index\r\n\r\n100:00:00,000 --> 100:00:01,000\r\nlast";
    CHECK(vplay_srt_parse(b, strlen(b), cues, 8) == 3);
    CHECK(cue_is(b, &cues[0], 2500, 3250, "CR LF"));
    CHECK(cue_is(b, &cues[1], 60000, 62000, "no index"));
    CHECK(cue_is(b, &cues[2], 360000000, 360001000, "last"));

    /* Broken cues passed over: a bad time, minutes of 60, no arrow, an
     * end before the start, no text; the good one after them kept. */
    const char *c = "1\n00:00:01,000 -> 00:00:02,000\nno arrow\n\n2\n00:60:00,000 --> 00:61:00,000\nbad minutes\n\n"
                    "3\n00:00:09,000 --> 00:00:08,000\nbackwards\n\n4\n00:00:10,000 --> 00:00:11,000\n\n"
                    "5\n00:00:12,000 --> 00:00:13,000\ngood\n";
    CHECK(vplay_srt_parse(c, strlen(c), cues, 8) == 1);
    CHECK(cue_is(c, &cues[0], 12000, 13000, "good"));
    const char *c60 = "00:00:59,000 --> 00:00:60,000\nsixty seconds\n";
    CHECK(vplay_srt_parse(c60, strlen(c60), cues, 8) == 0); /* seconds of 60: not a time */
    /* At most `most`; overlapping cues: the later one shows. */
    const char *d = "00:00:01,000 --> 00:00:05,000\nfirst\n\n00:00:02,000 --> 00:00:03,000\nsecond\n\n"
                    "00:00:04,000 --> 00:00:06,000\nthird\n";
    CHECK(vplay_srt_parse(d, strlen(d), cues, 2) == 2);
    CHECK(vplay_srt_parse(d, strlen(d), cues, 8) == 3);
    CHECK(vplay_srt_at(cues, 3, 2500) == 1);
    CHECK(vplay_srt_at(cues, 3, 3500) == 0);
    CHECK(vplay_srt_at(cues, 3, 4500) == 2);
    CHECK(vplay_srt_parse("", 0, cues, 8) == 0);
    CHECK(vplay_srt_parse("\xef\xbb", 2, cues, 8) == 0);
    const char *e = "00:00:01,000 --> 00:00:0";
    CHECK(vplay_srt_parse(e, strlen(e), cues, 8) == 0);

    char out[64];
    const char *f = "<i>it</i> is {\\an8}<font color=\"red\">red</font> a < b\r\nok";
    size_t n = vplay_srt_clean(f, strlen(f), out);
    CHECK(n == strlen("it is red a < b\nok") && memcmp(out, "it is red a < b\nok", n) == 0);
}

/* The depth measured though the thread was held up after its first
 * sends and the card ran dry (k236-video-3, sound-vorbis.mkv's 202 ms):
 * measured from after the stall, so still the service's queue. */
static void depth_after_stall(void)
{
    for (int stall = 0; stall <= 600; stall += 150) {
        struct service v = { 48000, 19200, 0, 0, 1000 };
        struct vplay_aclock c;
        vplay_aclock_start(&c, 48000, 0, -1);
        service_send(&v, &c, 960);
        service_send(&v, &c, 960);
        service_run(&v, stall, 0.5); /* held up: 40 ms queued, then silence */
        while (c.depth < 0 && v.now < 5000)
            service_send(&v, &c, 960);
        double ms = c.depth * 1e3 / 48000;
        CHECK(ms > 395 && ms < 425); /* the queue's 400 ms and a piece at most */
        double clock = vplay_aclock_ms(&c, v.now);
        double heard = v.heard * 1e3 / 48000;
        CHECK(clock > heard - 2 && clock < heard + 2);
    }
}

/* The card run dry mid-film (the thread held up longer than the queue
 * lasts): the clock knows it from the next send and takes the fix after
 * it whole (k236-video-3, sound-aac.mp4 170 ms off on a busy night). */
static void after_underrun(void)
{
    for (int stall = 300; stall <= 900; stall += 300) {
        struct service v = { 48000, 19200, 0, 0, 1000 };
        struct vplay_aclock c;
        vplay_aclock_start(&c, 48000, 0, -1);
        while (v.now < 2000)
            service_send(&v, &c, 960);
        service_run(&v, stall, 0.5); /* the queue's 400 ms, then silence */
        double silent = v.heard;
        int waited = 0;
        while (!waited) { /* sends until one waits: the queue full again */
            double before = v.now;
            service_send(&v, &c, 960);
            waited = v.now - before >= VPLAY_WAITED_MS;
        }
        double clock = vplay_aclock_ms(&c, v.now), heard = v.heard * 1e3 / 48000;
        CHECK(clock > heard - 2 && clock < heard + 2);
        CHECK(v.heard > silent); /* it did run dry, and plays again */
        for (int i = 0; i < 50; i++)
            service_send(&v, &c, 960);
        clock = vplay_aclock_ms(&c, v.now);
        heard = v.heard * 1e3 / 48000;
        CHECK(clock > heard - 2 && clock < heard + 2);
    }
    /* A short hold-up that leaves the queue some: no snap, the slew. */
    struct service v = { 48000, 19200, 0, 0, 1000 };
    struct vplay_aclock c;
    vplay_aclock_start(&c, 48000, 0, -1);
    while (v.now < 2000)
        service_send(&v, &c, 960);
    service_run(&v, 150, 0.5);
    service_send(&v, &c, 960);
    CHECK(c.snap == 0);
}

/* The card's count as the clock (audio-rest-1): the audio service's
 * POSITION, read every VPLAY_POSITION_EVERY_MS as vplay's main thread
 * reads it, against the service above - whose `heard` is the count. */
static double truth_ms(const struct service *v, double base)
{
    return base + v->heard * 1e3 / v->rate;
}

static void position_clock(void)
{
    struct service v = { 48000, 19200, 0, 0, 1000 };
    struct vplay_aclock c;
    vplay_aclock_start(&c, 48000, 3000, -1);
    vplay_aclock_played(&c, 0, v.now); /* before the first send: not started */
    CHECK(!c.by_position && vplay_aclock_ms(&c, v.now) < 0);
    /* The first send; the card not yet playing (the service joins a
     * stream once a lead is queued): the count says 0, and the clock
     * stays at the film's start, not running on. */
    service_send(&v, &c, 960);
    vplay_aclock_played(&c, 0, v.now);
    CHECK(c.by_position && !c.moving);
    CHECK(vplay_aclock_ms(&c, v.now + 30) == 3000);
    /* Steady: the sends paced by the service, a reading every 10 ms;
     * the clock within a tenth of a millisecond of the card at every
     * moment, never back by more. */
    double next = v.now;
    double worst = 0;
    while (v.now < 4000) {
        service_send(&v, &c, 960);
        if (v.now >= next) {
            vplay_aclock_played(&c, v.heard, v.now);
            next = v.now + VPLAY_POSITION_EVERY_MS;
        }
        double off = vplay_aclock_ms(&c, v.now) - truth_ms(&v, 3000);
        if (off < 0)
            off = -off;
        if (off > worst)
            worst = off;
    }
    CHECK(worst < 0.1);
    CHECK(c.depth < 0); /* the guess never measured */
    /* No send fixes the clock now: a send that waited long changes
     * nothing (it would have slewed or snapped the guess). */
    double fix_ms = c.fix_ms, fix_pos = c.fix_pos;
    vplay_aclock_sent(&c, 960, v.now, v.now + 300);
    CHECK(c.fix_ms == fix_ms && c.fix_pos == fix_pos);
    c.sent -= 960; /* (the test's send undone: the service never had it) */

    /* The program falls behind: the queue runs out, the card plays
     * silence for the stream; the count stands still, and so does the
     * clock - at what was sent. */
    service_run(&v, 1000, 0.5);
    CHECK(v.queue == 0);
    vplay_aclock_played(&c, v.heard, v.now);
    vplay_aclock_played(&c, v.heard, v.now + 10);
    CHECK(!c.moving);
    /* (Held at what the clock said, which may be the count's last
     * frame to rounding: never taken back by a hair.) */
    CHECK(fabs(vplay_aclock_ms(&c, v.now + 200) - truth_ms(&v, 3000)) < 1e-6);

    /* The driver falls behind the card with sound still queued (the
     * card's underrun): the count stands still while the queue does
     * not run out - the clock, after the reading that shows it, too. */
    for (int i = 0; i < 30; i++)
        service_send(&v, &c, 960);
    vplay_aclock_played(&c, v.heard, v.now);
    service_run(&v, 10, 0.5);
    vplay_aclock_played(&c, v.heard, v.now);
    CHECK(c.moving);
    double stuck = v.heard;
    /* The card silent: the clock ran 10 ms on past the count, and is
     * not taken back (audio-rest-1's review) - it holds there. */
    vplay_aclock_played(&c, stuck, v.now + 10);
    CHECK(!c.moving);
    CHECK(vplay_aclock_ms(&c, v.now + 25) == 3000 + (stuck + 480) * 1e3 / 48000);
    vplay_aclock_played(&c, stuck + 480, v.now + 15); /* caught up: still held */
    CHECK(!c.moving && vplay_aclock_ms(&c, v.now + 25) == 3000 + (stuck + 480) * 1e3 / 48000);
    vplay_aclock_played(&c, stuck + 960, v.now + 20); /* playing again */
    CHECK(c.moving && vplay_aclock_ms(&c, v.now + 25) == 3000 + (stuck + 1200) * 1e3 / 48000);
    /* No reading for a long time (the service slow to answer): the
     * clock runs on at most VPLAY_RUN_ON_MS past the last. */
    CHECK(vplay_aclock_ms(&c, v.now + 20 + 500) == 3000 + (stuck + 960) * 1e3 / 48000 + VPLAY_RUN_ON_MS);
    /* A reading back in time: the clock holds where it is, never goes
     * back; the count passing it moves it again. */
    vplay_aclock_played(&c, stuck, v.now + 30);
    CHECK(!c.moving && vplay_aclock_ms(&c, v.now + 30) == 3000 + (stuck + 1440) * 1e3 / 48000);
    CHECK(vplay_aclock_ms(&c, v.now + 300) == 3000 + (stuck + 1440) * 1e3 / 48000);
    vplay_aclock_played(&c, stuck + 1920, v.now + 40);
    CHECK(c.moving && vplay_aclock_ms(&c, v.now + 45) == 3000 + (stuck + 2160) * 1e3 / 48000);

    /* The count may be in a send not yet answered (a held send's
     * frames are taken first): up to it, not past. */
    struct vplay_aclock d;
    vplay_aclock_start(&d, 48000, 0, -1);
    vplay_aclock_sent(&d, 960, 100, 100.1);
    vplay_aclock_sending(&d, 960);
    vplay_aclock_played(&d, 1500, 120);
    CHECK(d.fix_pos == 1500 && vplay_aclock_ms(&d, 120) == 1500 / 48.0);
    vplay_aclock_played(&d, 5000, 130); /* past what was sent: held at it */
    CHECK(d.fix_pos == 1920);
    CHECK(vplay_aclock_ms(&d, 200) == 40);
    vplay_aclock_sent(&d, 960, 120, 140);
    CHECK(d.sending == 0 && d.sent == 1920);
    vplay_aclock_played(&d, -1, 150); /* nonsense: ignored */
    vplay_aclock_played(&d, 0.0 / 0.0, 150);
    CHECK(d.fix_pos == 1920 && d.fix_ms == 130);

    /* The film's sound all sent: the count plays it out, then the clock
     * runs on past it; readings after the end change nothing. */
    vplay_aclock_start(&d, 48000, 0, -1);
    vplay_aclock_sent(&d, 4800, 0, 0.1);
    vplay_aclock_played(&d, 0, 1);
    d.ended = 1;
    vplay_aclock_played(&d, 2400, 51);
    vplay_aclock_played(&d, 4800, 101);
    CHECK(vplay_aclock_ms(&d, 101) == 100);
    CHECK(vplay_aclock_ms(&d, 1101) == 1100); /* past the sound, uncapped */
    vplay_aclock_played(&d, 4800, 1201);
    CHECK(d.fix_ms == 101 && vplay_aclock_ms(&d, 1201) == 1200);
    /* ... but a stall in its tail still holds it. */
    vplay_aclock_start(&d, 48000, 0, -1);
    vplay_aclock_sent(&d, 4800, 0, 0.1);
    d.ended = 1;
    vplay_aclock_played(&d, 2400, 51);
    vplay_aclock_played(&d, 2400, 61); /* held where it ran to: 60 ms */
    CHECK(vplay_aclock_ms(&d, 500) == 60);

    /* Paused after all was heard, by the count: the clock runs on. */
    vplay_aclock_run_on(&d, 5000, 2000);
    vplay_aclock_played(&d, 0, 2010);
    CHECK(vplay_aclock_ms(&d, 2300) == 5300);
}

/* The clock read again and again never goes back (audio-rest-1's
 * review): readings that stall, jump back, or come late, any order,
 * the clock read at rising times between them. */
static void position_never_back(void)
{
    unsigned seed = 12345;
    for (int trial = 0; trial < 200; trial++) {
        struct vplay_aclock c;
        vplay_aclock_start(&c, 48000, 1000, -1);
        double now = 100, sent = 0, last = -1;
        vplay_aclock_sending(&c, 960);
        vplay_aclock_sent(&c, 960, now, now + 0.1);
        sent = 960;
        for (int i = 0; i < 400; i++) {
            seed = seed * 1103515245 + 12345;
            unsigned r = seed >> 8;
            double read = now; /* the last read: a reading is taken after it */
            now += (double)(r % 2000) / 100;
            if (r & 1) {
                vplay_aclock_sending(&c, 960);
                vplay_aclock_sent(&c, 960, now, now + (r & 2 ? 20 : 0.1));
                now += r & 2 ? 20 : 0.1;
                sent += 960;
            }
            if (r & 4) /* the count: right, behind, stalled, or past */
                vplay_aclock_played(&c, (double)(r % 7) * sent / 6, read + (now - read) * (double)(r % 5) / 4);
            double ms = vplay_aclock_ms(&c, now);
            if (!c.by_position)
                continue; /* the guess, before the first reading */
            CHECK(ms >= last);
            if (ms < last) {
                printf("  trial %d step %d: %f after %f\n", trial, i, ms, last);
                return;
            }
            last = ms;
        }
    }
}

/* POSITION given up on after it had answered (audio-rest-1's review:
 * EIO as the card is switched): the guess takes over from where the
 * clock was - not held at the last count - and runs on with the sends. */
static void position_given_up(void)
{
    struct service v = { 48000, 19200, 0, 0, 1000 };
    struct vplay_aclock c;
    vplay_aclock_start(&c, 48000, 0, -1);
    double next = v.now;
    for (int round = 0; round < 2; round++) {
        while (v.now < 2000 + 1500 * round) {
            service_send(&v, &c, 960);
            if (v.now >= next) {
                vplay_aclock_played(&c, v.heard, v.now);
                next = v.now + VPLAY_POSITION_EVERY_MS;
            }
        }
        if (round == 0) { /* the program fell behind once: the card dry a second */
            service_run(&v, 1000, 0.5);
            vplay_aclock_played(&c, v.heard, v.now);
            next = v.now;
        }
    }
    /* The last reading 30 ms ago (POSITION failing since): from the
     * clock as it is, not the last count. */
    double at = vplay_aclock_ms(&c, v.now + 30);
    vplay_aclock_guess(&c, v.now + 30);
    CHECK(!c.by_position && !c.moving);
    CHECK(vplay_aclock_ms(&c, v.now + 30) == at);
    vplay_aclock_guess(&c, v.now + 35); /* twice: nothing more */
    {   /* Handed over in the middle of a send (the re-review): the
         * clock in the frames of the piece on its way stays there. */
        struct vplay_aclock m;
        vplay_aclock_start(&m, 48000, 0, -1);
        vplay_aclock_sent(&m, 4800, 0, 0.1);
        vplay_aclock_sending(&m, 4800);
        vplay_aclock_played(&m, 4000, 100);
        vplay_aclock_played(&m, 6000, 140);
        double was = vplay_aclock_ms(&m, 150);
        vplay_aclock_guess(&m, 150);
        CHECK(vplay_aclock_ms(&m, 150) == was && was == 135);
        CHECK(vplay_aclock_ms(&m, 160) >= was);
        vplay_aclock_sent(&m, 4800, 100, 170);
        CHECK(vplay_aclock_ms(&m, 170) >= was);
    }
    CHECK(vplay_aclock_ms(&c, v.now + 30) == at);
    /* No more readings: the sends fix it, and it follows the card. */
    while (v.now < 6500)
        service_send(&v, &c, 960);
    double clock = vplay_aclock_ms(&c, v.now), heard = truth_ms(&v, 0);
    CHECK(c.depth >= 0);
    CHECK(clock > heard - 5 && clock < heard + 5);
    CHECK(clock > at + 2900); /* not frozen at the last count */
    CHECK(clock < at + 3100);
}

/* A pause by the card's count (audio-rest-1): read just before the
 * pause, the frame sent first again is the card's, to a frame. */
static void pause_by_position(void)
{
    for (int trial = 0; trial < 4; trial++) {
        struct service v = { 48000, 19200, 0, 0, 1000 };
        struct vplay_aclock c;
        vplay_aclock_start(&c, 48000, 2000, -1);
        double taken = 0, next = 0;
        while (v.now < 1700 + 900 * trial) {
            service_send(&v, &c, 960);
            taken += 960;
            if (v.now >= next) {
                vplay_aclock_played(&c, v.heard, v.now);
                next = v.now + 10;
            }
        }
        vplay_aclock_played(&c, v.heard, v.now); /* sound_hold's reading */
        double heard = vplay_aclock_heard(&c, v.now);
        long back = vplay_replay(taken, heard, 48000);
        CHECK(back > 0 && taken - (double)back > v.heard - 1 && taken - (double)back < v.heard + 1);
    }
}

int main(void)
{
    fit();
    rgb();
    pixel();
    draw();
    when();
    full_range();
    draw_any();
    place();
    decide();
    drift();
    seek();
    samples();
    aclock();
    pause_kept();
    depth_after_stall();
    after_underrun();
    position_clock();
    position_never_back();
    position_given_up();
    pause_by_position();
    bar();
    srt();
    if (failures) {
        printf("vplay-test: %d failed\n", failures);
        return 1;
    }
    printf("vplay-test: all passed\n");
    return 0;
}
