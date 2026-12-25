/* vplay.h - what vplay decides on its own, apart from FFmpeg and the
 * window (K236, k236-video-1), so that the host checks it
 * (ports/ffmpeg/vplay-test.c, `make vplay-test`): the window's size for
 * a film, YUV to RGB, a frame drawn into the window's pixels, and when
 * a frame is shown, waited for or passed over. */
#ifndef VPLAY_H
#define VPLAY_H

#include <stddef.h>
#include <stdint.h>

/* The largest window a film is shown in, as `video`'s (video-1): a film
 * larger is made smaller to fit, its proportions kept. */
#define VPLAY_FIT_WIDTH 800
#define VPLAY_FIT_HEIGHT 560

/* The window's size for a film `width` x `height`: the film's own if it
 * fits in max_width x max_height, else the largest that fits with the
 * same proportions (each side at least 1). 0 for a side of 0. */
static inline void vplay_fit(uint32_t width, uint32_t height, uint32_t max_width, uint32_t max_height,
                             uint32_t *out_width, uint32_t *out_height)
{
    if (width == 0 || height == 0) {
        *out_width = *out_height = 0;
        return;
    }
    if (width <= max_width && height <= max_height) {
        *out_width = width;
        *out_height = height;
        return;
    }
    /* Compare width/height with max_width/max_height without division:
     * the side that is over by more decides. */
    uint64_t w, h;
    if ((uint64_t)width * max_height >= (uint64_t)height * max_width) {
        w = max_width;
        h = (uint64_t)height * max_width / width;
    } else {
        h = max_height;
        w = (uint64_t)width * max_height / height;
    }
    *out_width = w ? (uint32_t)w : 1;
    *out_height = h ? (uint32_t)h : 1;
}

static inline uint8_t vplay_clamp(int value)
{
    return value < 0 ? 0 : value > 255 ? 255 : (uint8_t)value;
}

/* BT.601, limited range (Y 16-235, Cb Cr 16-240): what H.264 and VP9
 * films are unless they say otherwise. Fixed point, 16 bits after the
 * point: 1.164 = 76309/65536, and so on. */
static inline void vplay_rgb(uint8_t y, uint8_t cb, uint8_t cr, uint8_t *r, uint8_t *g, uint8_t *b)
{
    int c = ((int)y - 16) * 76309;
    int d = (int)cb - 128;
    int e = (int)cr - 128;
    *r = vplay_clamp((c + 104597 * e + 32768) >> 16);
    *g = vplay_clamp((c - 25675 * d - 53279 * e + 32768) >> 16);
    *b = vplay_clamp((c + 132201 * d + 32768) >> 16);
}

/* How a pixel is laid out: taaj_window_format's fields. */
struct vplay_format {
    uint8_t red_size, red_shift, green_size, green_shift, blue_size, blue_shift;
};

static inline uint32_t vplay_pixel(const struct vplay_format *f, uint8_t r, uint8_t g, uint8_t b)
{
    return (uint32_t)(r >> (8 - f->red_size)) << f->red_shift
         | (uint32_t)(g >> (8 - f->green_size)) << f->green_shift
         | (uint32_t)(b >> (8 - f->blue_size)) << f->blue_shift;
}

/* A 4:2:0 picture (planes y, cb, cr, each with its line size; cb and cr
 * half as wide and tall, rounded up) of width x height drawn into
 * out_width x out_height pixels, `stride` pixels a row: each pixel takes
 * the nearest of the picture's. */
static inline void vplay_draw420(const uint8_t *y, ptrdiff_t y_line, const uint8_t *cb, ptrdiff_t cb_line,
                                 const uint8_t *cr, ptrdiff_t cr_line, uint32_t width, uint32_t height,
                                 uint32_t *out, size_t stride, uint32_t out_width, uint32_t out_height,
                                 const struct vplay_format *format)
{
    if (width == 0 || height == 0)
        return;
    for (uint32_t oy = 0; oy < out_height; oy++) {
        uint32_t sy = (uint32_t)((uint64_t)oy * height / out_height);
        const uint8_t *yrow = y + (ptrdiff_t)sy * y_line;
        const uint8_t *cbrow = cb + (ptrdiff_t)(sy / 2) * cb_line;
        const uint8_t *crrow = cr + (ptrdiff_t)(sy / 2) * cr_line;
        uint32_t *row = out + (size_t)oy * stride;
        for (uint32_t ox = 0; ox < out_width; ox++) {
            uint32_t sx = (uint32_t)((uint64_t)ox * width / out_width);
            uint8_t r, g, b;
            vplay_rgb(yrow[sx], cbrow[sx / 2], crrow[sx / 2], &r, &g, &b);
            row[ox] = vplay_pixel(format, r, g, b);
        }
    }
}

/* What to do with a decoded frame due at `due` (ms on the monotonic
 * clock) when it is `now`, frames `frame_ms` apart: wait for it, show
 * it, or pass over it when it is already a frame-time late - as
 * `video`'s timing, so a slow machine shows fewer frames and never
 * drifts. The first frame is always shown (`first`). */
enum vplay_when { VPLAY_WAIT, VPLAY_SHOW, VPLAY_PASS };

static inline enum vplay_when vplay_when(double now, double due, double frame_ms, int first)
{
    if (now < due)
        return VPLAY_WAIT;
    if (!first && now - due >= frame_ms)
        return VPLAY_PASS;
    return VPLAY_SHOW;
}

#endif
