/* vplay.h - what vplay decides on its own, apart from FFmpeg and the
 * window (K236, k236-video-1 and -2), so that the host checks it
 * (ports/ffmpeg/vplay-test.c, `make vplay-test`): the window's size for
 * a film, YUV to RGB, a frame drawn into the window's pixels, when a
 * frame is shown, waited for or passed over, the sound's samples made
 * 16-bit, the clock the sound keeps, and where an arrow key goes; and
 * since k236-video-3 what a pause keeps of the sound, the progress bar
 * and the subtitles (SRT) read and timed. */
#ifndef VPLAY_H
#define VPLAY_H

#include <stddef.h>
#include <stdint.h>
#include <string.h>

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

/* Full range (JPEG's, and so Motion JPEG's: Y Cb Cr 0-255), BT.601:
 * 1.402 = 91881/65536, and so on. */
static inline void vplay_rgb_full(uint8_t y, uint8_t cb, uint8_t cr, uint8_t *r, uint8_t *g, uint8_t *b)
{
    int c = (int)y * 65536;
    int d = (int)cb - 128;
    int e = (int)cr - 128;
    *r = vplay_clamp((c + 91881 * e + 32768) >> 16);
    *g = vplay_clamp((c - 22554 * d - 46802 * e + 32768) >> 16);
    *b = vplay_clamp((c + 116130 * d + 32768) >> 16);
}

/* A picture of three planes, Y then Cb and Cr each 1 << shift_x times
 * narrower and 1 << shift_y times shorter (4:2:0 is 1, 1; 4:2:2 1, 0;
 * 4:4:4 0, 0), limited or full range. */
struct vplay_picture {
    const uint8_t *plane[3];
    ptrdiff_t line[3];
    uint32_t width, height;
    uint8_t shift_x, shift_y;
    int full_range;
};

/* The picture drawn into out_width x out_height pixels at (x, y) of
 * `out`, `stride` pixels a row: each pixel takes the nearest of the
 * picture's. */
static inline void vplay_draw(const struct vplay_picture *p, uint32_t *out, size_t stride, uint32_t x, uint32_t y,
                              uint32_t out_width, uint32_t out_height, const struct vplay_format *format)
{
    if (p->width == 0 || p->height == 0)
        return;
    for (uint32_t oy = 0; oy < out_height; oy++) {
        uint32_t sy = (uint32_t)((uint64_t)oy * p->height / out_height);
        const uint8_t *yrow = p->plane[0] + (ptrdiff_t)sy * p->line[0];
        const uint8_t *cbrow = p->plane[1] + (ptrdiff_t)(sy >> p->shift_y) * p->line[1];
        const uint8_t *crrow = p->plane[2] + (ptrdiff_t)(sy >> p->shift_y) * p->line[2];
        uint32_t *row = out + (size_t)(y + oy) * stride + x;
        for (uint32_t ox = 0; ox < out_width; ox++) {
            uint32_t sx = (uint32_t)((uint64_t)ox * p->width / out_width);
            uint8_t r, g, b;
            if (p->full_range)
                vplay_rgb_full(yrow[sx], cbrow[sx >> p->shift_x], crrow[sx >> p->shift_x], &r, &g, &b);
            else
                vplay_rgb(yrow[sx], cbrow[sx >> p->shift_x], crrow[sx >> p->shift_x], &r, &g, &b);
            row[ox] = vplay_pixel(format, r, g, b);
        }
    }
}

/* A 4:2:0 limited-range picture (planes y, cb, cr, each with its line
 * size; cb and cr half as wide and tall, rounded up) of width x height
 * drawn into out_width x out_height pixels, `stride` pixels a row. */
static inline void vplay_draw420(const uint8_t *y, ptrdiff_t y_line, const uint8_t *cb, ptrdiff_t cb_line,
                                 const uint8_t *cr, ptrdiff_t cr_line, uint32_t width, uint32_t height,
                                 uint32_t *out, size_t stride, uint32_t out_width, uint32_t out_height,
                                 const struct vplay_format *format)
{
    struct vplay_picture p = { { y, cb, cr }, { y_line, cb_line, cr_line }, width, height, 1, 1, 0 };
    vplay_draw(&p, out, stride, 0, 0, out_width, out_height, format);
}

