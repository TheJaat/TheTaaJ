/* vplay-fuzz.c - vplay.h fuzzed on the host (K236, k236-video-2), as
 * fuzz/'s Rust targets are (K189) but in C: `make vplay-fuzz` builds it
 * with the host's clang, libFuzzer and AddressSanitizer, and runs it.
 * FFmpeg's demuxers and decoders are fuzzed upstream (OSS-Fuzz); this is
 * what vplay adds to them, driven by bytes no film would give:
 *   - a picture of any size, subsampling and line sizes drawn at any
 *     place and size within a window: every read inside its planes,
 *     every write inside the window (ASan), nothing outside the place
 *     written (a guard value);
 *   - vplay_place for any film and window: inside the window, at least
 *     a pixel a side, the film's proportions kept within a pixel;
 *   - samples of every kind, planar or not, any channels, interleaved;
 *   - the sound's clock through any sends: never before its start nor
 *     past what was sent while more is to come, never not a number;
 *   - vplay_seek_target and vplay_decide for any times;
 *   - since k236-video-3: SubRip files of any bytes (every cue inside
 *     the file, its end not before its start, its text not empty, and
 *     the cue found at a time holding that time; the text cleaned never
 *     longer), what a pause sends again (never more than was taken nor
 *     than the history holds), the bar and its clicks for any lengths,
 *     the time's text, and a blend in any pixel format. */
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "vplay.h"

struct bytes {
    const uint8_t *at;
    size_t left;
};

static uint32_t take(struct bytes *b, unsigned n)
{
    uint32_t v = 0;
    for (unsigned i = 0; i < n; i++) {
        v = v << 8 | (b->left ? *b->at : 0);
        if (b->left)
            b->at++, b->left--;
    }
    return v;
}

#define GUARD 0x5a5a5a5au

static void draw(struct bytes *b)
{
    uint32_t width = take(b, 1) % 48 + 1, height = take(b, 1) % 48 + 1;
    uint8_t shift_x = take(b, 1) & 1, shift_y = take(b, 1) & 1;
    struct vplay_format f = { 8, 16, 8, 8, 8, 0 };
    uint32_t cw = (width + (1u << shift_x) - 1) >> shift_x, ch = (height + (1u << shift_y) - 1) >> shift_y;
    /* Line sizes at least a row; planes exactly as large as they say. */
    size_t line[3] = { width + take(b, 1) % 8, cw + take(b, 1) % 8, cw + take(b, 1) % 8 };
    size_t rows[3] = { height, ch, ch };
    uint8_t *plane[3];
    for (int i = 0; i < 3; i++) {
        plane[i] = malloc(line[i] * rows[i]);
        for (size_t j = 0; j < line[i] * rows[i]; j++)
            plane[i][j] = (uint8_t)take(b, 1);
    }
    uint32_t window_width = take(b, 1) % 64 + 1, window_height = take(b, 1) % 64 + 1;
    size_t stride = window_width + take(b, 1) % 4;
    uint32_t *out = malloc(stride * window_height * sizeof *out);
    for (size_t i = 0; i < stride * window_height; i++)
        out[i] = GUARD;
    uint32_t x, y, w, h;
    vplay_place(width, height, window_width, window_height, &x, &y, &w, &h);
    if (x + w > window_width || y + h > window_height || w < 1 || h < 1)
        abort();
    struct vplay_picture p = { { plane[0], plane[1], plane[2] }, { (ptrdiff_t)line[0], (ptrdiff_t)line[1], (ptrdiff_t)line[2] },
                               width, height, shift_x, shift_y, (int)(take(b, 1) & 1) };
    vplay_draw(&p, out, stride, x, y, w, h, &f);
    for (uint32_t row = 0; row < window_height; row++)
        for (uint32_t col = 0; col < stride; col++) {
            int inside = row >= y && row < y + h && col >= x && col < x + w;
            if (!inside && out[row * stride + col] != GUARD)
                abort(); /* written outside its place */
            if (inside && (out[row * stride + col] >> 24) != 0)
                abort(); /* not a pixel of the format */
        }
    free(out);
    for (int i = 0; i < 3; i++)
        free(plane[i]);
}

static void place(struct bytes *b)
{
    uint32_t width = take(b, 4), height = take(b, 4), ww = take(b, 2), wh = take(b, 2);
    uint32_t x, y, w, h;
    vplay_place(width, height, ww, wh, &x, &y, &w, &h);
    if (!width || !height || !ww || !wh) {
        if (w || h)
            abort();
        return;
    }
    if (w < 1 || h < 1 || (uint64_t)x + w > ww || (uint64_t)y + h > wh)
        abort();
    if (w != ww && h != wh)
        abort(); /* one side fills the window */
    /* The proportions: w/h against width/height, within a pixel each way. */
    if ((uint64_t)(w + 1) * height < (uint64_t)width * (h > 0 ? h - 1 : 0)
        || (uint64_t)(h + 1) * width < (uint64_t)height * (w > 0 ? w - 1 : 0))
        abort();
}