/* Where a film `width` x `height` is drawn in a window `window_width` x
 * `window_height` (k236-video-2, a resized window): as large as fits,
 * larger or smaller, its proportions kept, in the middle - the rest is
 * black bars. Each side at least 1 (nothing for a side of 0). */
static inline void vplay_place(uint32_t width, uint32_t height, uint32_t window_width, uint32_t window_height,
                               uint32_t *x, uint32_t *y, uint32_t *out_width, uint32_t *out_height)
{
    *x = *y = *out_width = *out_height = 0;
    if (width == 0 || height == 0 || window_width == 0 || window_height == 0)
        return;
    uint64_t w, h;
    if ((uint64_t)width * window_height >= (uint64_t)height * window_width) {
        w = window_width;
        h = (uint64_t)height * window_width / width;
    } else {
        h = window_height;
        w = (uint64_t)width * window_height / height;
    }
    *out_width = w ? (uint32_t)w : 1;
    *out_height = h ? (uint32_t)h : 1;
    *x = (window_width - *out_width) / 2;
    *y = (window_height - *out_height) / 2;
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

/* What to do with a decoded frame of film time `pts` (ms) when the
 * clock - the sound's, or the monotonic one for a film without sound -
 * says `clock` (ms of film time; negative: not started, no sound heard
 * yet), frames `frame_ms` apart (k236-video-2):
 *   VPLAY_SKIP  before an exact seek's target `skip_until`: decoded for
 *               the frames after it, never shown nor counted;
 *   the first frame after a start or a seek is shown at once (`first`);
 *   until the clock starts the others wait;
 *   then as vplay_when: wait, show, or pass over a frame-time late. */
enum { VPLAY_SKIP = VPLAY_PASS + 1 };

static inline int vplay_decide(double clock, double pts, double frame_ms, int first, double skip_until)
{
    if (pts + frame_ms <= skip_until)
        return VPLAY_SKIP;
    if (clock < 0)
        return first ? VPLAY_SHOW : VPLAY_WAIT;
    return vplay_when(clock, pts, frame_ms, first);
}

/* How late frames were shown against the clock (ms): how many, the sum
 * and the most of their distances, either way. */
struct vplay_drift {
    long count;
    double sum, most;
};

static inline void vplay_drift_add(struct vplay_drift *d, double late_ms)
{
    double distance = late_ms < 0 ? -late_ms : late_ms;
    d->count++;
    d->sum += distance;
    if (distance > d->most)
        d->most = distance;
}

/* Where Left or Right goes (k236-video-2): `delta` ms from `position`,
 * not before the start; -1 past the end of a film of `duration` ms (it
 * stays where it is, as `video`'s Right does), any if the duration is
 * not known (0 or less). The demuxer then seeks to the keyframe at or
 * before it. */
static inline double vplay_seek_target(double position, double delta, double duration)
{
    double target = position + delta;
    if (target < 0)
        target = 0;
    if (duration > 0 && target >= duration)
        return -1;
    return target;
}

/* The sound's samples as FFmpeg's decoders give them (AVSampleFormat,
 * without FFmpeg's header): 8-bit unsigned, 16 or 32-bit signed, float
 * or double, each interleaved or planar. */
enum vplay_sample { VPLAY_U8, VPLAY_S16, VPLAY_S32, VPLAY_FLT, VPLAY_DBL };

static inline int vplay_sample_size(enum vplay_sample kind)
{
    return kind == VPLAY_U8 ? 1 : kind == VPLAY_S16 ? 2 : kind == VPLAY_DBL ? 8 : 4;
}

/* A float sample (-1 to 1) as 16 bits: times 32768, rounded to the
 * nearest, clamped - what FFmpeg's own conversion gives but for halves
 * (away from 0 here, to even there). Not a number is 0. */
static inline int16_t vplay_s16_of_float(double x)
{
    double v = x * 32768.0;
    if (!(v == v))
        return 0;
    if (v >= 32767.0)
        return 32767;
    if (v <= -32768.0)
        return -32768;
    return (int16_t)(v >= 0 ? (int)(v + 0.5) : -(int)(-v + 0.5));
}

static inline int16_t vplay_s16_of(enum vplay_sample kind, const uint8_t *at)
{
    switch (kind) {
    case VPLAY_U8:
        return (int16_t)(((int)at[0] - 128) * 256);
    case VPLAY_S16: {
        int16_t v;
        memcpy(&v, at, 2);
        return v;
    }
    case VPLAY_S32: {
        int32_t v;
        memcpy(&v, at, 4);
        return (int16_t)(v >> 16);
    }
    case VPLAY_FLT: {
        float v;
        memcpy(&v, at, 4);
        return vplay_s16_of_float(v);
    }
    case VPLAY_DBL: {
        double v;
        memcpy(&v, at, 8);
        return vplay_s16_of_float(v);
    }
    }
    return 0;
}

/* The channels the audio service is given for a film's `channels`: as
 * many, up to 8 (it folds 5.1 and 7.1 to two itself); more than 8, the
 * first two (front left and right). 0 for none. */
static inline int vplay_out_channels(int channels)
{
    return channels <= 0 ? 0 : channels <= 8 ? channels : 2;
}

/* Whether a decoded frame of sound whose rate or channels are not what
 * the film's stream said is taken as the sound's real format (K238,
 * small-audio-1): only before anything of the sound was taken, and only
 * a format vplay plays (1 to 192000 Hz, at least a channel). HE-AAC v2
 * with its SBR and PS found in the stream (implicit signalling, as most
 * files) is said as AAC-LC at half the rate, mono; its frames come at
 * the full rate in stereo. A change later in the film is still left out
 * (its samples could not join what is already queued). */
static inline int vplay_sound_adopts(int took_any, int rate, int channels)
{
    return !took_any && rate >= 1 && rate <= 192000 && channels >= 1;
}

/* `frames` sample frames of `channels` channels, from `planes` (one per
 * channel if `planar`, else one) into `out`: 16-bit, interleaved, the
 * first `out_channels` channels. */
static inline void vplay_interleave(enum vplay_sample kind, int planar, const uint8_t *const *planes, int channels,
                                    int out_channels, size_t frames, int16_t *out)
{
    size_t size = (size_t)vplay_sample_size(kind);
    for (size_t i = 0; i < frames; i++)
        for (int c = 0; c < out_channels; c++) {
            const uint8_t *at = planar ? planes[c] + i * size : planes[0] + (i * (size_t)channels + (size_t)c) * size;
            out[i * (size_t)out_channels + (size_t)c] = vplay_s16_of(kind, at);
        }
}

/* The sound's clock (k236-video-2): the film time being heard now, the
 * master the frames are shown by.
 *
 * The audio service keeps a program at the sound's pace: a SAMPLES is
 * answered at once while the stream's queue is short, and held while it
 * holds its most, until the card has taken some. So when a send waited
 * (VPLAY_WAITED_MS or more), what was sent less `depth` frames has been
 * heard: a fix. Between fixes the clock runs on the monotonic one, and
 * never past what was sent while more is to come (an underrun holds it).
 *
 * `depth` is measured once, at the first wait after VPLAY_DEPTH_AFTER_MS
 * were sent: what was sent less what the monotonic clock says was heard
 * since the first send - which still counts the card's lead as heard,
 * so vplay adds the lead the driver reports (taaj_audio_latency). Since
 * k236-video-3 "the first send" is the last one before which all that
 * was sent could have been heard already: a thread held up after its
 * first sends (a busy machine) lets the card run dry, and the time it
 * stood silent would otherwise count as heard - sound-vorbis.mkv's depth
 * was measured 202 ms, not 420, and its frames ran 220 ms early. The
 * fixes after it move the clock VPLAY_SLEW_MS at most each: a send that
 * waited for another reason (a busy machine) moves it little, and the
 * card's crystal against the monotonic clock is followed - but not after
 * the card may have run dry (k236-video-3): a send that finds the clock
 * at all that was sent (it runs no further) comes after a queue that may
 * have emptied, the card silent for a while the clock cannot know; the
 * next fix is then taken whole. With 1 ms a fix, a 150 ms underrun on a
 * busy night took sound-aac.mp4's frames 170 ms early to its end. */
#define VPLAY_WAITED_MS 2.0
#define VPLAY_DEPTH_AFTER_MS 200.0
#define VPLAY_SLEW_MS 1.0

/* The card's own count (audio-rest-1): the audio service answers
 * POSITION (taaj_audio_position) - the frames of this stream the card
 * has played since its start, from the card's DMA position, standing
 * still while the card plays silence for it (the stream ran dry, or
 * the driver fell behind the card). When it does, its readings are the
 * clock's fixes, each taken whole (the count is within a millisecond
 * of the card, audio-k239-k242-1's measure), and the guess above is not
 * used: neither the depth nor the slew. vplay asks it at most every
 * VPLAY_POSITION_EVERY_MS, when it reads the clock. Between readings
 * the clock runs on the monotonic one, but only while the count moved
 * since the reading before (a card not yet started, or playing silence
 * for the stream, holds the clock where the count stands) and at most
 * VPLAY_RUN_ON_MS past the last reading. Once the film's sound has all
 * been sent and the count has reached its end, the clock runs on past
 * it as before. */
#define VPLAY_POSITION_EVERY_MS 10.0
#define VPLAY_RUN_ON_MS 50.0
/* Errors in a row from POSITION before the guess takes over (one, as a
 * card is switched or unplugged, is passed over): audio-rest-1's review. */
#define VPLAY_POSITION_FAILURES 5

struct vplay_aclock {
    double rate;     /* frames a second */
    double base_ms;  /* film time of the first frame sent since the start */
    double start_ms; /* monotonic ms of the first send; negative: none yet */
    double sent;     /* frames sent since the start */
    double depth;    /* frames ahead of the ear when a send waits; negative: not measured */
    double fix_ms;   /* the last fix: at fix_ms (monotonic), fix_pos frames heard */
    double fix_pos;
    double origin_ms;   /* the depth measured from: a send before which the queue may have been empty */
    double origin_sent; /* frames sent before it */
    int snap;           /* the queue may have run dry: the next fix taken whole */
    int ended;       /* the film's sound all sent: the clock runs on past it */
    long fixes;
    /* The card's count (audio-rest-1): */
    int by_position;    /* the fixes are the card's count, not the guess */
    int moving;         /* the count moved between the last two readings */
    double sending;     /* frames of the send under way, not yet in `sent` */
};

/* Started (again, after a seek or a pause) at film time `base_ms`;
 * `depth` as measured before, or negative. */
static inline void vplay_aclock_start(struct vplay_aclock *c, double rate, double base_ms, double depth)
{
    memset(c, 0, sizeof *c);
    c->rate = rate;
    c->base_ms = base_ms;
    c->start_ms = -1;
    c->depth = depth;
}

/* The frames heard at monotonic `now` by the clock as it runs. */
static inline double vplay_aclock_heard(const struct vplay_aclock *c, double now)
{
    double run = now - c->fix_ms;
    if (c->by_position && (!c->ended || c->fix_pos < c->sent)) {
        if (!c->moving || run < 0)
            run = 0;
        else if (run > VPLAY_RUN_ON_MS)
            run = VPLAY_RUN_ON_MS;
    }
    double heard = c->fix_pos + run * c->rate / 1e3;
    if (heard < 0)
        heard = 0;
    /* The card's count may pass the frames of a send not yet answered
     * (the service takes them before it answers a held send). */
    double most = c->sent + (c->by_position ? c->sending : 0);
    /* Never below the fix itself: when the guess takes over in the
     * middle of a send, the clock may be in its frames (the count was),
     * not yet in `sent` (audio-rest-1's re-review). */
    if (most < c->fix_pos)
        most = c->fix_pos;
    if (!c->ended && heard > most)
        heard = most;
    return heard;
}

/* A piece of `frames` frames on its way to the service (audio-rest-1):
 * until its send is answered the card's count may already be in it. */
static inline void vplay_aclock_sending(struct vplay_aclock *c, double frames)
{
    c->sending = frames;
}

/* The card's count (audio-rest-1): `played` frames of the stream since
 * the card's start, read at monotonic `at` (the middle of the request).
 * Taken whole as the clock's fix. Not before the first send (the clock
 * has not started), and not once the sound has all been sent and the
 * count has reached its end (the clock runs on past it). A reading
 * behind what the clock already says at `at` (it ran on past a count
 * that stalled) does not take the clock back: it holds still where it
 * is until the count passes it (audio-rest-1's review). The first
 * reading is taken whole: the guess before it is not the card's. */
static inline void vplay_aclock_played(struct vplay_aclock *c, double played, double at)
{
    if (c->start_ms < 0 || !(played >= 0) || !(at == at))
        return;
    if (c->ended && c->by_position && c->fix_pos >= c->sent)
        return;
    double most = c->sent + c->sending;
    if (played > most)
        played = most;
    double was = c->by_position ? vplay_aclock_heard(c, at) : 0;
    if (played < was) {
        c->moving = 0;
        played = was;
    } else {
        c->moving = c->by_position ? played > c->fix_pos : played > 0;
    }
    c->by_position = 1;
    c->fix_ms = at;
    c->fix_pos = played;
    c->snap = 0;
    c->fixes++;
}

/* The card's count no longer answered (audio-rest-1's review): the
 * guess takes over from where the clock is at monotonic `now` - its
 * fixes from the sends again, the depth measured by the next send that
 * waits if it was not (`vplay_aclock_sent` kept the origin of that
 * measure while the count made the fixes). */
static inline void vplay_aclock_guess(struct vplay_aclock *c, double now)
{
    if (!c->by_position)
        return;
    double heard = vplay_aclock_heard(c, now);
    c->by_position = 0;
    c->moving = 0;
    c->sending = 0;
    c->fix_ms = now;
    c->fix_pos = heard;
    c->snap = 0;
}

/* `frames` sent: the send began at `before` and returned at `after`
 * (monotonic ms). 1 when the depth was measured by it. */
static inline int vplay_aclock_sent(struct vplay_aclock *c, double frames, double before, double after)
{
    if (c->start_ms < 0) {
        c->start_ms = before;
        c->fix_ms = before;
        c->fix_pos = 0;
        c->origin_ms = before;
        c->origin_sent = 0;
    }
    if (c->depth < 0 && (before - c->origin_ms) * c->rate / 1e3 >= c->sent - c->origin_sent) {
        /* All sent since the origin could have been heard by now: the
         * queue may be empty, the card silent; measured from here. */
        c->origin_ms = before;
        c->origin_sent = c->sent;
    }
    if (c->depth >= 0 && c->sent > 0 && c->fix_pos + (before - c->fix_ms) * c->rate / 1e3 >= c->sent)
        c->snap = 1; /* all that was sent heard by the clock: maybe dry since */
    double heard = vplay_aclock_heard(c, after);
    c->sent += frames;
    c->sending = 0;
    if (c->by_position)
        return 0; /* the card's count makes the fixes */
    if (after - before < VPLAY_WAITED_MS)
        return 0;
    int measured = 0;
    if (c->depth < 0) {
        double since = c->sent - c->origin_sent;
        if (since * 1e3 / c->rate < VPLAY_DEPTH_AFTER_MS)
            return 0;
        double by_clock = (after - c->origin_ms) * c->rate / 1e3;
        c->depth = since > by_clock ? since - by_clock : 0;
        heard = c->sent - c->depth;
        measured = 1;
    } else {
        double fix = c->sent - c->depth;
        double most = VPLAY_SLEW_MS * c->rate / 1e3;
        if (c->snap)
            heard = fix;
        else
            heard += fix - heard > most ? most : fix - heard < -most ? -most : fix - heard;
        c->snap = 0;
    }
    c->fix_ms = after;
    c->fix_pos = heard < 0 ? 0 : heard;
    c->fixes++;
    return measured;
}

/* The film time heard at monotonic `now`, in ms; negative before the
 * first send. */
static inline double vplay_aclock_ms(const struct vplay_aclock *c, double now)
{
    if (c->start_ms < 0)
        return -1;
    return c->base_ms + vplay_aclock_heard(c, now) * 1e3 / c->rate;
}

/* Pausing without losing the sound (k236-video-3). The audio service
 * has no pause: a STOP drops what its stream had queued, about 0.4 s
 * not yet heard. vplay keeps a copy of what it took for the card since
 * the clock's start (the history), and on a pause works out how much of
 * it was not heard: of `taken` frames (sent, and the piece on its way),
 * the clock says `heard`; the rest, the newest taken - heard, rounded to
 * a whole frame, go back in front of the samples still to send, to be
 * sent first on playing again. The count, or -1 if the history (the
 * newest `kept` frames taken) does not hold them all - then vplay seeks
 * exactly to the paused time instead, as k236-video-2 did. */
static inline long vplay_replay(double taken, double heard, double kept)
{
    double back = taken - heard;
    if (!(back > 0))
        back = 0;
    back = (double)(long)(back + 0.5);
    if (back > taken)
        back = taken;
    if (back > kept)
        return -1;
    return (long)back;
}

/* The film time of the first frame sent again: the clock's start plus
 * the frames taken that are not sent again. The clock starts there
 * again (vplay_aclock_start) when playing resumes, so the samples and
 * the clock join exactly where the ear left off. */
static inline double vplay_pause_position(const struct vplay_aclock *c, double taken, long replay)
{
    return c->base_ms + (taken - (double)replay) * 1e3 / c->rate;
}

/* Playing again with no sound left to send (paused after the film's
 * sound had all been heard): the clock runs from `base_ms` at monotonic
 * `now`, as one past the sound's end does. */
static inline void vplay_aclock_run_on(struct vplay_aclock *c, double base_ms, double now)
{
    c->base_ms = base_ms;
    c->start_ms = now;
    c->fix_ms = now;
    c->fix_pos = 0;
    c->sent = 0;
    c->ended = 1;
}

/* ---- the progress bar (k236-video-3) ----
 * A strip along the window's foot while paused, and for a few seconds
 * after a key, a seek or the pointer moving: the part played filled,
 * the time beside it ("1:05 / 4:30"). A click on it goes there. */
#define VPLAY_BAR_HEIGHT 6      /* the bar itself */
#define VPLAY_BAR_MARGIN 10     /* from the window's sides and foot */
#define VPLAY_BAR_REACH 28      /* how high above the foot a click counts */
#define VPLAY_BAR_SHOW_MS 3000.0

/* How many of the bar's `width` pixels are filled at `position` of a
 * film `duration` ms long: none for an unknown length (0 or less), all
 * at or past the end, never more than `width`. */
static inline uint32_t vplay_bar_fill(double position, double duration, uint32_t width)
{
    if (!(duration > 0) || !(position > 0))
        return 0;
    if (position >= duration)
        return width;
    return (uint32_t)(position / duration * (double)width);
}

/* Where a click `x` pixels along a bar `width` wide goes, in ms of a
 * film `duration` long: the same share of it; -1 if the length is not
 * known. Clicks off its ends go to its ends (the end itself, -1 for
 * vplay_seek_target's "past the end", is kept a frame short). */
static inline double vplay_bar_seek(int32_t x, uint32_t width, double duration)
{
    if (!(duration > 0) || width == 0)
        return -1;
    if (x <= 0)
        return 0;
    if ((uint32_t)x >= width)
        return duration - 1;
    return (double)x / (double)width * duration;
}

/* `ms` as the clock shows it, "m:ss" or "h:mm:ss" (an hour or more),
 * into `out` (at least 16 bytes); negative as 0:00. Its length. */
static inline size_t vplay_time_text(double ms, char *out)
{
    long s = ms > 0 && ms < 1e12 ? (long)(ms / 1e3) : 0;
    long h = s / 3600, m = s / 60 % 60, sec = s % 60;
    size_t n = 0;
    char digits[24];
    int d = 0;
    long lead = h ? h : s / 60;
    do {
        digits[d++] = (char)('0' + lead % 10);
        lead /= 10;
    } while (lead);
    while (d)
        out[n++] = digits[--d];
    out[n++] = ':';
    if (h) {
        out[n++] = (char)('0' + m / 10);
        out[n++] = (char)('0' + m % 10);
        out[n++] = ':';
    }
    out[n++] = (char)('0' + sec / 10);
    out[n++] = (char)('0' + sec % 10);
    out[n] = 0;
    return n;
}

/* A channel of `size` bits (1 to 16) back to 8: its bits repeated
 * below, so that all ones is 255 and 0 is 0. */
static inline uint32_t vplay_expand(uint32_t v, uint8_t size)
{
    if (size == 0)
        return 0;
    if (size >= 8)
        return v >> (size - 8);
    uint32_t out = 0;
    int bits = 0;
    while (bits < 8) {
        out = out << size | v;
        bits += size;
    }
    return out >> (bits - 8);
}

/* A window pixel with (r, g, b) laid over it, `alpha` of 255: what a
 * glyph's coverage and the bar are drawn with. */
static inline uint32_t vplay_blend(const struct vplay_format *f, uint32_t under, uint8_t r, uint8_t g, uint8_t b,
                                   uint8_t alpha)
{
    uint32_t ur = vplay_expand((under >> f->red_shift) & ((1u << f->red_size) - 1), f->red_size);
    uint32_t ug = vplay_expand((under >> f->green_shift) & ((1u << f->green_size) - 1), f->green_size);
    uint32_t ub = vplay_expand((under >> f->blue_shift) & ((1u << f->blue_size) - 1), f->blue_size);
    uint32_t a = alpha;
    return vplay_pixel(f, (uint8_t)((r * a + ur * (255 - a) + 127) / 255), (uint8_t)((g * a + ug * (255 - a) + 127) / 255),
                       (uint8_t)((b * a + ub * (255 - a) + 127) / 255));
}

/* ---- subtitles (k236-video-3): SubRip (.srt) ----
 * A file of cues, each an index line (optional here), a time line
 * "00:00:01,000 --> 00:00:04,000" (',' or '.' before the milliseconds;
 * anything after the second time - SRT's positions - left out), then
 * lines of text to a blank line. A UTF-8 BOM, CR LF and a missing blank
 * line at the end are taken. A cue whose time line does not read is
 * passed over, as players do. The text stays in the file's bytes: a
 * cue says where. */
struct vplay_cue {
    double start, end; /* ms */
    size_t at, length; /* its text, lines joined by '\n', in the file's bytes */
};

/* "HH:MM:SS,mmm" at text[*i]: ms, *i after it; -1 if it is not one.
 * Hours of any digits (at least 1), minutes and seconds two each, under
 * 60; one to three digits of milliseconds. */
static inline double vplay_srt_time(const char *text, size_t length, size_t *i)
{
    size_t j = *i;
    double h = 0, m = 0, sec = 0, ms = 0;
    int digits = 0;
    while (j < length && text[j] >= '0' && text[j] <= '9' && digits < 9) {
        h = h * 10 + (text[j++] - '0');
        digits++;
    }
    if (!digits || j >= length || text[j] != ':')
        return -1;
    j++;
    for (int part = 0; part < 2; part++) {
        if (j + 2 > length || text[j] < '0' || text[j] > '9' || text[j + 1] < '0' || text[j + 1] > '9')
            return -1;
        double v = (text[j] - '0') * 10 + (text[j + 1] - '0');
        if (v >= 60)
            return -1;
        j += 2;
        if (part == 0) {
            m = v;
            if (j >= length || text[j] != ':')
                return -1;
            j++;
        } else {
            sec = v;
        }
    }
    if (j < length && (text[j] == ',' || text[j] == '.')) {
        j++;
        double scale = 100;
        digits = 0;
        while (j < length && text[j] >= '0' && text[j] <= '9') {
            if (digits < 3)
                ms += (text[j] - '0') * scale;
            scale /= 10;
            digits++;
            j++;
        }
        if (!digits)
            return -1;
    }
    *i = j;
    return ((h * 60 + m) * 60 + sec) * 1e3 + ms;
}

/* The end of the line at `i` (its '\n' or `length`), and the length of
 * its text without a CR. */
static inline size_t vplay_srt_line(const char *text, size_t length, size_t i, size_t *text_length)
{
    size_t e = i;
    while (e < length && text[e] != '\n')
        e++;
    size_t n = e - i;
    if (n && text[i + n - 1] == '\r')
        n--;
    *text_length = n;
    return e;
}

/* The cues of `text` into `cues` (at most `most`), in the file's order:
 * how many. */
static inline size_t vplay_srt_parse(const char *text, size_t length, struct vplay_cue *cues, size_t most)
{
    size_t i = 0, count = 0;
    if (length >= 3 && (uint8_t)text[0] == 0xef && (uint8_t)text[1] == 0xbb && (uint8_t)text[2] == 0xbf)
        i = 3;
    while (i < length && count < most) {
        size_t n, e = vplay_srt_line(text, length, i, &n);
        /* A time line: this one, or the next after an index. */
        size_t t = i;
        double start = vplay_srt_time(text, i + n, &t);
        if (start < 0 && e < length) {
            size_t n2, i2 = e + 1;
            size_t e2 = vplay_srt_line(text, length, i2, &n2);
            t = i2;
            start = vplay_srt_time(text, i2 + n2, &t);
            if (start >= 0) {
                i = i2;
                n = n2;
                e = e2;
            }
        }
        if (start < 0) {
            i = e + 1; /* not a cue's start: passed over */
            continue;
        }
        while (t < i + n && text[t] == ' ')
            t++;
        double end = -1;
        if (t + 3 <= i + n && text[t] == '-' && text[t + 1] == '-' && text[t + 2] == '>') {
            t += 3;
            while (t < i + n && text[t] == ' ')
                t++;
            end = vplay_srt_time(text, i + n, &t);
        }
        /* Its text: the lines to a blank one. */
        size_t at = e + 1, last = at;
        i = at;
        while (i < length) {
            size_t ln, le = vplay_srt_line(text, length, i, &ln);
            if (ln == 0)
                break;
            last = i + ln;
            i = le + 1;
        }
        if (end >= start && last > at) {
            cues[count].start = start;
            cues[count].end = end;
            cues[count].at = at;
            cues[count].length = last - at;
            count++;
        }
        while (i < length) { /* the blank lines after it */
            size_t ln, le = vplay_srt_line(text, length, i, &ln);
            if (ln)
                break;
            i = le + 1;
        }
    }
    return count;
}

/* The cue showing at film time `t`, or -1: the last of those whose
 * [start, end) holds it (a later cue is laid over an earlier). */
static inline long vplay_srt_at(const struct vplay_cue *cues, size_t count, double t)
{
    for (size_t k = count; k-- > 0;)
        if (cues[k].start <= t && t < cues[k].end)
            return (long)k;
    return -1;
}

/* A cue's text as drawn, into `out` (as long as the text at least): its
 * tags - <i>, </b>, <font ...> and SSA's {\an8} - left out, its CRs too.
 * The length. */
static inline size_t vplay_srt_clean(const char *text, size_t length, char *out)
{
    size_t n = 0;
    for (size_t i = 0; i < length; i++) {
        char c = text[i];
        if (c == '<' || c == '{') {
            char close = c == '<' ? '>' : '}';
            size_t j = i + 1;
            while (j < length && text[j] != close && text[j] != '\n' && j - i < 64)
                j++;
            if (j < length && text[j] == close) {
                i = j;
                continue;
            }
        }
        if (c != '\r')
            out[n++] = c;
    }
    return n;
}

#endif