static void samples(struct bytes *b)
{
    enum vplay_sample kind = (enum vplay_sample)(take(b, 1) % 5);
    int planar = take(b, 1) & 1;
    int channels = (int)(take(b, 1) % 12) + 1;
    int out_channels = vplay_out_channels(channels);
    size_t frames = take(b, 1) % 64;
    size_t size = (size_t)vplay_sample_size(kind);
    uint8_t *planes[12];
    size_t each = planar ? frames * size : frames * size * (size_t)channels;
    int count = planar ? channels : 1;
    for (int c = 0; c < count; c++) {
        planes[c] = malloc(each + 1);
        for (size_t i = 0; i < each; i++)
            planes[c][i] = (uint8_t)take(b, 1);
    }
    int16_t *out = malloc((frames * (size_t)out_channels + 1) * sizeof *out);
    out[frames * (size_t)out_channels] = 0x1234;
    vplay_interleave(kind, planar, (const uint8_t *const *)planes, channels, out_channels, frames, out);
    if (out[frames * (size_t)out_channels] != 0x1234)
        abort();
    free(out);
    for (int c = 0; c < count; c++)
        free(planes[c]);
}

static void aclock(struct bytes *b)
{
    struct vplay_aclock c;
    double rate = (double)(take(b, 2) % 192000 + 1);
    double base = (double)take(b, 2);
    vplay_aclock_start(&c, rate, base, take(b, 1) & 1 ? -1 : (double)take(b, 2));
    double now = 1000;
    int sends = (int)(take(b, 1) % 64);
    for (int i = 0; i < sends; i++) {
        double frames = (double)(take(b, 2) % 20000);
        if (c.sending > 0)
            frames = c.sending; /* the piece announced is the one sent */
        double gap = (double)take(b, 1) / 4;
        double wait = (double)take(b, 1) / 4;
        now += gap;
        vplay_aclock_sent(&c, frames, now, now + wait);
        now += wait;
        if (take(b, 1) == 255)
            c.ended = 1;
        /* The card's count (audio-rest-1): a piece on its way, and a
         * reading - any number, the service is not trusted to be right. */
        int what = (int)take(b, 1);
        if (what & 1 && !c.ended)
            vplay_aclock_sending(&c, (double)(take(b, 2) % 20000));
        if (what & 2)
            vplay_aclock_played(&c, (double)take(b, 2) - 1000, now + (double)take(b, 1) / 4 - 32);
        double at = vplay_aclock_ms(&c, now + (double)take(b, 1));
        if (!(at == at) || at < base - 1e-6)
            abort();
        if (!c.ended && at > base + (c.sent + c.sending) * 1e3 / rate + 1e-6)
            abort(); /* past what was sent */
        if (c.depth < -1 || !(c.depth == c.depth))
            abort();
    }
}

/* The card's count with time only going forward, as vplay's main
 * thread sees it (audio-rest-1's review): every piece announced then
 * sent, readings of any value at moments between, the guess taking over
 * at any point; while the count is the clock, successive reads never
 * go back. */
static void aclock_forward(struct bytes *b)
{
    struct vplay_aclock c;
    double rate = (double)(take(b, 2) % 192000 + 1);
    double base = (double)take(b, 2);
    vplay_aclock_start(&c, rate, base, -1);
    double now = 1000, last = -1e300, pending = 0;
    int handed = 0;   /* the guess took over, no send since */
    int gave_up = 0;  /* ... and no readings ever after, as vplay */
    int steps = (int)(take(b, 1) % 128);
    for (int i = 0; i < steps; i++) {
        int what = (int)take(b, 1);
        /* A piece announced, its send not yet answered: readings and the
         * guess may come in between (the re-review). */
        if (what & 4 && !c.ended && pending == 0) {
            pending = (double)(take(b, 2) % 20000);
            vplay_aclock_sending(&c, pending);
        }
        if (what & 1 && !c.ended) { /* ended: all sent, no more sends */
            double frames = pending > 0 ? pending : (double)(take(b, 2) % 20000);
            double wait = (double)take(b, 1) / 4;
            if (pending == 0)
                vplay_aclock_sending(&c, frames);
            vplay_aclock_sent(&c, frames, now, now + wait);
            pending = 0;
            handed = 0;
            now += wait;
        }
        double step = (double)take(b, 1) / 8;
        if (what & 2 && !gave_up)
            vplay_aclock_played(&c, (double)take(b, 3) - 1000, now + step * (double)(take(b, 1) % 2));
        now += step;
        if (what == 255)
            c.ended = 1;
        int was_position = c.by_position;
        if (what == 254) {
            handed |= c.by_position;
            gave_up |= c.by_position;
            vplay_aclock_guess(&c, now);
        }
        double at = vplay_aclock_ms(&c, now);
        if (!(at == at))
            abort();
        if (c.start_ms >= 0 && (was_position || handed) && at < last - 1e-9)
            abort(); /* the clock went back, on the count or handed over */
        last = c.by_position || handed ? at : -1e300;
    }
}

static void times(struct bytes *b)
{
    double position = (double)(int32_t)take(b, 4), delta = (double)(int32_t)take(b, 4), duration = (double)(int32_t)take(b, 4);
    double target = vplay_seek_target(position, delta, duration);
    if (target != -1 && (target < 0 || (duration > 0 && target >= duration)))
        abort();
    double clock = (double)(int32_t)take(b, 4), pts = (double)(int32_t)take(b, 4);
    double frame = (double)(take(b, 2) % 1000 + 1), skip = (double)(int32_t)take(b, 4);
    int first = take(b, 1) & 1;
    int d = vplay_decide(clock, pts, frame, first, skip);
    if (d == VPLAY_PASS && (first || clock < 0))
        abort(); /* the first is never passed over, nor anything before the clock runs */
    if (d == VPLAY_SHOW && clock >= 0 && clock < pts)
        abort(); /* never shown early once the clock runs */
}

/* SubRip from the rest of the bytes, copied so that ASan sees every read
 * past its end. */
static void srt(struct bytes *b)
{
    size_t length = b->left;
    char *text = malloc(length ? length : 1);
    memcpy(text, b->at, length);
    size_t most = take(b, 1) % 16 + 1;
    struct vplay_cue *cues = malloc(most * sizeof *cues);
    size_t n = vplay_srt_parse(text, length, cues, most);
    if (n > most)
        abort();
    char *clean = malloc(length ? length : 1);
    for (size_t k = 0; k < n; k++) {
        const struct vplay_cue *c = &cues[k];
        if (c->length == 0 || c->at > length || c->length > length - c->at || !(c->end >= c->start) || c->start < 0)
            abort();
        if (k && c->at <= cues[k - 1].at)
            abort(); /* in the file's order */
        if (vplay_srt_clean(text + c->at, c->length, clean) > c->length)
            abort();
        long at = vplay_srt_at(cues, n, c->start);
        if (c->end > c->start && (at < (long)k || cues[at].start > c->start || !(c->start < cues[at].end)))
            abort(); /* the cue found holds the time; a later one, if any */
    }
    free(clean);
    free(cues);
    free(text);
}

static void overlays(struct bytes *b)
{
    double taken = (double)take(b, 3), heard = (double)(int32_t)take(b, 4) / 16.0, kept = (double)take(b, 3);
    long back = vplay_replay(taken, heard, kept);
    if (back < -1 || back > taken || (back >= 0 && back > kept))
        abort();
    double position = (double)(int32_t)take(b, 4), duration = (double)(int32_t)take(b, 4);
    uint32_t width = take(b, 2);
    uint32_t fill = vplay_bar_fill(position, duration, width);
    if (fill > width)
        abort();
    double target = vplay_bar_seek((int32_t)take(b, 4), width, duration);
    if (target != -1 && (target < 0 || target >= duration))
        abort();
    char text[16];
    size_t n = vplay_time_text((double)(int64_t)((uint64_t)take(b, 4) << 16 | take(b, 2)), text);
    if (n >= sizeof text || strlen(text) != n)
        abort();
    struct vplay_format f;
    f.red_size = (uint8_t)(take(b, 1) % 8 + 1);
    f.green_size = (uint8_t)(take(b, 1) % 8 + 1);
    f.blue_size = (uint8_t)(take(b, 1) % 8 + 1);
    f.blue_shift = 0;
    f.green_shift = f.blue_size;
    f.red_shift = (uint8_t)(f.blue_size + f.green_size);
    uint32_t under = take(b, 4) & ((1u << (f.red_shift + f.red_size)) - 1);
    uint8_t alpha = (uint8_t)take(b, 1);
    uint32_t out = vplay_blend(&f, under, (uint8_t)take(b, 1), (uint8_t)take(b, 1), (uint8_t)take(b, 1), alpha);
    if (out >> (f.red_shift + f.red_size))
        abort(); /* nothing outside the format's bits */
    if (alpha == 0 && out != under)
        abort(); /* none laid over: as it was */
}

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size)
{
    struct bytes b = { data, size };
    switch (take(&b, 1) % 8) {
    case 0: draw(&b); break;
    case 1: place(&b); break;
    case 2: samples(&b); break;
    case 3: aclock(&b); break;
    case 4: times(&b); break;
    case 5: srt(&b); break;
    case 7: aclock_forward(&b); break;
    default: overlays(&b); break;
    }
    return 0;
}
